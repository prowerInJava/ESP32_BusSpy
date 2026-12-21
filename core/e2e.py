#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""E2E Protect/Check helpers used by the signal editor.

Supported layouts:

* legacy ``PROFILE_G`` (generated legacy classes): CRC over DataID + counter +
  each protected signal value, rolling counter modulo 15;
* standard AUTOSAR profiles 1, 2, 4, 5, 6, 7, 11 and 22.

The standard layouts and CRC parameters are the ones used by the
``autosar-e2e`` reference implementations (MIT).  Known-answer vectors live in
``tools/e2e_vectors.py`` and in ``docs/E2E_PROFILES.md``.

Profile G keeps the historical "increment before write" semantics used by the
generated legacy classes.  Standard profiles use the AUTOSAR ordering: write the
current counter, then increment (so the first protected frame carries 0).
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Iterable, List, Optional, Sequence, Tuple


# ---------------------------------------------------------------------------
# CRC primitives
# ---------------------------------------------------------------------------

def crc8(data: Iterable[int], init: int = 0xFF, xorout: int = 0x00,
         polynomial: int = 0x1D) -> int:
    crc = init & 0xFF
    for byte in data:
        crc ^= int(byte) & 0xFF
        for _ in range(8):
            crc = ((crc << 1) ^ polynomial) & 0xFF if crc & 0x80 else \
                  (crc << 1) & 0xFF
    return crc ^ xorout


def crc8_sae_j1850_zero(data: Sequence[int]) -> int:
    """CRC8/SAE-J1850 "zero" variant: poly 0x1D, init 0, no final XOR."""
    return crc8(data, init=0x00, xorout=0x00)


def crc8_sae_j1850(data: Sequence[int]) -> int:
    return crc8(data, init=0xFF, xorout=0xFF)


def crc8_autosar(data: Sequence[int]) -> int:
    """CRC8/AUTOSAR (H2F): poly 0x2F, init 0xFF, xorout 0xFF."""
    return crc8(data, init=0xFF, xorout=0xFF, polynomial=0x2F)


def crc16_ccitt(data: Sequence[int]) -> int:
    crc = 0xFFFF
    for byte in data:
        crc ^= (int(byte) & 0xFF) << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else \
                  (crc << 1) & 0xFFFF
    return crc


def crc32_autosar(data: Sequence[int]) -> int:
    """CRC32/AUTOSAR: poly 0xF4ACFB13, reflected, init/xorout 0xFFFFFFFF."""
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= int(byte) & 0xFF
        for _ in range(8):
            crc = (crc >> 1) ^ 0xC8DF352F if crc & 1 else crc >> 1
    return crc ^ 0xFFFFFFFF


def crc64_autosar(data: Sequence[int]) -> int:
    """CRC64 used by E2E Profile 7 (CRC-64/XZ parameters)."""
    crc = 0xFFFFFFFFFFFFFFFF
    poly = 0xC96C5795D7870F42
    for byte in data:
        crc ^= int(byte) & 0xFF
        for _ in range(8):
            crc = (crc >> 1) ^ poly if crc & 1 else crc >> 1
    return crc ^ 0xFFFFFFFFFFFFFFFF


# Historical names kept for callers/tests.
def profile1_crc8(data_id: int, data: Sequence[int], data_id_mode: int = 2,
                  counter: Optional[int] = None) -> int:
    low, high = data_id & 0xFF, (data_id >> 8) & 0xFF
    if data_id_mode == 0:
        data_id_bytes = [low, high]
    elif data_id_mode == 1:
        if counter is None:
            raise ValueError("Profile 1 ALT mode requires counter")
        data_id_bytes = [low if counter % 2 == 0 else high]
    elif data_id_mode == 2:
        data_id_bytes = [low]
    elif data_id_mode == 3:
        data_id_bytes = [low, 0]
    else:
        raise ValueError("Unsupported Profile 1 DataIDMode: {}".format(data_id_mode))
    return crc8_sae_j1850_zero(data_id_bytes + list(data))


def profile11_crc8(data_id: int, data: Sequence[int]) -> int:
    return crc8(bytes([data_id & 0xFF, 0x00]) + bytes(data),
                init=0x00, xorout=0x00)


def profile4_crc32(data: Sequence[int]) -> int:
    return crc32_autosar(data)


# ---------------------------------------------------------------------------
# Signal bit helpers (legacy G groups)
# ---------------------------------------------------------------------------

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


def write_bits(data: bytearray, bit_offset: int, length: int,
               value: int) -> None:
    """Write an Intel (LSB growing) field at an absolute bit offset."""
    for index in range(length):
        bit_index = bit_offset + index
        byte_index = bit_index // 8
        if byte_index >= len(data):
            return
        bit = (value >> index) & 1
        mask = 1 << (bit_index % 8)
        if bit:
            data[byte_index] |= mask
        else:
            data[byte_index] &= ~mask


def read_bits(data: Sequence[int], bit_offset: int, length: int) -> int:
    value = 0
    for index in range(length):
        bit_index = bit_offset + index
        byte_index = bit_index // 8
        if byte_index >= len(data):
            return value
        value |= ((data[byte_index] >> (bit_index % 8)) & 1) << index
    return value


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


COUNTER_WIDTH = {"1": 4, "11": 4, "2": 4, "22": 4, "4": 16, "5": 8,
                 "6": 8, "7": 32}
COUNTER_MOD = {"1": 15, "11": 15, "2": 16, "22": 16, "4": 65536,
               "5": 256, "6": 256, "7": 4294967296}
COUNTER_MAX_INVALID = {"1": 0x0F, "11": 0x0F, "2": 0xFF, "22": 0xFF,
                       "4": 0xFFFF, "5": 0xFF, "6": 0xFF, "7": 0xFFFFFFFF}


def normalise_profile(profile: object) -> str:
    text = str(profile or "G").upper()
    if text.startswith("PROFILE_"):
        text = text[len("PROFILE_"):]
    text = text.strip()
    if text in ("G", "PROFILEG"):
        return "G"
    for number in ("22", "11", "7", "6", "5", "4", "2", "1"):
        if text == number or text == f"P{number}" or text == f"P0{number}":
            return number
    return "G"


@dataclass
class E2EGroup:
    name: str
    profile: str = "G"                  # G / 1 / 2 / 4 / 5 / 6 / 7 / 11 / 22
    data_id: int = 0
    signals: List[E2ESignal] = field(default_factory=list)
    crc_signal: Optional[E2ESignal] = None
    counter_signal: Optional[E2ESignal] = None
    # Standard profile layout; offsets are relative to byte_offset unless
    # noted as absolute (ARXML-derived groups use absolute offsets with 0).
    byte_offset: int = 0
    data_length_bits: int = 0
    crc_offset_bits: int = 0
    counter_offset_bits: int = 8
    # -1 = unspecified: Profile 1 defaults to DATAID_LOW (2), others BOTH (0).
    data_id_mode: int = -1
    counter_mod: int = 0
    data_id_list: bytes = b""
    fault: str = "none"                 # none | crc | counter
    last_rx_counter: Optional[int] = None

    def __post_init__(self):
        self.profile = normalise_profile(self.profile)
        if self.data_id_mode < 0:
            # User-facing default: Profile 1 uses DATAID_LOW (2); Profile 11
            # keeps BOTH (0). Explicit 0 still selects BOTH.
            self.data_id_mode = 2 if self.profile == "1" else 0
        if self.counter_mod <= 0:
            self.counter_mod = COUNTER_MOD.get(self.profile, 15)
        if not self.data_id_list:
            self.data_id_list = bytes(16)

    # -- helpers ---------------------------------------------------------

    @property
    def is_standard(self) -> bool:
        return self.profile != "G"

    def counter_width(self) -> int:
        return COUNTER_WIDTH.get(self.profile, 4)

    def next_counter(self, counter: int) -> int:
        return (counter + 1) % max(1, self.counter_mod)

    def _protected_length(self, data: Sequence[int], limit: int = 0) -> int:
        length = self.data_length_bits // 8 if self.data_length_bits else len(data)
        length = min(length, len(data))
        if limit:
            length = min(length, limit)
        return length

    def _payload_values(self, data: Sequence[int]):
        values = []
        for signal in self.signals:
            if (signal is self.crc_signal or signal is self.counter_signal
                    or signal.is_counter):
                continue
            values.append((signal.read(data), signal.length))
        return values

    # -- legacy Profile G -------------------------------------------------

    def _apply_g(self, data: bytearray, counter: int) -> int:
        counter = self.next_counter(counter)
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
        if self.fault == "counter":
            if self.counter_signal:
                self.counter_signal.write(data, 0x0F)
        elif self.fault == "crc":
            if self.crc_signal:
                self.crc_signal.write(data, 0xFF)
        return counter

    def _check_g(self, data: Sequence[int], counter: Optional[int]):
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

    # -- standard profiles ------------------------------------------------

    def _header_byte(self, bit_offset: int) -> int:
        return self.byte_offset + bit_offset // 8

    def _apply_standard(self, data: bytearray, counter: int) -> int:
        profile = self.profile
        if profile in ("1", "11"):
            self._apply_p01_p11(data, counter)
        elif profile in ("2", "22"):
            self._apply_p02_p22(data, counter)
        elif profile == "4":
            self._apply_p04(data, counter)
        elif profile == "5":
            self._apply_p05(data, counter)
        elif profile == "6":
            self._apply_p06(data, counter)
        elif profile == "7":
            self._apply_p07(data, counter)
        counter_next = self.next_counter(counter)
        return counter_next

    def _write_counter(self, data: bytearray, bit_offset: int,
                       length: int, value: int) -> None:
        write_bits(data, bit_offset, length, value & ((1 << length) - 1))

    def _write_crc(self, data: bytearray, bit_offset: int, width: int,
                   value: int, big_endian: bool = False) -> None:
        nbytes = max(1, width // 8)
        if bit_offset % 8 == 0:
            start = bit_offset // 8
            blob = int(value).to_bytes(nbytes, "big" if big_endian else
                                       "little", signed=False)
            for index, byte in enumerate(blob):
                if start + index < len(data):
                    data[start + index] = byte
        else:
            self._write_counter(data, bit_offset, width, value)

    def _apply_p01_p11(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start >= len(data):
            return
        length = self._protected_length(data)
        crc_bit = start * 8 + self.crc_offset_bits
        counter_bit = start * 8 + self.counter_offset_bits
        mode = int(self.data_id_mode or 0)
        if self.profile == "11" and mode not in (0, 3):
            mode = 0
        self._write_counter(data, counter_bit, self.counter_width(),
                            counter)
        feed = []
        if mode == 3:
            feed.extend([self.data_id & 0xFF, 0x00])
            # DataID high nibble travels in the counter header byte.
            write_bits(data, counter_bit + 4, 4, (self.data_id >> 8) & 0x0F)
        elif mode == 1 and self.profile == "1":
            feed.append((self.data_id & 0xFF) if counter % 2 == 0
                        else ((self.data_id >> 8) & 0xFF))
        elif mode == 2 and self.profile == "1":
            feed.append(self.data_id & 0xFF)
        else:
            feed.extend([self.data_id & 0xFF, (self.data_id >> 8) & 0xFF])
        feed.extend(data[start + 1:length])
        crc = crc8_sae_j1850_zero(feed)
        self._write_crc(data, crc_bit, 8, crc)
        if self.fault == "crc":
            self._write_crc(data, crc_bit, 8, 0xFF)
        elif self.fault == "counter":
            self._write_counter(data, counter_bit, self.counter_width(),
                                COUNTER_MAX_INVALID.get(self.profile, 0x0F))

    def _apply_p02_p22(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start >= len(data):
            return
        length = self._protected_length(data)
        crc_bit = start * 8 + self.crc_offset_bits
        counter_bit = start * 8 + self.counter_offset_bits
        self._write_counter(data, counter_bit, self.counter_width(), counter)
        entry = self.data_id_list[counter & 0x0F]
        feed = list(data[start + 1:length])
        feed.append(entry)
        crc = crc8_autosar(feed)
        self._write_crc(data, crc_bit, 8, crc)
        if self.fault == "crc":
            self._write_crc(data, crc_bit, 8, 0xFF)
        elif self.fault == "counter":
            self._write_counter(data, counter_bit, self.counter_width(),
                                COUNTER_MAX_INVALID.get(self.profile, 0xFF))

    def _apply_p04(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start + 12 > len(data):
            return
        length = self._protected_length(data)
        total = len(data)
        data[start:start + 2] = int(total).to_bytes(2, "big")
        data[start + 2:start + 4] = int(counter).to_bytes(2, "big")
        data[start + 4:start + 8] = int(self.data_id & 0xFFFFFFFF).to_bytes(4, "big")
        feed = list(data[:start + 8]) + list(data[start + 12:length])
        crc = crc32_autosar(feed)
        data[start + 8:start + 12] = crc.to_bytes(4, "big")
        if self.fault == "crc":
            data[start + 8:start + 12] = b"\xFF" * 4
        elif self.fault == "counter":
            data[start + 2:start + 4] = (0xFFFF).to_bytes(2, "big")

    def _apply_p05(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start + 4 > len(data):
            return
        length = self._protected_length(data, 56)
        data[start + 2] = counter & 0xFF
        feed = list(data[:start]) + list(data[start + 2:length])
        feed.extend(int(self.data_id & 0xFFFF).to_bytes(2, "little"))
        crc = crc16_ccitt(feed)
        data[start:start + 2] = crc.to_bytes(2, "little")
        if self.fault == "crc":
            data[start:start + 2] = b"\xFF\xFF"
        elif self.fault == "counter":
            data[start + 2] = 0xFF

    def _apply_p06(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start + 5 > len(data):
            return
        length = self._protected_length(data)
        total = len(data)
        data[start + 2:start + 4] = int(total).to_bytes(2, "big")
        data[start + 4] = counter & 0xFF
        feed = list(data[:start]) + list(data[start + 2:length])
        feed.extend(int(self.data_id & 0xFFFF).to_bytes(2, "big"))
        crc = crc16_ccitt(feed)
        data[start:start + 2] = crc.to_bytes(2, "big")
        if self.fault == "crc":
            data[start:start + 2] = b"\xFF\xFF"
        elif self.fault == "counter":
            data[start + 4] = 0xFF

    def _apply_p07(self, data: bytearray, counter: int) -> None:
        start = self.byte_offset
        if start + 20 > len(data):
            return
        length = self._protected_length(data)
        total = len(data)
        data[start + 8:start + 12] = int(total).to_bytes(4, "big")
        data[start + 12:start + 16] = int(counter & 0xFFFFFFFF).to_bytes(4, "big")
        data[start + 16:start + 20] = int(self.data_id & 0xFFFFFFFF).to_bytes(4, "big")
        feed = list(data[:start]) + list(data[start + 8:length])
        crc = crc64_autosar(feed)
        data[start:start + 8] = crc.to_bytes(8, "big")
        if self.fault == "crc":
            data[start:start + 8] = b"\xFF" * 8
        elif self.fault == "counter":
            data[start + 12:start + 16] = (0xFFFFFFFF).to_bytes(4, "big")

    # -- public protect / check -------------------------------------------

    def apply(self, data: bytearray, counter: int) -> int:
        """Write E2E fields; return the counter to use for the next frame."""
        if not self.is_standard:
            return self._apply_g(data, counter)
        self._apply_standard(data, counter)
        return self.next_counter(counter)

    def check(self, data: Sequence[int], counter: Optional[int] = None):
        """Return (crc_ok, counter_value) without modifying data."""
        if not self.is_standard:
            return self._check_g(data, counter)
        profile = self.profile
        rx_crc, rx_counter = self._read_fields(data)
        expected = self._expected_crc(data, rx_counter)
        ok = expected is not None and rx_crc == expected
        return ok, rx_counter

    def _read_fields(self, data: Sequence[int]):
        profile = self.profile
        start = self.byte_offset
        if profile in ("1", "11"):
            crc_bit = start * 8 + self.crc_offset_bits
            counter_bit = start * 8 + self.counter_offset_bits
            crc = read_bits(data, crc_bit, 8)
            counter = read_bits(data, counter_bit, 4)
            return crc, counter
        if profile in ("2", "22"):
            crc_bit = start * 8 + self.crc_offset_bits
            counter_bit = start * 8 + self.counter_offset_bits
            return read_bits(data, crc_bit, 8), read_bits(data, counter_bit, 4)
        if profile == "4":
            if start + 12 > len(data):
                return None, None
            crc = int.from_bytes(bytes(data[start + 8:start + 12]), "big")
            counter = int.from_bytes(bytes(data[start + 2:start + 4]), "big")
            return crc, counter
        if profile == "5":
            if start + 4 > len(data):
                return None, None
            crc = int.from_bytes(bytes(data[start:start + 2]), "little")
            return crc, data[start + 2]
        if profile == "6":
            if start + 5 > len(data):
                return None, None
            crc = int.from_bytes(bytes(data[start:start + 2]), "big")
            return crc, data[start + 4]
        if profile == "7":
            if start + 20 > len(data):
                return None, None
            crc = int.from_bytes(bytes(data[start:start + 8]), "big")
            counter = int.from_bytes(bytes(data[start + 12:start + 16]), "big")
            return crc, counter
        return None, None

    def _expected_crc(self, data: Sequence[int], counter: Optional[int]):
        profile = self.profile
        start = self.byte_offset
        length = self._protected_length(data)
        if profile in ("1", "11"):
            mode = int(self.data_id_mode or 0)
            if profile == "11" and mode not in (0, 3):
                mode = 0
            feed = []
            if mode == 3:
                feed.extend([self.data_id & 0xFF, 0x00])
            elif mode == 1:
                feed.append((self.data_id & 0xFF)
                            if (counter or 0) % 2 == 0
                            else ((self.data_id >> 8) & 0xFF))
            elif mode == 2:
                feed.append(self.data_id & 0xFF)
            else:
                feed.extend([self.data_id & 0xFF, (self.data_id >> 8) & 0xFF])
            feed.extend(bytes(data[start + 1:length]))
            return crc8_sae_j1850_zero(feed)
        if profile in ("2", "22"):
            entry = self.data_id_list[(counter or 0) & 0x0F]
            return crc8_autosar(bytes(data[start + 1:length]) + bytes([entry]))
        if profile == "4":
            return crc32_autosar(bytes(data[:start + 8]) +
                                 bytes(data[start + 12:length]))
        if profile == "5":
            feed = bytes(data[:start]) + bytes(data[start + 2:min(length, 56)])
            return crc16_ccitt(feed + int(self.data_id & 0xFFFF).to_bytes(2, "little"))
        if profile == "6":
            feed = bytes(data[:start]) + bytes(data[start + 2:length])
            return crc16_ccitt(feed + int(self.data_id & 0xFFFF).to_bytes(2, "big"))
        if profile == "7":
            return crc64_autosar(bytes(data[:start]) +
                                 bytes(data[start + 8:length]))
        return None

    def counter_ok(self, counter: Optional[int], max_delta: int = 1) -> bool:
        """AUTOSAR continuity check; the first frame establishes the base."""
        if counter is None:
            return False
        if self.last_rx_counter is None:
            self.last_rx_counter = counter
            return True
        delta = (counter - self.last_rx_counter) % max(1, self.counter_mod)
        self.last_rx_counter = counter
        return delta <= max_delta


@dataclass
class E2EConfig:
    message_name: str
    groups: List[E2EGroup] = field(default_factory=list)
    counters: List[int] = field(default_factory=list)
    fault: str = "none"

    def __post_init__(self):
        while len(self.counters) < len(self.groups):
            self.counters.append(0)

    def apply(self, data: bytes) -> bytes:
        out = bytearray(data)
        for index, group in enumerate(self.groups):
            if self.fault != "none":
                group.fault = self.fault
            self.counters[index] = group.apply(out, self.counters[index])
        return bytes(out)

    def check(self, data: bytes):
        results = []
        for group in self.groups:
            ok, counter = group.check(data)
            results.append((group.name, ok, counter))
        return results

    def check_continuity(self, data: bytes):
        """Return (name, crc_ok, counter, counter_ok) for each group."""
        results = []
        for group in self.groups:
            ok, counter = group.check(data)
            results.append((group.name, ok, counter,
                            group.counter_ok(counter)))
        return results

    def all_ok(self, data: bytes) -> bool:
        return all(ok and counter_ok
                   for _name, ok, _counter, counter_ok
                   in self.check_continuity(data))
