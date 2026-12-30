//! DBC 原生解析：tokenizer、语句解析与属性/注释/值表解析。
//!
//! 语义与 cantools 45.2.0 的 `dbc_loader` 对齐，同一个文件两边解出的报文、信号、
//! 位布局与复用关系完全一致：
//!
//! * 帧 ID 第 31 位是扩展标志，报文名 `VECTOR__INDEPENDENT_SIG_MSG` 整条丢弃；
//! * `VFrameFormat` 决定 is_fd（文件自定义 ENUM 或内置 16 项枚举）；
//! * `GenMsgCycleTime` / `GenSigStartValue` / `SystemXLongSymbol` 属性；
//! * `VAL_` 值表、`CM_` 注释、`SIG_VALTYPE_` 浮点、`SG_MUL_VAL_` 扩展复用、
//!   `BO_TX_BU_` 追加发送方；
//! * 信号按 `start_bit()` 稳定排序。
//!
//! cantools 遇到语法错误会让整份文件失败；这里改成记一条 warning 后重新同步，
//! 尽量保住还能解析的报文，warning 一路带到界面。

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// 信号字节序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ByteOrder {
    LittleEndian,
    BigEndian,
}

impl ByteOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LittleEndian => "little_endian",
            Self::BigEndian => "big_endian",
        }
    }

    /// 顺序位号：BE 走 sawtooth→network 换算，LE 就是 start。
    pub fn sequential_start_bit(self, start: u32) -> u64 {
        match self {
            Self::LittleEndian => u64::from(start),
            Self::BigEndian => 8 * (u64::from(start) / 8) + (7 - u64::from(start) % 8),
        }
    }
}

/// 一条信号的静态定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DbcSignal {
    /// 长符号名（`SystemSignalLongSymbol`），没有就是短名。
    pub name: String,
    /// DBC 里写的短名，属性/注释/值表/复用父子链接都按短名查。
    pub short_name: String,
    pub start: u32,
    pub length: u32,
    pub byte_order: ByteOrder,
    pub is_signed: bool,
    pub is_float: bool,
    pub scale: f64,
    pub offset: f64,
    pub unit: Option<String>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub comment: Option<String>,
    /// `VAL_` 值表，保持文件顺序。
    pub choices: Vec<(i64, String)>,
    /// `GenSigStartValue` 原始值。
    pub raw_initial: Option<f64>,
    /// 物理初值；命中值表时 cantools 会给出不可转 float 的命名值，界面取不到，记 None。
    pub initial: Option<f64>,
    pub is_multiplexer: bool,
    /// 复用 id 列表（已排序去重），不是复用信号则为 None。
    pub multiplexer_ids: Option<Vec<i64>>,
    /// 父复用器信号的短名。
    pub multiplexer_signal: Option<String>,
    pub receivers: Vec<String>,
}

impl DbcSignal {
    pub fn is_multiplexed(&self) -> bool {
        self.multiplexer_ids.is_some()
    }

    /// 第一个复用 id，UI 的 mux_value 用。
    pub fn mux_value(&self) -> i64 {
        self.multiplexer_ids
            .as_ref()
            .and_then(|ids| ids.first().copied())
            .unwrap_or(0)
    }

    pub fn choice(&self, raw: i64) -> Option<&str> {
        self.choices
            .iter()
            .find(|(value, _)| *value == raw)
            .map(|(_, text)| text.as_str())
    }

    pub fn sequential_start_bit(&self) -> u64 {
        self.byte_order.sequential_start_bit(self.start)
    }
}

/// 一条报文的静态定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DbcMessage {
    pub name: String,
    pub short_name: String,
    pub frame_id: u32,
    pub is_extended: bool,
    pub is_fd: bool,
    pub length: usize,
    /// `GenMsgCycleTime`，单位毫秒；0 视为没有。
    pub cycle_time: Option<i64>,
    pub senders: Vec<String>,
    pub comment: Option<String>,
    /// 已按 `start_bit()` 稳定排序。
    pub signals: Vec<DbcSignal>,
    pub unused_bit_pattern: u8,
}

impl DbcMessage {
    /// DBC 原始帧 ID（扩展帧带第 31 位）。
    pub fn dbc_frame_id(&self) -> i64 {
        i64::from(self.frame_id) | if self.is_extended { 0x8000_0000 } else { 0 }
    }

    pub fn signal(&self, name: &str) -> Option<&DbcSignal> {
        self.signals.iter().find(|signal| signal.name == name)
    }

    /// 所有信号接收节点的并集（已排序去重）。
    pub fn receivers(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .signals
            .iter()
            .flat_map(|signal| signal.receivers.iter().cloned())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

/// 一份 DBC 的解析结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Dbc {
    pub version: Option<String>,
    /// `BU_` 节点（长符号名）。
    pub nodes: Vec<String>,
    pub messages: Vec<DbcMessage>,
    pub warnings: Vec<String>,
}

/// 按 cp1252 解码（cantools 读 DBC 的默认编码，非法字节替换成 U+FFFD）。
pub fn decode_cp1252(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}',
        '\u{017D}', '\u{FFFD}', '\u{FFFD}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
    ];

    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte < 0x80 {
            out.push(byte as char);
        } else if byte < 0xA0 {
            out.push(HIGH[usize::from(byte - 0x80)]);
        } else {
            // 0xA0 以上与 Latin-1 一致
            out.push(char::from(byte));
        }
    }
    out
}

/// 读文件并解析。
pub fn load(path: &Path) -> Result<Dbc, String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("读取 {} 失败: {err}", path.display()))?;
    Ok(parse(&decode(&bytes)))
}

/// 解码规则变了要递增：解析缓存的键带着它，旧缓存里的乱码注释才不会继续被复用。
pub const DECODE_REVISION: u32 = 1;

/// DBC 文件不带编码声明：整份是合法 UTF-8 就按 UTF-8 解，否则退回 cp1252。
/// 国产库的注释普遍是 UTF-8 中文，按 cp1252 解会整片乱码；老库的 cp1252 字节
/// 凑不出合法 UTF-8 序列，仍然走原来的解码。
fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
        Err(_) => decode_cp1252(bytes),
    }
}

/// 解析 DBC 文本。
pub fn parse(text: &str) -> Dbc {
    let (tokens, mut warnings) = tokenize(text);
    let mut parser = Parser {
        toks: tokens,
        pos: 0,
        warnings: Vec::new(),
    };
    let statements = parser.parse_statements();
    warnings.append(&mut parser.warnings);
    let mut dbc = resolve(statements);
    dbc.warnings.append(&mut warnings);
    if dbc.warnings.len() > MAX_WARNINGS {
        let dropped = dbc.warnings.len() - MAX_WARNINGS;
        dbc.warnings.truncate(MAX_WARNINGS);
        dbc.warnings
            .push(format!("（另有 {dropped} 条告警被省略）"));
    }
    dbc
}

const MAX_WARNINGS: usize = 100;
const MAX_MUX_IDS: usize = 65536;

/// cantools 内置的 VFrameFormat 枚举（属性被定义成 INT 时用它解释下标）。
const BUILTIN_VFRAMEFORMAT: [&str; 16] = [
    "StandardCAN",
    "ExtendedCAN",
    "reserved",
    "J1939PG",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "reserved",
    "StandardCAN_FD",
    "ExtendedCAN_FD",
];

const KEYWORDS: &[&str] = &[
    "BA_",
    "BA_DEF_",
    "BA_DEF_DEF_",
    "BA_DEF_DEF_REL_",
    "BA_DEF_REL_",
    "BA_DEF_SGTYPE_",
    "BA_REL_",
    "BA_SGTYPE_",
    "BO_",
    "BO_TX_BU_",
    "BS_",
    "BU_",
    "BU_BO_REL_",
    "BU_EV_REL_",
    "BU_SG_REL_",
    "CAT_",
    "CAT_DEF_",
    "CM_",
    "ENVVAR_DATA_",
    "EV_",
    "EV_DATA_",
    "FILTER",
    "NS_",
    "NS_DESC_",
    "SG_",
    "SG_MUL_VAL_",
    "SGTYPE_",
    "SGTYPE_VAL_",
    "SIG_GROUP_",
    "SIG_TYPE_REF_",
    "SIG_VALTYPE_",
    "SIGTYPE_VALTYPE_",
    "VAL_",
    "VAL_TABLE_",
    "VERSION",
];

/// 能作为一条语句开头的关键字，解析出错时在这些位置重新同步。
const STATEMENT_STARTS: &[&str] = &[
    "VERSION",
    "NS_",
    "BS_",
    "BU_",
    "BO_",
    "SG_",
    "CM_",
    "BA_DEF_",
    "BA_DEF_DEF_",
    "BA_",
    "VAL_",
    "VAL_TABLE_",
    "SIG_VALTYPE_",
    "SG_MUL_VAL_",
    "BO_TX_BU_",
    "SIG_GROUP_",
    "EV_",
    "ENVVAR_DATA_",
];

// ---------------------------------------------------------------------------
// tokenizer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    Word,
    Number,
    Str,
    Punct,
    Keyword,
}

#[derive(Debug, Clone)]
struct Token {
    kind: Tok,
    text: String,
    line: usize,
}

fn tokenize(text: &str) -> (Vec<Token>, Vec<String>) {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut warnings = Vec::new();
    let mut index = 0;
    let mut line = 1;

    while index < bytes.len() {
        let byte = bytes[index];

        // SKIP: [ \r\n\t]+|//.*?\n
        if byte == b' ' || byte == b'\r' || byte == b'\n' || byte == b'\t' {
            if byte == b'\n' {
                line += 1;
            }
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }

        // NUMBER 优先于 WORD
        if let Some(end) = match_number(bytes, index) {
            tokens.push(Token {
                kind: Tok::Number,
                text: text[index..end].to_string(),
                line,
            });
            index = end;
            continue;
        }

        // WORD: [A-Za-z0-9_]+
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            let mut end = index;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            let word = text[index..end].to_string();
            let kind = if KEYWORDS.contains(&word.as_str()) {
                Tok::Keyword
            } else {
                Tok::Word
            };
            tokens.push(Token {
                kind,
                text: word,
                line,
            });
            index = end;
            continue;
        }

        // STRING: "(\\"|[^"])*?"
        if byte == b'"' {
            let mut cursor = index + 1;
            let mut chunk = cursor;
            let mut value = String::new();
            let mut terminated = false;
            while cursor < bytes.len() {
                if bytes[cursor] == b'\\' && bytes.get(cursor + 1) == Some(&b'"') {
                    value.push_str(&text[chunk..cursor]);
                    value.push('"');
                    cursor += 2;
                    chunk = cursor;
                    continue;
                }
                if bytes[cursor] == b'"' {
                    terminated = true;
                    break;
                }
                if bytes[cursor] == b'\n' {
                    line += 1;
                }
                cursor += 1;
            }
            value.push_str(&text[chunk..cursor]);
            if !terminated {
                warnings.push(format!(
                    "第 {line} 行：字符串缺少结束引号，已按文件末尾截断"
                ));
            }
            tokens.push(Token {
                kind: Tok::Str,
                text: value,
                line,
            });
            index = if terminated { cursor + 1 } else { cursor };
            continue;
        }

        // 标点
        if matches!(
            byte,
            b'(' | b')' | b'[' | b']' | b',' | b'|' | b'@' | b';' | b':' | b'+' | b'-'
        ) {
            tokens.push(Token {
                kind: Tok::Punct,
                text: (byte as char).to_string(),
                line,
            });
            index += 1;
            continue;
        }

        // MISMATCH：cantools 直接报错，这里跳过整字符并记一条
        let width = utf8_width(byte);
        let skipped = text[index..(index + width).min(bytes.len())].to_string();
        warnings.push(format!("第 {line} 行：无法识别的字符 {skipped:?}，已跳过"));
        index += width;
    }

    (tokens, warnings)
}

fn utf8_width(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// `[-+]?\d+\.?\d*([eE][+-]?\d+)?`
fn match_number(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    if matches!(bytes.get(index), Some(b'-' | b'+')) {
        index += 1;
    }
    let digits = index;
    while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
        index += 1;
    }
    if index == digits {
        return None;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit()) {
            index += 1;
        }
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let mut cursor = index + 1;
        if matches!(bytes.get(cursor), Some(b'-' | b'+')) {
            cursor += 1;
        }
        let exp_digits = cursor;
        while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_digit()) {
            cursor += 1;
        }
        if cursor > exp_digits {
            index = cursor;
        }
    }
    Some(index)
}

// ---------------------------------------------------------------------------
// 语句
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Statements {
    version: Option<String>,
    nodes: Vec<String>,
    messages: Vec<RawMessage>,
    message_comments: HashMap<i64, String>,
    signal_comments: HashMap<i64, HashMap<String, String>>,
    attribute_defs: Vec<RawAttrDef>,
    attribute_defaults: HashMap<String, String>,
    message_attributes: HashMap<i64, HashMap<String, String>>,
    signal_attributes: HashMap<i64, HashMap<String, HashMap<String, String>>>,
    node_attributes: HashMap<String, HashMap<String, String>>,
    choices: HashMap<i64, HashMap<String, Vec<(i64, String)>>>,
    signal_types: HashMap<i64, HashMap<String, i64>>,
    mux_values: HashMap<i64, HashMap<String, HashMap<String, Vec<i64>>>>,
    extra_senders: HashMap<i64, Vec<String>>,
}

#[derive(Debug)]
struct RawMessage {
    frame_id_dbc: i64,
    name: String,
    length: usize,
    sender: String,
    signals: Vec<RawSignal>,
}

#[derive(Debug)]
struct RawSignal {
    name: String,
    mux_marker: Option<String>,
    start: u32,
    length: u32,
    byte_order: ByteOrder,
    is_signed: bool,
    scale: String,
    offset: String,
    minimum: String,
    maximum: String,
    unit: String,
    receivers: Vec<String>,
}

#[derive(Debug)]
struct RawAttrDef {
    name: String,
    type_name: String,
    choices: Vec<String>,
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    warnings: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.toks.get(self.pos + offset)
    }

    fn is_kind(&self, kind: Tok) -> bool {
        matches!(self.peek(), Some(token) if token.kind == kind)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(token) if token.kind == Tok::Keyword && token.text == kw)
    }

    fn is_punct(&self, punct: &str) -> bool {
        matches!(self.peek(), Some(token) if token.kind == Tok::Punct && token.text == punct)
    }

    fn bump(&mut self) -> Option<Token> {
        let token = self.toks.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn eat_punct(&mut self, punct: &str) -> bool {
        if self.is_punct(punct) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn take_word(&mut self) -> Option<String> {
        if self.is_kind(Tok::Word) {
            self.bump().map(|token| token.text)
        } else {
            None
        }
    }

    fn take_number(&mut self) -> Option<String> {
        if self.is_kind(Tok::Number) {
            self.bump().map(|token| token.text)
        } else {
            None
        }
    }

    fn take_string(&mut self) -> Option<String> {
        if self.is_kind(Tok::Str) {
            self.bump().map(|token| token.text)
        } else {
            None
        }
    }

    fn expect_punct(&mut self, punct: &str) -> Result<(), String> {
        if self.eat_punct(punct) {
            Ok(())
        } else {
            Err(format!("缺少 {punct:?}"))
        }
    }

    fn expect_word(&mut self, what: &str) -> Result<String, String> {
        self.take_word().ok_or_else(|| format!("缺少{what}"))
    }

    fn expect_number(&mut self, what: &str) -> Result<String, String> {
        self.take_number().ok_or_else(|| format!("缺少{what}"))
    }

    fn expect_string(&mut self, what: &str) -> Result<String, String> {
        self.take_string().ok_or_else(|| format!("缺少{what}"))
    }

    fn parse_statements(&mut self) -> Statements {
        let mut statements = Statements::default();

        while let Some(token) = self.peek().cloned() {
            if token.kind != Tok::Keyword {
                self.warnings.push(format!(
                    "第 {} 行：无法识别的内容 {:?}，已跳过",
                    token.line, token.text
                ));
                self.pos += 1;
                continue;
            }

            let start = self.pos;
            let result = match token.text.as_str() {
                "VERSION" => self.stmt_version(&mut statements),
                "NS_" => self.stmt_ns(),
                "BS_" => self.stmt_bs(),
                "BU_" => self.stmt_nodes(&mut statements),
                "BO_" => self.stmt_message(&mut statements),
                "CM_" => self.stmt_comment(&mut statements),
                "BA_DEF_" => self.stmt_attribute_definition(&mut statements),
                "BA_DEF_DEF_" => self.stmt_attribute_default(&mut statements),
                "BA_" => self.stmt_attribute(&mut statements),
                "VAL_" => self.stmt_choices(&mut statements),
                "SIG_VALTYPE_" => self.stmt_signal_type(&mut statements),
                "SG_MUL_VAL_" => self.stmt_mux_values(&mut statements),
                "BO_TX_BU_" => self.stmt_extra_senders(&mut statements),
                _ => self.skip_to_semi(),
            };

            if let Err(message) = result {
                self.warnings.push(format!(
                    "第 {} 行：{}（{} 语句已跳过）",
                    token.line, message, token.text
                ));
                if self.pos <= start {
                    self.pos = start + 1;
                }
                self.resync();
            } else if self.pos <= start {
                // 语句没吃掉任何 token（多半是游离的 SG_ 之类），必须手动前进
                self.warnings.push(format!(
                    "第 {} 行：无法解析的 {} 语句，已跳过",
                    token.line, token.text
                ));
                self.pos = start + 1;
            }
        }

        statements
    }

    /// 跳到下一条语句开头；至少前进一个 token。
    fn resync(&mut self) {
        while let Some(token) = self.peek() {
            if token.kind == Tok::Keyword && STATEMENT_STARTS.contains(&token.text.as_str()) {
                return;
            }
            self.pos += 1;
        }
    }

    /// 跳到分号之后；遇到语句开头就提前停，避免吞掉后面的语句。
    fn skip_to_semi(&mut self) -> Result<(), String> {
        while let Some(token) = self.peek() {
            if token.kind == Tok::Keyword && STATEMENT_STARTS.contains(&token.text.as_str()) {
                return Ok(());
            }
            if token.kind == Tok::Punct && token.text == ";" {
                self.pos += 1;
                return Ok(());
            }
            self.pos += 1;
        }
        Ok(())
    }

    fn stmt_version(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        statements.version = Some(self.expect_string("版本字符串")?);
        Ok(())
    }

    fn stmt_ns(&mut self) -> Result<(), String> {
        self.pos += 1;
        self.expect_punct(":")?;
        // AnyUntil(Any ':')：停在第一对 `X :` 之前。NS_ 块后面没有 BS_ 时，
        // 额外在 `BO_ <数字>` 前停下，避免把报文头吞掉。
        while self.peek().is_some() {
            if matches!(self.peek_at(1), Some(token) if token.kind == Tok::Punct && token.text == ":")
            {
                break;
            }
            if self.is_kw("BO_")
                && matches!(self.peek_at(1), Some(token) if token.kind == Tok::Number)
            {
                break;
            }
            self.pos += 1;
        }
        Ok(())
    }

    fn stmt_bs(&mut self) -> Result<(), String> {
        self.pos += 1;
        self.expect_punct(":")?;
        // `BS_: 500 : 1,2` 这类写法 cantools 不认，这里顺手吃掉。
        if self.is_kind(Tok::Number) {
            self.pos += 1;
            self.expect_punct(":")?;
            loop {
                if !self.is_kind(Tok::Number) {
                    break;
                }
                self.pos += 1;
                if !self.eat_punct(",") {
                    break;
                }
            }
        }
        Ok(())
    }

    fn stmt_nodes(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        self.expect_punct(":")?;
        while let Some(word) = self.take_word() {
            statements.nodes.push(word);
        }
        self.eat_punct(";");
        Ok(())
    }

    fn stmt_message(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let frame_id_dbc =
            parse_int(&self.expect_number("帧 ID")?).ok_or_else(|| "帧 ID 不是整数".to_string())?;
        let name = self.expect_word("报文名")?;
        self.expect_punct(":")?;
        let length_text = self.expect_number("报文长度")?;
        let length = parse_int_auto(&length_text)
            .filter(|value| *value >= 0)
            .ok_or_else(|| format!("报文长度 {length_text:?} 无法解析"))?
            as usize;
        let sender = self.expect_word("发送节点")?;

        let mut signals = Vec::new();
        while self.is_kw("SG_") {
            let start = self.pos;
            match self.stmt_signal() {
                Ok(signal) => signals.push(signal),
                Err(message) => {
                    let line = self.toks.get(start).map(|token| token.line).unwrap_or(0);
                    self.warnings
                        .push(format!("第 {line} 行：{message}（信号已跳过）"));
                    if self.pos <= start {
                        self.pos = start + 1;
                    }
                    self.resync();
                }
            }
        }

        statements.messages.push(RawMessage {
            frame_id_dbc,
            name,
            length,
            sender,
            signals,
        });
        Ok(())
    }

    fn stmt_signal(&mut self) -> Result<RawSignal, String> {
        self.pos += 1;
        let name = self.expect_word("信号名")?;
        let mux_marker = self.take_word();
        self.expect_punct(":")?;
        let start = parse_int(&self.expect_number("起始位")?)
            .filter(|value| *value >= 0)
            .ok_or_else(|| "起始位不是非负整数".to_string())? as u32;
        self.expect_punct("|")?;
        let length = parse_int(&self.expect_number("位长")?)
            .filter(|value| *value >= 0)
            .ok_or_else(|| "位长不是非负整数".to_string())? as u32;
        self.expect_punct("@")?;
        let order = self.expect_number("字节序")?;
        let byte_order = if order == "0" {
            ByteOrder::BigEndian
        } else {
            ByteOrder::LittleEndian
        };
        let is_signed = if self.eat_punct("-") {
            true
        } else if self.eat_punct("+") {
            false
        } else {
            return Err("缺少符号位".to_string());
        };
        self.expect_punct("(")?;
        let scale = self.expect_number("系数")?;
        self.expect_punct(",")?;
        let offset = self.expect_number("偏移")?;
        self.expect_punct(")")?;
        self.expect_punct("[")?;
        let minimum = self.expect_number("最小值")?;
        self.expect_punct("|")?;
        let maximum = self.expect_number("最大值")?;
        self.expect_punct("]")?;
        let unit = self.expect_string("单位")?;

        let mut receivers = vec![self.expect_word("接收节点")?];
        while self.eat_punct(",") {
            receivers.push(self.expect_word("接收节点")?);
        }

        Ok(RawSignal {
            name,
            mux_marker,
            start,
            length,
            byte_order,
            is_signed,
            scale,
            offset,
            minimum,
            maximum,
            unit,
            receivers,
        })
    }

    fn stmt_comment(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        if self.take_string().is_some() {
            // 总线注释：cantools 会拼接，但上位机用不到，直接吃掉
        } else if self.eat_kw("SG_") {
            let frame_id = parse_int(&self.expect_number("帧 ID")?)
                .ok_or_else(|| "帧 ID 不是整数".to_string())?;
            let name = self.expect_word("信号名")?;
            let text = self.expect_string("注释")?;
            statements
                .signal_comments
                .entry(frame_id)
                .or_default()
                .insert(name, text);
        } else if self.eat_kw("BO_") {
            let frame_id = parse_int(&self.expect_number("帧 ID")?)
                .ok_or_else(|| "帧 ID 不是整数".to_string())?;
            let text = self.expect_string("注释")?;
            statements.message_comments.insert(frame_id, text);
        } else if self.eat_kw("BU_") {
            self.expect_word("节点名")?;
            self.expect_string("注释")?;
        } else if self.eat_kw("EV_") {
            self.expect_word("环境变量名")?;
            self.expect_string("注释")?;
        } else {
            return Err("CM_ 缺少注释对象".to_string());
        }
        self.expect_punct(";")?;
        Ok(())
    }

    fn stmt_attribute_definition(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        for kw in ["SG_", "BO_", "EV_", "BU_"] {
            if self.eat_kw(kw) {
                break;
            }
        }
        let name = self.expect_string("属性名")?;
        let type_name = self.expect_word("属性类型")?;

        let mut choices = Vec::new();
        if self.is_kind(Tok::Str) {
            choices.push(self.expect_string("枚举项")?);
            while self.eat_punct(",") {
                choices.push(self.expect_string("枚举项")?);
            }
        } else {
            // INT/FLOAT/HEX 的上下界，用不到
            while self.is_kind(Tok::Number) {
                self.pos += 1;
            }
        }
        self.expect_punct(";")?;

        statements.attribute_defs.push(RawAttrDef {
            name,
            type_name,
            choices,
        });
        Ok(())
    }

    fn stmt_attribute_default(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let name = self.expect_string("属性名")?;
        let value = self
            .take_number()
            .or_else(|| self.take_string())
            .ok_or_else(|| "缺少默认值".to_string())?;
        self.expect_punct(";")?;
        statements.attribute_defaults.insert(name, value);
        Ok(())
    }

    fn stmt_attribute(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let name = self.expect_string("属性名")?;

        // cantools 只用第一个对象引用，其余的解析后丢弃。
        enum Target {
            Message(i64),
            Signal(i64, String),
            Node(String),
            EnvVar,
        }
        let mut target = None;
        loop {
            let current = match self.peek() {
                Some(token) if token.kind == Tok::Keyword => token.text.clone(),
                _ => break,
            };
            match current.as_str() {
                "BO_" => {
                    self.pos += 1;
                    let frame_id = parse_int(&self.expect_number("帧 ID")?)
                        .ok_or_else(|| "帧 ID 不是整数".to_string())?;
                    target.get_or_insert(Target::Message(frame_id));
                }
                "SG_" => {
                    self.pos += 1;
                    let frame_id = parse_int(&self.expect_number("帧 ID")?)
                        .ok_or_else(|| "帧 ID 不是整数".to_string())?;
                    let signal = self.expect_word("信号名")?;
                    target.get_or_insert(Target::Signal(frame_id, signal));
                }
                "BU_" => {
                    self.pos += 1;
                    let node = self.expect_word("节点名")?;
                    target.get_or_insert(Target::Node(node));
                }
                "EV_" => {
                    self.pos += 1;
                    self.expect_word("环境变量名")?;
                    target.get_or_insert(Target::EnvVar);
                }
                _ => break,
            }
        }

        let value = self
            .take_number()
            .or_else(|| self.take_string())
            .or_else(|| self.take_word())
            .ok_or_else(|| "缺少属性值".to_string())?;
        self.expect_punct(";")?;

        match target {
            Some(Target::Message(frame_id)) => {
                statements
                    .message_attributes
                    .entry(frame_id)
                    .or_default()
                    .insert(name, value);
            }
            Some(Target::Signal(frame_id, signal)) => {
                statements
                    .signal_attributes
                    .entry(frame_id)
                    .or_default()
                    .entry(signal)
                    .or_default()
                    .insert(name, value);
            }
            Some(Target::Node(node)) => {
                statements
                    .node_attributes
                    .entry(node)
                    .or_default()
                    .insert(name, value);
            }
            Some(Target::EnvVar) => {}
            None => {
                // 数据库级属性（BusType 等），上位机用不到
            }
        }
        Ok(())
    }

    fn stmt_choices(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let frame_id = match self.take_number() {
            Some(text) => parse_int(&text).ok_or_else(|| "帧 ID 不是整数".to_string())?,
            None => {
                // 没有帧 ID 的 VAL_ 是全局值表，cantools 直接忽略
                self.expect_word("值表名")?;
                while self.is_kind(Tok::Number) {
                    self.pos += 1;
                    self.expect_string("值文本")?;
                }
                self.expect_punct(";")?;
                return Ok(());
            }
        };
        let name = self.expect_word("信号名")?;

        let mut pairs: Vec<(i64, String)> = Vec::new();
        while let Some(value_text) = self.take_number() {
            let value =
                parse_int(&value_text).ok_or_else(|| format!("值表项 {value_text:?} 不是整数"))?;
            let text = self.expect_string("值文本")?;
            match pairs.iter_mut().find(|(existing, _)| *existing == value) {
                Some(slot) => slot.1 = text,
                None => pairs.push((value, text)),
            }
        }
        self.expect_punct(";")?;

        if !pairs.is_empty() {
            statements
                .choices
                .entry(frame_id)
                .or_default()
                .insert(name, pairs);
        }
        Ok(())
    }

    fn stmt_signal_type(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let frame_id =
            parse_int(&self.expect_number("帧 ID")?).ok_or_else(|| "帧 ID 不是整数".to_string())?;
        let name = self.expect_word("信号名")?;
        self.expect_punct(":")?;
        let signal_type = parse_int(&self.expect_number("信号类型")?)
            .ok_or_else(|| "信号类型不是整数".to_string())?;
        self.expect_punct(";")?;
        statements
            .signal_types
            .entry(frame_id)
            .or_default()
            .insert(name, signal_type);
        Ok(())
    }

    fn stmt_mux_values(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let frame_id =
            parse_int(&self.expect_number("帧 ID")?).ok_or_else(|| "帧 ID 不是整数".to_string())?;
        let signal_name = self.expect_word("信号名")?;
        let multiplexer_name = self.expect_word("复用器信号名")?;

        let mut ids: Vec<i64> = Vec::new();
        let mut truncated = false;
        loop {
            let lower_text = self.expect_number("复用 id 下界")?;
            let upper_text = self.expect_number("复用 id 上界")?;
            let lower = parse_int(&lower_text)
                .ok_or_else(|| format!("复用 id 下界 {lower_text:?} 不是整数"))?;
            // 范围写作 `1-3`，tokenizer 切成 `1` 与 `-3`，上界要去掉前导负号。
            let upper = parse_int(upper_text.strip_prefix('-').unwrap_or(&upper_text))
                .ok_or_else(|| format!("复用 id 上界 {upper_text:?} 不是整数"))?;
            for id in lower..=upper {
                if ids.len() >= MAX_MUX_IDS {
                    truncated = true;
                    break;
                }
                ids.push(id);
            }
            if truncated || !self.eat_punct(",") {
                break;
            }
        }
        self.expect_punct(";")?;
        if truncated {
            self.warnings.push(format!(
                "复用 id 展开超过 {MAX_MUX_IDS} 个，已截断（报文 {frame_id:#X} 信号 {signal_name}）"
            ));
        }

        statements
            .mux_values
            .entry(frame_id)
            .or_default()
            .entry(multiplexer_name)
            .or_default()
            .insert(signal_name, ids);
        Ok(())
    }

    fn stmt_extra_senders(&mut self, statements: &mut Statements) -> Result<(), String> {
        self.pos += 1;
        let frame_id =
            parse_int(&self.expect_number("帧 ID")?).ok_or_else(|| "帧 ID 不是整数".to_string())?;
        self.expect_punct(":")?;
        let entry = statements.extra_senders.entry(frame_id).or_default();
        entry.push(self.expect_word("发送节点")?);
        while self.eat_punct(",") {
            entry.push(self.expect_word("发送节点")?);
        }
        self.expect_punct(";")?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 归并成模型
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum AttrValue {
    Int(i64),
    Float(f64),
    Str(String),
}

impl AttrValue {
    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Float(value) if value.is_finite() => Some(value.trunc() as i64),
            _ => None,
        }
    }

    fn as_float(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Float(value) => Some(*value),
            Self::Str(_) => None,
        }
    }

    fn to_display(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
            Self::Str(value) => value.clone(),
        }
    }
}

struct AttrDef {
    type_name: String,
    choices: Vec<String>,
    default: Option<AttrValue>,
}

fn resolve(statements: Statements) -> Dbc {
    let mut warnings: Vec<String> = Vec::new();

    // 定义表：同名后写覆盖先写；默认值按类型转换。
    let mut definitions: HashMap<String, AttrDef> = HashMap::new();
    for raw in &statements.attribute_defs {
        let default = statements
            .attribute_defaults
            .get(&raw.name)
            .map(|text| convert_default(&raw.type_name, text));
        definitions.insert(
            raw.name.clone(),
            AttrDef {
                type_name: raw.type_name.clone(),
                choices: raw.choices.clone(),
                default,
            },
        );
    }

    let message_attributes: HashMap<i64, HashMap<String, AttrValue>> = statements
        .message_attributes
        .iter()
        .map(|(frame_id, attrs)| {
            (
                *frame_id,
                convert_attributes(
                    attrs,
                    &definitions,
                    &format!("帧 {frame_id:#X}"),
                    &mut warnings,
                ),
            )
        })
        .collect();
    let signal_attributes: HashMap<i64, HashMap<String, HashMap<String, AttrValue>>> = statements
        .signal_attributes
        .iter()
        .map(|(frame_id, by_signal)| {
            let converted = by_signal
                .iter()
                .map(|(signal, attrs)| {
                    (
                        signal.clone(),
                        convert_attributes(
                            attrs,
                            &definitions,
                            &format!("帧 {frame_id:#X} 信号 {signal}"),
                            &mut warnings,
                        ),
                    )
                })
                .collect();
            (*frame_id, converted)
        })
        .collect();
    let node_attributes: HashMap<String, HashMap<String, AttrValue>> = statements
        .node_attributes
        .iter()
        .map(|(node, attrs)| {
            (
                node.clone(),
                convert_attributes(attrs, &definitions, &format!("节点 {node}"), &mut warnings),
            )
        })
        .collect();

    let node_long = |short: &str| -> String {
        node_attributes
            .get(short)
            .and_then(|attrs| attrs.get("SystemNodeLongSymbol"))
            .map(AttrValue::to_display)
            .unwrap_or_else(|| short.to_string())
    };

    let mut messages = Vec::new();
    for raw in &statements.messages {
        if raw.name == "VECTOR__INDEPENDENT_SIG_MSG" {
            continue;
        }

        let frame_id = (raw.frame_id_dbc & 0x7fff_ffff) as u32;
        let is_extended = raw.frame_id_dbc & 0x8000_0000 != 0;
        let attrs = message_attributes.get(&raw.frame_id_dbc);

        let frame_format = frame_format(&definitions, attrs, &mut warnings, raw.frame_id_dbc);
        let is_fd = frame_format
            .as_deref()
            .map(|format| format.ends_with("CAN_FD"))
            .unwrap_or(false);

        let mut senders = vec![node_long(&raw.sender)];
        for extra in statements
            .extra_senders
            .get(&raw.frame_id_dbc)
            .into_iter()
            .flatten()
        {
            let long = node_long(extra);
            if !senders.contains(&long) {
                senders.push(long);
            }
        }
        if senders == ["Vector__XXX"] {
            senders.clear();
        }

        // 报文级复用器：第一个标记以 M 结尾的信号；出现第二个则整条报文放弃复用树。
        let mut root_multiplexer: Option<String> = None;
        for signal in &raw.signals {
            if signal
                .mux_marker
                .as_deref()
                .map(|marker| marker.ends_with('M'))
                .unwrap_or(false)
            {
                if root_multiplexer.is_none() {
                    root_multiplexer = Some(signal.name.clone());
                } else {
                    root_multiplexer = None;
                    break;
                }
            }
        }

        let frame_mux_values = statements.mux_values.get(&raw.frame_id_dbc);
        let mut multiplexer_of_signal: HashMap<&str, &str> = HashMap::new();
        if let Some(by_multiplexer) = frame_mux_values {
            for (multiplexer_name, signals) in by_multiplexer {
                for signal_name in signals.keys() {
                    multiplexer_of_signal.insert(signal_name.as_str(), multiplexer_name.as_str());
                }
            }
        }

        let mut signals = Vec::with_capacity(raw.signals.len());
        for raw_signal in &raw.signals {
            let signal_attrs = signal_attributes
                .get(&raw.frame_id_dbc)
                .and_then(|by_signal| by_signal.get(&raw_signal.name));

            let name = signal_attrs
                .and_then(|attrs| attrs.get("SystemSignalLongSymbol"))
                .map(AttrValue::to_display)
                .unwrap_or_else(|| raw_signal.name.clone());

            let (minimum, maximum) = if raw_signal.minimum == "0" && raw_signal.maximum == "0" {
                (None, None)
            } else {
                (num(&raw_signal.minimum), num(&raw_signal.maximum))
            };

            let receivers = if raw_signal.receivers == ["Vector__XXX"] {
                Vec::new()
            } else {
                raw_signal
                    .receivers
                    .iter()
                    .map(|receiver| node_long(receiver))
                    .collect()
            };

            let choices = statements
                .choices
                .get(&raw.frame_id_dbc)
                .and_then(|by_signal| by_signal.get(&raw_signal.name))
                .cloned()
                .unwrap_or_default();

            let is_float = statements
                .signal_types
                .get(&raw.frame_id_dbc)
                .and_then(|by_signal| by_signal.get(&raw_signal.name))
                .map(|signal_type| *signal_type == 1 || *signal_type == 2)
                .unwrap_or(false);

            let scale = num(&raw_signal.scale).unwrap_or(1.0);
            let offset = num(&raw_signal.offset).unwrap_or(0.0);

            let raw_initial = signal_attrs
                .and_then(|attrs| attrs.get("GenSigStartValue"))
                .and_then(|value| match value {
                    AttrValue::Str(_) => {
                        warnings.push(format!(
                            "信号 {}/{} 的 GenSigStartValue 不是数值，已忽略",
                            raw.name, raw_signal.name
                        ));
                        None
                    }
                    other => other.as_float(),
                });
            let initial = raw_initial.and_then(|raw_value| {
                let key = raw_value.trunc() as i64;
                if choices.iter().any(|(value, _)| *value == key) {
                    // 命中值表时 cantools 返回命名值，界面拿不到数值
                    None
                } else {
                    Some(raw_value * scale + offset)
                }
            });

            let marker = raw_signal.mux_marker.as_deref();
            let is_multiplexer = marker.map(|m| m.ends_with('M')).unwrap_or(false);

            // 复用 id：报文级复用器存在时取标记里的 m<ID>，否则看 SG_MUL_VAL_ 登记的父复用器。
            let mut ids: Vec<i64> = Vec::new();
            let mut multiplexer_name = root_multiplexer.clone();
            if root_multiplexer.is_some() {
                if let Some(marker) = marker {
                    if !marker.ends_with('M') {
                        if !marker.starts_with('m') {
                            warnings.push(format!(
                                "信号 {}/{} 的复用标记 {marker:?} 不是 m<ID>，已忽略",
                                raw.name, raw_signal.name
                            ));
                        } else if let Some(value) = parse_int(&marker[1..]) {
                            ids.push(value);
                        }
                    }
                }
            } else {
                multiplexer_name = multiplexer_of_signal
                    .get(raw_signal.name.as_str())
                    .map(|name| (*name).to_string());
            }

            let multiplexer_ids = multiplexer_name.as_deref().and_then(|name| {
                let extra = frame_mux_values
                    .and_then(|by_multiplexer| by_multiplexer.get(name))
                    .and_then(|by_signal| by_signal.get(&raw_signal.name));
                if let Some(extra) = extra {
                    ids.extend(extra.iter().copied());
                }
                if ids.is_empty() {
                    None
                } else {
                    ids.sort_unstable();
                    ids.dedup();
                    Some(ids)
                }
            });

            // 父复用器链接与 id 独立：有标记才算复用信号，复用器自身不算自己的子节点。
            let multiplexer_signal = match marker {
                None => None,
                Some(_) => match root_multiplexer.as_deref() {
                    None => multiplexer_of_signal
                        .get(raw_signal.name.as_str())
                        .map(|name| (*name).to_string()),
                    Some(root) if root != raw_signal.name => Some(root.to_string()),
                    Some(_) => None,
                },
            };

            signals.push(DbcSignal {
                name,
                short_name: raw_signal.name.clone(),
                start: raw_signal.start,
                length: raw_signal.length,
                byte_order: raw_signal.byte_order,
                is_signed: raw_signal.is_signed,
                is_float,
                scale,
                offset,
                unit: if raw_signal.unit.is_empty() {
                    None
                } else {
                    Some(raw_signal.unit.clone())
                },
                minimum,
                maximum,
                comment: statements
                    .signal_comments
                    .get(&raw.frame_id_dbc)
                    .and_then(|by_signal| by_signal.get(&raw_signal.name))
                    .cloned(),
                choices,
                raw_initial,
                initial,
                is_multiplexer,
                multiplexer_ids,
                multiplexer_signal,
                receivers,
            });
        }

        signals.sort_by_key(DbcSignal::sequential_start_bit);

        messages.push(DbcMessage {
            name: attrs
                .and_then(|attrs| attrs.get("SystemMessageLongSymbol"))
                .map(AttrValue::to_display)
                .unwrap_or_else(|| raw.name.clone()),
            short_name: raw.name.clone(),
            frame_id,
            is_extended,
            is_fd,
            length: raw.length,
            cycle_time: cycle_time(&definitions, attrs),
            senders,
            comment: statements.message_comments.get(&raw.frame_id_dbc).cloned(),
            signals,
            unused_bit_pattern: 0xff,
        });
    }

    let nodes = statements
        .nodes
        .iter()
        .map(|node| node_long(node))
        .collect();

    Dbc {
        version: statements.version,
        nodes,
        messages,
        warnings,
    }
}

fn convert_attributes(
    raw: &HashMap<String, String>,
    definitions: &HashMap<String, AttrDef>,
    owner: &str,
    warnings: &mut Vec<String>,
) -> HashMap<String, AttrValue> {
    raw.iter()
        .filter_map(|(name, text)| {
            let Some(definition) = definitions.get(name) else {
                warnings.push(format!("{owner} 的属性 {name:?} 没有 BA_DEF_ 定义，已忽略"));
                return None;
            };
            Some((name.clone(), convert_attribute(&definition.type_name, text)))
        })
        .collect()
}
/// 属性值按定义类型转换：INT/HEX/ENUM 取整，FLOAT 取浮点，其余保留原文。
fn convert_attribute(type_name: &str, text: &str) -> AttrValue {
    match type_name {
        "INT" | "HEX" | "ENUM" => to_int(text)
            .map(AttrValue::Int)
            .unwrap_or_else(|| AttrValue::Str(text.to_string())),
        "FLOAT" => to_float(text)
            .map(AttrValue::Float)
            .unwrap_or_else(|| AttrValue::Str(text.to_string())),
        _ => AttrValue::Str(text.to_string()),
    }
}

/// 默认值只对 INT/HEX/FLOAT 转换，ENUM/STRING 保留原文。
fn convert_default(type_name: &str, text: &str) -> AttrValue {
    match type_name {
        "INT" | "HEX" => to_int(text)
            .map(AttrValue::Int)
            .unwrap_or_else(|| AttrValue::Str(text.to_string())),
        "FLOAT" => to_float(text)
            .map(AttrValue::Float)
            .unwrap_or_else(|| AttrValue::Str(text.to_string())),
        _ => AttrValue::Str(text.to_string()),
    }
}

fn frame_format(
    definitions: &HashMap<String, AttrDef>,
    attributes: Option<&HashMap<String, AttrValue>>,
    warnings: &mut Vec<String>,
    frame_id_dbc: i64,
) -> Option<String> {
    let definition = definitions.get("VFrameFormat")?;

    let builtin: Vec<String> = BUILTIN_VFRAMEFORMAT
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let (choices, default) = if definition.type_name == "INT" {
        let default = definition
            .default
            .as_ref()
            .and_then(AttrValue::as_int)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| builtin.get(index).cloned());
        if default.is_none() {
            warnings.push(
                "VFrameFormat 定义成 INT 却没有有效默认值，cantools 会直接失败，这里按无默认处理"
                    .to_string(),
            );
        }
        (builtin, default)
    } else {
        (
            definition.choices.clone(),
            definition.default.as_ref().map(AttrValue::to_display),
        )
    };

    let Some(value) = attributes.and_then(|attrs| attrs.get("VFrameFormat")) else {
        return default;
    };
    let Some(index) = value.as_int().and_then(|index| usize::try_from(index).ok()) else {
        warnings.push(format!(
            "帧 {frame_id_dbc:#X} 的 VFrameFormat 不是有效的枚举下标，已忽略"
        ));
        return None;
    };
    match choices.get(index) {
        Some(name) => Some(name.clone()),
        None => {
            warnings.push(format!(
                "帧 {frame_id_dbc:#X} 的 VFrameFormat 下标 {index} 超出枚举范围，已忽略"
            ));
            None
        }
    }
}

fn cycle_time(
    definitions: &HashMap<String, AttrDef>,
    attributes: Option<&HashMap<String, AttrValue>>,
) -> Option<i64> {
    let definition = definitions.get("GenMsgCycleTime")?;
    let value = match attributes.and_then(|attrs| attrs.get("GenMsgCycleTime")) {
        Some(attribute) => attribute.as_int(),
        None => definition.default.as_ref().and_then(AttrValue::as_int),
    };
    value.filter(|cycle| *cycle != 0)
}

/// cantools 的 `num()`：先按整数，再按浮点。
fn num(text: &str) -> Option<f64> {
    parse_int(text)
        .map(|value| value as f64)
        .or_else(|| text.parse::<f64>().ok())
}

/// 十进制整数。
fn parse_int(text: &str) -> Option<i64> {
    text.parse::<i64>().ok()
}

/// 报文长度用的 `int(text, 0)`，支持 0x 前缀。
fn parse_int_auto(text: &str) -> Option<i64> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()
    } else {
        parse_int(text)
    }
}

/// `int(Decimal(text))`：整数直接取，否则按十进制浮点向零截断。
fn to_int(text: &str) -> Option<i64> {
    if let Some(value) = parse_int(text) {
        return Some(value);
    }
    let value = text.parse::<f64>().ok()?;
    if value.is_finite() {
        Some(value.trunc() as i64)
    } else {
        None
    }
}

fn to_float(text: &str) -> Option<f64> {
    text.parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASIC: &str = r#"
VERSION "1.0"

NS_ :
	NS_DESC_
	CM_
	BA_DEF_
	BA_
	VAL_
	CAT_DEF_
	CAT_
	FILTER
	BA_DEF_DEF_
	EV_DATA_
	ENVVAR_DATA_
	SGTYPE_
	SGTYPE_VAL_
	BA_DEF_SGTYPE_
	BA_SGTYPE_
	SIG_TYPE_REF_
	VAL_TABLE_
	SIG_GROUP_
	SIG_VALTYPE_
	SIGTYPE_VALTYPE_
	BO_TX_BU_
	BA_DEF_REL_
	BA_REL_
	BA_DEF_DEF_REL_
	BU_SG_REL_
	BU_EV_REL_
	BU_BO_REL_
	NS_

BS_:

BU_: ECU_A ECU_B

BO_ 291 EngineData: 8 ECU_A
 SG_ Speed : 0|16@1+ (0.01,-100) [0|655.35] "km/h" ECU_B
 SG_ Temp : 16|8@1- (1,0) [0|0] "" Vector__XXX
 SG_ Counter : 7|8@0+ (1,0) [0|255] "" ECU_A,ECU_B

BO_ 2147483648 ExtMsg: 4 ECU_A
 SG_ Flag : 0|1@1+ (1,0) [0|1] "" Vector__XXX
"#;

    fn message<'a>(dbc: &'a Dbc, name: &str) -> &'a DbcMessage {
        dbc.messages
            .iter()
            .find(|message| message.name == name)
            .unwrap_or_else(|| panic!("找不到报文 {name}"))
    }

    #[test]
    fn parses_messages_and_signal_layout() {
        let dbc = parse(BASIC);
        assert_eq!(dbc.version.as_deref(), Some("1.0"));
        assert_eq!(dbc.nodes, vec!["ECU_A", "ECU_B"]);
        assert_eq!(dbc.messages.len(), 2);

        let engine = message(&dbc, "EngineData");
        assert_eq!(engine.frame_id, 291);
        assert!(!engine.is_extended);
        assert_eq!(engine.length, 8);
        assert_eq!(engine.senders, vec!["ECU_A"]);
        assert!(!engine.is_fd);

        // 按顺序位号稳定排序：Speed(0) Counter(BE 起始 7 → 网络位 0) Temp(16)
        let names: Vec<&str> = engine
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["Speed", "Counter", "Temp"]);

        let speed = engine.signal("Speed").unwrap();
        assert_eq!((speed.start, speed.length), (0, 16));
        assert_eq!(speed.byte_order, ByteOrder::LittleEndian);
        assert!(!speed.is_signed);
        assert_eq!((speed.scale, speed.offset), (0.01, -100.0));
        assert_eq!(speed.unit.as_deref(), Some("km/h"));
        assert_eq!((speed.minimum, speed.maximum), (Some(0.0), Some(655.35)));
        assert_eq!(speed.receivers, vec!["ECU_B"]);

        let temp = engine.signal("Temp").unwrap();
        assert!(temp.is_signed);
        assert_eq!(temp.unit, None);
        // min 与 max 都是 "0" 时 cantools 记 None
        assert_eq!((temp.minimum, temp.maximum), (None, None));
        assert!(temp.receivers.is_empty());

        let counter = engine.signal("Counter").unwrap();
        assert_eq!(counter.byte_order, ByteOrder::BigEndian);
        assert_eq!(counter.sequential_start_bit(), 0);
        assert_eq!(counter.receivers, vec!["ECU_A", "ECU_B"]);

        let ext = message(&dbc, "ExtMsg");
        assert!(ext.is_extended);
        assert_eq!(ext.frame_id, 0);
        assert_eq!(ext.dbc_frame_id(), 2147483648);
    }

    #[test]
    fn drops_independent_signal_message() {
        let dbc = parse(
            r#"
BO_ 1 VECTOR__INDEPENDENT_SIG_MSG: 0 Vector__XXX
 SG_ Orphan : 0|8@1+ (1,0) [0|255] "" Vector__XXX

BO_ 2 Real: 1 ECU
 SG_ Sig : 0|8@1+ (1,0) [0|255] "" ECU
"#,
        );
        assert_eq!(dbc.messages.len(), 1);
        assert_eq!(dbc.messages[0].name, "Real");
    }

    #[test]
    fn resolves_attributes_comments_and_choices() {
        let dbc = parse(
            r#"
VERSION ""

NS_ :
BS_:
BU_: ECU_A ECU_B

BO_ 100 Msg: 8 ECU_A
 SG_ Mode : 0|4@1+ (1,0) [0|15] "" ECU_B
 SG_ Cycle : 8|8@1+ (1,0) [0|255] "" ECU_B

CM_ "总线注释";
CM_ BO_ 100 "报文注释";
CM_ SG_ 100 Mode "信号注释";
CM_ BU_ ECU_A "节点注释";

BA_DEF_ BO_ "GenMsgCycleTime" INT 0 65535;
BA_DEF_DEF_ "GenMsgCycleTime" 100;
BA_DEF_ BO_ "VFrameFormat" ENUM "StandardCAN","ExtendedCAN","reserved","J1939PG","reserved","reserved","reserved","reserved","reserved","reserved","reserved","reserved","reserved","reserved","StandardCAN_FD","ExtendedCAN_FD";
BA_DEF_DEF_ "VFrameFormat" "StandardCAN";
BA_DEF_ SG_ "GenSigStartValue" INT 0 65535;
BA_DEF_ SG_ "SystemSignalLongSymbol" STRING ;
BA_DEF_ BO_ "SystemMessageLongSymbol" STRING ;
BA_DEF_ BU_ "SystemNodeLongSymbol" STRING ;

BA_ "GenMsgCycleTime" BO_ 100 20;
BA_ "VFrameFormat" BO_ 100 14;
BA_ "GenSigStartValue" SG_ 100 Mode 3;
BA_ "GenSigStartValue" SG_ 100 Cycle 7;
BA_ "SystemSignalLongSymbol" SG_ 100 Mode "ModeLong";
BA_ "SystemMessageLongSymbol" BO_ 100 "MessageLong";
BA_ "SystemNodeLongSymbol" BU_ ECU_A "NodeLong";

VAL_ 100 Mode 0 "Off" 3 "On" ;
"#,
        );

        let msg = message(&dbc, "MessageLong");
        assert!(msg.is_fd);
        assert_eq!(msg.cycle_time, Some(20));
        assert_eq!(msg.comment.as_deref(), Some("报文注释"));
        assert_eq!(msg.senders, vec!["NodeLong"]);

        let mode = msg.signal("ModeLong").unwrap();
        assert_eq!(mode.short_name, "Mode");
        assert_eq!(mode.comment.as_deref(), Some("信号注释"));
        assert_eq!(
            mode.choices,
            vec![(0, "Off".to_string()), (3, "On".to_string())]
        );
        assert_eq!(mode.raw_initial, Some(3.0));
        // 命中值表：cantools 给出命名值，界面拿不到数值
        assert_eq!(mode.initial, None);
        assert_eq!(mode.receivers, vec!["ECU_B"]);

        let cycle = msg.signal("Cycle").unwrap();
        assert_eq!(cycle.initial, Some(7.0));
    }

    #[test]
    fn vframeformat_int_definition_uses_builtin_enum() {
        let dbc = parse(
            r#"
BU_: ECU

BO_ 1 Plain: 1 ECU
 SG_ A : 0|8@1+ (1,0) [0|255] "" ECU

BO_ 2 Fd: 1 ECU
 SG_ A : 0|8@1+ (1,0) [0|255] "" ECU

BA_DEF_ BO_ "VFrameFormat" INT 0 15;
BA_DEF_DEF_ "VFrameFormat" 0;
BA_ "VFrameFormat" BO_ 2 15;
"#,
        );
        assert!(!message(&dbc, "Plain").is_fd);
        assert!(message(&dbc, "Fd").is_fd);
    }

    #[test]
    fn resolves_multiplexing() {
        let dbc = parse(
            r#"
BU_: ECU

BO_ 1 Muxed: 8 ECU
 SG_ Selector M : 0|8@1+ (1,0) [0|255] "" ECU
 SG_ Left m0 : 8|8@1+ (1,0) [0|255] "" ECU
 SG_ Right m1 : 16|8@1+ (1,0) [0|255] "" ECU

BO_ 2 Extended: 8 ECU
 SG_ Sel M : 0|8@1+ (1,0) [0|255] "" ECU
 SG_ Payload m0 : 8|8@1+ (1,0) [0|255] "" ECU

SG_MUL_VAL_ 2 Payload Sel 0-3, 8-8 ;

BO_ 3 Nested: 8 ECU
 SG_ Both m2M : 0|8@1+ (1,0) [0|255] "" ECU
 SG_ Child m2 : 8|8@1+ (1,0) [0|255] "" ECU
"#,
        );

        let muxed = message(&dbc, "Muxed");
        let selector = muxed.signal("Selector").unwrap();
        assert!(selector.is_multiplexer);
        assert_eq!(selector.multiplexer_ids, None);
        assert_eq!(selector.multiplexer_signal, None);

        let left = muxed.signal("Left").unwrap();
        assert_eq!(left.multiplexer_ids, Some(vec![0]));
        assert_eq!(left.multiplexer_signal.as_deref(), Some("Selector"));

        let right = muxed.signal("Right").unwrap();
        assert_eq!(right.multiplexer_ids, Some(vec![1]));
        assert_eq!(right.mux_value(), 1);

        // 标记 id 与 SG_MUL_VAL_ 的范围合并后去重排序
        let extended = message(&dbc, "Extended");
        let payload = extended.signal("Payload").unwrap();
        assert_eq!(payload.multiplexer_ids, Some(vec![0, 1, 2, 3, 8]));
        assert_eq!(payload.mux_value(), 0);

        // m2M 既是复用信号又带 id：标记以 M 结尾，id 不从标记取
        let nested = message(&dbc, "Nested");
        let both = nested.signal("Both").unwrap();
        assert!(both.is_multiplexer);
        assert_eq!(both.multiplexer_ids, None);
        assert_eq!(both.multiplexer_signal, None);
        let child = nested.signal("Child").unwrap();
        assert_eq!(child.multiplexer_ids, Some(vec![2]));
        assert_eq!(child.multiplexer_signal.as_deref(), Some("Both"));
    }

    #[test]
    fn appends_extra_senders_and_float_signals() {
        let dbc = parse(
            r#"
BU_: ECU_A ECU_B ECU_C

BO_ 1 Msg: 8 ECU_A
 SG_ Value : 0|32@1+ (1,0) [0|0] "" ECU_B

BO_TX_BU_ 1 : ECU_B,ECU_C;

SIG_VALTYPE_ 1 Value : 1;
"#,
        );
        let msg = message(&dbc, "Msg");
        assert_eq!(msg.senders, vec!["ECU_A", "ECU_B", "ECU_C"]);
        assert!(msg.signal("Value").unwrap().is_float);
    }

    #[test]
    fn keeps_other_messages_when_a_statement_is_broken() {
        let dbc = parse(
            r#"
BU_: ECU

BO_ 1 Broken: 8 ECU
 SG_ Bad : 0|8@1+ (1,0) [0|255] ""

BO_ 2 Good: 8 ECU
 SG_ Fine : 0|8@1+ (1,0) [0|255] "" ECU
"#,
        );
        assert_eq!(dbc.messages.len(), 2);
        let good = message(&dbc, "Good");
        assert_eq!(good.signals.len(), 1);
        assert!(!dbc.warnings.is_empty());
    }

    #[test]
    fn tokenizes_like_cantools() {
        let (tokens, warnings) =
            tokenize("BO_ 1 Msg: 8 ECU // 注释\n SG_ A : 0|8@1+ (1,0) [0|0] \"\" ECU\n");
        assert!(warnings.is_empty());
        let texts: Vec<(&Tok, &str)> = tokens
            .iter()
            .map(|token| (&token.kind, token.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            vec![
                (&Tok::Keyword, "BO_"),
                (&Tok::Number, "1"),
                (&Tok::Word, "Msg"),
                (&Tok::Punct, ":"),
                (&Tok::Number, "8"),
                (&Tok::Word, "ECU"),
                (&Tok::Keyword, "SG_"),
                (&Tok::Word, "A"),
                (&Tok::Punct, ":"),
                (&Tok::Number, "0"),
                (&Tok::Punct, "|"),
                (&Tok::Number, "8"),
                (&Tok::Punct, "@"),
                (&Tok::Number, "1"),
                (&Tok::Punct, "+"),
                (&Tok::Punct, "("),
                (&Tok::Number, "1"),
                (&Tok::Punct, ","),
                (&Tok::Number, "0"),
                (&Tok::Punct, ")"),
                (&Tok::Punct, "["),
                (&Tok::Number, "0"),
                (&Tok::Punct, "|"),
                (&Tok::Number, "0"),
                (&Tok::Punct, "]"),
                (&Tok::Str, ""),
                (&Tok::Word, "ECU"),
            ]
        );
    }

    #[test]
    fn tokenizes_numbers_and_escaped_strings() {
        let (tokens, _) = tokenize("1-3 1.5 1e3 -2 +x \"a\\\"b\" 12ab");
        let texts: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["1", "-3", "1.5", "1e3", "-2", "+", "x", "a\"b", "12", "ab"]
        );
    }

    #[test]
    fn decodes_cp1252_like_python() {
        assert_eq!(decode_cp1252(b"caf\xE9"), "café");
        assert_eq!(decode_cp1252(b"\x80"), "€");
        // Python 的 cp1252 对未定义字节用 errors='replace' 换成 U+FFFD
        assert_eq!(decode_cp1252(b"\x81"), "\u{FFFD}");
    }

    #[test]
    fn prefers_utf8_and_falls_back_to_cp1252() {
        assert_eq!(decode("信号注释".as_bytes()), "信号注释");
        assert_eq!(decode(b"\xEF\xBB\xBFVERSION \"\""), "VERSION \"\"");
        assert_eq!(decode(b"caf\xE9"), "café");
    }
}
