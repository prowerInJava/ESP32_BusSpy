#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""BusSpyTool 界面会话测试：Windows（模拟设备）与 Linux（真实硬件）共用。

每一步记一条 check，截图存到 <out>/shots/，结果写 <out>/ui_results.json。
界面线程的长任务（单次 update 超过 100 ms）会单独统计，作为卡顿回归指标。

用法::

    # Windows：模拟设备 + 双屏弹窗定位
    python tools/ui_session_test.py --conn mock --db D:\\xxx.arxml \
        --out C:\\tmp\\ui_run --dual-monitor

    # Linux：真实硬件
    DISPLAY=:1 XAUTHORITY=/run/user/1000/gdm/Xauthority \
        python tools/ui_session_test.py --conn usb --port /dev/ttyACM0 \
        --db ~/arxml/ADCU12.arxml --out ~/busspy_overnight/run/ui
"""
from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).resolve().parent.parent
# 仓库目录叫 ESP32_BusSpy，import 用的是 BusSpyTool，这里做进程内别名。
_pkg = ModuleType("BusSpyTool")
_pkg.__path__ = [str(ROOT)]
sys.modules["BusSpyTool"] = _pkg

RESULTS: list[dict] = []
SHOTS: list[dict] = []
LATENCY: list[float] = []
LONG_TASKS: list[dict] = []
CURRENT = [""]
ORIGINALS: dict = {}


def check(name: str, ok, detail: str = "") -> bool:
    ok = bool(ok)
    CURRENT[0] = name
    RESULTS.append({"name": name, "ok": ok, "detail": str(detail)})
    print(("[ok]   " if ok else "[FAIL] ") + name +
          (f"  {detail}" if detail else ""), flush=True)
    return ok


def pump(window, seconds: float) -> None:
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        start = time.perf_counter()
        window.update()
        elapsed = time.perf_counter() - start
        LATENCY.append(elapsed)
        if elapsed > 0.1:
            LONG_TASKS.append({"step": CURRENT[0],
                               "ms": round(elapsed * 1000, 1)})
        time.sleep(0.02)


def shot(window, outdir: Path, name: str, whole_screen: bool = False) -> None:
    from PIL import ImageGrab
    window.update_idletasks()
    window.update()
    time.sleep(0.2)
    kwargs = {}
    if sys.platform.startswith("linux"):
        kwargs["xdisplay"] = os.environ.get("DISPLAY", ":1")
    if whole_screen:
        image = ImageGrab.grab(**kwargs)
    else:
        x, y = window.winfo_rootx(), window.winfo_rooty()
        box = (x, y, x + window.winfo_width(), y + window.winfo_height())
        image = ImageGrab.grab(bbox=box, **kwargs)
    path = outdir / "shots" / name
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path)
    SHOTS.append({"name": name, "path": str(path)})
    print(f"[shot] {path} ({image.width}x{image.height})", flush=True)


def window_rect(window) -> tuple[int, int, int, int]:
    return (window.winfo_rootx(), window.winfo_rooty(),
            window.winfo_width(), window.winfo_height())


def monitor_of(x: int, y: int):
    """(x, y, w, h) of the monitor containing a point, or None."""
    from BusSpyTool.ui import monitor_work_area
    return monitor_work_area(x, y)


def rect_center(rect) -> tuple[int, int]:
    x, y, w, h = rect
    return x + w // 2, y + h // 2


def inside(rect, area) -> bool:
    x, y, w, h = rect
    ax, ay, aw, ah = area
    return (x >= ax - 1 and y >= ay - 1 and
            x + w <= ax + aw + 1 and y + h <= ay + ah + 1)


def build_automation(plan: dict):
    """把需要人工点选的对话框换成自动应答，同时保留真实的对话框代码路径。"""
    import tkinter.filedialog as fd
    from BusSpyTool.ui import database_dialogs as dd
    from BusSpyTool.ui import main_window as mw

    class AutoModeDialog(dd.DatabaseModeDialog):
        def __init__(self, parent):
            super().__init__(parent)
            self.after(300, self._auto)

        def _auto(self):
            self.mode_var.set(plan.get("mode", "arxml"))
            self.update_idletasks()
            self._accept()

    class AutoAlignDialog(dd.DbcAlignDialog):
        def __init__(self, parent, dbc_dir="", extra_buses=""):
            super().__init__(parent, dbc_dir, extra_buses)
            self.after(300, self._auto)

        def _auto(self):
            self.dir_var.set(plan.get("align_dir", ""))
            self.bus_var.set(plan.get("extra_buses", ""))
            self.update_idletasks()
            self._accept()

    class AutoChannelMapDialog(dd.ChannelMapDialog):
        def __init__(self, parent, database, endpoints=None, taken=None):
            super().__init__(parent, database, endpoints=endpoints, taken=taken)
            self.after(400, self._auto)

        def _auto(self):
            for channel, endpoint in (plan.get("mapping") or {}).items():
                if channel in self._rows:
                    self._rows[channel].set(self._label_for(endpoint))
            nodes = plan.get("nodes")
            if nodes is not None:
                self.listbox.selection_clear(0, "end")
                for index, node in enumerate(self._nodes):
                    if node in nodes:
                        self.listbox.selection_set(index)
            self.update_idletasks()
            if plan.get("shot_dir"):
                shot(self, plan["shot_dir"], plan.get("shot_name",
                                                      "dlg_channel_map.png"))
            self._accept()

    mw.DatabaseModeDialog = AutoModeDialog
    mw.DbcAlignDialog = AutoAlignDialog
    mw.ChannelMapDialog = AutoChannelMapDialog
    ORIGINALS["ChannelMapDialog"] = dd.ChannelMapDialog
    dd.ChannelMapDialog = AutoChannelMapDialog
    fd.askopenfilenames = lambda **kwargs: tuple(plan.get("files", ()))
    fd.askdirectory = lambda **kwargs: plan.get("align_dir", "")


def dialog_placement(window, name: str, opener, outdir: Path) -> None:
    """打开一个对话框，核对它落在主窗口所在的显示器上。"""
    import tkinter as tk
    before = set(window.winfo_children())
    opener()
    pump(window, 0.6)
    dialogs = [child for child in window.winfo_children()
               if isinstance(child, tk.Toplevel) and child not in before]
    if not dialogs:
        check(f"弹窗定位 · {name}", False, "没有找到对话框窗口")
        return
    dialog = dialogs[-1]
    main_rect = window_rect(window)
    dialog_rect = window_rect(dialog)
    main_area = monitor_of(*rect_center(main_rect))
    dialog_area = monitor_of(*rect_center(dialog_rect))
    if main_area is None or dialog_area is None:
        check(f"弹窗定位 · {name}", True,
              f"非 Windows 平台跳过核对 {dialog_rect}")
    else:
        same = main_area == dialog_area
        fits = inside(dialog_rect, dialog_area)
        check(f"弹窗定位 · {name}", same and fits,
              f"主窗口 {main_rect} 弹窗 {dialog_rect} "
              f"同一屏={same} 完整可见={fits}")
    shot(dialog, outdir, f"dlg_{name}.png")
    try:
        dialog.destroy()
    except tk.TclError:
        pass
    pump(window, 0.2)


def keep_screen_awake() -> None:
    """测试期间别让屏幕熄掉：只作用于本进程，不改系统电源设置。"""
    if sys.platform != "win32":
        return
    try:
        import ctypes

        # ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        ctypes.windll.kernel32.SetThreadExecutionState(0x80000003)
    except Exception as error:
        print(f"[warn] 保持屏幕常亮失败: {error}", flush=True)


def read_console(port: str, command: str, wait: float = 1.5) -> str:
    """读文本控制台。用 os.open + termios，不碰 DTR/RTS，否则会复位设备。"""
    import termios

    fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        attrs = termios.tcgetattr(fd)
        attrs[0] = termios.IGNBRK | termios.IGNPAR
        attrs[1] = 0
        attrs[2] = termios.CS8 | termios.CREAD | termios.CLOCAL | termios.B115200
        attrs[3] = 0
        attrs[4] = termios.B115200
        attrs[5] = termios.B115200
        attrs[6][termios.VMIN] = 0
        attrs[6][termios.VTIME] = 5
        termios.tcsetattr(fd, termios.TCSANOW, attrs)
        os.write(fd, (command + "\r\n").encode())
        end = time.time() + wait
        out = b""
        while time.time() < end:
            try:
                chunk = os.read(fd, 4096)
            except BlockingIOError:
                chunk = b""
            if chunk:
                out += chunk
                end = time.time() + 0.3
            else:
                time.sleep(0.02)
        return out.decode("utf-8", "replace")
    finally:
        os.close(fd)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--conn", default="mock", choices=("mock", "usb"))
    parser.add_argument("--port", default="")
    parser.add_argument("--db", default="", help="ARXML 路径；留空则跳过数据库步骤")
    parser.add_argument("--mode", default="arxml",
                        choices=("arxml", "dbc", "arxml_dbc"),
                        help="加载方式，对应界面上的三选一")
    parser.add_argument("--align-dir", default="",
                        help="arxml_dbc 模式下用来对齐的 DBC 目录")
    parser.add_argument("--extra-buses", default="",
                        help="arxml_dbc 模式下额外补进的总线，逗号分隔")
    parser.add_argument("--cyc-ms", type=float, default=0.0,
                        help=">0 时在发送页加一条自造报文的周期项，周期取该值")
    parser.add_argument("--cyc-seconds", type=float, default=10.0,
                        help="自造周期项启动后的观察时长")
    parser.add_argument("--console", default="",
                        help="文本控制台串口；给出后读 stat <chn> 补设备侧周期统计")
    parser.add_argument("--out", required=True)
    parser.add_argument("--project", default="")
    parser.add_argument("--dual-monitor", action="store_true",
                        help="把主窗口挪到副屏，核对弹窗不会跑回主屏")
    parser.add_argument("--seconds", type=float, default=6.0,
                        help="每段收帧观察时长")
    args = parser.parse_args(argv)

    if sys.platform.startswith("linux"):
        os.environ.setdefault("DISPLAY", ":1")
    keep_screen_awake()

    from BusSpyTool.ui import (apply_window_icon, detect_ui_scale,
                               enable_per_monitor_dpi, set_app_user_model_id,
                               virtual_screen)
    enable_per_monitor_dpi()
    set_app_user_model_id()

    from BusSpyTool.core.bstp import Chn, Frame
    from BusSpyTool.ui import database_dialogs as dd
    from BusSpyTool.ui import main_window as mw
    from BusSpyTool.ui.main_window import CONN_MOCK, CONN_USB, MainWindow

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    plan: dict = {"mode": args.mode,
                  "files": [args.db] if args.db else [],
                  "align_dir": args.align_dir,
                  "extra_buses": args.extra_buses,
                  "mapping": {},
                  "shot_dir": outdir}
    build_automation(plan)

    window = MainWindow()
    window.geometry("1500x900+60+40")
    window.deiconify()
    window.lift()
    pump(window, 1.0)
    check("主窗口创建", window.winfo_width() > 400,
          f"{window.winfo_width()}x{window.winfo_height()} "
          f"缩放 {detect_ui_scale():.2f}")

    # ---------- 连接 ----------
    window.conn_mode.set(CONN_MOCK if args.conn == "mock" else CONN_USB)
    window._on_conn_mode()
    if args.conn == "usb":
        if not args.port:
            check("连接设备", False, "usb 模式需要 --port")
            window.destroy()
            return 1
        window.target_var.set(args.port)
        window._port_map = {args.port: args.port}
    window.connect()
    pump(window, 2.0)
    device = window.device
    check("连接设备", device is not None,
          f"{args.conn} {args.port}" if device is None else "已连接")
    if device is None:
        window.destroy()
        return 1
    info = device.device_info
    check("设备信息", info is not None,
          "" if info is None else
          f"{info.model} 固件 {info.firmware} 端点 {len(info.endpoints)}")
    endpoints = [chn for chn, _label in window._mappable_endpoints()]
    check("可映射端点", bool(endpoints), str(endpoints))
    shot(window, outdir, "01_connected.png")

    # ---------- 数据库 ----------
    database = None
    label = {"arxml": "ARXML", "dbc": "DBC", "arxml_dbc": "ARXML+DBC"}[args.mode]
    if args.db:
        first = window.databases.databases
        plan["mapping"] = {}
        started = time.perf_counter()
        window._load_database()
        load_seconds = time.perf_counter() - started
        pump(window, 1.5)
        databases = window.databases.databases
        check(f"{label} 加载", bool(databases) and not databases[0].load_error,
              databases[0].load_error if databases else "没有数据库")
        if databases:
            database = databases[0]
            check(f"{label} 耗时", load_seconds < 120,
                  f"{load_seconds:.1f}s / {len(database.messages)} 报文 / "
                  f"{sum(len(m.signals) for m in database.messages)} 信号")
            check(f"{label} 通道解析", len(database.channels) > 0,
                  f"{len(database.channels)} 通道 / "
                  f"{len(database.messages)} 报文 / "
                  f"{len(database.network.nodes) if database.network else 0} 节点")
            check("E2E 自动解析", bool(database.e2e_configs),
                  f"{len(database.e2e_configs)} 条报文")
            shot(window, outdir, "02_database_loaded.png")
    else:
        check(f"{label} 加载", True, "未提供 --db，跳过")

    # ---------- 映射（走菜单入口） ----------
    if database is not None and len(endpoints) >= 2 and database.channels:
        wanted = {}
        for endpoint, channel in zip(endpoints, database.channels):
            wanted[channel] = endpoint
        plan["mapping"] = wanted
        plan["shot_name"] = "dlg_channel_map.png"
        window._edit_channel_map(database)
        pump(window, 1.0)
        check("通道映射写入", database.channel_map == wanted,
              str(database.channel_map))
        unmapped = [channel for channel in database.channels
                    if channel not in database.channel_map]
        check("未映射通道保留", len(unmapped) == len(database.channels) - len(wanted),
              f"未映射 {len(unmapped)} 条")
        shot(window, outdir, "03_channel_mapped.png")

    # ---------- 收帧 ----------
    if window.device is not None and hasattr(window.device, "load_traffic"):
        if database is not None:
            window.device.load_traffic(database.messages, limit=60)
    elif window.device is not None:
        # 真实硬件没有模拟流量：让设备自己按已映射通道发几条周期帧，
        # TX 回显回到上位机，Trace / 信号页才有真实数据可看。
        from BusSpyTool.core.bstp import Chn, Frame
        wanted = []
        if database is not None:
            for info in database.messages:
                endpoint = database.channel_map.get(info.channel)
                if endpoint is None:
                    continue
                length = min(max(info.length, 1), 64)
                wanted.append((endpoint, info.frame_id, bytes(length),
                               info.is_fd, info.is_extended, info.cycle_ms or 100))
                if len(wanted) >= 4:
                    break
        if not wanted:
            wanted = [(Chn.CANFD_1, 0x123, bytes(range(8)), False, False, 10),
                      (Chn.CANFD_1, 0x124, bytes(range(64)), True, False, 20)]
        for endpoint, can_id, data, is_fd, is_ext, period_ms in wanted:
            try:
                window.device.add_cyc(
                    Frame(can_id=can_id, data=data, chn=endpoint,
                          fd=is_fd, brs=is_fd, ide=is_ext, tx=True),
                    int(period_ms * 1000))
            except Exception as error:
                print(f"[warn] 周期帧下发失败 0x{can_id:X}: {error}", flush=True)
        print(f"[info] 已下发 {len(wanted)} 条周期帧", flush=True)
    pump(window, args.seconds)
    trace = window._pages["trace"]
    window.notebook.select(trace)
    trace.set_visible(True)
    pump(window, 1.0)
    aggregates = len(window.buffer.aggregates())
    check("Trace 收到报文", len(window.buffer) > 0 or aggregates > 0,
          f"缓冲 {len(window.buffer)} 帧 / 聚合 {aggregates}")
    shot(window, outdir, "04_trace_fixed.png")

    if trace.mode.get() != "scroll":
        trace.mode.set("scroll")
        trace.rebuild()
    pump(window, 1.5)
    check("Trace 滚动模式", len(trace.tree.get_children()) > 0,
          f"{len(trace.tree.get_children())} 行")
    shot(window, outdir, "05_trace_scroll.png")
    trace.mode.set("fixed")
    trace.rebuild()

    # ---------- 信号页 ----------
    signal_page = window._pages["signal"]
    window.notebook.select(signal_page)
    pump(window, 0.5)
    if database is not None:
        candidates = [info for info in database.messages if info.signals][:5]
        if candidates:
            signal_page.add_pairs([(info, info.signals[0])
                                   for info in candidates])
            pump(window, 1.0)
            check("信号页添加监视", len(signal_page.items) > 0,
                  f"{len(signal_page.items)} 条")
    shot(window, outdir, "06_signal.png")

    # ---------- 发送页 ----------
    send_page = window._pages["send"]
    window.notebook.select(send_page)
    pump(window, 0.5)
    if database is not None:
        mapped = database.mapped_channels
        if mapped:
            send_page.ds_channel_var.set(mapped[0])
            send_page._select_arxml_channel()
            pump(window, 0.5)
            check("发送页通道", send_page.chn_var.get() != "",
                  f"{mapped[0]} -> {send_page.chn_var.get()}")
    shot(window, outdir, "07_send.png")

    if args.cyc_ms > 0:
        # 周期项自己造报文：不绑定数据库，ID / 数据 / 周期都在界面上填。
        if send_page._chn_value() is None:
            check("自造周期项", False, "发送页没有可用的物理端点")
        else:
            send_page._current_message = None
            send_page.id_var.set("321")
            send_page.ext_var.set(False)
            send_page.fd_var.set(True)
            send_page.brs_var.set(True)
            send_page.data_var.set(" ".join(f"{b:02X}" for b in range(8)))
            send_page.name_var.set("自造周期帧")
            send_page.period_var.set(f"{args.cyc_ms:g}")
            send_page._add_entry()
            made = (send_page.to_config() or [{}])[-1]
            check("自造周期项",
                  abs(float(made.get("period_ms", 0)) - args.cyc_ms) < 1e-6
                  and made.get("message") == "",
                  str(made))
            shot(window, outdir, "07b_send_cyclic.png")

            iid = send_page.tree.get_children()[-1]
            entry = send_page.entries[iid]
            channel = entry.frame.chn
            base = window.device.stats_by_channel.get(channel)
            send_page._start(iid)
            check("自造周期项启动", entry.running,
                  f"slot={entry.slot_id} chn={channel} "
                  f"周期 {entry.period_ms:g} ms")
            if entry.running:
                pump(window, args.cyc_seconds)
                requested_at = time.monotonic()
                window.device.request_stat(channel)
                deadline = requested_at + 2.0
                while (window.device.stat_received_at.get(channel, 0.0)
                       < requested_at and time.monotonic() < deadline):
                    pump(window, 0.05)
                stat = window.device.stats_by_channel.get(channel)
                window.notebook.select(window._pages["stat"])
                pump(window, 0.8)
                shot(window, outdir, "07c_stat_cyclic_running.png")
                window.notebook.select(send_page)
                if stat is not None:
                    miss = stat.cyc_miss - (base.cyc_miss if base else 0)
                    tx = stat.tx_frames - (base.tx_frames if base else 0)
                    slots = stat.cyc_slots_active
                    expected = args.cyc_seconds * 1000 / args.cyc_ms
                    # 单槽要求零丢帧，同通道多槽允许 0.1%。
                    allowed = 0 if slots <= 1 else expected * 0.001
                    check("自造周期项运行",
                          slots >= 1 and tx > 0,
                          f"{slots} 槽 / tx +{tx} / miss +{miss} / "
                          f"p99 {stat.jitter_p99_us} us")
                    check("自造周期项 miss", miss <= allowed,
                          f"miss +{miss} / 允许 {allowed:.1f}（{slots} 槽）")
                else:
                    check("自造周期项运行", False, "没有收到设备 STAT")
                if args.console and sys.platform.startswith("linux"):
                    text = read_console(args.console, f"stat {channel}")
                    lines = [line.strip() for line in text.splitlines()]
                    cyc_line = next((line for line in lines
                                     if line.startswith("cyc_slots=")), "")
                    max_line = next((line for line in lines
                                     if line.startswith("cyc_max ")), "")
                    check("控制台周期统计", bool(cyc_line),
                          f"{cyc_line} | {max_line}")
                send_page._stop(iid)
                check("自造周期项停止", not entry.running,
                      f"slot={entry.slot_id}")

    # ---------- 统计 / 日志页 ----------
    window.notebook.select(window._pages["stat"])
    pump(window, 1.0)
    shot(window, outdir, "08_stat.png")
    window.notebook.select(window._pages["log"])
    pump(window, 0.5)
    shot(window, outdir, "09_log.png")

    # ---------- 节点状态切换（会整树重载） ----------
    if database is not None and database.network:
        nodes = list(database.network.nodes)[:1]
        for node in nodes:
            window._set_db_node_state(database, node, "monitored")
            pump(window, 0.6)
        check("节点状态切换", node in database.monitored_nodes,
              f"{node} 监视 {sorted(database.monitored_nodes)}")
        shot(window, outdir, "10_node_state.png")

    # ---------- 工程保存 / 恢复 ----------
    if database is not None:
        project_path = Path(args.project) if args.project else (
            outdir / "ui_session.bsp")
        try:
            window.project.path = str(project_path)
            project = window._collect_project()
            saved = project.save(str(project_path))
            check("工程保存", saved, str(project_path))
            window._clear_databases()
            pump(window, 0.5)
            window._apply_project(type(project).load(str(project_path)))
            pump(window, 1.5)
            restored = window.databases.databases
            check("工程恢复映射",
                  bool(restored) and restored[0].channel_map == database.channel_map,
                  str(restored[0].channel_map) if restored else "没有数据库")
            shot(window, outdir, "11_project_restored.png")
        except Exception as error:
            check("工程保存 / 恢复", False, f"{type(error).__name__}: {error}")

    # ---------- 弹窗定位 ----------
    if args.dual_monitor:
        from BusSpyTool.ui import monitor_work_areas, set_physical_geometry
        areas = monitor_work_areas()
        check("双屏枚举", len(areas) >= 2, f"{len(areas)} 块屏 {areas}")
        if len(areas) >= 2:
            ax, ay, aw, ah = areas[-1]
            width = min(window.winfo_width(), aw - 40)
            height = min(window.winfo_height(), ah - 60)
            set_physical_geometry(window, ax + 20, ay + 20, width, height)
            pump(window, 1.5)
            shot(window, outdir, "12_on_second_monitor.png", whole_screen=True)
            main_rect = window_rect(window)
            check("主窗口已在副屏",
                  monitor_of(*rect_center(main_rect)) == areas[-1],
                  f"{main_rect} 副屏 {areas[-1]}")

            if database is not None:
                # 这里要真实对话框：自动应答版 400 ms 后自己关掉，来不及量位置。
                dialog_placement(
                    window, "通道映射",
                    lambda: ORIGINALS["ChannelMapDialog"](
                        window, database,
                        endpoints=window._mappable_endpoints(),
                        taken=window._endpoint_taken(database)),
                    outdir)
            dialog_placement(window, "数据库加载方式",
                             lambda: dd.DatabaseModeDialog(window), outdir)
            dialog_placement(window, "关于", window._about, outdir)
            dialog_placement(window, "历史变更记录",
                             window._show_changelog, outdir)
            if window.device is not None:
                from BusSpyTool.ui.canfd_config import CanFdConfigDialog
                dialog_placement(
                    window, "CAN-FD 配置",
                    lambda: CanFdConfigDialog(window, window), outdir)
                dialog_placement(window, "Wi-Fi 设置",
                                 window._open_wifi_settings, outdir)
            shot(window, outdir, "13_dialogs_on_second_monitor.png",
                 whole_screen=True)

    # ---------- 收尾 ----------
    if window.device is not None:
        if args.conn == "usb":
            ok = window.device.reset_to_baseline()
            check("测试后恢复基线", ok,
                  "" if ok else "复位失败，设备可能未处于测试基线")
        try:
            window.disconnect()
        except Exception:
            pass
    pump(window, 0.5)

    long_tasks = [value for value in LATENCY if value > 0.1]
    metrics = {
        "update_calls": len(LATENCY),
        "max_update_ms": round(max(LATENCY) * 1000, 1) if LATENCY else 0.0,
        "p95_update_ms": round(
            sorted(LATENCY)[int(len(LATENCY) * 0.95)] * 1000, 1)
            if LATENCY else 0.0,
        "long_tasks_over_100ms": len(long_tasks),
        "long_tasks": sorted(LONG_TASKS, key=lambda item: -item["ms"])[:20],
        "tree_items": sum(1 for _ in _walk(window.db_tree)),
    }
    print(f"[metrics] {metrics}", flush=True)

    result = {
        "conn": args.conn,
        "port": args.port,
        "db": args.db,
        "results": RESULTS,
        "screenshots": SHOTS,
        "metrics": metrics,
    }
    (outdir / "ui_results.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    window.destroy()

    failed = [item["name"] for item in RESULTS if not item["ok"]]
    print(f"RESULT {len(RESULTS) - len(failed)}/{len(RESULTS)} passed",
          flush=True)
    if failed:
        print("FAILED: " + ", ".join(failed), flush=True)
    return 1 if failed else 0


def _walk(tree, iid=""):
    for child in tree.get_children(iid):
        yield child
        yield from _walk(tree, child)


if __name__ == "__main__":
    raise SystemExit(main())
