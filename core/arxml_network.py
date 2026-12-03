#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""ARXML network metadata: channels, frame directions and ECU roles.

cantools indexes messages by frame id and therefore cannot represent the same
id on different CAN channels. This parser reads the raw AUTOSAR XML just far
enough to recover:

    channel name, frame id, FD flag, length, TX/RX direction vs. this ECU,
    sender ECU and peer ECUs

The ECU extract (for example ADCU11) only contains its own frame ports, so the
peer end of an incoming frame is taken from the frame name prefix
(Bcm..., Pscm..., Flr...). That is the same naming convention used by the SDB.
"""
from __future__ import annotations

import os
import re
from dataclasses import dataclass, field
from typing import Callable, Dict, Iterable, List, Optional, Tuple

try:  # lxml is optional, but is 2-3x faster on 150-180 MB SDB files.
    from lxml import etree as ET
except ImportError:  # pragma: no cover - standard library fallback
    import xml.etree.ElementTree as ET

NS = "{http://autosar.org/schema/r4.0}"


@dataclass
class ArxmlFrame:
    name: str
    channel: str
    frame_id: int
    is_extended: bool
    length: int
    is_fd: bool
    direction: str          # "tx" / "rx" relative to the ECU extract
    sender: str             # ECU name for tx; peer name for rx
    receivers: List[str] = field(default_factory=list)
    cycle_ms: Optional[float] = None


@dataclass
class ArxmlNetwork:
    ecu: str
    channels: List[str]
    nodes: List[str]
    frames: List[ArxmlFrame]

    def channel_frames(self, channel: str) -> List[ArxmlFrame]:
        return [frame for frame in self.frames if frame.channel == channel]


def _short_name(element) -> Optional[str]:
    child = element.find(NS + "SHORT-NAME")
    return child.text if child is not None and child.text else None


def _text(element, tag: str) -> Optional[str]:
    child = element.find(NS + tag)
    return child.text if child is not None and child.text else None


def _normalise_channel(name: str) -> str:
    return re.sub(r"[^a-z0-9]", "", name.lower())


def _prefix_from_name(name: str, channels: Iterable[str]) -> str:
    """Best-effort peer prefix from an SDB frame name.

    Frame names look like ``AdcuZCUCANFD1Fr34`` / ``PscmChasCANFD1Fr04``.
    The channel token is removed case-insensitively; what remains before it is
    the sender. ``ToAsdm`` forwarding suffixes are stripped for incoming
    frames.
    """
    # SDB frame names use short channel stems (ZCUD, Chas, SafetyCanFD13),
    # which do not always equal the cluster short name (ZCU_CANFD1,
    # ChassisCANFD1). Split on those stems first.
    stem = re.match(
        r"^(.+?)(?:ZCUD?|Chas(?:sis)?|SafetyCanFD\d+|CanFD\d+|ADRedundancyCANFD)",
        name, flags=re.IGNORECASE)
    if stem and stem.group(1):
        prefix = stem.group(1)
    else:
        lowered = name.lower()
        for channel in channels:
            token = _normalise_channel(channel)
            if not token:
                continue
            index = lowered.find(token)
            if index > 0:
                prefix = name[:index]
                break
        else:
            match = re.match(r"^([A-Za-z][A-Za-z0-9]*)", name)
            prefix = match.group(1) if match else name
    prefix = re.sub(r"ToAsdm.*$", "", prefix, flags=re.IGNORECASE)
    prefix = re.sub(r"(?:Fr|Frame)\d+$", "", prefix, flags=re.IGNORECASE)
    return prefix or "UNKNOWN"


def _canonical_node(prefix: str, ecu: str) -> str:
    lowered = prefix.lower()
    if (lowered.startswith("adcu") or lowered.startswith("asdm")
            or lowered in {"asdm", "adcu"}):
        return ecu
    aliases = {
        "bcm": "BCM", "rbcm": "RBCM", "rbcmad": "RBCM",
        "pscm": "PSCM", "pscm2b": "PSCM", "sccm": "SCCM", "scm": "SCM",
        "dhu": "DHU", "ihu": "IHU", "ihuhud": "IHU_HUD",
        "zcu": "ZCU", "zcud": "ZCU", "zcup": "ZCU_P",
        "pas": "PAS", "flr": "FLR", "fsrl": "FSRL", "fsrr": "FSRR",
        "sodl": "SODL", "sodr": "SODR", "ecm": "ECM", "dim": "DIM",
        "rasm": "RASM", "sas": "SAS", "clcp": "CLCP",
        "xcmxcu": "XCM_XCU",
    }
    if lowered in aliases:
        return aliases[lowered]
    return re.sub(r"[^A-Za-z0-9_]", "", prefix).upper() or "UNKNOWN"


def parse_arxml_network(
        path: str,
        progress: Optional[Callable[[str], None]] = None) -> ArxmlNetwork:
    """Parse channel/frame metadata without loading the huge signal tree."""
    ecu = ""
    channel_names: List[str] = []
    triggerings: List[Tuple[str, str, int, bool, bool, str, List[str]]] = []
    lengths: Dict[str, int] = {}
    seen = 0

    for event, element in ET.iterparse(path, events=("end",)):
        seen += 1
        if progress and seen % 5000 == 0:
            progress("解析 ARXML 通道/帧…")
        tag = element.tag
        if tag == NS + "ECU-INSTANCE":
            name = _short_name(element)
            if name and not ecu:
                ecu = name
            element.clear()
        elif tag == NS + "CAN-FRAME":
            name = _short_name(element)
            length = _text(element, "FRAME-LENGTH")
            if name and length:
                try:
                    lengths[name] = int(length)
                except ValueError:
                    pass
            element.clear()
        elif tag == NS + "CAN-CLUSTER":
            for physical in element.iter(NS + "CAN-PHYSICAL-CHANNEL"):
                channel = (_short_name(physical) or _short_name(element)
                           or "CAN")
                if channel not in channel_names:
                    channel_names.append(channel)
                for trig in physical.iter(NS + "CAN-FRAME-TRIGGERING"):
                    frame_ref = trig.find(NS + "FRAME-REF")
                    if frame_ref is None or not frame_ref.text:
                        continue
                    frame_name = frame_ref.text.rsplit("/", 1)[-1]
                    identifier = _text(trig, "IDENTIFIER")
                    try:
                        frame_id = int(identifier) if identifier else -1
                    except ValueError:
                        frame_id = -1
                    extended = ((_text(trig, "CAN-ADDRESSING-MODE") or "")
                                .upper() == "EXTENDED")
                    fd = ((_text(trig, "CAN-FD-FRAME-SUPPORT") or "")
                          .lower() == "true")
                    if not fd:
                        fd = "CAN-FD" in (
                            _text(trig, "CAN-FRAME-TX-BEHAVIOR") or ""
                        ).upper()
                    ports = [ref.text or ""
                             for ref in trig.iter(NS + "FRAME-PORT-REF")]
                    direction = (
                        "tx" if any("FramePort_Out" in port
                                    for port in ports) else "rx")
                    triggerings.append((channel, frame_name, frame_id,
                                        extended, fd, direction, ports))
            element.clear()

    if not ecu:
        ecu = "ECU"

    nodes = {ecu}
    frames: List[ArxmlFrame] = []
    for channel, name, frame_id, extended, fd, direction, _ports in triggerings:
        if frame_id < 0:
            continue
        prefix = _prefix_from_name(name, channel_names)
        if direction == "tx":
            sender = ecu
            peer = _canonical_node(prefix, ecu)
            if peer != ecu:
                nodes.add(peer)
        else:
            sender = _canonical_node(prefix, ecu)
            nodes.add(sender)
        frames.append(ArxmlFrame(
            name=name, channel=channel, frame_id=frame_id,
            is_extended=extended, length=lengths.get(name, 0), is_fd=fd,
            direction=direction, sender=sender,
            receivers=[ecu] if direction == "rx" else [],
        ))

    ordered = [ecu] + sorted(nodes - {ecu})
    if progress:
        progress("解析完成：%d 个通道 / %d 个节点 / %d 帧"
                 % (len(channel_names), len(ordered), len(frames)))
    return ArxmlNetwork(ecu=ecu, channels=channel_names, nodes=ordered,
                        frames=frames)


def frame_is_tx_for(frame: ArxmlFrame, node: str, ecu: str) -> bool:
    """Whether the simulated node transmits this frame."""
    if not node:
        return frame.direction == "tx"
    if node == ecu:
        return frame.direction == "tx"
    return frame.direction == "rx" and frame.sender == node
