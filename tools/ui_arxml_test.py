#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Visible Linux UI test for ARXML ZCU_CANFD1 with a real ESP32."""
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
    kwargs = {"xdisplay": os.environ.get("DISPLAY", ":1")} if \
        sys.platform.startswith("linux") else {}
    image = ImageGrab.grab(bbox=box, **kwargs)
    path = outdir / name
    image.save(path)
    _SHOTS.append((name, str(path)))
    print(f"[shot] {path} ({image.width}x{image.height})", flush=True)


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--arxml", default="/tmp/busspy_test.arxml")
    parser.add_argument("--channel", default="ZCU_CANFD1")
    parser.add_argument("--node", default="BCM")
    parser.add_argument("--usb", default="/dev/ttyACM0")
    parser.add_argument("--mock", action="store_true",
                        help="use the mock device instead of real hardware")
    parser.add_argument("--out", default="docs/images/test-2026-12-04-arxml-real")
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args(argv)

    from BusSpyTool.ui.main_window import MainWindow
    from BusSpyTool.core.device import Device
    from BusSpyTool.ui.signal_editor import SignalEditorDialog

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    window = MainWindow()
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 0.8)

    db = window.databases.add(args.arxml, channel=args.channel,
                              nodes={args.node})
    window._reload_db_tree()
    check("ARXML 加载", db.load_error is None, db.load_error or "")
    check("ARXML 通道", db.active_channel == args.channel,
          str(db.active_channel))
    check("ARXML 节点", args.node in db.simulated_nodes,
          str(sorted(db.simulated_nodes)))
    check("ARXML E2E 自动解析", bool(db.e2e_configs),
          f"{len(db.e2e_configs)} messages")
    check("ARXML 当前通道报文", len(db.messages) > 0,
          f"{len(db.messages)} messages")

    if args.mock:
        from BusSpyTool.core.mock import MockDevice
        device = MockDevice(frame_rate=200)
        device.load_traffic(db.messages, limit=80)
        if not device.connect():
            raise SystemExit("cannot start mock device")
    else:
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
    window.conn_mode.set("模拟设备" if args.mock else "USB (CDC)")
    if not args.mock:
        window.target_var.set(args.usb)
    window.connect_btn.configure(state="disabled")
    window.disconnect_btn.configure(state="normal")
    window._apply_capabilities(device.capabilities)
    window.status_conn.configure(
        text=f"已连接  {getattr(device, 'description', '模拟设备')}",
        bootstyle="success")
    pump(window, 3.0)

    window.notebook.select(0)
    pump(window, 0.5)
    shot(window, outdir, "01_trace.png")
    check("Trace 收到 ARXML 帧", len(window.buffer.aggregates()) > 0,
          f"{len(window.buffer.aggregates())} aggregates")

    window.notebook.select(3)
    pump(window, 1.5)
    signal_page = window._pages["signal"]
    signal_page.refresh()
    check("信号页默认不自动铺开全部信号",
          len(signal_page.items) == 0,
          f"{len(signal_page.items)} signals")
    rx_messages = signal_page._current_rx_messages()
    check("快速选择源仅包含当前通道 RX 报文",
          bool(rx_messages) and all(
              message.channel == args.channel
              and db.message_is_rx(message)
              for message in rx_messages),
          f"{len(rx_messages)} messages")
    if rx_messages:
        message = rx_messages[0]
        signal_page._add_items([(message, message.signals[0])])
    loaded_items = list(signal_page.items.values())
    check("监视列表只加入主动选择的信号",
          len(loaded_items) == 1
          and loaded_items[0].message in rx_messages,
          f"{len(loaded_items)} selected signal")
    shot(window, outdir, "02_signals.png")

    # Select an E2E TX message; this exercises the ARXML E2E label/editor.
    candidates = [info for info in db.messages
                  if db.message_is_tx(info) and info.name in window.e2e_configs
                  and info.signals]
    check("E2E TX 报文", bool(candidates),
          candidates[0].name if candidates else "none")
    if candidates:
        info = candidates[0]
        send = window._pages["send"]
        window.notebook.select(2)
        send._apply_picked(info)
        send._update_e2e_label()
        pump(window, 0.4)
        check("E2E 标签", "未配置" not in send.e2e_label.cget("text"),
              send.e2e_label.cget("text"))
        shot(window, outdir, "03_e2e_tx.png")
        cfg = window.e2e_configs[info.name]
        values = {sig.name: 0 for sig in info.signals}
        raw = db.encode(info.name, values)
        protected = cfg.apply(raw) if raw is not None else None
        check("ARXML 编码", raw is not None,
              f"{len(raw)} bytes" if raw else "None")
        check("E2E Protect", protected is not None and
              all(ok for _n, ok, _c in cfg.check(protected)), "")
        dialog = SignalEditorDialog(window, window, info, raw or b"", cfg)
        pump(window, 0.4)
        shot(dialog, outdir, "04_signal_editor.png")
        dialog.destroy()

    window.notebook.select(0)
    pump(window, 0.3)
    shot(window, outdir, "05_arxml_tree.png")

    if not args.mock:
        check("final baseline reset", restore_baseline())
    result = {
        "arxml": args.arxml,
        "channel": args.channel,
        "node": args.node,
        "usb": args.usb,
        "results": [{"name": n, "ok": ok, "detail": d}
                    for n, ok, d in _RESULTS],
        "screenshots": [{"name": n, "path": p} for n, p in _SHOTS],
    }
    Path("/tmp/busspy_ui_arxml_results.json").write_text(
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
