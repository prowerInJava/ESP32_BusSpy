#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""BusSpy hardware acceptance harness for single and dual endpoints.

Runs the automatable HW-01..HW-18 cases from docs/TEST_PLAN_0.3.1.md against a
real board plus either a ZQWL USBCANFD or a TOSUN USB-CANFD peer. Results are
written as JSON and a markdown summary; every check records the actual
observation.

Usage:
    python -m BusSpyTool.tools.hw_acceptance_031 \
        --usb /dev/ttyACM0 --peer zqwl --peer-port /dev/ttyACM3 \
        --out docs/evidence/0.4.5/hw

    python -m BusSpyTool.tools.hw_acceptance_031 \
        --usb /dev/ttyACM0 --peer tosun \
        --tosun-serial 7035383B263B11BF \
        --out docs/evidence/0.4.5/hw
"""
from __future__ import annotations

import argparse
import json
import os
import threading
import time
from collections import Counter
from datetime import datetime
from typing import List, Optional

from BusSpyTool.core import bstp
from BusSpyTool.core.device import Device
from BusSpyTool.core.e2e import E2EGroup
from BusSpyTool.tools.zqwl_peer import ZqwlPeer
from BusSpyTool.tools.tosun_peer import TosunPeer

RESULTS = []


def check(case: str, name: str, ok: Optional[bool], detail: str = "") -> None:
    status = "BLOCKED" if ok is None else ("PASS" if ok else "FAIL")
    RESULTS.append({"case": case, "name": name, "status": status,
                    "detail": detail})
    print(f"[{status:7}] {case} {name}  {detail}", flush=True)


def note(case: str, name: str, detail: str = "") -> None:
    """记录不作为验收项的观察（极限工况），不计入 pass/fail/blocked。"""
    RESULTS.append({"case": case, "name": name, "status": "INFO",
                    "detail": detail})
    print(f"[INFO   ] {case} {name}  {detail}", flush=True)


class PeerReceiver(threading.Thread):
    def __init__(self, peer: ZqwlPeer, channels=(0,)):
        super().__init__(daemon=True)
        self.peer = peer
        self.channels = tuple(channels)
        self.stop = threading.Event()
        self.frames = []
        self.lock = threading.Lock()

    def run(self):
        while not self.stop.is_set():
            for channel in self.channels:
                if self.stop.is_set():
                    break
                try:
                    frames = self.peer.poll(channel)
                except Exception:
                    frames = []
                if frames:
                    with self.lock:
                        self.frames.extend(frames)
            time.sleep(0.002)

    def snapshot(self):
        with self.lock:
            return list(self.frames)

    def clear(self):
        with self.lock:
            self.frames.clear()


class Harness:
    def __init__(self, args):
        self.args = args
        self.device: Optional[Device] = None
        self.peer: Optional[ZqwlPeer] = None
        self.receiver: Optional[PeerReceiver] = None
        self.frames: List[bstp.Frame] = []
        self.frames_lock = threading.Lock()

    # ---- setup ----
    def connect(self) -> bool:
        self.device = Device.over_usb(self.args.usb)
        if not self.device.connect():
            return False
        # The on-board 2.4 GHz AP desenses the CAN front-end completely on this
        # board (NO ACK, peer receives zero frames).  Firmware >= 0.3.2 accepts
        # CTRL_WIFI_OFF; older firmware ignores the unknown command.
        if not self.device.set_wifi_enabled(False):
            return False
        time.sleep(0.2)
        self.device.add_listener(self._on_frames)
        return True

    def _on_frames(self, frames):
        with self.frames_lock:
            self.frames.extend(f for f in frames if not f.tx)

    def clear_frames(self):
        with self.frames_lock:
            self.frames.clear()

    def reset_data(self):
        self.clear_frames()
        if self.receiver:
            self.receiver.clear()
        baseline_ok = self.device.reset_to_baseline()
        check("HW-00", "baseline restored", baseline_ok)
        self.clear_frames()
        if self.receiver:
            self.receiver.clear()
        channels = [channel for channel in
                    self.device.capabilities.available_channels
                    if self.device.capabilities.is_can(channel)]
        stats = [self.device.stats_by_channel[channel] for channel in channels]
        zero = all(stat.rx_frames == 0 and stat.tx_frames == 0 and
                   stat.rx_drop == 0 and stat.tx_fail == 0 and
                   stat.cyc_miss == 0 for stat in stats)
        check("HW-00", "runtime counters cleared", zero,
              ", ".join(f"ch{stat.channel}:rx={stat.rx_frames},"
                        f"tx={stat.tx_frames},drop={stat.rx_drop},"
                        f"fail={stat.tx_fail},miss={stat.cyc_miss}"
                        for stat in stats))

    def wait_frames(self, predicate, timeout=2.0):
        end = time.time() + timeout
        while time.time() < end:
            with self.frames_lock:
                for frame in self.frames:
                    if predicate(frame):
                        return frame
            time.sleep(0.01)
        return None

    def wait_count(self, can_id, count, timeout=2.0, ide=None):
        end = time.time() + timeout
        while time.time() < end:
            with self.frames_lock:
                got = [f for f in self.frames if f.can_id == can_id
                       and (ide is None or f.ide == ide)]
            if len(got) >= count:
                return len(got)
            time.sleep(0.01)
        return len(got)

    def wait_stat(self, channels, previous, timeout=3.0,
                  min_advance_us=0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if all(self.device.stats_by_channel[channel].uptime_us >=
                   previous[channel].uptime_us + min_advance_us
                   for channel in channels):
                return True
            time.sleep(0.02)
        return False

    def start_peer(self) -> bool:
        peer_channels = [0]
        if self.args.peer == "tosun":
            try:
                self.peer = TosunPeer(
                    serial=self.args.tosun_serial or None,
                    channel=0,
                    arb_kbps=self.args.arb_kbps,
                    data_kbps=self.args.data_kbps,
                    fd=True,
                    sdk_root=self.args.tosun_sdk or None)
                self.peer.open()
                if self.device.capabilities.is_present(bstp.Chn.CANFD_2):
                    rc = self.peer._ts.tsapp_configure_baudrate_canfd(
                        self.peer.handle, 1, float(self.args.arb_kbps),
                        float(self.args.data_kbps),
                        self.peer._e.TLIBCANFDControllerType.lfdtISOCAN,
                        self.peer._e.TLIBCANFDControllerMode.lfdmNormal,
                        self.peer._e.A120.ENABLEA120)
                    if rc != 0:
                        raise RuntimeError(f"TOSUN channel 1 configure failed: {rc}")
                    peer_channels.append(1)
            except Exception as error:
                print("TOSUN peer open failed:", error)
                self.peer = None
                return False
        else:
            if not self.args.peer_port:
                return False
            try:
                self.peer = ZqwlPeer(self.args.peer_port)
                self.peer.set_can_param(0, self.args.arb_code,
                                        self.args.data_code)
                self.peer.start([0])
            except Exception as error:
                print("peer open failed:", error)
                self.peer = None
                return False
        time.sleep(0.2)
        self.receiver = PeerReceiver(self.peer, peer_channels)
        self.receiver.start()
        return True

    def peer_send(self, can_id, data, fd=False, brs=False, extended=False):
        if not self.peer:
            return
        self.peer.send(self.peer.build_frame(
            0, can_id, bytes(data), fd=fd, brs=brs, extended=extended))
        time.sleep(0.005)

    def peer_frames(self, can_id=None):
        if not self.receiver:
            return []
        frames = self.receiver.snapshot()
        if can_id is None:
            return frames
        return [frame for frame in frames if frame.can_id == can_id]

    def close(self):
        if self.receiver:
            self.receiver.stop.set()
            self.receiver.join(timeout=0.5)
        try:
            if self.peer:
                self.peer.close()
        except Exception as error:
            check("HW-99", "peer closed", False, str(error))
        finally:
            if self.device:
                try:
                    if self.device.connected:
                        ok = self.device.reset_to_baseline()
                        check("HW-99", "baseline restored after test", ok)
                except Exception as error:
                    check("HW-99", "baseline restored after test", False, str(error))
                finally:
                    self.device.disconnect()

    # ---- cases ----
    def hw01(self):
        version = self.device.firmware_version or ""
        check("HW-01", "firmware version", version == self.args.expect_version,
              version)
        caps = self.device.capabilities
        check("HW-01", "capability source", caps.source in ("device", "legacy"),
              f"{caps.source} / {caps.source_text}")

    def hw18(self):
        caps = self.device.capabilities
        info = self.device.device_info
        check("HW-18", "DEVICE_INFO available", info is not None,
              f"source={caps.source}")
        if info is None:
            check("HW-18", "endpoint 0 present", None, "no manifest")
            return
        check("HW-18", "hardware profile", bool(info.hw_version),
              f"{info.model} {info.hw_version} {info.hw_profile}")
        check("HW-18", "endpoint 0 present", caps.is_present(0),
              str(caps.available_channels))
        reserved = (1, 2, 4, 5)
        absent = [chn for chn in reserved if not caps.is_present(chn)]
        check("HW-18", "reserved endpoints absent", len(absent) == len(reserved),
              str(absent))
        if not absent:
            return
        channel = absent[0]
        check("HW-18", "config absent endpoint rejected",
              self.device.set_canfd_config(
                  bstp.CanFdConfig(channel=channel), timeout=1.0) is None)
        check("HW-18", "TX absent endpoint rejected",
              not self.device.send_frames(
                  [bstp.Frame(can_id=0x123, data=b"\x00", chn=channel)]))

    def hw10(self):
        configs = [
            (bstp.CtrlType.CLASSIC, bstp.CtrlMode.NORMAL, 0, 500, 2000),
            (bstp.CtrlType.ISO_FD, bstp.CtrlMode.NORMAL, 0, 500, 2000),
            (bstp.CtrlType.NON_ISO_FD, bstp.CtrlMode.NORMAL, 0, 500, 2000),
            (bstp.CtrlType.ISO_FD, bstp.CtrlMode.LISTEN_ONLY, 0, 500, 2000),
            (bstp.CtrlType.ISO_FD, bstp.CtrlMode.LOOPBACK, 0, 500, 2000),
            (bstp.CtrlType.ISO_FD, bstp.CtrlMode.NORMAL, 1,
             0x003E0F0E, 0x000E0404),
        ]
        ok = True
        for ctrl_type, mode, raw, arb, data in configs:
            config = bstp.CanFdConfig(
                ctrl_type=ctrl_type, ctrl_mode=mode, timing_mode=raw,
                arb_kbps=arb or 500, data_kbps=data or 2000,
                sample_point=80, arb_nbcfg=arb, data_nbcfg=data)
            ack = self.device.set_canfd_config(config, timeout=2.0)
            if ack is None or not ack.ok:
                ok = False
                break
            info = self.device.get_config(timeout=2.0)
            if info is None or info.ctrl_type != ctrl_type or \
                    info.ctrl_mode != mode:
                ok = False
                break
        self.device.set_canfd_config(bstp.CanFdConfig(
            arb_kbps=500, data_kbps=2000, sample_point=80), timeout=3.0)
        check("HW-10", "type/mode/raw readback", ok)

    def hw07(self):
        frame = bstp.Frame(can_id=0x321, data=b"\x01\x02\x03\x04", tx=True)
        self.device.bus_on()
        time.sleep(0.3)
        if self.peer:
            check("HW-07", "sync TX on normal bus",
                  self.device.send_frame(frame, sync=True, timeout=1.0))
        else:
            check("HW-07", "sync TX on normal bus", None, "no peer")
        self.device.bus_off()
        time.sleep(0.3)
        check("HW-07", "sync TX while offline",
              not self.device.send_frame(frame, sync=True, timeout=1.0))
        self.device.bus_on()
        time.sleep(0.4)

    def hw04(self):
        if not self.peer:
            check("HW-04", "Classic RX/TX", None, "no peer")
            return
        self.clear_frames()
        for _ in range(20):
            self.peer_send(0x123, bytes(range(8)))
        got = self.wait_count(0x123, 20, timeout=2.0, ide=False)
        check("HW-04", "peer -> device classic", got >= 20, f"{got}/20")
        self.receiver.clear()
        frame = bstp.Frame(can_id=0x321, data=bytes(range(8)), tx=True)
        ok = all(self.device.send_frame(frame, sync=True, timeout=1.0)
                 for _ in range(20))
        time.sleep(0.5)
        got = len(self.peer_frames(0x321))
        check("HW-04", "device -> peer classic", ok and got >= 20,
              f"sync={ok} got={got}/20")

    def hw05(self):
        if not self.peer:
            check("HW-05", "CAN-FD", None, "no peer")
            return
        ok = True
        for length in (12, 16, 32, 64):
            self.clear_frames()
            self.peer_send(0x322, bytes(range(length)), fd=True, brs=True)
            if not self.wait_count(0x322, 1, timeout=1.0):
                ok = False
            self.receiver.clear()
            frame = bstp.Frame(can_id=0x323,
                               data=bytes(range(length)), fd=True,
                               brs=True, tx=True)
            if not self.device.send_frame(frame, sync=True, timeout=1.0):
                ok = False
            time.sleep(0.1)
            if not self.peer_frames(0x323):
                ok = False
        self.clear_frames()
        self.peer_send(0x324, bytes(range(12)), fd=True, brs=False)
        no_brs = self.wait_count(0x324, 1, timeout=1.0) >= 1
        check("HW-05", "FD 12/16/32/64 + BRS/no-BRS", ok and no_brs,
              f"brs={ok} no_brs={no_brs}")

    def hw06(self):
        if not self.peer:
            check("HW-06", "identifier boundaries", None, "no peer")
            return
        cases = [(0x000, False), (0x7FF, False), (0x18FF1234, True)]
        ok = True
        for can_id, extended in cases:
            self.clear_frames()
            self.peer_send(can_id, bytes(8), extended=extended)
            if not self.wait_count(can_id, 1, timeout=1.0, ide=extended):
                ok = False
        invalid_std = not self.device.send_frames(
            [bstp.Frame(can_id=0x800, data=b"", tx=True)])
        invalid_ext = not self.device.send_frames(
            [bstp.Frame(can_id=0x20000000, data=b"", tx=True, ide=True)])
        check("HW-06", "ID boundaries + invalid rejected",
              ok and invalid_std and invalid_ext,
              f"rx={ok} std={invalid_std} ext={invalid_ext}")

    def hw11(self):
        if not self.peer:
            check("HW-11", "filters", None, "no peer")
            return
        self.device.set_filters(
            [bstp.FilterEntry(can_id=0x123, mask=0x7FF)],
            bstp.FilterTarget.SOFTWARE, bstp.FilterAction.ADD)
        self.clear_frames()
        before = self.device.filtered_frames
        for _ in range(10):
            self.peer_send(0x124, bytes(8))
        time.sleep(0.6)
        with self.frames_lock:
            delivered = sum(1 for frame in self.frames
                            if frame.can_id == 0x124)
        filtered = self.device.filtered_frames - before
        self.device.clear_software_filters()
        self.device.set_filters([], bstp.FilterTarget.HARDWARE,
                                bstp.FilterAction.CLEAR)
        check("HW-11", "software filter",
              delivered == 0 and filtered == 10,
              f"delivered={delivered} filtered={filtered}")
        self.device.set_filters([bstp.FilterEntry(can_id=0x123, mask=0x7FF)])
        time.sleep(0.2)
        self.clear_frames()
        for _ in range(10):
            self.peer_send(0x124, bytes(8))
        for _ in range(10):
            self.peer_send(0x123, bytes(8))
        time.sleep(0.6)
        with self.frames_lock:
            blocked = sum(1 for frame in self.frames if frame.can_id == 0x124)
            passed = sum(1 for frame in self.frames if frame.can_id == 0x123)
        check("HW-11", "hardware filter", blocked == 0 and passed >= 8,
              f"blocked={blocked} passed={passed}")
        self.device.set_filters([], bstp.FilterTarget.HARDWARE,
                                bstp.FilterAction.CLEAR)

    def hw12_13(self):
        group = E2EGroup("Guard", "11", data_id=0x123, data_id_mode=3)
        if not self.peer:
            check("HW-12", "E2E pre-TX", None, "no peer")
        else:
            echoes = []
            self.device.add_listener(
                lambda frames: echoes.extend(f for f in frames if f.tx))
            entry = bstp.E2EEntry(profile=11, counter_mod=15, byte_offset=0,
                                  data_length_bytes=8, data_id=0x123,
                                  counter_offset_bits=8, crc_offset_bits=0,
                                  data_id_mode=3, counter_bits=4,
                                  counter_init=0)
            uploaded = self.device.upload_e2e([entry])
            slot = self.device.add_cyc(
                bstp.Frame(can_id=0x456, data=bytes(8), tx=True), 20000,
                e2e_cfg_idx=0)
            time.sleep(0.5)
            self.device.remove_cyc(slot)
            time.sleep(0.2)
            ok = uploaded and len(echoes) >= 2
            for frame in echoes[:3]:
                crc_ok, _counter = group.check(frame.data)
                ok = ok and crc_ok
            check("HW-12", "E2E pre-TX", ok, f"echoes={len(echoes)}")

        good = bytearray(8)
        group.apply(good, 0)
        check("HW-13", "E2E good frame", group.check(bytes(good))[0])
        bad = bytearray(good)
        bad[0] ^= 0xFF
        check("HW-13", "E2E CRC error rejected", not group.check(bytes(bad))[0])

    def hw08(self, seconds: float):
        if not self.peer:
            check("HW-08", "cyclic 1/10/100 ms", None, "no peer")
            return
        for period_ms in (1, 10, 100):
            period_us = period_ms * 1000
            slot = self.device.add_cyc(
                bstp.Frame(can_id=0x220, data=bytes(8), fd=True, brs=True,
                           tx=True), period_us, precise=True)
            time.sleep(1.0)
            self.device.request_stat()
            time.sleep(0.2)
            before_stat = self.device.stat
            before_tx = before_stat.tx_frames
            before_miss = before_stat.cyc_miss
            before_fail = before_stat.tx_fail
            start = time.time()
            while time.time() - start < seconds:
                time.sleep(1.0)
            self.device.remove_cyc(slot)
            self.device.request_stat()
            self.wait_stat([bstp.Chn.CANFD_1],
                           {bstp.Chn.CANFD_1: before_stat},
                           min_advance_us=int(seconds * 1_000_000 * 0.95))
            stat = self.device.stat
            sent = stat.tx_frames - before_tx
            miss = stat.cyc_miss - before_miss
            tx_fail = stat.tx_fail - before_fail
            expected = seconds * 1000 / period_ms
            check("HW-08", f"cyclic {period_ms}ms",
                  miss == 0 and sent >= expected * 0.95,
                  f"sent={sent} expected~{expected:.0f} "
                  f"p99={stat.jitter_p99_us}us miss={miss} "
                  f"tx_fail={tx_fail}")

    def hw08_bidirectional(self, seconds: float, period_us: int = 1000,
                           dual: bool = True):
        label = f"{'dual' if dual else 'single'} {period_us / 1000:g}ms TX/RX"
        if not self.peer or not self.receiver:
            check("HW-08", label, None, "no peer")
            return
        if dual and not self.device.capabilities.is_present(bstp.Chn.CANFD_2):
            check("HW-08", label, None, "endpoint 3 absent")
            return

        endpoints = [(bstp.Chn.CANFD_1, 0, 0x230, 0x232)]
        if dual:
            endpoints.append((bstp.Chn.CANFD_2, 1, 0x231, 0x233))
        for channel, _peer_channel, _tx_id, _rx_id in endpoints:
            ack = self.device.set_canfd_config(bstp.CanFdConfig(
                channel=channel, arb_kbps=int(self.args.arb_kbps),
                data_kbps=int(self.args.data_kbps),
                ctrl_mode=bstp.CtrlMode.NORMAL), timeout=2.0)
            if ack is None or not ack.ok:
                check("HW-08", label, False,
                      f"endpoint {channel} config failed")
                return
            self.device.bus_on(channel)

        slots = []
        for channel, _peer_channel, tx_id, _rx_id in endpoints:
            slots.append(self.device.add_cyc(
                bstp.Frame(can_id=tx_id, data=bytes(8), chn=channel,
                           fd=True, brs=True, tx=True), period_us, precise=True))
        time.sleep(1.0)
        for channel, _peer_channel, _tx_id, _rx_id in endpoints:
            requested_at = time.monotonic()
            self.device.request_stat(channel)
            deadline = requested_at + 2.0
            while (self.device.stat_received_at.get(channel, 0.0) < requested_at
                   and time.monotonic() < deadline):
                time.sleep(0.01)

        before_stats = {
            channel: self.device.stats_by_channel[channel]
            for channel, _peer_channel, _tx_id, _rx_id in endpoints
        }
        before = {
            channel: (stat.tx_frames, stat.rx_frames,
                      stat.tx_fail, stat.cyc_miss)
            for channel, stat in before_stats.items()
        }
        self.clear_frames()
        self.receiver.clear()
        rx_stop = threading.Event()

        def send_rx(peer_channel, rx_id):
            next_due = time.monotonic()
            while not rx_stop.is_set():
                frame = self.peer.build_frame(
                    peer_channel, rx_id, bytes(8), fd=True, brs=True)
                self.peer.send(frame)
                next_due += period_us / 1_000_000.0
                delay = next_due - time.monotonic()
                if delay > 0:
                    rx_stop.wait(delay)
                else:
                    next_due = time.monotonic()

        rx_threads = [
            threading.Thread(target=send_rx, args=(peer_channel, rx_id),
                             name=f"hw08-rx-{rx_id:x}", daemon=True)
            for _channel, peer_channel, _tx_id, rx_id in endpoints
        ]
        for thread in rx_threads:
            thread.start()
        start = time.monotonic()
        while time.monotonic() - start < seconds:
            time.sleep(0.2)
        rx_stop.set()
        for thread in rx_threads:
            thread.join(timeout=1.0)
        for slot in slots:
            self.device.remove_cyc(slot)
        for channel, _peer_channel, _tx_id, _rx_id in endpoints:
            self.device.request_stat(channel)
        channels = [channel for channel, _peer_channel, _tx_id, _rx_id
                    in endpoints]
        self.wait_stat(channels, before_stats,
                       min_advance_us=int(seconds * 1_000_000 * 0.95))

        peer_deadline = time.monotonic() + 5.0
        previous_peer_counts = None
        stable_peer_polls = 0
        while time.monotonic() < peer_deadline:
            peer_snapshot = self.receiver.snapshot()
            peer_counts = {
                (channel, tx_id): sum(
                    frame.can_id == tx_id and frame.channel == peer_channel
                    for frame in peer_snapshot)
                for channel, peer_channel, tx_id, _rx_id in endpoints
            }
            sent_counts = {
                (channel, tx_id): (
                    self.device.stats_by_channel[channel].tx_frames -
                    before[channel][0])
                for channel, _peer_channel, tx_id, _rx_id in endpoints
            }
            if all(peer_counts[key] >= sent_counts[key] * 0.98
                   for key in peer_counts):
                break
            if peer_counts == previous_peer_counts:
                stable_peer_polls += 1
            else:
                stable_peer_polls = 0
            previous_peer_counts = peer_counts
            if stable_peer_polls >= 4:
                break
            time.sleep(0.05)

        drain_deadline = time.monotonic() + 20.0
        while time.monotonic() < drain_deadline:
            with self.frames_lock:
                delivered = sum(
                    frame.can_id == rx_id and frame.chn == channel
                    for channel, _peer_channel, _tx_id, rx_id in endpoints
                    for frame in self.frames)
            received = sum(
                self.device.stats_by_channel[channel].rx_frames -
                before[channel][1]
                for channel, _peer_channel, _tx_id, _rx_id in endpoints)
            if delivered >= received * 0.90:
                break
            time.sleep(0.05)
        time.sleep(0.2)

        peer_frames = self.receiver.snapshot()
        with self.frames_lock:
            app_frames = list(self.frames)
        expected = seconds * 1_000_000 / period_us
        details = []
        ok = True
        for channel, peer_channel, tx_id, rx_id in endpoints:
            stat = self.device.stats_by_channel[channel]
            tx_before, rx_before, fail_before, miss_before = before[channel]
            sent = stat.tx_frames - tx_before
            received = stat.rx_frames - rx_before
            tx_fail = stat.tx_fail - fail_before
            miss = stat.cyc_miss - miss_before
            peer_tx = sum(frame.can_id == tx_id and frame.channel == peer_channel
                          for frame in peer_frames)
            app_rx = sum(frame.can_id == rx_id and frame.chn == channel
                         for frame in app_frames)
            passed = (sent >= expected * 0.95 and
                      received >= expected * 0.95 and
                      peer_tx >= expected * 0.95 and
                      app_rx >= expected * 0.90 and
                      tx_fail == 0 and miss == 0)
            ok = ok and passed
            details.append(
                f"ep{channel} tx={sent} rx={received} "
                f"peer_tx={peer_tx} app_rx={app_rx} "
                f"miss={miss} fail={tx_fail} p99={stat.jitter_p99_us}us")
        detail = f"expected~{expected:.0f}/direction; " + "; ".join(details)
        if period_us < 1000:
            note("HW-08", f"{label}（极限工况，不作为验收项）", detail)
        else:
            check("HW-08", label, ok, detail)

    def hw09(self):
        slot = self.device.add_cyc(
            bstp.Frame(can_id=0x221, data=bytes(8), tx=True), 20000)
        time.sleep(1.5)
        active = self.device.stat.cyc_slots_active
        self.device.pause_cyc(slot)
        time.sleep(1.5)
        paused = self.device.stat.cyc_slots_active
        self.device.resume_cyc(slot)
        time.sleep(1.5)
        resumed = self.device.stat.cyc_slots_active
        self.device.remove_cyc(slot)
        time.sleep(1.5)
        removed = self.device.stat.cyc_slots_active
        check("HW-09", "pause/resume/delete",
              active >= 1 and paused == 0 and resumed >= 1 and removed == 0,
              f"{active}->{paused}->{resumed}->{removed}")

    def hw17(self):
        port = self.args.usb
        self.device.disconnect()
        time.sleep(0.5)
        self.device = Device.over_usb(port)
        ok = self.device.connect()
        if ok:
            self.device.add_listener(self._on_frames)
            time.sleep(0.5)
        check("HW-17", "host disconnect/reconnect", ok)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--usb", required=True)
    parser.add_argument("--peer", choices=("zqwl", "tosun"), default="zqwl")
    parser.add_argument("--peer-port", default="")
    parser.add_argument("--tosun-serial", default="")
    parser.add_argument("--tosun-sdk", default="")
    parser.add_argument("--arb-kbps", type=float, default=500.0)
    parser.add_argument("--data-kbps", type=float, default=2000.0)
    parser.add_argument("--arb-code", type=lambda v: int(v, 0), default=0x22)
    parser.add_argument("--data-code", type=lambda v: int(v, 0), default=0x00)
    parser.add_argument("--out", default="docs/evidence/0.4.5/hw")
    parser.add_argument("--expect-version", default="0.4.5")
    parser.add_argument("--cycle-seconds", type=float, default=60.0)
    parser.add_argument("--quick", action="store_true",
                        help="use 5 s instead of 60 s for HW-08")
    parser.add_argument("--no-peer", action="store_true")
    args = parser.parse_args(argv)

    os.makedirs(args.out, exist_ok=True)
    harness = Harness(args)
    try:
        if not harness.connect():
            check("HW-01", "device connect", False, args.usb)
        else:
            harness.hw01()
            harness.hw18()
            if not args.no_peer:
                harness.start_peer()
            harness.reset_data()
            harness.hw10()
            harness.hw07()
            harness.hw04()
            harness.hw05()
            harness.hw06()
            harness.hw11()
            harness.hw12_13()
            cycle_seconds = 5.0 if args.quick else args.cycle_seconds
            harness.hw08(cycle_seconds)
            harness.hw08_bidirectional(cycle_seconds, 1000, dual=True)
            harness.hw08_bidirectional(cycle_seconds, 500, dual=False)
            harness.hw08_bidirectional(cycle_seconds, 500, dual=True)
            harness.hw09()
            harness.hw17()
    finally:
        harness.close()

    # Cases that need physical actions or long soak are explicit BLOCKED here.
    for case, reason in (
        ("HW-02", "需要断开 OLED 的硬件；由人工用例执行"),
        ("HW-14", "需要同时采集串口/OLED 状态；由人工用例执行"),
        ("HW-15", "需要 Wi-Fi 客户端/LED 现场配置"),
        ("HW-16", "1h 长稳见 soak 结果；本脚本默认不跑"),
    ):
        if not any(item["case"] == case for item in RESULTS):
            check(case, "manual/blocked", None, reason)

    passed = sum(1 for item in RESULTS if item["status"] == "PASS")
    failed = sum(1 for item in RESULTS if item["status"] == "FAIL")
    blocked = sum(1 for item in RESULTS if item["status"] == "BLOCKED")
    info = sum(1 for item in RESULTS if item["status"] == "INFO")
    report = {
        "timestamp": datetime.now().isoformat(timespec="seconds"),
        "usb": args.usb,
        "peer": args.peer,
        "peer_port": args.peer_port,
        "tosun_serial": args.tosun_serial,
        "firmware": getattr(harness.device, "firmware_version", None),
        "results": RESULTS,
        "summary": {"pass": passed, "fail": failed, "blocked": blocked,
                    "info": info},
    }
    path = os.path.join(args.out, "hw_acceptance_031.json")
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(report, handle, ensure_ascii=False, indent=2)
    print(f"RESULT {passed} pass, {failed} fail, {blocked} blocked, "
          f"{info} info -> {path}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
