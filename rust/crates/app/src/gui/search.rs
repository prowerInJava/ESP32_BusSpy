//! 模糊检索：同一个关键字同时匹配名字、ID 与注释片段。

use busspy_core::database::{MessageInfo, SignalInfo};

/// 一次检索的关键字，全部匹配都大小写不敏感。
///
/// * 名字 / 注释：关键字是文本的子串即命中；
/// * ID：关键字（去掉可选的 `0x` 前缀）是 `id_text()` 十六进制文本的子串即命中，
///   或关键字按 `0x` 十六进制 / 十进制解析后与 `frame_id` 数值相等。
pub struct Query {
    text: String,
    id_text: String,
    number: Option<i64>,
}

impl Query {
    pub fn new(raw: &str) -> Self {
        let text = raw.trim().to_lowercase();
        let (id_text, number) = match text.strip_prefix("0x") {
            Some(hex) => (hex.to_string(), i64::from_str_radix(hex, 16).ok()),
            None => (text.clone(), text.parse::<i64>().ok()),
        };
        Self {
            text,
            id_text,
            number,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn hits_text(&self, haystack: &str) -> bool {
        !self.text.is_empty() && haystack.to_lowercase().contains(&self.text)
    }

    pub fn hits_id(&self, id_text: &str, frame_id: i64) -> bool {
        if self.text.is_empty() {
            return false;
        }
        (!self.id_text.is_empty() && id_text.to_lowercase().contains(&self.id_text))
            || self.number == Some(frame_id)
    }

    /// 报文自身的名字 / ID / 注释命中。
    pub fn hits_message(&self, info: &MessageInfo) -> bool {
        self.hits_text(&info.name)
            || self.hits_id(&info.id_text(), info.frame_id)
            || self.hits_text(&info.comment)
    }

    /// 信号自身的名字 / 注释命中。
    pub fn hits_signal(&self, signal: &SignalInfo) -> bool {
        self.hits_text(&signal.name) || self.hits_text(&signal.comment)
    }
}
