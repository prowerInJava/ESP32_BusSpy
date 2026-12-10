#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Send several DBC-defined frames through a ZQWL USBCANFD peer."""
from __future__ import annotations

import argparse
import time

import cantools

from BusSpyTool.tools.zqwl_peer import ZqwlPeer


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dbc", default="/tmp/zcu_canfd1.dbc")
    parser.add_argument("--port", default="/dev/ttyACM0")
    parser.add_argument("--messages", type=int, default=20)
    parser.add_argument("--period-ms", type=float, default=50.0)
    parser.add_argument("--duration", type=float, default=60.0)
    args = parser.parse_args()

    db = cantools.database.load_file(args.dbc, strict=False)
    messages = [m for m in db.messages if m.length <= 64][:args.messages]
    if not messages:
        raise SystemExit("no DBC messages")
    peer = ZqwlPeer(args.port)
    peer.set_can_param(0, 0x22, 0x00)
    peer.start([0])
    time.sleep(0.2)
    start = time.monotonic()
    tick = 0
    sent = 0
    next_due = start
    period = max(args.period_ms, 10.0) / 1000.0
    try:
        while time.monotonic() - start < args.duration:
            now = time.monotonic()
            if now >= next_due:
                tick += 1
                for msg in messages:
                    values = {}
                    for sig in msg.signals:
                        values[sig.name] = (sig.minimum
                                            if sig.minimum is not None else 0)
                    for sig in msg.signals:
                        if "Chks" not in sig.name and "Cntr" not in sig.name:
                            low = sig.minimum if sig.minimum is not None else 0
                            high = sig.maximum if sig.maximum is not None else low + 15
                            if high < low:
                                high = low
                            values[sig.name] = low + (tick % max(1, int(high - low + 1)))
                            break
                    try:
                        raw = db.encode_message(msg.name, values)
                    except Exception:
                        continue
                    fd = bool(getattr(msg, "is_fd", False) or len(raw) > 8)
                    peer.send(peer.build_frame(
                        0, msg.frame_id, raw, fd=fd, brs=fd,
                        extended=msg.is_extended_frame))
                    sent += 1
                next_due += period
                if next_due < now:
                    next_due = now + period
            for _frame in peer.poll():
                pass
            time.sleep(0.001)
    finally:
        peer.close()
    print(f"sent {sent} frames across {len(messages)} DBC messages")


if __name__ == "__main__":
    main()
