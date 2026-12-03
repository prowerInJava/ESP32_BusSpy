#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Windows-side app/ESP32 E2E cyclic test.

The app is visible, loads the ARXML project, connects the ESP32 over USB CDC
COM, starts one BCM E2E cyclic frame, changes a signal value every second, and
checks the ADCU E2E frames sent by the Linux USBCANFD peer.
"""
from __future__ import annotations

import argparse
import json
import time
from pathlib import Path

from BusSpyTool.ui.main_window import MainWindow, CONN_USB


def pump(window, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        window.update()
        time.sleep(0.03)


def mutable_signal(info):
    candidates = [signal for signal in info.signals
                  if signal.length > 1 and "Chks" not in signal.name
                  and "Cntr" not in signal.name]
    if not candidates:
        return None
    return max(candidates,
               key=lambda signal: (signal.maximum or 0, signal.length))


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", default=r"D:\code_hub\ESP32_BusSpy\test_windows.bsp")
    parser.add_argument("--port", default="COM7")
    parser.add_argument("--duration", type=float, default=120.0)
    parser.add_argument("--report", default=r"C:\Users\an.xian\AppData\Local\Temp\windows_e2e_app.json")
    args = parser.parse_args(argv)

    window = MainWindow()
    window.open_project_on_start(args.project)
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 1.0)
    db = window.databases.databases[0]
    if db.load_error:
        raise SystemExit("ARXML load failed: " + db.load_error)

    window.conn_mode.set(CONN_USB)
    window._on_conn_mode()
    window._refresh_targets()
    target = next((name for name in window._port_map
                   if args.port.upper() in name.upper()), None)
    if target is None:
        raise SystemExit(f"{args.port} not found; ports={list(window._port_map)}")
    window.target_var.set(target)
    window.connect()
    pump(window, 0.8)
    if window.device is None:
        raise SystemExit("ESP32 connect failed")

    send = window._pages["send"]
    tx_candidates = [info for info in db.messages
                     if db.message_is_tx(info)
                     and info.name in window.e2e_configs and info.signals]
    peer_candidates = [info for info in db.messages
                       if not db.message_is_tx(info)
                       and info.name in window.e2e_configs and info.signals]
    if not tx_candidates or not peer_candidates:
        raise SystemExit("no E2E candidates")
    tx_info = tx_candidates[0]
    peer_info = peer_candidates[0]
    tx_cfg = window.e2e_configs[tx_info.name]
    peer_cfg = window.e2e_configs[peer_info.name]
    tx_signal = mutable_signal(tx_info)
    peer_signal = mutable_signal(peer_info)

    values = {signal.name: 0 for signal in tx_info.signals}
    raw = db.encode(tx_info.name, values)
    if raw is None:
        raise SystemExit("encode failed")
    send._current_message = tx_info
    send._bind_physical_channel()
    send.id_var.set(f"{tx_info.frame_id:X}")
    send.ext_var.set(tx_info.is_extended)
    send.fd_var.set(tx_info.is_fd)
    send.brs_var.set(tx_info.is_fd)
    send.data_var.set(" ".join(f"{byte:02X}" for byte in raw))
    send.name_var.set(tx_info.name)
    send.period_var.set("20")
    send._update_e2e_label()
    send._add_entry()
    iid = send.tree.get_children()[-1]
    send.tree.selection_set(iid)
    send._start(iid)
    entry = send.entries[iid]
    pump(window, 0.5)

    stats = {
        "tx_frame": tx_info.name, "tx_id": tx_info.frame_id,
        "peer_frame": peer_info.name, "peer_id": peer_info.frame_id,
        "e2e_tx_groups": len(tx_cfg.groups),
        "e2e_peer_groups": len(peer_cfg.groups),
        "tx_values": [], "peer_frames": 0, "peer_crc_ok": 0,
        "peer_crc_fail": 0, "peer_counter_jumps": 0,
        "peer_values": [], "errors": [],
    }
    last_peer_counter = None
    start = time.monotonic()
    next_change = start + 1.0
    while time.monotonic() - start < args.duration:
        window.update()
        now = time.monotonic()
        if now >= next_change:
            tick = int(now - start)
            if tx_signal is not None:
                base = int(tx_signal.minimum) if tx_signal.minimum is not None else 0
                top = (int(tx_signal.maximum) if tx_signal.maximum is not None
                       else (1 << max(1, tx_signal.length)) - 1)
                span = max(1, top - base + 1)
                value = base + tick % span
                values[tx_signal.name] = value
                stats["tx_values"].append(value)
            raw = db.encode(tx_info.name, values)
            if raw is not None:
                entry.frame.data = raw
            next_change += 1.0

        for agg in window.buffer.aggregates():
            if agg.last is None:
                continue
            if (agg.can_id != peer_info.frame_id or
                    agg.ide != peer_info.is_extended):
                continue
            frame = agg.last
            stats["peer_frames"] += 1
            results = peer_cfg.check(frame.data)
            ok = all(item[1] for item in results)
            if ok:
                stats["peer_crc_ok"] += 1
            else:
                stats["peer_crc_fail"] += 1
            counter = next((item[2] for item in results
                            if item[2] is not None), None)
            if counter is not None:
                if (last_peer_counter is not None and
                        counter != (last_peer_counter + 1) % 15):
                    stats["peer_counter_jumps"] += 1
                last_peer_counter = counter
            if peer_signal is not None:
                decoded = db.decode(peer_info, frame.data) or {}
                value = decoded.get(peer_signal.name)
                if value is not None:
                    stats["peer_values"].append(value)
        time.sleep(0.05)

    send._stop(iid)
    pump(window, 0.5)
    stats["elapsed_s"] = time.monotonic() - start
    stats["tx_sent"] = entry.sent
    stats["tx_signal"] = tx_signal.name if tx_signal else ""
    stats["peer_signal"] = peer_signal.name if peer_signal else ""
    Path(args.report).write_text(
        json.dumps(stats, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: v for k, v in stats.items()
                      if k not in ("tx_values", "peer_values")},
                     ensure_ascii=False, indent=2))
    window.disconnect()
    pump(window, 0.3)
    window.destroy()
    return 0 if stats["peer_crc_fail"] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
