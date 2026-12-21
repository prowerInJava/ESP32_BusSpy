#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Load E2E groups from the generated legacy ``can_lin_fr_cls`` ``*.py`` files.

The generated class file is data, not executable logic.  We parse it with AST
so importing the project's generated classes (and their dependencies) is not
required.
"""
from __future__ import annotations

import ast
from typing import Any, Dict, List, Optional

from BusSpyTool.core.e2e import E2EConfig, E2EGroup, E2ESignal


def _literal(node, default=None):
    try:
        return ast.literal_eval(node)
    except Exception:
        return default


def _class_attrs(node) -> Dict[str, Any]:
    attrs = {}
    for child in node.body:
        if isinstance(child, ast.Assign) and len(child.targets) == 1:
            target = child.targets[0]
            if isinstance(target, ast.Name):
                attrs[target.id] = _literal(child.value)
    return attrs


def _signal_from_class(node, signal_name: str) -> Optional[E2ESignal]:
    attrs = _class_attrs(node)
    start = attrs.get("startbit", attrs.get("sig_start_bit"))
    length = attrs.get("length", attrs.get("sig_length"))
    order = attrs.get("sig_byteorder", "Intel")
    if not isinstance(start, int) or not isinstance(length, int):
        return None
    return E2ESignal(name=signal_name, start_bit=start, length=length,
                     byte_order=str(order))


def load_e2e_class_file(path: str) -> Dict[str, E2EConfig]:
    """Return {message_name: E2EConfig} for all classes with E2E groups."""
    source = open(path, "r", encoding="utf-8-sig").read()
    tree = ast.parse(source, filename=path)
    out: Dict[str, E2EConfig] = {}
    for node in tree.body:
        if not isinstance(node, ast.ClassDef):
            continue
        attrs = _class_attrs(node)
        msg_name = attrs.get("msg_name")
        groups = attrs.get("sig_group_dict") or {}
        dataids = attrs.get("sig_group_dataid_dict") or {}
        profiles = attrs.get("e2e_profile_dict") or {}
        standard = attrs.get("e2e_config_dict") or {}
        if not isinstance(msg_name, str) or not isinstance(groups, dict):
            continue
        nested = {child.name: child for child in node.body
                  if isinstance(child, ast.ClassDef)}
        e2e_groups: List[E2EGroup] = []
        for group_name, members in groups.items():
            if not isinstance(members, list) or group_name not in profiles:
                continue
            signals = []
            for signal_name in members:
                child = nested.get(signal_name)
                if child is None:
                    continue
                signal = _signal_from_class(child, signal_name)
                if signal is not None:
                    signal.is_counter = signal_name.endswith("Cntr")
                    signals.append(signal)
            if not signals:
                continue
            crc = next((s for s in signals if s.name.endswith("Chks")), None)
            counter = next((s for s in signals if s.name.endswith("Cntr")),
                           None)
            if crc is None or counter is None:
                continue
            profile = str(profiles.get(group_name, "G")).upper()
            if profile.startswith("PROFILE_"):
                profile = profile[len("PROFILE_"):]
            group = E2EGroup(
                name=str(group_name),
                profile="G" if profile == "G" else profile,
                data_id=int(dataids.get(group_name, 0) or 0),
                signals=signals,
                crc_signal=crc,
                counter_signal=counter,
            )
            raw = standard.get(group_name) if isinstance(standard, dict) else None
            if isinstance(raw, dict):
                group.byte_offset = int(raw.get("ByteOffset", 0) or 0)
                group.data_length_bits = int(
                    raw.get("DataLengthBits", 0) or 0)
                group.crc_offset_bits = int(
                    raw.get("CRCOffsetBits", 0) or 0)
                group.counter_offset_bits = int(
                    raw.get("CounterOffsetBits", 8) or 8)
                mode_value = raw.get("DataIDMode", -1)
                group.data_id_mode = (int(mode_value)
                                      if mode_value is not None else -1)
                if group.data_id_mode < 0:
                    group.data_id_mode = 2 if group.profile == "1" else 0
                dataid_list = raw.get("DataIDList")
                values = []
                if isinstance(dataid_list, (list, tuple)):
                    values = [int(item) & 0xFF for item in dataid_list]
                elif isinstance(dataid_list, str):
                    parts = dataid_list.replace(";", ",").split(",")
                    values = [int(item.strip(), 0) & 0xFF for item in parts
                              if item.strip()]
                if len(values) == 16:
                    group.data_id_list = bytes(values)
            e2e_groups.append(group)
        if e2e_groups:
            out[msg_name] = E2EConfig(msg_name, e2e_groups)
    return out
