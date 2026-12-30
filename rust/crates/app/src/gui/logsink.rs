//! 界面日志：设备事件、连接结果、错误都往这里写，底部日志栏与日志页共用。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 4000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub seq: u64,
    pub stamp: String,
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
        inner.next_seq += 1;
        let seq = inner.next_seq;
        inner.entries.push_back(Entry {
            seq,
            stamp: timestamp(),
            level,
            text: text.into(),
        });
        let overflow = inner.entries.len().saturating_sub(MAX_ENTRIES);
        if overflow > 0 {
            inner.entries.drain(..overflow);
        }
    }

    pub fn debug(&self, text: impl Into<String>) {
        self.push(Level::Debug, text);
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
        (entries, inner.next_seq)
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.entries.clear();
    }
}

fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let hour = (secs % 86_400) / 3_600;
    let minute = (secs % 3_600) / 60;
    let second = secs % 60;
    format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{:03} UTC",
        now.subsec_millis()
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_has_date_time_and_millis() {
        let stamp = timestamp();
        assert!(stamp.ends_with(" UTC"));
        assert_eq!(stamp.len(), 27);
        assert_eq!(&stamp[4..5], "-");
        assert_eq!(&stamp[7..8], "-");
        assert_eq!(&stamp[10..11], " ");
        assert_eq!(&stamp[19..20], ".");
    }

    #[test]
    fn since_returns_only_new_entries() {
        let log = LogSink::default();
        log.info("one");
        let (entries, seq) = log.since(0);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "one");
        log.warn("two");
        let (entries, next) = log.since(seq);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "two");
        assert_eq!(next, seq + 1);
    }
}
