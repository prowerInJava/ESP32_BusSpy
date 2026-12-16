#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""TOSUN (同星) USB-CANFD peer for BusSpy bus tests.

The TOSUN Linux SDK (``libTSCANApiOnLinux.so`` + ``libTSCANAPI`` Python
bindings) is loaded with ctypes.  Unlike the ZQWL peer this is not a serial
protocol: the SDK talks to the USB device directly, so the process needs read
and write access to ``/dev/bus/usb/...``.  Install ``udev/99-tosun.rules`` (or
run once as root) before using it as a normal user.

Examples::

    # list attached TOSUN devices
    python tools/tosun_peer.py --list

    # listen on CAN-FD channel 0 at 500k/2M
    python tools/tosun_peer.py --mode listen --print --seconds 10

    # send 100 classic frames
    python tools/tosun_peer.py --mode send --id 0x123 --count 100

    # send CAN-FD with BRS, 64 data bytes
    python tools/tosun_peer.py --mode send --id 0x123 --fd --brs --dlc 64

The module also exposes ``TosunPeer`` with the same ``build_frame`` /
``send`` / ``poll`` surface as ``zqwl_peer.ZqwlPeer`` so the hardware
acceptance harness can use either backend.
"""
from __future__ import annotations

import argparse
import atexit
import ctypes
import importlib
import os
import shutil
import sys
import tempfile
import time
import types
from dataclasses import dataclass
from typing import List, Optional

DLC_DATA_BYTE_CNT = (0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64)
VALID_DLC = set(DLC_DATA_BYTE_CNT)

DEFAULT_SDK = "/home/qianli/platform_auto_test/inter_sdk/driver/tosun"

_TEMP_DIRS = []


def _cleanup_temp_dirs() -> None:
    for path in _TEMP_DIRS:
        shutil.rmtree(path, ignore_errors=True)


atexit.register(_cleanup_temp_dirs)


def _load_sdk(sdk_root: Optional[str] = None):
    """Import the TOSUN Python bindings without ``libTSCANAPI.__init__``.

    The package ``__init__`` pulls in ``cantools`` and the high level device
    wrapper; we only need ``TSCommon`` (the raw API) plus the structure and
    enum modules.  The native library is loaded from ``./`` by ``TSDriver``,
    so the four ``linux/*.so`` files are copied into a private temp directory
    and the cwd is switched there only for the import.
    """
    root = sdk_root or os.environ.get("TOSUN_SDK") or DEFAULT_SDK
    api_dir = os.path.join(root, "libTSCANAPI")
    if not os.path.isdir(api_dir):
        raise RuntimeError(
            "TOSUN SDK not found at %r (set TOSUN_SDK or --sdk)" % root)

    lib_dir = tempfile.mkdtemp(prefix="busspy-tosun-")
    _TEMP_DIRS.append(lib_dir)
    for name in ("libTSCANApiOnLinux.so", "libASCLog.so", "libbinlog.so",
                 "libTSH.so"):
        src = os.path.join(api_dir, "linux", name)
        if os.path.exists(src):
            shutil.copy(src, lib_dir)

    old_cwd = os.getcwd()
    os.chdir(lib_dir)
    try:
        package = types.ModuleType("libTSCANAPI")
        package.__path__ = [api_dir]
        sys.modules.setdefault("libTSCANAPI", package)
        ts_common = importlib.import_module("libTSCANAPI.TSCommon")
        ts_structure = importlib.import_module("libTSCANAPI.TSStructure")
        ts_enum = importlib.import_module("libTSCANAPI.TSEnumdefine")
    finally:
        os.chdir(old_cwd)
    return ts_common, ts_structure, ts_enum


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
    send_type: int = 0


class TosunPeer:
    """One TOSUN USB-CANFD device, channel 0 by default."""

    def __init__(self, serial: Optional[str] = None, channel: int = 0,
                 arb_kbps: float = 500.0, data_kbps: float = 2000.0,
                 fd: bool = True, iso: bool = True,
                 mode: str = "normal", a120: bool = True,
                 sdk_root: Optional[str] = None,
                 channels: Optional[List[int]] = None):
        self.serial = serial
        self.channel = channel
        self.channels = list(channels) if channels else [channel]
        self.arb_kbps = arb_kbps
        self.data_kbps = data_kbps
        self.fd = fd
        self.iso = iso
        self.mode = mode
        self.a120 = a120
        self.sdk_root = sdk_root
        self.handle = None
        self.heartbeats = 0
        self.bus_state = [None, None, None, None]
        self.tx_count = 0
        self.rx_count = 0
        self._ts = None
        self._s = None
        self._e = None

    # ---- lifecycle ------------------------------------------------------
    def open(self) -> None:
        ts_common, ts_structure, ts_enum = _load_sdk(self.sdk_root)
        self._ts, self._s, self._e = ts_common, ts_structure, ts_enum
        ts_common.initialize_lib_tscan(True, True, False)

        serial = self.serial or self._first_serial()
        handle = ctypes.c_size_t(0)
        rc = ts_common.tsapp_connect(serial.encode(), ctypes.byref(handle))
        if rc not in (0, 5):
            raise RuntimeError("tsapp_connect(%s) failed rc=%s" % (serial, rc))
        self.serial = serial
        self.handle = handle

        if self.fd:
            ctrl_type = (ts_enum.TLIBCANFDControllerType.lfdtISOCAN if self.iso
                         else ts_enum.TLIBCANFDControllerType.lfdtNonISOCAN)
            ctrl_mode = {
                "normal": ts_enum.TLIBCANFDControllerMode.lfdmNormal,
                "ackoff": ts_enum.TLIBCANFDControllerMode.lfdmACKOff,
                "restricted": ts_enum.TLIBCANFDControllerMode.lfdmRestricted,
            }[self.mode]
            term = (ts_enum.A120.ENABLEA120 if self.a120
                    else ts_enum.A120.DEABLEA120)
            for channel in self.channels:
                rc = ts_common.tsapp_configure_baudrate_canfd(
                    handle, channel, float(self.arb_kbps),
                    float(self.data_kbps), ctrl_type, ctrl_mode, term)
                if rc != 0:
                    raise RuntimeError("configure channel %d failed rc=%s" %
                                       (channel, rc))
        else:
            term = (ts_enum.A120.ENABLEA120 if self.a120
                    else ts_enum.A120.DEABLEA120)
            for channel in self.channels:
                rc = ts_common.tsapp_configure_baudrate_can(
                    handle, channel, float(self.arb_kbps), term)
                if rc != 0:
                    raise RuntimeError("configure channel %d failed rc=%s" %
                                       (channel, rc))

    def close(self) -> None:
        if self.handle is not None:
            try:
                self._ts.tsapp_disconnect_by_handle(self.handle)
                self._ts.finalize_lib_tscan()
            except Exception:
                pass
            self.handle = None

    @staticmethod
    def _scan_serials(ts_common) -> List[str]:
        count = ctypes.c_int32(0)
        rc = ts_common.tscan_scan_devices(ctypes.byref(count))
        if rc != 0:
            raise RuntimeError("tscan_scan_devices failed rc=%s" % rc)
        serials = []
        for index in range(count.value):
            manufacturer = ctypes.c_char_p()
            product = ctypes.c_char_p()
            serial = ctypes.c_char_p()
            rc = ts_common.tscan_get_device_info(
                index, ctypes.byref(manufacturer), ctypes.byref(product),
                ctypes.byref(serial))
            if rc == 0 and serial.value:
                serials.append(serial.value.decode(errors="replace"))
        return serials

    def _first_serial(self) -> str:
        serials = self._scan_serials(self._ts)
        if not serials:
            raise RuntimeError("no TOSUN USB device found")
        return serials[0]

    # ---- transmit -------------------------------------------------------
    def build_frame(self, channel: int, can_id: int, data: bytes, *,
                    fd: bool = False, brs: bool = False,
                    extended: bool = False, remote: bool = False,
                    send_type: int = 0):
        length = len(data)
        if length not in VALID_DLC:
            raise ValueError("CAN payload length %d is not a valid DLC" %
                             length)
        if fd and length < 9 and length not in (0, 1, 2, 3, 4, 5, 6, 7, 8):
            raise ValueError("invalid CAN-FD length %d" % length)
        frame_cls = self._s.TLIBCANFD
        msg = frame_cls()
        msg.FIdxChn = channel
        msg.FProperties = (0x01  # direction: TX
                           | (0x02 if remote else 0)
                           | (0x04 if extended else 0))
        msg.FDLC = DLC_DATA_BYTE_CNT.index(length)
        msg.FFDProperties = ((0x01 if fd else 0) | (0x02 if brs else 0))
        mask = 0x1FFFFFFF if extended else 0x7FF
        msg.FIdentifier = can_id & mask
        for index, byte in enumerate(data):
            msg.FData[index] = byte
        return msg

    def send(self, frame) -> int:
        rc = self._ts.tsapp_transmit_canfd_async(self.handle, frame)
        if rc == 0:
            self.tx_count += 1
        return rc

    # ---- receive --------------------------------------------------------
    def poll(self, channel: Optional[int] = None) -> List[Frame]:
        channel = self.channel if channel is None else channel
        pending = ctypes.c_int32(0)
        rc = self._ts.tsfifo_read_canfd_buffer_frame_count(
            self.handle, channel, ctypes.byref(pending))
        if rc != 0 or pending.value <= 0:
            return []
        buffer_size = min(int(pending.value), 1024)
        buffer = (self._s.TLIBCANFD * buffer_size)()
        count = ctypes.c_int32(buffer_size)
        rc = self._ts.tsfifo_receive_canfd_msgs(
            self.handle, buffer, ctypes.byref(count), channel, 1)
        if rc != 0:
            return []
        frames = []
        for index in range(min(count.value, buffer_size)):
            msg = buffer[index]
            props = int(msg.FProperties)
            # bit7 marks error/status frames; they carry no bus payload.
            if props & 0x80:
                continue
            raw_id = int(msg.FIdentifier) & 0xFFFFFFFF
            ffd = int(msg.FFDProperties)
            extended = bool(props & 0x04)
            if extended:
                can_id = raw_id & 0x1FFFFFFF
            else:
                can_id = raw_id & 0x7FF
            dlc_index = int(msg.FDLC) & 0x0F
            length = DLC_DATA_BYTE_CNT[dlc_index]
            frames.append(Frame(
                ts=float(msg.FTimeUs) / 1e6,
                channel=int(msg.FIdxChn),
                can_id=can_id,
                dlc=length,
                data=bytes(msg.FData[:length]),
                fd=bool(ffd & 0x01),
                brs=bool(ffd & 0x02),
                extended=extended,
                remote=bool(props & 0x02),
            ))
        self.rx_count += len(frames)
        return frames


def format_frame(frame: Frame) -> str:
    kind = "FD" if frame.fd else "CAN"
    flags = "".join((
        " E" if frame.extended else "",
        " BRS" if frame.brs else "",
        " RTR" if frame.remote else "",
    ))
    data = " ".join("%02X" % byte for byte in frame.data)
    return ("%10.3f ch%d %s 0x%03X%s [%d] %s" %
            (frame.ts, frame.channel, kind, frame.can_id, flags,
             len(frame.data), data))


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--sdk", default=None, help="TOSUN SDK root")
    parser.add_argument("--serial", default=None, help="device serial")
    parser.add_argument("--channel", type=int, default=0)
    parser.add_argument("--channels", default=None,
                        help="逗号分隔的多通道，如 0,1；一台设备只能被一个进程连接，"
                             "多通道必须放在同一进程里")
    parser.add_argument("--arb-kbps", type=float, default=500.0)
    parser.add_argument("--data-kbps", type=float, default=2000.0)
    parser.add_argument("--no-iso", action="store_true")
    parser.add_argument("--no-120", action="store_true")
    parser.add_argument("--list", action="store_true",
                        help="list attached TOSUN devices and exit")
    parser.add_argument("--mode", choices=("listen", "send"), default="listen")
    parser.add_argument("--id", type=lambda v: int(v, 0), default=0x123)
    parser.add_argument("--extended", action="store_true")
    parser.add_argument("--fd", action="store_true")
    parser.add_argument("--brs", action="store_true")
    parser.add_argument("--dlc", type=int, default=8)
    parser.add_argument("--count", type=int, default=1)
    parser.add_argument("--interval-ms", type=float, default=10.0)
    parser.add_argument("--seconds", type=float, default=0.0)
    parser.add_argument("--print", action="store_true", dest="print_frames")
    return parser


def main(argv=None) -> int:
    args = _build_parser().parse_args(argv)
    sdk_root = args.sdk

    try:
        ts_common, _ts_structure, _ts_enum = _load_sdk(sdk_root)
        serials = TosunPeer._scan_serials(ts_common)
    except Exception as error:
        print("TOSUN SDK error:", error, file=sys.stderr)
        return 2
    if args.list:
        for serial in serials:
            print(serial)
        return 0 if serials else 2
    if not serials:
        print("no TOSUN USB device found", file=sys.stderr)
        return 2
    if args.serial is None:
        args.serial = serials[0]
    print("device:", args.serial, "channel", args.channel, file=sys.stderr)

    channels = ([int(part) for part in args.channels.split(",") if part.strip()]
                if args.channels else [args.channel])
    peer = TosunPeer(serial=args.serial, channel=channels[0],
                     arb_kbps=args.arb_kbps, data_kbps=args.data_kbps,
                     fd=True, iso=not args.no_iso, a120=not args.no_120,
                     sdk_root=sdk_root, channels=channels)
    try:
        peer.open()
    except Exception as error:
        print("open failed:", error, file=sys.stderr)
        return 2

    try:
        if args.mode == "listen":
            deadline = time.time() + args.seconds if args.seconds > 0 else None
            received = 0
            while deadline is None or time.time() < deadline:
                frames = []
                for channel in channels:
                    frames += peer.poll(channel)
                received += len(frames)
                if args.print_frames:
                    for frame in frames:
                        print(format_frame(frame), flush=True)
                if not frames:
                    time.sleep(0.002)
            print("received", received)
        else:
            # 每个通道一条独立的 ID（id、id+1…），方便上位机按通道区分流量。
            frames = []
            for index, channel in enumerate(channels):
                data = bytes(((index + byte) & 0xFF) for byte in range(args.dlc))
                frames.append(peer.build_frame(
                    channel, args.id + index, data, fd=args.fd, brs=args.brs,
                    extended=args.extended))
            sent = 0
            deadline = time.time() + args.seconds if args.seconds > 0 else None
            for _ in range(args.count):
                if deadline is not None and time.time() > deadline:
                    break
                for frame in frames:
                    rc = peer.send(frame)
                    if rc != 0:
                        print("tx failed rc=%s" % rc, file=sys.stderr)
                        return 1
                    sent += 1
                time.sleep(args.interval_ms / 1000.0)
            print("sent", sent)
            if args.print_frames:
                end = time.time() + 0.5
                while time.time() < end:
                    for frame in peer.poll():
                        print(format_frame(frame), flush=True)
                    time.sleep(0.005)
    finally:
        peer.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
