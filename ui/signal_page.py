#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :signal_page.py
@Description  :信号监控页 —— 仿 CANoe 的 Data 窗口 / TSMaster 的信号面板

从已加载的数据库里挑信号加入监视列表，实时显示物理值。

**只解码被监视的那些报文**，不是全量解码 —— 这是性能的关键。
监视 20 个信号就只解 20 个信号所属的那几条报文，和总线上跑了多少帧无关。
"""
import os
import tkinter as tk
from typing import Dict, List, Optional, Tuple

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, BOTTOM, END, LEFT, RIGHT, X, Y

from BusSpyTool.core.bstp import CHANNEL_NAMES
from BusSpyTool.core.database import MessageInfo, SignalInfo
from BusSpyTool.ui import center_on_parent, ui_px
from BusSpyTool.ui.dialogs import messagebox, simpledialog
from BusSpyTool.utils.logger import logger


class WatchItem:
    def __init__(self, message: MessageInfo, signal: SignalInfo,
                 database_path: str = ""):
        self.message = message
        self.signal = signal
        self.database_path = database_path
        self.value = None
        self.raw = None
        self.updates = 0
        self.direction = "-"

    @property
    def key(self) -> Tuple[str, int, Optional[str], int, bool, str]:
        return (self.database_path, self.message.chn, self.message.channel,
                self.message.frame_id, self.message.is_extended,
                self.signal.name)


class SignalPage(tb.Frame):
    COLUMNS = (
        ("chn", "物理通道", 130),
        ("message", "报文", 190),
        ("id", "ID", 80),
        ("dir", "方向", 50),
        ("signal", "信号", 220),
        ("value", "值", 120),
        ("unit", "单位", 70),
        ("range", "范围", 140),
        ("updates", "更新次数", 80),
        ("e2e", "E2E", 90),
        ("node", "节点", 90),
    )

    def __init__(self, master, owner):
        super().__init__(master, padding=6)
        self.owner = owner
        self.items: Dict[str, WatchItem] = {}
        self.channel_var = tk.StringVar(value="ALL")
        self.capabilities = None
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
        self.rx_button = tb.Button(
            bar, text="选择所有通道 RX 信号…",
            bootstyle="info-outline", command=self._pick_channel_rx)
        self.rx_button.pack(side=LEFT, padx=2)
        tb.Separator(bar, orient="vertical").pack(
            side=LEFT, fill=Y, padx=6)
        tb.Button(bar, text="删除选中", bootstyle="danger-outline",
                  command=self._remove_selected).pack(side=LEFT, padx=2)
        tb.Button(bar, text="清空监视", bootstyle="warning-outline",
                  command=self.clear).pack(side=LEFT, padx=2)
        self.hint = tb.Label(
            bar, bootstyle="secondary",
            text="绿色改值立即发送；黄色改值 Override，下一真实帧恢复")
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
        self.tree.bind("<Double-1>", self._on_value_double)

    def _on_value_double(self, event):
        if self.tree.identify_region(event.x, event.y) != "cell":
            return
        if self.tree.identify_column(event.x) != "#6":
            return
        iid = self.tree.identify_row(event.y)
        item = self.items.get(iid)
        if item is None:
            return
        frame = None
        for agg in self.owner.buffer.aggregates():
            if (agg.chn, agg.can_id, agg.ide) == (
                    item.message.chn, item.message.frame_id,
                    item.message.is_extended) and agg.last is not None:
                frame = agg.last
                break
        if frame is None:
            self.bell()
            logger.warning("没有收到过 %s，无法注入信号", item.message.name)
            return
        bbox = self.tree.bbox(iid, "#6")
        if not bbox:
            return
        editor = tb.Entry(self.tree)
        editor.place(x=bbox[0], y=bbox[1], width=bbox[2], height=bbox[3])
        editor.insert(0, "" if item.value is None else f"{item.value:g}")
        editor.select_range(0, END)
        editor.focus_set()
        done = {"value": False}

        def finish(commit):
            if done["value"]:
                return
            done["value"] = True
            text = editor.get()
            editor.destroy()
            if not commit:
                return
            ok, message = self.owner.apply_signal_edit(
                item.message, item.signal, frame, text)
            if not ok:
                self.bell()
                logger.warning("信号修改被拒绝：%s", message)

        editor.bind("<Return>", lambda _e: finish(True))
        editor.bind("<Escape>", lambda _e: finish(False))
        editor.bind("<FocusOut>", lambda _e: finish(False))
        return "break"

    def _on_header_click(self, event):
        if self.tree.identify_region(event.x, event.y) != "heading":
            return
        column = self.tree.identify_column(event.x)
        if column == "#4":  # direction
            menu = tb.Menu(self, tearoff=0)
            for label in ("ALL", "TX", "RX"):
                menu.add_radiobutton(label=label, value=label,
                                     variable=self.dir_filter_var,
                                     command=self._apply_filter)
            menu.tk_popup(event.x_root, event.y_root)
            return
        if column in ("#2", "#3"):
            value = simpledialog.askstring(
                "过滤报文/ID", "输入报文名或 ID 包含的文本（空=全部）",
                initialvalue=self.msg_filter_var.get(), parent=self)
            if value is not None:
                self.msg_filter_var.set(value.strip())
                self._apply_filter()
            return
        if column == "#5":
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
            if not any(candidate is message
                       for candidate in database._messages.values()):
                continue
            return "TX" if database.message_is_tx(message) else "RX"
        return "-"

    def _role_tags(self, message):
        role = self.owner.databases.message_role(message)
        return (role,) if role else ()

    def refresh_roles(self):
        """节点角色变化后刷新节点列与行底色。"""
        for iid, item in self.items.items():
            if not self.tree.exists(iid):
                continue
            self.tree.set(iid, "node", item.message.sender_name)
            self.tree.item(iid, tags=self._role_tags(item.message))

    def _sync_channel(self):
        network_dbs = [db for db in self.owner.databases.databases
                       if db.network]
        if network_dbs:
            database = network_dbs[0]
            nodes = sorted(database.simulated_nodes)
            monitored = sorted(database.monitored_nodes)
            self.node_label.configure(
                text=(f"模拟: {', '.join(nodes) or '-'} | "
                      f"监视: {', '.join(monitored) or '-'}"))
        else:
            self.node_label.configure(text="模拟节点: raw / 无 ARXML")
        channels = ["ALL"] + self.owner.mapped_arxml_channels()
        if list(self.channel_box["values"]) != channels:
            self.channel_box.configure(values=channels)
        if self.channel_var.get() not in channels:
            self.channel_var.set("ALL")
        self.rx_button.configure(
            text=("选择所有通道 RX 信号…" if self.channel_var.get() == "ALL"
                  else f"选择 {self.channel_var.get()} RX 信号…"))

    def _selected_channel(self) -> Optional[str]:
        channel = self.channel_var.get()
        return None if channel in ("", "ALL") else channel

    def _channel_matches(self, message: MessageInfo) -> bool:
        channel = self._selected_channel()
        return channel is None or message.channel == channel

    def _select_channel(self):
        channel = self._selected_channel()
        if channel is not None and channel != self.owner.current_arxml_channel():
            self.owner.set_arxml_channel(channel)
        self._apply_filter()

    def apply_capabilities(self, capabilities) -> None:
        """Only offer signals from present endpoints; keep existing rows."""
        self.capabilities = capabilities
        if self.owner is not None and hasattr(self.owner, "databases"):
            self.refresh()

    def _endpoint_present(self, chn: int) -> bool:
        caps = getattr(self, "capabilities", None)
        return caps is None or caps.is_present(chn)

    def _current_rx_messages(self) -> List[MessageInfo]:
        channel = self._selected_channel()
        if channel is None and not self.owner.mapped_arxml_channels():
            return []
        messages = []
        for database in self.owner.databases.databases:
            if not database.network:
                continue
            for info in database.messages:
                if not self._channel_matches(info):
                    continue
                if database.endpoint_for_channel(info.channel) is None:
                    continue
                if (database.message_is_rx(info) and info.signals and
                        self._endpoint_present(info.chn)):
                    messages.append(info)
        return messages

    def _pick_channel_rx(self):
        channel = self._selected_channel()
        if channel is None and not self.owner.mapped_arxml_channels():
            messagebox.showinfo(
                "没有已映射的 ARXML 通道",
                "请先加载 ARXML 并在「数据库 -> 通道映射…」里把通道映射到端点。")
            return
        messages = self._current_rx_messages()
        if not messages:
            messagebox.showinfo(
                "没有 RX 信号",
                (f"ARXML 通道 {channel} 没有当前模拟节点接收的信号。"
                 if channel is not None else
                 "所有已映射的 ARXML 通道都没有当前模拟节点接收的信号。"))
            return
        SignalPickDialog(self, messages, self._add_items)

    def _add_dialog(self):
        messages = []
        for database in self.owner.databases.databases:
            for info in database.messages:
                if (database.network
                        and database.endpoint_for_channel(info.channel) is None):
                    continue
                if (self._endpoint_present(info.chn)
                        and self._channel_matches(info)):
                    messages.append(info)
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
            if not self._channel_matches(message):
                continue
            if wanted_msg and (wanted_msg not in message.name.lower() and
                               wanted_msg not in message.id_text().lower()):
                continue
            if wanted_sig and wanted_sig not in item.signal.name.lower():
                continue
            if wanted_dir != "ALL" and item.direction != wanted_dir:
                continue
            self.tree.reattach(iid, "", END)

    def add_pairs(self, picks) -> int:
        before = len(self.items)
        self._add_items(list(picks), mark_dirty=True)
        return len(self.items) - before

    def _add_items(self, picks: List[Tuple[MessageInfo, SignalInfo]],
                   mark_dirty: bool = True):
        added = False
        for message, signal in picks:
            database = self.owner.databases.database_for_message(message)
            database_path = (os.path.normcase(os.path.abspath(database.path))
                             if database else "")
            item = WatchItem(message, signal, database_path)
            if any(existing.key == item.key for existing in self.items.values()):
                continue
            direction = self._direction_for(message)
            iid = self.tree.insert("", END, values=(
                CHANNEL_NAMES.get(message.chn, str(message.chn)),
                message.name, message.id_text(), direction, signal.name,
                "-", signal.unit, signal.range_text, "0", "-",
                message.sender_name),
                tags=self._role_tags(message))
            item.direction = direction
            self.items[iid] = item
            added = True
        self._apply_filter()
        if added and mark_dirty:
            self.owner.mark_project_dirty()

    def _remove_selected(self):
        selected = self.tree.selection()
        for iid in selected:
            self.tree.delete(iid)
            self.items.pop(iid, None)
        if selected:
            self.owner.mark_project_dirty()

    def clear(self, mark_dirty: bool = True):
        had_items = bool(self.items)
        self.tree.delete(*self.tree.get_children())
        self.items.clear()
        self._apply_filter()
        if had_items and mark_dirty:
            self.owner.mark_project_dirty()

    # ---------- 工程序列化 ----------

    def to_config(self) -> list:
        entries = []
        for item in self.items.values():
            entries.append({
                "message": item.message.name,
                "signal": item.signal.name,
                "database": item.database_path,
                "channel": item.message.channel,
                "chn": item.message.chn,
                "frame_id": item.message.frame_id,
                "is_extended": item.message.is_extended,
            })
        return entries

    def from_config(self, items) -> None:
        self.clear(mark_dirty=False)
        picks = []
        for entry in items or []:
            candidates = [
                message
                for database in self.owner.databases.databases
                for message in database.messages
                if message.name == entry.get("message")
                and (not entry.get("database")
                     or os.path.normcase(os.path.abspath(database.path))
                     == os.path.normcase(os.path.abspath(
                         entry.get("database"))))
                and (entry.get("channel") is None
                     or message.channel == entry.get("channel"))
                and (entry.get("channel") is not None
                     or entry.get("chn") is None
                     or message.chn == entry.get("chn"))
                and (entry.get("frame_id") is None
                     or message.frame_id == entry.get("frame_id"))
                and (entry.get("is_extended") is None
                     or message.is_extended == entry.get("is_extended"))
            ]
            if len(candidates) > 1:
                logger.warning(
                    "工程监视项匹配到多个数据库定义，需重新选择后保存：%s / %s",
                    entry.get("message"), entry.get("signal"))
                continue
            message = candidates[0] if candidates else None
            if message is None:
                logger.warning(
                    "工程监视项未找到报文定义，已跳过：%s / %s",
                    entry.get("message"), entry.get("signal"))
                continue
            signal = next((s for s in message.signals
                           if s.name == entry.get("signal")), None)
            if signal is not None:
                picks.append((message, signal))
            else:
                logger.warning(
                    "工程监视项未找到信号定义，已跳过：%s / %s",
                    entry.get("message"), entry.get("signal"))
        if picks:
            self._add_items(picks, mark_dirty=False)

    # ---------- 刷新 ----------

    def refresh(self):
        self._sync_channel()
        self.refresh_roles()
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
                self.tree.set(
                    iid, "chn",
                    CHANNEL_NAMES.get(item.message.chn,
                                      str(item.message.chn)))
                self.tree.set(iid, "dir", direction)
        if direction_changed and self.dir_filter_var.get() != "ALL":
            self._apply_filter()
        # 先按报文分组，一条报文只解码一次，供其所有被监视信号共享
        wanted: Dict[Tuple[int, Optional[str], int, bool], List[str]] = {}
        for iid, item in self.items.items():
            key = (item.message.chn, item.message.channel,
                   item.message.frame_id, item.message.is_extended)
            wanted.setdefault(key, []).append(iid)

        decoded_cache: Dict[Tuple[int, int, bytes], Optional[dict]] = {}
        frame_cache: Dict[Tuple[int, Optional[str], int, bool], object] = {}
        latest_frames = {
            (agg.chn, agg.can_id, agg.ide): agg.last
            for agg in self.owner.buffer.aggregates()
            if agg.last is not None
        }
        for key in wanted:
            frame_cache[key] = latest_frames.get((key[0], key[2], key[3]))

        e2e_cache: Dict[int, str] = {}
        for key, iids in wanted.items():
            for iid in iids:
                item = self.items.get(iid)
                if item is None or not self.tree.exists(iid):
                    continue
                frame = frame_cache.get(key)
                if frame is None:
                    continue
                decode_key = (id(item.message), frame.ts_us, frame.data)
                if decode_key not in decoded_cache:
                    decoded_cache[decode_key] = self.owner.decode_message(
                        item.message, frame)
                decoded = decoded_cache[decode_key]
                if not decoded:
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
                config = self.owner.databases.e2e_config_for_message(
                    item.message)
                if config is not None and frame is not None:
                    cache_key = id(item.message)
                    status = e2e_cache.get(cache_key)
                    if status is None:
                        results = config.check(frame.data)
                        status = "OK" if all(r[1] for r in results) else "FAIL"
                        e2e_cache[cache_key] = status
                    profiles = sorted({group.profile
                                       for group in config.groups})
                    self.tree.set(iid, "e2e",
                                  f"{'/'.join(profiles)} {status}")


class SignalPickDialog(tb.Toplevel):
    """两级选择：先挑报文，再勾信号。"""

    def __init__(self, master, messages: List[MessageInfo], on_pick):
        super().__init__(master)
        self.title("添加监视信号")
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
        self._last_list = None
        for sequence in ("<Control-a>", "<Control-A>",
                         "<Control-Key-a>", "<Control-Key-A>"):
            # 控件级绑定先于 Entry 的类绑定执行，返回 "break" 就能让搜索框里的
            # Ctrl+A 全选列表而不是选中文本。
            entry.bind(sequence, self._select_all)

        # 按钮先于列表 pack：窗口比内容矮时先保住按钮，挤压留给列表。
        tb.Button(self, text="添加", bootstyle="primary",
                  command=self._confirm).pack(side=BOTTOM, pady=10)

        panes = tb.Frame(self, padding=(8, 0))
        panes.pack(fill=BOTH, expand=True)

        left = tb.Labelframe(panes, text="报文", padding=4)
        left.pack(side=LEFT, fill=BOTH, expand=True, padx=(0, 4))
        self.msg_list = tk.Listbox(left, exportselection=False,
                                   selectmode="extended")
        self.msg_list.pack(fill=BOTH, expand=True)
        self.msg_list.bind("<<ListboxSelect>>", lambda _e: self._reload_signals())
        self._bind_select_all(self.msg_list)

        right = tb.Labelframe(panes, text="信号（可多选）", padding=4)
        right.pack(side=LEFT, fill=BOTH, expand=True, padx=(4, 0))
        self.sig_list = tk.Listbox(right, selectmode="extended", exportselection=False)
        self.sig_list.pack(fill=BOTH, expand=True)
        self._bind_select_all(self.sig_list)
        self._sig_pairs = []

        self._reload_messages()
        center_on_parent(self, master, width=ui_px(760, self),
                         height=ui_px(480, self))
        self.transient(master)
        self.grab_set()

    def _bind_select_all(self, widget):
        widget.bind("<FocusIn>", self._remember_list, add="+")
        for sequence in ("<Control-a>", "<Control-A>",
                         "<Control-Key-a>", "<Control-Key-A>"):
            widget.bind(sequence, self._select_all)

    def _remember_list(self, event):
        self._last_list = event.widget

    def _select_all(self, event):
        """全选最近一次用过的列表；焦点在搜索框时也走列表。"""
        target = event.widget
        if target is not self.msg_list and target is not self.sig_list:
            target = self._last_list or self.msg_list
        target.selection_set(0, END)
        if target is self.msg_list:
            # 程序化选中不会触发 <<ListboxSelect>>，信号列表要自己刷新。
            self._reload_signals()
        return "break"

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
        self._sig_pairs = []
        if not selection:
            return
        multi = len(selection) > 1
        for index in selection:
            if index >= len(self._shown):
                continue
            message = self._shown[index]
            for signal in message.signals:
                unit = f"  [{signal.unit}]" if signal.unit else ""
                label = (f"{message.name} / {signal.name}{unit}" if multi
                         else f"{signal.name}{unit}")
                self.sig_list.insert(END, label)
                self._sig_pairs.append((message, signal))

    def _confirm(self):
        picks = [self._sig_pairs[i] for i in self.sig_list.curselection()
                 if i < len(self._sig_pairs)]
        if picks:
            self.on_pick(picks)
        self.destroy()
