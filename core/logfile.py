#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :logfile.py
@Description  :ASC / BLF 导入导出与离线回放

导出支持 ASC 与 BLF（CSV 由主窗口自己写）。导入支持 ASC 与 BLF：把文件里的帧还原成
core.bstp.Frame，再由 ReplayPlayer 按原始时间间隔喂给 Trace 缓冲和帧监听。

回放**不创建 Device，也不打开任何串口 / UDP** —— 回放期间既不会向总线发一个
字节，也收不到一个字节。分发走的是和设备监听同一套入口（MainWindow.feed_frames）。
"""
from __future__ import annotations

import os
import threading
import time
from dataclasses import dataclass
from typing import Callable, Dict, List, Optional

from BusSpyTool.core.bstp import Frame

# 一次喂给 UI 的帧数上限。不限速回放时 UI 线程要靠批次间隙抢到 GIL。
MAX_BATCH = 2000


class LogFileError(Exception):
    """导入 / 导出失败。消息直接给用户看。"""


def _can():
    try:
        import can
    except ImportError as error:      # pragma: no cover - 取决于安装环境
        raise LogFileError("需要 python-can：pip install python-can") from error
    return can


# ---------- 导出 ----------

def frame_to_message(frame: Frame, channel: Optional[int] = None):
    can = _can()
    return can.Message(
        arbitration_id=frame.can_id,
        data=bytes(frame.data),
        is_extended_id=bool(frame.ide),
        is_remote_frame=bool(frame.rtr),
        is_error_frame=bool(frame.err),
        is_fd=bool(frame.fd),
        bitrate_switch=bool(frame.brs),
        error_state_indicator=bool(frame.esi),
        is_rx=not frame.tx,
        # python-can 写文件时自己会 +1（Vector 习惯从 1 开始），
        # 这里给 0 起的端点号，文件里的通道号就是 端点 + 1。
        channel=frame.chn if channel is None else channel,
        timestamp=frame.ts_us / 1e6,
    )


def export_asc(frames: List[Frame], path: str) -> int:
    """把帧写成 ASC，返回写出的帧数。"""
    can = _can()
    count = 0
    with can.ASCWriter(path, append=False) as writer:
        for frame in frames:
            writer.on_message_received(frame_to_message(frame))
            count += 1
    return count


def export_blf(frames: List[Frame], path: str) -> int:
    """把帧写成 BLF，返回写出的帧数。"""
    can = _can()
    count = 0
    with can.BLFWriter(path, append=False) as writer:
        for frame in frames:
            writer.on_message_received(frame_to_message(frame))
            count += 1
    return count


# ---------- 导入 ----------

def _file_channel_number(message) -> int:
    """文件里的通道号，统一成从 1 开始。

    python-can 的 ASCReader / BLFReader 都已经减过 1（文件里的通道 1 → 0），
    这里统一加回来；文件里写成 0 的通道是非法值，夹回 1。
    """
    channel = getattr(message, "channel", None)
    if channel is None:
        return 1
    return max(1, int(channel) + 1)


def _message_to_frame(message, ts_us: int, chn: int) -> Frame:
    can_id = int(getattr(message, "arbitration_id", 0) or 0)
    return Frame(
        can_id=can_id,
        data=bytes(getattr(message, "data", None) or b""),
        chn=chn,
        ts_us=ts_us,
        fd=bool(getattr(message, "is_fd", False)),
        brs=bool(getattr(message, "bitrate_switch", False)),
        esi=bool(getattr(message, "error_state_indicator", False)),
        tx=not bool(getattr(message, "is_rx", True)),
        # ASC 不带 x 后缀时 python-can 认不出扩展帧；ID 超过 11 位必然是扩展帧。
        ide=bool(getattr(message, "is_extended_id", False)) or can_id > 0x7FF,
        rtr=bool(getattr(message, "is_remote_frame", False)),
        err=bool(getattr(message, "is_error_frame", False)),
    )


@dataclass
class LogFile:
    """一个已读进内存的日志文件。"""
    path: str
    frames: List[Frame]
    channels: List[int]          # 与 frames 等长：每帧在文件里的通道号（从 1 起）

    @property
    def duration_s(self) -> float:
        if not self.frames:
            return 0.0
        return (self.frames[-1].ts_us - self.frames[0].ts_us) / 1e6

    def channel_counts(self) -> Dict[int, int]:
        counts: Dict[int, int] = {}
        for number in self.channels:
            counts[number] = counts.get(number, 0) + 1
        return counts

    def remap(self, mapping: Dict[int, int]) -> None:
        """把文件通道号换成硬件端点 ID；没给映射的通道按「通道号 - 1」兜底。"""
        for frame, number in zip(self.frames, self.channels):
            frame.chn = int(mapping.get(number, number - 1))


def read_log(path: str) -> LogFile:
    """读 ASC / BLF。时间戳归一成相对文件起点的微秒数，并按时间排好序。"""
    can = _can()
    suffix = os.path.splitext(path)[1].lower()
    if suffix == ".blf":
        reader = can.BLFReader(path)
    elif suffix == ".asc":
        reader = can.ASCReader(path)
    else:
        raise LogFileError(f"不支持的文件类型：{suffix or path}")
    raw = []
    try:
        for message in reader:
            raw.append((float(getattr(message, "timestamp", 0.0) or 0.0), message))
    finally:
        stop = getattr(reader, "stop", None)
        if stop is not None:
            stop()
    if not raw:
        raise LogFileError("文件里没有 CAN 帧")
    t0 = min(timestamp for timestamp, _ in raw)
    items = []
    for timestamp, message in raw:
        # +1 微秒：波形页会跳过 ts_us <= 0 的帧，文件首帧正好落在 0 上。
        ts_us = max(1, int(round((timestamp - t0) * 1e6)) + 1)
        number = _file_channel_number(message)
        items.append((ts_us, number, message))
    items.sort(key=lambda item: item[0])      # 文件里偶有乱序，回放必须按时间走
    frames = [_message_to_frame(message, ts_us, number - 1)
              for ts_us, number, message in items]
    return LogFile(path=path, frames=frames,
                   channels=[number for _ts, number, _message in items])


# ---------- 回放 ----------

class ReplayPlayer:
    """按原始间隔把帧喂给 sink。

    sink 在回放线程里被调用，签名与设备监听一致（收一批帧）。分发时持有锁，
    这样 seek 与回放不会交错；批次有上限，UI 线程不会被长时间挡住。
    on_reset / on_finish 由调用方在 UI 线程里触发（seek 来自 UI 线程）。
    """

    def __init__(self, frames: List[Frame],
                 sink: Callable[[List[Frame]], None],
                 on_reset: Optional[Callable[[], None]] = None,
                 on_finish: Optional[Callable[[], None]] = None):
        self._frames = list(frames)
        self._sink = sink
        self._on_reset = on_reset
        self._on_finish = on_finish
        self._cond = threading.Condition()
        self._index = 0
        self._playing = False
        self._stopped = False
        self._loop = False
        self._speed = 1.0          # 0 表示不限速
        self._anchor_index = 0
        self._anchor_wall = 0.0
        self._thread: Optional[threading.Thread] = None

    # ---------- 状态 ----------

    @property
    def total(self) -> int:
        return len(self._frames)

    def state(self) -> dict:
        with self._cond:
            index = self._index
            playing = self._playing
        frames = self._frames
        time_s = ((frames[index - 1].ts_us - frames[0].ts_us) / 1e6
                  if index > 0 else 0.0)
        duration_s = ((frames[-1].ts_us - frames[0].ts_us) / 1e6
                      if frames else 0.0)
        return {"index": index, "total": len(frames), "playing": playing,
                "time_s": time_s, "duration_s": duration_s}

    # ---------- 控制 ----------

    def start(self):
        if self._thread is None or not self._thread.is_alive():
            self._stopped = False
            self._thread = threading.Thread(target=self._run, name="replay",
                                            daemon=True)
            self._thread.start()
        self.play()

    def play(self):
        with self._cond:
            if self._index >= len(self._frames):
                self._index = 0
            self._playing = True
            self._reanchor_locked()
            self._cond.notify_all()

    def pause(self):
        with self._cond:
            self._playing = False
            self._cond.notify_all()

    def stop(self):
        with self._cond:
            self._stopped = True
            self._playing = False
            self._cond.notify_all()
        thread = self._thread
        if thread is not None and thread.is_alive():
            thread.join(timeout=1.0)
        self._thread = None

    def set_speed(self, speed: float):
        with self._cond:
            self._speed = max(0.0, float(speed))
            self._reanchor_locked()
            self._cond.notify_all()

    def set_loop(self, loop: bool):
        with self._cond:
            self._loop = bool(loop)

    def seek(self, index: int):
        """跳到第 index 帧。向前跳只补发差量；向后跳先清空再从头重放。"""
        total = len(self._frames)
        index = max(0, min(int(index), total))
        with self._cond:
            current = self._index
            if index == current:
                return
            self._index = index
            self._reanchor_locked()
            if index < current:
                if self._on_reset is not None:
                    self._on_reset()
                pending = self._frames[:index]
            else:
                pending = self._frames[current:index]
            for start in range(0, len(pending), MAX_BATCH):
                self._sink(pending[start:start + MAX_BATCH])
            self._cond.notify_all()

    def step(self, delta: int = 1):
        """前进 / 后退一帧。后退按跳转处理（清空后重放到目标位置）。"""
        with self._cond:
            target = self._index + delta
        self.seek(target)

    # ---------- 线程 ----------

    def _reanchor_locked(self):
        self._anchor_index = self._index
        self._anchor_wall = time.monotonic()

    def _due_locked(self, index: int) -> float:
        frames = self._frames
        delta_s = (frames[index].ts_us - frames[self._anchor_index].ts_us) / 1e6
        return self._anchor_wall + delta_s / self._speed

    def _run(self):
        while True:
            finished = False
            with self._cond:
                while not self._stopped and not self._playing:
                    self._cond.wait(0.2)
                if self._stopped:
                    return
                total = len(self._frames)
                if self._index >= total:
                    if self._loop:
                        # 循环不清空历史：波形上能直接看出第二遍与第一遍的差别。
                        self._index = 0
                        self._reanchor_locked()
                        continue
                    self._playing = False
                    finished = True
                else:
                    batch = []
                    now = time.monotonic()
                    while self._index < total and len(batch) < MAX_BATCH:
                        if self._speed > 0:
                            due = self._due_locked(self._index)
                            if due > now:
                                self._cond.wait(timeout=min(due - now, 0.2))
                                break
                        batch.append(self._frames[self._index])
                        self._index += 1
                    if batch:
                        self._sink(batch)
            if finished and self._on_finish is not None:
                self._on_finish()
