#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :database.py
@Description  :CAN 数据库（DBC / ARXML）运行时加载与信号编解码

这一层是本工具与离线生成型测试框架的**根本区别**：

  这类框架后端使用离线生成的预编译 Python 类，运行时只 import，
  不解析 arxml。

  本工具要像 TSMaster / CANoe 一样**运行时加载任意 DBC / ARXML**，
  所以解析和解码都在运行时路径上。DBC 可走 native C++，ARXML 的通道/
  路由元数据可走 native，信号对象与编解码仍由 cantools 提供。

无数据库时整个工具仍可用 —— 纯 raw 收发，Trace 只显示 hex。
"""
from __future__ import annotations

import copy
import hashlib
import os
import pickle
import re
from dataclasses import dataclass, field
from typing import Dict, Iterable, List, Optional, Tuple

from BusSpyTool import paths
from BusSpyTool.config import app_meta
from BusSpyTool.core.arxml_network import (
    ArxmlFrame, ArxmlNetwork, frame_is_tx_for, parse_arxml_e2e,
    parse_arxml_network,
)
from BusSpyTool.core.e2e import (E2EConfig, E2EGroup, E2ESignal,
                                 normalise_profile)
try:
    from BusSpyTool.core.native_database import (
        NativeDatabase, available as native_available, scan_arxml,
    )
except Exception:  # native adapter is optional
    NativeDatabase = None
    native_available = lambda: False
    scan_arxml = None
from BusSpyTool.utils.logger import logger

try:
    import cantools
    from cantools.database import Database as _CtDatabase
    HAVE_CANTOOLS = True
except ImportError:      # 允许缺依赖时退化成纯 raw 模式
    cantools = None
    _CtDatabase = None
    HAVE_CANTOOLS = False


SUPPORTED_SUFFIXES = (".dbc", ".arxml", ".kcd", ".sym")

_TRAILING_INDEX = re.compile(r"_\d+$")

# 解析结果结构变化时必须换 key，否则旧缓存会把没有信号定义的报文继续发下来。
_CACHE_SCHEMA = 3


@dataclass
class SignalInfo:
    """一条信号的静态定义，供 UI 树与发送面板用。"""
    name: str
    start_bit: int
    length: int
    byte_order: str
    is_signed: bool
    factor: float = 1.0
    offset: float = 0.0
    unit: str = ""
    minimum: Optional[float] = None
    maximum: Optional[float] = None
    comment: str = ""
    choices: Dict[int, str] = field(default_factory=dict)
    is_multiplexer: bool = False
    is_multiplexed: bool = False
    mux_value: int = 0
    initial: Optional[float] = None   # GenSigStartValue / INITIAL-VALUE

    @property
    def range_text(self) -> str:
        if self.minimum is None and self.maximum is None:
            return ""
        return f"{self.minimum} ~ {self.maximum}"


@dataclass
class MessageInfo:
    """一条报文的静态定义。"""
    name: str
    frame_id: int
    length: int
    is_extended: bool = False
    is_fd: bool = False
    cycle_ms: Optional[float] = None
    senders: List[str] = field(default_factory=list)
    comment: str = ""
    signals: List[SignalInfo] = field(default_factory=list)
    # ARXML-specific routing metadata. DBC entries leave these at defaults.
    channel: Optional[str] = None
    direction: str = "both"          # tx/rx relative to the ECU extract
    sender: str = ""
    receivers: List[str] = field(default_factory=list)
    chn: int = 0                      # physical endpoint, not ARXML channel

    def id_text(self) -> str:
        return f"{self.frame_id:08X}x" if self.is_extended else f"{self.frame_id:03X}"

    @property
    def sender_name(self) -> str:
        """DBC 只有 senders 列表，ARXML 才有权威 sender。"""
        return self.sender or (self.senders[0] if self.senders else "")


class CanDatabase:
    """一个已加载的数据库文件。

    键是 (frame_id, is_extended) —— 同一数值 ID 的标准帧与扩展帧是两条不同报文，
    只用 frame_id 做键会在混用的总线上互相覆盖。
    """

    def __init__(self, path: str, chn: int = 0,
                 dbc_dir: Optional[str] = None,
                 extra_buses: Iterable[str] = ()):
        self.path = path
        self.name = os.path.basename(path)
        self.chn = chn
        self.dbc_dir = dbc_dir
        self.extra_buses = list(extra_buses or ())
        self._db = None
        # ARXML keys include the cluster name; DBC keys use None for it.
        self._messages: Dict[Tuple[Optional[str], int, bool], MessageInfo] = {}
        self._by_name: Dict[str, MessageInfo] = {}
        self.network: Optional[ArxmlNetwork] = None
        self._dbc_buses: Dict[str, object] = {}
        self.active_channel: Optional[str] = None
        # ARXML 通道名 -> 硬件端点 ID；未映射的通道不解码，仍可手动发送。
        self.channel_map: Dict[str, int] = {}
        self.simulated_nodes: set[str] = set()
        self.monitored_nodes: set[str] = set()
        self.load_error: Optional[str] = None
        self._decode_warned = False
        self._native = None
        self._backend = "cantools"
        self.e2e_configs: Dict[str, E2EConfig] = {}
        # (通道, ID, 扩展位) -> 真正提供信号定义的 cantools 报文。
        self._signal_messages: Dict[Tuple[Optional[str], int, bool], object] = {}

    @property
    def channels(self) -> List[str]:
        return list(self.network.channels) if self.network else []

    @property
    def ecu(self) -> Optional[str]:
        return self.network.ecu if self.network else None

    # ---------- 通道 → 端点映射 ----------

    @property
    def mapped_channels(self) -> List[str]:
        return [channel for channel in self.channels
                if channel in self.channel_map]

    def endpoint_for_channel(self, channel: Optional[str]) -> Optional[int]:
        return self.channel_map.get(channel) if self.network else None

    def channel_for_endpoint(self, chn: Optional[int]) -> Optional[str]:
        if not self.network or chn is None:
            return None
        for channel, endpoint in self.channel_map.items():
            if endpoint == chn:
                return channel
        return None

    def serves_endpoint(self, chn: Optional[int]) -> bool:
        if not self.network:
            return chn is None or self.chn == chn
        return self.channel_for_endpoint(chn) is not None

    def set_channel_map(self, mapping: Optional[Dict[str, int]]):
        """Bind ARXML clusters to hardware endpoints, one endpoint per cluster.

        Unmapped clusters stay unbound: frames on them are never decoded, but
        their messages can still be picked and sent manually. A duplicated
        endpoint (only possible from a hand-edited project file) keeps the
        first binding and drops the rest.
        """
        wanted: Dict[str, int] = {}
        for channel, endpoint in (mapping or {}).items():
            if channel not in self.channels or endpoint is None:
                continue
            endpoint = int(endpoint)
            if endpoint in wanted.values():
                logger.warning("端点 %s 已映射到 %s，忽略重复映射 %s",
                               endpoint,
                               next(name for name, value in wanted.items()
                                    if value == endpoint), channel)
                continue
            wanted[channel] = endpoint
        self.channel_map = wanted
        for (channel, _frame_id, _extended), info in self._messages.items():
            info.chn = wanted.get(channel, self.chn)

    # ---------- 加载 ----------

    def load(self, progress=None) -> bool:
        """解析数据库；同一文件（大小/修改时间未变）第二次起直接读缓存。"""
        if self._load_cache(progress):
            return True
        loaded = self._load_uncached(progress)
        if loaded:
            self._save_cache()
        return loaded

    def _cache_file(self) -> Optional[str]:
        """缓存路径。文件大小、修改时间、对齐参数任一变化就换 key。"""
        try:
            stat = os.stat(self.path)
        except OSError:
            return None
        key = "|".join((
            os.path.abspath(self.path), str(stat.st_size),
            str(int(stat.st_mtime)), str(self.chn), self.dbc_dir or "",
            ",".join(self.extra_buses), app_meta.HOST_VERSION,
            str(_CACHE_SCHEMA)))
        digest = hashlib.sha1(key.encode("utf-8")).hexdigest()
        return os.path.join(paths.db_cache_dir(), f"{digest}.pkl")

    def _load_cache(self, progress=None) -> bool:
        path = self._cache_file()
        if not path or not os.path.isfile(path):
            return False
        try:
            with open(path, "rb") as handle:
                cached = pickle.load(handle)
        except Exception as error:
            logger.warning("数据库缓存读取失败，重新解析: %s", error)
            return False
        if not isinstance(cached, CanDatabase) or cached.path != self.path:
            return False
        if progress:
            progress("读取解析缓存…")
        self.__dict__.update(cached.__dict__)
        logger.info("已从缓存加载 %s：%d 条报文", self.name, len(self._messages))
        return True

    def _save_cache(self):
        # native 后端持有 ctypes 句柄，pickle 不了；解析失败的结果也不缓存。
        if self._native is not None or self.load_error:
            return
        path = self._cache_file()
        if not path:
            return
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            temporary = path + ".tmp"
            with open(temporary, "wb") as handle:
                pickle.dump(self, handle, protocol=pickle.HIGHEST_PROTOCOL)
            os.replace(temporary, path)
        except Exception as error:
            logger.debug("写数据库缓存失败（不影响使用）: %s", error)

    def _load_uncached(self, progress=None) -> bool:
        backend = os.environ.get("BUSSPY_DB_BACKEND", "auto").lower()
        is_dbc = self.path.lower().endswith(".dbc")
        if (is_dbc and backend != "cantools" and NativeDatabase is not None
                and native_available()):
            if progress:
                progress("加载 DBC（native）…")
            try:
                self._native = NativeDatabase.load(self.path)
                self._backend = "native"
                self._index_native()
                logger.info("已加载 %s（native）：%d 条报文",
                            self.name, len(self._messages))
                return True
            except Exception as error:
                logger.warning("native DBC 加载失败，回退 cantools: %s", error)
                self._native = None
        if not HAVE_CANTOOLS:
            self.load_error = "缺少 cantools，且 native 后端不可用"
            logger.error(self.load_error)
            return False
        if progress:
            progress("加载信号定义…")
        try:
            self._db = cantools.database.load_file(self.path, strict=False)
        except Exception as error:
            # ARXML 变体很多，cantools 解不了的要如实报错而不是静默空库，
            # 否则用户会以为加载成功但一条报文都认不出来。
            self.load_error = f"{type(error).__name__}: {error}"
            logger.error("加载数据库失败 %s: %s", self.path, self.load_error)
            return False
        if self.path.lower().endswith(".arxml"):
            self.network = self._load_arxml_network(
                progress=progress, backend=backend)
            if self.network and not self.network.e2e:
                self.network.e2e = parse_arxml_e2e(self.path, progress)
            if self.network and self.dbc_dir:
                from BusSpyTool.core.dbc_align import align_network
                self._dbc_buses = align_network(
                    self.network, self.dbc_dir, self.extra_buses, progress)
            self.active_channel = (self.network.channels[0]
                                   if self.network.channels else None)
            self.simulated_nodes = ({self.network.ecu}
                                    if self.network.ecu else set())
            self._index_arxml()
            self._build_e2e_configs()
        else:
            self._index()
        self._backend = "cantools"
        logger.info("已加载 %s：%d 条报文", self.name, len(self._messages))
        return True

    def _index_native(self):
        self._messages.clear()
        self._by_name.clear()
        metadata = self._native.metadata
        for message in metadata.get("messages", []):
            signals = []
            for signal in message.get("signals", []):
                choices = {int(choice["value"]): choice["text"]
                           for choice in signal.get("choices", [])}
                signals.append(SignalInfo(
                    name=signal["name"],
                    start_bit=int(signal["start_bit"]),
                    length=int(signal["length"]),
                    byte_order=("little_endian" if signal["little_endian"]
                                else "big_endian"),
                    is_signed=bool(signal["signed"]),
                    factor=float(signal["factor"]),
                    offset=float(signal["offset"]),
                    unit=signal.get("unit", ""),
                    minimum=signal.get("minimum"),
                    maximum=signal.get("maximum"),
                    comment=signal.get("comment", ""),
                    choices=choices,
                    is_multiplexer=bool(signal.get("is_multiplexer")),
                    is_multiplexed=bool(signal.get("is_multiplexed")),
                    mux_value=int(signal.get("mux_value", 0)),
                    initial=self._initial_of(signal),
                ))
            info = MessageInfo(
                name=message["name"],
                frame_id=int(message["frame_id"]),
                length=int(message["length"]),
                chn=self.chn,
                is_extended=bool(message["extended"]),
                is_fd=bool(message["is_fd"]),
                cycle_ms=message.get("cycle_ms"),
                senders=([message["sender"]]
                         if message.get("sender") else []),
                receivers=sorted(set(message.get("receivers", []))
                                 - {"Vector__XXX"}),
                signals=signals,
            )
            self._messages[(None, info.frame_id, info.is_extended)] = info
            self._by_name[info.name] = info
        for warning in metadata.get("warnings", []):
            logger.warning("DBC native: %s", warning)

    def _index(self):
        self._messages.clear()
        self._by_name.clear()
        for msg in getattr(self._db, "messages", []):
            info = MessageInfo(
                name=msg.name,
                frame_id=msg.frame_id,
                length=msg.length,
                chn=self.chn,
                is_extended=bool(msg.is_extended_frame),
                is_fd=bool(getattr(msg, "is_fd", False)),
                cycle_ms=getattr(msg, "cycle_time", None),
                senders=list(getattr(msg, "senders", []) or []),
                receivers=sorted(set(getattr(msg, "receivers", []) or [])
                                 - {"Vector__XXX"}),
                comment=getattr(msg, "comment", "") or "",
                signals=[self._signal_info(s) for s in getattr(msg, "signals", [])],
            )
            self._messages[(None, info.frame_id, info.is_extended)] = info
            self._by_name[info.name] = info

    def _load_arxml_network(self, progress=None, backend="auto"):
        """Native routing metadata when available, Python fallback otherwise."""
        if (backend != "cantools" and scan_arxml is not None
                and native_available()):
            if progress:
                progress("解析 ARXML 通道/路由元数据（native）…")
            try:
                data = scan_arxml(self.path)
                frames = [
                    ArxmlFrame(
                        name=frame["name"],
                        channel=frame.get("channel", ""),
                        frame_id=int(frame.get("frame_id", 0)),
                        is_extended=bool(frame.get("extended", False)),
                        length=int(frame.get("length", 0)),
                        is_fd=bool(frame.get("is_fd", False)),
                        direction=frame.get("direction", "rx"),
                        sender=frame.get("sender", ""),
                        receivers=list(frame.get("receivers", [])),
                    )
                    for frame in data.get("frames", [])
                ]
                network = ArxmlNetwork(
                    ecu=data.get("ecu", "ECU"),
                    channels=list(data.get("channels", [])),
                    nodes=list(data.get("nodes", [])),
                    frames=frames,
                )
                logger.info("ARXML 路由元数据（native）：%d 通道 / %d 节点 / %d 帧",
                            len(network.channels), len(network.nodes),
                            len(network.frames))
                return network
            except Exception as error:
                logger.warning("native ARXML 元数据失败，回退 Python: %s", error)
        return parse_arxml_network(self.path, progress=progress)

    def _build_e2e_configs(self):
        """Map ARXML E2E protections onto loaded message signal names."""
        self.e2e_configs = {}
        if not self.network:
            return
        messages = self.messages
        normalised: Dict[str, str] = {}

        def norm(name: str) -> str:
            value = normalised.get(name)
            if value is not None:
                return value
            value = name
            if value.startswith("is") and len(value) > 2 and value[2].isupper():
                value = value[2:]
            value = _TRAILING_INDEX.sub("", value)
            normalised[name] = value
            return value

        # 每个报文的信号名只归一化一次：按保护项重扫全部信号在 ARXML 上是
        # 保护项数 × 信号总数次正则，实测 4000 万次，占了整次加载的八成。
        names_per_message = [{norm(signal.name) for signal in info.signals}
                             for info in messages]

        for protection in getattr(self.network, "e2e", []) or []:
            candidates = []
            group_names = {norm(name) for name in
                           (protection.signal_names or protection.targets)}
            for index, info in enumerate(messages):
                overlap = len(group_names & names_per_message[index])
                if overlap:
                    candidates.append((overlap, index, info))
            if not candidates:
                continue
            candidates.sort(key=lambda item: item[0], reverse=True)
            info = candidates[0][2]
            # Keep the DBC/ARXML signal order: the legacy G CRC feeds signal
            # values in message order, not in the arbitrary protection order.
            wanted = {norm(name) for name in protection.signal_names}
            signals = []
            for signal in info.signals:
                if norm(signal.name) not in wanted:
                    continue
                signals.append(E2ESignal(
                    name=signal.name, start_bit=signal.start_bit,
                    length=signal.length,
                    byte_order=signal.byte_order,
                    is_counter=norm(signal.name).endswith("Cntr")))
            crc = next((s for s in signals
                        if norm(s.name).endswith("Chks")), None)
            counter = next((s for s in signals
                            if norm(s.name).endswith("Cntr")), None)
            if not signals or crc is None or counter is None:
                continue
            profile = protection.profile or "G"
            standard = normalise_profile(profile) != "G"
            group = E2EGroup(
                name=protection.name, profile=profile,
                data_id=protection.data_id, signals=signals,
                crc_signal=crc, counter_signal=counter,
                # AUTOSAR profiles use byte/bit offsets relative to the start
                # of the frame; legacy G uses the signal table instead.
                byte_offset=0,
                data_length_bits=(info.length * 8) if standard else 0,
                crc_offset_bits=protection.crc_offset_bits,
                counter_offset_bits=protection.counter_offset_bits,
                data_id_mode=protection.data_id_mode,
            )
            config = self.e2e_configs.get(info.name)
            if config is None:
                self.e2e_configs[info.name] = E2EConfig(info.name, [group])
            else:
                config.groups.append(group)
                config.counters.append(0)

    def _index_arxml(self):
        self._messages.clear()
        self._by_name.clear()
        self._signal_messages = {}
        by_name = {msg.name: msg for msg in getattr(self._db, "messages", [])}
        dbc_by_channel = {channel: bus.by_name
                          for channel, bus in (self._dbc_buses or {}).items()}
        for frame in self.network.frames:
            message = by_name.get(frame.name)
            if message is None or not getattr(message, "signals", None):
                # ADCU 的 extract 只带本 ECU 的端口，对端帧在文件里只有帧端口、
                # 没有信号定义；这种帧的信号只能来自对齐用的 DBC。
                dbc_message = dbc_by_channel.get(frame.channel, {}).get(frame.name)
                if dbc_message is not None:
                    message = dbc_message
            length = frame.length or (message.length if message else 0)
            is_fd = frame.is_fd or bool(getattr(message, "is_fd", False))
            info = MessageInfo(
                name=frame.name,
                frame_id=frame.frame_id,
                length=length,
                chn=self.chn,
                is_extended=frame.is_extended,
                is_fd=is_fd,
                cycle_ms=(frame.cycle_ms
                          if frame.cycle_ms is not None
                          else getattr(message, "cycle_time", None)),
                senders=[frame.sender],
                comment=getattr(message, "comment", "") or "",
                signals=([self._signal_info(s)
                          for s in getattr(message, "signals", [])]
                         if message else []),
                channel=frame.channel,
                direction=frame.direction,
                sender=frame.sender,
                receivers=list(frame.receivers),
            )
            key = (frame.channel, frame.frame_id, frame.is_extended)
            self._messages[key] = info
            self._by_name[frame.name] = info
            self._signal_messages[key] = message

    @staticmethod
    def _initial_of(source) -> Optional[float]:
        """信号初值（GenSigStartValue / INITIAL-VALUE）；取不到就是 None。"""
        value = (source.get("initial") if isinstance(source, dict)
                 else getattr(source, "initial", None))
        if value is None:
            return None
        try:
            return float(value)
        except (TypeError, ValueError):
            return None

    @staticmethod
    def _signal_info(sig) -> SignalInfo:
        choices = {}
        raw_choices = getattr(sig, "choices", None) or {}
        for key, value in raw_choices.items():
            try:
                choices[int(key)] = str(value)
            except (TypeError, ValueError):
                continue
        return SignalInfo(
            name=sig.name,
            start_bit=sig.start,
            length=sig.length,
            byte_order=getattr(sig, "byte_order", "little_endian"),
            is_signed=bool(getattr(sig, "is_signed", False)),
            factor=getattr(sig, "scale", 1.0) or 1.0,
            offset=getattr(sig, "offset", 0.0) or 0.0,
            unit=getattr(sig, "unit", "") or "",
            minimum=getattr(sig, "minimum", None),
            maximum=getattr(sig, "maximum", None),
            comment=getattr(sig, "comment", "") or "",
            choices=choices,
            initial=CanDatabase._initial_of(sig),
        )

    # ---------- 查询 ----------

    @property
    def messages(self) -> List[MessageInfo]:
        return list(self._messages.values())

    @property
    def nodes(self) -> List[str]:
        if self.network:
            return list(self.network.nodes)
        names = set()
        for info in self._messages.values():
            names.update(info.senders)
            names.update(info.receivers)
        names.discard("Vector__XXX")
        return sorted(names)

    def message_by_id(self, frame_id: int, is_extended: bool = False,
                      chn: Optional[int] = None) -> Optional[MessageInfo]:
        if self.network:
            channel = (self.channel_for_endpoint(chn) if chn is not None
                       else self.active_channel)
            if channel is None:
                return None
            return self._messages.get((channel, frame_id, is_extended))
        return self._messages.get((None, frame_id, is_extended))

    def message_by_name(self, name: str) -> Optional[MessageInfo]:
        return self._by_name.get(name)

    def set_selection(self, channel: Optional[str] = None,
                      nodes: Optional[Iterable[str]] = None,
                      monitored_nodes: Optional[Iterable[str]] = None):
        """Select the active ARXML cluster and the ECUs to simulate.

        DBC 没有 cluster 概念，channel 参数会被忽略；simulated_nodes 仍然可用来
        决定一条报文相对被模拟节点是 TX 还是 RX。monitored_nodes 只用于界面
        标识，不参与发送方向判断。通道→端点映射由 set_channel_map 单独维护，
        这里只改视图通道。
        """
        if self.network:
            if channel in self.network.channels:
                self.active_channel = channel
            if nodes is not None:
                self.simulated_nodes = {node for node in nodes
                                        if node in self.network.nodes}
            if monitored_nodes is not None:
                self.monitored_nodes = {node for node in monitored_nodes
                                        if node in self.network.nodes}
            self.monitored_nodes.difference_update(self.simulated_nodes)
            self._build_e2e_configs()
            return
        if nodes is not None:
            known = set(self.nodes)
            self.simulated_nodes = {node for node in nodes
                                    if node in known}
        if monitored_nodes is not None:
            known = set(self.nodes)
            self.monitored_nodes = {node for node in monitored_nodes
                                    if node in known}
        self.monitored_nodes.difference_update(self.simulated_nodes)

    def node_role(self, node: str) -> str:
        """simulated / monitored / ''（未标记）。"""
        if node in self.simulated_nodes:
            return "simulated"
        if node in self.monitored_nodes:
            return "monitored"
        return ""

    def message_is_tx(self, info: MessageInfo,
                      nodes: Optional[Iterable[str]] = None) -> bool:
        """Whether the selected simulated node(s) transmit this frame."""
        if not self.network:
            selected = (set(nodes) if nodes is not None
                        else set(self.simulated_nodes))
            # 没选节点时保持旧行为：DBC 里的报文都可以发。
            if not selected:
                return True
            return bool(selected & set(info.senders))
        selected = set(nodes) if nodes is not None else set(self.simulated_nodes)
        if not selected:
            return False
        if info.direction == "rx":
            return info.sender in selected
        if info.direction == "tx":
            return self.network.ecu in selected
        return True

    def messages_for_tx(self, nodes: Optional[Iterable[str]] = None) -> List[MessageInfo]:
        return [info for info in self.messages
                if self.message_is_tx(info, nodes)]

    def message_is_rx(self, info: MessageInfo,
                      nodes: Optional[Iterable[str]] = None) -> bool:
        return not self.message_is_tx(info, nodes)

    # ---------- 编解码 ----------

    def _signal_message(self, info: Optional[MessageInfo] = None,
                        name: Optional[str] = None):
        """这条报文的信号定义由哪个 cantools 报文提供。"""
        if info is None and name is not None:
            info = self._by_name.get(name)
        if info is not None:
            message = self._signal_messages.get(
                (info.channel, info.frame_id, info.is_extended))
            if message is not None:
                return message
        lookup = info.name if info is not None else name
        if self._db is None or not lookup:
            return None
        return self._db.get_message_by_name(lookup)

    def decode(self, info: MessageInfo, data: bytes) -> Optional[dict]:
        """按报文定义解码，避免同 ID 跨通道时取错定义。"""
        if self._native is not None:
            return self._native.decode(info.name, data)
        try:
            message = self._signal_message(info)
            if message is None:
                return None
            return message.decode(
                data, decode_choices=False, allow_truncated=True)
        except Exception as error:
            # Trace 是热路径，解不开就当 raw 显示，不能每帧刷日志（一秒几千条）。
            # 但**第一次**失败必须记一笔：参数名写错这类问题会让所有信号都解不出来，
            # 若完全静默就只能看到「波形图是空的」而毫无线索。
            if not self._decode_warned:
                self._decode_warned = True
                logger.warning(
                    "解码失败 %s id=0x%X（后续同类不再记录）: %s: %s",
                    self.name, info.frame_id, type(error).__name__, error)
            return None

    def _arxml_unused_bit_pattern(self, name: str) -> Optional[int]:
        """ARXML 声明的未使用位填充值。

        信号来自对齐 DBC 时，编码用的是 DBC 报文（cantools 给 DBC 写死 0xff），
        但填充值必须以 ARXML 帧的声明为准。
        """
        if self._db is None or not self.network:
            return None
        try:
            message = self._db.get_message_by_name(name)
        except Exception:
            return None
        pattern = getattr(message, "unused_bit_pattern", None)
        return None if pattern is None else int(pattern)

    def encode(self, name: str, values: dict) -> Optional[bytes]:
        """按信号值编码一帧。"""
        if self._native is not None:
            return self._native.encode(name, values)
        try:
            message = self._signal_message(None, name)
            if message is None:
                return None
            pattern = self._arxml_unused_bit_pattern(name)
            if (pattern is not None
                    and getattr(message, "unused_bit_pattern", None) != pattern):
                # 不能直接改共享的 cantools 报文，copy 一份再设。
                message = copy.copy(message)
                message.unused_bit_pattern = pattern
            return message.encode(values, strict=False, padding=True)
        except Exception as error:
            logger.warning("编码 %s 失败: %s", name, error)
            return None

    def close(self):
        if self._native is not None:
            self._native.close()
            self._native = None

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


class DatabaseManager:
    """多数据库管理，仿 CANoe 的「数据库」节点 / TSMaster 的数据库列表。

    一条总线可挂多个 DBC（区域架构常见）。解码时按加载顺序找第一个认得的，
    与 CANoe 的行为一致。
    """

    def __init__(self):
        self._dbs: List[CanDatabase] = []

    def __len__(self):
        return len(self._dbs)

    @property
    def databases(self) -> List[CanDatabase]:
        return list(self._dbs)

    @property
    def message_count(self) -> int:
        return sum(len(db.messages) for db in self._dbs)

    def endpoints(self) -> List[int]:
        """已加载数据库绑定的硬件端点 ID（回放通道映射用）。"""
        found = set()
        for database in self._dbs:
            if database.network:
                found.update(database.channel_map.values())
            else:
                found.add(database.chn)
        return sorted(found)

    def add(self, path: str, chn: int = 0, progress=None,
            channel: Optional[str] = None,
            nodes: Optional[Iterable[str]] = None) -> CanDatabase:
        db = CanDatabase(path, chn)
        db.load(progress=progress)
        if db.network and channel is not None:
            db.set_selection(channel, nodes)
            db.set_channel_map({channel: chn})
        elif nodes is not None:
            db.set_selection(None, nodes)
        self._dbs.append(db)
        return db

    def add_loaded(self, db: CanDatabase) -> CanDatabase:
        self._dbs.append(db)
        return db

    def remove(self, path: str):
        keep = []
        for db in self._dbs:
            if db.path == path:
                db.close()
            else:
                keep.append(db)
        self._dbs = keep

    def clear(self):
        for db in self._dbs:
            db.close()
        self._dbs.clear()

    def lookup(self, frame_id: int, is_extended: bool = False,
               chn: Optional[int] = None) -> Optional[MessageInfo]:
        """按 (通道, frame_id, extended) 查找；chn=None 时兼容旧调用。

        同一 ID 在不同通道可以是完全不同的报文，不能跨通道借用定义。
        端点没映射任何通道时返回 None：帧照常显示，只是不解码。
        """
        for db in self._dbs:
            if chn is not None and not db.serves_endpoint(chn):
                continue
            info = db.message_by_id(frame_id, is_extended, chn)
            if info is not None:
                return info
        return None

    def decode(self, frame_id: int, data: bytes, is_extended: bool = False,
               chn: Optional[int] = None):
        """返回 (MessageInfo, {信号名: 值})，认不出返回 (None, None)。"""
        for db in self._dbs:
            if chn is not None and not db.serves_endpoint(chn):
                continue
            info = db.message_by_id(frame_id, is_extended, chn)
            if info is None:
                continue
            return info, db.decode(info, data)
        return None, None

    def decode_message(self, info: MessageInfo, data: bytes) -> Optional[dict]:
        database = self.database_for_message(info)
        return database.decode(info, data) if database is not None else None

    def database_for_message(self, info: MessageInfo) -> Optional[CanDatabase]:
        """Return the database that owns this exact message definition."""
        for database in self._dbs:
            if any(candidate is info
                   for candidate in database._messages.values()):
                return database
        return None

    def node_role(self, node: str) -> str:
        """节点在任一数据库里的角色：simulated / monitored / ''。"""
        for database in self._dbs:
            role = database.node_role(node)
            if role:
                return role
        return ""

    def message_role(self, info: Optional[MessageInfo]) -> str:
        """报文发送方节点的角色，界面据此区分模拟帧与监视帧。"""
        sender = info.sender_name if info is not None else ""
        return self.node_role(sender) if sender else ""

    def e2e_config_for_message(
            self, info: MessageInfo) -> Optional[E2EConfig]:
        database = self.database_for_message(info)
        if database is None:
            return None
        return database.e2e_configs.get(info.name)

    def messages_for_identity(
            self, name: str, frame_id: int, is_extended: bool, chn: int,
            channel: Optional[str] = None,
            database_path: Optional[str] = None) -> List[MessageInfo]:
        wanted_path = (os.path.normcase(os.path.abspath(database_path))
                       if database_path else None)
        matches = []
        for database in self._dbs:
            if (wanted_path is not None
                    and os.path.normcase(os.path.abspath(database.path))
                    != wanted_path):
                continue
            for info in database._messages.values():
                if (info.name != name or info.frame_id != frame_id
                        or info.is_extended != is_extended):
                    continue
                if channel is not None:
                    # ARXML：通道名已经唯一确定定义，端点可能因改映射而变。
                    if info.channel != channel:
                        continue
                elif chn is not None and info.chn != chn:
                    continue
                matches.append(info)
        return matches

    def encode_message(self, info: MessageInfo,
                       values: Dict[str, float]) -> Optional[bytes]:
        """Encode values using the database that owns this exact message."""
        database = self.database_for_message(info)
        return database.encode(info.name, values) if database is not None else None

    def all_messages(self, tx_only: bool = False) -> List[MessageInfo]:
        out = []
        for db in self._dbs:
            out.extend(db.messages_for_tx() if tx_only else db.messages)
        return out

    def set_selection(self, channel: str,
                      nodes: Iterable[str]) -> None:
        nodes = list(nodes)
        for db in self._dbs:
            db.set_selection(channel if db.network else None, nodes)
