#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :send_page.py
@Description  :发送页 —— 仿 CANoe 的 Interactive Generator / TSMaster 发送面板

单帧发送与周期发送。**周期发送下发到固件本地调度**，不是上位机定时器 ——
上位机只负责下发槽位，固件按绝对时基发，抖动 ±50us 量级。这是本工具
相对「PC 软件定时发」的根本差别。

可以直接填 hex 数据，也可以从已加载的数据库里挑报文自动带出长度与名称。
"""
import os
import threading
from dataclasses import replace
import tkinter as tk
from tkinter import filedialog
from typing import Dict, Optional

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, BOTTOM, END, LEFT, RIGHT, X, Y

from BusSpyTool.core.bstp import Chn, Frame
from BusSpyTool.core.e2e_config import load_e2e_class_file
from BusSpyTool.ui import center_on_parent, ui_px
from BusSpyTool.ui.dialogs import messagebox, simpledialog
from BusSpyTool.ui.signal_editor import SignalEditorDialog
from BusSpyTool.ui.trace_page import CHN_NAMES
from BusSpyTool.utils.logger import logger

_E2E_IDENTITY_ERROR = object()


class SendEntry:
    """发送列表里的一行。slot_id 非 None 表示周期已在固件上跑着。

    name 是用户给这条发送项起的名字（例如「测试请求」「唤醒帧」）——
    工具不认识这些业务含义，它只负责把这条报文按配置发出去。
    """

    def __init__(self, frame: Frame, period_ms: float = 0.0, name: str = "",
                 message_name: str = "", database_path: str = "",
                 message_channel: Optional[str] = None):
        self.frame = frame
        self.period_ms = period_ms
        self.name = name
        self.message_name = message_name
        self.database_path = database_path
        self.message_channel = message_channel
        self.slot_id: Optional[int] = None
        self.host_stop: Optional[threading.Event] = None
        self.host_thread: Optional[threading.Thread] = None
        self.sent = 0

    @property
    def running(self) -> bool:
        return (self.slot_id is not None or
                (self.host_thread is not None and self.host_thread.is_alive()))

    def to_config(self) -> dict:
        frame = self.frame
        return {
            "name": self.name,
            "chn": frame.chn,
            "id": f"0x{frame.can_id:X}",
            "ext": frame.ide,
            "fd": frame.fd,
            "brs": frame.brs,
            "data": frame.data_text(),
            "period_ms": self.period_ms,
            "message": self.message_name,
            "database": self.database_path,
            "channel": self.message_channel,
        }

    @classmethod
    def from_config(cls, item: dict) -> "SendEntry":
        text = str(item.get("data", "")).replace(",", " ").strip()
        try:
            data = bytes(int(p, 16) for p in text.split()) if text else b""
        except ValueError:
            data = b""
        frame = Frame(
            can_id=int(str(item.get("id", "0")), 16),
            data=data,
            chn=int(item.get("chn", Chn.CANFD)),
            fd=bool(item.get("fd", False)),
            brs=bool(item.get("brs", False)),
            ide=bool(item.get("ext", False)),
            tx=True)
        return cls(frame, float(item.get("period_ms", 0) or 0),
                   str(item.get("name", "")), str(item.get("message", "")),
                   str(item.get("database", "") or ""),
                   item.get("channel"))


class SendPage(tb.Frame):
    COLUMNS = (
        ("name", "名称", 150),
        ("state", "状态", 58),
        ("chn", "通道", 70),
        ("id", "ID", 86),
        ("type", "类型", 88),
        ("dlc", "长度", 50),
        ("period", "周期ms", 70),
        ("data", "数据", 380),
    )

    def __init__(self, master, owner):
        super().__init__(master, padding=6)
        self.owner = owner
        self.entries: Dict[str, SendEntry] = {}
        self._current_message = None
        self._physical_channel_explicit = False
        self._manual_e2e_configs = {}
        self._filter_job = None
        self.capabilities = None
        self.msg_filter_var = tk.StringVar()
        self.chn_filter_var = tk.StringVar(value="ALL")
        self.state_filter_var = tk.StringVar(value="ALL")
        self._build()

    def _build(self):
        editor = tb.Labelframe(self, text="报文编辑", padding=8)
        editor.pack(fill=X, pady=(0, 6))

        ds_row = tb.Frame(editor)
        ds_row.pack(fill=X, pady=(0, 6))
        tb.Label(ds_row, text="ARXML 通道").pack(side=LEFT)
        self.ds_channel_var = tk.StringVar()
        self.ds_channel_box = tb.Combobox(
            ds_row, textvariable=self.ds_channel_var, width=28,
            state="readonly")
        self.ds_channel_box.pack(side=LEFT, padx=(4, 12))
        self.ds_channel_box.bind("<<ComboboxSelected>>",
                                 lambda _e: self._select_arxml_channel())
        tb.Button(ds_row, text="导入旧 E2E 类文件…（可选）",
                  bootstyle="warning-outline",
                  command=self._load_e2e).pack(side=LEFT, padx=2)
        self.e2e_label = tb.Label(ds_row, text="E2E: 未加载",
                                  bootstyle="secondary")
        self.e2e_label.pack(side=LEFT, padx=8)
        self.sim_label = tb.Label(ds_row, text="模拟节点: -",
                                  bootstyle="secondary")
        self.sim_label.pack(side=RIGHT, padx=4)

        row = tb.Frame(editor)
        row.pack(fill=X)

        tb.Label(row, text="通道").pack(side=LEFT)
        self.chn_var = tk.StringVar(value=CHN_NAMES[Chn.CANFD_1])
        self.chn_box = tb.Combobox(
            row, textvariable=self.chn_var, width=22, state="readonly",
            values=list(CHN_NAMES.values()))
        self.chn_box.pack(side=LEFT, padx=(4, 12))
        self.chn_box.bind("<<ComboboxSelected>>",
                          self._on_physical_channel_selected)

        tb.Label(row, text="ID(hex)").pack(side=LEFT)
        self.id_var = tk.StringVar(value="")
        tb.Entry(row, textvariable=self.id_var, width=10).pack(side=LEFT, padx=(4, 12))

        self.ext_var = tk.BooleanVar(value=False)
        tb.Checkbutton(row, text="扩展帧", variable=self.ext_var).pack(side=LEFT, padx=4)
        self.fd_var = tk.BooleanVar(value=False)
        tb.Checkbutton(row, text="FD", variable=self.fd_var).pack(side=LEFT, padx=4)
        self.brs_var = tk.BooleanVar(value=False)
        tb.Checkbutton(row, text="BRS", variable=self.brs_var).pack(side=LEFT, padx=4)
        self.sync_var = tk.BooleanVar(value=False)
        tb.Checkbutton(row, text="同步", variable=self.sync_var,
                       bootstyle="round-toggle").pack(side=LEFT, padx=4)
        self.nocomp_var = tk.BooleanVar(value=False)
        tb.Checkbutton(row, text="无补偿", variable=self.nocomp_var,
                       bootstyle="round-toggle").pack(side=LEFT, padx=4)

        tb.Label(row, text="周期ms").pack(side=LEFT, padx=(12, 0))
        self.period_var = tk.StringVar(value="0")
        tb.Entry(row, textvariable=self.period_var, width=8).pack(side=LEFT, padx=4)

        row2 = tb.Frame(editor)
        row2.pack(fill=X, pady=(8, 0))
        tb.Label(row2, text="名称").pack(side=LEFT)
        self.name_var = tk.StringVar()
        tb.Entry(row2, textvariable=self.name_var, width=18).pack(side=LEFT, padx=(4, 12))
        tb.Label(row2, text="数据(hex)").pack(side=LEFT)
        self.data_var = tk.StringVar(value="")
        tb.Entry(row2, textvariable=self.data_var).pack(side=LEFT, fill=X,
                                                        expand=True, padx=(4, 12))
        tb.Button(row2, text="从数据库选…", bootstyle="secondary-outline",
                  command=self._pick_from_db).pack(side=LEFT, padx=2)
        tb.Button(row2, text="信号编辑…", bootstyle="info-outline",
                  command=self._pick_for_signal).pack(side=LEFT, padx=2)

        row3 = tb.Frame(editor)
        row3.pack(fill=X, pady=(8, 0))
        tb.Button(row3, text="加入列表", bootstyle="primary",
                  command=self._add_entry).pack(side=LEFT, padx=2)
        tb.Separator(row3, orient="vertical").pack(
            side=LEFT, fill=Y, padx=8, pady=2)
        tb.Button(row3, text="单次发送", bootstyle="warning-outline",
                  command=self._send_once_from_editor).pack(side=LEFT, padx=2)

        listbox = tb.Labelframe(self, text="发送列表（周期发送由固件本地调度）",
                                padding=6)
        listbox.pack(fill=BOTH, expand=True)

        bar = tb.Frame(listbox)
        bar.pack(fill=X, pady=(0, 6))
        tb.Button(bar, text="发送选中", bootstyle="success-outline",
                  command=self._send_selected).pack(side=LEFT, padx=2)
        tb.Button(bar, text="启动周期", bootstyle="info-outline",
                  command=self._start_selected).pack(side=LEFT, padx=2)
        tb.Button(bar, text="停止周期", bootstyle="warning-outline",
                  command=self._stop_selected).pack(side=LEFT, padx=2)
        tb.Button(bar, text="全部启动", bootstyle="info-outline",
                  command=lambda: self._bulk(True)).pack(side=LEFT, padx=(12, 2))
        tb.Button(bar, text="全部停止", bootstyle="warning-outline",
                  command=lambda: self._bulk(False)).pack(side=LEFT, padx=2)
        tb.Button(bar, text="删除选中", bootstyle="danger-outline",
                  command=self._remove_selected).pack(side=RIGHT, padx=2)

        selection_bar = tb.Frame(listbox)
        selection_bar.pack(fill=X, pady=(0, 6))
        tb.Button(selection_bar, text="全选可见", bootstyle="secondary-outline",
                  command=self._select_all_visible).pack(side=LEFT, padx=2)
        tb.Button(selection_bar, text="清除选择", bootstyle="secondary-outline",
                  command=self._clear_selection).pack(side=LEFT, padx=2)
        self.selection_count_var = tk.StringVar(value="已选 0 条")
        tb.Label(selection_bar, textvariable=self.selection_count_var).pack(
            side=LEFT, padx=8)
        tb.Label(selection_bar, text="Ctrl+单击多选 · Shift+单击连续选择 · Ctrl+A 全选可见",
                 bootstyle="secondary").pack(side=LEFT, padx=4)

        holder = tb.Frame(listbox)
        holder.pack(fill=BOTH, expand=True)
        self.tree = tb.Treeview(holder, columns=[c[0] for c in self.COLUMNS],
                                show="headings", selectmode="extended",
                                bootstyle="info")
        for key, title, width in self.COLUMNS:
            self.tree.heading(key, text=title)
            self.tree.column(key, width=ui_px(width, self),
                             anchor="w" if key in ("data", "comment") else "center",
                             stretch=(key == "data"))
        vsb = tb.Scrollbar(holder, orient="vertical", command=self.tree.yview,
                           bootstyle="round")
        self.tree.configure(yscrollcommand=vsb.set)
        vsb.pack(side=RIGHT, fill=Y)
        self.tree.pack(side=LEFT, fill=BOTH, expand=True)
        self.tree.tag_configure("running", foreground="#2ecc71")
        self.tree.bind("<Double-1>", self._on_double_click)
        self.tree.bind("<Button-1>", self._on_header_click, add="+")
        self.tree.bind("<<TreeviewSelect>>", self._update_selection_count)
        self.tree.bind("<Control-a>", self._select_all_visible)
        self.tree.bind("<Control-A>", self._select_all_visible)

    def _select_all_visible(self, _event=None):
        self.tree.selection_set([iid for iid in self.tree.get_children()
                                 if iid in self.entries])
        self.tree.focus_set()
        self._update_selection_count()
        return "break"

    def _clear_selection(self):
        self.tree.selection_remove(self.tree.selection())
        self._update_selection_count()

    def _update_selection_count(self, _event=None):
        self.selection_count_var.set(f"已选 {len(self._selected())} 条")

    def _on_double_click(self, event):
        if self.tree.identify_region(event.x, event.y) == "cell":
            iid = self.tree.identify_row(event.y)
            if iid in self.entries and iid in self.tree.get_children():
                self._send_entries([iid])
        return "break"

    def _on_header_click(self, event):
        if self.tree.identify_region(event.x, event.y) != "heading":
            return
        column = self.tree.identify_column(event.x)
        if column == "#1":
            value = simpledialog.askstring(
                "过滤名称/ID", "输入名称或 ID 包含的文本（空=全部）",
                initialvalue=self.msg_filter_var.get(), parent=self)
            if value is not None:
                self.msg_filter_var.set(value.strip())
                self._apply_filter()
        elif column == "#2":
            menu = tb.Menu(self, tearoff=0)
            for label in ("ALL", "RUNNING", "STOPPED"):
                menu.add_radiobutton(label=label, value=label,
                                     variable=self.state_filter_var,
                                     command=self._apply_filter)
            menu.tk_popup(event.x_root, event.y_root)
        elif column == "#3":
            menu = tb.Menu(self, tearoff=0)
            for label in ["ALL"] + list(CHN_NAMES.values()):
                menu.add_radiobutton(label=label, value=label,
                                     variable=self.chn_filter_var,
                                     command=self._apply_filter)
            menu.tk_popup(event.x_root, event.y_root)

    def _update_filter_headings(self):
        self.tree.heading("name", text="名称▾" +
                          (" *" if self.msg_filter_var.get() else ""))
        self.tree.heading("state", text="状态▾" +
                          (" [" + self.state_filter_var.get() + "]"
                           if self.state_filter_var.get() != "ALL" else ""))
        self.tree.heading("chn", text="通道▾" +
                          (" [" + self.chn_filter_var.get() + "]"
                           if self.chn_filter_var.get() != "ALL" else ""))

    # ---------- 编辑区 ----------

    def _chn_value(self) -> Optional[int]:
        for key, name in CHN_NAMES.items():
            if name == self.chn_var.get():
                return key if self._endpoint_ok(key) else None
        return None

    def _parse_data(self) -> Optional[bytes]:
        text = self.data_var.get().replace(",", " ").strip()
        if not text:
            return b""
        try:
            parts = text.split()
            if len(parts) == 1 and len(parts[0]) > 2:
                raw = bytes.fromhex(parts[0])
            else:
                raw = bytes(int(p, 16) for p in parts)
        except ValueError:
            messagebox.showerror("数据格式错误",
                                 "数据应为十六进制，如 00 11 22 或 001122")
            return None
        if len(raw) > 64:
            messagebox.showerror("数据过长", f"CAN-FD 最多 64 字节，给了 {len(raw)}")
            return None
        return raw

    def _build_frame(self) -> Optional[Frame]:
        data = self._parse_data()
        if data is None:
            return None
        try:
            can_id = int(self.id_var.get().strip(), 16)
        except ValueError:
            messagebox.showerror("ID 格式错误", "ID 应为十六进制，如 123 或 1A0")
            return None
        limit = 0x1FFFFFFF if self.ext_var.get() else 0x7FF
        if not 0 <= can_id <= limit:
            messagebox.showerror("ID 越界",
                                 f"{'扩展' if self.ext_var.get() else '标准'} "
                                 f"帧 ID 最大 0x{limit:X}")
            return None
        chn = self._chn_value()
        if chn is None:
            messagebox.showwarning("通道未装配",
                                   "当前选择的物理端点未装配或不可发送。")
            return None
        return Frame(
            can_id=can_id, data=data, chn=chn,
            fd=self.fd_var.get(), brs=self.brs_var.get() and self.fd_var.get(),
            ide=self.ext_var.get(), tx=True)

    def _schedule_filter(self):
        if self._filter_job is not None:
            try:
                self.after_cancel(self._filter_job)
            except tk.TclError:
                pass
        self._filter_job = self.after(150, self._apply_filter)

    def _clear_filters(self):
        self.msg_filter_var.set("")
        self.chn_filter_var.set("ALL")
        self.state_filter_var.set("ALL")
        self._apply_filter()

    def _apply_filter(self):
        self._filter_job = None
        selected = set(self._selected())
        self._update_filter_headings()
        wanted = self.msg_filter_var.get().strip().lower()
        channel = self.chn_filter_var.get()
        state = self.state_filter_var.get()
        # 在 detach 前清除，避免隐藏行保留选中状态；随后只恢复仍可见的行。
        self.tree.selection_remove(self.tree.selection())
        for iid in list(self.tree.get_children()):
            self.tree.detach(iid)
        for iid, entry in self.entries.items():
            frame = entry.frame
            if wanted and wanted not in entry.name.lower() and                     wanted not in frame.id_text().lower():
                continue
            if channel != "ALL" and CHN_NAMES.get(frame.chn, str(frame.chn)) != channel:
                continue
            if state == "RUNNING" and not entry.running:
                continue
            if state == "STOPPED" and entry.running:
                continue
            self.tree.reattach(iid, "", END)
        visible = self.tree.get_children()
        self.tree.selection_set([iid for iid in visible if iid in selected])
        if self.tree.focus() not in visible:
            self.tree.focus("")
        self._update_selection_count()

    def _pick_from_db(self):
        messages = self.owner.databases.all_messages(tx_only=True)
        if not messages:
            messagebox.showinfo("没有数据库",
                                "请先通过「数据库 -> 加载数据库…」载入数据库，"
                                "或直接手填 ID / 数据发送原始帧")
            return
        PickDialog(self, messages, self._apply_picked)

    def _apply_picked(self, info):
        changed_message = self._current_message is not info
        self._current_message = info
        self.id_var.set(f"{info.frame_id:X}")
        self.ext_var.set(info.is_extended)
        self.fd_var.set(info.is_fd or info.length > 8)
        self.data_var.set(" ".join("00" for _ in range(max(1, info.length))))
        if not self.name_var.get().strip():
            self.name_var.set(info.name)
        if info.cycle_ms:
            self.period_var.set(f"{info.cycle_ms:g}")
        if changed_message:
            self._bind_physical_channel()
        self._update_e2e_label()

    def _on_physical_channel_selected(self, _event=None):
        self._physical_channel_explicit = True

    def _bind_physical_channel(self):
        # Database bindings must not follow the toolbar's control-only selection.
        info = self._current_message
        if info is not None:
            self.chn_var.set(CHN_NAMES.get(info.chn, str(info.chn)))
            self._physical_channel_explicit = True

    def apply_capabilities(self, capabilities) -> None:
        """Gate the physical channel list to present endpoints."""
        self.capabilities = capabilities
        if capabilities is None:
            self.chn_box.configure(values=list(CHN_NAMES.values()))
            return
        labels = [CHN_NAMES[chn] for chn in capabilities.available_channels
                  if chn in CHN_NAMES and capabilities.can_tx(chn)]
        self.chn_box.configure(values=labels)
        # A different hardware manifest must not silently reroute saved bindings.
        if (self.chn_var.get() not in labels and
                not self._physical_channel_explicit):
            self.chn_var.set(labels[0] if labels else "")

    def _endpoint_ok(self, chn: int) -> bool:
        caps = getattr(self, "capabilities", None)
        return caps is None or caps.can_tx(chn)

    def _pick_for_signal(self):
        if self._current_message is not None:
            self._open_signal_editor(self._current_message)
            return
        messages = self.owner.databases.all_messages(tx_only=True)
        if not messages:
            messagebox.showinfo("没有数据库",
                                "请先通过「数据库 -> 加载数据库…」载入数据库，"
                                "或直接手填 ID / 数据发送原始帧")
            return
        PickDialog(self, messages, self._open_signal_editor)

    def _open_signal_editor(self, info):
        initial = self._parse_data() or b""
        if self._current_message is not info:
            initial = b""
        e2e = self._e2e_config_for_message(info)
        SignalEditorDialog(self, self.owner, info, initial, e2e,
                           lambda data: self._apply_signal_data(info, data))

    def _apply_signal_data(self, info, data: bytes):
        changed_message = self._current_message is not info
        self._current_message = info
        self.id_var.set(f"{info.frame_id:X}")
        self.ext_var.set(info.is_extended)
        self.fd_var.set(info.is_fd or info.length > 8)
        self.data_var.set(" ".join(f"{byte:02X}" for byte in data))
        if not self.name_var.get().strip():
            self.name_var.set(info.name)
        if info.cycle_ms:
            self.period_var.set(f"{info.cycle_ms:g}")
        if changed_message:
            self._bind_physical_channel()
        self._update_e2e_label()

    def _update_e2e_label(self):
        config = (self._e2e_config_for_message(self._current_message)
                  if self._current_message else None)
        if config:
            profiles = sorted({group.profile for group in config.groups})
            self.e2e_label.configure(
                text=f"E2E: {config.message_name} ({len(config.groups)} 组, "
                     f"Profile {'/'.join(profiles)})")
        else:
            parsed = len(getattr(self.owner, "e2e_configs", {}) or {})
            self.e2e_label.configure(
                text=(f"E2E: 该报文未配置（ARXML 已解析 {parsed} 条）"
                      if parsed else "E2E: 未配置"))
        network_dbs = [db for db in self.owner.databases.databases
                       if db.network]
        if network_dbs:
            nodes = sorted(network_dbs[0].simulated_nodes)
            self.sim_label.configure(
                text=f"模拟节点: {', '.join(nodes) if nodes else '-'}")
        else:
            self.sim_label.configure(text="模拟节点: raw / 无 ARXML")

    def _e2e_config_for_message(self, info):
        config = self.owner.databases.e2e_config_for_message(info)
        if config is not None:
            return config
        return self._manual_e2e_configs.get(info.name)

    def _e2e_config_for_entry(self, entry):
        if not entry.message_name:
            return None
        matches = self.owner.databases.messages_for_identity(
            name=entry.message_name,
            frame_id=entry.frame.can_id,
            is_extended=entry.frame.ide,
            chn=entry.frame.chn,
            channel=entry.message_channel,
            database_path=entry.database_path or None)
        if len(matches) > 1:
            logger.warning(
                "发送项匹配到多个数据库定义，E2E 已禁用：%s / %s",
                entry.message_name, entry.frame.id_text())
            return _E2E_IDENTITY_ERROR
        if matches:
            return self._e2e_config_for_message(matches[0])
        if entry.database_path:
            logger.warning(
                "发送项数据库定义未找到，E2E 未应用：%s / %s",
                entry.message_name, entry.frame.id_text())
            return _E2E_IDENTITY_ERROR
        return self._manual_e2e_configs.get(entry.message_name)

    @staticmethod
    def _message_matches_frame(info, frame) -> bool:
        return (info.frame_id == frame.can_id
                and info.is_extended == frame.ide
                and info.chn == frame.chn)

    def _load_e2e(self):
        paths = filedialog.askopenfilenames(
            title="选择旧版 E2E 生成类文件（可选，ARXML 已自动解析）",
            parent=self,
            filetypes=[("Python generated class", "*.py"),
                       ("All files", "*.*")])
        if not paths:
            return
        configs = {}
        try:
            for path in paths:
                configs.update(load_e2e_class_file(path))
        except Exception as error:
            messagebox.showerror("E2E 配置加载失败", str(error))
            return
        self._manual_e2e_configs.update(configs)
        self.owner.e2e_configs.update(configs)
        self.e2e_label.configure(text=f"E2E: 已加载 {len(configs)} 条报文")
        messagebox.showinfo("E2E 配置", f"已加载 {len(configs)} 条报文的 E2E 组")

    def _select_arxml_channel(self):
        channel = self.ds_channel_var.get()
        if channel and channel != self.owner.current_arxml_channel():
            self.owner.set_arxml_channel(channel)
            self._current_message = None
        self._update_e2e_label()

    def refresh(self):
        channels = self.owner.arxml_channels()
        if list(self.ds_channel_box["values"]) != channels:
            self.ds_channel_box.configure(values=channels)
        current = self.owner.current_arxml_channel() or ""
        if self.ds_channel_var.get() != current:
            self.ds_channel_var.set(current)
        self.chn_box.configure(state="readonly")
        self._update_e2e_label()

    # ---------- 列表操作 ----------

    def add_message_infos(self, infos) -> int:
        """Add database messages to the send list with zeroed payload."""
        added = 0
        for info in infos:
            length = max(1, min(64, int(info.length or 8)))
            fd = bool(info.is_fd or length > 8)
            frame = Frame(can_id=info.frame_id, data=bytes(length),
                          chn=info.chn, ide=info.is_extended,
                          fd=fd, brs=fd, tx=True)
            database = self.owner.databases.database_for_message(info)
            entry = SendEntry(
                frame, float(info.cycle_ms or 0), info.name, info.name,
                os.path.abspath(database.path) if database else "",
                info.channel)
            iid = self.tree.insert("", END, values=self._values(entry))
            self.entries[iid] = entry
            added += 1
        if added:
            self._update_e2e_label()
            self._apply_filter()
            self.owner.mark_project_dirty()
        return added

    def _add_entry(self):
        frame = self._build_frame()
        if frame is None:
            return
        try:
            period = float(self.period_var.get() or 0)
        except ValueError:
            period = 0.0
        name = self.name_var.get().strip()
        if not name:
            # 没起名就用数据库里的报文名兜底，再不行用 ID
            info = self.owner.lookup_message(frame)
            name = info.name if info else frame.id_text()
        info = self._current_message
        if info is None or not self._message_matches_frame(info, frame):
            info = None
        message_name = info.name if info else ""
        database = (self.owner.databases.database_for_message(info)
                    if info else None)
        entry = SendEntry(
            frame, period, name, message_name,
            os.path.abspath(database.path) if database else "",
            info.channel if info else None)
        iid = self.tree.insert("", END, values=self._values(entry))
        self.entries[iid] = entry
        self._update_e2e_label()
        self._apply_filter()
        self.owner.mark_project_dirty()

    # ---------- 工程序列化 ----------

    def to_config(self) -> list:
        return [self.entries[iid].to_config()
                for iid in self.tree.get_children() if iid in self.entries]

    def from_config(self, items) -> None:
        self._bulk(False)
        self.tree.delete(*self.tree.get_children())
        self.entries.clear()
        for item in items or []:
            try:
                entry = SendEntry.from_config(item)
            except (ValueError, TypeError) as error:
                logger.warning("跳过无效发送项配置：%s (%s)", item, error)
                continue
            iid = self.tree.insert("", END, values=self._values(entry))
            self.entries[iid] = entry
        self._apply_filter()

    def _values(self, entry: SendEntry):
        frame = entry.frame
        kind = "CAN-FD" if frame.fd else "CAN"
        if frame.fd and frame.brs:
            kind += "+BRS"
        return (
            entry.name,
            "运行中" if entry.running else "停止",
            CHN_NAMES.get(frame.chn, str(frame.chn)),
            frame.id_text(),
            kind,
            str(len(frame.data)),
            f"{entry.period_ms:g}" if entry.period_ms else "",
            frame.data_text(),
        )

    def _refresh_row(self, iid):
        entry = self.entries[iid]
        self.tree.item(iid, values=self._values(entry),
                       tags=("running",) if entry.running else ())

    def _selected(self):
        selected = set(self.tree.selection())
        return [iid for iid in self.tree.get_children()
                if iid in selected and iid in self.entries]

    def _send_once_from_editor(self):
        frame = self._build_frame()
        if frame is None:
            return
        if not self.owner.require_device():
            return
        info = self._current_message
        config = None
        if info and self._message_matches_frame(info, frame):
            config = self._e2e_config_for_message(info)
        elif info and self._e2e_config_for_message(info):
            messagebox.showwarning(
                "E2E 未应用",
                "当前 ID、帧格式或物理通道与所选数据库报文不一致；"
                "本次将按原始数据发送。")
        if config:
            frame = replace(frame, data=config.apply(frame.data))
            self.data_var.set(" ".join(f"{byte:02X}" for byte in frame.data))
        self.owner.device.send_frame(frame, sync=bool(self.sync_var.get()))

    def _send_selected(self):
        self._send_entries(self._selected())

    def _send_entries(self, iids):
        if not self.owner.require_device():
            return
        plain = []
        identity_errors = []
        blocked = []
        for iid in iids:
            entry = self.entries[iid]
            if not self._endpoint_ok(entry.frame.chn):
                blocked.append(entry.name)
                continue
            config = self._e2e_config_for_entry(entry)
            if config is _E2E_IDENTITY_ERROR:
                identity_errors.append(entry.name)
                continue
            if config:
                frame = replace(entry.frame,
                                data=config.apply(entry.frame.data))
                entry.frame.data = frame.data
                self.owner.device.send_frame(frame)
            else:
                plain.append(entry.frame)
        if plain:
            self.owner.device.send_frames(plain)
        if identity_errors:
            messagebox.showerror(
                "发送项数据库身份错误",
                "以下发送项的数据库定义不唯一或已不存在，未发送：\n" +
                "\n".join(identity_errors))
        if blocked:
            messagebox.showwarning(
                "端点未装配",
                "以下发送项的物理端点未装配或不可发送：\n" +
                "\n".join(blocked))

    def _start_selected(self):
        selected = self._selected()  # 状态筛选可能在逐行启动后改变选择。
        if not self.owner.require_device():
            return
        for iid in selected:
            self._start(iid)

    def _start(self, iid):
        entry = self.entries[iid]
        if entry.running or entry.period_ms <= 0:
            return
        if not self._endpoint_ok(entry.frame.chn):
            messagebox.showwarning(
                "端点未装配", f"{entry.name} 的物理端点未装配或不可发送。")
            return
        config = self._e2e_config_for_entry(entry)
        if config is _E2E_IDENTITY_ERROR:
            messagebox.showerror(
                "发送项数据库身份错误",
                f"无法唯一确认 {entry.name} 的数据库定义，未启动周期发送。")
            return
        if config:
            self._start_e2e(iid)
            return
        slot = self.owner.device.add_cyc(
            entry.frame, int(entry.period_ms * 1000),
            no_compensation=bool(self.nocomp_var.get()))
        if slot < 0:
            logger.error("周期发送启动失败：%s / %s（返回 %s），可手动重试",
                         entry.name, entry.frame.id_text(), slot)
            return
        entry.slot_id = slot
        self._refresh_row(iid)
        self._apply_filter()

    def _start_e2e(self, iid):
        entry = self.entries[iid]
        config = self._e2e_config_for_entry(entry)
        if config is None or config is _E2E_IDENTITY_ERROR:
            logger.error("E2E 周期发送配置丢失：%s", entry.message_name)
            return
        stop = threading.Event()
        entry.host_stop = stop

        def worker():
            period = max(0.001, entry.period_ms / 1000.0)
            while not stop.wait(period):
                if self.owner.device is None:
                    break
                frame = replace(entry.frame,
                                data=config.apply(entry.frame.data))
                entry.frame.data = frame.data
                self.owner.device.send_frame(frame)
                entry.sent += 1

        entry.host_thread = threading.Thread(
            target=worker, name=f"e2e-{entry.name}", daemon=True)
        entry.host_thread.start()
        self._refresh_row(iid)
        self._apply_filter()

    def _stop_selected(self):
        selected = self._selected()
        for iid in selected:
            self._stop(iid)

    def _stop(self, iid):
        entry = self.entries[iid]
        if entry.host_stop is not None:
            entry.host_stop.set()
            entry.host_stop = None
        if entry.host_thread is not None:
            entry.host_thread.join(timeout=0.5)
            entry.host_thread = None
        if entry.slot_id is not None:
            if self.owner.device:
                self.owner.device.remove_cyc(entry.slot_id)
            entry.slot_id = None
        self._refresh_row(iid)
        self._apply_filter()

    def _bulk(self, start: bool):
        if start and not self.owner.require_device():
            return
        for iid in list(self.entries):
            self._start(iid) if start else self._stop(iid)

    def _remove_selected(self):
        selected = self._selected()
        for iid in selected:
            self._stop(iid)
            self.tree.delete(iid)
            self.entries.pop(iid, None)
        self._apply_filter()
        self.owner.mark_project_dirty()

    def on_disconnect(self):
        """断开时固件侧的槽位已失效，本地状态要跟着复位。"""
        self.apply_capabilities(None)
        for iid, entry in self.entries.items():
            if entry.host_stop is not None:
                entry.host_stop.set()
                entry.host_stop = None
            if entry.host_thread is not None:
                entry.host_thread.join(timeout=0.5)
                entry.host_thread = None
            entry.slot_id = None
            self._refresh_row(iid)
        self._apply_filter()


class PickDialog(tb.Toplevel):
    """从已加载数据库里挑一条报文。"""

    def __init__(self, master, messages, on_pick):
        super().__init__(master)
        self.title("选择报文")
        self.on_pick = on_pick
        self.messages = messages

        self.filter_var = tk.StringVar()
        bar = tb.Frame(self, padding=8)
        bar.pack(fill=X)
        tb.Label(bar, text="搜索").pack(side=LEFT)
        entry = tb.Entry(bar, textvariable=self.filter_var)
        entry.pack(side=LEFT, fill=X, expand=True, padx=6)
        entry.bind("<KeyRelease>", lambda _e: self._reload())

        # 按钮先于列表 pack：窗口比内容矮时先保住按钮，挤压留给列表。
        tb.Button(self, text="选择", bootstyle="primary",
                  command=self._choose).pack(side=BOTTOM, pady=(0, 10))

        self.tree = tb.Treeview(self, columns=("id", "name", "dlc", "cycle"),
                                show="headings", bootstyle="info")
        for key, title, width in (("id", "ID", 90), ("name", "名称", 260),
                                  ("dlc", "长度", 60), ("cycle", "周期ms", 80)):
            self.tree.heading(key, text=title)
            self.tree.column(key, width=ui_px(width, self),
                             anchor="w" if key == "name" else "center")
        self.tree.pack(fill=BOTH, expand=True, padx=8, pady=6)
        self.tree.bind("<Double-1>", lambda _e: self._choose())

        self._reload()
        center_on_parent(self, master, width=ui_px(560, self),
                         height=ui_px(420, self))
        self.transient(master)
        self.grab_set()

    def _reload(self):
        text = self.filter_var.get().lower()
        self.tree.delete(*self.tree.get_children())
        self._shown = []
        for info in self.messages:
            if text and text not in info.name.lower() and text not in info.id_text().lower():
                continue
            self.tree.insert("", END, values=(
                info.id_text(), info.name, info.length,
                f"{info.cycle_ms:g}" if info.cycle_ms else ""))
            self._shown.append(info)
            if len(self._shown) >= 2000:
                break

    def _choose(self):
        selection = self.tree.selection()
        if not selection:
            return
        index = self.tree.index(selection[0])
        if 0 <= index < len(self._shown):
            self.on_pick(self._shown[index])
        self.destroy()
