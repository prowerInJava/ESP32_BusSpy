#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Differential test: native DBC backend vs cantools.

Usage:
    BUSSPY_DB_BACKEND=native python tools/dbtest_diff.py --dbc path.dbc
"""
from __future__ import annotations

import argparse
import math
import os
import random
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.dirname(ROOT))

from BusSpyTool.core.database import CanDatabase  # noqa: E402


def compare_metadata(native, ct):
    mismatches = []
    ctm = {message.name: message for message in ct.messages}
    for message in native.messages:
        reference = ctm.get(message.name)
        if reference is None:
            mismatches.append((message.name, "missing in cantools"))
            continue
        actual = (message.frame_id, message.is_extended, message.length)
        expected = (reference.frame_id, reference.is_extended_frame,
                    reference.length)
        if actual != expected:
            mismatches.append((message.name, "message", actual, expected))
        signals = {signal.name: signal for signal in reference.signals}
        if len(message.signals) != len(reference.signals):
            mismatches.append((message.name, "signal count",
                               len(message.signals), len(reference.signals)))
        for signal in message.signals:
            ref = signals.get(signal.name)
            if ref is None:
                mismatches.append((message.name, "missing signal", signal.name))
                continue
            actual = (signal.start_bit, signal.length, signal.byte_order,
                      signal.is_signed)
            expected = (ref.start, ref.length, ref.byte_order, ref.is_signed)
            if actual != expected:
                mismatches.append((message.name, signal.name, actual, expected))
            if (abs(signal.factor - ref.scale) > 1e-9 or
                    abs(signal.offset - ref.offset) > 1e-9):
                mismatches.append((message.name, signal.name, "scale"))
    return mismatches


def compare_codec(native, ct, iterations):
    ctm = {message.name: message for message in ct.messages}
    rng = random.Random(12345)
    mismatches = []
    decode_tests = 0
    encode_tests = 0
    for message in native.messages:
        if (not message.signals or message.length > 64 or
                any(signal.length > 64 for signal in message.signals)):
            continue
        reference = ctm[message.name]
        for _ in range(iterations):
            data = bytes(rng.randrange(256) for _ in range(message.length))
            try:
                expected = reference.decode(
                    data, decode_choices=False, allow_truncated=True,
                    allow_excess=True)
                encoded = reference.encode(expected, strict=False, padding=True)
            except Exception:
                continue
            got = native.decode(message, data)
            decode_tests += 1
            if expected != got:
                mismatches.append((message.name, "decode", expected, got))
                break
            native_bytes = native.encode(message.name, expected)
            encode_tests += 1
            if native_bytes != encoded:
                mismatches.append((message.name, "encode", encoded,
                                   native_bytes))
                break
    return mismatches, decode_tests, encode_tests


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dbc", required=True)
    parser.add_argument("--iterations", type=int, default=30)
    args = parser.parse_args()
    try:
        import cantools
    except ImportError:
        print("cantools is required for differential tests")
        return 2
    os.environ["BUSSPY_DB_BACKEND"] = "native"
    native = CanDatabase(args.dbc)
    if not native.load() or native._native is None:
        print("native backend failed:", native.load_error or "not active")
        return 2
    ct = cantools.database.load_file(args.dbc, strict=False)
    metadata = compare_metadata(native, ct)
    codec, decodes, encodes = compare_codec(native, ct, args.iterations)
    print("messages", len(native.messages), "signals",
          sum(len(m.signals) for m in native.messages))
    print("decode tests", decodes, "encode tests", encodes)
    print("metadata mismatches", len(metadata))
    for item in metadata[:10]:
        print(" ", item)
    print("codec mismatches", len(codec))
    for item in codec[:10]:
        print(" ", item)
    native.close()
    return 0 if not metadata and not codec else 1


if __name__ == "__main__":
    raise SystemExit(main())
