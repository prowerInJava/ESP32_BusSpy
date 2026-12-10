#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :device.py
@Description  :ESP32-BusSpyTool 设备会话

职责：收发线程、周期槽管理、状态轮询、帧分发给订阅者。
物理链路由 core.transport 负责（USB CDC / UDP），本层不碰 socket 或串口。
不碰界面、不 import ui —— 无 X 的机器上也要能用。

通道模型（见 bstp.Chn）：
    0  CAN-FD 1       当前阶段通道（MCP2518FD）
    1  CAN 2.0B 1     预留，计划由 ESP32-S3 TWAI 实现
    2  ETH             以太网侧信号，经 W5500 与被测 ECU 直接收发
    3  CAN-FD 2       预留
    4  CAN 2.0B 2     预留
    5  CAN 2.0B 3     预留

时间戳一律用帧里的 ts_us（固件侧 MCP2518FD 硬件 TBC），**不用上位机收包时刻** ——
所以即使链路走 Wi-Fi 有抖动，时序判定依然可信。
"""
import threading
import time
from dataclasses import dataclass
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
    def source_text(self) -> str:
        if self.source == "device":
            return "设备确认"
        if self.source == "legacy":
            return "兼容模式（未由设备确认）"
        return "未知 profile（仅诊断）"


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
        self._seq_lock = threading.Lock()
        self._send_lock = threading.Lock()
        self._last_rx_seq: Optional[int] = None

        self.connected = False
        self.counters = Counters()
        self.stat: Stat = Stat()
        self._listeners: List[Callable[[List[Frame]], None]] = []
        self._stat_listeners: List[Callable[[Stat], None]] = []
        self._config_listeners: List[Callable[[bstp.ConfigAck], None]] = []
        self._config_event = threading.Event()
        self._config_ack: Optional[bstp.ConfigAck] = None
        self._cfg_info_event = threading.Event()
        self._cfg_info_listeners: List[Callable[[bstp.CfgInfo], None]] = []
        self.cfg_info: Optional[bstp.CfgInfo] = None
        self._device_info_listeners: List[Callable[[bstp.DeviceInfo], None]] = []
        self._tx_ack_event = threading.Event()
        self._tx_ack_lock = threading.Lock()
        self._tx_acks: Dict[int, bstp.TxAck] = {}
        self._sw_filters: List[bstp.FilterEntry] = []
        self.filtered_frames = 0
        self._wait_lock = threading.Lock()
        self._wait_event = threading.Event()
        self._wait_frames: List[Frame] = []
        self._wait_id: Optional[int] = None
        self._wait_ext: Optional[bool] = None
        self.rx_fps = 0.0
        self.tx_fps = 0.0
        self._last_stat_uptime: Optional[int] = None
        self._last_stat_rx = 0
        self._last_stat_tx = 0
        self._hello_event = threading.Event()
        self._device_info_event = threading.Event()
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
        self._last_rx_seq = None
        self._rx_seq_capable = False
        self._tx_echo_capable = False
        self._device_info_capable = False
        self.device_info = None
        self.capabilities = DeviceCapabilities()
        self.last_ctrl_ack = None
        self._hello_event.clear()
        self.connected = True

        self._rx_thread = threading.Thread(target=self._rx_loop, name="bstp-rx", daemon=True)
        self._rx_thread.start()
        self._stat_thread = threading.Thread(target=self._stat_loop, name="bstp-stat", daemon=True)
        self._stat_thread.start()

        self._send(Packet(MsgType.HELLO, self._take_seq()))
        if not self._hello_event.wait(1.5):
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
        logger.info("设备能力：%s / %s / %d 个 present 端点",
                    info.model or "?", info.hw_version or "?",
                    len(info.present_endpoints))

    def disconnect(self):
        if not self.connected:
            return
        self._stop.set()
        self.connected = False
        for thread in (self._rx_thread, self._stat_thread):
            if thread and thread.is_alive():
                thread.join(timeout=1.5)
        self.transport.close()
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
        self._config_event.clear()
        self._config_ack = None
        self._send(Packet(MsgType.CFG_SET, self._take_seq(),
                          payload=config.encode()))
        if self._config_event.wait(timeout):
            return self._config_ack
        return None

    def calibrate_tdc(self, config: Optional[bstp.CanFdConfig] = None,
                      timeout: float = 60.0) -> Optional[bstp.ConfigAck]:
        """让固件扫 TDC 偏移并返回建议值。"""
        config = config or bstp.CanFdConfig()
        self._config_event.clear()
        self._config_ack = None
        self._send(Packet(MsgType.CFG_CALIBRATE, self._take_seq(),
                          payload=config.encode()))
        if self._config_event.wait(timeout):
            return self._config_ack
        return None

    def get_device_info(self,
                        timeout: float = 1.0) -> Optional[bstp.DeviceInfo]:
        """GET_DEVICE_INFO：读取型号/硬件 profile/序列号/端点清单。"""
        self.device_info = None
        self._device_info_event.clear()
        self._send(bstp.device_info_packet(self._take_seq()))
        if self._device_info_event.wait(timeout):
            return self.device_info
        return None

    def get_config(self, channel: int = 0,
                   timeout: float = 1.5) -> Optional[bstp.CfgInfo]:
        """CFG_GET：读回控制器类型/模式/位时序/过滤器数量。"""
        self.cfg_info = None
        self._cfg_info_event.clear()
        self._send(bstp.cfg_get_packet(channel, self._take_seq()))
        if self._cfg_info_event.wait(timeout):
            return self.cfg_info
        return None

    # ---------- 发送 ----------

    def _take_seq(self) -> int:
        with self._seq_lock:
            self._seq = (self._seq + 1) & 0xFFFF
            return self._seq

    def _send(self, packet: Packet) -> bool:
        with self._send_lock:
            return self.transport.send(packet)

    def _endpoint_allowed(self, chn: int) -> bool:
        """Reject absent endpoints once a manifest has been negotiated.

        Before connect() resolves capabilities the source is ``unknown`` and
        direct API users (tests/legacy tools) keep the old behaviour.
        """
        if self.capabilities.source == "unknown":
            return True
        return self.capabilities.can_tx(chn)

    @staticmethod
    def _valid_can_id(frame: Frame) -> bool:
        limit = 0x1FFFFFFF if frame.ide else 0x7FF
        return 0 <= frame.can_id <= limit

    def send_frames(self, frames: List[Frame], sync: bool = False,
                    timeout: float = 1.0) -> bool:
        """批量发帧。按 MTU 自动切包。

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
        seqs = []
        ok = True
        packets = bstp.pack_frames(
            frames, MsgType.TX_FRAME, self._take_seq(),
            flags=bstp.HDR_FLAG_ACK_REQ if sync else 0)
        if sync:
            self._tx_ack_event.clear()
            with self._tx_ack_lock:
                for packet in packets:
                    self._tx_acks.pop(packet.seq, None)
        for packet in packets:
            if sync:
                seqs.append(packet.seq)
            ok = self._send(packet) and ok
        if not ok:
            return False
        if sync:
            deadline = time.monotonic() + timeout
            while True:
                with self._tx_ack_lock:
                    acks = [self._tx_acks.get(seq) for seq in seqs]
                if all(ack is not None for ack in acks):
                    return all(ack.ok for ack in acks)
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return False
                self._tx_ack_event.wait(min(remaining, 0.1))
                self._tx_ack_event.clear()
        # New firmware echoes every successful TX with F_TX. Counting both
        # the command and the echo would double the TX counter.
        if ok and not self._tx_echo_capable:
            self.counters.tx_frames += len(frames)
        return ok

    def send_frame(self, frame: Frame, sync: bool = False,
                   timeout: float = 1.0) -> bool:
        return self.send_frames([frame], sync=sync, timeout=timeout)

    def wait_for_frame(self, can_id: Optional[int] = None,
                       extended: Optional[bool] = None,
                       timeout: float = 2.0) -> Optional[Frame]:
        """阻塞等待匹配报文（TOSUN wait-for-message 的主机侧实现）。"""
        with self._wait_lock:
            self._wait_frames.clear()
            self._wait_id = can_id
            self._wait_ext = extended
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
        self._cyc_slots[slot_id] = slot
        self._push_cyc([slot])
        return slot_id

    def update_cyc(self, slot_id: int, frame: Optional[Frame] = None,
                   period_us: Optional[int] = None) -> bool:
        """改槽。固件原地改、不重置 next_due_us —— 改值不扰乱相位。"""
        slot = self._cyc_slots.get(slot_id)
        if slot is None:
            return False
        if frame is not None:
            slot.frame = frame
        if period_us is not None:
            slot.period_us = period_us
        return self._push_cyc([slot])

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
        slot = self._cyc_slots.pop(slot_id, None)
        if slot is None:
            return False
        slot.period_us = 0          # 0 = 删除该槽（旧固件也识别）
        slot.op = bstp.CycOp.DELETE
        return self._push_cyc([slot])

    def clear_cyc(self):
        slots = list(self._cyc_slots.values())
        self._cyc_slots.clear()
        for slot in slots:
            slot.period_us = 0
        if slots:
            self._push_cyc(slots)

    @property
    def cyc_slots(self) -> List[bstp.CycSlot]:
        return list(self._cyc_slots.values())

    def _push_cyc(self, slots: List[bstp.CycSlot]) -> bool:
        payload = b"".join(s.encode() for s in slots)
        return self._send(Packet(MsgType.CYC_SET, self._take_seq(), payload=payload))

    # ---------- 过滤 / 控制 ----------

    def set_filter(self, can_id: int, chn: int, action: int) -> bool:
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
        if target == bstp.FilterTarget.SOFTWARE:
            if action == bstp.FilterAction.CLEAR:
                self._sw_filters.clear()
            elif action == bstp.FilterAction.DELETE:
                ids = {entry.can_id for entry in entries}
                self._sw_filters = [entry for entry in self._sw_filters
                                    if entry.can_id not in ids]
            else:
                self._sw_filters.extend(entries)
        return self._send(bstp.filters_packet(entries, action, target,
                                              self._take_seq(), channel))

    def clear_software_filters(self) -> bool:
        self._sw_filters.clear()
        return True

    def upload_e2e(self, entries: List[bstp.E2EEntry]) -> bool:
        """下发固件 pre-TX E2E 组（最多 16 组，Profile 1/11）。"""
        return self._send(bstp.e2e_packet(entries, self._take_seq()))

    def _passes_filter(self, frame: Frame) -> bool:
        if not self._sw_filters:
            return True
        for entry in self._sw_filters:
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

    def control(self, command: int, arg: int = 0) -> bool:
        return self._send(bstp.ctrl_packet(command, arg, self._take_seq()))

    def bus_on(self):
        return self.control(Ctrl.BUS_ON)

    def bus_off(self):
        return self.control(Ctrl.BUS_OFF)

    def reset(self):
        return self.control(Ctrl.RESET)

    def set_wifi_enabled(self, enabled: bool) -> bool:
        return self.control(Ctrl.WIFI_ON if enabled else Ctrl.WIFI_OFF)

    def set_wifi_power(self, dbm: int) -> bool:
        return self.control(Ctrl.WIFI_POWER, int(dbm))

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
            delivered = []
            for frame in frames:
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
                self.stat = Stat.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            self._update_rates(self.stat)
            for callback in self._stat_listeners:
                try:
                    callback(self.stat)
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
            self._hello_event.set()
        elif packet.msg_type == MsgType.CTRL_ACK:
            if len(packet.payload) >= 2:
                command, status = packet.payload[0], packet.payload[1]
                self.last_ctrl_ack = (command, status)
                if status != 0:
                    logger.warning("设备控制命令 %u 失败: status=%u",
                                   command, status)
                elif command == Ctrl.RESET:
                    # Firmware restarted its RX sequence and counters.
                    self._last_rx_seq = None
        elif packet.msg_type == MsgType.CFG_ACK:
            try:
                ack = bstp.ConfigAck.decode(packet.payload)
            except bstp.BstpError:
                self.counters.bad_packets += 1
                return
            self._config_ack = ack
            self._config_event.set()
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
            self._device_info_event.set()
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
            self.cfg_info = info
            self._cfg_info_event.set()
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
            with self._tx_ack_lock:
                self._tx_acks[packet.seq] = ack
            self._tx_ack_event.set()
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
        return True

    def _buffer_wait_frame(self, frame: Frame) -> None:
        if not self._wait_event.is_set() and self._wait_matches(frame):
            with self._wait_lock:
                self._wait_frames.append(frame)
            self._wait_event.set()

    def _update_rates(self, stat: Stat) -> None:
        if self._last_stat_uptime is None or stat.uptime_us <= self._last_stat_uptime:
            self._last_stat_uptime = stat.uptime_us
            self._last_stat_rx = stat.rx_frames
            self._last_stat_tx = stat.tx_frames
            return
        elapsed = (stat.uptime_us - self._last_stat_uptime) / 1_000_000.0
        if elapsed > 0:
            self.rx_fps = max(0.0, (stat.rx_frames - self._last_stat_rx) / elapsed)
            self.tx_fps = max(0.0, (stat.tx_frames - self._last_stat_tx) / elapsed)
        self._last_stat_uptime = stat.uptime_us
        self._last_stat_rx = stat.rx_frames
        self._last_stat_tx = stat.tx_frames

    def _stat_loop(self):
        while not self._stop.is_set():
            self._send(Packet(MsgType.STAT, self._take_seq()))
            self._stop.wait(1.0)
