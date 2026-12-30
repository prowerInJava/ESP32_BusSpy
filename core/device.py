#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :device.py
@Description  :ESP32-BusSpyTool 设备会话

职责：收发线程、周期槽管理、状态轮询、帧分发给订阅者。
物理链路由 core.transport 负责（USB CDC / UDP），本层不碰 socket 或串口。
不碰界面、不 import ui —— 无 X 的机器上也要能用。

通道模型（见 bstp.Chn）：
    0  CAN-FD 1       MCP2518FD（legacy 与 dual SKU）
    1  CAN 2.0B 1     预留，计划由 ESP32-S3 TWAI 实现
    2  ETH             以太网侧信号，经 W5500 与被测 ECU 直接收发
    3  CAN-FD 2       第二路 MCP2518FD（dual SKU）
    4  CAN 2.0B 2     预留
    5  CAN 2.0B 3     预留

时间戳一律用帧里的 ts_us（固件侧 MCP2518FD 硬件 TBC），**不用上位机收包时刻** ——
所以即使链路走 Wi-Fi 有抖动，时序判定依然可信。
"""
import threading
import time
from dataclasses import dataclass, field, replace
from typing import Callable, Dict, List, Optional, Tuple

from BusSpyTool.core import bstp
from BusSpyTool.core.bstp import Chn, Ctrl, Frame, MsgType, Packet, Stat
from BusSpyTool.core.transport import SerialTransport, Transport, UdpTransport
from BusSpyTool.utils.logger import logger


@dataclass
class Counters:
    """上位机侧统计。与固件 STAT 分开 —— 两边对不上本身就是有用的信号
    （说明链路丢包）。"""
    rx_frames: int = 0
    tx_frames: int = 0
    rx_packets: int = 0
    bad_packets: int = 0
    seq_gaps: int = 0


@dataclass
class DeviceCapabilities:
    """Hardware endpoint manifest negotiated from DEVICE_INFO.

    ``source`` is part of the contract:
      - ``device``  : device answered GET_DEVICE_INFO (confirmed)
      - ``legacy``  : old firmware without the feature; only the verified
                      single CAN-FD 1 profile is enabled, marked unconfirmed
      - ``unknown`` : feature advertised but no valid answer; diagnostics only,
                      transmit/configure must stay disabled
    """
    source: str = "unknown"
    confirmed: bool = False
    info: Optional[bstp.DeviceInfo] = None

    @property
    def present_endpoints(self) -> List[bstp.EndpointInfo]:
        return self.info.present_endpoints if self.info else []

    @property
    def available_channels(self) -> List[int]:
        if self.source == "legacy":
            return [Chn.CANFD_1]
        if self.source != "device":
            return []
        return [endpoint.endpoint_id for endpoint in self.present_endpoints]

    def is_present(self, chn: int) -> bool:
        if self.source == "legacy":
            return chn == Chn.CANFD_1
        if self.source != "device" or self.info is None:
            return False
        endpoint = self.info.endpoint(chn)
        return bool(endpoint and endpoint.present)

    def is_can(self, chn: int) -> bool:
        if self.source == "legacy":
            return chn == Chn.CANFD_1
        if self.source != "device":
            return False
        endpoint = self.info.endpoint(chn) if self.info else None
        return bool(endpoint and endpoint.present and
                    endpoint.bus_type == bstp.EndpointBus.CAN)

    def can_tx(self, chn: int) -> bool:
        return self.source != "unknown" and self.is_can(chn)

    def can_configure(self, chn: int) -> bool:
        return self.can_tx(chn)

    def label(self, chn: int) -> str:
        endpoint = self.info.endpoint(chn) if self.info else None
        if endpoint and endpoint.label:
            return endpoint.label
        return bstp.CHANNEL_NAMES.get(chn, str(chn))

    @property
    def hardware_text(self) -> str:
        if self.info and self.info.hw_version:
            return self.info.hw_version
        return "-"

    @property
    def power_policy_text(self) -> str:
        policy = self.info.power_policy if self.info else ""
        if policy == "auto-sleep":
            return "自动深睡"
        if policy == "no-sleep":
            return "免深睡"
        return "电源策略未知"

    @property
    def source_text(self) -> str:
        if self.source == "device":
            return "设备确认"
        if self.source == "legacy":
            return "兼容模式（未由设备确认）"
        return "未知 profile（仅诊断）"


@dataclass
class _PendingReply:
    kind: int
    channel: Optional[int] = None
    command: Optional[int] = None
    expires: Optional[float] = None
    generation: int = 0
    event: threading.Event = field(default_factory=threading.Event)
    response: object = None


class Device:
    """一台 ESP32-BusSpyTool 的会话。

    线程模型：一个接收线程 + 一个状态轮询线程，都是 daemon。
    listener 在接收线程里被调用，**不要在 listener 里直接碰 Tk 控件** ——
    UI 侧应把帧丢进队列，由 after() 消费。
    """

    def __init__(self, transport: Transport):
        self.transport = transport
        self._rx_thread: Optional[threading.Thread] = None
        self._stat_thread: Optional[threading.Thread] = None
        self._stop = threading.Event()
        self._seq = 0
        self._seq_lock = threading.RLock()
        self._reserved_seqs = set()
        self._pending: Dict[int, _PendingReply] = {}
        self._stale_seqs: Dict[int, float] = {}
        self._connection_generation = 0
        self._send_lock = threading.Lock()
        self._last_rx_seq: Optional[int] = None

        self.connected = False
        self.counters = Counters()
        self.selected_channel = Chn.CANFD_1
        self.stat: Stat = Stat()
        self.stats_by_channel: Dict[int, Stat] = {Chn.CANFD_1: self.stat}
        self.stat_received_at: Dict[int, float] = {}
        self.channel_counters: Dict[int, Counters] = {Chn.CANFD_1: Counters()}
        self.rates_by_channel: Dict[int, Tuple[float, float]] = {}
        self._rate_baselines: Dict[int, Stat] = {}
        self._listeners: List[Callable[[List[Frame]], None]] = []
        self._stat_listeners: List[Callable[[Stat], None]] = []
        self._config_listeners: List[Callable[[bstp.ConfigAck], None]] = []
        self._cfg_info_listeners: List[Callable[[bstp.CfgInfo], None]] = []
        self.cfg_info: Optional[bstp.CfgInfo] = None
        self.configs_by_channel: Dict[int, bstp.CfgInfo] = {}
        self.config_acks_by_channel: Dict[int, bstp.ConfigAck] = {}
        self._device_info_listeners: List[Callable[[bstp.DeviceInfo], None]] = []
        self._sw_filters: Dict[int, List[bstp.FilterEntry]] = {}
        self.filtered_frames = 0
        self._wait_lock = threading.Lock()
        self._wait_event = threading.Event()
        self._wait_frames: List[Frame] = []
        self._wait_id: Optional[int] = None
        self._wait_channel: Optional[int] = None
        self._wait_ext: Optional[bool] = None
        self.rx_fps = 0.0
        self.tx_fps = 0.0
        self._device_info_capable = False
        self.device_info: Optional[bstp.DeviceInfo] = None
        self.capabilities = DeviceCapabilities()
        self._rx_seq_capable = False
        self._tx_echo_capable = False
        self.firmware_version: Optional[str] = None
        self.last_ctrl_ack: Optional[Tuple[int, int]] = None
        self._cyc_slots: Dict[int, bstp.CycSlot] = {}
        self._next_slot = 0

    # ---------- 工厂 ----------

    @classmethod
    def over_usb(cls, port: str, baudrate: int = 115200) -> "Device":
        return cls(SerialTransport(port, baudrate))

    @classmethod
    def over_udp(cls, host: str, port: int = 8000) -> "Device":
        return cls(UdpTransport(host, port))

    @property
    def description(self) -> str:
        return self.transport.description

    # ---------- 生命周期 ----------

    def connect(self) -> bool:
        if self.connected:
            return True
        if not self.transport.open():
            return False

        self._stop.clear()
        self._connection_generation += 1
        self._invalidate_pending()
        self._last_rx_seq = None
        self._rx_seq_capable = False
        self._tx_echo_capable = False
        self._device_info_capable = False
        self.device_info = None
        self.capabilities = DeviceCapabilities()
        self.last_ctrl_ack = None
        self._rate_baselines.clear()
        self.rates_by_channel.clear()
        self.stats_by_channel.clear()
        self.stat_received_at.clear()
        self.stat = Stat()
        self.stats_by_channel[Chn.CANFD_1] = self.stat
        self.rx_fps = self.tx_fps = 0.0
        self.connected = True

        self._rx_thread = threading.Thread(target=self._rx_loop, name="bstp-rx", daemon=True)
        self._rx_thread.start()
        self._stat_thread = threading.Thread(target=self._stat_loop, name="bstp-stat", daemon=True)
        self._stat_thread.start()

        if self._request(MsgType.HELLO, b"", MsgType.HELLO_ACK, 1.5) is None:
            version = getattr(self.transport, "version_error", None)
            if version is not None:
                logger.error("协议主版本不兼容：设备 BSTP v%s，本程序 v%s（%s）",
                             version, bstp.VERSION, self.transport.description)
            else:
                logger.error("设备未响应 HELLO：%s", self.transport.description)
            self._stop.set()
            self.connected = False
            for thread in (self._rx_thread, self._stat_thread):
                if thread and thread.is_alive():
                    thread.join(timeout=0.5)
            self.transport.close()
            return False
        self._resolve_capabilities()
        logger.info("已连接 %s", self.transport.description)
        return True

    def _legacy_capabilities(self) -> DeviceCapabilities:
        info = bstp.DeviceInfo(
            model="BusSpy (legacy)",
            hw_profile="legacy single CAN-FD profile",
            endpoints={Chn.CANFD_1: bstp.EndpointInfo(
                endpoint_id=Chn.CANFD_1, bus_type=bstp.EndpointBus.CAN,
                present=True,
                mode_bits=(bstp.EndpointMode.CLASSIC | bstp.EndpointMode.FD |
                           bstp.EndpointMode.BRS),
                max_arb_kbps=1000, max_data_kbps=8000,
                feature_bits=(bstp.EndpointFeature.HW_FILTER |
                              bstp.EndpointFeature.TIMESTAMP),
                label=bstp.CHANNEL_NAMES[Chn.CANFD_1])})
        return DeviceCapabilities(source="legacy", confirmed=False, info=info)

    def _resolve_capabilities(self):
        self.device_info = None
        if not self._device_info_capable:
            self.capabilities = self._legacy_capabilities()
            logger.warning("设备未上报 DEVICE_INFO，按单路 CAN-FD 兼容配置运行"
                           "（硬件能力未由设备确认）")
            return
        info = self.get_device_info(timeout=1.0)
        if info is None:
            self.capabilities = DeviceCapabilities(source="unknown")
            logger.error("设备声明 DEVICE_INFO 能力但未返回有效清单；"
                         "发送/配置已禁用，仅保留诊断")
            return
        self.device_info = info
        self.capabilities = DeviceCapabilities(source="device", confirmed=True,
                                               info=info)
        for channel in self.capabilities.available_channels:
            if self.capabilities.is_can(channel):
                self.channel_counters.setdefault(channel, Counters())
                self.stats_by_channel.setdefault(channel, Stat(channel=channel))
                self.rates_by_channel.setdefault(channel, (0.0, 0.0))
        logger.info("设备能力：%s / %s / %d 个 present 端点 / %s",
                    info.model or "?", info.hw_version or "?",
                    len(info.present_endpoints), self.capabilities.power_policy_text)

    def disconnect(self):
        if not self.connected:
            return
        self._stop.set()
        self.connected = False
        for thread in (self._rx_thread, self._stat_thread):
            if thread and thread.is_alive():
                thread.join(timeout=1.5)
        self.transport.close()
        self._invalidate_pending()
        logger.info("已断开 %s", self.transport.description)

    # ---------- 订阅 ----------

    def add_listener(self, callback: Callable[[List[Frame]], None]):
        self._listeners.append(callback)

    def add_stat_listener(self, callback: Callable[[Stat], None]):
        self._stat_listeners.append(callback)

    def add_config_listener(self, callback: Callable[[bstp.ConfigAck], None]):
        self._config_listeners.append(callback)

    def add_cfg_info_listener(self, callback: Callable[[bstp.CfgInfo], None]):
        self._cfg_info_listeners.append(callback)

    def add_device_info_listener(
            self, callback: Callable[[bstp.DeviceInfo], None]):
        self._device_info_listeners.append(callback)

    # ---------- CAN-FD / TDC 配置 ----------

    def set_canfd_config(self, config: bstp.CanFdConfig,
                         timeout: float = 2.0) -> Optional[bstp.ConfigAck]:
        """下发 CFG_SET 并等待 CFG_ACK。超时返回 None。"""
        if not self._endpoint_allowed(config.channel):
            logger.warning("endpoint %d 未装配，拒绝配置", config.channel)
            return None
        return self._request(MsgType.CFG_SET, config.encode(),
                             MsgType.CFG_ACK, timeout, config.channel)

    def set_config(self, config: bstp.CanFdConfig,
                   timeout: float = 2.0) -> Optional[bstp.ConfigAck]:
        return self.set_canfd_config(config, timeout)

    def calibrate_tdc(self, config: Optional[bstp.CanFdConfig] = None,
                      timeout: float = 60.0) -> Optional[bstp.ConfigAck]:
        """让固件扫 TDC 偏移并返回建议值。"""
        config = config or bstp.CanFdConfig()
        if not self._endpoint_allowed(config.channel):
            return None
        return self._request(MsgType.CFG_CALIBRATE, config.encode(),
                             MsgType.CFG_ACK, timeout, config.channel)

    def get_device_info(self,
                        timeout: float = 1.0) -> Optional[bstp.DeviceInfo]:
        """GET_DEVICE_INFO：读取型号/硬件 profile/序列号/端点清单。"""
        return self._request(MsgType.GET_DEVICE_INFO, b"",
                             MsgType.DEVICE_INFO, timeout)

    def get_config(self, channel: int = 0,
                   timeout: float = 1.5) -> Optional[bstp.CfgInfo]:
        """CFG_GET：读回控制器类型/模式/位时序/过滤器数量。"""
        if not self._endpoint_allowed(channel):
            return None
        return self._request(MsgType.CFG_GET, bstp.cfg_get_packet(channel).payload,
                             MsgType.CFG_INFO, timeout, channel)

    # ---------- 发送 ----------

    def _take_seq(self) -> int:
        with self._seq_lock:
            now = time.monotonic()
            for seq, stale_until in list(self._stale_seqs.items()):
                if stale_until <= now:
                    self._stale_seqs.pop(seq, None)
                    self._reserved_seqs.discard(seq)
            for seq, pending in list(self._pending.items()):
                if pending.expires is not None and pending.expires <= now:
                    self._release_seq(seq, pending)
            for _ in range(0x10000):
                self._seq = (self._seq + 1) & 0xFFFF
                if self._seq not in self._reserved_seqs:
                    return self._seq
            raise RuntimeError("all BSTP request sequences are reserved")

    def _new_pending(self, kind: int, channel: Optional[int] = None,
                     command: Optional[int] = None,
                     expires: Optional[float] = None):
        with self._seq_lock:
            seq = self._take_seq()
            pending = _PendingReply(kind, channel, command, expires,
                                    self._connection_generation)
            self._reserved_seqs.add(seq)
            self._pending[seq] = pending
            return seq, pending

    def _release_seq(self, seq: int, pending: Optional[_PendingReply] = None):
        with self._seq_lock:
            if pending is not None and self._pending.get(seq) is not pending:
                return
            self._pending.pop(seq, None)
            if seq not in self._stale_seqs:
                self._reserved_seqs.discard(seq)

    def _invalidate_pending(self):
        with self._seq_lock:
            now = time.monotonic()
            for seq, pending in self._pending.items():
                pending.event.set()
                self._stale_seqs[seq] = pending.expires or now + 60.0
            self._pending.clear()

    def _accept_reply(self, packet: Packet, response) -> Optional[_PendingReply]:
        with self._seq_lock:
            now = time.monotonic()
            stale_until = self._stale_seqs.get(packet.seq)
            if stale_until is not None:
                if stale_until > now:
                    return None
                self._stale_seqs.pop(packet.seq, None)
                self._reserved_seqs.discard(packet.seq)
            pending = self._pending.get(packet.seq)
            if (pending is None or pending.kind != packet.msg_type or
                    pending.generation != self._connection_generation or
                    pending.response is not None or
                    (pending.expires is not None and pending.expires <= now)):
                return None
            if pending.command is not None and response[0] != pending.command:
                return None
            # Reserved bytes are zero on legacy firmware. The request, not
            # the last selected UI channel or a reserved byte, owns the reply.
            if pending.channel is not None and hasattr(response, "channel"):
                response.channel = pending.channel
            pending.response = response
            pending.event.set()
            return pending

    def _request(self, kind: int, payload: bytes, reply: int,
                 timeout: float, channel: Optional[int] = None,
                 command: Optional[int] = None):
        seq, pending = self._new_pending(reply, channel, command,
                                         expires=time.monotonic() + timeout)
        try:
            if not self._send(Packet(kind, seq, payload=payload)):
                return None
            return pending.response if pending.event.wait(timeout) else None
        finally:
            self._release_seq(seq, pending)

    def _send(self, packet: Packet) -> bool:
        if len(packet.payload) > bstp.DEVICE_MAX_PAYLOAD:
            logger.warning("下发包 0x%02X 的负载 %d 字节超过固件上限 %d 字节，已拒绝发送",
                           packet.msg_type, len(packet.payload), bstp.DEVICE_MAX_PAYLOAD)
            return False
        with self._send_lock:
            return self.transport.send(packet)

    def _endpoint_allowed(self, chn: int) -> bool:
        """Unknown and absent endpoints are never valid mutation targets."""
        return self.capabilities.can_tx(chn)

    @staticmethod
    def _valid_can_id(frame: Frame) -> bool:
        limit = 0x1FFFFFFF if frame.ide else 0x7FF
        return 0 <= frame.can_id <= limit

    def send_frames(self, frames: List[Frame], sync: bool = False,
                    timeout: float = 1.0) -> bool:
        """批量发帧。按固件负载上限自动切包。

        ``sync=True`` 时置包头 ACK_REQ 位并等待固件 TX_ACK（TOSUN
        ``transmit_canfd_sync`` 语义）。返回 True 表示所有帧都已进总线。
        """
        if not frames:
            return True
        for frame in frames:
            if not self._valid_can_id(frame):
                logger.warning("非法 CAN ID 0x%X（ide=%s），拒绝发送",
                               frame.can_id, frame.ide)
                return False
            if not self._endpoint_allowed(frame.chn):
                logger.warning("endpoint %d 未装配或不可发送，拒绝发送", frame.chn)
                return False
        packets = bstp.pack_frames(
            frames, MsgType.TX_FRAME,
            flags=bstp.HDR_FLAG_ACK_REQ if sync else 0)
        reservations = []
        deadline = time.monotonic() + timeout
        try:
            # Reserve every batch sequence before the first send, including
            # wraparound; concurrent configuration requests cannot reuse them.
            with self._seq_lock:
                for packet in packets:
                    seq, pending = self._new_pending(MsgType.TX_ACK,
                                                     expires=deadline)
                    packet.seq = seq
                    reservations.append((seq, pending))
            ok = True
            for packet in packets:
                ok = self._send(packet) and ok
            if not ok:
                return False
            if sync:
                for _seq, pending in reservations:
                    if not pending.event.wait(max(0.0, deadline - time.monotonic())):
                        return False
                    if not pending.response.ok:
                        return False
            # TX echoes and command accounting must not be counted twice.
            if not self._tx_echo_capable:
                self.counters.tx_frames += len(frames)
                for frame in frames:
                    self.channel_counters.setdefault(frame.chn, Counters()).tx_frames += 1
            return True
        finally:
            for seq, pending in reservations:
                self._release_seq(seq, pending)

    def send_frame(self, frame: Frame, sync: bool = False,
                   timeout: float = 1.0) -> bool:
        return self.send_frames([frame], sync=sync, timeout=timeout)

    def wait_for_frame(self, can_id: Optional[int] = None,
                       extended: Optional[bool] = None,
                       timeout: float = 2.0,
                       channel: Optional[int] = None) -> Optional[Frame]:
        """Wait for RX, optionally restricted to one physical endpoint."""
        if channel is not None and not self._endpoint_allowed(channel):
            return None
        with self._wait_lock:
            self._wait_frames.clear()
            self._wait_id = can_id
            self._wait_ext = extended
            self._wait_channel = channel
            self._wait_event.clear()
        if not self._wait_event.wait(timeout):
            return None
        with self._wait_lock:
            return self._wait_frames[0] if self._wait_frames else None

    # ---------- 周期发送 ----------

    def add_cyc(self, frame: Frame, period_us: int, precise: bool = False,
                e2e_cfg_idx: int = 0xFFFF,
                no_compensation: bool = False) -> int:
        """新增周期槽，返回 slot_id。周期调度在固件本地，不受链路抖动影响。

        ``no_compensation=True`` 对齐 TOSUN ``wo_compensation``：每帧从实际
        发送时刻重新起算周期，误差会累积；默认使用绝对时间补偿。
        """
        if not self._valid_can_id(frame):
            logger.warning("非法 CAN ID 0x%X，拒绝周期槽", frame.can_id)
            return -1
        if not self._endpoint_allowed(frame.chn):
            logger.warning("endpoint %d 未装配或不可发送，拒绝周期槽", frame.chn)
            return -1
        slot_id = self._next_slot
        self._next_slot += 1
        mode_flags = (bstp.CYC_FLAG_NO_COMPENSATION
                      if no_compensation else 0)
        slot = bstp.CycSlot(slot_id, frame, period_us, e2e_cfg_idx, precise,
                            mode_flags)
        if not self._push_cyc([slot]):
            return -1
        self._cyc_slots[slot_id] = slot
        return slot_id

    def update_cyc(self, slot_id: int, frame: Optional[Frame] = None,
                   period_us: Optional[int] = None) -> bool:
        """改槽。固件原地改、不重置 next_due_us —— 改值不扰乱相位。"""
        slot = self._cyc_slots.get(slot_id)
        if slot is None:
            return False
        replacement = frame if frame is not None else slot.frame
        if (replacement.chn != slot.frame.chn or
                not self._endpoint_allowed(replacement.chn) or
                not self._valid_can_id(replacement)):
            return False
        updated = replace(slot, frame=replacement,
                          period_us=slot.period_us if period_us is None else period_us)
        if not self._push_cyc([updated]):
            return False
        self._cyc_slots[slot_id] = updated
        return True

    def pause_cyc(self, slot_id: int) -> bool:
        """暂停周期槽，保留相位。"""
        return self._cyc_op(slot_id, bstp.CycOp.PAUSE)

    def resume_cyc(self, slot_id: int) -> bool:
        """恢复周期槽，按原相位网格推进到下一个未来时刻。"""
        return self._cyc_op(slot_id, bstp.CycOp.RESUME)

    def _cyc_op(self, slot_id: int, op: int) -> bool:
        slot = self._cyc_slots.get(slot_id)
        if slot is None:
            return False
        old = slot.op
        slot.op = op
        ok = self._push_cyc([slot])
        slot.op = old
        return ok

    def remove_cyc(self, slot_id: int) -> bool:
        slot = self._cyc_slots.get(slot_id)
        if slot is None:
            return False
        # period_us=0 also deletes on legacy firmware.
        if not self._push_cyc([replace(slot, period_us=0, op=bstp.CycOp.DELETE)]):
            return False
        self._cyc_slots.pop(slot_id, None)
        return True

    def clear_cyc(self, channel: Optional[int] = None):
        """Clear all slots, or only slots belonging to ``channel``."""
        slots = [replace(slot, period_us=0, op=bstp.CycOp.DELETE)
                 for slot in self._cyc_slots.values()
                 if channel is None or slot.frame.chn == channel]
        if slots and not self._push_cyc(slots):
            return False
        for slot in slots:
            self._cyc_slots.pop(slot.slot_id, None)
        return True

    @property
    def cyc_slots(self) -> List[bstp.CycSlot]:
        return list(self._cyc_slots.values())

    def _push_cyc(self, slots: List[bstp.CycSlot]) -> bool:
        if any(not self._endpoint_allowed(s.frame.chn) for s in slots):
            return False
        payload = b""
        for slot in slots:
            blob = slot.encode()
            if payload and len(payload) + len(blob) > bstp.DEVICE_MAX_PAYLOAD:
                if not self._send(Packet(MsgType.CYC_SET, self._take_seq(), payload=payload)):
                    return False
                payload = b""
            payload += blob
        return not payload or self._send(
            Packet(MsgType.CYC_SET, self._take_seq(), payload=payload))

    # ---------- 过滤 / 控制 ----------

    def set_filter(self, can_id: int, chn: int, action: int) -> bool:
        if not self._endpoint_allowed(chn):
            return False
        return self._send(bstp.filter_packet(can_id, chn, action, self._take_seq()))

    def clear_filters(self, chn: int = Chn.CANFD) -> bool:
        return self.set_filter(0, chn, 2)

    def set_filters(self, entries: List[bstp.FilterEntry],
                    target: int = bstp.FilterTarget.HARDWARE,
                    action: int = bstp.FilterAction.ADD,
                    channel: int = 0) -> bool:
        """下发过滤表。硬件路径写 MCP2518FD，软件路径由主机在分发前过滤。"""
        if not self._endpoint_allowed(channel):
            logger.warning("endpoint %d 未装配，拒绝过滤配置", channel)
            return False
        if not self._send(bstp.filters_packet(entries, action, target,
                                              self._take_seq(), channel)):
            return False
        if target == bstp.FilterTarget.SOFTWARE:
            table = self._sw_filters.setdefault(channel, [])
            if action == bstp.FilterAction.CLEAR:
                table.clear()
            elif action == bstp.FilterAction.DELETE:
                ids = {entry.can_id for entry in entries}
                table[:] = [entry for entry in table if entry.can_id not in ids]
            else:
                table.extend(entries)
        return True

    def clear_software_filters(self, channel: int = Chn.CANFD_1) -> bool:
        if not self._endpoint_allowed(channel):
            return False
        self._sw_filters.pop(channel, None)
        return True

    def upload_e2e(self, entries: List[bstp.E2EEntry], channel: int = 0) -> bool:
        """Upload a separate pre-TX E2E table for one CAN endpoint."""
        if not self._endpoint_allowed(channel):
            return False
        return self._send(bstp.e2e_packet(entries, self._take_seq(), channel))

    @staticmethod
    def _matches_filters(frame: Frame, entries: List[bstp.FilterEntry]) -> bool:
        if not entries:
            return True
        for entry in entries:
            if entry.pass_all:
                return True
            if (frame.can_id & entry.mask) != (entry.can_id & entry.mask):
                continue
            if entry.extended != frame.ide:
                continue
            if entry.rtr and not frame.rtr:
                continue
            if entry.fd and not frame.fd:
                continue
            return True
        return False

    def _passes_filter(self, frame: Frame) -> bool:
        return self._matches_filters(frame, self._sw_filters.get(frame.chn, []))

    def control(self, command: int, arg: int = 0, channel: int = 0) -> bool:
        scoped = command in (Ctrl.BUS_ON, Ctrl.BUS_OFF, Ctrl.RESET)
        if scoped and not self._endpoint_allowed(channel):
            return False
        seq, pending = self._new_pending(
            MsgType.CTRL_ACK, channel if scoped else None, command,
            time.monotonic() + 5.0)
        try:
            ok = self._send(bstp.ctrl_packet(command, arg, seq, channel))
        except Exception:
            self._release_seq(seq, pending)
            raise
        if not ok:
            self._release_seq(seq, pending)
        return ok

    def ctrl(self, command: int, arg: int = 0, channel: int = 0) -> bool:
        return self.control(command, arg, channel)

    def bus_on(self, channel: int = 0):
        return self.control(Ctrl.BUS_ON, channel=channel)

    def bus_off(self, channel: int = 0):
        return self.control(Ctrl.BUS_OFF, channel=channel)

    def reset(self, channel: int = 0):
        return self.control(Ctrl.RESET, channel=channel)

    def reset_to_baseline(self, timeout: float = 3.0) -> bool:
        if not self.connected:
            return False
        channels = [channel for channel in self.capabilities.available_channels
                    if self.capabilities.is_can(channel)]
        if not channels:
            return False

        def scoped_control(command, channel):
            return self._request(
                MsgType.CTRL, bstp.ctrl_packet(command, channel=channel).payload,
                MsgType.CTRL_ACK, timeout, channel=channel, command=command)

        ok = True
        for channel in channels:
            reply = scoped_control(Ctrl.BUS_OFF, channel)
            if reply is None or reply[1] != 0:
                logger.warning("baseline BUS_OFF failed channel=%d: %r", channel, reply)
                ok = False

            reply = scoped_control(Ctrl.RESET, channel)
            if reply is None or reply[1] != 0:
                logger.warning("baseline RESET failed channel=%d: %r", channel, reply)
                ok = False
            else:
                deadline = time.monotonic() + timeout
                while any(slot.frame.chn == channel
                          for slot in self._cyc_slots.values()):
                    if time.monotonic() >= deadline:
                        logger.warning(
                            "baseline host cyclic slots not cleared channel=%d",
                            channel)
                        ok = False
                        break
                    time.sleep(0.01)

            # RESET re-enables the controller; take it offline again so an
            # active bus cannot refill the queues while they are verified.
            reply = scoped_control(Ctrl.BUS_OFF, channel)
            if reply is None or reply[1] != 0:
                logger.warning("baseline BUS_OFF after reset failed channel=%d: %r",
                               channel, reply)
                ok = False

            if not self.clear_filters(channel):
                logger.warning("baseline filter clear failed channel=%d", channel)
                ok = False
            if not self.clear_software_filters(channel):
                logger.warning("baseline software filter clear failed channel=%d",
                               channel)
                ok = False
            info = self.get_config(channel, timeout)
            if info is None:
                logger.warning("baseline config read failed channel=%d", channel)
                ok = False
            else:
                config = bstp.CanFdConfig(
                    channel=channel, tdc_mode=info.tdc_mode,
                    tdc_offset=info.tdc_offset, sample_point=info.sample_point,
                    arb_kbps=info.arb_kbps, data_kbps=info.data_kbps,
                    ctrl_type=info.ctrl_type, ctrl_mode=bstp.CtrlMode.NORMAL,
                    timing_mode=info.timing_mode, opt_flags=info.opt_flags,
                    arb_nbcfg=info.arb_nbcfg, data_nbcfg=info.data_nbcfg)
                ack = self.set_config(config, timeout)
                if ack is None or ack.status != 0:
                    logger.warning("baseline Normal config failed channel=%d: %r",
                                   channel, ack)
                    ok = False
                else:
                    verified = self.get_config(channel, timeout)
                    if (verified is None or
                            verified.ctrl_mode != bstp.CtrlMode.NORMAL or
                            verified.filter_count != 0):
                        logger.warning("baseline config verify failed channel=%d: %r",
                                       channel, verified)
                        ok = False

            requested_at = time.monotonic()
            if not self.request_stat(channel):
                logger.warning("baseline STAT request failed channel=%d", channel)
                ok = False
            else:
                deadline = requested_at + timeout
                verified = False
                while time.monotonic() < deadline:
                    stat = self.stats_by_channel.get(channel)
                    received_at = self.stat_received_at.get(channel)
                    if (stat is not None and received_at is not None and
                            received_at >= requested_at and stat.uptime_us > 0 and
                            stat.cyc_slots_active == 0 and
                            stat.rx_queue_depth == 0 and
                            stat.tx_echo_queue_depth == 0):
                        verified = True
                        break
                    time.sleep(0.02)
                if not verified:
                    logger.warning("baseline STAT verify failed channel=%d: %r",
                                   channel, self.stats_by_channel.get(channel))
                    ok = False

        wifi_link = isinstance(self.transport, UdpTransport)
        wifi_ok = True
        if not wifi_link:
            wifi_ok = self.set_wifi_enabled(False)
            if not wifi_ok:
                logger.warning("baseline Wi-Fi off failed")

        for channel in channels:
            reply = scoped_control(Ctrl.BUS_ON, channel)
            if reply is None or reply[1] != 0:
                logger.warning("baseline BUS_ON failed channel=%d: %r", channel,
                               reply)
                ok = False

        if wifi_link:
            wifi_ok = self.set_wifi_enabled(False)
            if not wifi_ok:
                logger.warning("baseline Wi-Fi off failed")
        return ok and wifi_ok

    def _reset_channel_state(self, channel: int):
        for slot_id, slot in list(self._cyc_slots.items()):
            if slot.frame.chn == channel:
                self._cyc_slots.pop(slot_id, None)
        previous = self.channel_counters.get(channel, Counters())
        self.counters.rx_frames = max(0, self.counters.rx_frames - previous.rx_frames)
        self.counters.tx_frames = max(0, self.counters.tx_frames - previous.tx_frames)
        self.channel_counters[channel] = Counters()
        stat = self.stats_by_channel.get(channel, Stat(channel=channel))
        self.stats_by_channel[channel] = Stat(
            channel=channel, link_up=stat.link_up, wifi_up=stat.wifi_up,
            wifi_power_dbm=stat.wifi_power_dbm, clock_valid=stat.clock_valid)
        self._rate_baselines.pop(channel, None)
        self.rates_by_channel[channel] = (0.0, 0.0)
        if channel == Chn.CANFD_1:
            self.stat = self.stats_by_channel[channel]
            self.rx_fps = self.tx_fps = 0.0

    def set_wifi_enabled(self, enabled: bool) -> bool:
        command = Ctrl.WIFI_ON if enabled else Ctrl.WIFI_OFF
        reply = self._request(
            MsgType.CTRL, bstp.ctrl_packet(command).payload,
            MsgType.CTRL_ACK, 3.0, command=command)
        return bool(reply and reply[1] == 0)

    def set_wifi_power(self, dbm: int) -> bool:
        reply = self._request(
            MsgType.CTRL, bstp.ctrl_packet(Ctrl.WIFI_POWER, int(dbm)).payload,
            MsgType.CTRL_ACK, 2.0, command=Ctrl.WIFI_POWER)
        return bool(reply and reply[1] == 0)

    def enter_download_mode(self) -> bool:
        """Ask firmware to reboot into the ROM USB download mode."""
        return self.control(Ctrl.DOWNLOAD)

    # ---------- 接收 ----------

    def _rx_loop(self):
        while not self._stop.is_set():
            try:
                packets = self.transport.recv(timeout=0.2)
            except Exception as error:
                logger.warning("接收异常: %s", error)
                break
            for packet in packets:
                self.counters.rx_packets += 1
                self._dispatch(packet)
        # 把链路层统计并进来，UI 只看一处
        self.counters.bad_packets = getattr(self.transport, "bad_packets", 0)

    def _dispatch(self, packet: Packet):
        if packet.msg_type == MsgType.RX_FRAME:
            self._track_seq(packet.seq)
            try:
                frames = packet.frames()
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            rx_count = sum(1 for frame in frames if not frame.tx)
            tx_count = len(frames) - rx_count
            self.counters.rx_frames += rx_count
            if self._tx_echo_capable:
                self.counters.tx_frames += tx_count
            for channel in {frame.chn for frame in frames}:
                self.channel_counters.setdefault(channel, Counters()).rx_packets += 1
            delivered = []
            for frame in frames:
                counters = self.channel_counters.setdefault(frame.chn, Counters())
                if not frame.tx:
                    counters.rx_frames += 1
                elif self._tx_echo_capable:
                    counters.tx_frames += 1
                if not frame.tx and not self._passes_filter(frame):
                    self.filtered_frames += 1
                    continue
                delivered.append(frame)
                if not frame.tx:
                    self._buffer_wait_frame(frame)
            for callback in self._listeners:
                try:
                    callback(delivered)
                except Exception as error:
                    logger.debug("帧监听回调异常: %s", error)
        elif packet.msg_type == MsgType.STAT:
            try:
                stat = Stat.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            previous = self.stats_by_channel.get(stat.channel)
            if (previous is not None and previous.uptime_us != 0 and
                    stat.uptime_us < previous.uptime_us):
                return
            self._update_rates(stat)
            self.stats_by_channel[stat.channel] = stat
            self.stat_received_at[stat.channel] = time.monotonic()
            if stat.channel == Chn.CANFD_1:
                self.stat = stat
            for callback in self._stat_listeners:
                try:
                    callback(stat)
                except Exception as error:
                    logger.debug("状态监听回调异常: %s", error)
        elif packet.msg_type == MsgType.HELLO_ACK:
            payload = packet.payload
            self._rx_seq_capable = (
                len(payload) >= 2 and
                bool(payload[1] & bstp.HelloFlags.RX_SEQ))
            self._tx_echo_capable = (
                len(payload) >= 2 and
                bool(payload[1] & bstp.HelloFlags.TX_ECHO))
            self._device_info_capable = (
                len(payload) >= 2 and
                bool(payload[1] & bstp.HelloFlags.DEVICE_INFO))
            if len(payload) > 4:
                raw = bytes(payload[4:]).split(b"\x00", 1)[0]
                if raw:
                    self.firmware_version = raw.decode("utf-8", "replace")
            self._accept_reply(packet, payload)
        elif packet.msg_type == MsgType.CTRL_ACK:
            if len(packet.payload) >= 2:
                command, status = packet.payload[0], packet.payload[1]
                self.last_ctrl_ack = (command, status)
                pending = self._accept_reply(packet, (command, status))
                if pending is None:
                    return
                self._release_seq(packet.seq, pending)
                if status != 0:
                    logger.warning("设备控制命令 %u 失败: status=%u",
                                   command, status)
                elif command == Ctrl.RESET:
                    self._reset_channel_state(pending.channel)
                    # Dual endpoints share the packet sequence stream. A
                    # channel reset must not reset the other port's baseline.
                    if self.capabilities.source == "legacy":
                        self._last_rx_seq = None
        elif packet.msg_type == MsgType.CFG_ACK:
            try:
                ack = bstp.ConfigAck.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            if self._accept_reply(packet, ack) is None:
                return
            self.config_acks_by_channel[ack.channel] = ack
            for callback in self._config_listeners:
                try:
                    callback(ack)
                except Exception as error:
                    logger.debug("配置监听回调异常: %s", error)
        elif packet.msg_type == MsgType.DEVICE_INFO:
            try:
                info = bstp.DeviceInfo.decode(packet.payload)
            except bstp.BstpError as error:
                logger.warning("DEVICE_INFO 解析失败: %s", error)
                self.counters.bad_packets += 1
                return
            self.device_info = info
            self._accept_reply(packet, info)
            for callback in self._device_info_listeners:
                try:
                    callback(info)
                except Exception as error:
                    logger.debug("设备信息回调异常: %s", error)
        elif packet.msg_type == MsgType.CFG_INFO:
            try:
                info = bstp.CfgInfo.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            if self._accept_reply(packet, info) is None:
                return
            self.configs_by_channel[info.channel] = info
            if info.channel == Chn.CANFD_1:
                self.cfg_info = info
            for callback in self._cfg_info_listeners:
                try:
                    callback(info)
                except Exception as error:
                    logger.debug("配置读回回调异常: %s", error)
        elif packet.msg_type == MsgType.TX_ACK:
            try:
                ack = bstp.TxAck.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            self._accept_reply(packet, ack)
        elif packet.msg_type == MsgType.ERROR:
            logger.warning("设备报错: %s", packet.payload[:120])

    def _track_seq(self, seq: int):
        # Old firmware hard-codes seq=0; only newer firmware advertises the
        # RX_SEQ feature bit in HELLO_ACK.
        if not self._rx_seq_capable:
            return
        if self._last_rx_seq is not None:
            expected = (self._last_rx_seq + 1) & 0xFFFF
            if seq != expected:
                self.counters.seq_gaps += 1
        self._last_rx_seq = seq

    def _wait_matches(self, frame: Frame) -> bool:
        can_id = getattr(self, "_wait_id", None)
        extended = getattr(self, "_wait_ext", None)
        if can_id is not None and frame.can_id != can_id:
            return False
        if extended is not None and frame.ide != extended:
            return False
        if self._wait_channel is not None and frame.chn != self._wait_channel:
            return False
        return True

    def _buffer_wait_frame(self, frame: Frame) -> None:
        with self._wait_lock:
            if not self._wait_event.is_set() and self._wait_matches(frame):
                self._wait_frames.append(frame)
                self._wait_event.set()

    def _update_rates(self, stat: Stat) -> None:
        previous = self._rate_baselines.get(stat.channel)
        rates = self.rates_by_channel.get(stat.channel, (0.0, 0.0))
        if previous is None or stat.uptime_us < previous.uptime_us:
            rates = (0.0, 0.0)
        elif stat.rx_frames < previous.rx_frames or stat.tx_frames < previous.tx_frames:
            rates = (0.0, 0.0)
        elif stat.uptime_us > previous.uptime_us:
            elapsed = (stat.uptime_us - previous.uptime_us) / 1_000_000.0
            rates = ((stat.rx_frames - previous.rx_frames) / elapsed,
                     (stat.tx_frames - previous.tx_frames) / elapsed)
        self._rate_baselines[stat.channel] = replace(stat)
        self.rates_by_channel[stat.channel] = rates
        if stat.channel == Chn.CANFD_1:
            self.rx_fps, self.tx_fps = rates

    def request_stat(self, channel: int = Chn.CANFD_1) -> bool:
        # Unknown hardware still permits the original diagnostic STAT request.
        if not self._endpoint_allowed(channel) and not (
                self.capabilities.source == "unknown" and channel == Chn.CANFD_1):
            return False
        return self._send(bstp.stat_packet(channel, self._take_seq()))

    def stat_age(self, channel: int) -> Optional[float]:
        received = self.stat_received_at.get(channel)
        return None if received is None else max(0.0, time.monotonic() - received)

    def stat_is_stale(self, channel: int, timeout: float = 3.0) -> bool:
        age = self.stat_age(channel)
        return age is None or age > timeout

    def _poll_stats(self):
        channels = [channel for channel in self.capabilities.available_channels
                    if self.capabilities.is_can(channel)]
        if self.capabilities.source == "unknown":
            channels = [Chn.CANFD_1]
        for channel in channels:
            self.request_stat(channel)

    def _stat_loop(self):
        while not self._stop.is_set():
            try:
                self._poll_stats()
            except Exception as error:
                logger.warning("STAT 轮询异常: %s", error)
            self._stop.wait(1.0)
