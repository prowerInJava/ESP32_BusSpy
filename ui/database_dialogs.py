#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Database loading progress and ARXML channel/node selection dialogs."""
from __future__ import annotations

import queue
import threading
import tkinter as tk
from tkinter import END, LEFT, RIGHT, BOTH, X, Y, filedialog
from typing import Dict, Iterable, List, Optional, Tuple

import ttkbootstrap as tb

from BusSpyTool.core.database import CanDatabase
from BusSpyTool.ui import center_on_parent
from BusSpyTool.ui.dialogs import messagebox


def _center_on_parent(window, parent) -> None:
    """Place a modal on the parent's monitor, not blindly on screen 1."""
    center_on_parent(window, parent)


class _LoadProgressDialog(tb.Toplevel):
    """Indeterminate progress while cantools/ARXML parsing runs off the UI thread."""

    def __init__(self, parent, path: str, chn: int = 0,
                 dbc_dir: Optional[str] = None,
                 extra_buses: Iterable[str] = ()):
        super().__init__(parent)
        self.title("加载数据库")
        self.resizable(False, False)
        self.transient(parent)
        self.grab_set()
        self._queue: "queue.Queue[Tuple[str, str]]" = queue.Queue()
        self._done = False
        self.result: Optional[CanDatabase] = None
        self._path = path
        self._chn = chn
        self._dbc_dir = dbc_dir
        self._extra_buses = list(extra_buses or ())

        body = tb.Frame(self, padding=18)
        body.pack(fill=BOTH, expand=True)
        self._label = tb.Label(body, text=f"正在加载 {path}…", width=52,
                               anchor="w")
        self._label.pack(fill=X, pady=(0, 12))
        self._bar = tb.Progressbar(body, mode="indeterminate", length=360)
        self._bar.pack(fill=X)
        self._bar.start(12)
        _center_on_parent(self, parent)

        self._thread = threading.Thread(target=self._work, daemon=True)
        self._thread.start()
        self.after(100, self._poll)

    def _report(self, text: str):
        self._queue.put(("progress", text))

    def _work(self):
        db = CanDatabase(self._path, chn=self._chn,
                         dbc_dir=self._dbc_dir,
                         extra_buses=self._extra_buses)
        try:
            db.load(progress=self._report)
        except Exception as error:  # load() normally records its own error
            db.load_error = f"{type(error).__name__}: {error}"
        self.result = db
        self._queue.put(("done", ""))

    def _poll(self):
        try:
            while True:
                kind, text = self._queue.get_nowait()
                if kind == "progress" and text:
                    self._label.configure(text=text)
                elif kind == "done":
                    self._done = True
        except queue.Empty:
            pass
        if self._done:
            self._bar.stop()
            self.destroy()
        else:
            self.after(100, self._poll)


class DatabaseModeDialog(tb.Toplevel):
    """Pick how the app should treat databases: ARXML, DBC, both, or none."""

    MODES = (
        ("arxml", "仅 ARXML",
         "只解析 ARXML 里的帧和本 ECU 的端口，对端节点按帧名前缀推断。"),
        ("dbc", "仅 DBC",
         "只按 DBC（或 KCD / SYM）的发送方 / 接收方解析，不做 ARXML 对齐。"),
        ("arxml_dbc", "ARXML + DBC 对齐",
         "用 DBC 目录覆盖 ARXML 的发送方 / 接收方，并补进 ARXML 里没有的报文。"),
        ("none", "不加载数据库",
         "原始报文模式：Trace 只显示原始帧，发送页手动填 ID / 数据。"),
    )

    def __init__(self, parent):
        super().__init__(parent)
        self.title("数据库加载方式")
        self.resizable(False, False)
        self.transient(parent)
        self.grab_set()
        self.result: Optional[str] = None

        body = tb.Frame(self, padding=16)
        body.pack(fill=BOTH, expand=True)
        self.mode_var = tk.StringVar(value="arxml")
        for value, label, hint in self.MODES:
            tb.Radiobutton(body, text=label, value=value,
                           variable=self.mode_var).pack(anchor="w")
            tb.Label(body, text=hint, bootstyle="secondary", wraplength=420,
                     justify=LEFT).pack(anchor="w", padx=(22, 0), pady=(0, 8))

        buttons = tb.Frame(body)
        buttons.pack(fill=X, pady=(6, 0))
        tb.Button(buttons, text="取消", bootstyle="secondary",
                  command=self.destroy).pack(side=RIGHT)
        tb.Button(buttons, text="确定", bootstyle="primary",
                  command=self._accept).pack(side=RIGHT, padx=(0, 6))
        _center_on_parent(self, parent)

    def _accept(self):
        self.result = self.mode_var.get()
        self.destroy()


class ChannelMapDialog(tb.Toplevel):
    """Map ARXML clusters to hardware endpoints and pick the simulated ECUs."""

    UNMAPPED = "不映射"

    def __init__(self, parent, database: CanDatabase,
                 endpoints: Optional[List[Tuple[int, str]]] = None,
                 taken: Optional[dict] = None):
        super().__init__(parent)
        self.database = database
        self.result: Optional[Tuple[Dict[str, int], list]] = None
        self.title("通道映射 / 模拟节点")
        self.resizable(False, False)
        self.transient(parent)
        self.grab_set()
        self._nodes = list(database.nodes)
        self._endpoints = list(endpoints or [])
        self._taken = dict(taken or {})
        self._label_to_endpoint = {label: chn for chn, label in self._endpoints}
        self._rows: Dict[str, tk.StringVar] = {}

        body = tb.Frame(self, padding=16)
        body.pack(fill=BOTH, expand=True)
        tb.Label(body, text="通道 → 硬件端点", font=("", 10, "bold")).pack(anchor="w")
        tb.Label(
            body, bootstyle="secondary", wraplength=460, justify=LEFT,
            text=("一个端点只能映射一个通道；未映射的通道不解码，"
                  "报文仍可在发送页手动发送。")
        ).pack(anchor="w", pady=(2, 6))

        table = tb.Frame(body)
        table.pack(fill=X, pady=(0, 12))
        for channel in database.channels:
            row = tb.Frame(table)
            row.pack(fill=X, pady=2)
            count = sum(1 for info in database.messages
                        if info.channel == channel)
            tb.Label(row, text=channel, width=26, anchor="w").pack(side=LEFT)
            tb.Label(row, text=f"{count} 条报文", width=10, anchor="w",
                     bootstyle="secondary").pack(side=LEFT)
            var = tk.StringVar(
                value=self._label_for(database.channel_map.get(channel)))
            self._rows[channel] = var
            box = tb.Combobox(row, textvariable=var, state="readonly",
                              width=18, values=self._values())
            box.pack(side=LEFT)
            box.bind("<<ComboboxSelected>>",
                     lambda _e, name=channel: self._on_endpoint_changed(name))

        tb.Label(body, text="模拟节点（可多选）", font=("", 10, "bold")).pack(anchor="w")
        tb.Label(
            body, bootstyle="secondary", wraplength=460, justify=LEFT,
            text=("勾选 ECU 后，工具按该 ECU 的方向收发：勾选 ADCU 表示发送 "
                  "ADCU 的报文；勾选 BCM/PSCM/FLR 等表示向 ADCU 发送这些节点的报文。"
                  "全部取消勾选表示仅监听，不发送任何节点报文。")
        ).pack(anchor="w", pady=(2, 6))

        holder = tb.Frame(body)
        holder.pack(fill=BOTH, expand=True)
        self.listbox = tk.Listbox(holder, selectmode=tk.MULTIPLE, height=12,
                                  exportselection=False)
        scroll = tb.Scrollbar(holder, orient="vertical", command=self.listbox.yview)
        self.listbox.configure(yscrollcommand=scroll.set)
        self.listbox.pack(side=LEFT, fill=BOTH, expand=True)
        scroll.pack(side=RIGHT, fill=Y)

        buttons = tb.Frame(body)
        buttons.pack(fill=X, pady=(10, 0))
        tb.Button(buttons, text="全选", bootstyle="secondary-outline",
                  command=self._select_all).pack(side=LEFT)
        tb.Button(buttons, text="清空", bootstyle="secondary-outline",
                  command=self._clear).pack(side=LEFT, padx=6)
        tb.Button(buttons, text="取消", bootstyle="secondary",
                  command=self.destroy).pack(side=RIGHT)
        tb.Button(buttons, text="确定", bootstyle="primary",
                  command=self._accept).pack(side=RIGHT, padx=(0, 6))

        self._render_nodes()
        _center_on_parent(self, parent)

    def _label_for(self, endpoint: Optional[int]) -> str:
        for chn, label in self._endpoints:
            if chn == endpoint:
                return label
        return self.UNMAPPED

    def _values(self) -> List[str]:
        return [self.UNMAPPED] + [label for chn, label in self._endpoints
                                  if chn not in self._taken]

    def _on_endpoint_changed(self, channel: str):
        chosen = self._rows[channel].get()
        if chosen == self.UNMAPPED:
            return
        for other, var in self._rows.items():
            if other != channel and var.get() == chosen:
                var.set(self.UNMAPPED)

    def _selected_nodes(self) -> list:
        return [self._nodes[i] for i in self.listbox.curselection()]

    def _render_nodes(self):
        infos = self.database.messages
        self.listbox.delete(0, END)
        for node in self._nodes:
            tx = sum(1 for info in infos
                     if self.database.message_is_tx(info, [node]))
            rx = len(infos) - tx
            self.listbox.insert(END, f"{node:<12}  TX {tx:3d} / RX {rx:3d}")
            if node in self.database.simulated_nodes:
                self.listbox.selection_set(END)

    def _select_all(self):
        self.listbox.selection_set(0, END)

    def _clear(self):
        self.listbox.selection_clear(0, END)

    def _accept(self):
        mapping = {}
        for channel, var in self._rows.items():
            label = var.get()
            if label != self.UNMAPPED:
                mapping[channel] = self._label_to_endpoint[label]
        self.result = (mapping, self._selected_nodes())
        self.destroy()


class DbcAlignDialog(tb.Toplevel):
    """Pick the DBC directory that aligns ARXML senders/receivers/nodes."""

    def __init__(self, parent, dbc_dir: str = "", extra_buses: str = ""):
        super().__init__(parent)
        self.title("对齐 DBC（可选）")
        self.resizable(False, False)
        self.transient(parent)
        self.grab_set()
        self.result: Optional[Tuple[str, List[str]]] = None

        body = tb.Frame(self, padding=16)
        body.pack(fill=BOTH, expand=True)
        tb.Label(body, text="DBC 目录", font=("", 10, "bold")).pack(anchor="w")
        row = tb.Frame(body)
        row.pack(fill=X, pady=(4, 10))
        self.dir_var = tk.StringVar(value=dbc_dir)
        tb.Entry(row, textvariable=self.dir_var, width=44).pack(
            side=LEFT, fill=X, expand=True)
        tb.Button(row, text="浏览…", bootstyle="secondary-outline",
                  command=self._browse).pack(side=RIGHT, padx=(6, 0))

        tb.Label(body, text="附加总线（逗号分隔，ARXML 里没有的总线）",
                 font=("", 10, "bold")).pack(anchor="w")
        self.bus_var = tk.StringVar(value=extra_buses)
        tb.Entry(body, textvariable=self.bus_var, width=44).pack(
            fill=X, pady=(4, 6))
        tb.Label(
            body, bootstyle="secondary", wraplength=420, justify=LEFT,
            text=("ADCU 的 ARXML extract 只带本 ECU 自己的端口，对端节点要靠 DBC "
                  "才能确定（例如 NM 唤醒帧的真实发送方）。留空则只按 ARXML 解析。")
        ).pack(anchor="w", pady=(0, 10))

        buttons = tb.Frame(body)
        buttons.pack(fill=X)
        tb.Button(buttons, text="跳过", bootstyle="secondary",
                  command=self._skip).pack(side=RIGHT)
        tb.Button(buttons, text="确定", bootstyle="primary",
                  command=self._accept).pack(side=RIGHT, padx=(0, 6))
        _center_on_parent(self, parent)

    def _browse(self):
        chosen = filedialog.askdirectory(
            title="选择 DBC 目录", parent=self,
            initialdir=self.dir_var.get() or None)
        if chosen:
            self.dir_var.set(chosen)

    def _skip(self):
        self.result = ("", [])
        self.destroy()

    def _accept(self):
        raw = self.bus_var.get().replace("，", ",")
        buses = [item.strip() for item in raw.split(",") if item.strip()]
        self.result = (self.dir_var.get().strip(), buses)
        self.destroy()


def load_database_with_progress(parent, path: str, chn: int = 0,
                                channel: Optional[str] = None,
                                nodes: Optional[Iterable[str]] = None,
                                monitored_nodes: Optional[Iterable[str]] = None,
                                ask_selection: bool = True,
                                dbc_dir: Optional[str] = None,
                                extra_buses: Iterable[str] = (),
                                channel_map: Optional[Dict[str, int]] = None,
                                endpoints: Optional[List[Tuple[int, str]]] = None,
                                taken: Optional[dict] = None) -> Optional[CanDatabase]:
    """Load a database with a modal progress bar; optionally map channels."""
    dialog = _LoadProgressDialog(parent, path, chn=chn, dbc_dir=dbc_dir,
                                 extra_buses=extra_buses)
    parent.wait_window(dialog)
    db = dialog.result
    if db is None or db.load_error:
        return db
    if db.network:
        if channel_map is not None:
            db.set_channel_map(channel_map)
            db.set_selection(None, nodes, monitored_nodes)
        elif channel is not None:
            # 旧工程只存了一个通道：把它绑到加载时的端点上。
            db.set_selection(channel, nodes, monitored_nodes)
            db.set_channel_map({channel: db.chn})
        elif ask_selection:
            picker = ChannelMapDialog(parent, db, endpoints=endpoints,
                                      taken=taken)
            parent.wait_window(picker)
            if picker.result is None:
                return None
            mapping, selected_nodes = picker.result
            db.set_channel_map(mapping)
            db.set_selection(None, selected_nodes, None)
    elif nodes is not None or monitored_nodes is not None:
        # DBC 没有通道概念，恢复工程时只还原模拟/监视节点。
        db.set_selection(None, nodes, monitored_nodes)
    return db
