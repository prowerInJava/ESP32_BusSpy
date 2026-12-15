#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :stat_page.py
@Description  :统计页 —— 总线负载 / 错误状态 / 周期引擎时序质量

数据有两个来源，**刻意分开显示**：
  设备侧  固件 1 Hz 上报的 STAT（总线负载、TEC/REC、cyc_miss、抖动）
  上位机  本地收包计数

两边对不上本身就是有用的信号：设备说发了 10000 帧、上位机只收到 9000，
说明链路在丢包。所以不做成一个数字。

cyc_miss 与 jitter_p99 是周期引擎的时序质量指标 —— 设计方案里 P2 的
验收判据（10ms 周期连跑 1 小时，抖动 p99 < 500us、cyc_miss = 0）就看这两个。
"""
import time
import tkinter as tk

import ttkbootstrap as tb
from ttkbootstrap.constants import BOTH, LEFT, W, X

from BusSpyTool.core.bstp import ErrState, Stat


class StatPage(tb.Frame):
    RATE_INTERVAL = 0.5

    DEVICE_FIELDS = (
        ("uptime", "运行时长"),
        ("clock", "时间戳时钟"),
        ("bus_load", "总线负载(估算)"),
        ("err_state", "错误状态"),
        ("tec_rec", "TEC / REC"),
        ("rx_tx", "设备收 / 发"),
        ("drop_fail", "RX丢弃下界 / TX失败"),
        ("rx_overflow", "硬件RX溢出次数"),
        ("rx_queue_drop", "主机队列RX丢帧"),
        ("echo", "TX回显入队 / 丢弃"),
        ("backlog", "RX / 回显积压帧"),
        ("cyc", "周期槽 / miss"),
        ("jitter", "周期抖动 p99"),
        ("link", "链路"),
    )
    HOST_FIELDS = (
        ("h_rx", "收到帧"),
        ("h_tx", "发出帧"),
        ("h_rate", "收 / 发帧率"),
        ("h_pkt", "收到包（全局）"),
        ("h_bad", "坏包（全局）"),
        ("h_gap", "序号断裂（全局）"),
        ("h_buf", "缓冲占用（全局）"),
    )

    def __init__(self, master, owner):
        super().__init__(master, padding=12)
        self.owner = owner
        self._device_values = {}
        self._host_values = {}
        self._received_channels = set()
        self._host_samples = {}
        self._host_rates = {}
        self._channels = {}
        self._channel = None
        self._last_stat_request = 0.0
        self.channel_var = tk.StringVar()
        owner.register_stat_listener(self._on_stat)
        self._build()

    def has_stat(self, channel) -> bool:
        return channel in self._received_channels

    def _on_stat(self, stat: Stat):
        self._received_channels.add(stat.channel)

    def on_disconnect(self):
        self._received_channels.clear()
        self._host_samples.clear()
        self._host_rates.clear()
        self._channels.clear()
        self._channel = None
        self.channel_var.set("")
        self.channel_box.configure(values=[], state="disabled")

    def apply_capabilities(self, capabilities) -> None:
        self._channels = {
            chn: f"{capabilities.label(chn)} [{chn}]"
            for chn in capabilities.available_channels
            if capabilities.is_can(chn)
        } if capabilities is not None else {}
        self.channel_box.configure(values=list(self._channels.values()))
        if self._channel not in self._channels:
            self._channel = next(iter(self._channels), None)
        self.channel_var.set(
            self._channels[self._channel] if self._channel is not None else "")
        self.channel_box.configure(
            state="readonly" if len(self._channels) > 1 else "disabled")
        if self._channel is not None and self.owner.device is not None:
            self.owner.device.request_stat(channel=self._channel)
            self._last_stat_request = time.monotonic()
        self.refresh()

    def _on_channel_selected(self, _event=None):
        label = self.channel_var.get()
        channel = next((chn for chn, name in self._channels.items()
                        if name == label), None)
        if channel is None or channel == self._channel:
            return
        self._channel = channel
        if self.owner.device is not None:
            self.owner.device.request_stat(channel=channel)
            self._last_stat_request = time.monotonic()

    def _build(self):
        bar = tb.Frame(self)
        bar.pack(fill=X, pady=(0, 8))
        tb.Label(bar, text="统计通道").pack(side=LEFT, padx=(0, 4))
        self.channel_box = tb.Combobox(
            bar, textvariable=self.channel_var, width=24, state="disabled")
        self.channel_box.pack(side=LEFT)
        self.channel_box.bind("<<ComboboxSelected>>", self._on_channel_selected)

        columns = tb.Frame(self)
        columns.pack(fill=BOTH, expand=True)

        left = tb.Labelframe(columns, text="设备侧（STAT 周期查询）", padding=12)
        self._device_group = left
        left.pack(side=LEFT, fill=BOTH, expand=True, padx=(0, 6))
        for key, title in self.DEVICE_FIELDS:
            self._device_values[key] = self._add_row(left, title)

        right = tb.Labelframe(columns, text="上位机侧（所选通道帧 / 全局链路）", padding=12)
        right.pack(side=LEFT, fill=BOTH, expand=True, padx=(6, 0))
        for key, title in self.HOST_FIELDS:
            self._host_values[key] = self._add_row(right, title)

        hint = tb.Label(
            self, bootstyle="secondary", justify="left",
            text=("提示：设备统计及收发帧数跟随本页「统计通道」；包和缓冲为全局计数。\n"
                  "cyc_miss > 0 表示固件周期引擎错过了发送时刻，"
                  "jitter p99 是周期发送的实测抖动。"))
        hint.pack(fill=X, pady=(12, 0), anchor=W)
        self.apply_theme()

    def apply_theme(self, dark=None) -> None:
        if dark is None:
            r, g, b = self.owner.winfo_rgb(self.owner.style.colors.bg)
            dark = (r + g + b) < 3 * 32768
        style = "inverse-dark" if dark else "inverse-light"
        for label in (list(self._device_values.values()) +
                      list(self._host_values.values())):
            label.configure(bootstyle=style)

    @staticmethod
    def _add_row(parent, title):
        row = tb.Frame(parent)
        row.pack(fill=X, pady=3)
        tb.Label(row, text=title, width=18, anchor=W).pack(side=LEFT)
        value = tb.Label(row, text="-", anchor=W, bootstyle="inverse-light")
        value.pack(side=LEFT, fill=X, expand=True)
        return value

    def refresh(self):
        device = self.owner.device
        channel = self._channel
        now = time.monotonic()
        if (device is not None and channel is not None and
                now - self._last_stat_request >= 0.5):
            device.request_stat(channel=channel)
            self._last_stat_request = now
        self._refresh_host()
        stat = (device.stats_by_channel.get(channel)
                if device is not None and self.has_stat(channel) else None)
        title = (self.channel_var.get()
                 if channel is not None else "未选择 CAN 通道")
        if channel is not None and not self.has_stat(channel):
            state = "等待 STAT 上报"
        elif channel is not None and device.stat_is_stale(channel):
            state = "STAT 超时，显示上次数据"
        else:
            state = "STAT 周期查询"
        self._device_group.configure(text=f"设备侧 · {title}（{state}）")
        if stat is None:
            for label in self._device_values.values():
                label.configure(text="-")
            self.apply_theme()
            return
        self._refresh_device(stat)

    def _refresh_device(self, stat: Stat):
        set_text = lambda key, text: self._device_values[key].configure(text=text)
        seconds = stat.uptime_us / 1e6
        set_text("uptime", f"{seconds:,.1f} s")
        self._device_values["clock"].configure(
            text="有效" if stat.clock_valid else "未确认 / 无效",
            bootstyle="inverse-success" if stat.clock_valid else "inverse-warning")
        set_text("bus_load", f"{stat.bus_load_percent:.1f} %")

        style = "success" if stat.err_state == ErrState.ACTIVE else "danger"
        self._device_values["err_state"].configure(
            text=stat.err_name, bootstyle=f"inverse-{style}")
        set_text("tec_rec", f"{stat.tec} / {stat.rec}")
        set_text("rx_tx", f"{stat.rx_frames:,} / {stat.tx_frames:,}")
        set_text("drop_fail", f"{stat.rx_drop:,} / {stat.tx_fail:,}")
        if stat.tx_echo_drop is None:
            for key in ("rx_overflow", "rx_queue_drop", "backlog"):
                set_text(key, "固件未上报")
            set_text("echo", f"{stat.tx_echo:,} / 未上报")
        else:
            set_text("rx_overflow", f"{stat.rx_overflow:,}")
            set_text("rx_queue_drop", f"{stat.rx_queue_drop:,}")
            set_text("echo", f"{stat.tx_echo:,} / {stat.tx_echo_drop:,}")
            set_text("backlog", f"{stat.rx_queue_depth:,} / {stat.tx_echo_queue_depth:,}")

        miss_style = "success" if stat.cyc_miss == 0 else "danger"
        self._device_values["cyc"].configure(
            text=f"{stat.cyc_slots_active} 槽 / miss {stat.cyc_miss}",
            bootstyle=f"inverse-{miss_style}")
        set_text("jitter", (f"{stat.jitter_p99_us} us"
                            if stat.cyc_slots_active else "未采集"))
        wifi_text = f"Wi-Fi {'开' if stat.wifi_up else '关'} " \
                    f"({stat.wifi_power_dbm} dBm)"
        set_text("link", ("以太网 / " if stat.link_up else "") + wifi_text)

    def _refresh_host(self):
        buffer = self.owner.buffer
        device = self.owner.device
        channel = self._channel
        counters = (device.channel_counters.get(channel)
                    if device is not None and channel is not None else None)
        rates = None
        if device is not None:
            now = time.monotonic()
            for chn, sample_counters in device.channel_counters.items():
                previous = self._host_samples.get(chn)
                if previous is None:
                    self._host_samples[chn] = (
                        now, sample_counters.rx_frames, sample_counters.tx_frames)
                    continue
                elapsed = now - previous[0]
                if elapsed < self.RATE_INTERVAL:
                    continue
                rx_delta = sample_counters.rx_frames - previous[1]
                tx_delta = sample_counters.tx_frames - previous[2]
                self._host_rates[chn] = (
                    (0.0, 0.0) if rx_delta < 0 or tx_delta < 0 else
                    (rx_delta / elapsed, tx_delta / elapsed))
                self._host_samples[chn] = (
                    now, sample_counters.rx_frames, sample_counters.tx_frames)
            rates = self._host_rates.get(channel) if channel is not None else None
        link = device.counters if device is not None else None
        set_text = lambda key, text: self._host_values[key].configure(text=text)
        set_text("h_rx", f"{counters.rx_frames:,}" if counters is not None else "-")
        set_text("h_tx", f"{counters.tx_frames:,}" if counters is not None else "-")
        set_text("h_rate", (f"{rates[0]:,.1f} / {rates[1]:,.1f} fps"
                            if rates is not None else "-"))
        set_text("h_pkt", f"{link.rx_packets:,}" if link is not None else "-")
        set_text("h_bad", f"{link.bad_packets:,}" if link is not None else "-")
        set_text("h_gap", f"{link.seq_gaps:,}" if link is not None else "-")
        set_text("h_buf", f"{len(buffer):,} / {buffer.capacity:,}")
