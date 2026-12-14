#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Known-answer vectors for the AUTOSAR E2E profiles.

Vectors are copied from the independent AUTOSAR E2E implementations named in
``core/e2e.py`` (MIT licensed).  Run:

    python -m BusSpyTool.tools.e2e_vectors
"""
from __future__ import annotations

import sys

from BusSpyTool.core.e2e import (
    E2EConfig, E2EGroup, crc8_autosar, crc8_sae_j1850,
    crc16_ccitt, crc32_autosar, crc64_autosar, profile1_crc8,
)

FAILURES = []


def check(name, actual, expected):
    if actual != expected:
        FAILURES.append(f"{name}: got {actual!r}, expected {expected!r}")


def group(profile, **kwargs) -> E2EGroup:
    return E2EGroup(name="REF", profile=profile, **kwargs)


def protect(profile, data: bytes, counter: int = 0, **kwargs):
    cfg = group(profile, **kwargs)
    out = bytearray(data)
    cfg.apply(out, counter)
    return bytes(out), cfg


def run_crc_vectors():
    check("CRC8/SAE-J1850 check", crc8_sae_j1850(b"123456789"), 0x4B)
    check("CRC8/SAE-J1850 00*4", crc8_sae_j1850(b"\x00" * 4), 0x59)
    check("CRC8/H2F check", crc8_autosar(b"123456789"), 0xDF)
    check("CRC16/CCITT check", crc16_ccitt(b"123456789"), 0x29B1)
    check("CRC32/AUTOSAR check", crc32_autosar(b"123456789"), 0x1697D06A)
    check("CRC64/XZ check", crc64_autosar(b"123456789"),
          0x995DC9BBDF1939FA)


def run_profile_vectors():
    # Profile 1 / 11 BOTH
    for profile in ("1", "11"):
        extra = {"data_id_mode": 0} if profile == "1" else {}
        first, cfg = protect(profile, bytes(8), 0, data_id=0x0123, **extra)
        check(f"P{profile} both #1", first.hex(), "cc00000000000000")
        second, _ = protect(profile, bytes(8), 1, data_id=0x0123, **extra)
        check(f"P{profile} both #2", second.hex(), "9101000000000000")
        ok, counter = cfg.check(first)
        check(f"P{profile} check", (ok, counter), (True, 0))

    default_low, _ = protect("1", bytes(8), 0, data_id=0x0123)
    check("P01 default mode LOW", default_low.hex(), "ce00000000000000")
    check("P01 helper default mode LOW",
          profile1_crc8(0x0123, bytes(7)), 0xCE)
    check("P01 helper explicit BOTH",
          profile1_crc8(0x0123, bytes(7), data_id_mode=0), 0xCC)

    # Profile 1 ALT / LOW / NIBBLE, Profile 11 NIBBLE
    alt0, _ = protect("1", bytes(8), 0, data_id=0x0123, data_id_mode=1)
    alt1, _ = protect("1", bytes(8), 1, data_id=0x0123, data_id_mode=1)
    check("P01 alt #1", alt0.hex(), "ce00000000000000")
    check("P01 alt #2", alt1.hex(), "0201000000000000")
    low0, _ = protect("1", bytes(8), 0, data_id=0x0123, data_id_mode=2)
    low1, _ = protect("1", bytes(8), 1, data_id=0x0123, data_id_mode=2)
    check("P01 low #1", low0.hex(), "ce00000000000000")
    check("P01 low #2", low1.hex(), "9301000000000000")
    for profile in ("1", "11"):
        nib0, cfg = protect(profile, bytes(8), 0, data_id=0x0123,
                            data_id_mode=3)
        nib1, _ = protect(profile, bytes(8), 1, data_id=0x0123,
                          data_id_mode=3)
        check(f"P{profile} nibble #1", nib0.hex(), "2a10000000000000")
        check(f"P{profile} nibble #2", nib1.hex(), "7711000000000000")
        ok, _counter = cfg.check(nib0)
        check(f"P{profile} nibble check", ok, True)

    # Profile 2: DataIDList[counter] appended, zero list
    p02, _ = protect("2", bytes(8), 1, data_id_list=bytes(16))
    check("P02 #1", p02.hex(), "4501000000000000")
    p02b, _ = protect("2", bytes([0, 2, 2, 3, 4, 5, 6, 7]), 2,
                      data_id_list=bytes(range(16)))
    check("P02 #2", p02b.hex(), "bc02020304050607")

    # Profile 22 with list 1..16
    seq = [(1, 0x1B), (2, 0x98), (3, 0x31), (4, 0x0D), (5, 0x18),
           (15, 0xCD), (0, 0x0E)]
    for counter, expected in seq:
        data, _ = protect("22", bytes(8), counter,
                          data_id_list=bytes(range(1, 17)))
        check(f"P22 counter {counter}", data[0], expected)

    # Profile 4
    p04a, cfg4 = protect("4", bytes(16), 0, data_id=0x0A0B0C0D)
    p04b, _ = protect("4", bytes(16), 1, data_id=0x0A0B0C0D)
    check("P04 #1", p04a.hex(), "001000000a0b0c0d862b055600000000")
    check("P04 #2", p04b.hex(), "001000010a0b0c0da58e680700000000")
    check("P04 check", cfg4.check(p04a), (True, 0))

    # Profile 5
    p05a, cfg5 = protect("5", bytes(8), 0, data_id=0x1234)
    p05b, _ = protect("5", bytes(8), 1, data_id=0x1234)
    check("P05 #1", p05a.hex(), "1cca000000000000")
    check("P05 #2", p05b.hex(), "cf8d010000000000")
    check("P05 check", cfg5.check(p05a), (True, 0))

    # Profile 6
    p06a, cfg6 = protect("6", bytes(8), 0, data_id=0x1234)
    p06b, _ = protect("6", bytes(8), 1, data_id=0x1234)
    check("P06 #1", p06a.hex(), "b155000800000000")
    check("P06 #2", p06b.hex(), "f4f5000801000000")
    check("P06 check", cfg6.check(p06a), (True, 0))

    # Profile 7
    p07a, cfg7 = protect("7", bytes(24), 0, data_id=0x0A0B0C0D)
    p07b, _ = protect("7", bytes(24), 1, data_id=0x0A0B0C0D)
    check("P07 #1", p07a.hex(),
          "1fb2e737fcedbcd900000018000000000a0b0c0d00000000")
    check("P07 #2", p07b.hex(),
          "7bde7268b8e9bc2700000018000000010a0b0c0d00000000")
    check("P07 check", cfg7.check(p07a), (True, 0))


def run_fault_and_continuity():
    cfg = group("11", data_id=0x0123, data_id_mode=3, fault="crc")
    data = bytearray(8)
    cfg.apply(data, 0)
    crc = data[0]
    cfg.fault = "none"
    ok, _counter = cfg.check(bytes(data))
    check("P11 CRC fault detected", ok, False)
    check("P11 CRC overwritten", crc, 0xFF)

    cfg = group("11", data_id=0x0123, data_id_mode=3, fault="counter")
    data = bytearray(8)
    cfg.apply(data, 0)
    cfg.fault = "none"
    check("P11 counter fault sentinel", data[1] & 0x0F, 0x0F)

    cfg = group("11", data_id=0x0123, data_id_mode=3)
    frame0 = bytearray(8)
    cfg.apply(frame0, 0)
    check("P11 continuity first", cfg.counter_ok(0), True)
    check("P11 continuity repeated", cfg.counter_ok(0), True)
    check("P11 continuity step", cfg.counter_ok(1), True)
    check("P11 continuity jump", cfg.counter_ok(3), False)

    config = E2EConfig("Msg", [group("11", data_id=0x0123, data_id_mode=3)])
    frame = bytearray(config.apply(bytes(8)))
    results = config.check_continuity(bytes(frame))
    check("E2EConfig continuity", results[0][1:], (True, 0, True))


def main() -> int:
    run_crc_vectors()
    run_profile_vectors()
    run_fault_and_continuity()
    if FAILURES:
        for failure in FAILURES:
            print("FAIL", failure)
        print(f"RESULT {len(FAILURES)} failure(s)")
        return 1
    print("RESULT all E2E profile vectors passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
