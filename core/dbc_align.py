#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :dbc_align.py
@Description  :用 DBC 目录对齐 ARXML 的发送方 / 接收方 / 节点

ADCU 的 ARXML extract 只带本 ECU 自己的 frame port，对端 ECU 在文件里根本不
存在，所以「谁发的这帧」不能靠帧名前缀猜（`BcmZCUDCANFD1NMFr` 的真实发送方
是 ESC，猜出来是 BCM）。自动化测试框架的做法是让 DBC 覆盖 ARXML 的 tx/rx，
并把 ARXML 里完全没有的总线整条从 DBC 补进来；这里实现同一套规则，两个工具
对同一批原料给出同样的节点。

规则与框架保持一致：
  * 报文先按名字匹配 DBC，名字查不到再按 (frame_id, 扩展位) 兜底
  * 发送方：DBC sender 不含 ADCU/ASDM 时覆盖；ASDM/ADCU9/ADCU20 归一到本 ECU
  * 接收方：ARXML 端口里的接收方与 DBC receivers 取并集，别名同样归一
  * ARXML 里没有的报文从 DBC 补进对应通道（跳过带 VectFr 的帧）
"""
from __future__ import annotations

import os
from typing import Dict, Iterable, List, Optional

from BusSpyTool.core.arxml_network import ArxmlFrame, ArxmlNetwork
from BusSpyTool.utils.logger import logger

# DBC 里这些节点名指的就是本 ECU，框架统一改写成 ARXML 的 ECU 名。
ECU_ALIASES = {"ASDM", "ADCU9", "ADCU20"}


def find_bus_dbc(dbc_dir: str, bus_name: str) -> Optional[str]:
    """挑出某条总线对应的 DBC。

    故意照搬框架的规则：目录里第一个文件名含 ``<总线>_`` 的条目（排除 ``.ini``）。
    superset 目录里同一条总线有几十个按 ECU 组合切出来的变体，发送方互相矛盾
    —— 纯 ``Superset_<总线>_`` 文件把 ``BcmZCUDCANFD1NMFr`` 记成 BBM，而框架挑中
    的 ADCU 变体记的是 ESC。在这里"挑个好看的"会让我们和框架的输出悄悄分叉。
    """
    if not dbc_dir or not os.path.isdir(dbc_dir):
        return None
    token = f"{bus_name}_"
    for name in os.listdir(dbc_dir):
        if token in name and ".ini" not in name:
            path = os.path.join(dbc_dir, name)
            logger.info("总线 %s 使用 DBC：%s", bus_name, name)
            return path
    return None


class DbcBus:
    """一条总线的 DBC，报文按名优先查找。"""

    def __init__(self, path: str):
        import cantools
        self.path = path
        self.db = cantools.database.load_file(path, strict=False)
        self.by_name = {message.name: message for message in self.db.messages}
        self.by_id: Dict[tuple, object] = {}
        for message in self.db.messages:
            self.by_id.setdefault(
                (int(message.frame_id), bool(message.is_extended_frame)),
                message)

    def find(self, name: str, frame_id: int, is_extended: bool):
        message = self.by_name.get(name)
        if message is not None:
            return message
        return self.by_id.get((int(frame_id), bool(is_extended)))


def _apply_nodes(frame: ArxmlFrame, message, ecu: str) -> None:
    """按 DBC 覆盖一帧的发送方 / 接收方，并重算相对本 ECU 的方向。"""
    receivers = [ecu if node in ECU_ALIASES else node
                 for node in (frame.receivers or [])]
    if message is not None:
        senders = list(getattr(message, "senders", []) or [])
        if senders:
            sender = senders[0]
            if "ADCU" not in sender and "ASDM" not in sender:
                frame.sender = sender
            elif sender in ECU_ALIASES:
                frame.sender = ecu
        for node in getattr(message, "receivers", []) or []:
            name = ecu if node in ECU_ALIASES else node
            if name not in receivers:
                receivers.append(name)
    frame.receivers = sorted(set(receivers))
    frame.direction = "tx" if frame.sender == ecu else "rx"


def _frame_from_message(message, channel: str, ecu: str) -> ArxmlFrame:
    length = int(getattr(message, "length", 0) or 0)
    frame = ArxmlFrame(
        name=message.name,
        channel=channel,
        frame_id=int(message.frame_id),
        is_extended=bool(message.is_extended_frame),
        length=length,
        is_fd=bool(getattr(message, "is_fd", False)) or length > 8,
        direction="rx",
        sender="",
        receivers=[],
    )
    _apply_nodes(frame, message, ecu)
    if not frame.sender:
        # DBC 发送方是别的 ADCU 变体时保留原名，节点才不会被吞掉。
        senders = list(getattr(message, "senders", []) or [])
        frame.sender = senders[0] if senders else ecu
        frame.direction = "tx" if frame.sender == ecu else "rx"
    cycle = getattr(message, "cycle_time", None)
    if cycle:
        frame.cycle_ms = float(cycle)
    return frame


def align_network(network: ArxmlNetwork, dbc_dir: str,
                  extra_buses: Iterable[str] = (),
                  progress=None) -> Dict[str, DbcBus]:
    """用 DBC 目录对齐 ARXML 网络元数据，返回各总线已加载的 DBC。

    返回值给调用方解析「只在 DBC 里存在」的报文信号用。
    """
    ecu = network.ecu
    buses: Dict[str, DbcBus] = {}
    channels = list(network.channels)
    for bus in extra_buses or ():
        if bus and bus not in channels:
            channels.append(bus)

    by_channel: Dict[str, List[ArxmlFrame]] = {}
    for frame in network.frames:
        by_channel.setdefault(frame.channel, []).append(frame)

    for channel in channels:
        path = find_bus_dbc(dbc_dir, channel)
        if not path:
            logger.warning("DBC 目录里没有 %s 对应的 DBC，跳过对齐", channel)
            continue
        if progress:
            progress(f"对齐 DBC：{channel}…")
        try:
            bus = DbcBus(path)
        except Exception as error:
            logger.warning("加载 %s 失败，跳过对齐: %s", path, error)
            continue
        buses[channel] = bus
        existing = by_channel.get(channel, [])
        for frame in existing:
            message = bus.find(frame.name, frame.frame_id, frame.is_extended)
            _apply_nodes(frame, message, ecu)
            cycle = getattr(message, "cycle_time", None) if message else None
            if cycle:
                frame.cycle_ms = float(cycle)
        known = {frame.name for frame in existing}
        for message in bus.db.messages:
            if message.name in known or "VectFr" in message.name:
                continue
            network.frames.append(_frame_from_message(message, channel, ecu))

    nodes = set(network.nodes) | {ecu}
    for frame in network.frames:
        if frame.sender:
            nodes.add(frame.sender)
        nodes.update(frame.receivers)
    network.nodes = [ecu] + sorted(nodes - {ecu})
    network.channels = channels
    return buses
