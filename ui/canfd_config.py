"""CAN-FD timing / TDC configuration dialog.

Default is TDC Off. The firmware currently accepts 500 kbit/s arbitration,
2 Mbit/s data and 80% sample point; the host keeps those fixed until the
bit-timing configuration is extended.
"""
from __future__ import annotations

import threading
import tkinter as tk
from tkinter import BOTH, LEFT, W, YES
from typing import Optional

import ttkbootstrap as tb
from ttkbootstrap.dialogs import Messagebox

from BusSpyTool.core import bstp
from BusSpyTool.ui import apply_window_icon, ui_px


class CanFdConfigDialog(tb.Toplevel):
    def __init__(self, master, owner):
        super().__init__(master)
        self.owner = owner
        self.device = owner.device
        self.title("CAN-FD / TDC 配置")
        self.geometry(f"{ui_px(500, self)}x{ui_px(340, self)}")
        self.minsize(ui_px(500, self), ui_px(320, self))
        self.resizable(False, False)
        self.transient(master)
        apply_window_icon(self)
        self._calibrating = False

        body = tb.Frame(self, padding=16)
        body.pack(fill=BOTH, expand=YES)

        tb.Label(body, text="CAN-FD 1  ·  TDC", font=("", 15, "bold")).pack(anchor=W)
        tb.Label(body, text="500 kbit/s 仲裁 / 2 Mbit/s 数据 / 80% 采样点",
                 bootstyle="secondary").pack(anchor=W, pady=(2, 14))

        form = tb.Labelframe(body, text="模式", padding=12)
        form.pack(fill="x")
        form.columnconfigure(1, weight=1)

        tb.Label(form, text="TDC 模式").grid(row=0, column=0, sticky=W, pady=5)
        self.mode_var = tk.StringVar(value=bstp.TdcMode.name(bstp.TdcMode.OFF))
        self.mode_combo = tb.Combobox(
            form, textvariable=self.mode_var, state="readonly",
            values=[bstp.TdcMode.name(i) for i in range(3)], width=16)
        self.mode_combo.grid(row=0, column=1, sticky="ew", padx=(16, 0), pady=5)
        self.mode_combo.bind("<<ComboboxSelected>>", lambda _e: self._sync_state())

        tb.Label(form, text="TDCO 偏移").grid(row=1, column=0, sticky=W, pady=5)
        self.offset_var = tk.IntVar(value=0)
        self.offset_spin = tb.Spinbox(
            form, from_=-64, to=63, textvariable=self.offset_var, width=16)
        self.offset_spin.grid(row=1, column=1, sticky="ew", padx=(16, 0), pady=5)

        self.hint = tb.Label(
            body, text="默认 Off。选择模式不会立即生效，必须点「应用并下发」。",
            bootstyle="secondary", wraplength=440, justify=LEFT)
        self.hint.pack(anchor=W, pady=(10, 6))

        self.status = tb.Label(body, text="", bootstyle="info", wraplength=440,
                               justify=LEFT, anchor=W)
        self.status.pack(fill="x", pady=(0, 12))

        buttons = tb.Frame(body)
        buttons.pack(anchor=W, pady=(10, 0))
        self.apply_btn = tb.Button(buttons, text="应用并下发", bootstyle="success",
                                   width=14, command=self._apply)
        self.apply_btn.pack(side=LEFT, padx=(0, 8))
        self.cal_btn = tb.Button(buttons, text="测建议值", bootstyle="info-outline",
                                 width=12, command=self._calibrate)
        self.cal_btn.pack(side=LEFT)
        self.bind("<Control-Return>", lambda _e: self._apply())
        self.lift()
        self._sync_state()

    def _sync_state(self) -> None:
        manual = self.mode_var.get() == bstp.TdcMode.name(bstp.TdcMode.MANUAL)
        self.offset_spin.configure(state="normal" if manual else "disabled")

    def _config(self) -> bstp.CanFdConfig:
        mode = [bstp.TdcMode.OFF, bstp.TdcMode.AUTO,
                bstp.TdcMode.MANUAL][self.mode_combo.current()]
        return bstp.CanFdConfig(tdc_mode=mode,
                                tdc_offset=int(self.offset_var.get()))

    def _apply(self) -> None:
        if self.device is None:
            Messagebox.show_warning("请先连接设备", "未连接", parent=self)
            return
        config = self._config()
        ack = self.device.set_canfd_config(config, timeout=3.0)
        if ack is None:
            self.status.configure(text="下发超时：设备未响应 CFG_ACK",
                                  bootstyle="danger")
            return
        if not ack.ok:
            self.status.configure(
                text=f"设备拒绝配置 status={ack.status}（仅支持 500k/2M/80%）",
                bootstyle="danger")
            return
        self.offset_var.set(ack.tdc_offset)
        self.status.configure(
            text=f"已应用：TDC={ack.tdc_name}，TDCO={ack.tdc_offset}",
            bootstyle="success")

    def _calibrate(self) -> None:
        if self.device is None:
            Messagebox.show_warning("请先连接设备", "未连接", parent=self)
            return
        if self._calibrating:
            return
        self._calibrating = True
        self.cal_btn.configure(state="disabled", text="校准中…")
        self.status.configure(text="正在扫 TDCO，需要总线对端 ACK，约几秒…",
                              bootstyle="warning")
        config = self._config()
        device = self.device

        def worker():
            ack = device.calibrate_tdc(config, timeout=60.0)
            self.after(0, lambda: self._calibrated(ack))

        threading.Thread(target=worker, daemon=True).start()

    def _calibrated(self, ack: Optional[bstp.ConfigAck]) -> None:
        self._calibrating = False
        self.cal_btn.configure(state="normal", text="测建议值")
        if ack is None:
            self.status.configure(text="校准超时：设备未返回 CFG_ACK",
                                  bootstyle="danger")
            return
        if not ack.ok or ack.recommended < 0:
            self.status.configure(
                text="校准失败：没有找到零错误的 TDCO；检查对端 ACK/终端/线束",
                bootstyle="danger")
            return
        self.mode_var.set(bstp.TdcMode.name(bstp.TdcMode.MANUAL))
        self.offset_var.set(ack.recommended)
        self._sync_state()
        self.status.configure(
            text=f"建议：TDC=Manual，TDCO={ack.recommended}。点「应用」下发并保存。",
            bootstyle="success")
