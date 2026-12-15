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
When a frame port path does carry an ECU instance, that name is authoritative
and the prefix guess is not used.
"""
from __future__ import annotations

import os
import re
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from typing import Callable, Dict, Iterable, List, Optional, Tuple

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
class ArxmlE2E:
    name: str
    profile: str
    data_id: int
    crc_offset_bits: int
    counter_offset_bits: int
    data_id_mode: int
    targets: List[str] = field(default_factory=list)
    group_name: str = ""
    signal_names: List[str] = field(default_factory=list)


@dataclass
class ArxmlNetwork:
    ecu: str
    channels: List[str]
    nodes: List[str]
    frames: List[ArxmlFrame]
    e2e: List[ArxmlE2E] = field(default_factory=list)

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


def _ecu_from_port_path(path: str) -> Optional[str]:
    """ECU name carried by an absolute FRAME-PORT-REF path.

    AUTOSAR writes ``/EcuInstances/<ECU>/<port>/FramePort_In|Out``. Some
    extracts nest the instance under a cluster path, so the marker segment is
    searched instead of a fixed index. Returns None when the path carries no
    ECU instance, in which case the caller falls back to the frame name.
    """
    segments = [segment for segment in path.split("/") if segment]
    for index, segment in enumerate(segments[:-1]):
        if segment.lower() == "ecuinstances":
            return segments[index + 1]
    return None


def _port_ecus(ports: Iterable[str]) -> Tuple[List[str], List[str], bool]:
    """Split frame ports into sender ECUs, receiver ECUs and an out-port flag."""
    out_ecus: List[str] = []
    in_ecus: List[str] = []
    has_out = False
    for port in ports:
        is_out = "FramePort_Out" in port
        if is_out:
            has_out = True
        name = _ecu_from_port_path(port)
        if not name:
            continue
        target = out_ecus if is_out else in_ecus
        if name not in target:
            target.append(name)
    return out_ecus, in_ecus, has_out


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
    ecu_names: List[str] = []
    channel_names: List[str] = []
    triggerings: List[Tuple[str, str, int, bool, bool, List[str]]] = []
    lengths: Dict[str, int] = {}
    seen = 0

    for event, element in ET.iterparse(path, events=("end",)):
        seen += 1
        if progress and seen % 5000 == 0:
            progress("解析 ARXML 通道/帧…")
        tag = element.tag
        if tag == NS + "ECU-INSTANCE":
            name = _short_name(element)
            if name and name not in ecu_names:
                ecu_names.append(name)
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
                    triggerings.append((channel, frame_name, frame_id,
                                        extended, fd, ports))
            element.clear()

    ecu = ecu_names[0] if ecu_names else "ECU"

    nodes = {ecu}
    nodes.update(ecu_names)
    frames: List[ArxmlFrame] = []
    for channel, name, frame_id, extended, fd, ports in triggerings:
        if frame_id < 0:
            continue
        out_ecus, in_ecus, has_out = _port_ecus(ports)
        prefix = _prefix_from_name(name, channel_names)
        if out_ecus:
            sender = out_ecus[0]
            direction = "tx" if sender == ecu else "rx"
        elif has_out:
            sender = ecu
            direction = "tx"
        else:
            sender = _canonical_node(prefix, ecu)
            direction = "rx"
        nodes.update(out_ecus)
        nodes.update(in_ecus)
        if not out_ecus:
            nodes.add(sender)
        if direction == "tx" and not in_ecus:
            peer = _canonical_node(prefix, ecu)
            if peer != ecu:
                nodes.add(peer)
        receivers = in_ecus or ([ecu] if direction == "rx" else [])
        frames.append(ArxmlFrame(
            name=name, channel=channel, frame_id=frame_id,
            is_extended=extended, length=lengths.get(name, 0), is_fd=fd,
            direction=direction, sender=sender,
            receivers=receivers,
        ))

    ordered = [ecu] + sorted(nodes - {ecu})
    if progress:
        progress("解析完成：%d 个通道 / %d 个节点 / %d 帧"
                 % (len(channel_names), len(ordered), len(frames)))
    return ArxmlNetwork(ecu=ecu, channels=channel_names, nodes=ordered,
                        frames=frames, e2e=parse_arxml_e2e(path))


def parse_arxml_e2e(path: str,
                    progress: Optional[Callable[[str], None]] = None
                    ) -> List[ArxmlE2E]:
    """Read AUTOSAR END-TO-END-PROTECTION sets without a DOM.

    The protection set names a target data prototype; the matching
    SYSTEM-SIGNAL-GROUP gives the signal members.  Frames are matched later
    against the loaded DBC/ARXML signal names.
    """
    groups: Dict[str, List[str]] = {}
    raw: List[dict] = []
    seen = 0
    for _event, element in ET.iterparse(path, events=("end",)):
        seen += 1
        if progress and seen % 5000 == 0:
            progress("解析 ARXML E2E…")
        tag = element.tag
        if tag == NS + "SYSTEM-SIGNAL-GROUP":
            name = _short_name(element)
            refs = [ref.text.rsplit("/", 1)[-1]
                    for ref in element.iter(NS + "SYSTEM-SIGNAL-REF")
                    if ref.text]
            if name and refs:
                groups[name] = refs
            element.clear()
        elif tag == NS + "END-TO-END-PROTECTION":
            name = _short_name(element)
            profile_el = element.find(NS + "END-TO-END-PROFILE")
            if not name or profile_el is None:
                element.clear()
                continue
            category = _text(profile_el, "CATEGORY") or ""
            dataid_el = next(profile_el.iter(NS + "DATA-ID"), None)
            dataid = dataid_el.text if dataid_el is not None else None
            crc = _text(profile_el, "CRC-OFFSET")
            counter = _text(profile_el, "COUNTER-OFFSET")
            mode = _text(profile_el, "DATA-ID-MODE")
            targets = [ref.text.rsplit("/", 1)[-1]
                       for ref in element.iter(NS + "TARGET-DATA-PROTOTYPE-REF")
                       if ref.text]
            try:
                data_id = int(dataid, 0) if dataid else 0
            except ValueError:
                data_id = 0
            raw.append({
                "name": name,
                "profile": category.replace("PROFILE_", "").upper()
                           if category.upper().startswith("PROFILE_")
                           else category.upper(),
                "data_id": data_id,
                "crc_offset_bits": int(crc or 0),
                "counter_offset_bits": int(counter or 8),
                "data_id_mode": int(mode) if mode not in (None, "")
                                else -1,
                "targets": targets,
            })
            element.clear()
    out: List[ArxmlE2E] = []
    for item in raw:
        targets = item["targets"]
        group_name = ""
        for target in targets:
            if target in groups:
                group_name = target
                break
            for name, refs in groups.items():
                if target in refs:
                    group_name = name
                    break
            if group_name:
                break
        if not group_name and targets:
            group_name = targets[0]
        out.append(ArxmlE2E(
            name=item["name"], profile=item["profile"],
            data_id=item["data_id"],
            crc_offset_bits=item["crc_offset_bits"],
            counter_offset_bits=item["counter_offset_bits"],
            data_id_mode=item["data_id_mode"], targets=targets,
            group_name=group_name,
            signal_names=list(groups.get(group_name, targets)),
        ))
    return out


def frame_is_tx_for(frame: ArxmlFrame, node: str, ecu: str) -> bool:
    """Whether the simulated node transmits this frame."""
    if not node:
        return frame.direction == "tx"
    if node == ecu:
        return frame.direction == "tx"
    return frame.direction == "rx" and frame.sender == node
