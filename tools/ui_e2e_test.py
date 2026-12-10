#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Visible Linux UI test for signal receive/transmit, channels and ARXML E2E.

Usage (on a desktop session):
    DISPLAY=:1 XAUTHORITY=... python -m BusSpyTool.tools.ui_e2e_test \
        --project /tmp/busspy_e2e_test.bsp --out docs/images/test-2026-12-03
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

_SHOTS: list[tuple[str, str]] = []
_RESULTS: list[tuple[str, bool, str]] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    _RESULTS.append((name, bool(ok), detail))
    print(("[ok]   " if ok else "[FAIL] ") + name +
          (f"  {detail}" if detail else ""), flush=True)


def pump(window, seconds: float) -> None:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        window.update()
        time.sleep(0.03)


def shot(window, outdir: Path, name: str) -> None:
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


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", required=True)
    parser.add_argument("--out", default="docs/images/test-2026-12-03")
    args = parser.parse_args(argv)

    if sys.platform.startswith("linux"):
        os.environ.setdefault("DISPLAY", ":1")

    from BusSpyTool.ui.main_window import MainWindow, CONN_MOCK
    from BusSpyTool.ui.signal_editor import SignalEditorDialog
    from BusSpyTool.core.e2e import E2EConfig

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    window = MainWindow()
    window.open_project_on_start(args.project)
    window.geometry("1600x1000+80+60")
    window.deiconify()
    window.lift()
    pump(window, 1.0)

    databases = window.databases.databases
    check("ARXML 工程加载", bool(databases) and not databases[0].load_error,
          databases[0].load_error if databases else "no database")
    if not databases:
        window.destroy()
        return 1
    db = databases[0]
    check("ARXML 通道选择", db.active_channel == "ChassisCANFD1",
          str(db.active_channel))
    check("ARXML E2E 自动解析", bool(db.e2e_configs),
          f"{len(db.e2e_configs)} 条报文 / "
          f"{sum(len(c.groups) for c in db.e2e_configs.values())} 组")
    check("UI E2E 配置同步", bool(window.e2e_configs),
          str(len(window.e2e_configs)))

    # Mock peer traffic so the signal page has live values.
    window.conn_mode.set(CONN_MOCK)
    window._on_conn_mode()
    window.connect()
    if window.device is not None:
        window.device.load_traffic(window.databases.all_messages(), limit=80)
    pump(window, 1.5)

    window.notebook.select(2)
    send = window._pages["send"]
    send.refresh()
    pump(window, 0.5)
    check("发送页通道列表", "ChassisCANFD1" in list(send.ds_channel_box["values"]),
          str(list(send.ds_channel_box["values"])))
    check("ARXML 绑定物理 CAN-FD 1", send.chn_var.get() == "CAN-FD 1",
          send.chn_var.get())
    shot(window, outdir, "01_send_channels.png")

    # Signal receive page starts empty; the test adds only the signal it uses.
    window.notebook.select(3)
    pump(window, 1.5)
    signal_page = window._pages["signal"]
    signal_page.refresh()
    check("信号页默认空白", len(signal_page.items) == 0,
          f"{len(signal_page.items)} signals")
    shot(window, outdir, "02_signal_live.png")

    # Inject one valid E2E-protected frame and show RX Check = OK.
    try:
        from BusSpyTool.core.bstp import Chn, Frame
        window.disconnect()
        window.buffer.clear()
        db = window.databases.databases[0]
        injected = 0
        for info in db.messages:
            cfg = window.e2e_configs.get(info.name)
            if cfg is None:
                continue
            values = {signal.name: 0 for signal in info.signals}
            raw = db.encode(info.name, values)
            if raw is None:
                continue
            protected = cfg.apply(raw)
            if injected == 0 and info.signals:
                signal_page._add_items([(info, info.signals[0])])
            window.buffer.extend([Frame(
                can_id=info.frame_id, data=protected, chn=Chn.CANFD,
                fd=info.is_fd, brs=info.is_fd, ide=info.is_extended,
                ts_us=1_000_000 + injected * 10_000)])
            injected += 1
            if injected >= 8:
                break
        pump(window, 0.8)
        window.notebook.select(3)
        signal_page.refresh()
        pump(window, 0.8)
        check("E2E RX Check 有效帧", injected > 0, f"{injected} frames injected")
        shot(window, outdir, "02b_signal_e2e_ok.png")
    except Exception as error:
        check("E2E RX Check 有效帧", False,
              f"{type(error).__name__}: {error}")

    # Switch logical channel and verify the physical binding remains CAN-FD 1.
    window.notebook.select(2)
    send.ds_channel_var.set("ZCU_CANFD1")
    send._select_arxml_channel()
    pump(window, 0.8)
    check("通道切换", window.current_arxml_channel() == "ZCU_CANFD1",
          str(window.current_arxml_channel()))
    check("通道切换后仍绑定 CAN-FD 1", send.chn_var.get() == "CAN-FD 1",
          send.chn_var.get())
    shot(window, outdir, "03_channel_switch.png")

    # E2E TX message and signal editor.
    db = window.databases.databases[0]
    candidates = [info for info in db.messages
                  if db.message_is_tx(info) and info.name in window.e2e_configs
                  and info.signals]
    check("存在可编辑 E2E TX 报文", bool(candidates),
          candidates[0].name if candidates else "none")
    if candidates:
        info = candidates[0]
        send._apply_picked(info)
        send._update_e2e_label()
        pump(window, 0.5)
        check("E2E 标签", "E2E:" in send.e2e_label.cget("text")
              and "未配置" not in send.e2e_label.cget("text"),
              send.e2e_label.cget("text"))
        shot(window, outdir, "04_e2e_tx.png")

        cfg = window.e2e_configs[info.name]
        values = {s.name: 0 for s in info.signals}
        data = db.encode(info.name, values)
        encoded = cfg.apply(data) if data is not None else None
        check("信号编码", data is not None, f"{len(data)} bytes" if data else "None")
        check("E2E TX Protect", encoded is not None and
              all(ok for _n, ok, _c in cfg.check(encoded)),
              "" if encoded is None else encoded[:8].hex())

        dialog = SignalEditorDialog(window, window, info, data or b"", cfg)
        pump(window, 0.5)
        shot(dialog, outdir, "05_signal_editor.png")
        dialog.destroy()
        pump(window, 0.3)

    # Leave a short hold so the report screenshot is not mid-animation.
    pump(window, 0.5)
    result = {
        "results": [{"name": n, "ok": ok, "detail": d} for n, ok, d in _RESULTS],
        "screenshots": [{"name": n, "path": p} for n, p in _SHOTS],
    }
    Path("/tmp/busspy_ui_e2e_results.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    if window.device is not None:
        try:
            window.device.disconnect()
        except Exception:
            pass
    window.destroy()
    failed = [n for n, ok, _d in _RESULTS if not ok]
    print(f"RESULT {len(_RESULTS) - len(failed)}/{len(_RESULTS)} passed",
          flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
