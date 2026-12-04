#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Send several ARXML ZCU frames through a ZQWL USBCANFD peer."""
from __future__ import annotations

import argparse
import time

from BusSpyTool.core.database import CanDatabase
from BusSpyTool.tools.zqwl_peer import ZqwlPeer


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--arxml", default="/tmp/busspy_test.arxml")
    parser.add_argument("--channel", default="ZCU_CANFD1")
    parser.add_argument("--node", default="BCM")
    parser.add_argument("--port", default="/dev/ttyACM0")
    parser.add_argument("--messages", type=int, default=20)
    parser.add_argument("--period-ms", type=float, default=50.0)
    parser.add_argument("--duration", type=float, default=60.0)
    args = parser.parse_args()

    db = CanDatabase(args.arxml)
    if not db.load():
        raise SystemExit(db.load_error or "ARXML load failed")
    db.set_selection(args.channel, {args.node})
    pool = [m for m in db.messages if not db.message_is_tx(m) and m.signals]
    if not pool:
        pool = [m for m in db.messages if m.signals]
    messages = pool[:args.messages]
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
                for info in messages:
                    values = {}
                    for sig in info.signals:
                        low = sig.minimum if sig.minimum is not None else 0
                        values[sig.name] = low
                    for sig in info.signals:
                        if "Chks" in sig.name or "Cntr" in sig.name:
                            continue
                        low = sig.minimum if sig.minimum is not None else 0
                        high = sig.maximum if sig.maximum is not None else low + 15
                        if sig.length > 0:
                            high = min(high, (1 << sig.length) - 1)
                        if high < low:
                            high = low
                        values[sig.name] = low + (tick % max(1, int(high - low + 1)))
                        break
                    raw = db.encode(info.name, values)
                    if raw is None:
                        continue
                    cfg = db.e2e_configs.get(info.name)
                    if cfg is not None:
                        raw = cfg.apply(raw)
                    fd = bool(info.is_fd or len(raw) > 8)
                    peer.send(peer.build_frame(
                        0, info.frame_id, raw, fd=fd, brs=fd,
                        extended=info.is_extended))
                    sent += 1
                next_due += period
                if next_due < now:
                    next_due = now + period
            for _frame in peer.poll():
                pass
            time.sleep(0.001)
    finally:
        peer.close()
    print(f"sent {sent} frames across {len(messages)} ARXML messages")


if __name__ == "__main__":
    main()
