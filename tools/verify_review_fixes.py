#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Bench verification for the 2026-12-03 review fixes.

Checks:
- HELLO advertises the RX_SEQ capability;
- hardware RX timestamps are monotonic and roughly match the peer period;
- STAT reports rx_drop and estimated bus load;
- cyclic TX reports non-zero p99 jitter;
- BUS_OFF returns CTRL_ACK, stops TX, BUS_ON recovers;
- RESET returns CTRL_ACK and clears counters/cyclic slots.

Example:
    python3 tools/verify_review_fixes.py --esp /dev/ttyACM1 \
        --peer /dev/ttyACM0
"""
from __future__ import annotations

import argparse
import atexit
import signal
import statistics
import subprocess
import sys
import time
from pathlib import Path
from typing import List

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT.parent))

from BusSpyTool.core import bstp  # noqa: E402
from BusSpyTool.core.bstp import Chn, Frame  # noqa: E402
from BusSpyTool.core.device import Device  # noqa: E402

FAILS: List[str] = []


def check(name: str, condition: bool, detail: str = "") -> None:
    print(f"  [{'ok' if condition else 'FAIL'}] {name}"
          f"{('  ' + detail) if detail else ''}")
    if not condition:
        FAILS.append(name)


def wait_for(predicate, timeout: float = 2.0) -> bool:
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if predicate():
            return True
        time.sleep(0.02)
    return predicate()


def start_peer(port: str, period_ms: int = 20,
               count: int = 400) -> subprocess.Popen:
    cmd = [
        sys.executable, str(ROOT / "tools" / "zqwl_peer.py"),
        "--port", port, "--channel", "0", "--mode", "send", "--start",
        "--id", "0x322", "--fd", "--brs", "--dlc", "64",
        "--count", str(count), "--period-ms", str(period_ms),
    ]
    print("peer:", " ".join(cmd))
    return subprocess.Popen(cmd, cwd=str(ROOT))


def stop_peer(proc: subprocess.Popen) -> None:
    if proc.poll() is None:
        # SIGINT lets the peer's finally block close the serial port cleanly;
        # SIGTERM can leave the adapter configured mid-transfer.
        proc.send_signal(signal.SIGINT)
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--esp", default="/dev/ttyACM0")
    parser.add_argument("--peer", default="/dev/ttyACM0")
    args = parser.parse_args()

    received: List[Frame] = []
    batches: List[int] = []
    device = Device.over_usb(args.esp)
    check("connect", device.connect(), device.description)
    baseline_pending = True

    def restore_baseline():
        nonlocal baseline_pending
        if not baseline_pending:
            return True
        ok = device.reset_to_baseline()
        print(f"BASELINE {ok}", flush=True)
        if ok:
            baseline_pending = False
        return ok

    atexit.register(restore_baseline)

    def on_frames(frames: List[Frame]) -> None:
        matching = [f for f in frames
                    if f.chn == Chn.CANFD_1 and f.can_id == 0x322]
        if matching:
            batches.append(len(matching))
            received.extend(matching)

    device.add_listener(on_frames)
    check("HELLO advertises RX_SEQ", device._rx_seq_capable)

    # Start from clean counters; a previous burst test may have left rx_drop.
    device.reset()
    check("initial RESET ack",
          wait_for(lambda: device.last_ctrl_ack == (bstp.Ctrl.RESET, 0),
                   timeout=2.0), str(device.last_ctrl_ack))
    time.sleep(0.3)

    peer = start_peer(args.peer)
    try:
        # The USBCANFD needs a moment to apply CAN_PARAM before it sends.
        deadline = time.monotonic() + 6.0
        while not received and time.monotonic() < deadline:
            time.sleep(0.05)
        time.sleep(2.0)
    finally:
        stop_peer(peer)

    check("peer frames received", len(received) >= 80, str(len(received)))
    if received:
        ts = [f.ts_us for f in received]
        check("timestamps monotonic", all(b > a for a, b in zip(ts, ts[1:])),
              f"{ts[0]} -> {ts[-1]}")
        deltas = [(b - a) / 1000.0 for a, b in zip(ts, ts[1:])]
        median = statistics.median(deltas) if deltas else 0.0
        check("timestamp delta near 20 ms", 15.0 <= median <= 25.0,
              f"median {median:.2f} ms")
        check("FD/BRS/64 bytes",
              all(f.fd and f.brs and len(f.data) == 64 for f in received))
        check("RX sequence has no gaps", device.counters.seq_gaps == 0,
              str(device.counters.seq_gaps))

    wait_for(lambda: device.stat.uptime_us > 0, 2.0)
    check("STAT rx_drop is 0", device.stat.rx_drop == 0,
          str(device.stat.rx_drop))
    check("STAT bus load estimated > 0",
          device.stat.bus_load_permille > 0,
          str(device.stat.bus_load_permille))

    cyc = Frame(can_id=0x123, data=bytes(8), chn=Chn.CANFD)
    device.add_cyc(cyc, period_us=10_000)
    time.sleep(1.5)
    check("cyclic slot active", device.stat.cyc_slots_active == 1,
          str(device.stat.cyc_slots_active))
    check("p99 jitter measured", device.stat.jitter_p99_us > 0,
          str(device.stat.jitter_p99_us))
    check("cyclic miss is 0", device.stat.cyc_miss == 0,
          str(device.stat.cyc_miss))

    fail_before = device.stat.tx_fail
    device.bus_off()
    check("BUS_OFF ack",
          wait_for(lambda: device.last_ctrl_ack == (bstp.Ctrl.BUS_OFF, 0)),
          str(device.last_ctrl_ack))
    device.send_frame(Frame(can_id=0x124, data=b"\x01", chn=Chn.CANFD))
    time.sleep(1.2)
    check("TX rejected while offline", device.stat.tx_fail > fail_before,
          f"{fail_before} -> {device.stat.tx_fail}")

    device.bus_on()
    check("BUS_ON ack",
          wait_for(lambda: device.last_ctrl_ack == (bstp.Ctrl.BUS_ON, 0)),
          str(device.last_ctrl_ack))

    device.reset()
    check("RESET ack",
          wait_for(lambda: device.last_ctrl_ack == (bstp.Ctrl.RESET, 0)),
          str(device.last_ctrl_ack))
    time.sleep(1.2)
    check("RESET clears cyclic slots", device.stat.cyc_slots_active == 0,
          str(device.stat.cyc_slots_active))
    check("RESET clears TX count", device.stat.tx_frames == 0,
          str(device.stat.tx_frames))

    # Burst batching: 1 ms peer period lets the RX task accumulate frames.
    batches.clear()
    burst = start_peer(args.peer, period_ms=1, count=3000)
    try:
        time.sleep(4.0)
    finally:
        stop_peer(burst)
    check("RX batching active", bool(batches) and max(batches) >= 2,
          f"max {max(batches) if batches else 0} frames/packet")
    check("burst keeps RX sequence clean", device.counters.seq_gaps == 0,
          str(device.counters.seq_gaps))

    check("final baseline reset", restore_baseline())
    device.disconnect()
    print()
    if FAILS:
        print(f"FAILED: {len(FAILS)} check(s): {', '.join(FAILS)}")
        return 1
    print("all review-fix checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
