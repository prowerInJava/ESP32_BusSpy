#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""E2E Protect/Check helpers used by the signal editor.

The E40 generated classes use the legacy PROFILE_G layout. Standard Profile 1
and 11 are also supported; Profile 4 CRC32 is provided for completeness.

G uses the same semantics as the reference implementation:
    crc8(DataID_le16 + counter + each payload signal value as LE bytes)
The rolling counter is modulo 15 (0..14). The CRC is written into the
*Chks signal and the counter into the *Cntr signal.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Iterable, List, Optional, Sequence


def crc8(data: Iterable[int], init: int = 0xFF, xorout: int = 0x00,
         polynomial: int = 0x1D) -> int:
    crc = init & 0xFF
    for byte in data:
        crc ^= int(byte) & 0xFF
        for _ in range(8):
            crc = ((crc << 1) ^ polynomial) & 0xFF if crc & 0x80 else \
                  (crc << 1) & 0xFF
    return crc ^ xorout


def profile1_crc8(data_id: int, data: Sequence[int]) -> int:
    payload = bytes([data_id & 0xFF, (data_id >> 8) & 0xFF]) + bytes(data)
    return crc8(payload, init=0xFF, xorout=0xFF)


def profile11_crc8(data_id: int, data: Sequence[int]) -> int:
    return crc8(data, init=data_id & 0xFF, xorout=0x00)


def profile4_crc32(data: Sequence[int]) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= int(byte) & 0xFF
        for _ in range(32):
            crc = (crc >> 1) ^ 0xEDB88320 if crc & 1 else crc >> 1
    return crc ^ 0xFFFFFFFF


def signal_positions(start_bit: int, length: int, byte_order: str):
    """DBC start-bit positions, MSB first for Motorola."""
    if length <= 0:
        return []
    if byte_order.lower().startswith(("l", "i")):  # little / Intel
        return list(range(start_bit, start_bit + length))
    positions = []
    pos = start_bit
    for _ in range(length):
        positions.append(pos)
        if pos % 8 == 0:
            pos += 15
        else:
            pos -= 1
    return positions


def read_signal(data: Sequence[int], start_bit: int, length: int,
                byte_order: str) -> int:
    positions = signal_positions(start_bit, length, byte_order)
    value = 0
    for index, pos in enumerate(positions):
        byte_index = pos // 8
        if byte_index >= len(data):
            return 0
        bit = (data[byte_index] >> (pos % 8)) & 1
        value |= bit << (length - 1 - index)
    return value


def write_signal(data: bytearray, start_bit: int, length: int,
                 byte_order: str, value: int) -> None:
    positions = signal_positions(start_bit, length, byte_order)
    for index, pos in enumerate(positions):
        byte_index = pos // 8
        if byte_index >= len(data):
            continue
        bit = (value >> (length - 1 - index)) & 1
        mask = 1 << (pos % 8)
        if bit:
            data[byte_index] |= mask
        else:
            data[byte_index] &= ~mask


@dataclass
class E2ESignal:
    name: str = ""
    start_bit: int = 0
    length: int = 0
    byte_order: str = "Intel"
    is_counter: bool = False

    def read(self, data: Sequence[int]) -> int:
        return read_signal(data, self.start_bit, self.length, self.byte_order)

    def write(self, data: bytearray, value: int) -> None:
        write_signal(data, self.start_bit, self.length, self.byte_order, value)


@dataclass
class E2EGroup:
    name: str
    profile: str = "G"                  # G / 1 / 11 / 4
    data_id: int = 0
    signals: List[E2ESignal] = field(default_factory=list)
    crc_signal: Optional[E2ESignal] = None
    counter_signal: Optional[E2ESignal] = None
    # Standard profile layout. Offsets are relative to byte_offset.
    byte_offset: int = 0
    data_length_bits: int = 0
    crc_offset_bits: int = 0
    counter_offset_bits: int = 8
    data_id_mode: int = 0
    counter_mod: int = 15

    def _payload_values(self, data: Sequence[int]):
        values = []
        for signal in self.signals:
            if (signal is self.crc_signal or signal is self.counter_signal
                    or signal.is_counter):
                continue
            values.append((signal.read(data), signal.length))
        return values

    def next_counter(self, counter: int) -> int:
        return (counter + 1) % max(1, self.counter_mod)

    def apply(self, data: bytearray, counter: int) -> int:
        """Increment counter, write E2E fields, return the new counter."""
        counter = self.next_counter(counter)
        if self.profile.upper() in ("G", "PROFILE_G"):
            if self.counter_signal:
                self.counter_signal.write(data, counter)
            crc_input = list(self.data_id.to_bytes(2, "little", signed=False))
            crc_input.append(counter & 0xFF)
            for value, length in self._payload_values(data):
                nbytes = max(1, (length + 7) // 8)
                crc_input.extend(int(value).to_bytes(nbytes, "little",
                                                     signed=False))
            crc = crc8(crc_input)
            if self.crc_signal:
                self.crc_signal.write(data, crc)
            return counter

        if self.profile.upper() in ("11", "PROFILE_11", "1", "PROFILE_1"):
            if self.counter_signal:
                self.counter_signal.write(data, counter)
            start = self.byte_offset
            end = self.byte_offset + max(1, self.data_length_bits // 8) - 1
            end = min(end, len(data) - 1)
            if start >= len(data):
                return counter
            # The first protected byte is the CRC/flags byte; Profiles 1/11
            # protect the remaining bytes.
            payload = bytes(data[start + 1:end + 1])
            if self.profile.upper() in ("11", "PROFILE_11"):
                crc = profile11_crc8(self.data_id, payload)
            else:
                crc = profile1_crc8(self.data_id, payload)
            crc_pos = start * 8 + self.crc_offset_bits
            if crc_pos % 8 == 0 and crc_pos // 8 < len(data):
                data[crc_pos // 8] = crc & 0xFF
            elif self.crc_signal:
                self.crc_signal.write(data, crc)
            return counter

        if self.profile.upper() in ("4", "PROFILE_4"):
            if self.counter_signal:
                self.counter_signal.write(data, counter)
            start = self.byte_offset
            end = min(self.byte_offset + max(1, self.data_length_bits // 8),
                      len(data))
            crc = profile4_crc32(bytes(data[start:start + 8]) +
                                 bytes(data[start + 12:end]))
            crc_bytes = crc.to_bytes(4, "little", signed=False)
            for index, byte in enumerate(crc_bytes):
                if start + 4 + index < len(data):
                    data[start + 4 + index] = byte
            return counter
        return counter

    def check(self, data: Sequence[int], counter: Optional[int] = None):
        """Return (crc_ok, counter_value) without modifying data."""
        if self.profile.upper() in ("G", "PROFILE_G"):
            if not self.crc_signal:
                return False, None
            actual = self.crc_signal.read(data)
            crc_input = list(self.data_id.to_bytes(2, "little", signed=False))
            crc_input.append((counter if counter is not None else
                              (self.counter_signal.read(data)
                               if self.counter_signal else 0)) & 0xFF)
            for value, length in self._payload_values(data):
                nbytes = max(1, (length + 7) // 8)
                crc_input.extend(int(value).to_bytes(nbytes, "little",
                                                     signed=False))
            expected = crc8(crc_input)
            return actual == expected, (self.counter_signal.read(data)
                                        if self.counter_signal else None)

        if self.profile.upper() in ("11", "PROFILE_11", "1", "PROFILE_1"):
            start = self.byte_offset
            end = min(self.byte_offset + max(1, self.data_length_bits // 8),
                      len(data))
            if start >= len(data):
                return False, None
            payload = bytes(data[start + 1:end])
            expected = (profile11_crc8(self.data_id, payload)
                        if self.profile.upper() in ("11", "PROFILE_11")
                        else profile1_crc8(self.data_id, payload))
            actual = data[start]
            return actual == expected, (self.counter_signal.read(data)
                                        if self.counter_signal else None)

        if self.profile.upper() in ("4", "PROFILE_4"):
            start = self.byte_offset
            end = min(self.byte_offset + max(1, self.data_length_bits // 8),
                      len(data))
            expected = profile4_crc32(bytes(data[start:start + 8]) +
                                      bytes(data[start + 12:end]))
            actual = int.from_bytes(bytes(data[start + 4:start + 8]), "little")
            return actual == expected, (self.counter_signal.read(data)
                                        if self.counter_signal else None)
        return False, None


@dataclass
class E2EConfig:
    message_name: str
    groups: List[E2EGroup] = field(default_factory=list)
    counters: List[int] = field(default_factory=list)

    def __post_init__(self):
        while len(self.counters) < len(self.groups):
            self.counters.append(0)

    def apply(self, data: bytes) -> bytes:
        out = bytearray(data)
        for index, group in enumerate(self.groups):
            self.counters[index] = group.apply(out, self.counters[index])
        return bytes(out)

    def check(self, data: bytes):
        results = []
        for group in self.groups:
            ok, counter = group.check(data)
            results.append((group.name, ok, counter))
        return results
