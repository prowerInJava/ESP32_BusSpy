#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""BusSpy 0.3.1 GUI acceptance checks (automatable subset).

Covers GUI-01, GUI-02, GUI-06, GUI-07, GUI-08, GUI-09, GUI-12, GUI-13,
GUI-14, GUI-15. Cases that need ARXML node interaction or human judgement are
marked BLOCKED and cross-referenced to the existing ui_arxml_test/ui_dbc_test
runs.

Usage:
    DISPLAY=:1 python -m BusSpyTool.tools.ui_acceptance_031 \
        --dbc native/fixtures/test.dbc --out docs/evidence/0.3.2/ui
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
import time
from pathlib import Path

RESULTS = []


def check(case: str, name: str, ok, detail: str = "") -> None:
    status = "BLOCKED" if ok is None else ("PASS" if ok else "FAIL")
    RESULTS.append({"case": case, "name": name, "status": status,
                    "detail": detail})
    print(f"[{status:7}] {case} {name}  {detail}", flush=True)


def pump(window, seconds: float) -> None:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        window.update()
        time.sleep(0.02)


def shot(window, outdir: Path, name: str) -> None:
    try:
        from PIL import ImageGrab
    except Exception:
        return
    window.update_idletasks()
    window.update()
    time.sleep(0.2)
    x, y = window.winfo_rootx(), window.winfo_rooty()
    box = (x, y, x + window.winfo_width(), y + window.winfo_height())
    kwargs = {"xdisplay": os.environ.get("DISPLAY")} if sys.platform.startswith("linux") else {}
    image = ImageGrab.grab(bbox=box, **kwargs)
    path = outdir / name
    image.save(path)
    print(f"[shot] {path}", flush=True)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dbc", default="native/fixtures/test.dbc")
    parser.add_argument("--out", default="docs/evidence/0.3.1/ui")
    args = parser.parse_args(argv)
    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)

    if sys.platform.startswith("linux"):
        os.environ.setdefault("DISPLAY", ":1")
    from BusSpyTool.ui.main_window import MainWindow, CONN_MOCK
    from BusSpyTool.core import bstp
    from BusSpyTool.core.project import Project

    window = MainWindow()
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 0.8)

    database = window.databases.add(args.dbc)
    window._reload_db_tree()
    check("GUI-14", "cold-start send defaults",
          window._pages["send"].id_var.get() == "" and
          window._pages["send"].data_var.get() == "" and
          not window._pages["send"].fd_var.get() and
          not window._pages["send"].brs_var.get() and
          window._pages["send"].period_var.get() == "0")

    window.conn_mode.set(CONN_MOCK)
    window._on_conn_mode()
    window.connect()
    if window.device is not None and hasattr(window.device, "load_traffic"):
        window.device.load_traffic(database.messages, limit=80)
    pump(window, 1.3)

    # GUI-15: Wi-Fi radio defaults off, power is adjustable and reflected in
    # the status bar.  The confirmation dialog is exercised manually.
    window._sync_wifi_from_device()
    check("GUI-15", "wifi default off",
          window.wifi_var.get() is False and
          window.device.stat.wifi_up is False,
          f"ui={window.wifi_var.get()} dev={window.device.stat.wifi_up}")
    shot(window, outdir, "00_wifi_default_off.png")
    window.device.set_wifi_power(8)
    pump(window, 0.3)
    window._sync_wifi_from_device()
    check("GUI-15", "wifi power adjustable",
          window.device.stat.wifi_power_dbm == 8 and
          "8 dBm" in window.status_wifi.cget("text"),
          window.status_wifi.cget("text"))
    window.device.set_wifi_enabled(True)
    pump(window, 0.3)
    window._sync_wifi_from_device()
    check("GUI-15", "wifi switch reflects state",
          window.wifi_var.get() is True and
          "Wi-Fi 开" in window.status_wifi.cget("text"),
          window.status_wifi.cget("text"))
    shot(window, outdir, "00_wifi_on.png")
    window.device.set_wifi_enabled(False)
    pump(window, 0.3)
    window._sync_wifi_from_device()

    # GUI-01: signal page starts empty even with a loaded database.
    window.notebook.select(3)
    pump(window, 0.4)
    signal_page = window._pages["signal"]
    signal_page.refresh()
    check("GUI-01", "signal page starts empty", len(signal_page.items) == 0,
          f"{len(signal_page.items)} items")
    shot(window, outdir, "01_signal_empty.png")

    # GUI-02: add one known signal and verify the decoded value.
    message = next(m for m in database.messages if m.name == "TestClassic")
    counter = next(s for s in message.signals if s.name == "Counter")
    signal_page._add_items([(message, counter)])
    pump(window, 0.3)
    payload = bytes([0x2A, 0x00, 0, 0, 0, 0, 0, 0])
    window.buffer.extend([bstp.Frame(
        can_id=message.frame_id, data=payload, chn=message.chn,
        ts_us=1_000_000)])
    pump(window, 0.5)
    signal_page.refresh()
    pump(window, 0.3)
    rows = signal_page.tree.get_children()
    value = signal_page.tree.item(rows[0], "values")[5] if rows else ""
    check("GUI-02", "known signal value", value == "42", str(value))
    shot(window, outdir, "02_signal_value.png")

    # GUI-06: fixed aggregation, mixed RX/TX.
    window.notebook.select(0)
    trace = window._pages["trace"]
    trace.mode.set("fixed")
    window.buffer.extend([bstp.Frame(
        can_id=0x321, data=bytes(8), chn=0, ts_us=2_000_000 + i * 1000)
        for i in range(100)])
    pump(window, 0.5)
    trace.refresh()
    pump(window, 0.3)
    parents = trace.tree.get_children()
    row = next((iid for iid in parents
                if trace.tree.item(iid, "values")[3] == "321"), None)
    count = trace.tree.item(row, "values")[8] if row else ""
    window.buffer.extend([bstp.Frame(
        can_id=0x321, data=bytes(8), chn=0, tx=True,
        ts_us=3_000_000)])
    pump(window, 0.3)
    trace.refresh()
    pump(window, 0.2)
    direction = trace.tree.item(row, "values")[2] if row else ""
    check("GUI-06", "fixed aggregation RX count",
          bool(count) and int(count) >= 100, str(count))
    check("GUI-06", "aggregate direction Tx/Rx",
          "Tx" in str(direction) and "Rx" in str(direction), str(direction))
    shot(window, outdir, "03_trace_fixed.png")

    # GUI-07: scroll mode with bounded rows.
    trace.mode.set("scroll")
    trace._on_mode_change()
    window.buffer.extend([bstp.Frame(
        can_id=0x400 + (i % 8), data=bytes(8), chn=0,
        ts_us=4_000_000 + i) for i in range(200)])
    pump(window, 0.5)
    trace.refresh()
    pump(window, 0.3)
    check("GUI-07", "scroll mode rows", len(trace.tree.get_children()) > 100,
          str(len(trace.tree.get_children())))

    # GUI-08: type markers.
    typed = [
        bstp.Frame(0x500, bytes(8), chn=0, ts_us=5_000_000),
        bstp.Frame(0x501, bytes(8), chn=0, fd=True, ts_us=5_000_001),
        bstp.Frame(0x502, bytes(8), chn=0, fd=True, brs=True,
                   ts_us=5_000_002),
        bstp.Frame(0x503, bytes(8), chn=0, fd=True, brs=True, esi=True,
                   ts_us=5_000_003),
        bstp.Frame(0x504, b"", chn=0, rtr=True, ts_us=5_000_004),
        bstp.Frame(0x505, b"", chn=0, err=True, ts_us=5_000_005),
    ]
    trace.mode.set("fixed")
    trace._on_mode_change()
    window.buffer.extend(typed)
    pump(window, 0.5)
    trace.refresh()
    pump(window, 0.3)
    types = {}
    for iid in trace.tree.get_children():
        values = trace.tree.item(iid, "values")
        types[values[3]] = values[6]
    check("GUI-08", "CAN type", types.get("500") == "CAN", str(types.get("500")))
    check("GUI-08", "FD/BRS/ESI types",
          "CAN-FD" in types.get("501", "") and
          "BRS" in types.get("502", "") and
          "ESI" in types.get("503", ""), str(types))
    check("GUI-08", "RTR/ERR types",
          types.get("504") == "RTR" and types.get("505") == "ERR",
          f"{types.get('504')}/{types.get('505')}")
    shot(window, outdir, "04_trace_types.png")

    # GUI-09: known and unknown frames both visible.
    window.buffer.extend([
        bstp.Frame(message.frame_id, payload, chn=0, ts_us=6_000_000),
        bstp.Frame(0x6AA, bytes(8), chn=0, ts_us=6_000_001),
    ])
    pump(window, 0.5)
    trace.refresh()
    pump(window, 0.3)
    names = {}
    ids = set()
    for iid in trace.tree.get_children():
        values = trace.tree.item(iid, "values")
        names[values[3]] = values[4]
        ids.add(values[3])
    check("GUI-09", "known frame name",
          "TestClassic" in names.get(f"{message.frame_id:03X}", ""),
          str(names.get(f"{message.frame_id:03X}")))
    check("GUI-09", "unknown frame visible", "6AA" in ids, str(sorted(ids)))

    # GUI-13: bounded pending queue (local buffer, keeps UI responsive).
    from BusSpyTool.core.tracebuf import TraceBuffer
    local = TraceBuffer(capacity=500)
    local.extend([bstp.Frame(0x700, bytes(8), chn=0) for _ in range(1200)])
    check("GUI-13", "pending queue bounded",
          local.pending_count() <= local.capacity and
          local.pending_dropped > 0,
          f"pending={local.pending_count()} "
          f"dropped={local.pending_dropped}")

    # GUI-12: project save/reopen keeps entries and hardware snapshot.
    send = window._pages["send"]
    frame = bstp.Frame(can_id=0x123, data=b"\x01\x02", chn=0, tx=True)
    from BusSpyTool.ui.send_page import SendEntry
    entry = SendEntry(frame, name="proj", message_name="",
                      database_path=database.path)
    send.from_config([entry.to_config()])
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "accept.bsp")
        project = window._collect_project()
        project.path = path
        saved = project.save()
        reopened = Project.load(path)
        check("GUI-12", "project save", saved and
              len(reopened.transmit) == 1, str(len(reopened.transmit)))
        check("GUI-12", "project hardware snapshot",
              bool(reopened.hardware.get("endpoints")),
              str(reopened.hardware))

    for case, reason in (
        ("GUI-03", "由 ui_arxml_test 覆盖：当前通道 RX 选择器"),
        ("GUI-04", "需要无 RX 信号的 ARXML 通道 fixture"),
        ("GUI-05", "需要 ARXML 节点切换交互"),
        ("GUI-10", "需要两个同 ID 数据库 fixture 的 UI 交互"),
        ("GUI-11", "信号编辑器位布局需人工核对"),
        ("GUI-15", "开启 Wi-Fi 的警告弹窗需人工确认"),
    ):
        check(case, "manual/existing script", None, reason)

    window.disconnect()
    window.destroy()
    passed = sum(1 for item in RESULTS if item["status"] == "PASS")
    failed = sum(1 for item in RESULTS if item["status"] == "FAIL")
    blocked = sum(1 for item in RESULTS if item["status"] == "BLOCKED")
    with open(outdir / "ui_acceptance_031.json", "w", encoding="utf-8") as fh:
        json.dump({"results": RESULTS,
                   "summary": {"pass": passed, "fail": failed,
                               "blocked": blocked}}, fh,
                  ensure_ascii=False, indent=2)
    print(f"RESULT {passed} pass, {failed} fail, {blocked} blocked")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
