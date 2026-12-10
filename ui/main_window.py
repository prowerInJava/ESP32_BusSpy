#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :main_window.py
@Description  :主窗口 —— 仿 CANoe / TSMaster 的整体布局

    菜单条（窗口内 Menubutton，不是原生菜单栏）
    工具栏（连接方式 / 连接 / 采集控制）
    左：数据库树      右：Trace / 发送 / 信号 / 统计 / 以太网 / 日志
    状态栏

菜单条刻意不用 self.configure(menu=...)：原生菜单栏在 Windows 上由系统
绘制，Tk 的配色它不认，切深色主题会留一条白边。

UI 刷新统一在一个 tick 里批量做（REFRESH_MS），**不在接收线程碰控件** ——
Tk 不是线程安全的。core 层的 listener 只往 TraceBuffer 里塞数据。
"""
import csv
import json
import os
import sys
import tkinter as tk
from tkinter import filedialog
from typing import Any, Dict, Optional

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, END, LEFT, RIGHT, W, X, Y

from BusSpyTool import paths
from BusSpyTool.config import app_meta
from BusSpyTool.core.database import SUPPORTED_SUFFIXES, DatabaseManager
from BusSpyTool.core.device import Device
from BusSpyTool.core.mock import MockDevice
from BusSpyTool.core.project import PROJECT_SUFFIX, Project
from BusSpyTool.core.tracebuf import TraceBuffer
from BusSpyTool.core.transport import SerialTransport
from BusSpyTool.ui import (apply_titlebar_mode, apply_ui_scale,
                           apply_window_icon, detect_ui_scale,
                           set_physical_geometry, show_centered,
                           style_menus, tk_scaling_for, virtual_screen,
                           monitor_work_area)
from BusSpyTool.ui.database_dialogs import (
    NetworkDialog, load_database_with_progress,
)
from BusSpyTool.ui.dialogs import messagebox
from BusSpyTool.ui.eth_page import EthPage
from BusSpyTool.ui.graph_page import GraphPage
from BusSpyTool.ui.log_page import LogDock, LogPage
from BusSpyTool.ui.send_page import SendPage
from BusSpyTool.ui.signal_page import SignalPage
from BusSpyTool.ui.stat_page import StatPage
from BusSpyTool.ui.trace_page import TracePage
from BusSpyTool.utils.logger import logger

REFRESH_MS = 100          # UI tick。10 Hz 足够人眼，又能把渲染成本摊薄

# ttkbootstrap 2.x exposes light/dark pairs (bootstrap-light, nord-dark, ...).
# Keep the pre-2.0 names as valid legacy aliases for settings migration.
LEGACY_LIGHT_THEMES = ("litera", "cosmo", "flatly", "journal", "lumen",
                       "minty", "pulse", "sandstone", "united", "yeti",
                       "morph", "simplex", "cerculean")
LEGACY_DARK_THEMES = ("darkly", "cyborg", "superhero", "solar", "vapor")
try:  # Internal but stable for the 2.x release line.
    from ttkbootstrap.themes.builtin import CURATED_THEMES as _CURATED
    LIGHT_THEMES = tuple(f"{theme.name}-light" for theme in _CURATED)
    DARK_THEMES = tuple(f"{theme.name}-dark" for theme in _CURATED)
except Exception:  # pragma: no cover - older ttkbootstrap
    LIGHT_THEMES = LEGACY_LIGHT_THEMES
    DARK_THEMES = LEGACY_DARK_THEMES
ALL_THEMES = LIGHT_THEMES + DARK_THEMES + LEGACY_LIGHT_THEMES + \
             LEGACY_DARK_THEMES
DEFAULT_THEME = LIGHT_THEMES[0] if LIGHT_THEMES else "litera"


def is_dark_theme(name: str) -> bool:
    return name.endswith("-dark") or name in LEGACY_DARK_THEMES

CONN_USB = "USB (CDC)"
CONN_UDP = "网络 (UDP)"
CONN_MOCK = "模拟设备"


class MainWindow(tb.Window):
    def __init__(self):
        self.settings = self._load_settings()
        # 不能在 super().__init__ 之前碰 self.style —— 那时它还是 None。
        # 直接拿已知主题名校验，菜单里也只提供这些。
        theme = self.settings.get("theme", DEFAULT_THEME)
        if theme not in ALL_THEMES:
            theme = DEFAULT_THEME
        # Pick the scale of the monitor the window will open on, not blindly
        # the primary monitor. Saved geometry is the best hint we have before
        # the Tk root exists.
        self._ui_scale = self._startup_ui_scale()
        self._manual_scale = self.settings.get("ui_scale") is not None
        # On Linux, Tk already derives scaling from Xft.dpi. Only pass an
        # explicit value when we have something meaningful to say (manual
        # zoom or a detected non-default scale).
        scaling = tk_scaling_for(self._ui_scale)
        if (sys.platform != "win32" and not self._manual_scale and
                abs(self._ui_scale - 1.0) < 0.01):
            scaling = None
        self._scale_job = None
        self._applying_scale = False
        self._scale_sync_enabled = False
        self._last_px_w = 0
        self._last_px_h = 0
        self._last_work_area = None
        super().__init__(themename=theme, scaling=scaling)
        self.withdraw()            # 先藏起来，搭完再定位显示，避免闪烁

        self.title(app_meta.DEVICE_NAME)
        self.minsize(
            min(self._scaled_px(1100), max(800, self.winfo_screenwidth() - 80)),
            min(self._scaled_px(680), max(600, self.winfo_screenheight() - 120)))
        self.bind_all("<Control-s>", lambda _e: self._save_project())
        self.bind_all("<Control-o>", lambda _e: self._open_project())

        self.buffer = TraceBuffer()
        self.databases = DatabaseManager()
        self.device = None
        self._pages = {}
        self.e2e_configs = {}
        # 页面在 _build() 里创建时就会注册/标脏，必须先于 _build 初始化
        self._frame_listeners = []
        self.project = Project()
        self._loading_project = False

        try:
            self._build()
            apply_window_icon(self)
            self._apply_chrome()
            self._update_title()
        finally:
            self._restore_geometry()

        self.protocol("WM_DELETE_WINDOW", self._on_close)
        self.bind("<Configure>", self._on_window_configure, add="+")
        self.after(1500, self._enable_scale_sync)
        self.after(1000, self._track_window_metrics)
        self.after(REFRESH_MS, self._tick)

    def _startup_ui_scale(self) -> float:
        """Use the manual zoom, else detect the monitor holding saved geometry.

        The saved geometry's DPI is queried before Tk is created, so the first
        frame is already at the right scale and never visibly jumps.
        """
        saved = self.settings.get("ui_scale")
        try:
            if saved is not None and 0.75 <= float(saved) <= 3.0:
                return float(saved)
        except (TypeError, ValueError):
            pass
        x = y = None
        geometry = self.settings.get("window_geometry")
        if geometry:
            try:
                _size, sx, sy = geometry.split("+", 2)
                x, y = int(sx) + 40, int(sy) + 30
            except (ValueError, TypeError):
                pass
        if x is None:
            # No saved position: _restore_geometry centers on the primary
            # monitor, so the primary monitor's scale is the correct one.
            x, y = 1, 1
        scale = detect_ui_scale(x, y)
        logger.info("界面缩放：%.0f%%", scale * 100)
        return scale

    def _scaled_px(self, value: float) -> int:
        return max(1, int(round(value * self._ui_scale)))

    def _restore_geometry(self):
        """Restore a normal window that keeps the title bar and Dock visible.

        A saved rectangle is rejected when it is off the virtual desktop or
        larger than the desktop. This prevents a window dragged to a
        high-resolution secondary monitor from reopening huge on the primary
        monitor.
        """
        screen_w = self.winfo_screenwidth()
        screen_h = self.winfo_screenheight()
        bounds = virtual_screen() or (0, 0, screen_w, screen_h)
        vx, vy, vw, vh = bounds
        max_w, max_h = vw - 80, vh - 120
        geometry = self.settings.get("window_geometry")
        if geometry:
            try:
                size, x, y = geometry.split("+", 2)
                width, height = (int(v) for v in size.split("x"))
                x, y = int(x), int(y)
                saved_scale = self.settings.get("window_geometry_scale")
                try:
                    ratio = (self._ui_scale / float(saved_scale)
                             if saved_scale else 1.0)
                except (TypeError, ValueError, ZeroDivisionError):
                    ratio = 1.0
                width = max(640, int(width * ratio))
                height = max(480, int(height * ratio))
                fits = (
                    width <= max_w and height <= max_h and
                    vx <= x <= vx + vw - width and
                    vy <= y <= vy + vh - height)
                if fits:
                    self.geometry(f"{width}x{height}+{x}+{y}")
                    self.deiconify()
                    return
            except (ValueError, TypeError):
                pass
        # Saved geometry is unusable (screen changed or monitor removed).
        # Center on the primary monitor and use its scale, not the scale of
        # the monitor where the old geometry used to live.
        if not self._manual_scale:
            primary_scale = detect_ui_scale(screen_w // 2, screen_h // 2)
            if abs(primary_scale - self._ui_scale) >= 0.01:
                self._ui_scale = primary_scale
                self.scale_var.set(f"{int(round(primary_scale * 100))}%")
                apply_ui_scale(self, primary_scale)
        show_centered(self, min(self._scaled_px(1500), screen_w - 80),
                      min(self._scaled_px(900), screen_h - 120))

    # ---------- 布局 ----------

    def _build(self):
        self._build_menubar()
        self._build_toolbar()

        body = tb.Panedwindow(self, orient="horizontal")
        body.pack(fill=BOTH, expand=True, padx=8, pady=(0, 4))

        left = tb.Labelframe(body, text="数据库", padding=4)
        self._build_db_tree(left)
        body.add(left, weight=2)

        right = tb.Frame(body)
        self.notebook = tb.Notebook(right, bootstyle="info")
        self.notebook.pack(fill=BOTH, expand=True)
        for key, title, factory in (
                ("trace", "Trace", TracePage),
                ("graph", "波形", GraphPage),
                ("send", "发送", SendPage),
                ("signal", "信号", SignalPage),
                ("stat", "统计", StatPage),
                ("eth", "以太网", EthPage),
                ("log", "日志", LogPage)):
            page = factory(self.notebook, self)
            self.notebook.add(page, text=title)
            self._pages[key] = page
        body.add(right, weight=5)

        self.log_dock = LogDock(self, self)
        self.log_dock.pack(fill=X, padx=8, pady=(0, 2))
        self._build_statusbar()

    def _build_menubar(self):
        bar = tb.Frame(self, padding=(6, 3))
        bar.pack(fill=X)
        self._menus = []

        file_menu = self._add_menu(bar, "工程")
        file_menu.add_command(label="新建工程", command=self._new_project)
        file_menu.add_command(label="打开工程…", command=self._open_project)
        self._last_project_item = file_menu.add_command(
            label="打开上次工程", command=self._open_last_project)
        file_menu.add_separator()
        file_menu.add_command(label="保存工程", command=self._save_project)
        file_menu.add_command(label="工程另存为…", command=self._save_project_as)
        file_menu.add_separator()
        file_menu.add_command(label="导出 Trace 为 CSV…", command=self._export_csv)
        file_menu.add_separator()
        file_menu.add_command(label="退出", command=self._on_close)

        db_menu = self._add_menu(bar, "数据库")
        db_menu.add_command(label="加载 DBC / ARXML…", command=self._load_database)
        db_menu.add_command(label="移除选中", command=self._remove_database)
        db_menu.add_command(label="全部卸载", command=self._clear_databases)

        dev_menu = self._add_menu(bar, "设备")
        dev_menu.add_command(label="连接", command=self.connect)
        dev_menu.add_command(label="断开", command=self.disconnect)
        dev_menu.add_separator()
        dev_menu.add_command(label="Bus On", command=lambda: self._bus(True))
        dev_menu.add_command(label="Bus Off", command=lambda: self._bus(False))
        dev_menu.add_command(label="复位设备", command=self._reset_device)
        dev_menu.add_separator()
        dev_menu.add_command(label="CAN-FD / TDC 配置…",
                             command=self._open_canfd_config)
        self._dev_menu = dev_menu

        theme_menu = self._add_menu(bar, "主题")
        self.theme_var = tk.StringVar(value=self.style.theme.name)
        light = tk.Menu(theme_menu, tearoff=0)
        dark = tk.Menu(theme_menu, tearoff=0)
        names = sorted(self.style.theme_names())
        for name in names:
            target = dark if is_dark_theme(name) else light
            target.add_radiobutton(label=name, value=name,
                                   variable=self.theme_var,
                                   command=self._on_theme_change)
        theme_menu.add_cascade(label="浅色", menu=light)
        theme_menu.add_cascade(label="深色", menu=dark)
        self._menus.extend([light, dark])

        view_menu = self._add_menu(bar, "视图")
        zoom_menu = tk.Menu(view_menu, tearoff=0)
        self.scale_var = tk.StringVar(
            value=f"{int(round(self._ui_scale * 100))}%")
        for percent in (100, 125, 150, 175, 200):
            zoom_menu.add_radiobutton(
                label=f"{percent}%", value=f"{percent}%",
                variable=self.scale_var,
                command=lambda p=percent: self._set_ui_scale(p / 100.0))
        view_menu.add_cascade(label="界面缩放", menu=zoom_menu)
        view_menu.add_command(label="重新检测缩放",
                              command=self._redetect_ui_scale)
        self._menus.append(zoom_menu)

        help_menu = self._add_menu(bar, "帮助")
        help_menu.add_command(label="关于", command=self._about)

    def _add_menu(self, parent, text):
        # Use a normal ttkbootstrap Button and post the classic Tk menu on
        # click. ttk's Menubutton always draws an indicator arrow, which looks
        # heavy in this flat toolbar.
        button = tb.Button(parent, text=text, bootstyle="light",
                           padding=(10, 2))
        button.pack(side=LEFT, padx=1)
        menu = tk.Menu(button, tearoff=0)

        def post_menu(_event=None, anchor=button, popup=menu):
            try:
                popup.tk_popup(anchor.winfo_rootx(),
                               anchor.winfo_rooty() + anchor.winfo_height())
            finally:
                popup.grab_release()

        button.configure(command=post_menu)
        self._menus.append(menu)
        return menu

    def _build_toolbar(self):
        bar = tb.Frame(self, padding=(8, 4))
        bar.pack(fill=X)

        tb.Label(bar, text="连接方式").pack(side=LEFT, padx=(0, 4))
        self.conn_mode = tk.StringVar(value=self.settings.get("conn_mode", CONN_USB))
        self.conn_combo = tb.Combobox(
            bar, textvariable=self.conn_mode, width=11, state="readonly",
            values=[CONN_USB, CONN_UDP, CONN_MOCK])
        self.conn_combo.pack(side=LEFT)
        self.conn_combo.bind("<<ComboboxSelected>>",
                             lambda _e: self._on_conn_mode())

        self.target_var = tk.StringVar(value=self.settings.get("target", ""))
        self.target_combo = tb.Combobox(bar, textvariable=self.target_var,
                                        width=12)
        self.target_combo.pack(side=LEFT, padx=6)
        self.target_var.trace_add("write",
                                  lambda *_: self._fit_toolbar_combos())
        tb.Button(bar, text="刷新", bootstyle="secondary-outline", width=4,
                  command=self._refresh_targets).pack(side=LEFT)

        tb.Separator(bar, orient="vertical").pack(side=LEFT, fill=Y, padx=10)
        self.connect_btn = tb.Button(bar, text="连接", bootstyle="success",
                                     command=self.connect)
        self.connect_btn.pack(side=LEFT, padx=2)
        self.disconnect_btn = tb.Button(bar, text="断开", bootstyle="danger-outline",
                                        command=self.disconnect, state="disabled")
        self.disconnect_btn.pack(side=LEFT, padx=2)

        tb.Separator(bar, orient="vertical").pack(side=LEFT, fill=Y, padx=10)
        self.pause_var = tk.BooleanVar(value=False)
        tb.Checkbutton(bar, text="暂停采集", variable=self.pause_var,
                       command=self._on_pause,
                       bootstyle="round-toggle").pack(side=LEFT, padx=4)
        tb.Button(bar, text="清空", bootstyle="warning-outline",
                  command=self._clear_all).pack(side=LEFT, padx=4)

        self._refresh_targets()
        self._on_conn_mode()

    def _build_db_tree(self, parent):
        self.db_tree = tb.Treeview(parent, show="tree", bootstyle="info")
        self.db_tree.column("#0", width=self._scaled_px(360),
                            minwidth=self._scaled_px(260))
        vsb = tb.Scrollbar(parent, orient="vertical",
                           command=self.db_tree.yview, bootstyle="round")
        self.db_tree.configure(yscrollcommand=vsb.set)
        vsb.pack(side=RIGHT, fill=Y)
        self.db_tree.pack(side=LEFT, fill=BOTH, expand=True)
        node_font = ("Consolas", 10)
        self.db_tree.tag_configure("simulated", background="#c8e6c9",
                                   foreground="#1b5e20", font=node_font)
        self.db_tree.tag_configure("node", foreground="#2c3e50",
                                   font=node_font)
        self.db_tree.bind("<Double-1>", self._on_db_tree_double)
        self.db_tree.bind("<Motion>", self._show_db_tooltip)
        self.db_tree.bind("<Leave>", lambda _e: self._hide_db_tooltip())
        self._db_tooltips = {}
        self._db_tooltip = None

    def _build_statusbar(self):
        bar = tb.Frame(self, padding=(10, 4))
        bar.pack(fill=X)
        self.status_conn = tb.Label(bar, text="未连接", bootstyle="secondary")
        self.status_conn.pack(side=LEFT)
        self._sep(bar)
        self.status_load = tb.Label(bar, text="负载 -", bootstyle="secondary")
        self.status_load.pack(side=LEFT)
        self._sep(bar)
        self.status_frames = tb.Label(bar, text="Rx 0  Tx 0", bootstyle="secondary")
        self.status_frames.pack(side=LEFT)
        self._sep(bar)
        self.status_err = tb.Label(bar, text="-", bootstyle="secondary")
        self.status_err.pack(side=LEFT)
        self.status_db = tb.Label(bar, text="无数据库", bootstyle="secondary")
        self.status_db.pack(side=RIGHT)

    @staticmethod
    def _sep(parent):
        tb.Separator(parent, orient="vertical").pack(side=LEFT, fill=Y, padx=10)

    # ---------- 连接 ----------

    def _fit_toolbar_combos(self):
        """Size the two toolbar combos to their contents, not fixed columns."""
        def width_for(values, current, minimum, maximum=34):
            texts = [str(value) for value in values if value is not None]
            if current:
                texts.append(str(current))
            return max(minimum, min(maximum,
                                    max((len(text) for text in texts),
                                        default=minimum) + 2))

        try:
            self.conn_combo.configure(width=width_for(
                self.conn_combo.cget("values"), self.conn_mode.get(), 11, 18))
            self.target_combo.configure(width=width_for(
                self.target_combo.cget("values"), self.target_var.get(),
                12, 36))
        except tk.TclError:
            pass

    def _on_conn_mode(self):
        mode = self.conn_mode.get()
        if mode == CONN_MOCK:
            self.target_combo.configure(state="disabled")
            self.target_var.set("内置模拟器（无需硬件）")
        else:
            self.target_combo.configure(state="normal")
            self._refresh_targets()
        self._fit_toolbar_combos()

    def _refresh_targets(self):
        mode = self.conn_mode.get()
        if mode == CONN_USB:
            candidates = SerialTransport.list_candidates()
            self._port_map = {display: dev for dev, display in candidates}
            values = list(self._port_map)
            self.target_combo.configure(values=values)
            if values and self.target_var.get() not in self._port_map:
                self.target_var.set(values[0])
            if not values:
                self.target_var.set("")
        elif mode == CONN_UDP:
            self._port_map = {}
            self.target_combo.configure(values=["192.168.1.50:8000"])
            if ":" not in self.target_var.get():
                self.target_var.set("192.168.1.50:8000")
        else:
            self._port_map = {}
        self._fit_toolbar_combos()

    def connect(self):
        if self.device is not None:
            return
        mode = self.conn_mode.get()
        try:
            if mode == CONN_MOCK:
                device = MockDevice(frame_rate=400)
            elif mode == CONN_USB:
                target = self.target_var.get().strip()
                if not target:
                    messagebox.showwarning("没有串口",
                                           "未找到 ESP32 设备。请插好 USB 后点「刷新」。")
                    return
                port = getattr(self, "_port_map", {}).get(target, target)
                device = Device.over_usb(port, baudrate=115200)
            else:
                target = self.target_var.get().strip()
                host, _, port_text = target.partition(":")
                device = Device.over_udp(host, int(port_text or 8000))
        except ValueError as error:
            messagebox.showerror("连接参数错误", str(error))
            return

        device.add_listener(self.buffer.extend)
        for callback in self._frame_listeners:
            device.add_listener(callback)
        if not device.connect():
            messagebox.showerror("连接失败", "无法打开链路，详见日志页")
            return

        self.device = device
        self._apply_capabilities(device.capabilities)
        self.connect_btn.configure(state="disabled")
        self.disconnect_btn.configure(state="normal")
        self.status_conn.configure(text=f"已连接  {self._device_text()}",
                                   bootstyle="success")

    def _hardware_snapshot(self) -> Dict[str, Any]:
        capabilities = getattr(self, "capabilities", None)
        if capabilities is None:
            return {}
        info = capabilities.info
        snapshot = {
            "source": capabilities.source,
            "profile": (info.hw_profile if info else ""),
            "version": (info.hw_version if info else ""),
            "model": (info.model if info else ""),
            "serial": (info.serial if info else ""),
            "endpoints": sorted(capabilities.available_channels),
        }
        return {key: value for key, value in snapshot.items() if value != ""}

    def _validate_project_hardware(self, capabilities) -> None:
        stored = getattr(self.project, "hardware", {}) or {}
        if not stored or capabilities is None:
            return
        stored_endpoints = set(stored.get("endpoints") or [])
        current = set(capabilities.available_channels)
        missing = sorted(stored_endpoints - current)
        stored_profile = stored.get("profile") or ""
        current_profile = (capabilities.info.hw_profile
                           if capabilities.info else "")
        if missing:
            logger.warning("工程绑定的端点 %s 在当前设备上不存在，"
                           "相关发送/接收不会自动路由", missing)
            self.status_conn.configure(
                text=f"已连接  {self._device_text()}  ·  缺少端点 {missing}，"
                     f"请重新绑定",
                bootstyle="danger")
        elif (stored_profile and current_profile and
              stored_profile != current_profile):
            logger.warning("工程硬件 profile '%s' 与当前设备 '%s' 不一致，"
                           "未自动恢复旧端点映射", stored_profile,
                           current_profile)
            self.status_conn.configure(
                text=f"已连接  {self._device_text()}  ·  硬件 profile 不一致",
                bootstyle="warning")

    def _apply_capabilities(self, capabilities) -> None:
        """Push the negotiated endpoint manifest into the pages and status."""
        self.capabilities = capabilities
        for key in ("send", "signal", "trace", "eth"):
            page = self._pages.get(key)
            apply = getattr(page, "apply_capabilities", None)
            if apply is not None:
                try:
                    apply(capabilities)
                except Exception as error:
                    logger.warning("%s 页能力应用失败: %s", key, error)
        has_can = capabilities is not None and any(
            capabilities.can_tx(chn)
            for chn in capabilities.available_channels)
        if getattr(self, "_dev_menu", None) is not None:
            try:
                self._dev_menu.entryconfigure(
                    "CAN-FD / TDC 配置…",
                    state="normal" if has_can else "disabled")
            except tk.TclError:
                pass
        if capabilities is not None and capabilities.source != "device":
            self.status_conn.configure(
                text=f"已连接  {self._device_text()}  ·  "
                     f"{capabilities.source_text}",
                bootstyle="warning" if capabilities.source == "unknown"
                else "info")
        if capabilities is not None:
            self._validate_project_hardware(capabilities)

    def disconnect(self):
        if self.device is None:
            return
        self.device.disconnect()
        self.device = None
        self._apply_capabilities(None)
        self._pages["send"].on_disconnect()
        self.connect_btn.configure(state="normal")
        self.disconnect_btn.configure(state="disabled")
        self.status_conn.configure(text="未连接", bootstyle="secondary")

    def _device_text(self):
        if self.device is None:
            return "-"
        if isinstance(self.device, MockDevice):
            return "模拟设备"
        return self.device.description

    def require_device(self) -> bool:
        if self.device is None:
            messagebox.showwarning("未连接", "请先连接设备（可先用「模拟设备」试界面）")
            return False
        return True

    def _bus(self, on: bool):
        if self.require_device():
            self.device.bus_on() if on else self.device.bus_off()

    def _reset_device(self):
        if self.require_device():
            self.device.reset()

    def _open_canfd_config(self):
        if not self.require_device():
            return
        from BusSpyTool.ui.canfd_config import CanFdConfigDialog
        CanFdConfigDialog(self, self)

    # ---------- 数据库 ----------

    def _load_database(self):
        filenames = filedialog.askopenfilenames(
            title="加载 CAN 数据库",
            filetypes=[("CAN 数据库", "*.dbc *.arxml *.kcd *.sym"),
                       ("DBC", "*.dbc"), ("ARXML", "*.arxml"),
                       ("所有文件", "*.*")])
        loaded = 0
        for path in filenames:
            if not path.lower().endswith(SUPPORTED_SUFFIXES):
                logger.warning("跳过不支持的文件：%s", path)
                continue
            database = load_database_with_progress(self, path)
            if database is None:
                continue                    # cancelled channel/node dialog
            if database.load_error:
                messagebox.showerror(
                    "加载失败",
                    f"{os.path.basename(path)}\n\n{database.load_error}")
                continue
            self.databases.add_loaded(database)
            loaded += 1
        self._reload_db_tree()
        if loaded:
            self.mark_project_dirty()

    def _remove_database(self):
        selection = self.db_tree.selection()
        for iid in selection:
            if iid.startswith("db::"):
                self.databases.remove(iid[4:])
        self._reload_db_tree()
        if selection:
            self.mark_project_dirty()

    def _clear_databases(self):
        self.databases.clear()
        self._reload_db_tree()
        self.mark_project_dirty()

    def _sync_e2e_configs(self):
        configs = {}
        for database in self.databases.databases:
            configs.update(getattr(database, "e2e_configs", {}) or {})
        self.e2e_configs.clear()
        self.e2e_configs.update(configs)

    def _reload_db_tree(self):
        self._sync_e2e_configs()
        self.db_tree.delete(*self.db_tree.get_children())
        for database in self.databases.databases:
            short_name = database.name
            if len(short_name) > 30:
                short_name = short_name[:27] + "..."
            roles = ",".join(sorted(database.simulated_nodes)) or "-"
            if database.load_error:
                label = f"[加载失败] {short_name}"
            elif database.network:
                label = (f"{database.active_channel} | 模拟 {roles} | "
                         f"{short_name} ({len(database.messages)})")
            elif database.simulated_nodes:
                label = (f"模拟 {roles} | "
                         f"{short_name} ({len(database.messages)})")
            else:
                label = f"{short_name} ({len(database.messages)})"
            full_label = database.name
            if database.network:
                full_label = (f"{database.active_channel} | 模拟 {roles}" +
                              chr(10) + database.name)
            elif database.simulated_nodes:
                full_label = f"模拟 {roles}" + chr(10) + database.name
            root = self.db_tree.insert("", END, iid=f"db::{database.path}",
                                       text=label, open=True)
            self._db_tooltips[root] = full_label
            if database.load_error:
                continue
            node_names = (list(database.network.nodes)
                          if database.network else database.nodes)
            if node_names:
                nodes_root = self.db_tree.insert(
                    root, END, text=f"节点 ({len(node_names)})", open=True)
                for node in node_names:
                    selected = node in database.simulated_nodes
                    if database.network:
                        channel_infos = [info for info in
                                         database.all_channel_messages
                                         if info.channel ==
                                         database.active_channel]
                        tx = sum(1 for info in channel_infos
                                 if database.message_is_tx(info, [node]))
                        rx = len(channel_infos) - tx
                    else:
                        tx = sum(1 for info in database.messages
                                 if node in info.senders)
                        rx = sum(1 for info in database.messages
                                 if node in info.receivers)
                    marker = "●" if selected else "○"
                    node_iid = f"node::{database.path}::{node}"
                    self._db_tooltips[node_iid] = (
                        f"双击切换模拟节点：{node}\n"
                        f"模拟后该节点发送的报文记为 TX，其余记为 RX")
                    self.db_tree.insert(
                        nodes_root, END,
                        iid=node_iid,
                        text=f"{marker} {node:<10}   TX {tx:3d}   RX {rx:3d}",
                        tags=("simulated",) if selected else ("node",))
            messages = self.db_tree.insert(root, END, text="报文", open=False)
            # 只挂前 500 条，几万条报文全挂进 Treeview 会卡住界面
            for info in database.messages[:500]:
                direction = ("TX " if database.message_is_tx(info) else "RX ")
                node = self.db_tree.insert(
                    messages, END,
                    text=f"{direction}{info.id_text()}  {info.name}")
                for signal in info.signals[:200]:
                    unit = f"  [{signal.unit}]" if signal.unit else ""
                    self.db_tree.insert(node, END, text=f"{signal.name}{unit}")
            if len(database.messages) > 500:
                self.db_tree.insert(messages, END,
                                    text=f"…另有 {len(database.messages) - 500} 条")
        count = self.databases.message_count
        self.status_db.configure(
            text=f"{len(self.databases)} 个数据库 / {count} 条报文"
            if count else "无数据库")

    def _show_db_tooltip(self, event):
        iid = self.db_tree.identify_row(event.y)
        text = self._db_tooltips.get(iid)
        if not text:
            self._hide_db_tooltip()
            return
        if (self._db_tooltip is not None and
                getattr(self._db_tooltip, "_text", None) == text):
            self._db_tooltip.geometry(f"+{event.x_root + 14}+{event.y_root + 12}")
            return
        self._hide_db_tooltip()
        try:
            tip = tk.Toplevel(self)
            tip.overrideredirect(True)
            tip.attributes("-topmost", True)
            label = tk.Label(tip, text=text, justify="left", anchor="w",
                             background="#ffffe0", relief="solid", borderwidth=1,
                             padx=6, pady=3)
            label.pack()
            tip.geometry(f"+{event.x_root + 14}+{event.y_root + 12}")
            tip._text = text
            self._db_tooltip = tip
        except tk.TclError:
            self._db_tooltip = None

    def _hide_db_tooltip(self):
        if self._db_tooltip is not None:
            try:
                self._db_tooltip.destroy()
            except tk.TclError:
                pass
            self._db_tooltip = None

    def _on_db_tree_double(self, event):
        iid = self.db_tree.identify_row(event.y)
        if iid and iid.startswith("node::"):
            _prefix, path, node = iid.split("::", 2)
            database = next((db for db in self.databases.databases
                             if db.path == path), None)
            if database is None:
                return
            selected = set(database.simulated_nodes)
            if node in selected:
                # ARXML 至少保留一个模拟节点；DBC 允许清空（只监视不模拟）
                if database.network and len(selected) <= 1:
                    return
                selected.remove(node)
                action = "取消模拟"
            else:
                selected.add(node)
                action = "模拟"
            database.set_selection(database.active_channel, selected)
            logger.info("%s节点: %s；当前模拟 %s", action, node,
                        ", ".join(sorted(selected)))
            self._reload_db_tree()
            self.mark_project_dirty()
            return
        if not iid or not iid.startswith("db::"):
            return
        path = iid[4:]
        database = next((db for db in self.databases.databases
                         if db.path == path), None)
        if database is None or not database.network:
            return
        picker = NetworkDialog(self, database)
        self.wait_window(picker)
        if picker.result is None:
            return
        database.set_selection(*picker.result)
        self._reload_db_tree()
        self.mark_project_dirty()

    # 给各页面用的查询接口
    def arxml_channels(self):
        channels = []
        for database in self.databases.databases:
            for channel in getattr(database, "channels", []) or []:
                if channel not in channels:
                    channels.append(channel)
        return channels

    def set_arxml_channel(self, channel: str):
        old = self.current_arxml_channel()
        for database in self.databases.databases:
            if database.network and channel in database.channels:
                database.set_selection(channel, database.simulated_nodes)
        self._reload_db_tree()
        self.mark_project_dirty()
        if old != channel:
            logger.info("切换 ARXML 通道: %s -> %s", old or "-", channel)

    def current_arxml_channel(self):
        for database in self.databases.databases:
            if database.network and database.active_channel:
                return database.active_channel
        return None

    def lookup_message(self, frame):
        return self.databases.lookup(frame.can_id, frame.ide, frame.chn)

    def decode_frame(self, frame):
        return self.databases.decode(frame.can_id, frame.data, frame.ide,
                                     frame.chn)

    def register_frame_listener(self, callback):
        """页面注册帧回调。连接前注册的，在 connect 时一并挂到设备上。

        回调在**接收线程**里被调用，不要在里面碰 Tk 控件。
        """
        self._frame_listeners.append(callback)
        if self.device is not None:
            self.device.add_listener(callback)

    # ---------- 工程 ----------

    def mark_project_dirty(self):
        """页面改了配置就调一下。加载工程期间不标脏，否则刚打开就显示已修改。"""
        if self._loading_project:
            return
        self.project.mark_dirty()
        self._update_title()

    def _update_title(self):
        self.title(f"{app_meta.DEVICE_NAME} — {self.project.display_name}")

    def _collect_project(self) -> Project:
        project = self.project
        snapshot = self._hardware_snapshot()
        if snapshot:
            project.hardware = snapshot
        project.databases = []
        for db in self.databases.databases:
            item = {"path": db.path, "channel": db.chn}
            if db.network:
                item["arxml_channel"] = db.active_channel
            if db.simulated_nodes:
                item["nodes"] = sorted(db.simulated_nodes)
            project.databases.append(item)
        project.device = {"mode": self.conn_mode.get(),
                          "target": self.target_var.get()}
        for key, attr in (("send", "transmit"), ("signal", "watch"),
                          ("graph", "graph"), ("trace", "trace")):
            page = self._pages.get(key)
            if page is not None and hasattr(page, "to_config"):
                setattr(project, attr, page.to_config())
        try:
            geometry = self.winfo_geometry()
        except tk.TclError:
            geometry = ""
        project.layout = {"active_tab": self.notebook.index(self.notebook.select()),
                          "window_geometry": geometry}
        return project

    def _apply_project(self, project: Project):
        self._loading_project = True
        try:
            self.databases.clear()
            for item in project.databases:
                path = item.get("path")
                if not path or not os.path.isfile(path):
                    logger.warning("工程里的数据库不存在，跳过：%s", path)
                    continue
                database = load_database_with_progress(
                    self, path, int(item.get("channel", 0)),
                    channel=item.get("arxml_channel"),
                    nodes=item.get("nodes"), ask_selection=False)
                if database is None:
                    continue
                if database.load_error:
                    logger.error("加载失败 %s: %s", path, database.load_error)
                else:
                    self.databases.add_loaded(database)
            self._reload_db_tree()

            device = project.device or {}
            if device.get("mode"):
                self.conn_mode.set(device["mode"])
                self._on_conn_mode()
            if device.get("target"):
                self.target_var.set(device["target"])

            for key, attr in (("send", "transmit"), ("signal", "watch"),
                              ("graph", "graph"), ("trace", "trace")):
                page = self._pages.get(key)
                data = getattr(project, attr, None)
                if page is not None and hasattr(page, "from_config") and data:
                    try:
                        page.from_config(data)
                    except Exception as error:
                        logger.warning("%s 页恢复配置失败: %s", key, error)

            layout = project.layout or {}
            if layout.get("window_geometry"):
                try:
                    self.geometry(layout["window_geometry"])
                except tk.TclError:
                    pass
            if isinstance(layout.get("active_tab"), int):
                try:
                    self.notebook.select(layout["active_tab"])
                except tk.TclError:
                    pass
        finally:
            self._loading_project = False
        self.project = project
        self.project.dirty = False
        self._update_title()

    def _confirm_discard(self) -> bool:
        """有未保存改动时问一声。返回 False 表示用户取消了操作。"""
        if not self.project.dirty:
            return True
        answer = messagebox.askyesnocancel(
            "未保存的改动", f"工程「{self.project.display_name}」有未保存的改动，"
                            f"要先保存吗？")
        if answer is None:
            return False
        if answer:
            return self._save_project()
        return True

    def _new_project(self):
        if not self._confirm_discard():
            return
        self.databases.clear()
        self._reload_db_tree()
        for key in ("send", "signal", "graph"):
            page = self._pages.get(key)
            if page is not None and hasattr(page, "from_config"):
                page.from_config([])
        self.project = Project()
        self._update_title()

    def _open_project(self, path=None):
        if path is None:
            if not self._confirm_discard():
                return
            path = filedialog.askopenfilename(
                title="打开工程",
                filetypes=[("BusSpy 工程", f"*{PROJECT_SUFFIX}"), ("所有文件", "*.*")])
        if not path:
            return
        try:
            project = Project.load(path)
        except (OSError, ValueError) as error:
            messagebox.showerror("打开失败", f"{path}\n\n{error}")
            return
        self._apply_project(project)

    def _ask_auto_open(self) -> None:
        auto = messagebox.askyesno(
            "下次自动打开",
            "下次启动时自动打开此工程？" + chr(10) +
            "默认否，只有本次选择“是”才自动加载。",
            parent=self)
        self.settings["auto_open_project"] = bool(auto)
        try:
            self._save_settings()
        except Exception:
            pass

    def _save_project(self) -> bool:
        if not self.project.path:
            return self._save_project_as()
        project = self._collect_project()
        if not project.save():
            messagebox.showerror("保存失败", "详见日志页")
            return False
        self._update_title()
        self._ask_auto_open()
        return True

    def _save_project_as(self) -> bool:
        path = filedialog.asksaveasfilename(
            title="工程另存为", defaultextension=PROJECT_SUFFIX,
            filetypes=[("BusSpy 工程", f"*{PROJECT_SUFFIX}")])
        if not path:
            return False
        project = self._collect_project()
        # 先定路径再序列化，否则相对路径算不对
        project.path = os.path.abspath(path)
        if not project.save(path):
            messagebox.showerror("保存失败", "详见日志页")
            return False
        self._update_title()
        self._ask_auto_open()
        return True

    # ---------- 采集 ----------

    def _on_pause(self):
        self.buffer.set_paused(self.pause_var.get())

    def _clear_all(self):
        self.buffer.clear()
        self._pages["trace"].rebuild()

    def _export_csv(self):
        frames = self.buffer.all_frames()
        if not frames:
            messagebox.showinfo("没有数据", "Trace 缓冲是空的")
            return
        path = filedialog.asksaveasfilename(
            title="导出 Trace", defaultextension=".csv",
            initialdir=paths.trace_dir(),
            filetypes=[("CSV", "*.csv")])
        if not path:
            return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        try:
            with open(path, "w", encoding="utf-8-sig", newline="") as handle:
                writer = csv.writer(handle)
                writer.writerow(("time_s", "chn", "dir", "id", "name",
                                 "dlc", "type", "data"))
                for frame in frames:
                    info = self.lookup_message(frame)
                    writer.writerow((
                        f"{frame.ts_us / 1e6:.6f}", frame.chn,
                        frame.direction, frame.id_text(),
                        info.name if info else "", len(frame.data),
                        TracePage._frame_type(frame), frame.data_text()))
        except OSError as error:
            messagebox.showerror("导出失败", str(error))
            return
        logger.info("已导出 %d 帧到 %s", len(frames), path)

    # ---------- 刷新 ----------

    def _tick(self):
        try:
            current = self.notebook.index(self.notebook.select())
            # 只刷新当前可见页 + 日志，隐藏页不renders —— 这是不卡的关键之一
            keys = list(self._pages)
            if 0 <= current < len(keys):
                page = self._pages[keys[current]]
                if hasattr(page, "refresh"):
                    page.refresh()
            if keys[current] != "log":
                self._pages["log"].refresh()
            self.log_dock.refresh()
            self._refresh_status()
        except Exception as error:
            logger.debug("UI tick 异常: %s", error)
        finally:
            self.after(REFRESH_MS, self._tick)

    def _refresh_status(self):
        if self.device is None:
            return
        stat = self.device.stat
        counters = self.device.counters
        self.status_load.configure(text=f"负载(估算) {stat.bus_load_percent:.1f}%")
        self.status_frames.configure(
            text=f"Rx {counters.rx_frames:,}  Tx {counters.tx_frames:,}")
        ok = stat.err_name == "ACTIVE"
        self.status_err.configure(text=stat.err_name,
                                  bootstyle="success" if ok else "danger")

    # ---------- 主题 / 显示缩放 / 关闭 ----------

    def _on_window_configure(self, event):
        """Debounce monitor changes while the user drags the window."""
        if sys.platform != "win32":
            return
        if not self._scale_sync_enabled:
            return
        if event.widget is not self or self.state() != "normal":
            return
        if self._applying_scale or self._manual_scale:
            return
        if self._scale_job is not None:
            try:
                self.after_cancel(self._scale_job)
            except tk.TclError:
                pass
        self._scale_job = self.after(250, self._sync_scale_to_monitor)

    def _sync_scale_to_monitor(self):
        self._scale_job = None
        if not self.winfo_exists() or self.state() != "normal":
            return
        center_x = self.winfo_rootx() + self.winfo_width() // 2
        center_y = self.winfo_rooty() + self.winfo_height() // 2
        new_scale = detect_ui_scale(center_x, center_y)
        old_scale = self._ui_scale
        if abs(new_scale - old_scale) < 0.01:
            return
        self._applying_scale = True
        try:
            # One uniform scale factor for both axes. Usually it is just the
            # DPI ratio; if the layout needs more room, both dimensions grow
            # together so the window remains a proportional replica.
            ratio = new_scale / old_scale
            base_w = (self._last_px_w if self._last_px_w > 1
                      else self.winfo_width())
            base_h = (self._last_px_h if self._last_px_h > 1
                      else self.winfo_height())
            self._ui_scale = new_scale
            self.scale_var.set(f"{int(round(new_scale * 100))}%")
            apply_ui_scale(self, new_scale)
            self.update_idletasks()
            scale = max(ratio,
                        self.winfo_reqwidth() / float(base_w),
                        self.winfo_reqheight() / float(base_h))
            width = max(640, int(round(base_w * scale)))
            height = max(480, int(round(base_h * scale)))
            area = monitor_work_area(center_x, center_y)
            if area:
                ax, ay, aw, ah = area
                fit = min(1.0, (aw - 20) / float(max(width, 1)),
                          (ah - 40) / float(max(height, 1)))
                width = max(640, int(width * fit))
                height = max(480, int(height * fit))
                x = ax + max(0, (aw - width) // 2)
                y = ay + max(0, (ah - height) // 2)
            else:
                x, y = self.winfo_rootx(), self.winfo_rooty()
            set_physical_geometry(self, x, y, width, height)
            self._last_px_w = width
            self._last_px_h = height
            self._last_work_area = monitor_work_area(
                x + width // 2, y + height // 2)
            logger.info("检测到显示器缩放变化：%.0f%% -> %.0f%%",
                        old_scale * 100, new_scale * 100)
        except tk.TclError:
            pass
        finally:
            # Ignore the resize events generated by our own geometry change.
            self.after(250, self._clear_scale_guard)

    def _track_window_metrics(self):
        """Remember the last settled size/work area for monitor changes."""
        try:
            if (self._scale_sync_enabled and not self._applying_scale and
                    self.state() == "normal"):
                center_x = self.winfo_rootx() + self.winfo_width() // 2
                center_y = self.winfo_rooty() + self.winfo_height() // 2
                if abs(detect_ui_scale(center_x, center_y) -
                       self._ui_scale) < 0.02:
                    self._last_px_w = self.winfo_width()
                    self._last_px_h = self.winfo_height()
                    self._last_work_area = monitor_work_area(
                        center_x, center_y)
        finally:
            self.after(1000, self._track_window_metrics)

    def _enable_scale_sync(self):
        self._scale_sync_enabled = True

    def _clear_scale_guard(self):
        self._applying_scale = False

    def _set_ui_scale(self, scale: float, manual: bool = True):
        self._ui_scale = scale
        self._manual_scale = manual
        if manual:
            self.settings["ui_scale"] = scale
        else:
            self.settings.pop("ui_scale", None)
        self.scale_var.set(f"{int(round(scale * 100))}%")
        apply_ui_scale(self, scale)
        self._save_settings()
        logger.info("界面缩放已切换为 %.0f%%（部分固定列宽在重启后完全生效）",
                    scale * 100)

    def _redetect_ui_scale(self):
        scale = detect_ui_scale(self.winfo_rootx() + 40,
                                self.winfo_rooty() + 30)
        self._set_ui_scale(scale, manual=False)

    def _on_theme_change(self):
        name = self.theme_var.get()
        try:
            self.style.theme_use(name)
        except tk.TclError as error:
            logger.warning("切换主题失败: %s", error)
            return
        self._apply_chrome()

    def _apply_chrome(self):
        current = (self.theme_var.get() if hasattr(self, "theme_var")
                   else self.style.theme.name)
        apply_titlebar_mode(self, is_dark_theme(current))
        for menu in self._menus:
            style_menus(menu, self.style.colors)

    def _about(self):
        # 固件版本来自设备上报，不是本地常量 —— 同一上位机要能连不同版本固件
        messagebox.showinfo(
            "关于",
            f"{app_meta.DEVICE_NAME}\n{app_meta.DESCRIPTION}\n\n"
            f"上位机    {app_meta.host_version_text()}\n"
            f"固件      {app_meta.firmware_version_text(self.device)}\n"
            f"协议      {app_meta.PROTOCOL_NAME} v{app_meta.PROTOCOL_VERSION}\n\n"
            f"{app_meta.COMPANY}")

    def _load_settings(self) -> dict:
        try:
            with open(paths.settings_file(), encoding="utf-8") as handle:
                return json.load(handle)
        except (OSError, ValueError):
            return {}

    def _save_settings(self):
        data = dict(self.settings)
        data["theme"] = self.theme_var.get()
        data["conn_mode"] = self.conn_mode.get()
        data["target"] = self.target_var.get()
        if self.project.path:
            data["last_project"] = self.project.path
        data["auto_open_project"] = bool(
            self.settings.get("auto_open_project", False))
        try:
            data["window_geometry"] = self.winfo_geometry()
            actual_scale = detect_ui_scale(
                self.winfo_rootx() + self.winfo_width() // 2,
                self.winfo_rooty() + self.winfo_height() // 2)
            # When zoom is manual, the geometry was rendered with that zoom;
            # store it unchanged or the next launch would scale it again.
            data["window_geometry_scale"] = (
                self._ui_scale if self._manual_scale
                else (actual_scale or self._ui_scale))
        except tk.TclError:
            pass
        try:
            with open(paths.settings_file(), "w", encoding="utf-8") as handle:
                json.dump(data, handle, ensure_ascii=False, indent=2)
        except OSError as error:
            logger.debug("保存偏好失败: %s", error)

    def _on_close(self):
        if not self._confirm_discard():
            return
        self._save_settings()
        self.disconnect()
        self.destroy()

    def _open_last_project(self):
        path = self.settings.get("last_project")
        if not path or not os.path.isfile(path):
            messagebox.showinfo("上次工程", "没有可用的上次工程快照")
            return
        self._open_project(path)

    def open_project_on_start(self, path=None):
        """Only load a project when the user explicitly supplied/opened one.

        The previous project path is kept in settings as a snapshot and offered
        through 工程 → 打开上次工程; startup itself does not load 175 MB ARXML
        or change channels/nodes behind the user's back.
        """
        if path is None:
            last = self.settings.get("last_project")
            if (self.settings.get("auto_open_project") and last
                    and os.path.isfile(last)):
                try:
                    self._apply_project(Project.load(last))
                    logger.info("按上次保存时的选择自动打开工程：%s", last)
                    return
                except (OSError, ValueError) as error:
                    logger.warning("自动打开工程失败 %s: %s", last, error)
            if last and os.path.isfile(last):
                logger.info("上次工程可用：%s（工程 → 打开上次工程）", last)
            return
        try:
            self._apply_project(Project.load(path))
        except (OSError, ValueError) as error:
            logger.warning("启动加载工程失败 %s: %s", path, error)
