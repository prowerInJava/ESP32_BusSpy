#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :bstp.py
@Description  :BSTP v1 (Bus Spy Tool Protocol) 编解码

与 ESP32-BusSpyTool 固件的线上格式，规格见
docs/DESIGN.md 第 2.3 节。

设计要点（相对旧版 UDP 协议的改进）：
  - 12 字节定长头带 magic + version + msg_type，不再靠包长度裸分发
  - 一个 UDP 包可装多帧（批量），减少短帧传输开销
  - 帧记录的 len 是**实际字节数**，不是 DLC code
  - seq 可做请求/响应配对与丢包检测

全协议小端：ESP32-S3 与 x86_64 都是小端，零字节序转换。
纯标准库，不 import ui，可在无 X 的台架机上用。
"""
import struct
from dataclasses import dataclass, field
from typing import Dict, List, Optional

MAGIC = 0x50545342          # "BSTP" 小端
VERSION = 1

HDR_FMT = "<IBBHHBB"
HDR_SIZE = struct.calcsize(HDR_FMT)        # 12

FRAME_FMT = "<QIBBBB"
FRAME_HDR_SIZE = struct.calcsize(FRAME_FMT)  # 16

CYC_FMT = "<IHHBBH"                         # period_us, slot_id, e2e_idx, precise, mode_flags, op
CYC_HDR_SIZE = struct.calcsize(CYC_FMT)      # 12 —— 必须凑到 4 的倍数，
                                             # 否则紧跟其后的 frame record 里的
                                             # u64 ts_us 在 Xtensa 上不对齐

STAT_FMT = "<QIIIIIIIHBBBBB"
STAT_EXT_FMT = "<IIIIIIIBBBx"
STAT_QUEUE_FMT = "<IIIII"

# UDP payload 上限：MTU 1500 - 20(IP) - 8(UDP)
MTU_PAYLOAD = 1472
MAX_BATCH_PAYLOAD = MTU_PAYLOAD - HDR_SIZE
# 固件 BSTP_MAX_PAYLOAD：下发包超过该值会被整包拒绝。
DEVICE_MAX_PAYLOAD = 512

# CAN-FD 合法数据长度。索引即 DLC code，值为字节数。
DLC_TO_LEN = (0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64)


class MsgType:
    HELLO = 0x01
    CFG_SET = 0x02
    CFG_GET = 0x03
    GET_DEVICE_INFO = 0x04
    TX_FRAME = 0x10
    CYC_SET = 0x11
    FILTER_SET = 0x12
    CTRL = 0x13
    CFG_CALIBRATE = 0x14
    E2E_SET = 0x17
    HELLO_ACK = 0x81
    CFG_ACK = 0x82
    CFG_INFO = 0x84
    DEVICE_INFO = 0x85
    CTRL_ACK = 0x83
    RX_FRAME = 0x90
    STAT = 0x91
    TX_ACK = 0x92
    ERROR = 0x9F


class HelloFlags:
    # HELLO_ACK payload[1] bit 0: RX_FRAME.seq is a real packet counter.
    RX_SEQ = 0x01
    TX_ECHO = 0x02
    DEVICE_INFO = 0x04


class EndpointBus:
    CAN = 0
    ETHERNET = 1

    NAMES = ("CAN", "Ethernet")

    @classmethod
    def name(cls, value: int) -> str:
        return cls.NAMES[value] if 0 <= value < len(cls.NAMES) else f"?{value}"


class EndpointMode:
    CLASSIC = 1 << 0
    FD = 1 << 1
    ISO = 1 << 2
    NON_ISO = 1 << 3
    BRS = 1 << 4
    LISTEN_ONLY = 1 << 5
    LOOPBACK = 1 << 6

    NAMES = ("Classic", "FD", "ISO", "non-ISO", "BRS", "Listen", "Loopback")

    @classmethod
    def describe(cls, bits: int) -> str:
        return ", ".join(name for bit, name in zip(
            (1 << i for i in range(len(cls.NAMES))), cls.NAMES)
            if bits & bit) or "-"


class EndpointFeature:
    HW_FILTER = 1 << 0
    TIMESTAMP = 1 << 1
    TX_ACK = 1 << 2
    E2E_PRETX = 1 << 3
    CYC_PAUSE = 1 << 4
    NO_COMPENSATION = 1 << 5
    E2E_MASK = 1 << 6

    NAMES = ("filter", "timestamp", "tx-ack", "e2e-pretx",
             "cyc-pause", "no-comp", "e2e-mask")

    @classmethod
    def describe(cls, bits: int) -> str:
        return ", ".join(name for bit, name in zip(
            (1 << i for i in range(len(cls.NAMES))), cls.NAMES)
            if bits & bit) or "-"


class Capability:
    """CFG_INFO capability bits (mirror of firmware bstp_link.c)."""
    RAW_TIMING = 1 << 0
    HW_FILTER = 1 << 1
    CLASSIC = 1 << 2
    ISO_FD = 1 << 3
    NON_ISO_FD = 1 << 4
    LISTEN_ONLY = 1 << 5
    ECHO_TX = 1 << 6
    AUTO_STATS = 1 << 7
    CYC_PAUSE = 1 << 8
    NO_COMPENSATION = 1 << 9
    E2E_PRETX = 1 << 10
    TYPED_STATS = 1 << 11
    TX_ACK = 1 << 12
    CFG_GET = 1 << 13
    E2E_MASK = 1 << 14


class CtrlType:
    CLASSIC = 0
    ISO_FD = 1
    NON_ISO_FD = 2

    NAMES = ("Classic CAN", "ISO CAN-FD", "non-ISO CAN-FD")


class CtrlMode:
    NORMAL = 0
    LISTEN_ONLY = 1
    LOOPBACK = 2

    NAMES = ("Normal", "Listen only (ACK off)", "Internal loopback")


class FilterTarget:
    HARDWARE = 0
    SOFTWARE = 1


class FilterAction:
    DELETE = 0
    ADD = 1
    CLEAR = 2


class CycOp:
    SET = 0
    DELETE = 1
    PAUSE = 2
    RESUME = 3


CYC_FLAG_NO_COMPENSATION = 0x01
CYC_FLAG_E2E_MASK = 0x02
HDR_FLAG_ACK_REQ = 0x01


class Ctrl:
    START = 1
    STOP = 2
    RESET = 3
    BUS_ON = 4
    BUS_OFF = 5
    CYC_START = 6
    CYC_STOP = 7
    WIFI_ON = 8
    WIFI_OFF = 9
    E2E_FAULT = 10
    WIFI_POWER = 11
    DOWNLOAD = 12


class Chn:
    # Keep the original v1 IDs stable; append future physical channels.
    CANFD_1 = 0
    CANFD = CANFD_1   # Backward-compatible name for the first CAN-FD port
    CAN_CLASSIC_1 = 1
    CAN2_0B_1 = CAN_CLASSIC_1
    TWAI = CAN_CLASSIC_1
    ETH = 2
    ETHERNET = ETH
    CANFD_2 = 3
    CAN_CLASSIC_2 = 4
    CAN2_0B_2 = CAN_CLASSIC_2
    CAN_CLASSIC_3 = 5
    CAN2_0B_3 = CAN_CLASSIC_3

    CAN_COUNT = 5
    ENDPOINT_COUNT = 6


CHANNEL_NAMES = {
    Chn.CANFD_1: "CAN-FD 1",
    Chn.CAN_CLASSIC_1: "CAN 2.0B 1 (预留)",
    Chn.ETH: "ETH (预留)",
    Chn.CANFD_2: "CAN-FD 2",
    Chn.CAN_CLASSIC_2: "CAN 2.0B 2 (预留)",
    Chn.CAN_CLASSIC_3: "CAN 2.0B 3 (预留)",
}


class ErrState:
    ACTIVE = 0
    WARN = 1
    PASSIVE = 2
    BUSOFF = 3
    DEVICE_MISSING = 4
    BUS_FAULT = 5

    NAMES = ("ACTIVE", "WARN", "PASSIVE", "BUSOFF", "DEVICE MISSING",
             "NO ACK")

    @classmethod
    def name(cls, value):
        return cls.NAMES[value] if 0 <= value < len(cls.NAMES) else f"?{value}"


# ---- 帧标志位 ----
F_FD = 0x01
F_BRS = 0x02
F_ESI = 0x04
F_TX = 0x08

# ---- can_id 标志位 ----
ID_MASK = 0x1FFFFFFF
ID_ERR = 1 << 29
ID_RTR = 1 << 30
ID_IDE = 1 << 31


class BstpError(ValueError):
    """BSTP 解析失败。调用方应丢弃该 UDP 包并计数，不要尝试部分解析。"""


class PacketVersionError(BstpError):
    """Header magic matched but the BSTP major version is unsupported."""

    def __init__(self, version: int):
        self.version = version
        super().__init__(f"unsupported BSTP version {version}")


def len_to_dlc(length: int) -> int:
    """字节数 -> DLC code。

    CAN-FD 只允许 DLC_TO_LEN 里那些长度，9/10/11 这种要向上取整到 12 并补 0。
    非法长度（负数或 >64）直接抛错，不静默截断——静默会把配置错误藏到现场。
    """
    if not 0 <= length <= 64:
        raise BstpError(f"illegal CAN payload length {length}")
    for code, size in enumerate(DLC_TO_LEN):
        if size >= length:
            return code
    raise BstpError(f"illegal CAN payload length {length}")


def round_up_len(length: int) -> int:
    """字节数向上取整到合法的 CAN-FD 长度。"""
    return DLC_TO_LEN[len_to_dlc(length)]


def _pad4(n: int) -> int:
    return (4 - (n & 3)) & 3


@dataclass
class Frame:
    """一条 CAN / CAN-FD / 裸 UDP 帧。

    ts_us 对 RX 是固件侧 MCP2518FD 硬件 TBC 打的时间戳（微秒），
    对 TX 是固件实际发出的时刻。**不是上位机收到的时刻** —— 这是
    Wi-Fi 连接下时序仍然可信的原因。
    """
    can_id: int = 0
    data: bytes = b""
    chn: int = Chn.CANFD
    ts_us: int = 0
    fd: bool = False
    brs: bool = False
    esi: bool = False
    tx: bool = False
    ide: bool = False
    rtr: bool = False
    err: bool = False

    @property
    def dlc(self) -> int:
        return len_to_dlc(len(self.data))

    @property
    def direction(self) -> str:
        return "Tx" if self.tx else "Rx"

    def id_text(self) -> str:
        return f"{self.can_id:08X}x" if self.ide else f"{self.can_id:03X}"

    def data_text(self) -> str:
        return " ".join(f"{b:02X}" for b in self.data)

    def encode(self) -> bytes:
        raw_id = (self.can_id & ID_MASK)
        if self.ide:
            raw_id |= ID_IDE
        if self.rtr:
            raw_id |= ID_RTR
        if self.err:
            raw_id |= ID_ERR
        flags = 0
        if self.fd:
            flags |= F_FD
        if self.brs:
            flags |= F_BRS
        if self.esi:
            flags |= F_ESI
        if self.tx:
            flags |= F_TX
        payload = bytes(self.data)
        head = struct.pack(FRAME_FMT, self.ts_us, raw_id, self.chn,
                           len(payload), flags, 0)
        return head + payload + b"\x00" * _pad4(len(payload))

    @property
    def wire_size(self) -> int:
        n = len(self.data)
        return FRAME_HDR_SIZE + n + _pad4(n)

    @classmethod
    def decode(cls, buf: memoryview, offset: int = 0):
        """从 buf[offset:] 解一条帧，返回 (Frame, 新 offset)。"""
        if len(buf) - offset < FRAME_HDR_SIZE:
            raise BstpError("frame record truncated")
        ts, raw_id, chn, length, flags, _ = struct.unpack_from(FRAME_FMT, buf, offset)
        offset += FRAME_HDR_SIZE
        if length > 64:
            raise BstpError(f"frame length {length} > 64")
        padded = _pad4(length)
        if len(buf) - offset < length + padded:
            raise BstpError("frame payload/padding truncated")
        if any(buf[offset + length:offset + length + padded]):
            raise BstpError("non-zero frame padding")
        data = bytes(buf[offset:offset + length])
        offset += length + padded
        return cls(
            can_id=raw_id & ID_MASK, data=data, chn=chn, ts_us=ts,
            fd=bool(flags & F_FD), brs=bool(flags & F_BRS),
            esi=bool(flags & F_ESI), tx=bool(flags & F_TX),
            ide=bool(raw_id & ID_IDE), rtr=bool(raw_id & ID_RTR),
            err=bool(raw_id & ID_ERR),
        ), offset


@dataclass
class CycSlot:
    """周期发送槽。

    槽位语义是**增量更新**：改一条报文的 data 只发这一条，固件原地改槽、
    不重置 next_due_us，保证「改值不扰乱相位」。period_us = 0 表示删除该槽。

    ``mode_flags`` bit0 = no_compensation：不做事后补偿，周期从每帧实际发送
    时刻重新起算（对齐 TOSUN ``wo_compensation``）。``op`` 用于暂停/恢复：
    暂停保留相位，恢复时按原相位网格推进到下一个未来时刻。
    """
    slot_id: int
    frame: Frame
    period_us: int = 0
    e2e_cfg_idx: int = 0xFFFF
    precise: bool = False
    mode_flags: int = 0
    op: int = CycOp.SET

    def encode(self) -> bytes:
        return struct.pack(CYC_FMT, self.period_us, self.slot_id,
                           self.e2e_cfg_idx, 1 if self.precise else 0,
                           self.mode_flags & 0xFF, self.op & 0xFF) \
            + self.frame.encode()


@dataclass
class Stat:
    """固件 1 Hz 上报的状态。cyc_miss 与 jitter_p99_us 是周期引擎的时序质量指标。"""
    uptime_us: int = 0
    rx_frames: int = 0
    tx_frames: int = 0
    rx_drop: int = 0
    tx_fail: int = 0
    cyc_slots_active: int = 0
    cyc_miss: int = 0
    jitter_p99_us: int = 0
    bus_load_permille: int = 0
    err_state: int = ErrState.ACTIVE
    tec: int = 0
    rec: int = 0
    link_up: bool = False
    wifi_up: bool = False
    # Extension (firmware >= 0.3.0). Older firmware simply omits it.
    peak_load_permille: int = 0
    rx_standard: int = 0
    rx_extended: int = 0
    rx_remote: int = 0
    rx_fd: int = 0
    rx_classic: int = 0
    tx_echo: int = 0
    rx_pending: bool = False
    txq_free: int = 0
    wifi_power_dbm: int = 2
    channel: int = Chn.CANFD_1
    clock_valid: bool = False
    tx_echo_drop: Optional[int] = None
    rx_queue_drop: Optional[int] = None
    rx_queue_depth: Optional[int] = None
    tx_echo_queue_depth: Optional[int] = None
    rx_overflow: Optional[int] = None

    @property
    def bus_load_percent(self) -> float:
        return self.bus_load_permille / 10.0

    @property
    def peak_load_percent(self) -> float:
        return self.peak_load_permille / 10.0

    @property
    def err_name(self) -> str:
        return ErrState.name(self.err_state)

    def encode(self) -> bytes:
        base = struct.pack(
            STAT_FMT, self.uptime_us, self.rx_frames, self.tx_frames,
            self.rx_drop, self.tx_fail, self.cyc_slots_active, self.cyc_miss,
            self.jitter_p99_us, self.bus_load_permille, self.err_state,
            self.tec, self.rec, 1 if self.link_up else 0,
            1 if self.wifi_up else 0)
        payload = base + struct.pack(
            STAT_EXT_FMT, self.peak_load_permille, self.rx_standard,
            self.rx_extended, self.rx_remote, self.rx_fd, self.rx_classic,
            self.tx_echo, 1 if self.rx_pending else 0, self.txq_free,
            self.wifi_power_dbm) + bytes((self.channel, int(self.clock_valid)))
        if self.tx_echo_drop is not None:
            payload += struct.pack(
                STAT_QUEUE_FMT, self.tx_echo_drop, self.rx_queue_drop or 0,
                self.rx_queue_depth or 0, self.tx_echo_queue_depth or 0,
                self.rx_overflow or 0)
        return payload

    @classmethod
    def decode(cls, buf) -> "Stat":
        size = struct.calcsize(STAT_FMT)
        if len(buf) < size:
            raise BstpError("STAT payload truncated")
        (uptime, rx, tx, drop, fail, slots, miss, jitter, load,
         err, tec, rec, link, wifi) = struct.unpack_from(STAT_FMT, buf, 0)
        stat = cls(uptime, rx, tx, drop, fail, slots, miss, jitter, load,
                   err, tec, rec, bool(link), bool(wifi))
        ext_size = struct.calcsize(STAT_EXT_FMT)
        if len(buf) >= size + ext_size:
            (peak, std, ext, remote, fd, classic, echo, pending,
             txq_free, wifi_power) = struct.unpack_from(STAT_EXT_FMT, buf, size)
            stat.peak_load_permille = peak
            stat.rx_standard = std
            stat.rx_extended = ext
            stat.rx_remote = remote
            stat.rx_fd = fd
            stat.rx_classic = classic
            stat.tx_echo = echo
            stat.rx_pending = bool(pending)
            stat.txq_free = txq_free
            stat.wifi_power_dbm = (wifi_power
                                   if 2 <= wifi_power <= 20 else 2)
        if len(buf) >= size + ext_size + 1:
            stat.channel = buf[size + ext_size]
        if len(buf) >= size + ext_size + 2:
            stat.clock_valid = bool(buf[size + ext_size + 1])
        queue_offset = size + ext_size + 2
        if len(buf) >= queue_offset + struct.calcsize(STAT_QUEUE_FMT):
            (stat.tx_echo_drop, stat.rx_queue_drop, stat.rx_queue_depth,
             stat.tx_echo_queue_depth, stat.rx_overflow) = struct.unpack_from(
                 STAT_QUEUE_FMT, buf, queue_offset)
        return stat


class TdcMode:
    OFF = 0
    AUTO = 1
    MANUAL = 2

    NAMES = ("Off", "Auto", "Manual")

    @classmethod
    def name(cls, value: int) -> str:
        return cls.NAMES[value] if 0 <= value < len(cls.NAMES) else f"?{value}"


CFG_FMT = "<BBbBIIB3x"
CFG_EXT_FMT = "<BBBBIII"
CFG_ACK_FMT = "<BBbBIIb3x"
CFG_ACK_EXT_FMT = "<BBBBII4x"
CFG_INFO_FMT = "<IBBBBBbBBIIIII"


@dataclass
class CanFdConfig:
    """CAN-FD channel timing/TDC configuration sent with CFG_SET.

    The base 16-byte record keeps the v1 meaning. A 16-byte extension is
    always appended by current hosts; old firmware ignores it:

    * ``ctrl_type``  Classic / ISO CAN-FD / non-ISO CAN-FD
    * ``ctrl_mode``  Normal / Listen-only (ACK off) / internal loopback
    * ``timing_mode`` 0 = bitrate calculation, 1 = raw NBTCFG/DBTCFG
    * ``opt_flags``  bit0 echo TX, bit1 auto bus statistics
    """
    channel: int = 0
    tdc_mode: int = TdcMode.OFF
    tdc_offset: int = 0
    sample_point: int = 80
    arb_kbps: int = 500
    data_kbps: int = 2000
    flags: int = 0
    ctrl_type: int = CtrlType.ISO_FD
    ctrl_mode: int = CtrlMode.NORMAL
    timing_mode: int = 0
    opt_flags: int = 0x03
    arb_nbcfg: int = 0
    data_nbcfg: int = 0

    def encode(self) -> bytes:
        base = struct.pack(CFG_FMT, self.channel, self.tdc_mode,
                           self.tdc_offset, self.sample_point,
                           self.arb_kbps, self.data_kbps, self.flags)
        ext = struct.pack(CFG_EXT_FMT, self.ctrl_type, self.ctrl_mode,
                          self.timing_mode, self.opt_flags,
                          self.arb_nbcfg, self.data_nbcfg, 0)
        return base + ext


@dataclass
class ConfigAck:
    status: int = 0
    tdc_mode: int = TdcMode.OFF
    tdc_offset: int = 0
    sample_point: int = 80
    arb_kbps: int = 500
    data_kbps: int = 2000
    recommended: int = -1
    ctrl_type: int = CtrlType.ISO_FD
    ctrl_mode: int = CtrlMode.NORMAL
    filter_count: int = 0
    opt_flags: int = 0x03
    arb_nbcfg: int = 0
    data_nbcfg: int = 0
    channel: int = Chn.CANFD_1

    @property
    def ok(self) -> bool:
        return self.status == 0

    @property
    def tdc_name(self) -> str:
        return TdcMode.name(self.tdc_mode)

    @property
    def type_name(self) -> str:
        if 0 <= self.ctrl_type < len(CtrlType.NAMES):
            return CtrlType.NAMES[self.ctrl_type]
        return f"?{self.ctrl_type}"

    @property
    def mode_name(self) -> str:
        if 0 <= self.ctrl_mode < len(CtrlMode.NAMES):
            return CtrlMode.NAMES[self.ctrl_mode]
        return f"?{self.ctrl_mode}"

    @classmethod
    def decode(cls, payload: bytes) -> "ConfigAck":
        if len(payload) < 16:
            raise BstpError("CFG_ACK payload truncated")
        (status, mode, offset, sample, arb, data,
         recommended) = struct.unpack_from(CFG_ACK_FMT, payload, 0)
        ack = cls(status, mode, offset, sample, arb, data, recommended,
                  channel=payload[13])
        ext_size = struct.calcsize(CFG_ACK_EXT_FMT)
        if len(payload) >= 16 + ext_size:
            (ack.ctrl_type, ack.ctrl_mode, ack.filter_count, ack.opt_flags,
             ack.arb_nbcfg, ack.data_nbcfg) = struct.unpack_from(
                 CFG_ACK_EXT_FMT, payload, 16)
        return ack


@dataclass
class CfgInfo:
    """Full controller configuration read back with CFG_GET."""
    capabilities: int = 0
    ctrl_type: int = CtrlType.ISO_FD
    ctrl_mode: int = CtrlMode.NORMAL
    timing_mode: int = 0
    sample_point: int = 80
    tdc_mode: int = TdcMode.OFF
    tdc_offset: int = 0
    filter_count: int = 0
    opt_flags: int = 0x03
    arb_kbps: int = 500
    data_kbps: int = 2000
    arb_nbcfg: int = 0
    data_nbcfg: int = 0
    reserved: int = 0
    channel: int = Chn.CANFD_1

    def supports(self, bit: int) -> bool:
        return bool(self.capabilities & bit)

    @property
    def type_name(self) -> str:
        return (CtrlType.NAMES[self.ctrl_type]
                if 0 <= self.ctrl_type < len(CtrlType.NAMES)
                else f"?{self.ctrl_type}")

    @property
    def mode_name(self) -> str:
        return (CtrlMode.NAMES[self.ctrl_mode]
                if 0 <= self.ctrl_mode < len(CtrlMode.NAMES)
                else f"?{self.ctrl_mode}")

    def encode(self) -> bytes:
        return struct.pack(
            CFG_INFO_FMT, self.capabilities, self.ctrl_type, self.ctrl_mode,
            self.timing_mode, self.sample_point, self.tdc_mode,
            self.tdc_offset, self.filter_count, self.opt_flags,
            self.arb_kbps, self.data_kbps, self.arb_nbcfg,
            self.data_nbcfg, (self.reserved & 0xFFFFFF00) | self.channel)

    @classmethod
    def decode(cls, payload: bytes) -> "CfgInfo":
        size = struct.calcsize(CFG_INFO_FMT)
        if len(payload) < size:
            raise BstpError("CFG_INFO payload truncated")
        return cls(*struct.unpack_from(CFG_INFO_FMT, payload, 0),
                   channel=payload[28])


DEVICE_INFO_HDR_FMT = "<BBH"
ENDPOINT_FMT = "<BBBBIIHBB"
TLV_FMT = "<BB"


@dataclass
class EndpointInfo:
    """One physical BSTP endpoint from DEVICE_INFO.

    ``present`` is the hardware truth; a reserved ID with ``present=False``
    must never be routed to, regardless of its advertised capabilities.
    """
    endpoint_id: int = 0
    bus_type: int = EndpointBus.CAN
    present: bool = False
    mode_bits: int = 0
    max_arb_kbps: int = 0
    max_data_kbps: int = 0
    feature_bits: int = 0
    label: str = ""

    @property
    def bus_name(self) -> str:
        return EndpointBus.name(self.bus_type)

    @property
    def mode_text(self) -> str:
        return EndpointMode.describe(self.mode_bits)

    @property
    def feature_text(self) -> str:
        return EndpointFeature.describe(self.feature_bits)

    def supports_mode(self, bit: int) -> bool:
        return bool(self.mode_bits & bit)


@dataclass
class DeviceInfo:
    tlv_version: int = 1
    model: str = ""
    hw_version: str = ""
    hw_profile: str = ""
    serial: str = ""
    firmware: str = ""
    endpoints: Dict[int, EndpointInfo] = field(default_factory=dict)
    power_policy: str = ""

    @property
    def present_endpoints(self) -> List[EndpointInfo]:
        return [self.endpoints[key] for key in sorted(self.endpoints)
                if self.endpoints[key].present]

    def endpoint(self, endpoint_id: int) -> Optional[EndpointInfo]:
        return self.endpoints.get(endpoint_id)

    def encode(self) -> bytes:
        items: List[bytes] = []
        for tag, text in ((1, self.model), (2, self.hw_version),
                          (3, self.hw_profile), (4, self.serial),
                          (6, self.firmware), (7, self.power_policy)):
            if not text:
                continue
            blob = text.encode("utf-8")
            if len(blob) > 255:
                raise BstpError(f"DEVICE_INFO string too long: {tag}")
            items.append(struct.pack(TLV_FMT, tag, len(blob)) + blob)
        for endpoint_id in sorted(self.endpoints):
            info = self.endpoints[endpoint_id]
            label = info.label.encode("utf-8")[:255]
            header = struct.pack(
                ENDPOINT_FMT, info.endpoint_id & 0xFF, info.bus_type & 0xFF,
                1 if info.present else 0, info.mode_bits & 0xFF,
                info.max_arb_kbps & 0xFFFFFFFF,
                info.max_data_kbps & 0xFFFFFFFF,
                info.feature_bits & 0xFFFF, len(label), 0)
            value = header + label
            items.append(struct.pack(TLV_FMT, 5, len(value)) + value)
        body = b"".join(items)
        return struct.pack(DEVICE_INFO_HDR_FMT, self.tlv_version & 0xFF,
                           len(self.endpoints), 0) + body

    @classmethod
    def decode(cls, payload: bytes) -> "DeviceInfo":
        if len(payload) < 4:
            raise BstpError("DEVICE_INFO payload truncated")
        version, count, _reserved = struct.unpack_from(
            DEVICE_INFO_HDR_FMT, payload, 0)
        if version < 1:
            raise BstpError(f"unsupported DEVICE_INFO version {version}")
        info = cls(tlv_version=version)
        offset = 4
        while offset < len(payload):
            if len(payload) - offset < 2:
                raise BstpError("DEVICE_INFO TLV truncated")
            tag, length = struct.unpack_from(TLV_FMT, payload, offset)
            offset += 2
            if len(payload) - offset < length:
                raise BstpError("DEVICE_INFO TLV value truncated")
            value = payload[offset:offset + length]
            offset += length
            if tag == 5:
                if length < 16:
                    raise BstpError("endpoint descriptor truncated")
                (endpoint_id, bus_type, present, mode_bits, arb, data,
                 features, label_len, _reserved) = struct.unpack_from(
                     ENDPOINT_FMT, value, 0)
                if 16 + label_len > length:
                    raise BstpError("endpoint label truncated")
                if endpoint_id in info.endpoints:
                    raise BstpError(f"duplicate endpoint {endpoint_id}")
                label = value[16:16 + label_len].decode("utf-8", "replace")
                info.endpoints[endpoint_id] = EndpointInfo(
                    endpoint_id=endpoint_id, bus_type=bus_type,
                    present=bool(present), mode_bits=mode_bits,
                    max_arb_kbps=arb, max_data_kbps=data,
                    feature_bits=features, label=label)
            elif tag == 1:
                info.model = value.decode("utf-8", "replace")
            elif tag == 2:
                info.hw_version = value.decode("utf-8", "replace")
            elif tag == 3:
                info.hw_profile = value.decode("utf-8", "replace")
            elif tag == 4:
                info.serial = value.decode("utf-8", "replace")
            elif tag == 6:
                info.firmware = value.decode("utf-8", "replace")
            elif tag == 7:
                info.power_policy = value.decode("utf-8", "replace")
            # Unknown TLV types are ignored for forward compatibility.
        if len(info.endpoints) != count:
            raise BstpError(
                f"DEVICE_INFO endpoint count mismatch: {len(info.endpoints)}"
                f" != {count}")
        return info


@dataclass
class TxAck:
    """Per-packet transmit result (TX_FRAME with HDR_FLAG_ACK_REQ)."""
    count_ok: int = 0
    count_fail: int = 0
    first_error: int = 0xFFFFFFFF
    status: int = 0

    @property
    def ok(self) -> bool:
        return self.status == 0 and self.count_fail == 0

    @classmethod
    def decode(cls, payload: bytes) -> "TxAck":
        if len(payload) < 12:
            raise BstpError("TX_ACK payload truncated")
        ok, fail, _reserved, first_error, status = struct.unpack_from(
            "<BBHII", payload, 0)
        return cls(ok, fail, first_error, status)


@dataclass
class FilterEntry:
    can_id: int = 0            # 0 + mask 0 = pass the whole bus
    mask: int = 0
    extended: bool = False
    rtr: bool = False
    fd: bool = False

    @property
    def pass_all(self) -> bool:
        return self.can_id == 0 and self.mask == 0


@dataclass
class E2EEntry:
    """Firmware pre-TX E2E group (Profile 1/11)."""
    profile: int = 11
    counter_mod: int = 15
    byte_offset: int = 0
    data_length_bytes: int = 0
    data_id: int = 0
    counter_offset_bits: int = 8
    crc_offset_bits: int = 0
    data_id_mode: int = 0
    counter_bits: int = 4
    counter_init: int = 0

    def encode(self) -> bytes:
        return struct.pack(
            "<BBBBHHBBBBI", self.profile, self.counter_mod,
            self.byte_offset, self.data_length_bytes, self.data_id,
            self.counter_offset_bits, self.crc_offset_bits,
            self.data_id_mode, self.counter_bits, 0, self.counter_init)


@dataclass
class Packet:
    """一个 BSTP UDP 包。"""
    msg_type: int
    seq: int = 0
    flags: int = 0
    payload: bytes = b""

    def encode(self) -> bytes:
        return struct.pack(HDR_FMT, MAGIC, VERSION, self.msg_type, self.seq,
                           len(self.payload), self.flags, 0) + self.payload

    @classmethod
    def decode(cls, raw: bytes) -> "Packet":
        if len(raw) < HDR_SIZE:
            raise BstpError(f"packet too short: {len(raw)}")
        magic, ver, mtype, seq, plen, flags, _ = struct.unpack_from(HDR_FMT, raw, 0)
        if magic != MAGIC:
            raise BstpError(f"bad magic {magic:#010x}")
        if ver != VERSION:
            raise PacketVersionError(ver)
        if len(raw) - HDR_SIZE < plen:
            raise BstpError("payload truncated")
        if len(raw) != HDR_SIZE + plen:
            raise BstpError(
                f"trailing bytes: declared {plen}, got {len(raw) - HDR_SIZE}")
        return cls(mtype, seq, flags, raw[HDR_SIZE:HDR_SIZE + plen])

    def frames(self) -> List[Frame]:
        """把 TX_FRAME / RX_FRAME 的批量负载拆成帧列表。"""
        out: List[Frame] = []
        view = memoryview(self.payload)
        offset = 0
        while offset < len(view):
            frame, offset = Frame.decode(view, offset)
            out.append(frame)
        return out


def pack_frames(frames: List[Frame], msg_type: int = MsgType.TX_FRAME,
                seq: int = 0, flags: int = 0) -> List[Packet]:
    """把帧列表切成多个批量包。

    下行 TX_FRAME 按固件 512 字节负载上限切分；上行 RX_FRAME 按 UDP MTU
    对应的 1460 字节负载上限切分。
    """
    packets: List[Packet] = []
    chunk: List[bytes] = []
    used = 0
    limit = DEVICE_MAX_PAYLOAD if msg_type == MsgType.TX_FRAME else MAX_BATCH_PAYLOAD
    for frame in frames:
        blob = frame.encode()
        if chunk and used + len(blob) > limit:
            packets.append(Packet(msg_type, seq, flags, payload=b"".join(chunk)))
            seq = (seq + 1) & 0xFFFF
            chunk, used = [], 0
        chunk.append(blob)
        used += len(blob)
    if chunk:
        packets.append(Packet(msg_type, seq, flags, payload=b"".join(chunk)))
    return packets


def ctrl_packet(command: int, arg: int = 0, seq: int = 0,
                channel: int = Chn.CANFD_1) -> Packet:
    # Only bus controls are endpoint scoped; radio/download remain global.
    endpoint = channel if command in (Ctrl.BUS_ON, Ctrl.BUS_OFF, Ctrl.RESET) else 0
    return Packet(MsgType.CTRL, seq,
                  payload=struct.pack("<BBH", command, endpoint, arg))


def filter_packet(can_id: int, chn: int, action: int, seq: int = 0) -> Packet:
    """Legacy single-ID filter (kept for compatibility)."""
    entry = FilterEntry(can_id=can_id, mask=0x1FFFFFFF if can_id else 0)
    return filters_packet([entry] if action != FilterAction.CLEAR else [],
                          FilterAction.CLEAR if action == 2 else action,
                          FilterTarget.HARDWARE, seq, channel=chn)


def filters_packet(entries: List[FilterEntry], action: int,
                   target: int = FilterTarget.HARDWARE,
                   seq: int = 0, channel: int = 0) -> Packet:
    payload = struct.pack("<BBBB", action & 0xFF, target & 0xFF,
                          len(entries) & 0xFF, channel & 0xFF)
    for entry in entries:
        flags = (0x01 if entry.extended else 0) | \
                (0x02 if entry.rtr else 0) | (0x04 if entry.fd else 0)
        payload += struct.pack("<IIB3x", entry.can_id & 0x1FFFFFFF,
                               entry.mask & 0x1FFFFFFF, flags)
    return Packet(MsgType.FILTER_SET, seq, payload=payload)


def e2e_packet(entries: List[E2EEntry], seq: int = 0,
               channel: int = Chn.CANFD_1) -> Packet:
    payload = struct.pack("<BB2x", min(len(entries), 16), channel)
    for entry in entries[:16]:
        payload += entry.encode()
    return Packet(MsgType.E2E_SET, seq, payload=payload)


def stat_packet(channel: int = Chn.CANFD_1, seq: int = 0) -> Packet:
    # Empty requests retain the original CAN-FD 1 wire representation.
    return Packet(MsgType.STAT, seq,
                  payload=b"" if channel == Chn.CANFD_1 else bytes((channel,)))


def cfg_get_packet(channel: int = 0, seq: int = 0) -> Packet:
    return Packet(MsgType.CFG_GET, seq, payload=struct.pack("<B3x", channel))


def device_info_packet(seq: int = 0) -> Packet:
    return Packet(MsgType.GET_DEVICE_INFO, seq)


def tx_ack_packet(seq: int = 0) -> Packet:
    """TX_FRAME request marker: ask firmware for a TX_ACK result."""
    return Packet(MsgType.TX_FRAME, seq, flags=HDR_FLAG_ACK_REQ)
