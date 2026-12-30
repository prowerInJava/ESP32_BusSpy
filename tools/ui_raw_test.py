#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Visible Linux UI test: raw CAN bus traffic without any DBC/ARXML.

Verifies that the Trace window receives every frame on the bus when no
database is loaded, and that the send page can transmit a raw frame
without a database.

Usage:
  python -m BusSpyTool.tools.ui_raw_test --usb /dev/ttyACM0 \
      --out docs/images/test-2026-12-08-raw \
      --expect-ids 100,1ABCDEF,322,7B3 --send-id 201 --send-data "AA BB"
"""
from __future__ import annotations

import argparse
import atexit
import os
import sys
import time
from pathlib import Path

_RESULTS: list[tuple[str, bool, str]] = []
_SHOTS: list[tuple[str, str]] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    _RESULTS.append((name, bool(ok), detail))
    mark = "ok" if ok else "FAIL"
    print(f"[{mark}] {name}" + (f"  {detail}" if detail else ""), flush=True)


def pump(window, seconds: float) -> None:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        window.update()
        time.sleep(0.03)


def shot(window, outdir: Path, name: str) -> None:
    from PIL import ImageGrab
    window.update_idletasks()
    window.update()
    time.sleep(0.2)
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
    parser.add_argument("--usb", required=True)
    parser.add_argument("--out", default="docs/images/test-2026-12-08-raw")
    parser.add_argument("--seconds", type=float, default=4.0)
    parser.add_argument("--expect-ids", default="",
                        help="comma-separated hex IDs expected in Trace")
    parser.add_argument("--send-id", default="201")
    parser.add_argument("--send-data", default="AA BB CC DD")
    parser.add_argument("--dbc", help="optional DBC to load")
    parser.add_argument("--arxml", help="optional ARXML to load")
    parser.add_argument("--channel", default="ZCU_CANFD1")
    parser.add_argument("--node", default="BCM")
    args = parser.parse_args(argv)

    from BusSpyTool.ui.main_window import MainWindow
    from BusSpyTool.core.device import Device

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)

    window = MainWindow()
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 0.8)

    check("未加载数据库", len(window.databases) == 0,
          f"{len(window.databases)} databases")

    database = None
    if args.dbc or args.arxml:
        database = window.databases.add(args.dbc or args.arxml)
        check("数据库加载", database.load_error is None,
              database.load_error or "")
        if database.network:
            database.set_selection(args.channel, {args.node})
            check("ARXML 通道/节点",
                  database.active_channel == args.channel and
                  args.node in database.simulated_nodes,
                  f"{database.active_channel} / {sorted(database.simulated_nodes)}")
        window._reload_db_tree()
        check("数据库已加载", len(window.databases) == 1,
              f"{len(window.databases)} databases")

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

    pump(window, args.seconds)

    aggregates = window.buffer.aggregates()
    check("Trace 收到原始帧", len(aggregates) > 0,
          f"{len(aggregates)} aggregates")
    received_ids = {aggregate.can_id for aggregate in aggregates}
    if args.expect_ids:
        expected = {int(text, 16) for text in args.expect_ids.split(",")
                    if text.strip()}
        missing = expected - received_ids
        check("包含预期 ID", not missing,
              "missing " + ",".join(f"{v:X}" for v in sorted(missing))
              if missing else f"{len(expected)} IDs")

    if database is not None:
        known = sum(1 for aggregate in aggregates
                    if window.databases.lookup(aggregate.can_id,
                                               aggregate.ide) is not None)
        unknown = len(aggregates) - known
        check("可解帧可见", known > 0, f"{known} known")
        check("不可解帧可见", unknown > 0, f"{unknown} raw-only")

    window.notebook.select(0)
    pump(window, 0.4)
    shot(window, outdir, "01_trace_raw.png")

    trace_page = window._pages["trace"]
    rows = len(trace_page.tree.get_children())
    check("Trace 列表有行", rows > 0, f"{rows} rows")

    # Raw transmit from the send page (no database required).
    send_page = window._pages["send"]
    window.notebook.select(2)
    send_page._current_message = None
    send_page.id_var.set(args.send_id)
    send_page.data_var.set(args.send_data)
    send_page.ext_var.set(False)
    send_page.fd_var.set(False)
    send_page.brs_var.set(False)
    tx_before = device.stat.tx_frames if device.stat is not None else 0
    sent_calls = []
    original_send = device.send_frame

    def track_send(frame):
        sent_calls.append(frame)
        result = original_send(frame)
        print(f"[send] result={result} id={frame.can_id:X} chn={frame.chn} "
              f"len={len(frame.data)} same_device={window.device is device}",
              flush=True)
        return result

    device.send_frame = track_send
    send_page._send_once_from_editor()
    pump(window, 2.5)
    device.send_frame = original_send
    check("raw 发送调用", len(sent_calls) == 1,
          f"{len(sent_calls)} calls")
    tx_after = device.stat.tx_frames if device.stat is not None else 0
    check("raw 发送成功", tx_after > tx_before,
          f"firmware tx {tx_before} -> {tx_after}")
    shot(window, outdir, "02_send_raw.png")

    check("final baseline reset", restore_baseline())
    device.disconnect()
    passed = sum(1 for _n, ok, _d in _RESULTS if ok)
    print(f"RESULT {passed}/{len(_RESULTS)} passed")
    return 0 if passed == len(_RESULTS) else 2


if __name__ == "__main__":
    raise SystemExit(main())
