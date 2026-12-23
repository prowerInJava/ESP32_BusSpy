#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Per-message signal editor used by the send page."""
from __future__ import annotations

import tkinter as tk
from typing import Dict, Optional

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, BOTTOM, END, LEFT, RIGHT, X, Y

from BusSpyTool.core.database import MessageInfo, SignalInfo
from BusSpyTool.core.e2e import E2EConfig
from BusSpyTool.ui import center_on_parent, ui_px
from BusSpyTool.ui.dialogs import messagebox, simpledialog


class SignalEditorDialog(tb.Toplevel):
    def __init__(self, master, owner, message: MessageInfo,
                 initial: bytes = b"", e2e: Optional[E2EConfig] = None,
                 on_apply=None):
        super().__init__(master)
        self.owner = owner
        self.message = message
        self.e2e = e2e
        self.on_apply = on_apply
        self.values: Dict[str, float] = {}
        self._auto_signals = set()
        if e2e:
            for group in e2e.groups:
                for guard in (group.crc_signal, group.counter_signal):
                    if guard is not None:
                        self._auto_signals.add(guard.name)
        self.title(f"编辑信号 - {message.name}")
        self.transient(master)
        self.grab_set()

        bar = tb.Frame(self, padding=8)
        bar.pack(fill=X)
        tb.Label(bar, text=f"{message.id_text()}  {message.name}  "
                           f"{message.length} bytes",
                 bootstyle="secondary").pack(side=LEFT)
        if e2e:
            tb.Label(bar, text=f"E2E: {', '.join(g.name for g in e2e.groups)}",
                     bootstyle="warning").pack(side=RIGHT)

        # 底部按钮先于列表 pack：窗口比内容矮时先保住按钮，挤压留给列表。
        bottom = tb.Frame(self, padding=8)
        bottom.pack(side=BOTTOM, fill=X)
        tb.Button(bottom, text="双击修改选中信号", bootstyle="secondary-outline",
                  command=self._edit_selected).pack(side=LEFT)
        tb.Button(bottom, text="取消", bootstyle="danger-outline",
                  command=self.destroy).pack(side=RIGHT, padx=4)
        tb.Button(bottom, text="编码并应用", bootstyle="primary",
                  command=self._apply).pack(side=RIGHT, padx=4)

        self.tree = tb.Treeview(self, columns=("signal", "value", "unit",
                                               "range", "choices"),
                                show="headings", bootstyle="info")
        for key, title, width in (
                ("signal", "信号", 240), ("value", "物理值", 130),
                ("unit", "单位", 70), ("range", "范围", 150),
                ("choices", "选项", 220)):
            self.tree.heading(key, text=title)
            self.tree.column(key, width=ui_px(width, self),
                             anchor="w" if key in ("signal", "choices") else "center")
        self.tree.pack(fill=BOTH, expand=True, padx=8, pady=6)
        self.tree.bind("<Double-1>", lambda _e: self._edit_selected())

        self._load(initial)
        self._reload()
        center_on_parent(self, master, width=ui_px(760, self),
                         height=ui_px(520, self))

    def _load(self, initial: bytes):
        decoded = None
        if initial:
            decoded = self.owner.databases.decode_message(self.message, initial)
        for signal in self.message.signals:
            value = decoded.get(signal.name) if decoded else None
            if value is None:
                # 没有当前值就按数据库声明的初值预填，避免全 0 周期帧。
                value = signal.initial if signal.initial is not None else 0
            try:
                self.values[signal.name] = float(value)
            except (TypeError, ValueError):
                self.values[signal.name] = 0.0

    def _reload(self):
        self.tree.delete(*self.tree.get_children())
        for signal in self.message.signals:
            value = self.values.get(signal.name, 0)
            shown = f"{value:g}" if isinstance(value, float) else str(value)
            if signal.name in self._auto_signals:
                note = "E2E 自动生成"
            else:
                note = signal.choices.get(int(value)) if signal.choices else None
            self.tree.insert("", END, iid=signal.name, values=(
                signal.name, shown, signal.unit, signal.range_text,
                note or ""))

    def _edit_selected(self):
        selection = self.tree.selection()
        if not selection:
            return
        signal = next((s for s in self.message.signals
                       if s.name == selection[0]), None)
        if signal is None:
            return
        if signal.name in self._auto_signals:
            messagebox.showinfo(
                "E2E 自动生成",
                f"{signal.name} 是 E2E 的 CRC / counter，发送时自动计算，不能手改。",
                parent=self)
            return
        current = self.values.get(signal.name, 0)
        text = simpledialog.askstring(
            "修改信号值",
            f"{signal.name}\n范围: {signal.range_text or '未定义'}\n"
            f"选项: {signal.choices or '无'}",
            initialvalue=f"{current:g}", parent=self)
        if text is None:
            return
        try:
            value = float(text)
        except ValueError:
            # allow selecting a choice by name
            matched = next((number for number, label in signal.choices.items()
                            if label == text), None)
            if matched is None:
                messagebox.showerror("值格式错误", "请输入数字或选项名称", parent=self)
                return
            value = float(matched)
        if signal.minimum is not None and value < signal.minimum:
            messagebox.showerror("超出范围", f"最小值 {signal.minimum}", parent=self)
            return
        if signal.maximum is not None and value > signal.maximum:
            messagebox.showerror("超出范围", f"最大值 {signal.maximum}", parent=self)
            return
        self.values[signal.name] = value
        self._reload()

    def _apply(self):
        values = dict(self.values)
        data = self.owner.databases.encode_message(self.message, values)
        if data is None:
            messagebox.showerror("编码失败", "当前数据库无法编码这条报文", parent=self)
            return
        if self.on_apply:
            self.on_apply(data)
        self.destroy()
