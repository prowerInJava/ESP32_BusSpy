#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""BusSpy 0.3.1 GUI acceptance checks (automatable subset).

Covers GUI-01, GUI-02, GUI-06, GUI-07, GUI-08, GUI-09, GUI-12, GUI-13,
GUI-14, GUI-15. Cases that need ARXML node interaction or human judgement are
marked BLOCKED and cross-referenced to the existing ui_arxml_test/ui_dbc_test
runs.

Usage:
    DISPLAY=:1 python -m BusSpyTool.tools.ui_acceptance_031 \
        --dbc native/fixtures/test.dbc --out docs/evidence/0.4.2/ui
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
    check("GUI-06", "fixed mode does not collect pending",
          window.buffer.pending_count() == 0 and
          window.buffer.pending_dropped == 0)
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
    check("GUI-07", "scroll mode rows",
          100 < len(trace.tree.get_children()) <= 5000,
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
    local.set_pending_enabled(False)
    local.extend([bstp.Frame(0x700, bytes(8), chn=0) for _ in range(1200)])
    check("GUI-13", "disabled pending keeps history and aggregation",
          local.pending_count() == 0 and local.pending_dropped == 700 and
          local.history_overwritten == local.dropped == 1900 and
          local.aggregates()[0].count == local.total_received == 2400)
    snapshot = local.snapshot_for_scroll()
    incremental = [bstp.Frame(0x700, bytes([i]), ts_us=i)
                   for i in range(1, 4)]
    local.extend(incremental)
    check("GUI-13", "snapshot boundary and bounded incremental drain",
          len(snapshot) == 500 and
          local.drain_pending(limit=2) == incremental[:2] and
          local.pending_count() == 1 and
          local.drain_pending() == incremental[2:])
    local.set_paused(True)
    local.extend(incremental)
    check("GUI-13", "pause skips are distinct from history and queue overflow",
          local.paused_skipped == 3 and local.history_overwritten == 1903 and
          local.dropped == 1906 and local.pending_dropped == 700 and
          local.total_received == 2406)
    local.clear()
    check("GUI-13", "clear resets all trace counters",
          len(local) == local.pending_count() == local.total_received ==
          local.dropped == local.history_overwritten == local.paused_skipped ==
          local.pending_dropped == 0)

    # GUI-07/13: deterministic retained history, independent of mock traffic.
    from BusSpyTool.ui.trace_page import MAX_SCROLL_ROWS
    filtered = TraceBuffer(capacity=2 * (MAX_SCROLL_ROWS + 1))
    filtered.set_pending_enabled(False)
    matching = [bstp.Frame(0x700, i.to_bytes(2, "big"), ts_us=i * 1000)
                for i in range(MAX_SCROLL_ROWS + 1)]
    filtered.extend(matching + [
        bstp.Frame(0x701, bytes(2), ts_us=(MAX_SCROLL_ROWS + 1 + i) * 1000)
        for i in range(MAX_SCROLL_ROWS + 1)])
    saved_buffer, saved_config = trace.buffer, trace.to_config()
    trace.buffer = filtered
    try:
        trace.from_config({"mode": "scroll", "filter_id": "700"})

        def shown_data():
            return [trace.tree.item(iid, "values")[9]
                    for iid in trace.tree.get_children()]

        expected = [frame.data_text() for frame in matching[-MAX_SCROLL_ROWS:]]
        check("GUI-07", "filter precedes retained-history row limit",
              shown_data() == expected)
        trace.refresh()
        check("GUI-07", "rebuild does not replay snapshot frames",
              shown_data() == expected and filtered.pending_count() == 0)

        # An arrival after the atomic snapshot must remain incremental.
        queued = bstp.Frame(0x700, b"\xfe\x00", ts_us=20_000_000)
        arriving = bstp.Frame(0x700, b"\xfe\x01", ts_us=20_001_000)
        filtered.extend([queued])
        take_snapshot = filtered.snapshot_for_scroll

        def snapshot_then_receive():
            frames = take_snapshot()
            filtered.extend([arriving])
            return frames

        filtered.snapshot_for_scroll = snapshot_then_receive
        trace.rebuild()
        filtered.snapshot_for_scroll = take_snapshot
        check("GUI-07", "arrival during rebuild stays pending",
              filtered.pending_count() == 1 and
              shown_data() == expected[1:] + [queued.data_text()])
        trace.refresh()
        check("GUI-07", "increment after rebuild is ordered and unique",
              shown_data() == expected[2:] +
              [queued.data_text(), arriving.data_text()] and
              filtered.pending_count() == 0)

        rows_before_hide = trace.tree.get_children()
        filtered.extend([arriving])  # Leaving a page releases redundant pending.
        window.notebook.select(window._pages["graph"])
        pump(window, 0.1)
        filtered.extend([arriving])
        trace.from_config({"mode": "scroll", "filter_id": "701"})
        trace.refresh()
        check("GUI-13", "hidden page neither queues nor renders",
              filtered.pending_count() == filtered.pending_dropped == 0 and
              trace.tree.get_children() == rows_before_hide)
        window.notebook.select(trace)
        pump(window, 0.1)
        check("GUI-07", "tab return rebuilds using restored hidden filters",
              len(trace.tree.get_children()) == MAX_SCROLL_ROWS and
              all(trace.tree.item(iid, "values")[3] == "701"
                  for iid in trace.tree.get_children()) and
              filtered.pending_count() == 0)
    finally:
        filtered.set_pending_enabled(False)
        trace.buffer = saved_buffer
        trace.from_config(saved_config)
        window.notebook.select(trace)
        window._on_notebook_tab_changed()

    from types import SimpleNamespace
    from unittest.mock import patch
    from BusSpyTool.ui.send_page import SendEntry
    send = window._pages["send"]
    window.notebook.select(send)
    send._clear_filters()
    send.from_config([
        SendEntry(bstp.Frame(0x610 + i, bytes(8), chn=channel, tx=True),
                  period_ms=10, name=f"batch-{i}").to_config()
        for i, channel in enumerate((0, 3, 0))])
    pump(window, 0.1)
    iids = list(send.tree.get_children())
    send._select_all_visible()
    check("GUI-SEND", "select all visible and count",
          send._selected() == iids and send.selection_count_var.get() == "已选 3 条"
          and str(send.tree.cget("selectmode")) == "extended")
    send._clear_selection()
    check("GUI-SEND", "clear selection",
          not send._selected() and send.selection_count_var.get() == "已选 0 条")
    send.tree.selection_set(list(reversed(iids)))
    check("GUI-SEND", "selected rows follow display order", send._selected() == iids)
    send.msg_filter_var.set("batch-0")
    send._apply_filter()
    with patch.object(window.device, "send_frames") as transmit:
        send._send_selected()
        check("GUI-SEND", "hidden selections cannot transmit",
              send._selected() == iids[:1] and transmit.call_count == 1 and
              transmit.call_args.args[0] == [send.entries[iids[0]].frame])
    send._clear_filters()
    check("GUI-SEND", "clearing filters does not restore hidden selection",
          send._selected() == iids[:1])
    send._select_all_visible()
    with patch.object(window.device, "send_frames") as transmit:
        send._send_selected()
        check("GUI-SEND", "batch send retains physical channels",
              transmit.call_count == 1 and
              [frame.chn for frame in transmit.call_args.args[0]] == [0, 3, 0])
    send.tree.see(iids[1])
    window.update_idletasks()
    cell = send.tree.bbox(iids[1], "#1")
    if cell:
        x, y, width, height = cell
        with patch.object(send, "_send_entries") as transmit:
            send._on_double_click(SimpleNamespace(x=x + width // 2, y=y + height // 2))
            check("GUI-SEND", "double-click sends only clicked row",
                  transmit.call_count == 1 and transmit.call_args.args[0] == [iids[1]])
    else:
        check("GUI-SEND", "double-click sends only clicked row", False, "row not visible")
    send.state_filter_var.set("STOPPED")
    send._apply_filter()
    send._select_all_visible()
    with patch.object(window.device, "add_cyc", side_effect=[101, 102, 103]) as start:
        send._start_selected()
        check("GUI-SEND", "batch start survives state-filter changes",
              start.call_count == 3 and not send.tree.get_children() and
              all(entry.running for entry in send.entries.values()))
    send.state_filter_var.set("RUNNING")
    send._apply_filter()
    send._select_all_visible()
    with patch.object(window.device, "remove_cyc") as stop:
        send._stop_selected()
        check("GUI-SEND", "batch stop survives state-filter changes",
              [call.args[0] for call in stop.call_args_list] == [101, 102, 103] and
              not send.tree.get_children() and
              all(not entry.running for entry in send.entries.values()))
    send._clear_filters()
    send.tree.selection_set(iids[:1])
    with patch.object(window.device, "add_cyc", return_value=-1):
        send._start_selected()
        check("GUI-SEND", "failed cyclic start stays stopped",
              send.entries[iids[0]].slot_id is None and
              not send.entries[iids[0]].running and
              send.tree.item(iids[0], "values")[1] == "停止")
    send.tree.selection_set(iids[:2])
    send._remove_selected()
    check("GUI-SEND", "batch removal deletes only selected entries",
          list(send.entries) == iids[2:] and
          send.selection_count_var.get() == "已选 0 条")

    # GUI-12: project save/reopen keeps entries and hardware snapshot.
    frame = bstp.Frame(can_id=0x123, data=b"\x01\x02", chn=0, tx=True)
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
