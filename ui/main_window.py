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
import threading
import tkinter as tk
from tkinter import filedialog
from typing import Any, Dict, Optional

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, END, LEFT, RIGHT, W, X, Y

from BusSpyTool import paths
from BusSpyTool.config import app_meta
from BusSpyTool.core.bstp import CHANNEL_NAMES, Chn
from BusSpyTool.core.database import DatabaseManager
from BusSpyTool.core.device import Device
from BusSpyTool.core.logfile import LogFileError, export_asc, export_blf
from BusSpyTool.core.mock import MockDevice
from BusSpyTool.core.project import PROJECT_SUFFIX, Project
from BusSpyTool.core.tracebuf import TraceBuffer
from BusSpyTool.core.transport import SerialTransport
from BusSpyTool.ui import (apply_titlebar_mode, apply_ui_scale,
                           apply_window_icon, center_on_parent,
                           detect_ui_scale, fit_tree_rowheight,
                           set_physical_geometry, show_centered, style_menus,
                           tk_scaling_for, ui_px, virtual_screen,
                           monitor_work_area)
from BusSpyTool.ui.database_dialogs import (
    ChannelMapDialog, DatabaseModeDialog, DbcAlignDialog,
    load_database_with_progress,
)
from BusSpyTool.ui.dialogs import messagebox
from BusSpyTool.ui.eth_page import EthPage
from BusSpyTool.ui.graph_page import GraphPage
from BusSpyTool.ui.log_page import LogDock, LogPage
from BusSpyTool.ui.replay_panel import ReplayPanel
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
        self.capabilities = None
        self._can_channels = {}
        self._status_can_labels = {}
        self._canfd_dialog = None
        self._pages = {}
        self.e2e_configs = {}
        self._selected_arxml_channel: Optional[str] = None
        self._signal_overrides = {}
        self._signal_override_lock = threading.RLock()
        # 页面在 _build() 里创建时就会注册/标脏，必须先于 _build 初始化
        self._frame_listeners = []
        self._stat_listeners = []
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
        self._body = body
        body.pack(fill=BOTH, expand=True, padx=8, pady=(0, 4))
        self.replay_panel = ReplayPanel(self, self)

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
        self.notebook.bind("<<NotebookTabChanged>>",
                           self._on_notebook_tab_changed, add="+")
        body.add(right, weight=5)

        self.log_dock = LogDock(self, self)
        self.log_dock.pack(fill=X, padx=8, pady=(0, 2))
        self._build_statusbar()
        self._apply_capabilities(None)
        self._on_notebook_tab_changed()

    def _build_menubar(self):
        bar = tb.Frame(self, padding=(6, 3))
        bar.pack(fill=X)
        self._menus = []
        self._menu_buttons = []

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
        file_menu.add_command(label="导出 Trace 为 BLF…", command=self._export_blf)
        file_menu.add_command(label="导出 Trace 为 ASC…", command=self._export_asc)
        file_menu.add_separator()
        file_menu.add_command(label="退出", command=self._on_close)

        db_menu = self._add_menu(bar, "数据库")
        db_menu.add_command(label="加载数据库…", command=self._load_database)
        db_menu.add_command(label="通道映射…", command=self._edit_channel_map)
        db_menu.add_command(label="移除选中", command=self._remove_database)
        db_menu.add_command(label="全部卸载", command=self._clear_databases)

        dev_menu = self._add_menu(bar, "设备")
        dev_menu.add_command(label="连接", command=self.connect)
        dev_menu.add_command(label="断开", command=self.disconnect)
        dev_menu.add_separator()
        dev_menu.add_command(label="CAN-FD / TDC 配置…",
                             command=self._open_canfd_config)
        dev_menu.add_separator()
        self.wifi_var = tk.BooleanVar(value=False)
        dev_menu.add_command(label="Wi-Fi 设置…",
                             command=self._open_wifi_settings)
        dev_menu.add_command(label="进入下载模式…",
                             command=self._enter_download_mode)
        self._dev_menu = dev_menu

        replay_menu = self._add_menu(bar, "回放")
        replay_menu.add_command(label="导入 ASC / BLF 文件…",
                                command=self._open_replay)
        replay_menu.add_command(label="停止回放", command=self._stop_replay)

        theme_menu = self._add_menu(bar, "主题")
        self.theme_var = tk.StringVar(value=self.style.theme.name)
        light = tb.Menu(theme_menu, tearoff=0)
        dark = tb.Menu(theme_menu, tearoff=0)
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
        zoom_menu = tb.Menu(view_menu, tearoff=0)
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
        help_menu.add_command(label="历史变更记录", command=self._show_changelog)
        help_menu.add_command(label="关于", command=self._about)

    def _add_menu(self, parent, text):
        # Use a normal ttkbootstrap Button and post a themed menu on click.
        # ttk's Menubutton always draws an indicator arrow, which looks heavy
        # in this flat toolbar.
        theme = self.style.theme.name
        button = tb.Button(parent, text=text,
                           bootstyle="dark" if is_dark_theme(theme) else "light",
                           padding=(10, 2))
        self._menu_buttons.append(button)
        button.pack(side=LEFT, padx=1)
        menu = tb.Menu(button, tearoff=0)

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

        self.can_channel_var = tk.StringVar()

        self._refresh_targets()
        self._on_conn_mode()

    def _build_db_tree(self, parent):
        self.db_tree = tb.Treeview(parent, show="tree", bootstyle="info",
                                   selectmode="extended")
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
        self.db_tree.tag_configure("monitored", background="#fff3bf",
                                   foreground="#7a5b00", font=node_font)
        self.db_tree.tag_configure("node", foreground="#2c3e50",
                                   font=node_font)
        self.db_tree.bind("<Double-1>", self._on_db_tree_double)
        self.db_tree.bind("<Button-3>", self._on_db_tree_right)
        self.db_tree.bind("<<TreeviewOpen>>", self._on_db_tree_open)
        self.db_tree.bind("<Motion>", self._show_db_tooltip)
        self.db_tree.bind("<Leave>", lambda _e: self._hide_db_tooltip())
        self._db_tooltips = {}
        self._db_tooltip = None
        self._apply_db_tree_theme()

    def _apply_db_tree_theme(self):
        dark = is_dark_theme(self.style.theme.name)
        colors = self.style.colors
        fit_tree_rowheight(self, [("Consolas", 10)])
        try:
            self.style.configure("BusSpy.Treeview",
                                 background=colors.bg,
                                 fieldbackground=colors.bg,
                                 foreground=colors.fg)
            self.style.map(
                "BusSpy.Treeview",
                background=[("selected", colors.selectbg)],
                foreground=[("selected", colors.selectfg)])
            self.db_tree.configure(style="BusSpy.Treeview")
        except tk.TclError:
            pass
        node_font = ("Consolas", 10)
        self.db_tree.tag_configure(
            "node", foreground="#d8dee9" if dark else "#2c3e50",
            font=node_font)
        self.db_tree.tag_configure(
            "simulated",
            background="#1e4d2b" if dark else "#c8e6c9",
            foreground="#c8e6c9" if dark else "#1b5e20",
            font=node_font)
        self.db_tree.tag_configure(
            "monitored",
            background="#5a4a12" if dark else "#fff3bf",
            foreground="#ffe08a" if dark else "#7a5b00",
            font=node_font)
        self.db_tree.tag_configure(
            "unmapped", foreground="#7a828e" if dark else "#8a8a8a")
        self._apply_role_tags()

    def _apply_role_tags(self):
        """Trace / 信号 / 波形页的节点角色底色，与数据库树同一套配色。

        只设 background：Trace 的方向 / 错误前景色和波形曲线颜色不能被盖掉。
        """
        dark = is_dark_theme(self.style.theme.name)
        backgrounds = {
            "simulated": "#1e4d2b" if dark else "#c8e6c9",
            "monitored": "#5a4a12" if dark else "#fff3bf",
        }
        pages = getattr(self, "_pages", {})
        trees = []
        for key, attr in (("trace", "tree"), ("signal", "tree"),
                          ("graph", "legend")):
            page = pages.get(key)
            tree = getattr(page, attr, None)
            if tree is not None:
                trees.append(tree)
        for tree in trees:
            for role, color in backgrounds.items():
                try:
                    tree.tag_configure(role, background=color)
                except tk.TclError:
                    pass

    def _refresh_node_role_views(self):
        for key in ("signal", "graph"):
            page = getattr(self, "_pages", {}).get(key)
            refresh = getattr(page, "refresh_roles", None)
            if refresh is not None:
                refresh()

    def _build_statusbar(self):
        bar = tb.Frame(self, padding=(10, 4))
        bar.pack(fill=X)
        self.status_conn = tb.Label(bar, text="未连接", bootstyle="secondary")
        self.status_conn.pack(side=LEFT)
        self._sep(bar)
        self.status_can = tb.Frame(bar)
        self.status_can.pack(side=LEFT)
        tb.Label(self.status_can, text="CAN -", bootstyle="secondary").pack(side=LEFT)
        self._sep(bar)
        self.status_wifi = tb.Label(bar, text="Wi-Fi -", bootstyle="secondary")
        self.status_wifi.pack(side=LEFT)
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
        if self.replay_panel.active:
            messagebox.showwarning("回放中",
                                   "回放期间不收发总线报文，请先停止回放")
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
        for callback in self._stat_listeners:
            device.add_stat_listener(callback)
        if not device.connect():
            messagebox.showerror("连接失败", "无法打开链路，详见日志页")
            return

        self.device = device
        self._apply_capabilities(device.capabilities)
        self.connect_btn.configure(state="disabled")
        self.disconnect_btn.configure(state="normal")
        policy = (self.capabilities.power_policy_text
                  if self.capabilities is not None else "电源策略未知")
        self.status_conn.configure(text=f"已连接  {self._device_text()}  ·  {policy}",
                                   bootstyle="success")
        self.after(1200, self._sync_wifi_from_device)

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
            "power_policy": (info.power_policy if info else ""),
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

    @property
    def selected_channel(self) -> Optional[int]:
        """One control endpoint; never reroute individual frames."""
        if self.device is None:
            return None
        channel = self.device.selected_channel
        return channel if channel in self._can_channels else None

    def set_selected_channel(self, channel: int) -> bool:
        if self.device is None or channel not in self._can_channels:
            return False
        self.device.selected_channel = channel
        self.can_channel_var.set(self._can_channels[channel])
        self.device.request_stat(channel=channel)
        self._refresh_status()
        self._pages["stat"].refresh()
        dialog = self._canfd_dialog
        if dialog is not None and dialog.winfo_exists():
            dialog.sync_channel()
        return True

    def _on_can_channel_selected(self, _event=None):
        label = self.can_channel_var.get()
        for channel, name in self._can_channels.items():
            if name == label:
                self.set_selected_channel(channel)
                break

    def _apply_capabilities(self, capabilities) -> None:
        """Push the negotiated endpoint manifest into the pages and status."""
        self.capabilities = capabilities
        self._can_channels = {
            chn: f"{capabilities.label(chn)} [{chn}]"
            for chn in capabilities.available_channels
            if capabilities.is_can(chn)
        } if capabilities is not None else {}
        self._rebuild_status_channels()
        if self.device is not None and self._can_channels:
            channel = self.device.selected_channel
            if channel not in self._can_channels:
                channel = next(iter(self._can_channels))
            self.set_selected_channel(channel)
        else:
            self.can_channel_var.set("")
            self._refresh_status()
            self._pages["stat"].refresh()
        for key in ("send", "signal", "trace", "stat", "eth"):
            page = self._pages.get(key)
            apply = getattr(page, "apply_capabilities", None)
            if apply is not None:
                try:
                    apply(capabilities)
                except Exception as error:
                    logger.warning("%s 页能力应用失败: %s", key, error)
        has_can = (self.selected_channel is not None and
                   capabilities.can_configure(self.selected_channel))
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
        if self._canfd_dialog is not None and self._canfd_dialog.winfo_exists():
            self._canfd_dialog.destroy()
        self._canfd_dialog = None
        self.device.disconnect()
        self._pages["stat"].on_disconnect()
        self.device = None
        self._apply_capabilities(None)
        self._pages["send"].on_disconnect()
        self.connect_btn.configure(state="normal")
        self.disconnect_btn.configure(state="disabled")
        self.status_conn.configure(text="未连接", bootstyle="secondary")
        self.wifi_var.set(False)
        self.status_wifi.configure(text="Wi-Fi -", bootstyle="secondary")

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

    def _open_wifi_settings(self):
        if not self.require_device():
            return
        stat = self.device.stat
        top = tk.Toplevel(self)
        top.title("Wi-Fi 设置")
        top.transient(self)
        top.resizable(False, False)
        top.grab_set()

        enabled = tk.BooleanVar(value=bool(stat.wifi_up))
        power = tk.IntVar(value=max(2, min(20, int(stat.wifi_power_dbm))))
        frame = tb.Frame(top, padding=12)
        frame.pack(fill=BOTH, expand=True)
        tb.Label(frame,
                 text="2.4 GHz 射频会干扰 CAN；测试总线时请保持关闭。",
                 bootstyle="secondary").grid(
                     row=0, column=0, columnspan=3, sticky=W, pady=(0, 8))
        check = tb.Checkbutton(frame, text="开启 Wi-Fi 射频",
                               variable=enabled, bootstyle="round-toggle")
        check.grid(row=1, column=0, columnspan=2, sticky=W)
        value_label = tb.Label(frame, text=f"{power.get()} dBm", width=7)
        value_label.grid(row=2, column=2, sticky="e")
        slider = tb.Scale(frame, from_=2, to=20, orient=tk.HORIZONTAL,
                          variable=power, length=260)
        slider.grid(row=2, column=0, columnspan=2, sticky=W, pady=6)

        def update_label(*_args):
            value_label.configure(text=f"{int(power.get())} dBm")

        def sync_slider():
            slider.configure(state="normal" if enabled.get() else "disabled")
            update_label()

        def on_toggle():
            if enabled.get() and not stat.wifi_up:
                accepted = messagebox.askyesno(
                    "开启 Wi-Fi 射频",
                    "开启后 2.4 GHz 射频会干扰 CAN 总线。实测本板 Wi-Fi "
                    "打开时 CAN 收发会完全失效（NO ACK、对端 0 帧）。\n\n"
                    "确定仍要开启？", parent=top)
                if not accepted:
                    enabled.set(False)
            sync_slider()

        def on_slide(text):
            power.set(int(float(text)))
            update_label()

        check.configure(command=on_toggle)
        slider.configure(command=on_slide)
        power.trace_add("write", update_label)
        sync_slider()

        def apply():
            ok = self.device.set_wifi_power(int(power.get()))
            ok = self.device.set_wifi_enabled(bool(enabled.get())) and ok
            if not ok:
                messagebox.showerror("Wi-Fi 设置失败", "设备未接受命令",
                                     parent=top)
                return
            logger.info("Wi-Fi %s，功率 %d dBm",
                        "已开启" if enabled.get() else "已关闭",
                        int(power.get()))
            top.destroy()

            def refresh_state(attempt=0):
                if self.device is None:
                    return
                self.device.request_stat(Chn.CANFD_1)
                self._sync_wifi_from_device()
                if attempt < 4:
                    self.after(400, lambda: refresh_state(attempt + 1))

            self.after(200, refresh_state)

        buttons = tb.Frame(frame)
        buttons.grid(row=3, column=0, columnspan=3, sticky="e", pady=(10, 0))
        tb.Button(buttons, text="关闭", bootstyle="secondary",
                  command=top.destroy).pack(side=RIGHT, padx=(6, 0))
        tb.Button(buttons, text="应用", bootstyle="success",
                  command=apply).pack(side=RIGHT)
        center_on_parent(top, self)

    def _sync_wifi_from_device(self):
        if self.device is None:
            self.wifi_var.set(False)
            self.status_wifi.configure(text="Wi-Fi -", bootstyle="secondary")
            return
        stat = self.device.stat
        self.wifi_var.set(bool(stat.wifi_up))
        self._update_wifi_label(stat)

    def _update_wifi_label(self, stat):
        if stat.wifi_up:
            self.status_wifi.configure(
                text=f"Wi-Fi 开 · {stat.wifi_power_dbm} dBm",
                bootstyle="warning")
        else:
            self.status_wifi.configure(
                text=f"Wi-Fi 关 · {stat.wifi_power_dbm} dBm",
                bootstyle="secondary")

    def _enter_download_mode(self):
        if not self.require_device():
            return
        accepted = messagebox.askyesno(
            "进入下载模式",
            "设备将重启到 ROM USB 下载模式，当前连接会断开。\n\n"
            "确定继续？", parent=self)
        if not accepted:
            return
        if not self.device.enter_download_mode():
            messagebox.showerror("进入下载模式失败", "设备未接受命令",
                                 parent=self)
            return
        logger.info("设备已请求进入下载模式")
        self.after(1000, self._after_download_mode)

    def _after_download_mode(self):
        try:
            self.disconnect()
        except Exception as error:
            logger.debug("下载模式断开: %s", error)
        self.status_conn.configure(
            text="设备处于 ROM 下载模式，可执行烧录", bootstyle="warning")

    def _require_can_channel(self, channel=None) -> bool:
        if not self.require_device():
            return False
        if channel is None:
            channel = self.selected_channel
        if (channel not in self._can_channels or
                not self.capabilities.can_configure(channel)):
            messagebox.showwarning("无可用 CAN 通道",
                                   "请选择设备清单中已装配的 CAN 端点。")
            return False
        return True

    def set_bus_state(self, channel: int, on: bool):
        if not self._require_can_channel(channel):
            return
        self.set_selected_channel(channel)
        if on:
            self.device.bus_on(channel=channel)
        else:
            self.device.bus_off(channel=channel)
        self.device.request_stat(channel=channel)

    def reset_can_channel(self, channel: int):
        if not self._require_can_channel(channel):
            return
        self.set_selected_channel(channel)
        self.device.reset(channel=channel)
        self.device.request_stat(channel=channel)

    def open_channel_config(self, channel: int):
        if self.set_selected_channel(channel):
            self._open_canfd_config()

    def _open_canfd_config(self):
        if not self._require_can_channel():
            return
        if self._canfd_dialog is not None and self._canfd_dialog.winfo_exists():
            self._canfd_dialog.lift()
            return
        from BusSpyTool.ui.canfd_config import CanFdConfigDialog
        self._canfd_dialog = CanFdConfigDialog(self, self)

    # ---------- 数据库 ----------

    def _load_database(self):
        if not self._require_can_channel():
            return
        channel = self.selected_channel
        chooser = DatabaseModeDialog(self)
        self.wait_window(chooser)
        mode = chooser.result
        if mode is None:
            return
        if mode == "none":
            self._enter_raw_mode()
            return
        wanted = (".dbc", ".kcd", ".sym") if mode == "dbc" else (".arxml",)
        # 文件对话框默认选中第一个过滤器，所以要按加载方式把它排在最前面。
        if mode == "dbc":
            filetypes = [("DBC / KCD / SYM", "*.dbc *.kcd *.sym"),
                         ("ARXML", "*.arxml"), ("所有文件", "*.*")]
        else:
            filetypes = [("ARXML", "*.arxml"), ("DBC", "*.dbc"),
                         ("所有文件", "*.*")]
        filenames = filedialog.askopenfilenames(
            title="加载 CAN 数据库", filetypes=filetypes, parent=self)
        loaded = 0
        for path in filenames:
            if not path.lower().endswith(wanted):
                logger.warning("跳过与所选方式不符的文件：%s", path)
                continue
            dbc_dir = None
            extra_buses: list = []
            if mode == "arxml_dbc":
                align = DbcAlignDialog(self)
                self.wait_window(align)
                if align.result is None:
                    continue                # 取消加载
                dbc_dir, extra_buses = align.result
                if not dbc_dir:
                    messagebox.showwarning(
                        "缺少 DBC 目录",
                        "ARXML + DBC 对齐需要指定 DBC 目录；\n"
                        "只想用 ARXML 请选「仅 ARXML」。")
                    continue
            database = load_database_with_progress(
                self, path, chn=channel, dbc_dir=dbc_dir,
                extra_buses=extra_buses,
                endpoints=self._mappable_endpoints(),
                taken=self._endpoint_taken())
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

    def _endpoint_label(self, chn: int) -> str:
        if self.capabilities is not None:
            return self.capabilities.label(chn)
        return CHANNEL_NAMES.get(chn, str(chn))

    def _mappable_endpoints(self):
        """Endpoints offered in the channel mapping dialog, as (id, label)."""
        capabilities = self.capabilities
        channels = []
        if capabilities is not None:
            channels = [chn for chn in capabilities.available_channels
                        if capabilities.is_can(chn)]
        if not channels:
            # 没连设备或能力未知时也允许先配映射，否则界面会变成死路。
            channels = sorted(CHANNEL_NAMES)
        return [(chn, self._endpoint_label(chn)) for chn in channels]

    def _endpoint_taken(self, database=None):
        """Endpoints already mapped by other databases: {endpoint: 说明}."""
        taken = {}
        for other in self.databases.databases:
            if other is database or not other.network:
                continue
            for channel, endpoint in other.channel_map.items():
                taken[endpoint] = f"{other.name} / {channel}"
        return taken

    def _edit_channel_map(self, database=None):
        if database is None:
            selection = [iid for iid in self.db_tree.selection()
                         if iid.startswith("db::")]
            if selection:
                path = selection[0][4:]
                database = next((db for db in self.databases.databases
                                 if db.path == path), None)
        if database is None:
            network_dbs = [db for db in self.databases.databases
                           if db.network and not db.load_error]
            if not network_dbs:
                messagebox.showinfo("通道映射", "当前没有已加载的 ARXML 数据库。")
                return
            if len(network_dbs) > 1:
                messagebox.showinfo(
                    "通道映射",
                    "已加载多个 ARXML，请先在数据库树里选中要改映射的那一个。")
                return
            database = network_dbs[0]
        if not database.network:
            messagebox.showinfo("通道映射", "DBC 没有通道概念，不需要映射。")
            return
        picker = ChannelMapDialog(self, database,
                                  endpoints=self._mappable_endpoints(),
                                  taken=self._endpoint_taken(database))
        self.wait_window(picker)
        if picker.result is None:
            return
        mapping, nodes = picker.result
        database.set_channel_map(mapping)
        database.set_selection(None, nodes, database.monitored_nodes)
        self._reload_db_tree()
        self._refresh_node_role_views()
        self.mark_project_dirty()

    def _enter_raw_mode(self):
        """原始报文模式：卸载全部数据库，只收发原始帧。"""
        if self.databases.databases:
            if not messagebox.askyesno(
                    "切换到原始报文模式",
                    f"当前已加载 {len(self.databases)} 个数据库，"
                    "切换后会全部卸载。\n继续？"):
                return
            self._clear_databases()
        self.status_db.configure(text="无数据库（原始报文模式）")
        logger.info("原始报文模式：未加载数据库")

    def _remove_database(self):
        selection = self.db_tree.selection()
        removed = []
        for iid in selection:
            if iid.startswith("db::"):
                path = iid[4:]
                database = next((db for db in self.databases.databases
                                 if db.path == path), None)
                if database is not None:
                    for node in database.nodes:
                        self._clear_signal_overrides_for_node(database, node)
                self.databases.remove(path)
                removed.append(path)
        if self._selected_arxml_channel not in self.arxml_channels():
            self._selected_arxml_channel = None
        self._reload_db_tree()
        if removed:
            self.mark_project_dirty()

    def _clear_databases(self):
        self._clear_all_signal_overrides()
        self._selected_arxml_channel = None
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
        self._db_node_map = {}
        for database in self.databases.databases:
            short_name = database.name
            if len(short_name) > 30:
                short_name = short_name[:27] + "..."
            roles = ",".join(sorted(database.simulated_nodes)) or "-"
            monitored = ",".join(sorted(database.monitored_nodes)) or "-"
            role_text = f"模拟 {roles}"
            if database.monitored_nodes:
                role_text += f" | 监视 {monitored}"
            if database.load_error:
                label = f"[加载失败] {short_name}"
            elif database.simulated_nodes or database.monitored_nodes:
                label = (f"{role_text} | "
                         f"{short_name} ({len(database.messages)})")
            else:
                label = f"{short_name} ({len(database.messages)})"
            full_label = database.name
            if database.simulated_nodes or database.monitored_nodes:
                full_label = role_text + chr(10) + database.name
            if database.network:
                mapped = [channel for channel in database.channels
                          if channel in database.channel_map]
                root_text = label
                tooltip = full_label
            else:
                mapped = []
                endpoint = self._endpoint_label(database.chn)
                root_text = f"{endpoint} | {label}"
                tooltip = f"{endpoint} [{database.chn}]\n{full_label}"
            root = self.db_tree.insert("", END, iid=f"db::{database.path}",
                                       text=root_text, open=True)
            self._db_tooltips[root] = tooltip
            if database.load_error:
                continue
            if database.network:
                # 映射逐条列在子节点里：根节点文字过长会被树列宽截断。
                map_root = self.db_tree.insert(
                    root, END, open=True,
                    text=f"通道映射 ({len(mapped)}/{len(database.channels)})")
                for channel in mapped:
                    self.db_tree.insert(
                        map_root, END,
                        text=f"{channel} → "
                             f"{self._endpoint_label(database.channel_map[channel])}")
                unmapped = len(database.channels) - len(mapped)
                if unmapped:
                    self.db_tree.insert(
                        map_root, END, tags=("node",),
                        text=f"未映射 {unmapped} 条（不解码）")
            node_names = (list(database.network.nodes)
                          if database.network else database.nodes)
            if node_names:
                nodes_root = self.db_tree.insert(
                    root, END, text=f"节点 ({len(node_names)})", open=True)
                for node in node_names:
                    state = self._db_node_state(database, node)
                    if database.network:
                        infos = database.messages
                        tx = sum(1 for info in infos
                                 if database.message_is_tx(info, [node]))
                        rx = len(infos) - tx
                    else:
                        tx = sum(1 for info in database.messages
                                 if node in info.senders)
                        rx = sum(1 for info in database.messages
                                 if node in info.receivers)
                    marker, tag, state_text = {
                        "simulated": ("●", "simulated", "绿色：模拟并发送"),
                        "monitored": ("◐", "monitored", "黄色：监视 / Override"),
                        "ignored": ("○", "node", "无色：忽略"),
                    }[state]
                    node_iid = f"node::{database.path}::{node}"
                    self._db_tooltips[node_iid] = (
                        f"{state_text}：{node}\n"
                        "双击按无色→绿色→黄色→无色循环；右键可选择状态")
                    self.db_tree.insert(
                        nodes_root, END,
                        iid=node_iid,
                        text=f"{marker} {node:<10}   TX {tx:3d}   RX {rx:3d}",
                        tags=(tag,))
            messages = self.db_tree.insert(root, END, text="报文", open=False)
            # 只挂前 500 条，几万条报文全挂进 Treeview 会卡住界面
            for msg_index, info in enumerate(database.messages[:500]):
                direction = ("TX " if database.message_is_tx(info) else "RX ")
                config = database.e2e_configs.get(info.name)
                e2e_tag = ""
                if config is not None and config.groups:
                    profiles = sorted({group.profile
                                       for group in config.groups})
                    e2e_tag = f"  [E2E {'/'.join(profiles)}]"
                channel_tag = ""
                tags = ()
                if database.network and len(database.channels) > 1:
                    channel_tag = f"  [{info.channel}]"
                    if database.endpoint_for_channel(info.channel) is None:
                        tags = ("unmapped",)
                msg_iid = f"msg::{database.path}::{msg_index}"
                node = self.db_tree.insert(
                    messages, END, iid=msg_iid, tags=tags,
                    text=f"{direction}{info.id_text()}  {info.name}"
                         f"{channel_tag}{e2e_tag}")
                self._db_node_map[msg_iid] = (info, None)
                if info.signals:
                    # 占位子节点让展开箭头出现；信号在展开时才填。
                    # 一次把 500 条报文的信号全插进去是几万行，每次重载都要重来。
                    self.db_tree.insert(node, END,
                                        iid=f"{msg_iid}::placeholder",
                                        text="…")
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

    @staticmethod
    def _db_node_state(database, node: str) -> str:
        if node in database.simulated_nodes:
            return "simulated"
        if node in database.monitored_nodes:
            return "monitored"
        return "ignored"

    def _database_for_node_iid(self, iid: str):
        if not iid or not iid.startswith("node::"):
            return None, None
        _prefix, path, node = iid.split("::", 2)
        database = next((db for db in self.databases.databases
                         if db.path == path), None)
        return database, node

    def _set_db_node_state(self, database, node: str, state: str):
        selected = set(database.simulated_nodes)
        monitored = set(database.monitored_nodes)
        if state == "simulated":
            selected.add(node)
            monitored.discard(node)
        elif state == "monitored":
            selected.discard(node)
            monitored.add(node)
        else:
            selected.discard(node)
            monitored.discard(node)
        database.set_selection(None, selected, monitored)
        if state != "monitored":
            self._clear_signal_overrides_for_node(database, node)
        logger.info("节点 %s -> %s；模拟 %s；监视 %s", node, state,
                    ", ".join(sorted(selected)) or "-",
                    ", ".join(sorted(monitored)) or "-")
        self._reload_db_tree()
        self._refresh_node_role_views()
        self.mark_project_dirty()

    def _monitor_all_nodes(self, database):
        node_names = (list(database.network.nodes)
                      if database.network else database.nodes)
        monitored = set(node_names) - set(database.simulated_nodes)
        database.set_selection(None,
                               database.simulated_nodes, monitored)
        self._reload_db_tree()
        self._refresh_node_role_views()
        self.mark_project_dirty()

    def _clear_monitored_nodes(self, database):
        database.set_selection(None,
                               database.simulated_nodes, set())
        for node in list(database.nodes):
            self._clear_signal_overrides_for_node(database, node)
        self._reload_db_tree()
        self._refresh_node_role_views()
        self.mark_project_dirty()

    def _on_db_tree_open(self, _event=None):
        """报文行展开时才把信号插进树里。"""
        iid = self.db_tree.focus()
        entry = self._db_node_map.get(iid)
        if entry is None or entry[1] is not None:
            return
        info = entry[0]
        children = self.db_tree.get_children(iid)
        if children and not children[0].endswith("::placeholder"):
            return
        if children:
            self.db_tree.delete(*children)
        for sig_index, signal in enumerate(info.signals[:200]):
            unit = f"  [{signal.unit}]" if signal.unit else ""
            sig_iid = f"{iid}::sig::{sig_index}"
            self.db_tree.insert(iid, END, iid=sig_iid,
                                text=f"{signal.name}{unit}")
            self._db_node_map[sig_iid] = (info, signal)

    def _on_db_tree_right(self, event):
        iid = self.db_tree.identify_row(event.y)
        database, node = self._database_for_node_iid(iid)
        if database is not None:
            if iid not in self.db_tree.selection():
                self.db_tree.selection_set(iid)
            state = self._db_node_state(database, node)
            menu = tb.Menu(self, tearoff=0)
            menu.add_command(
                label="绿色：模拟并发送" + ("  ✓" if state == "simulated" else ""),
                command=lambda: self._set_db_node_state(
                    database, node, "simulated"))
            menu.add_command(
                label="黄色：监视 / 允许 Override" +
                     ("  ✓" if state == "monitored" else ""),
                command=lambda: self._set_db_node_state(
                    database, node, "monitored"))
            menu.add_command(
                label="无色：忽略" + ("  ✓" if state == "ignored" else ""),
                command=lambda: self._set_db_node_state(
                    database, node, "ignored"))
            menu.add_separator()
            menu.add_command(label="全部监视（黄色）",
                             command=lambda: self._monitor_all_nodes(database))
            menu.add_command(label="全部取消监视",
                             command=lambda: self._clear_monitored_nodes(database))
            menu.tk_popup(event.x_root, event.y_root)
            return
        if iid not in self._db_node_map:
            return
        if iid not in self.db_tree.selection():
            self.db_tree.selection_set(iid)
        menu = tb.Menu(self, tearoff=0)
        menu.add_command(label="添加到发送列表",
                         command=self._db_add_to_send)
        menu.add_command(label="添加到信号监视",
                         command=self._db_add_to_signal)
        menu.tk_popup(event.x_root, event.y_root)

    def _db_picks(self):
        messages = []
        pairs = []
        seen = set()
        for iid in self.db_tree.selection():
            entry = self._db_node_map.get(iid)
            if entry is None:
                continue
            info, signal = entry
            if all(existing is not info for existing in messages):
                messages.append(info)
            targets = (info.signals if signal is None else [signal])
            for item in targets:
                key = (id(info), item.name)
                if key in seen:
                    continue
                seen.add(key)
                pairs.append((info, item))
        return messages, pairs

    def _db_add_to_send(self):
        messages, _pairs = self._db_picks()
        if not messages:
            return
        self._pages["send"].add_message_infos(messages)

    def _db_add_to_signal(self):
        _messages, pairs = self._db_picks()
        if not pairs:
            return
        self._pages["signal"].add_pairs(pairs)

    def _on_db_tree_double(self, event):
        iid = self.db_tree.identify_row(event.y)
        database, node = self._database_for_node_iid(iid)
        if database is not None:
            state = self._db_node_state(database, node)
            next_state = {
                "ignored": "simulated",
                "simulated": "monitored",
                "monitored": "ignored",
            }[state]
            self._set_db_node_state(database, node, next_state)
            return
        if not iid or not iid.startswith("db::"):
            return
        path = iid[4:]
        database = next((db for db in self.databases.databases
                         if db.path == path), None)
        if database is None or not database.network:
            return
        self._edit_channel_map(database)

    # 给各页面用的查询接口
    def arxml_channels(self):
        channels = []
        for database in self.databases.databases:
            for channel in getattr(database, "channels", []) or []:
                if channel not in channels:
                    channels.append(channel)
        return channels

    def mapped_arxml_channels(self):
        """Only channels bound to a hardware endpoint can decode frames."""
        channels = []
        for database in self.databases.databases:
            for channel in database.mapped_channels:
                if channel not in channels:
                    channels.append(channel)
        return channels

    def set_arxml_channel(self, channel: str):
        if channel not in self.arxml_channels():
            return
        old = self.current_arxml_channel()
        self._selected_arxml_channel = channel
        for database in self.databases.databases:
            if database.network and channel in database.channels:
                database.set_selection(channel, database.simulated_nodes,
                                       database.monitored_nodes)
        self._reload_db_tree()
        self.mark_project_dirty()
        if old != channel:
            logger.info("切换 ARXML 通道: %s -> %s", old or "-", channel)

    def current_arxml_channel(self):
        channels = self.arxml_channels()
        if self._selected_arxml_channel in channels:
            return self._selected_arxml_channel
        for database in self.databases.databases:
            if database.network and database.active_channel:
                return database.active_channel
        return None

    @staticmethod
    def _signal_override_key(info, signal):
        return (id(info), id(signal))

    @staticmethod
    def _frame_override_token(frame):
        return (frame.ts_us, frame.data)

    def _message_nodes(self, info):
        database = self.databases.database_for_message(info)
        if database is None:
            return set()
        if database.network:
            if info.direction == "tx":
                return {database.ecu} if database.ecu else set()
            return {info.sender} if info.sender else set()
        return set(info.senders)

    def _message_edit_state(self, info):
        database = self.databases.database_for_message(info)
        if database is None:
            return "ignored"
        nodes = self._message_nodes(info)
        if nodes & set(database.simulated_nodes):
            return "simulated"
        if nodes & set(database.monitored_nodes):
            return "monitored"
        return "ignored"

    def _clear_signal_overrides_for_node(self, database, node):
        with self._signal_override_lock:
            for key, record in list(self._signal_overrides.items()):
                info = record[0]
                owner = self.databases.database_for_message(info)
                if owner is database and node in self._message_nodes(info):
                    self._signal_overrides.pop(key, None)

    def _clear_all_signal_overrides(self):
        with self._signal_override_lock:
            self._signal_overrides.clear()

    def _expire_signal_overrides(self, info, frame):
        token = self._frame_override_token(frame)
        with self._signal_override_lock:
            for key, record in list(self._signal_overrides.items()):
                if record[0] is info and record[3] != token:
                    self._signal_overrides.pop(key, None)

    def _apply_signal_overrides(self, info, frame, decoded):
        if info is None or not decoded:
            return decoded
        with self._signal_override_lock:
            self._expire_signal_overrides(info, frame)
            for record in self._signal_overrides.values():
                if record[0] is info:
                    decoded[record[1].name] = record[2]
        return decoded

    def lookup_message(self, frame):
        return self.databases.lookup(frame.can_id, frame.ide, frame.chn)

    def decode_message(self, info, frame):
        decoded = self.databases.decode_message(info, frame.data)
        return self._apply_signal_overrides(info, frame, decoded)

    def decode_frame(self, frame):
        info = self.lookup_message(frame)
        if info is None:
            return None, None
        decoded = self.databases.decode_message(info, frame.data)
        return info, self._apply_signal_overrides(info, frame, decoded)

    def apply_signal_edit(self, info, signal, frame, text):
        """Edit a signal by immediate TX or by a yellow-node software override."""
        e2e = (self.databases.e2e_config_for_message(info)
               or self.e2e_configs.get(info.name))
        if e2e is not None:
            for group in e2e.groups:
                for guard in (group.crc_signal, group.counter_signal):
                    if guard is not None and guard.name == signal.name:
                        return False, "CRC/counter 由 E2E 自动生成，不能手改"
        raw = (text or "").strip()
        choice = next((number for number, label in signal.choices.items()
                       if label == raw), None)
        try:
            value = float(choice if choice is not None else raw)
        except (TypeError, ValueError):
            return False, "值格式错误"
        if signal.minimum is not None and value < signal.minimum:
            return False, f"低于最小值 {signal.minimum}"
        if signal.maximum is not None and value > signal.maximum:
            return False, f"高于最大值 {signal.maximum}"
        state = self._message_edit_state(info)
        if state == "ignored":
            return False, "节点为无色；请先设为绿色模拟或黄色监视"
        if state == "monitored":
            key = self._signal_override_key(info, signal)
            with self._signal_override_lock:
                self._signal_overrides[key] = (
                    info, signal, value, self._frame_override_token(frame))
            graph = self._pages.get("graph")
            if graph is not None:
                graph.apply_override(info, signal, value, frame)
            signal_page = self._pages.get("signal")
            if signal_page is not None:
                signal_page.refresh()
            logger.info("信号 Override %s.%s = %s（下一真实帧清除）",
                        info.name, signal.name, raw)
            return True, "OVERRIDE"
        if self.device is None:
            return False, "未连接设备"
        decoded = self.databases.decode_message(info, frame.data)
        if not decoded:
            decoded = {}
        decoded[signal.name] = value
        data = self.databases.encode_message(info, decoded)
        if data is None:
            return False, "编码失败"
        if e2e is not None:
            data = e2e.apply(data)
        from BusSpyTool.core.bstp import Frame
        edited = Frame(can_id=frame.can_id, data=data, chn=frame.chn,
                       ide=frame.ide, fd=frame.fd, brs=frame.brs, tx=True)
        if not self.device.send_frame(edited):
            return False, "发送失败"
        logger.info("信号注入 %s.%s = %s", info.name, signal.name, raw)
        return True, ""

    def register_stat_listener(self, callback):
        """注册 STAT 回调；回调在接收线程执行，不要访问 Tk 控件。"""
        self._stat_listeners.append(callback)
        if self.device is not None:
            self.device.add_stat_listener(callback)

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
                item["channel_map"] = dict(db.channel_map)
            if getattr(db, "dbc_dir", None):
                item["dbc_dir"] = db.dbc_dir
            if getattr(db, "extra_buses", None):
                item["extra_buses"] = list(db.extra_buses)
            if db.simulated_nodes:
                item["nodes"] = sorted(db.simulated_nodes)
            if db.monitored_nodes:
                item["monitored_nodes"] = sorted(db.monitored_nodes)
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
            self._clear_all_signal_overrides()
            self._selected_arxml_channel = None
            self.databases.clear()
            for item in project.databases:
                path = item.get("path")
                if not path or not os.path.isfile(path):
                    logger.warning("工程里的数据库不存在，跳过：%s", path)
                    continue
                database = load_database_with_progress(
                    self, path, int(item.get("channel", 0)),
                    channel=item.get("arxml_channel"),
                    channel_map=item.get("channel_map"),
                    nodes=item.get("nodes"),
                    monitored_nodes=item.get("monitored_nodes"),
                    ask_selection=False,
                    dbc_dir=item.get("dbc_dir"),
                    extra_buses=item.get("extra_buses") or ())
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
            self._on_notebook_tab_changed()   # 工程恢复后立即同步增量开关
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
        self._clear_all_signal_overrides()
        self._selected_arxml_channel = None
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
                title="打开工程", parent=self,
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
            title="工程另存为", defaultextension=PROJECT_SUFFIX, parent=self,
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

    # ---------- 回放 ----------

    def feed_frames(self, frames):
        """回放入口：和设备监听同一套分发，但不经过任何链路。

        在回放线程里调用，页面回调同样不在 UI 线程，不要碰 Tk 控件。
        """
        self.buffer.extend(frames)
        for callback in self._frame_listeners:
            callback(frames)

    def _replay_reset(self):
        """回放跳转前清空历史。只在 UI 线程调用。"""
        self.buffer.clear()
        self._pages["trace"].rebuild()
        self._pages["graph"].clear_data()

    def begin_replay(self):
        """回放期间不可能收发总线报文：先断开设备，再关掉「连接」入口。"""
        self.disconnect()
        self.connect_btn.configure(state="disabled")
        try:
            self._dev_menu.entryconfigure("连接", state="disabled")
        except tk.TclError:
            pass

    def end_replay(self):
        self.connect_btn.configure(state="normal")
        try:
            self._dev_menu.entryconfigure("连接", state="normal")
        except tk.TclError:
            pass

    def _open_replay(self):
        self.replay_panel.open_file()

    def _stop_replay(self):
        self.replay_panel.stop()

    def _export_asc(self):
        frames = self.buffer.all_frames()
        if not frames:
            messagebox.showinfo("没有数据", "Trace 缓冲是空的")
            return
        path = filedialog.asksaveasfilename(
            title="导出 Trace 为 ASC", defaultextension=".asc",
            initialdir=paths.trace_dir(), parent=self,
            filetypes=[("ASC", "*.asc")])
        if not path:
            return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        try:
            count = export_asc(frames, path)
        except (LogFileError, OSError) as error:
            messagebox.showerror("导出失败", str(error))
            return
        logger.info("已导出 %d 帧到 %s", count, path)

    def _export_blf(self):
        frames = self.buffer.all_frames()
        if not frames:
            messagebox.showinfo("没有数据", "Trace 缓冲是空的")
            return
        path = filedialog.asksaveasfilename(
            title="导出 Trace 为 BLF", defaultextension=".blf",
            initialdir=paths.trace_dir(), parent=self,
            filetypes=[("BLF", "*.blf")])
        if not path:
            return
        os.makedirs(os.path.dirname(path), exist_ok=True)
        try:
            count = export_blf(frames, path)
        except (LogFileError, OSError) as error:
            messagebox.showerror("导出失败", str(error))
            return
        logger.info("已导出 %d 帧到 %s", count, path)

    def _export_csv(self):
        frames = self.buffer.all_frames()
        if not frames:
            messagebox.showinfo("没有数据", "Trace 缓冲是空的")
            return
        path = filedialog.asksaveasfilename(
            title="导出 Trace", defaultextension=".csv",
            initialdir=paths.trace_dir(), parent=self,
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

    def _on_notebook_tab_changed(self, _event=None):
        trace = self._pages.get("trace")
        if trace is not None:
            trace.set_visible(self.notebook.select() == str(trace))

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
            self.replay_panel.refresh()
            self._refresh_status()
        except Exception as error:
            logger.debug("UI tick 异常: %s", error)
        finally:
            self.after(REFRESH_MS, self._tick)

    def _rebuild_status_channels(self) -> None:
        for child in self.status_can.winfo_children():
            child.destroy()
        self._status_can_labels = {}
        if not self._can_channels:
            tb.Label(self.status_can, text="CAN -",
                     bootstyle="secondary").pack(side=LEFT)
            return
        for index, (channel, label) in enumerate(self._can_channels.items()):
            if index:
                self._sep(self.status_can)
            item = tb.Label(self.status_can, text=f"{label} · 等待 STAT",
                            bootstyle="secondary")
            item.pack(side=LEFT)
            self._status_can_labels[channel] = item

    def _refresh_status(self):
        device = self.device
        if device is None or not self._can_channels:
            if self._status_can_labels:
                self._rebuild_status_channels()
            return
        for channel, label in self._can_channels.items():
            item = self._status_can_labels.get(channel)
            if item is None:
                continue
            counters = device.channel_counters.get(channel)
            frames = (f"Rx {counters.rx_frames:,}  Tx {counters.tx_frames:,}"
                      if counters is not None else "Rx -  Tx -")
            if not self._pages["stat"].has_stat(channel):
                item.configure(text=f"{label} · 等待 STAT · {frames}",
                               bootstyle="secondary")
                continue
            stat = device.stats_by_channel.get(channel)
            ok = stat.err_name == "ACTIVE"
            clock = "" if stat.clock_valid else " · 时钟未确认"
            item.configure(
                text=(f"{label} · {stat.err_name}{clock} · "
                      f"{stat.bus_load_percent:.1f}% · {frames}"),
                bootstyle="success" if ok and stat.clock_valid else
                          "warning" if ok else "danger")
            self._update_wifi_label(stat)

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
        old_scale = getattr(self, "_ui_scale", 1.0)
        self._ui_scale = scale
        self._manual_scale = manual
        if manual:
            self.settings["ui_scale"] = scale
        else:
            self.settings.pop("ui_scale", None)
        self.scale_var.set(f"{int(round(scale * 100))}%")
        apply_ui_scale(self, scale)
        self._resize_for_scale(old_scale, scale)
        self._save_settings()
        logger.info("界面缩放已切换为 %.0f%%", scale * 100)

    def _resize_for_scale(self, old_scale: float, new_scale: float):
        """Grow/shrink the window with the zoom, clamped to the screen."""
        if old_scale <= 0 or abs(new_scale - old_scale) < 1e-6:
            return
        ratio = new_scale / old_scale
        old_w = max(1, self.winfo_width())
        old_h = max(1, self.winfo_height())
        width = int(round(old_w * ratio))
        height = int(round(old_h * ratio))
        max_w = max(900, self.winfo_screenwidth() - 60)
        max_h = max(600, self.winfo_screenheight() - 100)
        width = min(max(900, width), max_w)
        height = min(max(600, height), max_h)
        x = max(0, self.winfo_x() - (width - old_w) // 2)
        y = max(0, self.winfo_y() - (height - old_h) // 2)
        self.geometry(f"{width}x{height}+{x}+{y}")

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
        button_style = "dark" if is_dark_theme(current) else "light"
        for button in getattr(self, "_menu_buttons", []):
            try:
                button.configure(bootstyle=button_style)
            except tk.TclError:
                pass
        for menu in self._menus:
            style_menus(menu, self.style.colors)
        self._apply_changelog_theme()
        self._apply_db_tree_theme()
        dark = is_dark_theme(current)
        for target in (getattr(self, "log_dock", None),
                       self._pages.get("log") if hasattr(self, "_pages") else None):
            apply = getattr(target, "apply_theme", None)
            if apply is not None:
                apply(self.style.colors, dark)
        stat_page = self._pages.get("stat") if hasattr(self, "_pages") else None
        if stat_page is not None and hasattr(stat_page, "apply_theme"):
            stat_page.apply_theme(dark)

    def _about_rows(self):
        """Rows shown in the About dialog; device values come from DEVICE_INFO."""
        capabilities = getattr(self, "capabilities", None)
        info = capabilities.info if capabilities is not None else None
        power_policy = (capabilities.power_policy_text
                        if capabilities is not None else "电源策略未知")
        if info is not None and capabilities.source == "device":
            hardware = (f"{info.model or '?'} / "
                        f"{info.hw_version or '?'}")
            labels = [endpoint.label or f"endpoint {endpoint.endpoint_id}"
                      for endpoint in info.present_endpoints]
            endpoints = "、".join(labels) if labels else "无"
            profile = info.hw_profile or "-"
        elif capabilities is not None and capabilities.source == "legacy":
            hardware = "旧固件（未上报清单）"
            endpoints = "单路 CAN-FD（兼容模式）"
            profile = "legacy"
        elif capabilities is not None:
            hardware = "设备清单不可用"
            endpoints = "-"
            profile = "-"
        else:
            hardware = "未连接（连接后按设备上报显示）"
            endpoints = "-"
            profile = "-"
        return [
            ("硬件", hardware),
            ("端点", endpoints),
            ("硬件配置", profile),
            ("电源策略", power_policy),
            ("上位机", app_meta.host_version_text()),
            ("固件", app_meta.firmware_version_text(self.device)),
            ("协议", f"{app_meta.PROTOCOL_NAME} v{app_meta.PROTOCOL_VERSION}"),
            ("作者", app_meta.AUTHOR),
            ("邮箱", app_meta.AUTHOR_EMAIL),
        ]

    def _about_text(self) -> str:
        rows = "\n".join(f"{key:<10}{value}" for key, value in self._about_rows())
        return (f"{app_meta.DEVICE_NAME}\n{app_meta.DESCRIPTION}\n\n{rows}")

    @staticmethod
    def _render_markdown(widget: tk.Text, content: str) -> None:
        import re
        widget.configure(state="normal")
        widget.tag_configure("h1", font=("TkDefaultFont", 15, "bold"),
                             spacing1=8, spacing3=4)
        widget.tag_configure("h2", font=("TkDefaultFont", 12, "bold"),
                             spacing1=6, spacing3=3)
        widget.tag_configure("bullet", lmargin1=18, lmargin2=32)
        widget.tag_configure("code", font=("Consolas", 10),
                             background="#f0f0f0")
        widget.tag_configure("bold", font=("TkDefaultFont", 10, "bold"))
        widget.tag_configure("inline_code", font=("Consolas", 10),
                             background="#f0f0f0")
        in_code = False

        def insert_inline(text: str) -> None:
            position = 0
            for match in re.finditer(r"(\*\*.+?\*\*|`.+?`)", text):
                if match.start() > position:
                    widget.insert("end", text[position:match.start()])
                token = match.group(0)
                if token.startswith("**"):
                    widget.insert("end", token[2:-2], "bold")
                else:
                    widget.insert("end", token[1:-1], "inline_code")
                position = match.end()
            if position < len(text):
                widget.insert("end", text[position:])

        for line in content.splitlines():
            if line.strip().startswith("```"):
                in_code = not in_code
                continue
            if in_code:
                widget.insert("end", line + "\n", "code")
                continue
            if line.startswith("### "):
                widget.insert("end", line[4:] + "\n", "h2")
            elif line.startswith("## "):
                widget.insert("end", line[3:] + "\n", "h2")
            elif line.startswith("# "):
                widget.insert("end", line[2:] + "\n", "h1")
            elif line.startswith("- "):
                widget.insert("end", "  - ", "bullet")
                insert_inline(line[2:])
                widget.insert("end", "\n", "bullet")
            else:
                insert_inline(line)
                widget.insert("end", "\n")
        widget.configure(state="disabled")

    def _show_changelog(self):
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        content = None
        for path in (os.path.join(root, "CHANGELOG.md"),
                     os.path.join(root, "data", "CHANGELOG.md")):
            try:
                with open(path, encoding="utf-8") as handle:
                    content = handle.read()
                break
            except OSError as error:
                last_error = error
        if content is None:
            content = f"未找到 CHANGELOG.md：{last_error}"
        top = tk.Toplevel(self)
        top.title("历史变更记录")
        top.transient(self)
        top.geometry("820x560")
        frame = tb.Frame(top, padding=8)
        frame.pack(fill=BOTH, expand=True)
        text = tk.Text(frame, wrap="word", width=90, height=30)
        scroll = tb.Scrollbar(frame, orient="vertical", command=text.yview,
                              bootstyle="round")
        text.configure(yscrollcommand=scroll.set)
        scroll.pack(side=RIGHT, fill=Y)
        text.pack(side=LEFT, fill=BOTH, expand=True)
        self._render_markdown(text, content)
        self._changelog_text = text
        self._apply_changelog_theme()
        center_on_parent(top, self, width=ui_px(820, top),
                         height=ui_px(560, top))

    def _apply_changelog_theme(self):
        text = getattr(self, "_changelog_text", None)
        if text is None:
            return
        try:
            if not text.winfo_exists():
                self._changelog_text = None
                return
        except tk.TclError:
            self._changelog_text = None
            return
        colors = self.style.colors
        dark = is_dark_theme(self.style.theme.name)
        code_bg = "#2b2b2b" if dark else "#f0f0f0"
        text.configure(background=colors.bg, foreground=colors.fg,
                       insertbackground=colors.fg,
                       selectbackground=colors.selectbg,
                       selectforeground=colors.selectfg)
        text.tag_configure("code", background=code_bg, foreground=colors.fg)
        text.tag_configure("inline_code", background=code_bg,
                           foreground=colors.fg)

    def _about(self):
        top = tk.Toplevel(self)
        top.title("关于")
        top.transient(self)
        top.resizable(False, False)
        top.grab_set()
        frame = tb.Frame(top, padding=(18, 14))
        frame.pack(fill=BOTH, expand=True)
        tb.Label(frame, text=app_meta.DEVICE_NAME,
                 font=("TkDefaultFont", 12, "bold")).grid(
                     row=0, column=0, columnspan=2, sticky=W)
        tb.Label(frame, text=app_meta.DESCRIPTION,
                 bootstyle="secondary").grid(
                     row=1, column=0, columnspan=2, sticky=W, pady=(2, 10))
        tb.Separator(frame).grid(row=2, column=0, columnspan=2,
                                 sticky="ew", pady=(0, 8))
        for index, (key, value) in enumerate(self._about_rows(), start=3):
            tb.Label(frame, text=key, bootstyle="secondary").grid(
                row=index, column=0, sticky="e", padx=(0, 14), pady=2)
            tb.Label(frame, text=value).grid(
                row=index, column=1, sticky="w", pady=2)
        top.update_idletasks()
        center_on_parent(top, self)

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
        self.replay_panel.stop()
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
