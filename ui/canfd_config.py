"""CAN-FD timing / controller configuration dialog.

Sets arbitration/data bitrate (or raw NBTCFG/DBTCFG registers), sample point,
controller type (Classic / ISO FD / non-ISO FD), operating mode, TDC and the
TX-echo / auto-statistics options. The firmware stores timing in NVS and
returns the applied values in CFG_ACK; CFG_GET reads everything back.
"""
from __future__ import annotations

import queue
import threading
import tkinter as tk
from tkinter import LEFT, W
from typing import Optional

import ttkbootstrap as tb
from ttkbootstrap.dialogs import Messagebox
try:
    from ttkbootstrap.widgets.scrolled import ScrolledFrame
except ImportError:  # ttkbootstrap 1.x
    from ttkbootstrap.scrolled import ScrolledFrame

from BusSpyTool.core import bstp
from BusSpyTool.ui import apply_window_icon, monitor_work_area, ui_px


class _ConfigScrolledFrame(ScrolledFrame):
    def _on_mousewheel(self, event):
        # Prevent Combobox/Spinbox wheel bindings from changing form values.
        super()._on_mousewheel(event)
        return "break"


class CanFdConfigDialog(tb.Toplevel):
    def __init__(self, master, owner):
        super().__init__(master)
        self.owner = owner
        self.device = owner.device
        self.title("CAN-FD / 控制器配置")
        bounds = monitor_work_area(
            master.winfo_rootx() + master.winfo_width() // 2,
            master.winfo_rooty() + master.winfo_height() // 2)
        screen_x, screen_y, screen_w, screen_h = bounds or (
            0, 0, self.winfo_screenwidth(), self.winfo_screenheight())
        # Leave space for desktop panels and window decorations (also on X11).
        width = min(ui_px(600, self), max(1, screen_w - ui_px(40, self)))
        height = min(ui_px(740, self), max(1, screen_h - ui_px(100, self)))
        x = screen_x + (screen_w - width) // 2
        y = screen_y + (screen_h - height) // 3
        self.geometry(f"{width}x{height}{x:+d}{y:+d}")
        self.minsize(width, min(ui_px(360, self), height))
        self.resizable(True, True)
        self.transient(master)
        apply_window_icon(self)
        self._calibrating = False
        self._calibration_job = None
        self._channel = None

        self.columnconfigure(0, weight=1)
        self.rowconfigure(0, weight=1)
        body = _ConfigScrolledFrame(self, padding=16, bootstyle="round")
        body.grid(row=0, column=0, sticky="nsew")
        # This row never scrolls or gives up its requested height to the form.
        footer = tb.Frame(self, padding=(16, 8, 16, 16))
        footer.grid(row=1, column=0, sticky="ew")

        self.heading = tb.Label(body, text="Timing / Controller",
                                font=("", 15, "bold"))
        self.heading.pack(anchor=W)
        channel_row = tb.Frame(body)
        channel_row.pack(fill="x", pady=(6, 8))
        tb.Label(channel_row, text="控制 / 统计通道").pack(side=LEFT, padx=(0, 8))
        self.channel_combo = tb.Combobox(
            channel_row, textvariable=owner.can_channel_var,
            state="readonly", width=26)
        self.channel_combo.pack(side=LEFT)
        self.channel_combo.bind("<<ComboboxSelected>>",
                                self._select_channel)
        tb.Label(body, text="类型 / 模式 / 位时序 / 原始寄存器 / 回读（仅所选端点）",
                 bootstyle="secondary").pack(anchor=W, pady=(2, 12))

        timing = tb.Labelframe(body, text="波特率 / 采样点", padding=12)
        timing.pack(fill="x", pady=(0, 8))
        timing.columnconfigure(1, weight=1)

        tb.Label(timing, text="仲裁 kbit/s").grid(row=0, column=0, sticky=W, pady=3)
        self.arb_var = tk.StringVar(value="500")
        tb.Combobox(timing, textvariable=self.arb_var, width=16,
                    values=["125", "250", "500", "1000"]).grid(
            row=0, column=1, sticky="ew", padx=(16, 0), pady=3)

        tb.Label(timing, text="数据 kbit/s").grid(row=1, column=0, sticky=W, pady=3)
        self.data_var = tk.StringVar(value="2000")
        tb.Combobox(timing, textvariable=self.data_var, width=16,
                    values=["500", "1000", "2000", "5000", "8000"]).grid(
            row=1, column=1, sticky="ew", padx=(16, 0), pady=3)

        tb.Label(timing, text="采样点 %").grid(row=2, column=0, sticky=W, pady=3)
        self.sample_var = tk.StringVar(value="80")
        tb.Spinbox(timing, from_=50, to=95, textvariable=self.sample_var,
                   width=16).grid(row=2, column=1, sticky="ew",
                                 padx=(16, 0), pady=3)

        controller = tb.Labelframe(body, text="控制器", padding=12)
        controller.pack(fill="x", pady=(0, 8))
        controller.columnconfigure(1, weight=1)

        tb.Label(controller, text="类型").grid(row=0, column=0, sticky=W, pady=3)
        self.type_var = tk.StringVar(
            value=bstp.CtrlType.NAMES[bstp.CtrlType.ISO_FD])
        tb.Combobox(controller, textvariable=self.type_var, state="readonly",
                    values=list(bstp.CtrlType.NAMES), width=24).grid(
            row=0, column=1, sticky="ew", padx=(16, 0), pady=3)

        tb.Label(controller, text="模式").grid(row=1, column=0, sticky=W, pady=3)
        self.mode_var = tk.StringVar(
            value=bstp.CtrlMode.NAMES[bstp.CtrlMode.NORMAL])
        tb.Combobox(controller, textvariable=self.mode_var, state="readonly",
                    values=list(bstp.CtrlMode.NAMES), width=24).grid(
            row=1, column=1, sticky="ew", padx=(16, 0), pady=3)

        self.echo_var = tk.BooleanVar(value=True)
        tb.Checkbutton(controller, text="TX 回显（主机看到自己发出的帧）",
                       variable=self.echo_var, bootstyle="round-toggle").grid(
            row=2, column=0, columnspan=2, sticky=W, pady=(6, 0))
        self.stats_var = tk.BooleanVar(value=True)
        tb.Checkbutton(controller, text="自动总线统计（峰值负载 / 分类型计数）",
                       variable=self.stats_var, bootstyle="round-toggle").grid(
            row=3, column=0, columnspan=2, sticky=W, pady=(2, 0))

        raw = tb.Labelframe(body, text="原始位时序（可选）", padding=12)
        raw.pack(fill="x", pady=(0, 8))
        raw.columnconfigure(1, weight=1)

        self.raw_var = tk.BooleanVar(value=False)
        tb.Checkbutton(raw, text="使用原始 NBTCFG / DBTCFG 寄存器",
                       variable=self.raw_var, bootstyle="round-toggle",
                       command=self._sync_state).grid(
            row=0, column=0, columnspan=2, sticky=W, pady=(0, 4))

        tb.Label(raw, text="NBTCFG").grid(row=1, column=0, sticky=W, pady=3)
        self.nbcfg_var = tk.StringVar(value="0x003E0F0E")
        self.nbcfg_entry = tb.Entry(raw, textvariable=self.nbcfg_var, width=18)
        self.nbcfg_entry.grid(row=1, column=1, sticky="w", padx=(16, 0), pady=3)

        tb.Label(raw, text="DBTCFG").grid(row=2, column=0, sticky=W, pady=3)
        self.dbcfg_var = tk.StringVar(value="0x000E0404")
        self.dbcfg_entry = tb.Entry(raw, textvariable=self.dbcfg_var, width=18)
        self.dbcfg_entry.grid(row=2, column=1, sticky="w", padx=(16, 0), pady=3)

        form = tb.Labelframe(body, text="TDC", padding=12)
        form.pack(fill="x")
        form.columnconfigure(1, weight=1)

        tb.Label(form, text="TDC 模式").grid(row=0, column=0, sticky=W, pady=4)
        self.tdc_var = tk.StringVar(value=bstp.TdcMode.name(bstp.TdcMode.OFF))
        self.mode_combo = tb.Combobox(
            form, textvariable=self.tdc_var, state="readonly",
            values=[bstp.TdcMode.name(i) for i in range(3)], width=16)
        self.mode_combo.grid(row=0, column=1, sticky="ew", padx=(16, 0), pady=4)
        self.mode_combo.bind("<<ComboboxSelected>>", lambda _e: self._sync_state())

        tb.Label(form, text="TDCO 偏移").grid(row=1, column=0, sticky=W, pady=4)
        self.offset_var = tk.IntVar(value=0)
        self.offset_spin = tb.Spinbox(
            form, from_=-64, to=63, textvariable=self.offset_var, width=16)
        self.offset_spin.grid(row=1, column=1, sticky="ew", padx=(16, 0), pady=4)

        self.hint = tb.Label(
            body, text="波特率模式由固件计算寄存器；勾选原始时序后直接写 NBTCFG/DBTCFG。",
            bootstyle="secondary", wraplength=540, justify=LEFT)
        self.hint.pack(anchor=W, pady=(10, 4))

        self.status = tb.Label(footer, text="", bootstyle="info", wraplength=540,
                               justify=LEFT, anchor=W)
        self.status.pack(fill="x", pady=(0, 10))

        buttons = tb.Frame(footer)
        buttons.pack(anchor=W, pady=(6, 0))
        self.apply_btn = tb.Button(buttons, text="应用并下发", bootstyle="success",
                                   width=13, command=self._apply)
        self.apply_btn.pack(side=LEFT, padx=(0, 8))
        self.read_btn = tb.Button(buttons, text="从设备读回", bootstyle="info-outline",
                                  width=13, command=self._read)
        self.read_btn.pack(side=LEFT, padx=(0, 8))
        self.cal_btn = tb.Button(buttons, text="测建议值", bootstyle="secondary-outline",
                                 width=11, command=self._calibrate)
        self.cal_btn.pack(side=LEFT)
        body.bind("<Configure>", lambda event: self.hint.configure(
            wraplength=max(1, event.width - ui_px(32, self))), add="+")
        footer.bind("<Configure>", lambda event: self.status.configure(
            wraplength=max(1, event.width - ui_px(32, self))), add="+")
        body.enable_scrolling()
        self.bind("<Control-Return>", lambda _e: self._apply())
        self.lift()
        self.sync_channel()

    def _select_channel(self, event=None) -> None:
        self.owner._on_can_channel_selected(event)
        self.sync_channel()

    def sync_channel(self) -> None:
        """Follow the shared control endpoint, never reuse another port's form."""
        channel = self.owner.selected_channel
        self.channel_combo.configure(
            values=list(self.owner._can_channels.values()),
            state="readonly" if self.owner._can_channels else "disabled")
        if channel == self._channel and self.device is self.owner.device:
            return
        self.device = self.owner.device
        self._channel = channel
        label = self.owner.can_channel_var.get() or "无可用 CAN 通道"
        self.title(f"{label} / 控制器配置")
        self.heading.configure(text=f"{label}  ·  Timing / Controller")
        defaults = bstp.CanFdConfig()
        for variable, value in (
                (self.arb_var, str(defaults.arb_kbps)),
                (self.data_var, str(defaults.data_kbps)),
                (self.sample_var, str(defaults.sample_point)),
                (self.type_var, bstp.CtrlType.NAMES[defaults.ctrl_type]),
                (self.mode_var, bstp.CtrlMode.NAMES[defaults.ctrl_mode]),
                (self.tdc_var, bstp.TdcMode.name(defaults.tdc_mode)),
                (self.offset_var, defaults.tdc_offset),
                (self.echo_var, bool(defaults.opt_flags & 0x01)),
                (self.stats_var, bool(defaults.opt_flags & 0x02)),
                (self.raw_var, False),
                (self.nbcfg_var, "0x003E0F0E"),
                (self.dbcfg_var, "0x000E0404")):
            variable.set(value)
        self._sync_state()
        if self._calibrating:
            self.status.configure(
                text="原通道仍在校准；当前通道显示默认参数，校准结束后请读回。",
                bootstyle="warning")
        elif channel is not None:
            self._read()
        else:
            self.status.configure(text="无可用 CAN 通道", bootstyle="warning")

    def _can_operate(self) -> bool:
        return (not self._calibrating and self.device is not None and
                self.device is self.owner.device and self._channel is not None and
                self._channel == self.owner.selected_channel and
                self.owner.capabilities.can_configure(self._channel))

    def _sync_state(self) -> None:
        state = "normal" if self._can_operate() else "disabled"
        for button in (self.apply_btn, self.read_btn, self.cal_btn):
            button.configure(state=state)
        manual = self.tdc_var.get() == bstp.TdcMode.name(bstp.TdcMode.MANUAL)
        self.offset_spin.configure(state="normal" if manual else "disabled")
        raw = bool(self.raw_var.get())
        state = "normal" if raw else "disabled"
        self.nbcfg_entry.configure(state=state)
        self.dbcfg_entry.configure(state=state)

    @staticmethod
    def _hex_value(text: str) -> int:
        value = int(text.strip(), 0)
        if not 0 <= value <= 0xFFFFFFFF:
            raise ValueError(value)
        return value

    def _config(self) -> Optional[bstp.CanFdConfig]:
        if not self._can_operate():
            return None
        type_index = list(bstp.CtrlType.NAMES).index(self.type_var.get())
        mode_index = list(bstp.CtrlMode.NAMES).index(self.mode_var.get())
        tdc_mode = [bstp.TdcMode.OFF, bstp.TdcMode.AUTO,
                    bstp.TdcMode.MANUAL][self.mode_combo.current()]
        try:
            arb = int(self.arb_var.get())
            data = int(self.data_var.get())
            sample = int(self.sample_var.get())
        except ValueError:
            arb, data, sample = 500, 2000, 80
        raw = bool(self.raw_var.get())
        nbcfg = dbcfg = 0
        if raw:
            try:
                nbcfg = self._hex_value(self.nbcfg_var.get())
                dbcfg = self._hex_value(self.dbcfg_var.get())
            except ValueError:
                Messagebox.show_warning("原始寄存器必须是 0..0xFFFFFFFF 的整数",
                                        "参数错误", parent=self)
                return None
        return bstp.CanFdConfig(
            channel=self._channel,
            tdc_mode=tdc_mode, tdc_offset=int(self.offset_var.get()),
            arb_kbps=arb, data_kbps=data, sample_point=sample,
            ctrl_type=type_index, ctrl_mode=mode_index,
            timing_mode=1 if raw else 0,
            opt_flags=(0x01 if self.echo_var.get() else 0) |
                      (0x02 if self.stats_var.get() else 0),
            arb_nbcfg=nbcfg, data_nbcfg=dbcfg)

    def _apply(self) -> None:
        if self.device is None:
            Messagebox.show_warning("请先连接设备", "未连接", parent=self)
            return
        config = self._config()
        if config is None:
            return
        ack = self.device.set_config(config, timeout=3.0)
        if ack is None:
            self.status.configure(text="下发超时：设备未响应 CFG_ACK",
                                  bootstyle="danger")
            return
        if ack.channel != config.channel:
            self.status.configure(text="忽略其他通道的 CFG_ACK，请重新读回确认。",
                                  bootstyle="warning")
            return
        if not ack.ok:
            self.status.configure(
                text=f"设备拒绝配置 status={ack.status}；检查波特率/采样点组合",
                bootstyle="danger")
            return
        self._show_ack(ack)

    def _show_ack(self, ack: bstp.ConfigAck) -> None:
        if (ack.channel != self._channel or
                self.device is not self.owner.device or
                ack.channel != self.owner.selected_channel):
            return
        self.offset_var.set(ack.tdc_offset)
        self.arb_var.set(str(ack.arb_kbps))
        self.data_var.set(str(ack.data_kbps))
        self.sample_var.set(str(ack.sample_point))
        self.type_var.set(bstp.CtrlType.NAMES[ack.ctrl_type]
                          if 0 <= ack.ctrl_type < len(bstp.CtrlType.NAMES)
                          else bstp.CtrlType.NAMES[bstp.CtrlType.ISO_FD])
        self.mode_var.set(bstp.CtrlMode.NAMES[ack.ctrl_mode]
                          if 0 <= ack.ctrl_mode < len(bstp.CtrlMode.NAMES)
                          else bstp.CtrlMode.NAMES[bstp.CtrlMode.NORMAL])
        self.echo_var.set(bool(ack.opt_flags & 0x01))
        self.stats_var.set(bool(ack.opt_flags & 0x02))
        self.tdc_var.set(ack.tdc_name)
        self._sync_state()
        self.status.configure(
            text=f"已应用：{ack.arb_kbps}k/{ack.data_kbps}k，"
                 f"SP={ack.sample_point}%，{ack.type_name} / {ack.mode_name}，"
                 f"TDC={ack.tdc_name}，TDCO={ack.tdc_offset}，"
                 f"过滤器 {ack.filter_count} 个",
            bootstyle="success")

    def _read(self) -> None:
        if self.device is None:
            Messagebox.show_warning("请先连接设备", "未连接", parent=self)
            return
        if not self._can_operate():
            return
        channel = self._channel
        info = self.device.get_config(channel=channel, timeout=2.0)
        if info is None:
            self.status.configure(
                text="读回超时：当前编辑参数未与设备确认；设备不支持 CFG_GET 或链路丢失。",
                bootstyle="danger")
            return
        if (info.channel != channel or channel != self.owner.selected_channel or
                self.device is not self.owner.device):
            self.status.configure(text="忽略其他通道的配置，请重新读回确认。",
                                  bootstyle="warning")
            return
        self.arb_var.set(str(info.arb_kbps))
        self.data_var.set(str(info.data_kbps))
        self.sample_var.set(str(info.sample_point))
        self.type_var.set(info.type_name if info.type_name in bstp.CtrlType.NAMES
                          else bstp.CtrlType.NAMES[bstp.CtrlType.ISO_FD])
        self.mode_var.set(info.mode_name if info.mode_name in bstp.CtrlMode.NAMES
                          else bstp.CtrlMode.NAMES[bstp.CtrlMode.NORMAL])
        self.tdc_var.set(bstp.TdcMode.name(info.tdc_mode))
        self.offset_var.set(info.tdc_offset)
        self.echo_var.set(bool(info.opt_flags & 0x01))
        self.stats_var.set(bool(info.opt_flags & 0x02))
        self.raw_var.set(bool(info.timing_mode))
        self.nbcfg_var.set(f"0x{info.arb_nbcfg:08X}")
        self.dbcfg_var.set(f"0x{info.data_nbcfg:08X}")
        self._sync_state()
        self.status.configure(
            text=f"已读回：{info.type_name} / {info.mode_name}，"
                 f"TDC={bstp.TdcMode.name(info.tdc_mode)}，"
                 f"过滤器 {info.filter_count} 个，能力 0x{info.capabilities:04X}",
            bootstyle="info")

    def _calibrate(self) -> None:
        if self.device is None:
            Messagebox.show_warning("请先连接设备", "未连接", parent=self)
            return
        if self._calibrating:
            return
        config = self._config()
        if config is None:
            return
        self._calibration_device = device = self.device
        self._calibration_config = config
        self._calibrating = True
        self._sync_state()
        self.cal_btn.configure(text="校准中…")
        self.status.configure(
            text=f"{self.owner.can_channel_var.get()} 正在扫 TDCO，需要对端 ACK，约几秒…",
            bootstyle="warning")
        results = queue.Queue()

        def worker():
            try:
                ack = device.calibrate_tdc(config, timeout=60.0)
                results.put((ack, None))
            except Exception as error:
                results.put((None, str(error)))

        def poll():
            self._calibration_job = None
            try:
                ack, error = results.get_nowait()
            except queue.Empty:
                self._calibration_job = self.after(100, poll)
                return
            self._calibrated(ack)
            if (error and device is self.owner.device and
                    config.channel == self.owner.selected_channel):
                self.status.configure(text=f"校准失败：{error}", bootstyle="danger")

        threading.Thread(target=worker, daemon=True).start()
        self._calibration_job = self.after(100, poll)

    def _calibrated(self, ack: Optional[bstp.ConfigAck]) -> None:
        self._calibrating = False
        self.cal_btn.configure(text="测建议值")
        self._sync_state()
        config = self._calibration_config
        if self._calibration_device is not self.owner.device:
            return
        if config.channel != self.owner.selected_channel:
            self.status.configure(
                text=f"端点 {config.channel} 校准已结束；未修改当前通道，请读回或重新测量。",
                bootstyle="info")
            return
        if ack is None:
            self.status.configure(text="校准超时：设备未返回 CFG_ACK",
                                  bootstyle="danger")
            return
        if ack.channel != config.channel:
            self.status.configure(text="忽略其他通道的校准响应，请重新测量。",
                                  bootstyle="warning")
            return
        if not ack.ok or ack.recommended < 0:
            self.status.configure(
                text="校准失败：没有找到零错误的 TDCO；检查对端 ACK/终端/线束",
                bootstyle="danger")
            return
        if self._config() != config:
            self.status.configure(text="编辑参数已改变，未套用旧参数的 TDCO；请重新测量。",
                                  bootstyle="warning")
            return
        self.tdc_var.set(bstp.TdcMode.name(bstp.TdcMode.MANUAL))
        self.offset_var.set(ack.recommended)
        self._sync_state()
        self.status.configure(
            text=f"建议：TDC=Manual，TDCO={ack.recommended}。点「应用」下发并保存。",
            bootstyle="success")

    def destroy(self) -> None:
        if self._calibration_job is not None:
            self.after_cancel(self._calibration_job)
            self._calibration_job = None
        super().destroy()
