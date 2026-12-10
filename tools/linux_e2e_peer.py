#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Linux USBCANFD peer: send/validate E2E frames against the Windows app.

Run this on the Linux workstation with the ZQWL USBCANFD connected.  It sends
one ADCU E2E frame cyclically and validates the BCM frames received from the
ESP32/Windows app.  Both the sent and received frames use the E2E groups parsed
from the same ARXML that the app uses.
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

from BusSpyTool.core.database import CanDatabase
from BusSpyTool.tools.zqwl_peer import ZqwlPeer


def pick_signals(info):
    """Return a mutable numeric signal (not CRC/counter)."""
    candidates = [signal for signal in info.signals
                  if "Chks" not in signal.name
                  and "Cntr" not in signal.name and signal.length > 1]
    if not candidates:
        return None
    return max(candidates,
               key=lambda signal: (signal.maximum or 0, signal.length))


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", default="/dev/ttyACM0")
    parser.add_argument("--arxml", default="/tmp/busspy_test.arxml")
    parser.add_argument("--channel", default="ChassisCANFD1")
    parser.add_argument("--node", default="BCM")
    parser.add_argument("--period-ms", type=float, default=20.0)
    parser.add_argument("--duration", type=float, default=120.0)
    parser.add_argument("--report", default="/tmp/linux_e2e_peer.json")
    args = parser.parse_args(argv)

    db = CanDatabase(args.arxml)
    if not db.load():
        print("ARXML load failed:", db.load_error, file=sys.stderr)
        return 2
    db.set_selection(args.channel, {args.node})
    recv_candidates = [info for info in db.messages
                       if db.message_is_tx(info)
                       and info.name in db.e2e_configs and info.signals]
    send_candidates = [info for info in db.messages
                       if not db.message_is_tx(info)
                       and info.name in db.e2e_configs and info.signals]
    if not recv_candidates or not send_candidates:
        print("no E2E candidates: recv=%d send=%d" %
              (len(recv_candidates), len(send_candidates)), file=sys.stderr)
        return 2
    recv_info = recv_candidates[0]
    send_info = send_candidates[0]
    recv_cfg = db.e2e_configs[recv_info.name]
    send_cfg = db.e2e_configs[send_info.name]
    recv_signal = pick_signals(recv_info)
    send_signal = pick_signals(send_info)
    print(f"recv BCM {recv_info.name} 0x{recv_info.frame_id:X} "
          f"groups={len(recv_cfg.groups)}", flush=True)
    print(f"send ADCU {send_info.name} 0x{send_info.frame_id:X} "
          f"groups={len(send_cfg.groups)}", flush=True)

    peer = ZqwlPeer(args.port)
    stats = {
        "recv_frames": 0, "recv_crc_ok": 0, "recv_crc_fail": 0,
        "recv_counter_jumps": 0, "send_frames": 0,
        "recv_signal_values": [], "send_signal_values": [],
        "errors": [],
    }
    last_recv_counter = None
    start = time.monotonic()
    next_due = start
    next_report = start + 2.0
    tick = 0
    period = max(args.period_ms, 1.0) / 1000.0
    try:
        peer.set_can_param(0, 0x22, 0x00)
        peer.start([0])
        time.sleep(0.2)
        while True:
            now = time.monotonic()
            if now - start >= args.duration:
                break
            if now >= next_due:
                tick += 1
                values = {signal.name: 0 for signal in send_info.signals}
                if send_signal is not None:
                    base = int(send_signal.minimum) if send_signal.minimum is not None else 0
                    top = (int(send_signal.maximum) if send_signal.maximum is not None
                       else (1 << max(1, send_signal.length)) - 1)
                    span = max(1, top - base + 1)
                    shown = base + tick % span
                    values[send_signal.name] = shown
                    stats["send_signal_values"].append(shown)
                raw = db.encode(send_info.name, values)
                if raw is None:
                    stats["errors"].append("encode send failed")
                else:
                    protected = send_cfg.apply(raw)
                    wire = peer.build_frame(
                        0, send_info.frame_id, protected,
                        fd=send_info.is_fd, brs=send_info.is_fd,
                        extended=send_info.is_extended)
                    peer.send(wire)
                    stats["send_frames"] += 1
                next_due += period
                if next_due < now:
                    next_due = now + period

            for frame in peer.poll():
                if (frame.can_id != recv_info.frame_id or
                        frame.extended != recv_info.is_extended):
                    continue
                stats["recv_frames"] += 1
                results = recv_cfg.check(frame.data)
                ok = all(item[1] for item in results)
                if ok:
                    stats["recv_crc_ok"] += 1
                else:
                    stats["recv_crc_fail"] += 1
                counter = next((item[2] for item in results
                                if item[2] is not None), None)
                if counter is not None:
                    if (last_recv_counter is not None and
                            counter != (last_recv_counter + 1) % 15):
                        stats["recv_counter_jumps"] += 1
                    last_recv_counter = counter
                decoded = db.decode(recv_info, frame.data) or {}
                if recv_signal is not None:
                    value = decoded.get(recv_signal.name)
                    if value is not None:
                        stats["recv_signal_values"].append(value)

            now = time.monotonic()
            if now >= next_report:
                elapsed = now - start
                print(f"[{elapsed:6.1f}s] sent={stats['send_frames']} "
                      f"recv={stats['recv_frames']} "
                      f"crc_ok={stats['recv_crc_ok']} "
                      f"crc_fail={stats['recv_crc_fail']} "
                      f"counter_jumps={stats['recv_counter_jumps']}",
                      flush=True)
                next_report = now + 2.0
            time.sleep(0.001)
    except Exception as error:
        stats["errors"].append(f"{type(error).__name__}: {error}")
        raise
    finally:
        peer.close()
        elapsed = max(time.monotonic() - start, 1e-9)
        stats["elapsed_s"] = elapsed
        stats["send_rate"] = stats["send_frames"] / elapsed
        stats["recv_rate"] = stats["recv_frames"] / elapsed
        stats["recv_info"] = recv_info.name
        stats["send_info"] = send_info.name
        stats["recv_signal"] = recv_signal.name if recv_signal else ""
        stats["send_signal"] = send_signal.name if send_signal else ""
        Path(args.report).write_text(
            json.dumps(stats, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps({k: v for k, v in stats.items()
                          if k not in ("recv_signal_values",
                                       "send_signal_values")},
                         ensure_ascii=False, indent=2), flush=True)
    return 0 if stats["recv_crc_fail"] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
