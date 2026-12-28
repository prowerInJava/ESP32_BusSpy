//! Trace 缓冲 —— 环形存储 + 按 ID 聚合。
//!
//! 性能关键在两条原则：
//!
//! 1. **固定模式（聚合）是默认**。按 (通道, ID, 扩展位) 聚合，行数等于总线上
//!    的唯一报文数，不随时间增长；滚动模式只保留最近 N 帧。
//! 2. **惰性解码**。缓冲里只存原始帧，信号解码由界面按可见行做。
//!
//! `extend()` 在接收线程调用，其余在界面线程调用，共用一把锁。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

use crate::bstp::Frame;

/// 滚动模式保留的帧数。10 万帧约 20 MB，够看很久又不至于吃光内存。
pub const DEFAULT_CAPACITY: usize = 100_000;

pub type Key = (u8, u32, bool);

/// 一个报文 ID 的聚合统计，对应固定模式的一行。
#[derive(Debug, Clone)]
pub struct Aggregate {
    pub chn: u8,
    pub can_id: u32,
    pub ide: bool,
    pub count: u64,
    pub rx_count: u64,
    pub tx_count: u64,
    pub last: Option<Frame>,
    pub first_ts_us: u64,
    pub last_ts_us: u64,
    /// 最近方向实测周期（指数滑动平均）
    pub period_us: f64,
    pub rx_period_us: f64,
    pub tx_period_us: f64,
    pub min_period_us: Option<u64>,
    pub max_period_us: Option<u64>,
    rx_last_ts_us: u64,
    tx_last_ts_us: u64,
}

impl Aggregate {
    fn new(chn: u8, can_id: u32, ide: bool) -> Self {
        Self {
            chn,
            can_id,
            ide,
            count: 0,
            rx_count: 0,
            tx_count: 0,
            last: None,
            first_ts_us: 0,
            last_ts_us: 0,
            period_us: 0.0,
            rx_period_us: 0.0,
            tx_period_us: 0.0,
            min_period_us: None,
            max_period_us: None,
            rx_last_ts_us: 0,
            tx_last_ts_us: 0,
        }
    }

    fn update(&mut self, frame: &Frame) {
        if frame.ts_us == 0 {
            self.rx_period_us = 0.0;
            self.tx_period_us = 0.0;
            self.period_us = 0.0;
            self.min_period_us = None;
            self.max_period_us = None;
            self.rx_last_ts_us = 0;
            self.tx_last_ts_us = 0;
        }
        if self.count == 0 {
            self.first_ts_us = frame.ts_us;
        }
        let last_direction_ts = if frame.tx {
            self.tx_last_ts_us
        } else {
            self.rx_last_ts_us
        };
        if last_direction_ts != 0 && frame.ts_us > last_direction_ts {
            let delta = frame.ts_us - last_direction_ts;
            if frame.tx {
                self.tx_period_us = if self.tx_period_us == 0.0 {
                    delta as f64
                } else {
                    self.tx_period_us * 0.8 + delta as f64 * 0.2
                };
                self.period_us = self.tx_period_us;
                self.tx_last_ts_us = frame.ts_us;
            } else {
                self.rx_period_us = if self.rx_period_us == 0.0 {
                    delta as f64
                } else {
                    self.rx_period_us * 0.8 + delta as f64 * 0.2
                };
                self.period_us = self.rx_period_us;
                self.rx_last_ts_us = frame.ts_us;
            }
            if self.min_period_us.map(|min| delta < min).unwrap_or(true) {
                self.min_period_us = Some(delta);
            }
            if self.max_period_us.map(|max| delta > max).unwrap_or(true) {
                self.max_period_us = Some(delta);
            }
        } else if last_direction_ts == 0 {
            if frame.tx {
                self.tx_last_ts_us = frame.ts_us;
            } else {
                self.rx_last_ts_us = frame.ts_us;
            }
        }
        self.count += 1;
        if frame.tx {
            self.tx_count += 1;
        } else {
            self.rx_count += 1;
        }
        self.last = Some(frame.clone());
        self.last_ts_us = frame.ts_us;
    }

    pub fn direction(&self) -> &'static str {
        if self.tx_count > 0 && self.rx_count > 0 {
            "Tx/Rx"
        } else if self.tx_count > 0 {
            "Tx"
        } else {
            "Rx"
        }
    }

    pub fn period_ms(&self) -> f64 {
        self.period_us / 1000.0
    }

    pub fn period_text(&self) -> String {
        if self.rx_period_us > 0.0 && self.tx_period_us > 0.0 {
            return format!(
                "{:.2}/{:.2}",
                self.rx_period_us / 1000.0,
                self.tx_period_us / 1000.0
            );
        }
        let period = if self.rx_period_us > 0.0 {
            self.rx_period_us
        } else {
            self.tx_period_us
        };
        if period > 0.0 {
            format!("{:.2}", period / 1000.0)
        } else {
            String::new()
        }
    }

    /// 实测周期抖动区间，用来肉眼发现时序异常。
    pub fn jitter_us(&self) -> Option<u64> {
        match (self.min_period_us, self.max_period_us) {
            (Some(min), Some(max)) => Some(max - min),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Counters {
    total_received: u64,
    /// 历史覆盖 + 暂停跳过 + 增量溢出，非链路丢帧
    dropped: u64,
    history_overwritten: u64,
    paused_skipped: u64,
    pending_dropped: u64,
}

struct Inner {
    frames: VecDeque<Frame>,
    aggregates: Vec<Aggregate>,
    index: HashMap<Key, usize>,
    dirty: HashSet<Key>,
    pending: Vec<Frame>,
    pending_enabled: bool,
    counters: Counters,
    paused: bool,
}

/// 帧缓冲。同时维护滚动窗口与聚合表，两种 Trace 模式共用一份数据。
pub struct TraceBuffer {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl TraceBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            inner: Mutex::new(Inner {
                frames: VecDeque::with_capacity(capacity.min(4096)),
                aggregates: Vec::new(),
                index: HashMap::new(),
                dirty: HashSet::new(),
                pending: Vec::new(),
                pending_enabled: true,
                counters: Counters::default(),
                paused: false,
            }),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- 写入（接收线程） ----------

    /// 批量加入。接收线程调用，必须快 —— 这里只做记账，不做解码。
    pub fn extend(&self, frames: &[Frame]) {
        if frames.is_empty() {
            return;
        }
        let mut inner = self.inner();
        if inner.paused {
            let count = frames.len() as u64;
            inner.counters.paused_skipped += count;
            inner.counters.dropped += count;
            inner.counters.total_received += count;
            return;
        }
        inner.frames.extend(frames.iter().cloned());
        let overflow = inner.frames.len().saturating_sub(self.capacity);
        if overflow > 0 {
            inner.frames.drain(..overflow);
            inner.counters.history_overwritten += overflow as u64;
            inner.counters.dropped += overflow as u64;
        }
        if inner.pending_enabled {
            inner.pending.extend(frames.iter().cloned());
            let pending_overflow = inner.pending.len().saturating_sub(self.capacity);
            if pending_overflow > 0 {
                inner.pending.drain(..pending_overflow);
                inner.counters.pending_dropped += pending_overflow as u64;
            }
        }
        inner.counters.total_received += frames.len() as u64;
        for frame in frames {
            let key = (frame.chn, frame.can_id, frame.ide);
            let position = match inner.index.get(&key) {
                Some(position) => *position,
                None => {
                    inner.aggregates.push(Aggregate::new(
                        frame.chn,
                        frame.can_id,
                        frame.ide,
                    ));
                    let position = inner.aggregates.len() - 1;
                    inner.index.insert(key, position);
                    position
                }
            };
            inner.aggregates[position].update(frame);
            inner.dirty.insert(key);
        }
    }

    // ---------- 读取（界面线程） ----------

    /// 关闭增量不影响历史和聚合；滚动重建必须用 `snapshot_for_scroll` 原子开启。
    pub fn set_pending_enabled(&self, enabled: bool) {
        let mut inner = self.inner();
        inner.pending_enabled = enabled;
        if !enabled {
            inner.pending.clear();
        }
    }

    /// 在同一锁内划分快照与后续增量，避免重建时重放或漏掉并发到达的帧。
    pub fn snapshot_for_scroll(&self) -> Vec<Frame> {
        let mut inner = self.inner();
        let frames: Vec<Frame> = inner.frames.iter().cloned().collect();
        inner.pending.clear();
        inner.pending_enabled = true;
        frames
    }

    /// 取走自上次以来的新帧，供滚动模式增量渲染。
    ///
    /// limit 是刹车：高负载下一次刷新最多渲染这么多行，剩下的下一轮再来。
    pub fn drain_pending(&self, limit: usize) -> Vec<Frame> {
        let mut inner = self.inner();
        if inner.pending.is_empty() {
            return Vec::new();
        }
        if inner.pending.len() <= limit {
            return std::mem::take(&mut inner.pending);
        }
        let rest = inner.pending.split_off(limit);
        let out = std::mem::replace(&mut inner.pending, rest);
        out
    }

    pub fn pending_count(&self) -> usize {
        self.inner().pending.len()
    }

    pub fn aggregates(&self) -> Vec<Aggregate> {
        self.inner().aggregates.clone()
    }

    /// 只取自上次以来有新帧的聚合，按聚合表的稳定顺序返回。
    ///
    /// 固定模式每个 tick 都重绘全表的话，行数一多单次刷新就要几十毫秒；
    /// 只重绘变过的行，刷新成本才与总线负载无关。
    pub fn drain_dirty(&self) -> Vec<Aggregate> {
        let mut inner = self.inner();
        if inner.dirty.is_empty() {
            return Vec::new();
        }
        let dirty = std::mem::take(&mut inner.dirty);
        inner
            .aggregates
            .iter()
            .filter(|aggregate| {
                dirty.contains(&(aggregate.chn, aggregate.can_id, aggregate.ide))
            })
            .map(|aggregate| aggregate.clone())
            .collect()
    }

    pub fn recent(&self, count: usize) -> Vec<Frame> {
        let inner = self.inner();
        let skip = inner.frames.len().saturating_sub(count);
        inner.frames.iter().skip(skip).cloned().collect()
    }

    pub fn all_frames(&self) -> Vec<Frame> {
        self.inner().frames.iter().cloned().collect()
    }

    /// 在锁内只读访问历史帧，避免大缓冲的整份拷贝（波形页按需取点）。
    pub fn with_frames<R>(&self, f: impl FnOnce(&VecDeque<Frame>) -> R) -> R {
        let inner = self.inner();
        f(&inner.frames)
    }

    pub fn len(&self) -> usize {
        self.inner().frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn total_received(&self) -> u64 {
        self.inner().counters.total_received
    }

    pub fn dropped(&self) -> u64 {
        self.inner().counters.dropped
    }

    pub fn history_overwritten(&self) -> u64 {
        self.inner().counters.history_overwritten
    }

    pub fn paused_skipped(&self) -> u64 {
        self.inner().counters.paused_skipped
    }

    pub fn pending_dropped(&self) -> u64 {
        self.inner().counters.pending_dropped
    }

    pub fn is_paused(&self) -> bool {
        self.inner().paused
    }

    // ---------- 控制 ----------

    pub fn set_paused(&self, paused: bool) {
        self.inner().paused = paused;
    }

    pub fn clear(&self) {
        let mut inner = self.inner();
        inner.frames.clear();
        inner.aggregates.clear();
        inner.index.clear();
        inner.dirty.clear();
        inner.pending.clear();
        inner.counters = Counters::default();
    }
}

impl Default for TraceBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(chn: u8, can_id: u32, ts_us: u64, tx: bool) -> Frame {
        Frame {
            chn,
            can_id,
            ts_us,
            tx,
            ..Frame::default()
        }
    }

    #[test]
    fn aggregate_tracks_period_and_jitter() {
        let buffer = TraceBuffer::new(16);
        buffer.extend(&[
            frame(0, 0x123, 1_000, false),
            frame(0, 0x123, 11_000, false),
            frame(0, 0x123, 21_000, false),
        ]);
        let aggregates = buffer.aggregates();
        assert_eq!(aggregates.len(), 1);
        let aggregate = &aggregates[0];
        assert_eq!(aggregate.count, 3);
        assert_eq!(aggregate.rx_count, 3);
        assert_eq!(aggregate.min_period_us, Some(10_000));
        assert_eq!(aggregate.max_period_us, Some(10_000));
        assert_eq!(aggregate.jitter_us(), Some(0));
        assert!((aggregate.period_ms() - 10.0).abs() < 1e-6);
        assert_eq!(aggregate.direction(), "Rx");
    }

    #[test]
    fn ring_drops_oldest_and_counts_overflow() {
        let buffer = TraceBuffer::new(3);
        buffer.extend(&[
            frame(0, 1, 1, false),
            frame(0, 2, 2, false),
            frame(0, 3, 3, false),
            frame(0, 4, 4, false),
        ]);
        assert_eq!(buffer.len(), 3);
        assert_eq!(buffer.history_overwritten(), 1);
        assert_eq!(buffer.total_received(), 4);
        let ids: Vec<u32> = buffer.all_frames().iter().map(|f| f.can_id).collect();
        assert_eq!(ids, vec![2, 3, 4]);
    }

    #[test]
    fn paused_buffer_only_counts() {
        let buffer = TraceBuffer::new(8);
        buffer.set_paused(true);
        buffer.extend(&[frame(0, 1, 1, false), frame(0, 2, 2, false)]);
        assert!(buffer.is_empty());
        assert_eq!(buffer.paused_skipped(), 2);
        assert_eq!(buffer.total_received(), 2);
    }

    #[test]
    fn dirty_drain_returns_only_changed_rows_in_stable_order() {
        let buffer = TraceBuffer::new(16);
        buffer.extend(&[frame(0, 0x1, 1, false), frame(0, 0x2, 2, false)]);
        assert_eq!(buffer.drain_dirty().len(), 2);
        assert!(buffer.drain_dirty().is_empty());
        buffer.extend(&[frame(0, 0x2, 3, false)]);
        let dirty = buffer.drain_dirty();
        assert_eq!(dirty.len(), 1);
        assert_eq!(dirty[0].can_id, 0x2);
    }

    #[test]
    fn pending_drain_is_limited_and_ordered() {
        let buffer = TraceBuffer::new(16);
        buffer.extend(&[frame(0, 1, 1, false), frame(0, 2, 2, false), frame(0, 3, 3, false)]);
        let first = buffer.drain_pending(2);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].can_id, 1);
        assert_eq!(buffer.pending_count(), 1);
        let second = buffer.drain_pending(2);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].can_id, 3);
    }

    #[test]
    fn clear_resets_everything() {
        let buffer = TraceBuffer::new(8);
        buffer.extend(&[frame(0, 1, 1, false)]);
        buffer.clear();
        assert!(buffer.is_empty());
        assert!(buffer.aggregates().is_empty());
        assert_eq!(buffer.total_received(), 0);
    }
}
