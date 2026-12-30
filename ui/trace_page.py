#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :trace_page.py
@Description  :Trace 页 —— 仿 CANoe 的核心窗口

两种模式（与 CANoe 一致）：
  固定模式  按 (通道, ID) 聚合，一个报文一行，显示实测周期与计数。
            行数不随时间增长，**高负载下不卡**，是默认模式。
  滚动模式  新帧追加到底部，限制最大行数。看时序细节时用。

信号解码是**惰性**的：只解码当前展开的那些行。全量解码 4000 帧/s 会吃掉
30% CPU，而用户一次最多看见几十行 —— CANoe 自己也是这么做的。
"""
import tkinter as tk
from typing import Dict, Optional, Tuple

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, END, LEFT, RIGHT, X, Y

from BusSpyTool.core.bstp import CHANNEL_NAMES, Chn
from BusSpyTool.core.tracebuf import Aggregate, TraceBuffer
from BusSpyTool.ui import style_menus, ui_px
from BusSpyTool.ui.dialogs import simpledialog

CHN_NAMES = CHANNEL_NAMES

MODE_FIXED = "fixed"
MODE_SCROLL = "scroll"

# 滚动模式最多保留的行数。Treeview 超过一两万行就明显迟钝，
# 这是控件的限制，不是 Python 的。
MAX_SCROLL_ROWS = 5000


class TracePage(tb.Frame):
    """Trace 页。owner 需提供 .buffer / .databases / .decode_frame。"""

    COLUMNS = (
        ("time", "时间", 100),
        ("chn", "通道", 150),
        ("dir", "方向", 60),
        ("id", "ID", 86),
        ("name", "报文名", 180),
        ("node", "节点", 90),
        ("dlc", "长度", 60),
        ("type", "类型", 100),
        ("period", "周期ms Rx/Tx", 96),
        ("count", "计数", 70),
        ("data", "数据", 440),
    )

    def __init__(self, master, owner):
        super().__init__(master, padding=6)
        self.owner = owner
        self.buffer: TraceBuffer = owner.buffer
        self._visible = False       # 主窗口在初始化、切页及工程恢复时同步
        self.buffer.set_pending_enabled(False)
        self.mode = tk.StringVar(value=MODE_FIXED)
        self.autoscroll = tk.BooleanVar(value=True)
        self.filter_var = tk.StringVar()
        self.name_filter_var = tk.StringVar()
        self.dir_filter_var = tk.StringVar(value="ALL")
        self._rows: Dict[Tuple[int, int, bool], str] = {}
        self._scroll_rows = 0
        self._expanded: set = set()
        self._build()

    # ---------- 布局 ----------

    def _build(self):
        bar = tb.Frame(self)
        bar.pack(fill=X, pady=(0, 6))

        tb.Label(bar, text="模式").pack(side=LEFT, padx=(0, 4))
        tb.Radiobutton(bar, text="固定(聚合)", value=MODE_FIXED,
                       variable=self.mode, command=self._on_mode_change,
                       bootstyle="toolbutton").pack(side=LEFT, padx=2)
        tb.Radiobutton(bar, text="滚动", value=MODE_SCROLL,
                       variable=self.mode, command=self._on_mode_change,
                       bootstyle="toolbutton").pack(side=LEFT, padx=2)

        tb.Separator(bar, orient="vertical").pack(side=LEFT, fill=Y, padx=6)
        tb.Checkbutton(bar, text="自动滚动", variable=self.autoscroll,
                       bootstyle="round-toggle").pack(side=LEFT, padx=4)

        tb.Separator(bar, orient="vertical").pack(side=LEFT, fill=Y, padx=6)
        self.export_btn = tb.Button(bar, text="导出…",
                                    bootstyle="secondary-outline",
                                    command=self._post_export_menu)
        self.export_btn.pack(side=LEFT, padx=2)
        self.export_menu = tb.Menu(self, tearoff=0)
        self.export_menu.add_command(label="导出为 CSV…",
                                     command=self.owner._export_csv)
        self.export_menu.add_command(label="导出为 BLF…",
                                     command=self.owner._export_blf)
        self.export_menu.add_command(label="导出为 ASC…",
                                     command=self.owner._export_asc)

        tb.Separator(bar, orient="vertical").pack(side=LEFT, fill=Y, padx=6)
        self.info = tb.Label(bar, text="", bootstyle="secondary")
        self.info.pack(side=RIGHT)

        holder = tb.Frame(self)
        holder.pack(fill=BOTH, expand=True)

        self.tree = tb.Treeview(
            holder, columns=[c[0] for c in self.COLUMNS],
            show="tree headings", bootstyle="info")
        # 第一列（#0）留给展开箭头，宽度给小一点
        self.tree.column("#0", width=ui_px(28, self), stretch=False)
        self.tree.heading("#0", text="")
        for key, title, width in self.COLUMNS:
            self.tree.heading(key, text=title)
            anchor = "w" if key in ("data", "name") else "center"
            self.tree.column(key, width=ui_px(width, self), anchor=anchor,
                             stretch=(key == "data"))

        vsb = tb.Scrollbar(holder, orient="vertical", command=self.tree.yview,
                           bootstyle="round")
        self.tree.configure(yscrollcommand=vsb.set)
        vsb.pack(side=RIGHT, fill=Y)
        self.tree.pack(side=LEFT, fill=BOTH, expand=True)

        self.tree.bind("<<TreeviewOpen>>", self._on_open)
        self.tree.bind("<<TreeviewClose>>", self._on_close)
        self.tree.bind("<Button-1>", self._on_header_click, add="+")
        self.tree.bind("<Button-3>", self._on_channel_context)
        self.tree.bind("<Double-1>", self._on_signal_double, add="+")

        self.tree.tag_configure("tx", foreground="#1f8fff")
        self.tree.tag_configure("err", foreground="#e74c3c")
        self.tree.tag_configure("signal", foreground="#7a8699")

    def _post_export_menu(self):
        """导出格式在菜单里选；每一项各自打开带对应扩展名的保存对话框。"""
        style_menus(self.export_menu, self.owner.style.colors)
        try:
            self.export_menu.tk_popup(
                self.export_btn.winfo_rootx(),
                self.export_btn.winfo_rooty() + self.export_btn.winfo_height())
        finally:
            self.export_menu.grab_release()

    def _on_header_click(self, event):
        if self.tree.identify_region(event.x, event.y) != "heading":
            return
        column = self.tree.identify_column(event.x)
        if column == "#3":  # direction
            menu = tb.Menu(self, tearoff=0)
            for label in ("ALL", "TX", "RX"):
                menu.add_radiobutton(label=label, value=label,
                                     variable=self.dir_filter_var,
                                     command=self.rebuild)
            menu.tk_popup(event.x_root, event.y_root)
            return
        if column == "#4":  # ID
            value = simpledialog.askstring(
                "过滤 ID", "输入十六进制 ID（空=全部）",
                initialvalue=self.filter_var.get(), parent=self)
            if value is not None:
                self.filter_var.set(value.strip())
                self.rebuild()
            return
        if column == "#5":  # message name
            value = simpledialog.askstring(
                "过滤报文名", "输入报文名包含的文本（空=全部）",
                initialvalue=self.name_filter_var.get(), parent=self)
            if value is not None:
                self.name_filter_var.set(value.strip())
                self.rebuild()

    def _on_channel_context(self, event):
        if (self.tree.identify_region(event.x, event.y) != "cell" or
                self.tree.identify_column(event.x) != "#2"):
            return
        iid = self.tree.identify_row(event.y)
        if not iid:
            return
        channel = next((chn for chn, name in CHN_NAMES.items()
                        if name == self.tree.set(iid, "chn")), None)
        if channel is None:
            return
        self.tree.selection_set(iid)
        menu = tb.Menu(self, tearoff=0)
        menu.add_command(label="开启通道",
                         command=lambda: self.owner.set_bus_state(channel, True))
        menu.add_command(label="关闭通道",
                         command=lambda: self.owner.set_bus_state(channel, False))
        menu.add_separator()
        menu.add_command(label="复位 CAN 通道",
                         command=lambda: self.owner.reset_can_channel(channel))
        menu.add_command(label="CAN-FD / TDC 配置…",
                         command=lambda: self.owner.open_channel_config(channel))
        menu.tk_popup(event.x_root, event.y_root)

    def _update_filter_headings(self):
        self.tree.heading("dir", text="方向▾" +
                          (" [" + self.dir_filter_var.get() + "]"
                           if self.dir_filter_var.get() != "ALL" else ""))
        self.tree.heading("id", text="ID▾" +
                          (" *" if self.filter_var.get() else ""))
        self.tree.heading("name", text="报文名▾" +
                          (" *" if self.name_filter_var.get() else ""))

    # ---------- 模式 ----------

    def set_visible(self, visible: bool):
        """隐藏时停收增量；重新显示时从保留历史重建，不回放隐藏期间的队列。"""
        if self._visible == visible:
            return
        self._visible = visible
        self.rebuild()

    def _on_mode_change(self):
        self.rebuild()

    def rebuild(self):
        """按当前模式与过滤条件重建；隐藏页延后到显示时再渲染。"""
        if not self._visible:
            self.buffer.set_pending_enabled(False)
            return
        if self.mode.get() == MODE_SCROLL:
            # 原子分界必须先于渲染；重建期间到来的帧留给下次增量刷新。
            frames = self.buffer.snapshot_for_scroll()
        else:
            self.buffer.set_pending_enabled(False)
            frames = None
        self._update_filter_headings()
        self.tree.delete(*self.tree.get_children())
        self._rows.clear()
        self._expanded.clear()
        self._scroll_rows = 0
        if frames is None:
            for agg in self.buffer.aggregates():
                self._upsert_fixed(agg)
        else:
            # 先过滤再限行，避免最新历史中大量不匹配帧挤掉有效结果。
            matched = []
            for frame in reversed(frames):
                if self._passes_filter(frame, self.owner.lookup_message(frame)):
                    matched.append(frame)
                    if len(matched) == MAX_SCROLL_ROWS:
                        break
            for frame in reversed(matched):
                self._append_scroll(frame)
            if self.autoscroll.get():
                self.tree.yview_moveto(1.0)

    def clear(self):
        self.buffer.clear()
        self.rebuild()

    # ---------- 工程序列化 ----------

    def to_config(self) -> dict:
        return {"mode": self.mode.get(),
                "filter_id": self.filter_var.get(),
                "filter_name": self.name_filter_var.get(),
                "filter_dir": self.dir_filter_var.get(),
                "autoscroll": self.autoscroll.get()}

    def from_config(self, config) -> None:
        if not isinstance(config, dict):
            return
        if config.get("mode") in (MODE_FIXED, MODE_SCROLL):
            self.mode.set(config["mode"])
        self.filter_var.set(config.get("filter_id", "") or "")
        self.name_filter_var.set(config.get("filter_name", "") or "")
        self.dir_filter_var.set(config.get("filter_dir", "ALL") or "ALL")
        self.autoscroll.set(bool(config.get("autoscroll", True)))
        self.rebuild()

    # ---------- 刷新（由主窗口定时调用） ----------

    def refresh(self):
        """每个 UI tick 调一次，仅渲染可见页。"""
        if not self._visible:
            return
        if self.mode.get() == MODE_FIXED:
            for agg in self.buffer.drain_dirty():
                self._upsert_fixed(agg)
        else:
            frames = self.buffer.drain_pending()
            for frame in frames:
                self._append_scroll(frame)
            if frames and self.autoscroll.get():
                self.tree.yview_moveto(1.0)
            self._trim_scroll()

        if self._expanded:
            self._refresh_expanded()

        pending = self.buffer.pending_count()
        text = f"缓冲 {len(self.buffer):,} 帧 / 共收 {self.buffer.total_received:,}"
        if self.buffer.history_overwritten:
            text += f" / 历史覆盖 {self.buffer.history_overwritten:,}"
        if self.buffer.paused_skipped:
            text += f" / 暂停跳过 {self.buffer.paused_skipped:,}"
        if self.buffer.pending_dropped:
            text += f" / 滚动队列溢出 {self.buffer.pending_dropped:,}"
        if pending > 500:
            text += f" / 积压 {pending:,}"
        device = getattr(self.owner, "device", None)
        channels = {agg.chn for agg in self.buffer.aggregates()}
        if device is not None and any(
                ch in device.stats_by_channel and
                not device.stat_is_stale(ch, 5.0) and
                not device.stats_by_channel[ch].clock_valid
                for ch in channels):
            text += " / 时钟无效，周期不可用"
        self.info.configure(text=text)

    # ---------- 固定模式 ----------

    def _passes_filter(self, frame, info=None, aggregate=None) -> bool:
        text = self.filter_var.get().strip()
        if text:
            try:
                wanted = int(text, 16)
            except ValueError:
                wanted = None
            if wanted is not None and frame.can_id != wanted:
                return False
        wanted_name = self.name_filter_var.get().strip().lower()
        if wanted_name:
            haystack = ((info.name if info else "") + " " +
                        frame.id_text()).lower()
            if wanted_name not in haystack:
                return False
        direction = self.dir_filter_var.get()
        tx_count = aggregate.tx_count if aggregate is not None else int(frame.tx)
        rx_count = aggregate.rx_count if aggregate is not None else int(not frame.tx)
        if direction == "TX" and not tx_count:
            return False
        if direction == "RX" and not rx_count:
            return False
        return True

    @staticmethod
    def _frame_type(frame) -> str:
        if frame.err:
            return "ERR"
        if frame.rtr:
            return "RTR"
        if not frame.fd:
            return "CAN"
        flags = ["CAN-FD"]
        if frame.brs:
            flags.append("BRS")
        if frame.esi:
            flags.append("ESI")
        return "/".join(flags)

    def _upsert_fixed(self, agg: Aggregate):
        key = (agg.chn, agg.can_id, agg.ide)
        frame = agg.last
        if frame is None:
            return
        info = self.owner.lookup_message(frame)
        if not self._passes_filter(frame, info, agg):
            return
        values = (
            f"{agg.last_ts_us / 1e6:.4f}",
            CHN_NAMES.get(agg.chn, str(agg.chn)),
            agg.direction,
            frame.id_text(),
            info.name if info else "",
            info.sender_name if info else "",
            str(len(frame.data)),
            self._frame_type(frame),
            agg.period_text,
            str(agg.count),
            frame.data_text(),
        )
        iid = self._rows.get(key)
        if iid is None:
            iid = self.tree.insert("", END, values=values,
                                   tags=self._tags(frame, info))
            self._rows[key] = iid
            if info and info.signals:
                # 占位子节点，让展开箭头出现；真正内容在展开时才填
                self.tree.insert(iid, END,
                                 values=("", "", "", "", "…", "", "", "", "",
                                         "", ""))
        else:
            # 固定模式的关键：只改值，不删不插 —— 这是不卡的原因
            self.tree.item(iid, values=values, tags=self._tags(frame, info))

    # ---------- 滚动模式 ----------

    def _append_scroll(self, frame):
        info = self.owner.lookup_message(frame)
        if not self._passes_filter(frame, info):
            return
        values = (
            f"{frame.ts_us / 1e6:.4f}",
            CHN_NAMES.get(frame.chn, str(frame.chn)),
            frame.direction,
            frame.id_text(),
            info.name if info else "",
            info.sender_name if info else "",
            str(len(frame.data)),
            self._frame_type(frame),
            "", "",
            frame.data_text(),
        )
        self.tree.insert("", END, values=values, tags=self._tags(frame, info))
        self._scroll_rows += 1

    def _trim_scroll(self):
        """超出上限就从头删。Treeview 行数过万会明显迟钝。"""
        if self._scroll_rows <= MAX_SCROLL_ROWS:
            return
        children = self.tree.get_children()
        excess = len(children) - MAX_SCROLL_ROWS
        if excess > 0:
            self.tree.delete(*children[:excess])
            self._scroll_rows -= excess

    # ---------- 信号展开（惰性解码） ----------

    def _on_open(self, _event):
        iid = self.tree.focus()
        if iid:
            self._expanded.add(iid)
            self._fill_signals(iid)

    def _on_close(self, _event):
        iid = self.tree.focus()
        self._expanded.discard(iid)

    def _refresh_expanded(self):
        for iid in list(self._expanded):
            if self.tree.exists(iid):
                self._fill_signals(iid)
            else:
                self._expanded.discard(iid)

    def _on_signal_double(self, event):
        if self.tree.identify_region(event.x, event.y) != "cell":
            return
        if self.tree.identify_column(event.x) != "#11":
            return
        iid = self.tree.identify_row(event.y)
        if "signal" not in (self.tree.item(iid, "tags") or ()):
            return
        parent = self.tree.parent(iid)
        key = next((candidate for candidate, row in self._rows.items()
                    if row == parent), None)
        if key is None:
            return
        agg = next((item for item in self.buffer.aggregates()
                    if (item.chn, item.can_id, item.ide) == key), None)
        if agg is None or agg.last is None:
            return
        frame = agg.last
        info, decoded = self.owner.decode_frame(frame)
        if not info or not decoded:
            return
        name = self.tree.set(iid, "name")
        signal = next((item for item in info.signals if item.name == name),
                      None)
        if signal is None:
            return
        bbox = self.tree.bbox(iid, "#11")
        if not bbox:
            return
        editor = tb.Entry(self.tree)
        editor.place(x=bbox[0], y=bbox[1], width=bbox[2], height=bbox[3])
        current = decoded.get(name)
        editor.insert(0, "" if current is None else f"{current:g}")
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
                info, signal, frame, text)
            if not ok:
                self.bell()
                from BusSpyTool.utils.logger import logger
                logger.warning("信号修改被拒绝：%s", message)

        editor.bind("<Return>", lambda _e: finish(True))
        editor.bind("<Escape>", lambda _e: finish(False))
        editor.bind("<FocusOut>", lambda _e: finish(False))
        return "break"

    def _fill_signals(self, iid):
        """只对展开的行解码 —— 这就是惰性解码的落点。"""
        key = None
        for candidate, row in self._rows.items():
            if row == iid:
                key = candidate
                break
        if key is None:
            return
        chn, can_id, ide = key
        agg = None
        for item in self.buffer.aggregates():
            if (item.chn, item.can_id, item.ide) == key:
                agg = item
                break
        if agg is None or agg.last is None:
            return

        info, decoded = self.owner.decode_frame(agg.last)
        self.tree.delete(*self.tree.get_children(iid))
        if not info or not decoded:
            self.tree.insert(iid, END,
                             values=("", "", "", "", "（无数据库匹配）",
                                     "", "", "", "", "", ""),
                             tags=("signal",))
            return
        units = {s.name: s.unit for s in info.signals}
        for name, value in decoded.items():
            if isinstance(value, float):
                shown = f"{value:g}"
            else:
                shown = str(value)
            unit = units.get(name, "")
            self.tree.insert(
                iid, END,
                values=("", "", "", "", name, "", "", "", "", "",
                        f"{shown} {unit}".strip()),
                tags=("signal",))

    def _tags(self, frame, info=None):
        """节点角色 tag 只设底色，放在方向 / 错误 tag 之后，不覆盖前景色。"""
        tags = []
        if frame.err:
            tags.append("err")
        elif frame.tx:
            tags.append("tx")
        role = self.owner.databases.message_role(info)
        if role:
            tags.append(role)
        return tuple(tags)
