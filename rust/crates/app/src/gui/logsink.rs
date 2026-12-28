//! 界面日志：设备事件、连接结果、错误都往这里写，底部日志栏与日志页共用。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const MAX_ENTRIES: usize = 4000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub seq: u64,
    pub level: Level,
    pub text: String,
}

#[derive(Default)]
struct Inner {
    entries: VecDeque<Entry>,
    next_seq: u64,
}

#[derive(Clone, Default)]
pub struct LogSink {
    inner: Arc<Mutex<Inner>>,
}

impl LogSink {
    pub fn push(&self, level: Level, text: impl Into<String>) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.entries.push_back(Entry {
            seq,
            level,
            text: text.into(),
        });
        let overflow = inner.entries.len().saturating_sub(MAX_ENTRIES);
        if overflow > 0 {
            inner.entries.drain(..overflow);
        }
    }

    pub fn info(&self, text: impl Into<String>) {
        self.push(Level::Info, text);
    }

    pub fn warn(&self, text: impl Into<String>) {
        self.push(Level::Warn, text);
    }

    pub fn error(&self, text: impl Into<String>) {
        self.push(Level::Error, text);
    }

    /// 取 `seq` 之后的条目，返回 `(条目, 最新 seq)`。
    pub fn since(&self, seq: u64) -> (Vec<Entry>, u64) {
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let entries = inner
            .entries
            .iter()
            .filter(|entry| entry.seq > seq)
            .cloned()
            .collect();
        (entries, inner.next_seq.saturating_sub(1))
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.entries.clear();
    }
}
