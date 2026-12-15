#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Dual MCP mock using the same endpoint routing and reply path as Device."""
import math
import random
import struct
import threading
import time
from dataclasses import replace
from typing import Dict, List, Optional

from BusSpyTool.core import bstp
from BusSpyTool.core.bstp import Chn, Ctrl, Frame, MsgType, Packet, Stat
from BusSpyTool.core.device import Counters, Device, DeviceCapabilities
from BusSpyTool.utils.logger import logger

_DEFAULT_TRAFFIC = (
    (0x123, 8, False),
    (0x1A0, 8, False),
    (0x245, 64, True),
    (0x2B1, 32, True),
    (0x300, 8, False),
    (0x18FEF100, 8, False),
)


class MockDevice(Device):
    """Static dual CAN-FD SKU (0/3); ``legacy`` exposes endpoint 0 only.

    Configuration, filters, E2E tables, bus state and statistics are independent
    of the selected UI channel. Physical presence is not controller health.
    """

    def __init__(self, host: str = "mock", port: int = 0, frame_rate: int = 400,
                 capability_mode: str = "device"):
        super().__init__(None)
        self.host = host
        self.port = port
        self.frame_rate = frame_rate
        self.capability_mode = capability_mode
        self.firmware_version = "0.4.5-mock"
        manifest = self._make_device_info(capability_mode != "legacy")
        self.device_info = manifest if capability_mode != "unknown" else None
        if capability_mode == "legacy":
            self.capabilities = self._legacy_capabilities()
        elif capability_mode == "unknown":
            self.capabilities = DeviceCapabilities()
        else:
            self.capabilities = DeviceCapabilities("device", True, self.device_info)
        self._tx_echo_capable = True
        self._rx_seq_capable = True
        self._mock_seq = 0
        self._mock_lock = threading.RLock()
        self._thread: Optional[threading.Thread] = None
        self._t0 = time.monotonic()
        channels = [ep.endpoint_id for ep in manifest.present_endpoints]
        self._configs = {ch: bstp.CanFdConfig(channel=ch) for ch in channels}
        self._bus_enabled = {ch: True for ch in channels}
        self._fw_stats = {
            ch: Stat(channel=ch, clock_valid=True, tx_echo_drop=0,
                     rx_queue_drop=0, rx_queue_depth=0,
                     tx_echo_queue_depth=0, rx_overflow=0)
            for ch in channels}
        for ch in channels:
            self.stats_by_channel.setdefault(ch, Stat(channel=ch))
            self.channel_counters.setdefault(ch, Counters())
            self.rates_by_channel.setdefault(ch, (0.0, 0.0))
        self._hw_filters: Dict[int, List[bstp.FilterEntry]] = {}
        self._e2e_tables: Dict[int, List[bytes]] = {}
        self._paused = set()
        self._extra: List[Frame] = []
        self._traffic = [(i, n, fd, i > 0x7FF) for i, n, fd in _DEFAULT_TRAFFIC]

    @property
    def description(self) -> str:
        return "Mock dual CAN-FD" if self.capability_mode != "legacy" else "Mock CAN-FD"

    @staticmethod
    def _make_device_info(dual: bool = True) -> bstp.DeviceInfo:
        modes = (bstp.EndpointMode.CLASSIC | bstp.EndpointMode.FD |
                 bstp.EndpointMode.ISO | bstp.EndpointMode.NON_ISO |
                 bstp.EndpointMode.BRS | bstp.EndpointMode.LISTEN_ONLY |
                 bstp.EndpointMode.LOOPBACK)
        endpoints = {}
        for channel in range(Chn.ENDPOINT_COUNT):
            present = channel == Chn.CANFD_1 or (dual and channel == Chn.CANFD_2)
            is_fd = channel in (Chn.CANFD_1, Chn.CANFD_2)
            is_eth = channel == Chn.ETH
            endpoints[channel] = bstp.EndpointInfo(
                channel, bstp.EndpointBus.ETHERNET if is_eth else bstp.EndpointBus.CAN,
                present, modes if is_fd else (0 if is_eth else bstp.EndpointMode.CLASSIC),
                0 if is_eth else 1000, 8000 if is_fd else 0,
                0x3F if present else 0, bstp.CHANNEL_NAMES[channel])
        return bstp.DeviceInfo(
            model="BusSpy Mock", hw_version="BSP-HW-0.2.0",
            hw_profile="mock dual MCP CAN-FD" if dual else "mock single CAN-FD",
            serial="MOCK00000001", firmware="0.4.5-mock",
            power_policy="no-sleep", endpoints=endpoints)

    def load_traffic(self, messages, limit: int = 40):
        traffic = []
        for info in messages[:limit]:
            size = max(1, min(64, info.length))
            traffic.append((info.frame_id, size, bool(info.is_fd or size > 8),
                            bool(info.is_extended)))
        if traffic:
            self._traffic = traffic

    def connect(self) -> bool:
        if self.connected:
            return True
        self._stop.clear()
        self._connection_generation += 1
        self._invalidate_pending()
        self._t0 = time.monotonic()
        self._rate_baselines.clear()
        self.connected = True
        for channel, stat in self._fw_stats.items():
            stat.link_up = self._bus_enabled[channel]
        self._emit_stat()
        self._thread = threading.Thread(target=self._loop, name="mock-dev", daemon=True)
        self._thread.start()
        logger.info("模拟设备已启动（%d 帧/秒）", self.frame_rate)
        return True

    def disconnect(self):
        self._stop.set()
        self.connected = False
        self._invalidate_pending()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)

    def _reset_channel_state(self, channel: int):
        removed = {slot_id for slot_id, slot in self._cyc_slots.items()
                   if slot.frame.chn == channel}
        super()._reset_channel_state(channel)
        self._paused.difference_update(removed)

    def _reply(self, request: Packet, kind: int, payload: bytes):
        self._dispatch(Packet(kind, request.seq, payload=payload))

    def _config_info(self, channel: int) -> bstp.CfgInfo:
        config = self._configs[channel]
        return bstp.CfgInfo(
            capabilities=0x3FFF, ctrl_type=config.ctrl_type,
            ctrl_mode=config.ctrl_mode, timing_mode=config.timing_mode,
            sample_point=config.sample_point, tdc_mode=config.tdc_mode,
            tdc_offset=config.tdc_offset,
            filter_count=len(self._hw_filters.get(channel, [])),
            opt_flags=config.opt_flags, arb_kbps=config.arb_kbps,
            data_kbps=config.data_kbps, arb_nbcfg=config.arb_nbcfg,
            data_nbcfg=config.data_nbcfg, channel=channel)

    def _send(self, packet: Packet) -> bool:
        # Synchronous local responses deliberately exercise sequence correlation.
        with self._mock_lock:
            kind, payload = packet.msg_type, packet.payload
            if kind == MsgType.GET_DEVICE_INFO:
                if self.capability_mode != "unknown":
                    self._reply(packet, MsgType.DEVICE_INFO, self.device_info.encode())
            elif kind == MsgType.STAT:
                channel = payload[0] if payload else Chn.CANFD_1
                if channel not in self._fw_stats:
                    return False
                self._emit_stat(channel, packet.seq)
            elif kind == MsgType.CFG_GET:
                channel = payload[0] if payload else Chn.CANFD_1
                if not self._endpoint_allowed(channel):
                    return False
                self._reply(packet, MsgType.CFG_INFO, self._config_info(channel).encode())
            elif kind in (MsgType.CFG_SET, MsgType.CFG_CALIBRATE):
                values = struct.unpack_from(bstp.CFG_FMT, payload)
                channel = values[0]
                if not self._endpoint_allowed(channel):
                    return False
                config = bstp.CanFdConfig(*values)
                (config.ctrl_type, config.ctrl_mode, config.timing_mode,
                 config.opt_flags, config.arb_nbcfg, config.data_nbcfg,
                 _reserved) = struct.unpack_from(bstp.CFG_EXT_FMT, payload, 16)
                recommended = -1
                if kind == MsgType.CFG_CALIBRATE:
                    config.tdc_mode = bstp.TdcMode.MANUAL
                    config.tdc_offset = recommended = 0
                self._configs[channel] = config
                ack = bytearray(struct.pack(
                    bstp.CFG_ACK_FMT, 0, config.tdc_mode, config.tdc_offset,
                    config.sample_point, config.arb_kbps, config.data_kbps, recommended))
                ack[13] = channel
                ack.extend(struct.pack(
                    bstp.CFG_ACK_EXT_FMT, config.ctrl_type, config.ctrl_mode,
                    len(self._hw_filters.get(channel, [])), config.opt_flags,
                    config.arb_nbcfg, config.data_nbcfg))
                self._reply(packet, MsgType.CFG_ACK, bytes(ack))
            elif kind == MsgType.TX_FRAME:
                frames = packet.frames()
                accepted = [frame for frame in frames
                            if self._endpoint_allowed(frame.chn) and
                            self._bus_enabled[frame.chn]]
                self._extra.extend(replace(frame, tx=True, ts_us=self._now_us())
                                   for frame in accepted)
                if packet.flags & bstp.HDR_FLAG_ACK_REQ:
                    failed = len(frames) - len(accepted)
                    first_error = next((i for i, frame in enumerate(frames)
                                        if not self._bus_enabled.get(frame.chn, False)),
                                       0xFFFFFFFF)
                    self._reply(packet, MsgType.TX_ACK, struct.pack(
                        "<BBHII", len(accepted), failed, 0, first_error, int(failed > 0)))
            elif kind == MsgType.FILTER_SET:
                action, target, count, channel = struct.unpack_from("<BBBB", payload)
                if not self._endpoint_allowed(channel):
                    return False
                if target == bstp.FilterTarget.HARDWARE:
                    entries = []
                    for index in range(count):
                        can_id, mask, flags = struct.unpack_from("<IIB3x", payload, 4 + index * 12)
                        entries.append(bstp.FilterEntry(can_id, mask, bool(flags & 1),
                                                        bool(flags & 2), bool(flags & 4)))
                    table = self._hw_filters.setdefault(channel, [])
                    if action == bstp.FilterAction.CLEAR:
                        table.clear()
                    elif action == bstp.FilterAction.DELETE:
                        ids = {entry.can_id for entry in entries}
                        table[:] = [entry for entry in table if entry.can_id not in ids]
                    else:
                        table.extend(entries)
            elif kind == MsgType.E2E_SET:
                count, channel = payload[:2]
                if not self._endpoint_allowed(channel):
                    return False
                self._e2e_tables[channel] = [payload[4 + i * 16:20 + i * 16]
                                             for i in range(count)]
            elif kind == MsgType.CYC_SET:
                offset = 0
                while offset < len(payload):
                    period, slot_id, _e2e, _precise, _flags, op = struct.unpack_from(
                        bstp.CYC_FMT, payload, offset)
                    frame, offset = Frame.decode(memoryview(payload), offset + bstp.CYC_HDR_SIZE)
                    if not self._endpoint_allowed(frame.chn):
                        return False
                    if op == bstp.CycOp.PAUSE:
                        self._paused.add(slot_id)
                    elif op in (bstp.CycOp.RESUME, bstp.CycOp.DELETE) or not period:
                        self._paused.discard(slot_id)
            elif kind == MsgType.CTRL:
                command, channel, arg = struct.unpack_from("<BBH", payload)
                scoped = command in (Ctrl.BUS_ON, Ctrl.BUS_OFF, Ctrl.RESET)
                if scoped and not self._endpoint_allowed(channel):
                    return False
                if command in (Ctrl.BUS_ON, Ctrl.BUS_OFF):
                    self._bus_enabled[channel] = command == Ctrl.BUS_ON
                    self._fw_stats[channel].link_up = command == Ctrl.BUS_ON
                elif command == Ctrl.RESET:
                    old = self._fw_stats[channel]
                    self._fw_stats[channel] = Stat(
                        channel=channel, clock_valid=old.clock_valid,
                        link_up=old.link_up, wifi_up=old.wifi_up,
                        wifi_power_dbm=old.wifi_power_dbm,
                        tx_echo_drop=0, rx_queue_drop=0, rx_queue_depth=0,
                        tx_echo_queue_depth=0, rx_overflow=0)
                    self._extra[:] = [frame for frame in self._extra if frame.chn != channel]
                elif command in (Ctrl.WIFI_ON, Ctrl.WIFI_OFF, Ctrl.WIFI_POWER):
                    for stat in self._fw_stats.values():
                        if command == Ctrl.WIFI_POWER:
                            stat.wifi_power_dbm = max(2, min(20, arg))
                        else:
                            stat.wifi_up = command == Ctrl.WIFI_ON
                self._reply(packet, MsgType.CTRL_ACK, bytes((command, 0)))
                self._emit_stat(channel if scoped else None)
            return True

    def _now_us(self) -> int:
        return int((time.monotonic() - self._t0) * 1_000_000)

    def _deliver_frames(self, frames: List[Frame]):
        delivered = []
        for frame in frames:
            if not self._endpoint_allowed(frame.chn) or not self._bus_enabled[frame.chn]:
                continue
            stat = self._fw_stats[frame.chn]
            if frame.tx:
                stat.tx_frames += 1
                stat.tx_echo += 1
            else:
                stat.rx_frames += 1
                stat.rx_standard += int(not frame.ide)
                stat.rx_extended += int(frame.ide)
                stat.rx_remote += int(frame.rtr)
                stat.rx_fd += int(frame.fd)
                stat.rx_classic += int(not frame.fd)
                if not self._matches_filters(frame, self._hw_filters.get(frame.chn, [])):
                    continue
            delivered.append(frame)
        for packet in bstp.pack_frames(delivered, MsgType.RX_FRAME):
            self._mock_seq = (self._mock_seq + 1) & 0xFFFF
            packet.seq = self._mock_seq
            self.counters.rx_packets += 1
            self._dispatch(packet)

    def _loop(self):
        tick = 0.05
        per_batch = max(0, int(self.frame_rate * tick))
        phase: Dict[int, float] = {}
        next_stat = time.monotonic() + 1.0
        while not self._stop.is_set():
            with self._mock_lock:
                now_us = self._now_us()
                elapsed_s = now_us / 1e6
                channels = [ch for ch in self.capabilities.available_channels
                            if self.capabilities.is_can(ch)]
                batch = []
                for index in range(per_batch if channels else 0):
                    can_id, size, is_fd, is_ext = self._traffic[index % len(self._traffic)]
                    wave = int((math.sin(elapsed_s * 0.8 + can_id * 0.01) * 0.5 + 0.5) * 255)
                    data = bytearray(random.getrandbits(8) for _ in range(size))
                    data[0] = wave
                    batch.append(Frame(
                        can_id=can_id, data=bytes(data), chn=channels[index % len(channels)],
                        ts_us=now_us + index * 120, fd=is_fd, brs=is_fd, ide=is_ext))
                for slot in list(self._cyc_slots.values()):
                    if (not slot.period_us or slot.slot_id in self._paused or
                            not self._bus_enabled.get(slot.frame.chn, False)):
                        continue
                    if elapsed_s - phase.get(slot.slot_id, 0.0) >= slot.period_us / 1e6:
                        phase[slot.slot_id] = elapsed_s
                        batch.append(replace(slot.frame, ts_us=now_us, tx=True))
                batch.extend(self._extra)
                self._extra.clear()
                self._deliver_frames(batch)
                if time.monotonic() >= next_stat:
                    next_stat += 1.0
                    self._emit_stat()
            self._stop.wait(tick)

    def _emit_stat(self, channel: Optional[int] = None, seq: int = 0):
        channels = [channel] if channel is not None else [
            ch for ch in self.capabilities.available_channels if self.capabilities.is_can(ch)]
        for ch in channels:
            stat = self._fw_stats[ch]
            stat.uptime_us = self._now_us()
            stat.cyc_slots_active = sum(1 for slot in self._cyc_slots.values()
                                        if slot.frame.chn == ch and slot.period_us
                                        and slot.slot_id not in self._paused)
            stat.jitter_p99_us = random.randint(20, 80)
            stat.bus_load_permille = random.randint(250, 480) if self._bus_enabled[ch] else 0
            stat.peak_load_permille = max(stat.peak_load_permille, stat.bus_load_permille)
            self._dispatch(Packet(MsgType.STAT, seq, payload=stat.encode()))
