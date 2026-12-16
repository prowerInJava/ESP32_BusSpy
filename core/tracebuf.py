#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :tracebuf.py
@Description  :Trace 缓冲 —— 环形存储 + 按 ID 聚合

这个模块是整个上位机的性能关键。CANoe 类工具卡顿的根因几乎都不是
语言，而是「每来一帧就往列表控件里插一行」。本实现按两条原则做：

  1. **固定模式（聚合）是默认**。按 (通道, ID, 扩展位) 聚合，行数等于
     总线上的唯一报文数（几十到几百），**不随时间增长**。CANoe 的 Trace
     默认就是这个模式。滚动模式只保留最近 N 行。
  2. **惰性解码**。缓冲里只存原始帧，信号解码由 UI 对**可见行**按需做。
     全量解码 4000 帧/s 会吃掉 30% CPU，而用户一次最多看见几十行。

线程安全：extend() 在接收线程调用，其余在 UI 线程调用，用一把锁。
"""
import threading
from collections import OrderedDict, deque
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Set, Tuple

from BusSpyTool.core.bstp import Frame

# 滚动模式保留的帧数。10 万帧约 20 MB，够看很久又不至于吃光内存。
DEFAULT_CAPACITY = 100_000

Key = Tuple[int, int, bool]       # (chn, can_id, is_extended)


@dataclass
class Aggregate:
    """一个报文 ID 的聚合统计，对应 CANoe Trace 固定模式的一行。"""
    chn: int
    can_id: int
    ide: bool
    count: int = 0
    rx_count: int = 0
    tx_count: int = 0
    last: Optional[Frame] = None
    first_ts_us: int = 0
    last_ts_us: int = 0
    period_us: float = 0.0        # 最近方向实测周期（指数滑动平均）
    rx_period_us: float = 0.0
    tx_period_us: float = 0.0
    min_period_us: Optional[int] = None
    max_period_us: Optional[int] = None
    _rx_last_ts_us: int = 0
    _tx_last_ts_us: int = 0

    def update(self, frame: Frame):
        if frame.ts_us <= 0:
            self.rx_period_us = 0.0
            self.tx_period_us = 0.0
            self.period_us = 0.0
            self.min_period_us = None
            self.max_period_us = None
            self._rx_last_ts_us = 0
            self._tx_last_ts_us = 0
        if self.count == 0:
            self.first_ts_us = frame.ts_us
        last_direction_ts = self._tx_last_ts_us if frame.tx else self._rx_last_ts_us
        if last_direction_ts and frame.ts_us > last_direction_ts:
            delta = frame.ts_us - last_direction_ts
            if frame.tx:
                self.tx_period_us = (delta if self.tx_period_us == 0 else
                                     self.tx_period_us * 0.8 + delta * 0.2)
                self.period_us = self.tx_period_us
                self._tx_last_ts_us = frame.ts_us
            else:
                self.rx_period_us = (delta if self.rx_period_us == 0 else
                                     self.rx_period_us * 0.8 + delta * 0.2)
                self.period_us = self.rx_period_us
                self._rx_last_ts_us = frame.ts_us
            if self.min_period_us is None or delta < self.min_period_us:
                self.min_period_us = delta
            if self.max_period_us is None or delta > self.max_period_us:
                self.max_period_us = delta
        elif not last_direction_ts:
            if frame.tx:
                self._tx_last_ts_us = frame.ts_us
            else:
                self._rx_last_ts_us = frame.ts_us
        self.count += 1
        if frame.tx:
            self.tx_count += 1
        else:
            self.rx_count += 1
        self.last = frame
        self.last_ts_us = frame.ts_us

    @property
    def direction(self) -> str:
        if self.tx_count and self.rx_count:
            return "Tx/Rx"
        return "Tx" if self.tx_count else "Rx"

    @property
    def period_ms(self) -> float:
        return self.period_us / 1000.0

    @property
    def period_text(self) -> str:
        if self.rx_period_us and self.tx_period_us:
            return (f"{self.rx_period_us / 1000.0:.2f}/"
                    f"{self.tx_period_us / 1000.0:.2f}")
        period = self.rx_period_us or self.tx_period_us
        return f"{period / 1000.0:.2f}" if period else ""

    @property
    def jitter_us(self) -> Optional[int]:
        """实测周期抖动区间。用来肉眼发现时序异常。"""
        if self.min_period_us is None or self.max_period_us is None:
            return None
        return self.max_period_us - self.min_period_us


class TraceBuffer:
    """帧缓冲。同时维护滚动窗口与聚合表，两种 Trace 模式共用一份数据。"""

    def __init__(self, capacity: int = DEFAULT_CAPACITY):
        self.capacity = capacity
        self._lock = threading.Lock()
        self._frames: deque = deque(maxlen=capacity)
        self._aggregates: "OrderedDict[Key, Aggregate]" = OrderedDict()
        self._dirty: Set[Key] = set()
        self._pending: List[Frame] = []
        self._pending_enabled = True
        self.total_received = 0
        self.dropped = 0             # 兼容旧接口：历史覆盖 + 暂停跳过，非链路丢帧
        self.history_overwritten = 0
        self.paused_skipped = 0
        self.pending_dropped = 0
        self.paused = False

    # ---------- 写入（接收线程） ----------

    def extend(self, frames: List[Frame]):
        """批量加入。接收线程调用，必须快 —— 这里只做记账，不做解码。"""
        if not frames:
            return
        with self._lock:
            if self.paused:
                self.paused_skipped += len(frames)
                self.dropped += len(frames)
                self.total_received += len(frames)
                return
            before = len(self._frames)
            self._frames.extend(frames)
            overflow = before + len(frames) - self.capacity
            if overflow > 0:
                self.history_overwritten += overflow
                self.dropped += overflow
            if self._pending_enabled:
                self._pending.extend(frames)
                pending_overflow = len(self._pending) - self.capacity
                if pending_overflow > 0:
                    del self._pending[:pending_overflow]
                    self.pending_dropped += pending_overflow
            self.total_received += len(frames)
            for frame in frames:
                key = (frame.chn, frame.can_id, frame.ide)
                agg = self._aggregates.get(key)
                if agg is None:
                    agg = Aggregate(frame.chn, frame.can_id, frame.ide)
                    self._aggregates[key] = agg
                agg.update(frame)
                self._dirty.add(key)

    # ---------- 读取（UI 线程） ----------

    def set_pending_enabled(self, enabled: bool):
        """关闭增量不影响历史和聚合；滚动重建必须用 snapshot_for_scroll 原子开启。"""
        with self._lock:
            self._pending_enabled = enabled
            if not enabled:
                self._pending.clear()

    def snapshot_for_scroll(self) -> List[Frame]:
        """在同一锁内划分快照与后续增量，避免重建时重放或漏掉并发到达的帧。"""
        with self._lock:
            frames = list(self._frames)
            self._pending.clear()
            self._pending_enabled = True
            return frames

    def drain_pending(self, limit: int = 2000) -> List[Frame]:
        """取走自上次以来的新帧，供滚动模式增量渲染。

        limit 是刹车：高负载下一次刷新最多渲染这么多行，剩下的下一轮再来。
        没有它的话一次 UI 回调可能要插几万行，界面会假死。
        """
        with self._lock:
            if not self._pending:
                return []
            if len(self._pending) <= limit:
                out = self._pending
                self._pending = []
                return out
            out = self._pending[:limit]
            del self._pending[:limit]
            return out

    def pending_count(self) -> int:
        with self._lock:
            return len(self._pending)

    def aggregates(self) -> List[Aggregate]:
        with self._lock:
            return list(self._aggregates.values())

    def drain_dirty(self) -> List[Aggregate]:
        """只取自上次以来有新帧的聚合，按聚合表的稳定顺序返回。

        固定模式每个 tick 都重绘全表的话，行数一多（几千个 ID）单次刷新就要
        几十毫秒，界面会被拖住；只重绘变过的行，刷新成本才与总线负载无关。
        """
        with self._lock:
            if not self._dirty:
                return []
            dirty = self._dirty
            self._dirty = set()
            return [agg for key, agg in self._aggregates.items()
                    if key in dirty]

    def recent(self, count: int) -> List[Frame]:
        with self._lock:
            if count >= len(self._frames):
                return list(self._frames)
            return list(self._frames)[-count:]

    def all_frames(self) -> List[Frame]:
        with self._lock:
            return list(self._frames)

    def __len__(self):
        with self._lock:
            return len(self._frames)

    # ---------- 控制 ----------

    def set_paused(self, paused: bool):
        with self._lock:
            self.paused = paused

    def clear(self):
        with self._lock:
            self._frames.clear()
            self._aggregates.clear()
            self._dirty.clear()
            self._pending.clear()
            self.total_received = 0
            self.dropped = 0
            self.history_overwritten = 0
            self.paused_skipped = 0
            self.pending_dropped = 0
