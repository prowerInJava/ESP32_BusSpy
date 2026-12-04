#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :signal_page.py
@Description  :信号监控页 —— 仿 CANoe 的 Data 窗口 / TSMaster 的信号面板

从已加载的数据库里挑信号加入监视列表，实时显示物理值。

**只解码被监视的那些报文**，不是全量解码 —— 这是性能的关键。
监视 20 个信号就只解 20 个信号所属的那几条报文，和总线上跑了多少帧无关。
"""
import tkinter as tk
from typing import Dict, List, Optional, Tuple

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, END, LEFT, RIGHT, X, Y

from BusSpyTool.core.database import MessageInfo, SignalInfo
from BusSpyTool.ui import ui_px
from BusSpyTool.ui.dialogs import messagebox, simpledialog


class WatchItem:
    def __init__(self, message: MessageInfo, signal: SignalInfo):
        self.message = message
        self.signal = signal
        self.value = None
        self.raw = None
        self.updates = 0
        self.direction = "-"

    @property
    def key(self) -> Tuple[Optional[str], int, bool, str]:
        return (self.message.channel, self.message.frame_id,
                self.message.is_extended, self.signal.name)


class SignalPage(tb.Frame):
    COLUMNS = (
        ("message", "报文", 190),
        ("id", "ID", 80),
        ("dir", "方向", 50),
        ("signal", "信号", 220),
        ("value", "值", 120),
        ("unit", "单位", 70),
        ("range", "范围", 140),
        ("updates", "更新次数", 80),
        ("e2e", "E2E", 90),
    )

    def __init__(self, master, owner):
        super().__init__(master, padding=6)
        self.owner = owner
        self.items: Dict[str, WatchItem] = {}
        self.channel_var = tk.StringVar()
        self._auto_loaded_channel = None
        self._filter_job = None
        self.msg_filter_var = tk.StringVar()
        self.sig_filter_var = tk.StringVar()
        self.dir_filter_var = tk.StringVar(value="ALL")
        self._build()

    def _build(self):
        bar = tb.Frame(self)
        bar.pack(fill=X, pady=(0, 6))
        tb.Label(bar, text="ARXML 通道").pack(side=LEFT)
        self.channel_box = tb.Combobox(
            bar, textvariable=self.channel_var, width=24, state="readonly")
        self.channel_box.pack(side=LEFT, padx=(4, 8))
        self.channel_box.bind("<<ComboboxSelected>>",
                              lambda _e: self._select_channel())
        tb.Button(bar, text="添加信号…", bootstyle="primary",
                  command=self._add_dialog).pack(side=LEFT, padx=2)
        tb.Button(bar, text="加载当前通道全部信号", bootstyle="info-outline",
                  command=self._load_channel_rx).pack(side=LEFT, padx=2)
        tb.Button(bar, text="删除选中", bootstyle="danger-outline",
                  command=self._remove_selected).pack(side=LEFT, padx=2)
        tb.Button(bar, text="全部清空", bootstyle="warning-outline",
                  command=self.clear).pack(side=LEFT, padx=2)
        self.hint = tb.Label(bar, bootstyle="secondary",
                             text="只解码被监视的报文，与总线帧率无关")
        self.hint.pack(side=RIGHT)
        self.node_label = tb.Label(bar, text="模拟节点: -",
                                   bootstyle="secondary")
        self.node_label.pack(side=RIGHT, padx=10)

        holder = tb.Frame(self)
        holder.pack(fill=BOTH, expand=True)
        self.tree = tb.Treeview(holder, columns=[c[0] for c in self.COLUMNS],
                                show="headings", bootstyle="info")
        for key, title, width in self.COLUMNS:
            self.tree.heading(key, text=title)
            self.tree.column(key, width=ui_px(width, self),
                             anchor="w" if key in ("message", "signal") else "center")
        vsb = tb.Scrollbar(holder, orient="vertical", command=self.tree.yview,
                           bootstyle="round")
        self.tree.configure(yscrollcommand=vsb.set)
        vsb.pack(side=RIGHT, fill=Y)
        self.tree.pack(side=LEFT, fill=BOTH, expand=True)
        self.tree.bind("<Button-1>", self._on_header_click, add="+")

    def _on_header_click(self, event):
        if self.tree.identify_region(event.x, event.y) != "heading":
            return
        column = self.tree.identify_column(event.x)
        if column == "#3":  # direction
            menu = tk.Menu(self, tearoff=0)
            for label in ("ALL", "TX", "RX"):
                menu.add_radiobutton(label=label, value=label,
                                     variable=self.dir_filter_var,
                                     command=self._apply_filter)
            menu.tk_popup(event.x_root, event.y_root)
            return
        if column in ("#1", "#2"):
            value = simpledialog.askstring(
                "过滤报文/ID", "输入报文名或 ID 包含的文本（空=全部）",
                initialvalue=self.msg_filter_var.get(), parent=self)
            if value is not None:
                self.msg_filter_var.set(value.strip())
                self._apply_filter()
            return
        if column == "#4":
            value = simpledialog.askstring(
                "过滤信号", "输入信号名包含的文本（空=全部）",
                initialvalue=self.sig_filter_var.get(), parent=self)
            if value is not None:
                self.sig_filter_var.set(value.strip())
                self._apply_filter()

    def _update_filter_headings(self):
        self.tree.heading("dir", text="方向▾" +
                          (" [" + self.dir_filter_var.get() + "]"
                           if self.dir_filter_var.get() != "ALL" else ""))
        self.tree.heading("message", text="报文▾" +
                          (" *" if self.msg_filter_var.get() else ""))
        self.tree.heading("id", text="ID▾" +
                          (" *" if self.msg_filter_var.get() else ""))
        self.tree.heading("signal", text="信号▾" +
                          (" *" if self.sig_filter_var.get() else ""))

    # ---------- 列表 ----------

    def _direction_for(self, message):
        for database in self.owner.databases.databases:
            if message.name not in database._by_name:
                continue
            # DBC 也按被模拟节点判断方向；没选节点时全部按 TX（可发送）。
            return "TX" if database.message_is_tx(message) else "RX"
        return "-"

    def _sync_channel(self):
        network_dbs = [db for db in self.owner.databases.databases
                       if db.network]
        if network_dbs:
            nodes = sorted(network_dbs[0].simulated_nodes)
            self.node_label.configure(
                text=f"模拟节点: {', '.join(nodes) if nodes else '-'}")
        else:
            self.node_label.configure(text="模拟节点: raw / 无 ARXML")
        channels = self.owner.arxml_channels()
        if list(self.channel_box["values"]) != channels:
            self.channel_box.configure(values=channels)
        current = self.owner.current_arxml_channel() or ""
        if self.channel_var.get() != current:
            self.channel_var.set(current)

    def _select_channel(self):
        channel = self.channel_var.get()
        if channel and channel != self.owner.current_arxml_channel():
            self.owner.set_arxml_channel(channel)
        self._auto_loaded_channel = None
        self.clear()
        self._load_channel_rx()

    def _load_channel_rx(self, quiet: bool = False):
        messages = []
        for database in self.owner.databases.databases:
            for info in database.messages:
                if info.signals:
                    messages.append(info)
        if not messages:
            if not quiet:
                messagebox.showinfo("没有信号",
                                    "当前通道没有可监视的 RX 报文信号")
            return
        picks = [(info, signal) for info in messages for signal in info.signals]
        self._add_items(picks)
        self.owner.mark_project_dirty()

    def _add_dialog(self):
        messages = self.owner.databases.all_messages()
        if not messages:
            messagebox.showinfo("没有数据库",
                                "请先通过「数据库 -> 加载 DBC/ARXML」载入数据库")
            return
        SignalPickDialog(self, messages, self._add_items)

    def _schedule_filter(self):
        if self._filter_job is not None:
            try:
                self.after_cancel(self._filter_job)
            except tk.TclError:
                pass
        self._filter_job = self.after(150, self._apply_filter)

    def _clear_filters(self):
        self.msg_filter_var.set("")
        self.sig_filter_var.set("")
        self.dir_filter_var.set("ALL")
        self._apply_filter()

    def _apply_filter(self):
        self._filter_job = None
        self._update_filter_headings()
        wanted_msg = self.msg_filter_var.get().strip().lower()
        wanted_sig = self.sig_filter_var.get().strip().lower()
        wanted_dir = self.dir_filter_var.get()
        for iid in list(self.tree.get_children()):
            self.tree.detach(iid)
        for iid, item in self.items.items():
            if not self.tree.exists(iid):
                continue
            message = item.message
            if wanted_msg and (wanted_msg not in message.name.lower() and
                               wanted_msg not in message.id_text().lower()):
                continue
            if wanted_sig and wanted_sig not in item.signal.name.lower():
                continue
            if wanted_dir != "ALL" and item.direction != wanted_dir:
                continue
            self.tree.reattach(iid, "", END)

    def _add_items(self, picks: List[Tuple[MessageInfo, SignalInfo]]):
        for message, signal in picks:
            item = WatchItem(message, signal)
            if any(existing.key == item.key for existing in self.items.values()):
                continue
            direction = self._direction_for(message)
            iid = self.tree.insert("", END, values=(
                message.name, message.id_text(), direction, signal.name,
                "-", signal.unit, signal.range_text, "0", "-"))
            item.direction = direction
            self.items[iid] = item
        self._apply_filter()

    def _remove_selected(self):
        for iid in self.tree.selection():
            self.tree.delete(iid)
            self.items.pop(iid, None)

    def clear(self):
        self.tree.delete(*self.tree.get_children())
        self.items.clear()
        self._apply_filter()

    # ---------- 工程序列化 ----------

    def to_config(self) -> list:
        return [{"message": item.message.name, "signal": item.signal.name}
                for item in self.items.values()]

    def from_config(self, items) -> None:
        self.clear()
        by_name = {m.name: m for m in self.owner.databases.all_messages()}
        picks = []
        for entry in items or []:
            message = by_name.get(entry.get("message"))
            if message is None:
                continue
            signal = next((s for s in message.signals
                           if s.name == entry.get("signal")), None)
            if signal is not None:
                picks.append((message, signal))
        if picks:
            self._add_items(picks)

    # ---------- 刷新 ----------

    def refresh(self):
        self._sync_channel()
        current = self.owner.current_arxml_channel()
        if current and not self.items and self._auto_loaded_channel != current:
            self._auto_loaded_channel = current
            self._load_channel_rx(quiet=True)
        if not self.items:
            return
        # 模拟节点变化后，方向列要跟着更新（DBC 也支持按节点判断 TX/RX）
        direction_changed = False
        for iid, item in self.items.items():
            direction = self._direction_for(item.message)
            if direction != item.direction:
                item.direction = direction
                direction_changed = True
                if self.tree.exists(iid):
                    self.tree.set(iid, "dir", direction)
        if direction_changed and self.dir_filter_var.get() != "ALL":
            self._apply_filter()
        # 先按报文分组，一条报文只解码一次，供其所有被监视信号共享
        wanted: Dict[Tuple[int, bool], List[str]] = {}
        for iid, item in self.items.items():
            key = (item.message.frame_id, item.message.is_extended)
            wanted.setdefault(key, []).append(iid)

        decoded_cache: Dict[Tuple[int, bool], Optional[dict]] = {}
        last_cache: Dict[Tuple[int, bool], object] = {}
        e2e_cache: Dict[Tuple[str, int, bool], str] = {}
        for agg in self.owner.buffer.aggregates():
            key = (agg.can_id, agg.ide)
            if key not in wanted or agg.last is None:
                continue
            last_cache[key] = agg.last
            if key not in decoded_cache:
                _info, decoded = self.owner.decode_frame(agg.last)
                decoded_cache[key] = decoded

        for key, iids in wanted.items():
            decoded = decoded_cache.get(key)
            if not decoded:
                continue
            for iid in iids:
                item = self.items.get(iid)
                if item is None or not self.tree.exists(iid):
                    continue
                value = decoded.get(item.signal.name)
                if value is None:
                    continue
                item.updates += 1
                item.value = value
                shown = f"{value:g}" if isinstance(value, float) else str(value)
                choice = item.signal.choices.get(
                    int(value) if isinstance(value, (int, float)) else None)
                if choice:
                    shown = f"{shown} ({choice})"
                self.tree.set(iid, "value", shown)
                self.tree.set(iid, "updates", str(item.updates))
                config = self.owner.e2e_configs.get(item.message.name)
                frame = last_cache.get((item.message.frame_id,
                                        item.message.is_extended))
                if config is not None and frame is not None:
                    cache_key = (item.message.name, item.message.frame_id,
                                 item.message.is_extended)
                    status = e2e_cache.get(cache_key)
                    if status is None:
                        results = config.check(frame.data)
                        status = "OK" if all(r[1] for r in results) else "FAIL"
                        e2e_cache[cache_key] = status
                    self.tree.set(iid, "e2e", status)


class SignalPickDialog(tb.Toplevel):
    """两级选择：先挑报文，再勾信号。"""

    def __init__(self, master, messages: List[MessageInfo], on_pick):
        super().__init__(master)
        self.title("添加监视信号")
        self.geometry("760x480")
        self.messages = messages
        self.on_pick = on_pick
        self._current: Optional[MessageInfo] = None

        top = tb.Frame(self, padding=8)
        top.pack(fill=X)
        tb.Label(top, text="搜索报文").pack(side=LEFT)
        self.filter_var = tk.StringVar()
        entry = tb.Entry(top, textvariable=self.filter_var)
        entry.pack(side=LEFT, fill=X, expand=True, padx=6)
        entry.bind("<KeyRelease>", lambda _e: self._reload_messages())

        panes = tb.Frame(self, padding=(8, 0))
        panes.pack(fill=BOTH, expand=True)

        left = tb.Labelframe(panes, text="报文", padding=4)
        left.pack(side=LEFT, fill=BOTH, expand=True, padx=(0, 4))
        self.msg_list = tk.Listbox(left, exportselection=False)
        self.msg_list.pack(fill=BOTH, expand=True)
        self.msg_list.bind("<<ListboxSelect>>", lambda _e: self._reload_signals())

        right = tb.Labelframe(panes, text="信号（可多选）", padding=4)
        right.pack(side=LEFT, fill=BOTH, expand=True, padx=(4, 0))
        self.sig_list = tk.Listbox(right, selectmode="extended", exportselection=False)
        self.sig_list.pack(fill=BOTH, expand=True)

        tb.Button(self, text="添加", bootstyle="primary",
                  command=self._confirm).pack(pady=10)

        self._reload_messages()
        self.transient(master)
        self.grab_set()

    def _reload_messages(self):
        text = self.filter_var.get().lower()
        self.msg_list.delete(0, END)
        self._shown = []
        for info in self.messages:
            if text and text not in info.name.lower() and text not in info.id_text().lower():
                continue
            self.msg_list.insert(END, f"{info.id_text()}  {info.name}")
            self._shown.append(info)
            if len(self._shown) >= 2000:
                break

    def _reload_signals(self):
        selection = self.msg_list.curselection()
        self.sig_list.delete(0, END)
        if not selection:
            self._current = None
            return
        self._current = self._shown[selection[0]]
        for signal in self._current.signals:
            unit = f"  [{signal.unit}]" if signal.unit else ""
            self.sig_list.insert(END, f"{signal.name}{unit}")

    def _confirm(self):
        if self._current is None:
            return
        picks = [(self._current, self._current.signals[i])
                 for i in self.sig_list.curselection()]
        if picks:
            self.on_pick(picks)
        self.destroy()
