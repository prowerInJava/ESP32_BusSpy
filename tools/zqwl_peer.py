#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Minimal ZQWL USB-CANFD peer for P0 bus tests.

This is deliberately smaller than the framework's USB-CAN backend: it only
opens one channel, sends/receives raw CAN or CAN-FD frames, and reports
counts/rates/sequence gaps. Use it as the second node while bringing up the
ESP32-S3 + MCP2518FD (P0 stage B).

Serial protocol (ZQWL USBCANFD secondary-development protocol V1.05):

    config frame : 49 3B <func> 57 <16-byte payload> 45 2E
    data frame   : 5A <info1> <info2> <id0..id3> <data[dlc]> A5
    heartbeat    : 5A FF ... (17 bytes) or 5A FE ... (32 bytes)

The adapter's bitrate is selected by two bytes in the CAN_PARAM payload,
``arb_code`` and ``data_code``. The vendor's code table is not shipped here;
the defaults (0x22 / 0x00) are the values used by the existing bench backend.
Confirm with ``--mode listen`` before trusting a rate, and override both with
``--arb-code`` / ``--data-code`` when the vendor table says otherwise.

Examples::

    # passive: show what the ESP32 is transmitting
    python tools/zqwl_peer.py --mode listen --start --print

    # active: send 10,000 classic frames at 500 kbit/s
    python tools/zqwl_peer.py --mode send --start --id 0x123 --count 10000

    # active FD 64-byte frames, 500k/2M
    python tools/zqwl_peer.py --mode send --start --id 0x123 --fd --brs \
        --dlc 64 --count 10000

    # verify a peer that echoes frames; sequence is embedded in data[0:4]
    python tools/zqwl_peer.py --mode bench --start --id 0x123 --count 10000 \
        --fd --brs --dlc 64 --timeout 2

Safety: ``send`` and ``bench`` transmit on the CAN bus. Make sure the bus is
safe (no live ECU reaction) before running them.
"""

from __future__ import annotations

import argparse
import sys
import time
from dataclasses import dataclass
from typing import Iterable, List, Optional

try:
    import serial
except ImportError:  # pragma: no cover
    sys.exit("pyserial is required: pip install pyserial")

HEAD = b"\x49\x3b"
TAIL = b"\x45\x2e"
RW_WRITE = 0x57

FUNC_CAN_PARAM = 0x42
FUNC_SYS_CTRL = 0x44

CONFIG_FRAME_LEN = 22
HEARTBEAT_LEN = {0xFF: 17, 0xFE: 32}  # 1/2-channel, 4-channel

SEND_NORMAL = 0b00
SEND_SINGLE = 0b01
SEND_SELF = 0b10
SEND_SINGLE_SELF = 0b11


@dataclass
class Frame:
    ts: float
    channel: int
    can_id: int
    dlc: int
    data: bytes
    fd: bool
    brs: bool
    extended: bool
    remote: bool
    send_type: int


class ZqwlPeer:
    """One-channel ZQWL USB-CANFD serial transport."""

    def __init__(self, port: str, timeout: float = 0.05):
        self.ser = serial.Serial(port, 115200, timeout=timeout, write_timeout=5.0)
        self.ser.reset_input_buffer()
        self.ser.reset_output_buffer()
        self.buf = bytearray()
        self.heartbeats = 0
        self.last_heartbeat = 0.0
        self.bus_state = [None, None, None, None]
        self.control_responses = 0
        self.resyncs = 0

    def close(self) -> None:
        self.ser.close()

    # ---- configuration -------------------------------------------------
    def _config(self, func: int, payload: bytes) -> bytes:
        if len(payload) != 16:
            raise ValueError("config payload must be exactly 16 bytes")
        frame = bytearray(HEAD)
        frame.append(func)
        frame.append(RW_WRITE)
        frame += payload
        frame += TAIL
        self.ser.write(frame)
        self.ser.flush()
        return bytes(frame)

    def set_can_param(self, channel: int, arb_code: int, data_code: int, custom: int = 0) -> bytes:
        payload = bytearray(16)
        payload[0] = channel & 0xFF
        payload[1] = custom & 0xFF
        payload[2] = arb_code & 0xFF
        payload[3] = data_code & 0xFF
        return self._config(FUNC_CAN_PARAM, bytes(payload))

    def start(self, channels: Iterable[int], persist: int = 0, reset: int = 0) -> bytes:
        payload = bytearray(16)
        payload[0] = persist & 0xFF
        payload[1] = reset & 0xFF
        for channel in channels:
            if not 0 <= channel <= 3:
                raise ValueError(f"channel out of range: {channel}")
            payload[2 + channel] = 1
        return self._config(FUNC_SYS_CTRL, bytes(payload))

    # ---- transmission --------------------------------------------------
    @staticmethod
    def build_frame(channel: int, can_id: int, data: bytes, *, fd: bool = False,
                    brs: bool = False, extended: bool = False,
                    send_type: int = SEND_NORMAL, remote: bool = False) -> bytes:
        dlc = len(data)
        if dlc > 64:
            raise ValueError("CAN-FD payload exceeds 64 bytes")
        info1 = ((channel & 0x01) << 7) | (dlc & 0x7F)
        info2 = (((send_type & 0x03) << 6)
                 | (((channel >> 1) & 0x03) << 3)
                 | ((1 if extended else 0) << 2)
                 | ((1 if remote else 0) << 1)
                 | (1 if brs else 0))
        fd_bit = (1 if fd else 0) << 7
        if extended:
            cid = can_id & 0x1FFFFFFF
            b3 = fd_bit | ((cid >> 24) & 0x7F)
            b4, b5, b6 = (cid >> 16) & 0xFF, (cid >> 8) & 0xFF, cid & 0xFF
        else:
            cid = can_id & 0x7FF
            b3, b4 = fd_bit, 0x00
            b5, b6 = (cid >> 8) & 0x07, cid & 0xFF
        return bytes([0x5A, info1, info2, b3, b4, b5, b6]) + data + b"\xA5"

    def send(self, frame_bytes: bytes) -> None:
        self.ser.write(frame_bytes)

    # ---- reception -----------------------------------------------------
    def _parse(self) -> List[Frame]:
        frames: List[Frame] = []
        while True:
            if len(self.buf) >= 2 and self.buf[0] == HEAD[0] and self.buf[1] == HEAD[1]:
                if len(self.buf) < CONFIG_FRAME_LEN:
                    break
                if self.buf[CONFIG_FRAME_LEN - 2:CONFIG_FRAME_LEN] != TAIL:
                    self.buf.pop(0)
                    self.resyncs += 1
                    continue
                self.control_responses += 1
                del self.buf[:CONFIG_FRAME_LEN]
                continue

            if not self.buf or self.buf[0] != 0x5A:
                pos = self.buf.find(0x5A)
                if pos < 0:
                    self.buf.clear()
                    break
                if pos:
                    self.resyncs += 1
                    del self.buf[:pos]
                if len(self.buf) < 2:
                    break

            if len(self.buf) < 2:
                break
            info1 = self.buf[1]
            if info1 in HEARTBEAT_LEN:
                length = HEARTBEAT_LEN[info1]
                if len(self.buf) < length:
                    break
                self.heartbeats += 1
                self.last_heartbeat = time.monotonic()
                if info1 == 0xFE and len(self.buf) >= 20:
                    # 4-channel heartbeat: 18/19 carry channel state pairs.
                    b18, b19 = self.buf[18], self.buf[19]
                    self.bus_state = [(b18 >> 2) & 3, b18 & 3,
                                      (b19 >> 2) & 3, b19 & 3]
                elif info1 == 0xFF and len(self.buf) >= 11:
                    b10 = self.buf[10]
                    self.bus_state[0] = (b10 >> 2) & 3
                del self.buf[:length]
                continue

            if len(self.buf) < 7:
                break
            dlc = info1 & 0x7F
            total = 7 + dlc + 1
            if dlc > 64:
                self.buf.pop(0)
                self.resyncs += 1
                continue
            if len(self.buf) < total:
                break
            if self.buf[total - 1] != 0xA5:
                self.buf.pop(0)
                self.resyncs += 1
                continue

            info2 = self.buf[2]
            b3, b4, b5, b6 = self.buf[3], self.buf[4], self.buf[5], self.buf[6]
            channel = (((info2 >> 3) & 0x03) << 1) | ((info1 >> 7) & 0x01)
            extended = (info2 >> 2) & 0x01
            remote = (info2 >> 1) & 0x01
            brs = info2 & 0x01
            send_type = (info2 >> 6) & 0x03
            fd = (b3 >> 7) & 0x01
            if extended:
                can_id = ((b3 & 0x7F) << 24) | (b4 << 16) | (b5 << 8) | b6
            else:
                can_id = ((b5 & 0x07) << 8) | b6
            frames.append(Frame(
                ts=time.perf_counter(),
                channel=channel,
                can_id=can_id,
                dlc=dlc,
                data=bytes(self.buf[7:7 + dlc]),
                fd=bool(fd),
                brs=bool(brs),
                extended=bool(extended),
                remote=bool(remote),
                send_type=send_type,
            ))
            del self.buf[:total]
        return frames

    def poll(self, channel: Optional[int] = None) -> List[Frame]:
        waiting = self.ser.in_waiting
        if waiting:
            self.buf += self.ser.read(waiting)
        return self._parse()


def parse_hex_bytes(text: str) -> bytes:
    text = text.replace(",", " ").replace("0x", " ").strip()
    if not text:
        return b""
    return bytes(int(part, 16) for part in text.split())


def seq_payload(sequence: int, dlc: int, fill: int = 0xA5) -> bytes:
    data = bytearray([fill] * dlc)
    if dlc >= 4:
        data[0:4] = sequence.to_bytes(4, "big")
    return bytes(data)


@dataclass
class Stats:
    received: int = 0
    expected_seq: int = 0
    seq_gaps: int = 0
    duplicates: int = 0
    payload_errors: int = 0
    first_ts: Optional[float] = None
    last_ts: Optional[float] = None
    min_interval: Optional[float] = None
    max_interval: Optional[float] = None

    def observe(self, frame: Frame, verify_seq: bool) -> None:
        self.received += 1
        if self.first_ts is None:
            self.first_ts = frame.ts
        else:
            interval = frame.ts - (self.last_ts or frame.ts)
            self.min_interval = interval if self.min_interval is None else min(self.min_interval, interval)
            self.max_interval = interval if self.max_interval is None else max(self.max_interval, interval)
        self.last_ts = frame.ts
        if verify_seq and len(frame.data) >= 4:
            sequence = int.from_bytes(frame.data[0:4], "big")
            if sequence == self.expected_seq:
                self.expected_seq += 1
            elif sequence < self.expected_seq:
                self.duplicates += 1
            else:
                self.seq_gaps += sequence - self.expected_seq
                self.expected_seq = sequence + 1

    def summary(self, elapsed: float) -> str:
        rate = self.received / elapsed if elapsed > 0 else 0.0
        avg = ((self.last_ts - self.first_ts) / (self.received - 1)
               if self.received > 1 and self.last_ts and self.first_ts else 0.0)
        parts = [
            f"frames={self.received}",
            f"rate={rate:.1f} fps",
            f"avg_interval={avg * 1e6:.1f} us",
        ]
        if self.min_interval is not None:
            parts.append(f"min={self.min_interval * 1e6:.1f} us")
        if self.max_interval is not None:
            parts.append(f"max={self.max_interval * 1e6:.1f} us")
        if self.seq_gaps:
            parts.append(f"seq_gaps={self.seq_gaps}")
        if self.duplicates:
            parts.append(f"duplicates={self.duplicates}")
        if self.payload_errors:
            parts.append(f"payload_errors={self.payload_errors}")
        return " ".join(parts)


def format_frame(frame: Frame) -> str:
    ident = f"{frame.can_id:08X}x" if frame.extended else f"{frame.can_id:03X}"
    flags = "".join((
        "F" if frame.fd else " ",
        "B" if frame.brs else " ",
        "E" if frame.extended else " ",
        "R" if frame.remote else " ",
    ))
    data = " ".join(f"{byte:02X}" for byte in frame.data)
    return f"{frame.ts:12.6f} CH{frame.channel} {ident} {flags} dlc={frame.dlc:2d} {data}"


def run_listen(peer: ZqwlPeer, args, stats: Stats) -> int:
    started = time.monotonic()
    next_report = started + 1.0
    while True:
        for frame in peer.poll():
            if args.id is not None and frame.can_id != args.id:
                continue
            stats.observe(frame, args.verify_seq)
            if args.print_frames:
                print(format_frame(frame), flush=True)
        now = time.monotonic()
        if now >= next_report:
            print(f"[{now - started:7.1f}s] {stats.summary(now - started)} "
                  f"hb={peer.heartbeats} bus={peer.bus_state}", flush=True)
            next_report = now + 1.0
        if args.duration and now - started >= args.duration:
            break
        time.sleep(0.0005)
    elapsed = max(time.monotonic() - started, 1e-9)
    print(f"LISTEN {stats.summary(elapsed)} heartbeats={peer.heartbeats} "
          f"bus_state={peer.bus_state}")
    return 0 if stats.received else 2


def run_send(peer: ZqwlPeer, args, stats: Stats) -> int:
    print(f"Transmitting on the bus: id=0x{args.id:X} fd={args.fd} brs={args.brs} "
          f"dlc={args.dlc} count={args.count}")
    send_type = SEND_SELF if args.self_reception else SEND_NORMAL
    started = time.monotonic()
    next_due = started
    period = max(args.period_ms, 0.0) / 1000.0
    for index in range(args.count):
        data = args.data if args.data else seq_payload(index, args.dlc)
        if len(data) < args.dlc:
            data = data + bytes([0x00] * (args.dlc - len(data)))
        frame = peer.build_frame(args.channel, args.id, data[:args.dlc],
                                 fd=args.fd, brs=args.brs,
                                 extended=args.extended, send_type=send_type)
        peer.send(frame)
        for received in peer.poll():
            stats.observe(received, args.verify_seq)
        if period:
            next_due += period
            sleep_for = next_due - time.monotonic()
            if sleep_for > 0:
                time.sleep(sleep_for)
    elapsed = max(time.monotonic() - started, 1e-9)
    print(f"SEND {args.count} frames in {elapsed:.3f}s "
          f"({args.count / elapsed:.1f} fps); "
          f"received_back={stats.received} heartbeats={peer.heartbeats}")
    return 0


def run_bench(peer: ZqwlPeer, args, stats: Stats) -> int:
    print(f"Bench transmit+verify: id=0x{args.id:X} count={args.count} "
          f"timeout={args.timeout}s")
    started = time.monotonic()
    next_due = started
    period = max(args.period_ms, 0.0) / 1000.0
    sent = 0
    drain_until: Optional[float] = None
    while True:
        now = time.monotonic()
        if sent < args.count and now >= next_due:
            data = seq_payload(sent, args.dlc)
            frame = peer.build_frame(args.channel, args.id, data,
                                     fd=args.fd, brs=args.brs,
                                     extended=args.extended, send_type=SEND_NORMAL)
            peer.send(frame)
            sent += 1
            if period:
                next_due += period
            if sent >= args.count:
                # Only start the drain clock after the last frame was sent.
                drain_until = time.monotonic() + args.timeout
        for frame in peer.poll():
            if args.id is None or frame.can_id == args.id:
                stats.observe(frame, True)
        if sent >= args.count:
            if stats.received >= sent and not stats.seq_gaps and not stats.payload_errors:
                break
            if drain_until is not None and time.monotonic() >= drain_until:
                break
        time.sleep(0.0002 if period else 0.0)
    elapsed = max(time.monotonic() - started, 1e-9)
    print(f"BENCH sent={sent} {stats.summary(elapsed)}")
    ok = stats.received >= sent and not stats.seq_gaps and not stats.payload_errors
    print("BENCH RESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 2


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--port", default="/dev/ttyACM0", help="ZQWL serial port")
    parser.add_argument("--channel", type=int, default=0, choices=range(4))
    parser.add_argument("--arb-code", type=lambda v: int(v, 0), default=0x22,
                        help="arbitration bitrate code (vendor table; default 0x22)")
    parser.add_argument("--data-code", type=lambda v: int(v, 0), default=0x00,
                        help="data bitrate code (vendor table; default 0x00)")
    parser.add_argument("--custom", type=lambda v: int(v, 0), default=0x00)
    parser.add_argument("--start", action="store_true",
                        help="send CAN_PARAM + SYS_CTRL before traffic")
    parser.add_argument("--persist", action="store_true",
                        help="ask the device to persist the channel config")
    parser.add_argument("--mode", choices=("listen", "send", "bench"), default="listen")
    parser.add_argument("--id", type=lambda v: int(v, 0), default=None)
    parser.add_argument("--data", type=parse_hex_bytes, default=b"")
    parser.add_argument("--dlc", type=int, default=8)
    parser.add_argument("--fd", action="store_true")
    parser.add_argument("--brs", action="store_true")
    parser.add_argument("--extended", action="store_true")
    parser.add_argument("--count", type=int, default=1000)
    parser.add_argument("--period-ms", type=float, default=0.0)
    parser.add_argument("--duration", type=float, default=0.0,
                        help="listen duration in seconds (0 = forever)")
    parser.add_argument("--timeout", type=float, default=2.0,
                        help="bench receive timeout in seconds")
    parser.add_argument("--print", dest="print_frames", action="store_true",
                        help="print every received frame")
    parser.add_argument("--verify-seq", action="store_true",
                        help="expect data[0:4] to be a big-endian sequence")
    parser.add_argument("--self-reception", action="store_true",
                        help="send with device self-reception (SEND_SELF)")
    parser.add_argument("--no-config", action="store_true",
                        help="do not send CAN_PARAM/SYS_CTRL even with --start")
    return parser


def main() -> int:
    args = build_parser().parse_args()
    if args.id is None and args.mode in ("send", "bench"):
        args.id = 0x123
    if not 0 <= args.dlc <= 64:
        sys.exit("--dlc must be 0..64")

    peer = ZqwlPeer(args.port)
    stats = Stats()
    try:
        if args.start and not args.no_config:
            print(peer.set_can_param(args.channel, args.arb_code, args.data_code,
                                     args.custom).hex())
            print(peer.start([args.channel], persist=1 if args.persist else 0).hex())
            time.sleep(0.1)
        if args.mode == "listen":
            return run_listen(peer, args, stats)
        if args.mode == "send":
            return run_send(peer, args, stats)
        return run_bench(peer, args, stats)
    except KeyboardInterrupt:
        print("\ninterrupted")
        return 130
    finally:
        peer.close()


if __name__ == "__main__":
    raise SystemExit(main())
