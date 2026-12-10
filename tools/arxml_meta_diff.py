#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Compare native ARXML routing metadata with the Python ET scanner.

Usage:
    python tools/arxml_meta_diff.py path/to/file.arxml
"""
from __future__ import annotations

import sys
import time


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: arxml_meta_diff.py <file.arxml>", file=sys.stderr)
        return 2
    path = sys.argv[1]
    from BusSpyTool.core.arxml_network import parse_arxml_network
    from BusSpyTool.core.native_database import scan_arxml

    started = time.perf_counter()
    native = scan_arxml(path)
    native_s = time.perf_counter() - started
    started = time.perf_counter()
    python = parse_arxml_network(path)
    python_s = time.perf_counter() - started

    failures = []
    if native.get("ecu") != python.ecu:
        failures.append(("ecu", native.get("ecu"), python.ecu))
    if native.get("channels") != python.channels:
        failures.append(("channels", native.get("channels"), python.channels))
    if sorted(native.get("nodes", [])) != sorted(python.nodes):
        failures.append(("nodes", native.get("nodes"), python.nodes))

    native_frames = {frame["name"]: frame for frame in native.get("frames", [])}
    python_frames = {frame.name: frame for frame in python.frames}
    if set(native_frames) != set(python_frames):
        failures.append(("frame names", len(native_frames), len(python_frames)))
    fields = (
        ("channel", "channel"), ("frame_id", "frame_id"),
        ("extended", "is_extended"), ("length", "length"),
        ("is_fd", "is_fd"), ("direction", "direction"),
        ("sender", "sender"), ("receivers", "receivers"),
    )
    mismatches = 0
    for name, frame in native_frames.items():
        other = python_frames.get(name)
        if other is None:
            continue
        for native_key, python_key in fields:
            if frame.get(native_key) != getattr(other, python_key):
                mismatches += 1
                failures.append((name, native_key, frame.get(native_key),
                                 getattr(other, python_key)))
    print(f"native: {len(native_frames)} frames, {len(native.get('channels', []))} "
          f"channels, {len(native.get('nodes', []))} nodes in {native_s:.3f}s")
    print(f"python: {len(python.frames)} frames, {len(python.channels)} "
          f"channels, {len(python.nodes)} nodes in {python_s:.3f}s")
    print(f"field mismatches: {mismatches}")
    for item in failures[:20]:
        print("  MISMATCH", item)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
