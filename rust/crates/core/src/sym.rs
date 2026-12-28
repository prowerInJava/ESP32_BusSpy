//! SYM（PEAK Symbol Editor）6.0 解析：报文、信号、枚举与复用，产出与 DBC 等价的模型。
//!
//! 与 cantools 45.2.0 的 `sym` 加载器对齐：
//!
//! * 报文：按 `{SEND}` / `{RECEIVE}` / `{SENDRECEIVE}` 固定顺序加载，发送节点分别是
//!   `ECU` / `Peripherals` / 两者；`ID=100h-110h` 展开成区间里的每一条报文；
//!   `Len`（缺省 8，复用报文取同名且没有 ID 的块里的最大值）、`CycleTime`（毫秒）、
//!   `Type=Extended|FDExtended`；注释取 `ID=` 行尾的 `//` 注释；
//! * 信号：`{SIGNALS}` 里定义类型、位宽、字节序（`-m`）、`/f:` `/o:` `/min:` `/max:`
//!   `/u:` `/e:` 与注释，报文里用 `Sig=名字 起始位` 引用；`Var=名字 类型 起始位,位宽`
//!   自带位宽与标志；
//! * 枚举：`{ENUMS}` 的 `Enum=名字(值="文本", …)`，值表挂在信号上；
//! * 复用：`Mux=名字 起始位,位宽 复用值 [标志]`，同名块各自带一组内层信号；
//! * 信号按顺序位号稳定排序，未使用位填 0xFF，节点表为空。
//!
//! 有意的偏差：cantools 遇到未定义的枚举、未声明的信号名或畸形条目会让整份文件失败，
//! 这里只记 warning 并跳过对应信号/报文；`FormatVersion=6.0` 行尾的注释不再强制；
//! `ID=` 区间上界按「去掉前导 - 与结尾 h」解析（cantools 无条件去掉首尾各一个字符）；
//! 单个区间最多展开 4096 个 id。

use std::collections::HashMap;
use std::path::Path;

use crate::dbc::{self, ByteOrder, Dbc, DbcMessage, DbcSignal};

const MAX_WARNINGS: usize = 100;
/// 单个 `ID=…-…` 区间最多展开多少个 id，防止畸形文件把内存吃光。
const MAX_ID_RANGE: i64 = 4096;

/// 读文件并解析。SYM 按 cantools 的默认编码 cp1252 解码。
pub fn load(path: &Path) -> Result<Dbc, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
    parse(&dbc::decode_cp1252(&bytes))
}

/// 解析 SYM 文本。只认 6.0。
pub fn parse(text: &str) -> Result<Dbc, String> {
    if !text
        .split('\n')
        .any(|line| line.starts_with("FormatVersion=6.0"))
    {
        return Err("只支持 SYM 6.0：文件里没有 FormatVersion=6.0".to_string());
    }

    let lines = line_starts(text);
    let mut warnings: Vec<String> = Vec::new();
    let tokens = tokenize(text, &lines, &mut warnings);
    let mut cursor = Cursor {
        tokens: &tokens,
        pos: 0,
        lines: &lines,
    };
    let mut file = File::default();

    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Comment {
            cursor.next();
            continue;
        }
        match item {
            "{ENUMS}" => {
                cursor.next();
                parse_enums(&mut cursor, &mut file, &mut warnings);
            }
            "{SIGNALS}" => {
                cursor.next();
                parse_signal_defs(&mut cursor, &mut file, &mut warnings);
            }
            "{SEND}" | "{RECEIVE}" | "{SENDRECEIVE}" => {
                let section = section_of(item).unwrap_or(Section::Send);
                cursor.next();
                parse_blocks(&mut cursor, section, &mut file, &mut warnings);
            }
            "FormatVersion" => {
                cursor.next();
                cursor.eat("=");
                if let Some(token) = cursor.next() {
                    file.version = Some(token.text.clone());
                }
            }
            "Title" | "UniqueVariables" | "FloatDecimalPlaces" | "BRS" => {
                cursor.next();
                cursor.eat("=");
                cursor.next();
            }
            _ => {
                let offset = cursor.offset();
                push_warning(
                    &mut warnings,
                    format!(
                        "第 {} 行：不认识的条目 {item:?}，已跳过",
                        cursor.line(offset)
                    ),
                );
                cursor.next();
            }
        }
    }

    let messages = build_messages(&file, &mut warnings);
    Ok(Dbc {
        version: file.version,
        nodes: Vec::new(),
        messages,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// 词法
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    Word,
    Number,
    Hex,
    Str,
    Comment,
    Unit,
    Punct,
}

#[derive(Debug, Clone)]
struct Token {
    kind: Tok,
    text: String,
    offset: usize,
}

/// 固定记号，顺序与 cantools 的 token 规格一致（`/u:` 走单独的分支）。
const FIXED: &[&str] = &[
    "/f:", "/o:", "/min:", "/max:", "/spn:", "/d:", "/ln:", "/e:", "/p:", "-m", "-h", "-b", "-s",
    "-t", "-v", "-p", "(", ")", "[", "]", ",", "=", "{ENUMS}", "{SIGNALS}", "{SEND}", "{RECEIVE}",
    "{SENDRECEIVE}",
];

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\r' | b'\n' | b'\t' | 0x0b | 0x0c)
}

fn tokenize(text: &str, lines: &[usize], warnings: &mut Vec<String>) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if is_space(byte) {
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            let mut end = index;
            while end < bytes.len() && bytes[end] != b'\n' {
                end += 1;
            }
            tokens.push(token(Tok::Comment, &text[index..end], index));
            index = end;
            continue;
        }
        if let Some(end) = match_hex(text, index) {
            tokens.push(token(Tok::Hex, &text[index..end], index));
            index = end;
            continue;
        }
        if let Some(end) = match_number(text, index) {
            tokens.push(token(Tok::Number, &text[index..end], index));
            index = end;
            continue;
        }
        if byte == b'"' {
            match match_string(text, index) {
                Some((end, value)) => {
                    tokens.push(token(Tok::Str, &value, index));
                    index = end;
                }
                None => {
                    let mut end = index;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        end += 1;
                    }
                    push_warning(
                        warnings,
                        format!(
                            "第 {} 行：字符串没有闭合，已按整行处理",
                            line_of(lines, index)
                        ),
                    );
                    tokens.push(token(Tok::Str, &text[index + 1..end], index));
                    index = end;
                }
            }
            continue;
        }
        if text[index..].starts_with("/u:") {
            let end = match_unit(text, index);
            tokens.push(token(Tok::Unit, &text[index..end], index));
            index = end;
            continue;
        }
        if let Some(end) = match_fixed(text, index) {
            tokens.push(token(Tok::Punct, &text[index..end], index));
            index = end;
            continue;
        }
        if let Some(end) = match_word(text, index) {
            tokens.push(token(Tok::Word, &text[index..end], index));
            index = end;
            continue;
        }
        push_warning(
            warnings,
            format!(
                "第 {} 行：无法识别的字符 {:?}，已跳过",
                line_of(lines, index),
                text[index..].chars().next().unwrap_or('?')
            ),
        );
        index += utf8_width(byte);
    }
    tokens
}

fn token(kind: Tok, text: &str, offset: usize) -> Token {
    Token {
        kind,
        text: text.to_string(),
        offset,
    }
}

fn match_hex(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start;
    if bytes.get(index) == Some(&b'-') {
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
    }
    while matches!(bytes.get(index), Some(byte) if byte.is_ascii_digit() || (b'A'..=b'F').contains(byte))
    {
        index += 1;
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let mut cursor = index + 1;
        if matches!(bytes.get(cursor), Some(b'-' | b'+')) {
            cursor += 1;
        }
        let exponent = cursor;
        while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_digit()) {
            cursor += 1;
        }
        if cursor > exponent {
            index = cursor;
        }
    }
    if bytes.get(index) == Some(&b'h') {
        Some(index + 1)
    } else {
        None
    }
}

fn match_number(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = start;
    if bytes.get(index) == Some(&b'-') {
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
        let mut cursor = index + 1;
        let fraction = cursor;
        while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_digit()) {
            cursor += 1;
        }
        if cursor > fraction {
            index = cursor;
        }
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        let mut cursor = index + 1;
        if matches!(bytes.get(cursor), Some(b'-' | b'+')) {
            cursor += 1;
        }
        let exponent = cursor;
        while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_digit()) {
            cursor += 1;
        }
        if cursor > exponent {
            index = cursor;
        }
    }
    Some(index)
}

fn match_string(text: &str, start: usize) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut cursor = start + 1;
    let mut chunk = cursor;
    let mut value = String::new();
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'\\' if bytes.get(cursor + 1) == Some(&b'"') => {
                value.push_str(&text[chunk..cursor]);
                value.push('"');
                cursor += 2;
                chunk = cursor;
            }
            b'"' => {
                value.push_str(&text[chunk..cursor]);
                return Some((cursor + 1, value));
            }
            _ => cursor += 1,
        }
    }
    None
}

fn match_unit(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let value_start = start + 3;
    if bytes.get(value_start) == Some(&b'"') {
        if let Some((end, _)) = match_string(text, value_start) {
            return end;
        }
    }
    let mut end = value_start;
    while end < bytes.len() && !is_space(bytes[end]) {
        end += 1;
    }
    end.max(value_start)
}

fn match_fixed(text: &str, start: usize) -> Option<usize> {
    let rest = text.get(start..)?;
    FIXED
        .iter()
        .find(|item| rest.starts_with(**item))
        .map(|item| start + item.len())
}

fn match_word(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes[start] == b'-' {
        let mut cursor = start + 1;
        if matches!(bytes.get(cursor), Some(byte) if (b'A'..=b'F').contains(byte)) {
            cursor += 1;
            while matches!(bytes.get(cursor), Some(byte) if byte.is_ascii_digit() || (b'A'..=b'F').contains(byte))
            {
                cursor += 1;
            }
            if bytes.get(cursor) == Some(&b'h') {
                let next = bytes.get(cursor + 1).copied();
                if !matches!(next, Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_') {
                    return Some(cursor + 1);
                }
            }
        }
    }
    let mut cursor = start;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if is_space(byte) || matches!(byte, b'=' | b'(' | b']' | b'-') {
            break;
        }
        cursor += 1;
    }
    if cursor > start {
        Some(cursor)
    } else {
        None
    }
}

fn utf8_width(byte: u8) -> usize {
    match byte {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => 1,
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_of(lines: &[usize], offset: usize) -> usize {
    match lines.binary_search(&offset) {
        Ok(index) => index + 1,
        Err(index) => index,
    }
}

/// cantools 的 `_load_comment`：去掉前三个字符，再去掉行尾换行。
fn comment_text(raw: &str) -> String {
    let mut chars = raw.chars();
    chars.next();
    chars.next();
    chars.next();
    chars.as_str().trim_end_matches(['\r', '\n']).to_string()
}

/// cantools 的 `/u:` 取值：带引号时去掉前四个字符与最后一个字符。
fn unit_value(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix("/u:")?;
    if rest.starts_with('"') {
        let mut chars = rest.chars();
        chars.next();
        let body = chars.as_str();
        let mut tail = body.chars();
        tail.next_back();
        Some(tail.as_str().to_string())
    } else if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

// ---------------------------------------------------------------------------
// 游标
// ---------------------------------------------------------------------------

struct Cursor<'a> {
    tokens: &'a [Token],
    pos: usize,
    lines: &'a [usize],
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let token = self.tokens.get(self.pos);
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn peek_text(&self) -> Option<(Tok, &'a str)> {
        self.peek().map(|token| (token.kind, token.text.as_str()))
    }

    fn offset(&self) -> usize {
        self.peek().map(|token| token.offset).unwrap_or(0)
    }

    fn line(&self, offset: usize) -> usize {
        line_of(self.lines, offset)
    }

    fn eat(&mut self, text: &str) -> bool {
        match self.peek() {
            Some(token) if token.text == text => {
                self.pos += 1;
                true
            }
            _ => false,
        }
    }

    fn take_comment(&mut self) -> Option<String> {
        let token = self.peek()?;
        if token.kind != Tok::Comment {
            return None;
        }
        let text = comment_text(&token.text);
        self.pos += 1;
        Some(text)
    }

    /// 吃掉 `=` 与后面的一个记号。
    fn take_value(&mut self, warnings: &mut Vec<String>, what: &str) -> Option<String> {
        if !self.eat("=") {
            let offset = self.offset();
            push_warning(
                warnings,
                format!("第 {} 行：{what} 后面缺少 =，按原样继续", self.line(offset)),
            );
        }
        self.next().map(|token| token.text.clone())
    }

    /// 只在下一个记号是数字（含十六进制）时才吃掉它，畸形条目不会吞掉后面的块。
    fn take_number(&mut self) -> Option<String> {
        let token = self.peek()?;
        if token.kind != Tok::Number && token.kind != Tok::Hex {
            return None;
        }
        let text = token.text.clone();
        self.pos += 1;
        Some(text)
    }

    /// 只在下一个记号是十六进制数（`HEXNUMBER` 或 `_HexWord`）时才吃掉它。
    fn take_hex(&mut self) -> Option<String> {
        let token = self.peek()?;
        if token.kind != Tok::Hex && !(token.kind == Tok::Word && is_hex_word(&token.text)) {
            return None;
        }
        let text = token.text.clone();
        self.pos += 1;
        Some(text)
    }
}

// ---------------------------------------------------------------------------
// 语法
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Section {
    Send,
    Receive,
    SendReceive,
}

fn section_of(text: &str) -> Option<Section> {
    match text {
        "{SEND}" => Some(Section::Send),
        "{RECEIVE}" => Some(Section::Receive),
        "{SENDRECEIVE}" => Some(Section::SendReceive),
        _ => None,
    }
}

fn is_section_name(text: &str) -> bool {
    matches!(
        text,
        "{ENUMS}" | "{SIGNALS}" | "{SEND}" | "{RECEIVE}" | "{SENDRECEIVE}"
    )
}

#[derive(Debug, Default)]
struct File {
    version: Option<String>,
    enums: HashMap<String, Vec<(i64, String)>>,
    signals: HashMap<String, SignalDef>,
    blocks: HashMap<Section, Vec<Block>>,
}

#[derive(Debug, Clone, PartialEq)]
struct SignalDef {
    name: String,
    byte_order: ByteOrder,
    is_signed: bool,
    is_float: bool,
    length: u32,
    enum_name: Option<String>,
    unit: Option<String>,
    factor: f64,
    offset: f64,
    minimum: Option<f64>,
    maximum: Option<f64>,
    comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Attrs {
    unit: Option<String>,
    factor: Option<f64>,
    offset: Option<f64>,
    minimum: Option<f64>,
    maximum: Option<f64>,
    enum_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct MuxDef {
    name: String,
    start: String,
    length: String,
    id: String,
    big_endian: bool,
    comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct VarDef {
    name: String,
    type_name: String,
    start: String,
    length: String,
    big_endian: bool,
    attrs: Attrs,
    comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Block {
    name: String,
    id: Option<String>,
    id_max: Option<String>,
    id_comment: Option<String>,
    type_name: Option<String>,
    len: Option<String>,
    cycle_time: Option<String>,
    mux: Option<MuxDef>,
    /// `Sig=名字 起始位`。
    sigs: Vec<(String, String)>,
    vars: Vec<VarDef>,
}

fn parse_enums(cursor: &mut Cursor<'_>, file: &mut File, warnings: &mut Vec<String>) {
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && is_section_name(item) {
            return;
        }
        if kind == Tok::Comment {
            cursor.next();
            continue;
        }
        if item == "Enum" {
            cursor.next();
            parse_enum(cursor, file, warnings);
        } else {
            let offset = cursor.offset();
            push_warning(
                warnings,
                format!(
                    "第 {} 行：{{ENUMS}} 段里不认识的条目 {item:?}，已跳过",
                    cursor.line(offset)
                ),
            );
            cursor.next();
        }
    }
}

fn parse_enum(cursor: &mut Cursor<'_>, file: &mut File, warnings: &mut Vec<String>) {
    let Some(name) = cursor.take_value(warnings, "Enum") else {
        return;
    };
    if !cursor.eat("(") {
        let offset = cursor.offset();
        push_warning(
            warnings,
            format!(
                "第 {} 行：枚举 {name} 缺少左括号，已跳过",
                cursor.line(offset)
            ),
        );
        return;
    }

    let mut values: Vec<(i64, String)> = Vec::new();
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && item == ")" {
            cursor.next();
            break;
        }
        if kind == Tok::Comment || (kind == Tok::Punct && item == ",") {
            cursor.next();
            continue;
        }
        cursor.next();
        if !cursor.eat("=") {
            let offset = cursor.offset();
            push_warning(
                warnings,
                format!(
                    "第 {} 行：枚举 {name} 的取值 {item:?} 后面缺少 =，已跳过",
                    cursor.line(offset)
                ),
            );
            continue;
        }
        let Some(value_token) = cursor.next() else {
            break;
        };
        match enum_key(item) {
            Some(key) => push_choice(&mut values, key, value_token.text.clone()),
            None => push_warning(
                warnings,
                format!("枚举 {name} 的取值 {item:?} 不是整数，已跳过"),
            ),
        }
    }
    cursor.take_comment();
    file.enums.insert(name, values);
}

fn parse_signal_defs(cursor: &mut Cursor<'_>, file: &mut File, warnings: &mut Vec<String>) {
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && is_section_name(item) {
            return;
        }
        if kind == Tok::Comment {
            cursor.next();
            continue;
        }
        if item == "Sig" {
            cursor.next();
            parse_signal_def(cursor, file, warnings);
        } else {
            let offset = cursor.offset();
            push_warning(
                warnings,
                format!(
                    "第 {} 行：{{SIGNALS}} 段里不认识的条目 {item:?}，已跳过",
                    cursor.line(offset)
                ),
            );
            cursor.next();
        }
    }
}

fn parse_signal_def(cursor: &mut Cursor<'_>, file: &mut File, warnings: &mut Vec<String>) {
    let Some(name) = cursor.take_value(warnings, "Sig") else {
        return;
    };
    let Some(type_name) = cursor.next().map(|token| token.text.clone()) else {
        return;
    };
    let length_token = cursor.take_number();
    if let Some((_, item)) = cursor.peek_text() {
        if item == "-h" || item == "-b" {
            cursor.next();
        }
    }
    let big_endian = cursor.eat("-m");
    let mut attrs = Attrs::default();
    parse_attrs(cursor, &mut attrs, warnings, &name);

    let Some(info) = resolve_type(&type_name, length_token.as_deref(), warnings, &name) else {
        return;
    };
    let comment = cursor.take_comment();

    let def = SignalDef {
        name: name.clone(),
        byte_order: if big_endian {
            ByteOrder::BigEndian
        } else {
            ByteOrder::LittleEndian
        },
        is_signed: info.is_signed,
        is_float: info.is_float,
        length: info.length,
        enum_name: attrs.enum_name.or(info.enum_name),
        unit: attrs.unit,
        factor: attrs.factor.unwrap_or(1.0),
        offset: attrs.offset.unwrap_or(0.0),
        minimum: attrs.minimum.or(info.minimum),
        maximum: attrs.maximum.or(info.maximum),
        comment,
    };
    file.signals.insert(name, def);
}

fn parse_attrs(cursor: &mut Cursor<'_>, attrs: &mut Attrs, warnings: &mut Vec<String>, what: &str) {
    loop {
        let Some((kind, item)) = cursor.peek_text() else {
            return;
        };
        if kind == Tok::Unit {
            if let Some(unit) = unit_value(item) {
                attrs.unit = Some(unit);
            }
            cursor.next();
            continue;
        }
        if kind != Tok::Punct {
            return;
        }
        match item {
            "/f:" | "/o:" | "/min:" | "/max:" => {
                cursor.next();
                let value = match cursor.peek_text() {
                    Some((Tok::Number | Tok::Hex, number)) => {
                        let value = num(number);
                        cursor.next();
                        value
                    }
                    _ => None,
                };
                match value {
                    Some(value) => match item {
                        "/f:" => attrs.factor = Some(value),
                        "/o:" => attrs.offset = Some(value),
                        "/min:" => attrs.minimum = Some(value),
                        _ => attrs.maximum = Some(value),
                    },
                    None => push_warning(
                        warnings,
                        format!("{what}：{item} 后面不是数值，已忽略"),
                    ),
                }
            }
            "/e:" => {
                cursor.next();
                if let Some(token) = cursor.next() {
                    attrs.enum_name = Some(token.text.clone());
                }
            }
            "/spn:" | "/p:" | "/d:" | "/ln:" => {
                cursor.next();
                cursor.next();
            }
            _ => return,
        }
    }
}

fn parse_blocks(
    cursor: &mut Cursor<'_>,
    section: Section,
    file: &mut File,
    warnings: &mut Vec<String>,
) {
    let blocks = file.blocks.entry(section).or_default();
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && is_section_name(item) {
            return;
        }
        if kind == Tok::Comment {
            cursor.next();
            continue;
        }
        if kind == Tok::Punct && item == "[" {
            cursor.next();
            if let Some(block) = parse_block(cursor, warnings) {
                blocks.push(block);
            }
        } else {
            let offset = cursor.offset();
            push_warning(
                warnings,
                format!(
                    "第 {} 行：报文段里不认识的条目 {item:?}，已跳过",
                    cursor.line(offset)
                ),
            );
            cursor.next();
        }
    }
}

fn parse_block(cursor: &mut Cursor<'_>, warnings: &mut Vec<String>) -> Option<Block> {
    let name = cursor.next()?.text.clone();
    if !cursor.eat("]") {
        let offset = cursor.offset();
        push_warning(
            warnings,
            format!(
                "第 {} 行：报文 {name} 的名字后面缺少 ]，按原样继续",
                cursor.line(offset)
            ),
        );
    }

    let mut block = Block {
        name,
        ..Block::default()
    };
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && (is_section_name(item) || item == "[") {
            break;
        }
        if kind == Tok::Comment {
            cursor.next();
            continue;
        }
        match item {
            "ID" => {
                cursor.next();
                parse_id_entry(cursor, &mut block, warnings);
            }
            "Len" => {
                cursor.next();
                block.len = cursor.take_value(warnings, "Len");
            }
            "CycleTime" => {
                cursor.next();
                block.cycle_time = cursor.take_value(warnings, "CycleTime");
                cursor.eat("-p");
            }
            "Type" => {
                cursor.next();
                block.type_name = cursor.take_value(warnings, "Type");
            }
            "Mux" => {
                cursor.next();
                block.mux = parse_mux_entry(cursor, warnings);
            }
            "Sig" => {
                cursor.next();
                if let Some(signal_name) = cursor.take_value(warnings, "Sig") {
                    match cursor.take_number() {
                        Some(start) => block.sigs.push((signal_name, start)),
                        None => push_warning(
                            warnings,
                            format!(
                                "报文 {}：信号 {signal_name} 的起始位不是数字，已跳过",
                                block.name
                            ),
                        ),
                    }
                }
            }
            "Var" => {
                cursor.next();
                if let Some(variable) = parse_var_entry(cursor, warnings) {
                    block.vars.push(variable);
                }
            }
            "Timeout" | "MinInterval" | "Color" => {
                cursor.next();
                cursor.eat("=");
                cursor.next();
            }
            _ => {
                let offset = cursor.offset();
                push_warning(
                    warnings,
                    format!(
                        "第 {} 行：报文 {} 里不认识的条目 {item:?}，已跳过",
                        cursor.line(offset),
                        block.name
                    ),
                );
                cursor.next();
            }
        }
    }
    Some(block)
}

fn parse_id_entry(cursor: &mut Cursor<'_>, block: &mut Block, warnings: &mut Vec<String>) {
    if !cursor.eat("=") {
        let offset = cursor.offset();
        push_warning(
            warnings,
            format!(
                "第 {} 行：报文 {} 的 ID 后面缺少 =，按原样继续",
                cursor.line(offset),
                block.name
            ),
        );
    }
    let Some(first) = cursor.take_hex() else {
        push_warning(
            warnings,
            format!(
                "报文 {}：ID 后面不是十六进制数，已跳过",
                block.name
            ),
        );
        return;
    };
    block.id = Some(first);
    if let Some(second) = cursor.take_hex() {
        block.id_max = Some(second);
    }
    block.id_comment = cursor.take_comment();
}

fn parse_mux_entry(cursor: &mut Cursor<'_>, warnings: &mut Vec<String>) -> Option<MuxDef> {
    let name = cursor.take_value(warnings, "Mux")?;
    let Some(start) = cursor.take_number() else {
        push_warning(
            warnings,
            format!("Mux {name}：起始位不是数字，已跳过"),
        );
        return None;
    };
    if !cursor.eat(",") {
        push_warning(warnings, format!("Mux {name}：起始位后面缺少逗号，已跳过"));
        return None;
    }
    let Some(length) = cursor.take_number() else {
        push_warning(warnings, format!("Mux {name}：位宽不是数字，已跳过"));
        return None;
    };
    let Some(id) = cursor.take_number() else {
        push_warning(warnings, format!("Mux {name}：复用值不是数字，已跳过"));
        return None;
    };
    let mut big_endian = false;
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && (item == "-t" || item == "-m") {
            if item == "-m" {
                big_endian = true;
            }
            cursor.next();
        } else {
            break;
        }
    }
    let comment = cursor.take_comment();
    Some(MuxDef {
        name,
        start,
        length,
        id,
        big_endian,
        comment,
    })
}

fn parse_var_entry(cursor: &mut Cursor<'_>, warnings: &mut Vec<String>) -> Option<VarDef> {
    let name = cursor.take_value(warnings, "Var")?;
    let type_name = cursor.next()?.text.clone();
    let Some(start) = cursor.take_number() else {
        push_warning(
            warnings,
            format!("变量 {name}：起始位不是数字，已跳过"),
        );
        return None;
    };
    if !cursor.eat(",") {
        push_warning(warnings, format!("变量 {name}：起始位后面缺少逗号，已跳过"));
        return None;
    }
    let Some(length) = cursor.take_number() else {
        push_warning(warnings, format!("变量 {name}：位宽不是数字，已跳过"));
        return None;
    };
    let mut big_endian = false;
    while let Some((kind, item)) = cursor.peek_text() {
        if kind == Tok::Punct && matches!(item, "-v" | "-m" | "-s" | "-h") {
            if item == "-m" {
                big_endian = true;
            }
            cursor.next();
        } else {
            break;
        }
    }
    let mut attrs = Attrs::default();
    parse_attrs(cursor, &mut attrs, warnings, &name);
    let comment = cursor.take_comment();
    Some(VarDef {
        name,
        type_name,
        start,
        length,
        big_endian,
        attrs,
        comment,
    })
}

// ---------------------------------------------------------------------------
// 组装
// ---------------------------------------------------------------------------

struct TypeInfo {
    is_signed: bool,
    is_float: bool,
    length: u32,
    enum_name: Option<String>,
    minimum: Option<f64>,
    maximum: Option<f64>,
}

fn resolve_type(
    type_name: &str,
    length_token: Option<&str>,
    warnings: &mut Vec<String>,
    what: &str,
) -> Option<TypeInfo> {
    let mut info = TypeInfo {
        is_signed: false,
        is_float: false,
        length: 0,
        enum_name: None,
        minimum: None,
        maximum: None,
    };
    let mut needs_length = true;
    match type_name {
        "signed" => info.is_signed = true,
        "unsigned" | "string" | "raw" => {}
        "float" => {
            info.is_float = true;
            info.length = 32;
            needs_length = false;
        }
        "double" => {
            info.is_float = true;
            info.length = 64;
            needs_length = false;
        }
        "bit" => {
            info.length = 1;
            info.minimum = Some(0.0);
            info.maximum = Some(1.0);
            needs_length = false;
        }
        "char" => {
            info.length = 8;
            needs_length = false;
        }
        _ => info.enum_name = Some(type_name.to_string()),
    }
    if needs_length {
        let Some(text) = length_token else {
            push_warning(
                warnings,
                format!("{what}：类型 {type_name} 需要位宽，缺少数字，已跳过"),
            );
            return None;
        };
        match bit_position(text) {
            Some(length) => info.length = length,
            None => {
                push_warning(
                    warnings,
                    format!("{what}：位宽 {text:?} 不是非负整数，已跳过"),
                );
                return None;
            }
        }
    }
    Some(info)
}

fn build_messages(file: &File, warnings: &mut Vec<String>) -> Vec<DbcMessage> {
    let mut messages: Vec<DbcMessage> = Vec::new();
    for section in [Section::Send, Section::Receive, Section::SendReceive] {
        let Some(blocks) = file.blocks.get(&section) else {
            continue;
        };
        let senders = senders_of(section);
        for (index, block) in blocks.iter().enumerate() {
            let Some(id_text) = block.id.as_deref() else {
                continue;
            };
            let Some(minimum) = parse_hex(id_text) else {
                push_warning(
                    warnings,
                    format!("报文 {}：ID {id_text:?} 不是十六进制数，已跳过", block.name),
                );
                continue;
            };
            let maximum = match block.id_max.as_deref() {
                None => minimum,
                Some(text) => match parse_hex_bound(text) {
                    Some(value) => value,
                    None => {
                        push_warning(
                            warnings,
                            format!(
                                "报文 {}：ID 上界 {text:?} 不是十六进制数，已跳过",
                                block.name
                            ),
                        );
                        continue;
                    }
                },
            };
            if maximum < minimum {
                push_warning(
                    warnings,
                    format!("报文 {}：ID 区间为空，已跳过", block.name),
                );
                continue;
            }
            if maximum - minimum + 1 > MAX_ID_RANGE {
                push_warning(
                    warnings,
                    format!(
                        "报文 {}：ID 区间超过 {MAX_ID_RANGE} 个，已跳过",
                        block.name
                    ),
                );
                continue;
            }

            let is_extended = is_extended(id_text, block.type_name.as_deref());
            let length = message_length(block, blocks, warnings);
            let cycle_time = cycle_time(block.cycle_time.as_deref(), &block.name, warnings);
            let signals = build_signals(block, index, blocks, file, warnings);

            for frame_id in minimum..=maximum {
                if !(0..=i64::from(u32::MAX)).contains(&frame_id) {
                    push_warning(
                        warnings,
                        format!("报文 {}：ID {frame_id} 超出 32 位范围，已跳过", block.name),
                    );
                    continue;
                }
                messages.push(DbcMessage {
                    name: block.name.clone(),
                    short_name: block.name.clone(),
                    frame_id: frame_id as u32,
                    is_extended,
                    is_fd: false,
                    length,
                    cycle_time,
                    senders: senders.clone(),
                    comment: block.id_comment.clone(),
                    signals: signals.clone(),
                    unused_bit_pattern: 0xff,
                });
            }
        }
    }
    messages
}

fn senders_of(section: Section) -> Vec<String> {
    match section {
        Section::Send => vec!["ECU".to_string()],
        Section::Receive => vec!["Peripherals".to_string()],
        Section::SendReceive => vec!["ECU".to_string(), "Peripherals".to_string()],
    }
}

fn is_extended(id_text: &str, type_name: Option<&str>) -> bool {
    if id_text.chars().count() == 9 {
        return true;
    }
    match type_name {
        Some(name) => matches!(
            name.to_ascii_lowercase().as_str(),
            "extended" | "fdextended"
        ),
        None => false,
    }
}

fn message_length(block: &Block, blocks: &[Block], warnings: &mut Vec<String>) -> usize {
    let mut length = 8;
    if let Some(text) = block.len.as_deref() {
        match bit_position(text) {
            Some(value) => length = value as usize,
            None => push_warning(
                warnings,
                format!("报文 {}：Len {text:?} 不是非负整数，按 8 处理", block.name),
            ),
        }
    }
    if block.mux.is_none() {
        return length;
    }
    // 复用报文的各个分片可能各写各的长度，报文要取最长的那个。
    for other in blocks {
        if other.name != block.name || other.id.is_some() {
            continue;
        }
        if let Some(text) = other.len.as_deref() {
            if let Some(value) = bit_position(text) {
                length = length.max(value as usize);
            }
        }
    }
    length
}

fn cycle_time(text: Option<&str>, name: &str, warnings: &mut Vec<String>) -> Option<i64> {
    let text = text?;
    match num(text) {
        Some(value) if value.fract() == 0.0 => Some(value as i64),
        Some(value) => {
            push_warning(
                warnings,
                format!(
                    "报文 {name}：CycleTime {text} 带小数，已截断成 {} 毫秒",
                    value as i64
                ),
            );
            Some(value as i64)
        }
        None => {
            push_warning(
                warnings,
                format!("报文 {name}：CycleTime {text:?} 不是数值，已忽略"),
            );
            None
        }
    }
}

fn build_signals(
    block: &Block,
    index: usize,
    blocks: &[Block],
    file: &File,
    warnings: &mut Vec<String>,
) -> Vec<DbcSignal> {
    let mut signals: Vec<DbcSignal> = Vec::new();
    if let Some(mux) = &block.mux {
        let byte_order = if mux.big_endian {
            ByteOrder::BigEndian
        } else {
            ByteOrder::LittleEndian
        };
        let (Some(start), Some(length), Some(selector_id)) = (
            bit_position(&mux.start),
            bit_position(&mux.length),
            mux_id(&mux.id),
        ) else {
            push_warning(
                warnings,
                format!(
                    "报文 {}：Mux {} 的起始位/位宽/复用值无法解析，已跳过复用器",
                    block.name, mux.name
                ),
            );
            return signals;
        };
        signals.push(DbcSignal {
            name: mux.name.clone(),
            short_name: mux.name.clone(),
            start: convert_start(start, byte_order),
            length,
            byte_order,
            is_signed: false,
            is_float: false,
            scale: 1.0,
            offset: 0.0,
            unit: None,
            minimum: None,
            maximum: None,
            comment: mux.comment.clone(),
            choices: Vec::new(),
            raw_initial: None,
            initial: None,
            is_multiplexer: true,
            multiplexer_ids: None,
            multiplexer_signal: None,
            receivers: Vec::new(),
        });

        signals.extend(inner_signals(
            block,
            file,
            Some(&mux.name),
            Some(selector_id),
            warnings,
        ));
        for (other_index, other) in blocks.iter().enumerate() {
            if other_index == index || other.name != block.name || other == block {
                continue;
            }
            let Some(other_mux) = &other.mux else {
                push_warning(
                    warnings,
                    format!(
                        "报文 {}：同名块 {} 没有 Mux 条目，已跳过",
                        block.name, other.name
                    ),
                );
                continue;
            };
            let Some(other_id) = mux_id(&other_mux.id) else {
                push_warning(
                    warnings,
                    format!(
                        "报文 {}：Mux {} 的复用值 {:?} 无法解析，已跳过",
                        block.name, other_mux.name, other_mux.id
                    ),
                );
                continue;
            };
            signals.extend(inner_signals(
                other,
                file,
                Some(&mux.name),
                Some(other_id),
                warnings,
            ));
        }
    } else {
        signals.extend(inner_signals(block, file, None, None, warnings));
    }
    signals.sort_by_key(DbcSignal::sequential_start_bit);
    signals
}

fn inner_signals(
    block: &Block,
    file: &File,
    multiplexer_signal: Option<&str>,
    multiplexer_ids: Option<i64>,
    warnings: &mut Vec<String>,
) -> Vec<DbcSignal> {
    let mut signals: Vec<DbcSignal> = Vec::new();
    for (name, start_text) in &block.sigs {
        let Some(def) = file.signals.get(name) else {
            push_warning(
                warnings,
                format!(
                    "报文 {}：信号 {name} 没有在 {{SIGNALS}} 里定义，已跳过",
                    block.name
                ),
            );
            continue;
        };
        let Some(start) = bit_position(start_text) else {
            push_warning(
                warnings,
                format!(
                    "报文 {}：信号 {name} 的起始位 {start_text:?} 不是非负整数，已跳过",
                    block.name
                ),
            );
            continue;
        };
        signals.push(DbcSignal {
            name: def.name.clone(),
            short_name: def.name.clone(),
            start: convert_start(start, def.byte_order),
            length: def.length,
            byte_order: def.byte_order,
            is_signed: def.is_signed,
            is_float: def.is_float,
            scale: def.factor,
            offset: def.offset,
            unit: def.unit.clone(),
            minimum: def.minimum,
            maximum: def.maximum,
            comment: def.comment.clone(),
            choices: choices_of(file, def.enum_name.as_deref(), &def.name, warnings),
            raw_initial: None,
            initial: None,
            is_multiplexer: false,
            multiplexer_ids: multiplexer_ids.map(|id| vec![id]),
            multiplexer_signal: multiplexer_signal.map(str::to_string),
            receivers: Vec::new(),
        });
    }

    for variable in &block.vars {
        let Some(info) = resolve_type(
            &variable.type_name,
            Some(&variable.length),
            warnings,
            &variable.name,
        ) else {
            continue;
        };
        let Some(start) = bit_position(&variable.start) else {
            push_warning(
                warnings,
                format!(
                    "报文 {}：变量 {} 的起始位 {:?} 不是非负整数，已跳过",
                    block.name, variable.name, variable.start
                ),
            );
            continue;
        };
        let byte_order = if variable.big_endian {
            ByteOrder::BigEndian
        } else {
            ByteOrder::LittleEndian
        };
        let enum_name = variable.attrs.enum_name.clone().or(info.enum_name);
        signals.push(DbcSignal {
            name: variable.name.clone(),
            short_name: variable.name.clone(),
            start: convert_start(start, byte_order),
            length: info.length,
            byte_order,
            is_signed: info.is_signed,
            is_float: info.is_float,
            scale: variable.attrs.factor.unwrap_or(1.0),
            offset: variable.attrs.offset.unwrap_or(0.0),
            unit: variable.attrs.unit.clone(),
            minimum: variable.attrs.minimum.or(info.minimum),
            maximum: variable.attrs.maximum.or(info.maximum),
            comment: variable.comment.clone(),
            choices: choices_of(file, enum_name.as_deref(), &variable.name, warnings),
            raw_initial: None,
            initial: None,
            is_multiplexer: false,
            multiplexer_ids: multiplexer_ids.map(|id| vec![id]),
            multiplexer_signal: multiplexer_signal.map(str::to_string),
            receivers: Vec::new(),
        });
    }
    signals
}

fn choices_of(
    file: &File,
    enum_name: Option<&str>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Vec<(i64, String)> {
    let Some(name) = enum_name else {
        return Vec::new();
    };
    match file.enums.get(name) {
        Some(values) => values.clone(),
        None => {
            push_warning(
                warnings,
                format!("{what}：枚举 {name} 没有定义，值表为空"),
            );
            Vec::new()
        }
    }
}

// ---------------------------------------------------------------------------
// 数值
// ---------------------------------------------------------------------------

fn push_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(message);
    }
}

fn push_choice(choices: &mut Vec<(i64, String)>, value: i64, text: String) {
    match choices.iter_mut().find(|(existing, _)| *existing == value) {
        Some(entry) => entry.1 = text,
        None => choices.push((value, text)),
    }
}

/// cantools 的 `num()`：先按整数，再按浮点。
fn num(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace('_', "");
    cleaned
        .parse::<i64>()
        .ok()
        .map(|value| value as f64)
        .or_else(|| cleaned.parse::<f64>().ok())
}

fn parse_int(text: &str) -> Option<i64> {
    text.trim().replace('_', "").parse::<i64>().ok()
}

/// 位号/位宽：非负且在 32 位以内。
fn bit_position(text: &str) -> Option<u32> {
    match parse_int(text) {
        Some(value) if (0..=i64::from(u32::MAX)).contains(&value) => Some(value as u32),
        _ => None,
    }
}

/// 十六进制记号，形如 `1FFh` 或 `-1FFh`。
fn parse_hex(text: &str) -> Option<i64> {
    let body = text.strip_suffix('h').or_else(|| text.strip_suffix('H'))?;
    let (negative, digits) = match body.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, body),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = i64::from_str_radix(digits, 16).ok()?;
    Some(if negative { -value } else { value })
}

/// `ID=100h-110h` 的上界：前导 `-` 只是区间分隔符，不是负号。
fn parse_hex_bound(text: &str) -> Option<i64> {
    parse_hex(text.strip_prefix('-').unwrap_or(text))
}

/// cantools 的 `_HexWord`：以 A-F 开头的十六进制单词。
fn is_hex_word(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    let Some(digits) = body.strip_suffix('h') else {
        return false;
    };
    let mut chars = digits.chars();
    match chars.next() {
        Some(first) if matches!(first, 'A'..='F') => {}
        _ => return false,
    }
    chars.all(|char| char.is_ascii_digit() || matches!(char, 'A'..='F'))
}

/// 复用值：带 `h` 后缀按十六进制，否则按十进制。
fn mux_id(text: &str) -> Option<i64> {
    if text.ends_with('h') || text.ends_with('H') {
        parse_hex(text)
    } else {
        parse_int(text)
    }
}

fn enum_key(text: &str) -> Option<i64> {
    match num(text) {
        Some(value) if value.fract() == 0.0 => Some(value as i64),
        _ => None,
    }
}

/// SYM 写的是线性位号，big endian 要换算成 DBC 的锯齿位号。
fn convert_start(start: u32, byte_order: ByteOrder) -> u32 {
    match byte_order {
        ByteOrder::LittleEndian => start,
        ByteOrder::BigEndian => 8 * (start / 8) + (7 - start % 8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASIC: &str = r#"FormatVersion=6.0 // fixture
Title="Fixture"

{ENUMS}
Enum=ModeEnum(0="Off", 1="On")

{SIGNALS}
Sig=SigA signed 8 /f:2 /o:3 /min:-5 /max:300 /u:"A" // sig comment
Sig=VarB unsigned 8
Sig=PlainWord unsigned 4

{SEND}
[FrameOut]
ID=123h // frame comment
Len=8
CycleTime=20
Sig=SigA 0
Sig=VarB 8
Var="VarC" ModeEnum 4, 20 -m /e:ModeEnum // var comment

{RECEIVE}
[FrameIn]
ID=200h-201h
Type=Extended
Sig=SigA 0

{SENDRECEIVE}
[FrameMux]
ID=300h
Len=8
Mux="MuxSel" 0,8 1h -t
Sig=SigA 8
[FrameMux]
Mux="MuxSel" 0,8 2h
Len=4
Var="VarD" unsigned 8,8
"#;

    fn message<'a>(dbc: &'a Dbc, name: &str) -> &'a DbcMessage {
        dbc.messages
            .iter()
            .find(|message| message.name == name)
            .unwrap_or_else(|| panic!("找不到报文 {name}"))
    }

    #[test]
    fn parses_messages_signals_and_enums() {
        let dbc = parse(BASIC).expect("应能解析");
        assert_eq!(dbc.version.as_deref(), Some("6.0"));
        assert!(dbc.nodes.is_empty());
        assert_eq!(dbc.messages.len(), 4, "FrameOut + 两个 FrameIn + FrameMux");

        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.frame_id, 0x123);
        assert!(!frame.is_extended);
        assert!(!frame.is_fd);
        assert_eq!(frame.length, 8);
        assert_eq!(frame.cycle_time, Some(20));
        assert_eq!(frame.senders, vec!["ECU"]);
        assert_eq!(frame.comment.as_deref(), Some("frame comment"));
        assert_eq!(frame.unused_bit_pattern, 0xff);

        let names: Vec<&str> = frame
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["SigA", "VarC", "VarB"], "按顺序位号排序");

        let sig_a = frame.signal("SigA").expect("SigA");
        assert_eq!((sig_a.start, sig_a.length), (0, 8));
        assert_eq!(sig_a.byte_order, ByteOrder::LittleEndian);
        assert!(sig_a.is_signed);
        assert!(!sig_a.is_float);
        assert_eq!((sig_a.scale, sig_a.offset), (2.0, 3.0));
        assert_eq!(sig_a.unit.as_deref(), Some("A"));
        assert_eq!((sig_a.minimum, sig_a.maximum), (Some(-5.0), Some(300.0)));
        assert_eq!(sig_a.comment.as_deref(), Some("sig comment"));
        assert!(sig_a.choices.is_empty());
        assert!(sig_a.receivers.is_empty());

        let var_c = frame.signal("VarC").expect("VarC");
        assert_eq!(var_c.start, 3, "big endian 的起始位 4 换算成 DBC 位号 3");
        assert_eq!(var_c.sequential_start_bit(), 4);
        assert_eq!(var_c.length, 20);
        assert_eq!(var_c.byte_order, ByteOrder::BigEndian);
        assert_eq!(
            var_c.choices,
            vec![(0, "Off".to_string()), (1, "On".to_string())]
        );
        assert_eq!(var_c.comment.as_deref(), Some("var comment"));

        let var_b = frame.signal("VarB").expect("VarB");
        assert_eq!((var_b.start, var_b.length), (8, 8));
        assert_eq!(var_b.scale, 1.0);
    }

    #[test]
    fn expands_id_ranges_and_section_senders() {
        let dbc = parse(BASIC).expect("应能解析");
        let received: Vec<&DbcMessage> = dbc
            .messages
            .iter()
            .filter(|message| message.name == "FrameIn")
            .collect();
        assert_eq!(received.len(), 2);
        assert_eq!(received[0].frame_id, 0x200);
        assert_eq!(received[1].frame_id, 0x201);
        assert!(received[0].is_extended, "Type=Extended");
        assert_eq!(received[0].senders, vec!["Peripherals"]);
        assert_eq!(received[0].length, 8, "没有 Len 时默认 8");
        assert_eq!(received[0].cycle_time, None);

        let muxed = message(&dbc, "FrameMux");
        assert_eq!(
            muxed.senders,
            vec!["ECU", "Peripherals"],
            "{{SENDRECEIVE}} 两个发送节点"
        );
    }

    #[test]
    fn builds_multiplexed_signals_from_same_named_blocks() {
        let dbc = parse(BASIC).expect("应能解析");
        let muxed = message(&dbc, "FrameMux");
        assert_eq!(muxed.length, 8, "取同名无 ID 块里的最大 Len");

        let selector = muxed.signal("MuxSel").expect("MuxSel");
        assert!(selector.is_multiplexer);
        assert_eq!((selector.start, selector.length), (0, 8));
        assert_eq!(selector.multiplexer_ids, None);

        let first = muxed.signal("SigA").expect("SigA");
        assert_eq!(first.multiplexer_ids, Some(vec![1]), "1h 是十六进制");
        assert_eq!(first.multiplexer_signal.as_deref(), Some("MuxSel"));

        let second = muxed.signal("VarD").expect("VarD");
        assert_eq!(second.multiplexer_ids, Some(vec![2]));
        assert_eq!(second.multiplexer_signal.as_deref(), Some("MuxSel"));
        assert_eq!((second.start, second.length), (8, 8));
    }

    #[test]
    fn rejects_other_versions() {
        assert!(parse("{SEND}\n").is_err());
        assert!(parse("FormatVersion=5.0 // x\n").is_err());
    }

    #[test]
    fn keeps_messages_when_entries_are_broken() {
        let dbc = parse(
            r#"FormatVersion=6.0 // x
{SIGNALS}
Sig=Good unsigned 8
{SEND}
[FrameOut]
ID=100h
Sig=Good 0
Sig=Missing 8
Var="Bad" unsigned x,8
[NoId]
Len=4
"#,
        )
        .expect("应能解析");

        assert_eq!(dbc.messages.len(), 1, "没有 ID 的块不会变成报文");
        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.signals.len(), 1);
        assert_eq!(frame.signals[0].name, "Good");
        // 畸形 Var 只丢自己，不会把后面的块一起吞掉。
        assert_eq!(dbc.warnings.len(), 3, "{:?}", dbc.warnings);
    }

    #[test]
    fn unknown_enum_only_warns() {
        let dbc = parse(
            r#"FormatVersion=6.0 // x
{SEND}
[FrameOut]
ID=100h
Var="VarA" UnknownEnum 0,8
"#,
        )
        .expect("应能解析");

        let frame = message(&dbc, "FrameOut");
        let signal = frame.signal("VarA").expect("VarA");
        assert!(signal.choices.is_empty());
        assert_eq!(dbc.warnings.len(), 1);
    }

    #[test]
    fn fixed_width_types_ignore_the_length_token() {
        let dbc = parse(
            r#"FormatVersion=6.0 // x
{SEND}
[FrameOut]
ID=100h
Var="FloatA" float 0,0
Var="BitA" bit 8,1
Var="CharA" char 16,1
"#,
        )
        .expect("应能解析");

        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.signal("FloatA").expect("FloatA").length, 32);
        assert!(frame.signal("FloatA").expect("FloatA").is_float);
        let bit = frame.signal("BitA").expect("BitA");
        assert_eq!(bit.length, 1);
        assert_eq!((bit.minimum, bit.maximum), (Some(0.0), Some(1.0)));
        assert_eq!(frame.signal("CharA").expect("CharA").length, 8);
    }

    #[test]
    fn tokenizer_handles_quotes_comments_and_hex() {
        let tokens = tokenize(
            "Sig=\"a b\" 12h 3.5 // note\n/u:\"km/h\" -m\n",
            &line_starts(""),
            &mut Vec::new(),
        );
        let kinds: Vec<(Tok, &str)> = tokens
            .iter()
            .map(|token| (token.kind, token.text.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (Tok::Word, "Sig"),
                (Tok::Punct, "="),
                (Tok::Str, "a b"),
                (Tok::Hex, "12h"),
                (Tok::Number, "3.5"),
                (Tok::Comment, "// note"),
                (Tok::Unit, "/u:\"km/h\""),
                (Tok::Punct, "-m"),
            ]
        );
    }
}
