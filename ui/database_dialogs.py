#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Database loading progress and ARXML channel/node selection dialogs."""
from __future__ import annotations

import queue
import threading
import tkinter as tk
from tkinter import END, LEFT, RIGHT, BOTH, X, Y
from typing import Iterable, Optional, Tuple

import ttkbootstrap as tb

from BusSpyTool.core.database import CanDatabase
from BusSpyTool.ui.dialogs import messagebox


def _center_on_parent(window, parent) -> None:
    """Place a modal on the parent's monitor, not blindly on screen 1."""
    try:
        window.update_idletasks()
        width = max(1, window.winfo_reqwidth())
        height = max(1, window.winfo_reqheight())
        px = parent.winfo_rootx() + parent.winfo_width() // 2
        py = parent.winfo_rooty() + parent.winfo_height() // 2
        x = px - width // 2
        y = py - height // 2
        window.geometry(f"{width}x{height}+{x}+{y}")
    except Exception:
        pass


class _LoadProgressDialog(tb.Toplevel):
    """Indeterminate progress while cantools/ARXML parsing runs off the UI thread."""

    def __init__(self, parent, path: str, chn: int = 0):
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
        db = CanDatabase(self._path, chn=self._chn)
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


class NetworkDialog(tb.Toplevel):
    """Pick one ARXML CAN cluster and the ECU(s) this tool simulates."""

    def __init__(self, parent, database: CanDatabase):
        super().__init__(parent)
        self.database = database
        self.result: Optional[Tuple[str, list]] = None
        self.title("选择 CAN 通道 / 模拟节点")
        self.resizable(False, False)
        self.transient(parent)
        self.grab_set()
        self._nodes = list(database.nodes)

        body = tb.Frame(self, padding=16)
        body.pack(fill=BOTH, expand=True)
        tb.Label(body, text="CAN 通道", font=("", 10, "bold")).pack(anchor="w")
        self.channel_var = tk.StringVar(
            value=database.active_channel or
            (database.channels[0] if database.channels else ""))
        self.channel_box = tb.Combobox(
            body, textvariable=self.channel_var, state="readonly",
            values=database.channels, width=34)
        self.channel_box.pack(fill=X, pady=(4, 12))
        self.channel_box.bind("<<ComboboxSelected>>", lambda _e: self._render_nodes())

        tb.Label(body, text="模拟节点（可多选）", font=("", 10, "bold")).pack(anchor="w")
        tb.Label(
            body, bootstyle="secondary", wraplength=400, justify=LEFT,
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

    def _selected_nodes(self) -> list:
        return [self._nodes[i] for i in self.listbox.curselection()]

    def _render_nodes(self):
        channel = self.channel_var.get()
        current = set(self._selected_nodes())
        selected = current or set(self.database.simulated_nodes)
        self.listbox.delete(0, END)
        for node in self._nodes:
            channel_infos = [info for info in
                             self.database.all_channel_messages
                             if info.channel == channel]
            tx = sum(1 for info in channel_infos
                     if self.database.message_is_tx(info, [node]))
            rx = sum(1 for info in channel_infos
                     if not self.database.message_is_tx(info, [node]))
            self.listbox.insert(END, f"{node:<12}  TX {tx:3d} / RX {rx:3d}")
            if node in selected:
                self.listbox.selection_set(END)

    def _select_all(self):
        self.listbox.selection_set(0, END)

    def _clear(self):
        self.listbox.selection_clear(0, END)

    def _accept(self):
        self.result = (self.channel_var.get(), self._selected_nodes())
        self.destroy()


def load_database_with_progress(parent, path: str, chn: int = 0,
                                channel: Optional[str] = None,
                                nodes: Optional[Iterable[str]] = None,
                                monitored_nodes: Optional[Iterable[str]] = None,
                                ask_selection: bool = True) -> Optional[CanDatabase]:
    """Load a database with a modal progress bar; optionally choose channel/nodes."""
    dialog = _LoadProgressDialog(parent, path, chn=chn)
    parent.wait_window(dialog)
    db = dialog.result
    if db is None or db.load_error:
        return db
    if db.network:
        if channel is not None:
            db.set_selection(channel, nodes, monitored_nodes)
        elif ask_selection:
            picker = NetworkDialog(parent, db)
            parent.wait_window(picker)
            if picker.result is None:
                return None
            db.set_selection(*picker.result)
    elif nodes is not None or monitored_nodes is not None:
        # DBC 没有通道概念，恢复工程时只还原模拟/监视节点。
        db.set_selection(None, nodes, monitored_nodes)
    return db
