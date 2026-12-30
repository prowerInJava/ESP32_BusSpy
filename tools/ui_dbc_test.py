#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Visible Linux UI test for the ZCU_CANFD1 DBC file."""
from __future__ import annotations

import argparse
import atexit
import json
import os
import sys
import time
from pathlib import Path

_RESULTS = []
_SHOTS = []


def check(name, ok, detail=""):
    _RESULTS.append((name, bool(ok), detail))
    print(("[ok]   " if ok else "[FAIL] ") + name +
          (f"  {detail}" if detail else ""), flush=True)


def pump(window, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        window.update()
        time.sleep(0.03)


def shot(window, outdir, name):
    from PIL import ImageGrab
    window.update_idletasks()
    window.update()
    time.sleep(0.25)
    x, y = window.winfo_rootx(), window.winfo_rooty()
    box = (x, y, x + window.winfo_width(), y + window.winfo_height())
    kwargs = {}
    if sys.platform.startswith("linux"):
        kwargs["xdisplay"] = os.environ.get("DISPLAY", ":1")
    image = ImageGrab.grab(bbox=box, **kwargs)
    path = outdir / name
    image.save(path)
    _SHOTS.append((name, str(path)))
    print(f"[shot] {path} ({image.width}x{image.height})", flush=True)


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--dbc", default="/tmp/zcu_canfd1.dbc")
    parser.add_argument("--out", default="docs/images/test-2026-12-04-dbc")
    parser.add_argument("--signals", type=int, default=40)
    parser.add_argument("--expect-messages", type=int, default=None,
                        help="expected message count (default: any non-zero)")
    parser.add_argument("--expect-signals", type=int, default=None,
                        help="expected signal count (default: any non-zero)")
    parser.add_argument("--keep", action="store_true",
                        help="leave the window open for manual inspection")
    parser.add_argument("--usb",
                        help="use a real ESP32 port instead of the mock device")
    args = parser.parse_args(argv)

    from BusSpyTool.ui.main_window import MainWindow, CONN_MOCK
    from BusSpyTool.core.mock import MockDevice
    from BusSpyTool.ui.send_page import SendEntry
    from BusSpyTool.ui.signal_editor import SignalEditorDialog

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    window = MainWindow()
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 0.8)

    db = window.databases.add(args.dbc)
    window._reload_db_tree()
    check("DBC 加载", db.load_error is None, db.load_error or "")
    message_count = len(db.messages)
    signal_count = sum(len(m.signals) for m in db.messages)
    check("DBC 报文数量",
          message_count > 0 and (args.expect_messages is None or
                                 message_count == args.expect_messages),
          str(message_count))
    check("DBC 信号数量",
          signal_count > 0 and (args.expect_signals is None or
                                signal_count == args.expect_signals),
          str(signal_count))
    check("DBC native 后端", db._backend == "native", db._backend)

    # Use a real ESP32 when requested; otherwise feed DB-defined traffic
    # through the mock device for a no-hardware UI smoke test.
    if args.usb:
        from BusSpyTool.core.device import Device
        device = Device.over_usb(args.usb)
        if not device.connect():
            raise SystemExit(f"cannot connect {args.usb}")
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
        device.add_listener(window.buffer.extend)
        for callback in window._frame_listeners:
            device.add_listener(callback)
        window.device = device
        window.conn_mode.set("USB (CDC)")
        window.target_var.set(args.usb)
        window.connect_btn.configure(state="disabled")
        window.disconnect_btn.configure(state="normal")
        window.status_conn.configure(
            text=f"已连接  {device.description}", bootstyle="success")
    else:
        device = MockDevice(frame_rate=400)
        device.load_traffic(db.messages, limit=80)
        device.add_listener(window.buffer.extend)
        for callback in window._frame_listeners:
            device.add_listener(callback)
        device.connect()
        window.device = device
        window.conn_mode.set(CONN_MOCK)
        window._on_conn_mode()
        window.connect_btn.configure(state="disabled")
        window.disconnect_btn.configure(state="normal")
        window.status_conn.configure(text="已连接  模拟设备", bootstyle="success")
    pump(window, 3.0 if args.usb else 1.5)

    window.notebook.select(0)
    pump(window, 0.5)
    shot(window, outdir, "01_trace.png")
    check("Trace 有报文", len(window.buffer.aggregates()) > 0,
          f"{len(window.buffer.aggregates())} aggregates")
    trace = window._pages["trace"]
    trace_types = {
        trace.tree.set(iid, "type")
        for iid in trace.tree.get_children()
        if trace.tree.set(iid, "type")
    }
    check("Trace 显示帧类型",
          "type" in trace.tree["columns"]
          and bool(trace_types)
          and trace_types <= {"CAN", "CAN-FD", "CAN-FD/BRS", "CAN-FD/ESI",
                              "CAN-FD/BRS/ESI", "RTR", "ERR"},
          str(sorted(trace_types)))

    send = window._pages["send"]
    check("发送页冷启动默认不预置可发送帧",
          not send.id_var.get().strip()
          and not send.data_var.get().strip()
          and not send.fd_var.get()
          and not send.brs_var.get()
          and send.period_var.get() == "0",
          f"id={send.id_var.get()!r}, data={send.data_var.get()!r}, "
          f"fd={send.fd_var.get()}, brs={send.brs_var.get()}")

    # Add a representative spread of DBC signals to the live signal table.
    picks = []
    for info in db.messages:
        for signal in info.signals:
            if len(picks) >= args.signals:
                break
            picks.append((info, signal))
        if len(picks) >= args.signals:
            break
    signal_page = window._pages["signal"]
    signal_page._add_items(picks)
    window.notebook.select(3)
    pump(window, 1.0)
    signal_page.refresh()
    check("信号页添加信号", len(signal_page.items) == len(picks),
          f"{len(signal_page.items)} items")
    shot(window, outdir, "02_signals.png")

    # Pick a DBC message and edit one signal in the dialog.
    window.notebook.select(2)
    tx_info = next((info for info in db.messages if info.signals), None)
    check("可选 TX 报文", tx_info is not None, tx_info.name if tx_info else "")
    if tx_info is not None:
        values = {s.name: 0 for s in tx_info.signals}
        raw = db.encode(tx_info.name, values)
        check("DBC 原生编码", raw is not None,
              f"{len(raw)} bytes" if raw else "None")
        if raw is not None:
            decoded = db.decode(tx_info, raw)
            check("DBC 原生解码", decoded is not None,
                  f"{len(decoded)} signals" if decoded else "None")
            send._current_message = tx_info
            send._bind_physical_channel()
            send.id_var.set(f"{tx_info.frame_id:X}")
            send.ext_var.set(tx_info.is_extended)
            send.fd_var.set(tx_info.is_fd)
            send.brs_var.set(tx_info.is_fd)
            send.data_var.set(" ".join(f"{b:02X}" for b in raw))
            send.name_var.set(tx_info.name)
            send.period_var.set("20")
            send._add_entry()
            stored_entry = send.to_config()[0]
            restored_entry = SendEntry.from_config(stored_entry)
            check("发送项保留数据库身份",
                  stored_entry["database"] == os.path.abspath(db.path)
                  and restored_entry.database_path
                  == os.path.abspath(db.path)
                  and restored_entry.message_name == tx_info.name,
                  str(stored_entry))
            pump(window, 0.5)
            shot(window, outdir, "03_send.png")
            dialog = SignalEditorDialog(window, window, tx_info, raw)
            pump(window, 0.5)
            shot(dialog, outdir, "04_signal_editor.png")
            dialog.destroy()

    # Exercise the DBC tree screenshot separately.
    window.notebook.select(0)
    pump(window, 0.3)
    shot(window, outdir, "05_dbc_tree.png")

    if args.usb:
        check("final baseline reset", restore_baseline())
    result = {
        "dbc": args.dbc,
        "source": ("usb " + args.usb) if args.usb else "mock",
        "results": [{"name": n, "ok": ok, "detail": d}
                    for n, ok, d in _RESULTS],
        "screenshots": [{"name": n, "path": p} for n, p in _SHOTS],
    }
    Path("/tmp/busspy_ui_dbc_results.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    if args.keep:
        window.notebook.select(3)
        window.lift()
        print("窗口保持打开；关闭窗口结束测试", flush=True)
        window.mainloop()
    device.disconnect()
    window.destroy()
    failed = [n for n, ok, _ in _RESULTS if not ok]
    print(f"RESULT {len(_RESULTS)-len(failed)}/{len(_RESULTS)} passed", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
