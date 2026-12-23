#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :replay_panel.py
@Description  :回放控制条 —— 导入 ASC / BLF 后出现

回放只往 Trace 缓冲和帧监听里喂帧（MainWindow.feed_frames），不创建 Device，
所以回放期间不会向总线发送或接收任何报文；开始回放时主窗口先断开设备并禁用
「连接」，回放结束再放开。
"""
import os
import tkinter as tk
from tkinter import filedialog
from typing import Dict, List, Optional

import ttkbootstrap as tb
from ttkbootstrap.constants import LEFT, RIGHT, X

from BusSpyTool import paths
from BusSpyTool.core.bstp import CHANNEL_NAMES
from BusSpyTool.core.logfile import (LogFile, LogFileError, ReplayPlayer,
                                     read_log)
from BusSpyTool.ui import center_on_parent
from BusSpyTool.ui.dialogs import messagebox
from BusSpyTool.utils.logger import logger

SPEEDS = (("0.25x", 0.25), ("0.5x", 0.5), ("1x", 1.0), ("2x", 2.0),
          ("4x", 4.0), ("最快", 0.0))


class ReplayChannelDialog(tb.Toplevel):
    """文件通道 → 硬件端点。默认按「通道号 - 1」对应，可逐条改。"""

    def __init__(self, master, counts: Dict[int, int], endpoints: List[int]):
        super().__init__(master)
        self.title("回放通道映射")
        self.transient(master)
        self.resizable(False, False)
        self.result: Optional[Dict[int, int]] = None
        self._vars: Dict[int, tk.StringVar] = {}
        self._hints: Dict[int, tb.Label] = {}

        body = tb.Frame(self, padding=12)
        body.pack(fill=X)
        tb.Label(body, text="端点决定用哪个数据库通道解码；留空或填错按默认对应。",
                 bootstyle="secondary").pack(anchor="w", pady=(0, 8))
        values = [str(endpoint) for endpoint in endpoints]
        for number in sorted(counts):
            row = tb.Frame(body)
            row.pack(fill=X, pady=2)
            tb.Label(row, text=f"通道 {number}（{counts[number]:,} 帧）",
                     width=24).pack(side=LEFT)
            var = tk.StringVar(value=str(number - 1))
            self._vars[number] = var
            box = tb.Combobox(row, textvariable=var, values=values, width=10)
            box.pack(side=LEFT, padx=6)
            hint = tb.Label(row, text="", bootstyle="secondary")
            hint.pack(side=LEFT)
            self._hints[number] = hint
            var.trace_add("write", lambda *_args, n=number: self._update_hint(n))
            self._update_hint(number)

        bar = tb.Frame(body)
        bar.pack(fill=X, pady=(12, 0))
        tb.Button(bar, text="取消", bootstyle="secondary-outline",
                  command=self._cancel).pack(side=RIGHT, padx=4)
        tb.Button(bar, text="开始回放", bootstyle="primary",
                  command=self._confirm).pack(side=RIGHT)
        center_on_parent(self, master)
        self.grab_set()

    def _update_hint(self, number: int):
        try:
            endpoint = int(self._vars[number].get())
        except (TypeError, ValueError):
            self._hints[number].configure(text="")
            return
        self._hints[number].configure(
            text=CHANNEL_NAMES.get(endpoint, f"端点 {endpoint}"))

    def _cancel(self):
        self.result = None
        self.destroy()

    def _confirm(self):
        mapping = {}
        for number, var in self._vars.items():
            try:
                mapping[number] = int(var.get())
            except (TypeError, ValueError):
                mapping[number] = number - 1
        self.result = mapping
        self.destroy()


class ReplayPanel(tb.Frame):
    """回放控制条。没导入文件时不占位置。"""

    def __init__(self, master, owner):
        super().__init__(master, padding=(8, 4))
        self.owner = owner
        self.player: Optional[ReplayPlayer] = None
        self.log: Optional[LogFile] = None
        self._updating = False
        self._dragging = False
        self._pending_index = 0
        self._build()

    def _build(self):
        self.title_label = tb.Label(self, text="回放", bootstyle="info")
        self.title_label.pack(side=LEFT, padx=(0, 8))
        tb.Button(self, text="跳到开头", bootstyle="secondary-outline",
                  command=self._to_start).pack(side=LEFT, padx=2)
        tb.Button(self, text="单步后退", bootstyle="secondary-outline",
                  command=self._step_back).pack(side=LEFT, padx=2)
        self.play_btn = tb.Button(self, text="播放", bootstyle="primary",
                                  command=self._toggle_play)
        self.play_btn.pack(side=LEFT, padx=2)
        tb.Button(self, text="单步前进", bootstyle="secondary-outline",
                  command=self._step_forward).pack(side=LEFT, padx=2)
        tb.Button(self, text="停止", bootstyle="danger-outline",
                  command=self.stop).pack(side=LEFT, padx=2)

        tb.Separator(self, orient="vertical").pack(side=LEFT, fill="y", padx=10)
        tb.Label(self, text="倍速").pack(side=LEFT, padx=(0, 4))
        self.speed_combo = tb.Combobox(
            self, values=[text for text, _ in SPEEDS], width=6,
            state="readonly")
        self.speed_combo.set("1x")
        self.speed_combo.pack(side=LEFT)
        self.speed_combo.bind("<<ComboboxSelected>>", self._on_speed)
        self.loop_var = tk.BooleanVar(value=False)
        tb.Checkbutton(self, text="循环", variable=self.loop_var,
                       command=self._on_loop,
                       bootstyle="round-toggle").pack(side=LEFT, padx=6)

        self.info = tb.Label(self, text="", bootstyle="secondary")
        self.info.pack(side=RIGHT)
        self.progress = tb.Scale(self, from_=0, to=1, orient="horizontal",
                                 command=self._on_progress)
        self.progress.pack(side=LEFT, fill=X, expand=True, padx=10)
        self.progress.bind("<ButtonRelease-1>", self._on_progress_release)

    # ---------- 显示 / 收起 ----------

    def show(self):
        self.pack(fill=X, padx=8, pady=(0, 2), before=self.owner._body)

    def hide(self):
        self.pack_forget()

    @property
    def active(self) -> bool:
        return self.player is not None

    # ---------- 导入 ----------

    def open_file(self):
        path = filedialog.askopenfilename(
            title="导入 ASC / BLF 回放", parent=self.owner,
            initialdir=paths.trace_dir(),
            filetypes=[("CAN 日志", "*.asc *.blf"), ("ASC", "*.asc"),
                       ("BLF", "*.blf")])
        if not path:
            return
        try:
            log = read_log(path)
        except (LogFileError, OSError) as error:
            messagebox.showerror("导入失败", str(error))
            return
        endpoints = self.owner.databases.endpoints()
        dialog = ReplayChannelDialog(self, log.channel_counts(), endpoints)
        self.wait_window(dialog)
        if dialog.result is None:
            return
        log.remap(dialog.result)

        self.stop()
        self.log = log
        self.owner.begin_replay()
        # 上一次采集的帧留在波形上会误导观察，回放从干净的缓冲开始。
        self.owner._replay_reset()
        self.player = ReplayPlayer(log.frames, self.owner.feed_frames,
                                   on_reset=self.owner._replay_reset,
                                   on_finish=self._on_finish)
        self.progress.configure(to=max(1, len(log.frames)))
        self.title_label.configure(text=f"回放 {os.path.basename(path)}")
        self.show()
        self._on_speed()
        self._on_loop()
        self.player.start()
        self._sync_buttons()
        logger.info("回放 %s：%d 帧，时长 %.3f s", path, len(log.frames),
                    log.duration_s)

    # ---------- 控制 ----------

    def _toggle_play(self):
        if self.player is None:
            return
        if self.player.state()["playing"]:
            self.player.pause()
        else:
            self.player.play()
        self._sync_buttons()

    def _step_forward(self):
        if self.player is None:
            return
        self.player.pause()
        self.player.step(1)
        self._sync_buttons()

    def _step_back(self):
        if self.player is None:
            return
        self.player.pause()
        self.player.step(-1)
        self._sync_buttons()

    def _to_start(self):
        if self.player is None:
            return
        self.player.seek(0)

    def _on_speed(self, _event=None):
        if self.player is None:
            return
        for text, value in SPEEDS:
            if text == self.speed_combo.get():
                self.player.set_speed(value)
                break

    def _on_loop(self):
        if self.player is not None:
            self.player.set_loop(self.loop_var.get())

    def _on_progress(self, value):
        if self._updating:
            return
        self._dragging = True
        self._pending_index = int(float(value))

    def _on_progress_release(self, _event=None):
        if not self._dragging:
            return
        self._dragging = False
        if self.player is not None:
            self.player.seek(self._pending_index)

    def _on_finish(self):
        self.after(0, self._sync_buttons)

    def _sync_buttons(self):
        playing = bool(self.player and self.player.state()["playing"])
        self.play_btn.configure(text="暂停" if playing else "播放")

    def stop(self):
        if self.player is not None:
            self.player.stop()
            self.player = None
            self.owner.end_replay()
            logger.info("回放结束")
        self.log = None
        self.hide()

    # ---------- 刷新（由主窗口定时调用） ----------

    def refresh(self):
        if self.player is None:
            return
        state = self.player.state()
        if not self._dragging:
            self._updating = True
            try:
                self.progress.set(state["index"])
            finally:
                self._updating = False
        self.info.configure(
            text=(f"{state['time_s']:.3f} / {state['duration_s']:.3f} s · "
                  f"帧 {state['index']:,}/{state['total']:,}"))
        self._sync_buttons()
