#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""ctypes adapter for native/busspy_db (DBC phase 1)."""
from __future__ import annotations

import ctypes
import json
import os
import platform
import sys
from typing import Any, Dict, List, Optional

from BusSpyTool import paths

BS_ABI_VERSION = 1
BS_E_BUFFER_SMALL = -3


class BsError(ctypes.Structure):
    _fields_ = [("code", ctypes.c_int32), ("message", ctypes.c_char * 512)]


class BsValue(ctypes.Structure):
    _fields_ = [
        ("size", ctypes.c_uint32),
        ("kind", ctypes.c_uint32),
        ("i64", ctypes.c_int64),
        ("f64", ctypes.c_double),
    ]


class BsFrameView(ctypes.Structure):
    _fields_ = [
        ("data", ctypes.c_char_p),
        ("len", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32),
    ]


_LIB: Optional[ctypes.CDLL] = None
_LOAD_ERROR: Optional[str] = None


def _library_names() -> List[str]:
    if sys.platform.startswith("win"):
        return ["busspy_db.dll"]
    if sys.platform == "darwin":
        return ["libbusspy_db.dylib"]
    return ["libbusspy_db.so"]


def _candidates() -> List[str]:
    override = os.environ.get("BUSSPY_NATIVE_LIB")
    if override:
        return [override]
    if sys.platform.startswith("win"):
        platform_dir = "win-x86_64"
        build_dirs = ["win"]
    elif sys.platform == "darwin":
        machine = platform.machine().lower()
        if machine in ("arm64", "aarch64"):
            arch = "arm64"
        elif machine in ("x86_64", "amd64"):
            arch = "x86_64"
        else:
            return []
        platform_dir = f"macos-{arch}"
        build_dirs = [platform_dir]
    else:
        platform_dir = "linux-x86_64"
        build_dirs = ["linux"]
    roots = [
        os.path.join(paths.resource_root(), "data", "native", platform_dir),
    ]
    roots.extend(os.path.join(paths.PACKAGE_ROOT, "native", "build", build_dir)
                 for build_dir in build_dirs)
    out = []
    for root in roots:
        for name in _library_names():
            out.append(os.path.join(root, name))
            out.append(os.path.join(root, "Release", name))
    return out


def _load() -> Optional[ctypes.CDLL]:
    global _LIB, _LOAD_ERROR
    if _LIB is not None or _LOAD_ERROR is not None:
        return _LIB
    errors = []
    for path in _candidates():
        if not os.path.isfile(path):
            continue
        try:
            lib = ctypes.CDLL(path)
            lib.bs_abi_version.restype = ctypes.c_uint32
            if lib.bs_abi_version() != BS_ABI_VERSION:
                errors.append(f"{path}: ABI {lib.bs_abi_version()} != {BS_ABI_VERSION}")
                continue
            lib.bs_db_load_file.argtypes = [
                ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32,
                ctypes.c_void_p, ctypes.c_void_p,
                ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(BsError)]
            lib.bs_db_load_file.restype = ctypes.c_int
            lib.bs_db_free.argtypes = [ctypes.c_void_p]
            lib.bs_db_free.restype = None
            lib.bs_db_dump_json.argtypes = [
                ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t,
                ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(BsError)]
            lib.bs_db_dump_json.restype = ctypes.c_int
            if hasattr(lib, "bs_arxml_scan"):
                lib.bs_arxml_scan.argtypes = [
                    ctypes.c_char_p, ctypes.c_char_p, ctypes.c_size_t,
                    ctypes.POINTER(ctypes.c_size_t), ctypes.POINTER(BsError)]
                lib.bs_arxml_scan.restype = ctypes.c_int
            else:
                lib.bs_arxml_scan = None  # older library, DBC still usable
            lib.bs_message_index.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            lib.bs_message_index.restype = ctypes.c_int32
            lib.bs_decode.argtypes = [
                ctypes.c_void_p, ctypes.c_uint32, ctypes.c_char_p,
                ctypes.c_uint32, ctypes.POINTER(BsValue), ctypes.c_uint32,
                ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(BsError)]
            lib.bs_decode.restype = ctypes.c_int
            lib.bs_decode_batch.argtypes = [
                ctypes.c_void_p, ctypes.c_uint32,
                ctypes.POINTER(BsFrameView), ctypes.c_uint32,
                ctypes.POINTER(BsValue), ctypes.c_uint64,
                ctypes.POINTER(ctypes.c_uint8), ctypes.POINTER(BsError)]
            lib.bs_decode_batch.restype = ctypes.c_int
            lib.bs_encode.argtypes = [
                ctypes.c_void_p, ctypes.c_uint32, ctypes.POINTER(BsValue),
                ctypes.c_uint32, ctypes.c_char_p, ctypes.c_uint32,
                ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(BsError)]
            lib.bs_encode.restype = ctypes.c_int
            _LIB = lib
            _LOAD_ERROR = None
            return _LIB
        except OSError as error:
            errors.append(f"{path}: {error}")
    _LOAD_ERROR = "; ".join(errors) or "native library not found"
    return None


def available() -> bool:
    return _load() is not None


def load_error() -> str:
    _load()
    return _LOAD_ERROR or ""


def scan_arxml(path: str) -> Dict[str, Any]:
    """Phase 2a: native channel/frame/ECU routing metadata for ARXML."""
    lib = _load()
    if lib is None:
        raise RuntimeError(_LOAD_ERROR or "native library unavailable")
    if getattr(lib, "bs_arxml_scan", None) is None:
        raise RuntimeError("native ARXML scan is not available")
    error = BsError()
    need = ctypes.c_size_t()
    cap = 1024 * 1024
    for _ in range(4):
        buffer = ctypes.create_string_buffer(cap)
        rc = lib.bs_arxml_scan(path.encode("utf-8"), buffer, cap,
                               ctypes.byref(need), ctypes.byref(error))
        if rc == 0:
            return json.loads(buffer.value.decode("utf-8"))
        if rc != BS_E_BUFFER_SMALL:
            raise RuntimeError(error.message.decode("utf-8", "replace"))
        cap = max(cap, need.value + 1)
    raise RuntimeError("ARXML metadata buffer could not be sized")


class NativeDatabase:
    def __init__(self):
        self._handle: Optional[int] = None
        self.metadata: Dict[str, Any] = {}

    @classmethod
    def load(cls, path: str) -> "NativeDatabase":
        lib = _load()
        if lib is None:
            raise RuntimeError(_LOAD_ERROR or "native library unavailable")
        handle = ctypes.c_void_p()
        error = BsError()
        rc = lib.bs_db_load_file(path.encode("utf-8"), b"utf-8", 0,
                                 None, None, ctypes.byref(handle),
                                 ctypes.byref(error))
        if rc != 0:
            raise RuntimeError(error.message.decode("utf-8", "replace"))
        self = cls()
        self._handle = handle
        need = ctypes.c_size_t()
        rc = lib.bs_db_dump_json(handle, None, 0, ctypes.byref(need),
                                 ctypes.byref(error))
        if rc != BS_E_BUFFER_SMALL:
            lib.bs_db_free(handle)
            raise RuntimeError("metadata size failed: " +
                               error.message.decode("utf-8", "replace"))
        buffer = ctypes.create_string_buffer(need.value + 1)
        rc = lib.bs_db_dump_json(handle, buffer, len(buffer),
                                 ctypes.byref(need), ctypes.byref(error))
        if rc != 0:
            lib.bs_db_free(handle)
            raise RuntimeError("metadata dump failed: " +
                               error.message.decode("utf-8", "replace"))
        self.metadata = json.loads(buffer.value.decode("utf-8"))
        return self

    def message_index(self, name: str) -> int:
        if self._handle is None:
            return -1
        return _load().bs_message_index(self._handle, name.encode("utf-8"))

    def decode(self, name: str, data: bytes) -> Optional[Dict[str, Any]]:
        if self._handle is None:
            return None
        index = self.message_index(name)
        if index < 0:
            return None
        signals = self.metadata["messages"][index]["signals"]
        values = (BsValue * max(1, len(signals)))()
        count = ctypes.c_uint32()
        error = BsError()
        rc = _load().bs_decode(
            self._handle, index, data, len(data), values, len(values),
            ctypes.byref(count), ctypes.byref(error))
        if rc != 0:
            return None
        out: Dict[str, Any] = {}
        for i in range(min(count.value, len(signals))):
            value = values[i]
            if value.kind == 1:
                raw = value.i64
                signal = signals[i]
                if (not signal.get("signed") and
                        int(signal.get("length", 0)) == 64):
                    raw &= 0xFFFFFFFFFFFFFFFF
                out[signal["name"]] = raw
            elif value.kind == 2:
                out[signals[i]["name"]] = value.f64
        return out

    def decode_batch(self, name: str,
                     frames: List[bytes]) -> Optional[List[Dict[str, Any]]]:
        if self._handle is None or not frames:
            return None
        index = self.message_index(name)
        if index < 0:
            return None
        signals = self.metadata["messages"][index]["signals"]
        stride = max(1, len(signals))
        views = (BsFrameView * len(frames))()
        keepalive = []
        for i, data in enumerate(frames):
            buffer = ctypes.create_string_buffer(data)
            keepalive.append(buffer)
            views[i].data = ctypes.cast(buffer, ctypes.c_char_p)
            views[i].len = len(data)
        values = (BsValue * (stride * len(frames)))()
        status = (ctypes.c_uint8 * len(frames))()
        error = BsError()
        rc = _load().bs_decode_batch(
            self._handle, index, views, len(frames), values, stride,
            status, ctypes.byref(error))
        if rc != 0:
            return None
        out = []
        for frame_index in range(len(frames)):
            if status[frame_index]:
                out.append(None)
                continue
            decoded = {}
            base = frame_index * stride
            for signal_index, signal in enumerate(signals):
                value = values[base + signal_index]
                if value.kind == 1:
                    raw = value.i64
                    if (not signal.get("signed") and
                            int(signal.get("length", 0)) == 64):
                        raw &= 0xFFFFFFFFFFFFFFFF
                    decoded[signal["name"]] = raw
                elif value.kind == 2:
                    decoded[signal["name"]] = value.f64
            out.append(decoded)
        return out

    def encode(self, name: str, values: Dict[str, Any]) -> Optional[bytes]:
        if self._handle is None:
            return None
        index = self.message_index(name)
        if index < 0:
            return None
        message = self.metadata["messages"][index]
        signals = message["signals"]
        buffer = (BsValue * max(1, len(signals)))()
        for i, signal in enumerate(signals):
            buffer[i].size = ctypes.sizeof(BsValue)
            if signal["name"] not in values:
                buffer[i].kind = 0
                continue
            value = values[signal["name"]]
            if isinstance(value, bool) or isinstance(value, int):
                buffer[i].kind = 1
                integer = int(value)
                if integer > 0x7FFFFFFFFFFFFFFF:
                    integer -= 0x10000000000000000
                buffer[i].i64 = integer
            else:
                buffer[i].kind = 2
                buffer[i].f64 = float(value)
        out = ctypes.create_string_buffer(max(1, int(message["length"])))
        out_len = ctypes.c_uint32()
        error = BsError()
        rc = _load().bs_encode(
            self._handle, index, buffer, len(signals), out, len(out),
            ctypes.byref(out_len), ctypes.byref(error))
        if rc != 0:
            return None
        return bytes(out.raw[:out_len.value])

    def close(self):
        if self._handle is not None:
            _load().bs_db_free(self._handle)
            self._handle = None
