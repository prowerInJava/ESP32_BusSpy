//! 旧版 `can_lin_fr_cls` 生成的 E2E 类文件导入 —— 只读类体里的字面量，不执行代码。

use std::collections::HashMap;
use std::path::Path;

use crate::e2e::{E2EConfig, E2EGroup, E2ESignal};

/// 读一个生成类文件，返回 `{报文名: E2EConfig}`。
pub fn load_e2e_class_file(path: &Path) -> Result<HashMap<String, E2EConfig>, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
    let text = String::from_utf8(bytes)
        .map_err(|error| format!("{} 不是 UTF-8 文本: {error}", path.display()))?;
    parse_e2e_class_source(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// 解析生成类文件的源码。
pub fn parse_e2e_class_source(source: &str) -> Result<HashMap<String, E2EConfig>, String> {
    let mut parser = Parser {
        tokens: tokenize(source)?,
        pos: 0,
    };
    let mut module = Vec::new();
    while parser.pos < parser.tokens.len() {
        module.extend(parser.statements()?);
    }
    let mut out = HashMap::new();
    for statement in module {
        let Stmt::Class { body, .. } = statement else {
            continue;
        };
        let attrs = collect_attrs(&body);
        let nested = collect_nested(&body);
        let Some(Lit::Str(msg_name)) = attrs.get("msg_name").cloned() else {
            continue;
        };
        let groups = build_groups(&attrs, &nested);
        if !groups.is_empty() {
            out.insert(msg_name.clone(), E2EConfig::new(msg_name, groups));
        }
    }
    Ok(out)
}

// ---------- 字面量 ----------

#[derive(Debug, Clone, PartialEq)]
enum Lit {
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Lit>),
    Tuple(Vec<Lit>),
    Dict(Vec<(Lit, Lit)>),
    None,
    True,
    False,
    /// `ast.literal_eval` 求不出来的表达式。
    Other,
}

fn dict_get<'a>(entries: &'a [(Lit, Lit)], key: &str) -> Option<&'a Lit> {
    entries
        .iter()
        .find(|(name, _)| matches!(name, Lit::Str(text) if text == key))
        .map(|(_, value)| value)
}

/// `isinstance(value, int)`；Python 里 bool 也算 int。
fn as_py_int(lit: &Lit) -> Option<i64> {
    match lit {
        Lit::Int(value) => Some(*value),
        Lit::True => Some(1),
        Lit::False => Some(0),
        _ => None,
    }
}

/// `int(value)`；求不出来就当没有，Python 版这里会直接抛异常。
fn to_int(lit: &Lit) -> Option<i64> {
    match lit {
        Lit::Float(value) => Some(*value as i64),
        Lit::Str(text) => text.trim().parse::<i64>().ok(),
        other => as_py_int(other),
    }
}

fn to_text(lit: &Lit) -> String {
    match lit {
        Lit::Str(text) => text.clone(),
        Lit::Int(value) => value.to_string(),
        Lit::Float(value) => format!("{value}"),
        Lit::None => "None".to_string(),
        Lit::True => "True".to_string(),
        Lit::False => "False".to_string(),
        _ => String::new(),
    }
}

/// `int(text, 0)`：认 0x / 0b / 0o 前缀。
fn parse_int_auto(text: &str) -> Option<i64> {
    let cleaned = text.trim().replace('_', "");
    for (prefix, radix) in [
        ("0x", 16u32),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            return i64::from_str_radix(rest, radix).ok();
        }
    }
    cleaned.parse::<i64>().ok()
}

/// `int(raw.get(key, default) or default)`：0 / 空 / 求不出来都退回默认值。
fn int_or(entries: &[(Lit, Lit)], key: &str, default: i64) -> i64 {
    match dict_get(entries, key) {
        None => default,
        Some(lit) => match to_int(lit) {
            Some(0) | None => default,
            Some(value) => value,
        },
    }
}

/// 属性存在就以它的值为准，不存在才看备选键 —— 与 Python 版 `attrs.get(k, attrs.get(alt))` 的求值顺序一致。
fn pick_int(attrs: &HashMap<String, Lit>, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(lit) = attrs.get(*key) {
            return as_py_int(lit);
        }
    }
    None
}

// ---------- E2E 组 ----------

fn collect_attrs(body: &[Stmt]) -> HashMap<String, Lit> {
    let mut attrs = HashMap::new();
    for statement in body {
        if let Stmt::Assign { name, value } = statement {
            attrs.insert(name.clone(), value.clone());
        }
    }
    attrs
}

fn collect_nested(body: &[Stmt]) -> HashMap<String, HashMap<String, Lit>> {
    let mut nested = HashMap::new();
    for statement in body {
        if let Stmt::Class { name, body } = statement {
            nested.insert(name.clone(), collect_attrs(body));
        }
    }
    nested
}

fn build_groups(
    attrs: &HashMap<String, Lit>,
    nested: &HashMap<String, HashMap<String, Lit>>,
) -> Vec<E2EGroup> {
    let Some(Lit::Dict(groups)) = attrs.get("sig_group_dict") else {
        return Vec::new();
    };
    let dataids = match attrs.get("sig_group_dataid_dict") {
        Some(Lit::Dict(entries)) => Some(entries.as_slice()),
        _ => None,
    };
    let profiles = match attrs.get("e2e_profile_dict") {
        Some(Lit::Dict(entries)) => Some(entries.as_slice()),
        _ => None,
    };
    let standard = match attrs.get("e2e_config_dict") {
        Some(Lit::Dict(entries)) => Some(entries.as_slice()),
        _ => None,
    };

    let mut out = Vec::new();
    for (key, members) in groups {
        let (Lit::Str(group_name), Lit::List(members)) = (key, members) else {
            continue;
        };
        let Some(profile_lit) = profiles.and_then(|entries| dict_get(entries, group_name)) else {
            continue;
        };

        let mut signals = Vec::new();
        for member in members {
            let Lit::Str(signal_name) = member else {
                continue;
            };
            let Some(child) = nested.get(signal_name) else {
                continue;
            };
            let Some(start) = pick_int(child, &["startbit", "sig_start_bit"]) else {
                continue;
            };
            let Some(length) = pick_int(child, &["length", "sig_length"]) else {
                continue;
            };
            if start < 0 || length < 0 {
                continue;
            }
            let order = match child.get("sig_byteorder") {
                Some(lit) => to_text(lit),
                None => "Intel".to_string(),
            };
            let mut signal =
                E2ESignal::new(signal_name.clone(), start as usize, length as usize, order);
            signal.is_counter = signal_name.ends_with("Cntr");
            signals.push(signal);
        }
        if signals.is_empty() {
            continue;
        }
        let crc = signals
            .iter()
            .find(|signal| signal.name.ends_with("Chks"))
            .cloned();
        let counter = signals
            .iter()
            .find(|signal| signal.name.ends_with("Cntr"))
            .cloned();
        let (Some(crc), Some(counter)) = (crc, counter) else {
            continue;
        };

        let data_id = match dataids.and_then(|entries| dict_get(entries, group_name)) {
            None => 0,
            Some(lit) => match to_int(lit) {
                Some(0) | None => 0,
                Some(value) => value,
            },
        };
        let mut group = E2EGroup::new(
            group_name.clone(),
            &to_text(profile_lit),
            u32::try_from(data_id).unwrap_or(0),
        );
        group.signals = signals;
        group.crc_signal = Some(crc);
        group.counter_signal = Some(counter);

        if let Some(Lit::Dict(raw)) = standard.and_then(|entries| dict_get(entries, group_name)) {
            group.byte_offset = usize::try_from(int_or(raw, "ByteOffset", 0)).unwrap_or(0);
            group.data_length_bits = usize::try_from(int_or(raw, "DataLengthBits", 0)).unwrap_or(0);
            group.crc_offset_bits = usize::try_from(int_or(raw, "CRCOffsetBits", 0)).unwrap_or(0);
            group.counter_offset_bits =
                usize::try_from(int_or(raw, "CounterOffsetBits", 8)).unwrap_or(8);
            let mode = match dict_get(raw, "DataIDMode") {
                None | Some(Lit::None) => -1,
                Some(lit) => to_int(lit).unwrap_or(-1),
            };
            group.set_data_id_mode(i32::try_from(mode).unwrap_or(-1));

            let values: Vec<u8> = match dict_get(raw, "DataIDList") {
                Some(Lit::List(items)) | Some(Lit::Tuple(items)) => items
                    .iter()
                    .filter_map(to_int)
                    .map(|value| (value & 0xFF) as u8)
                    .collect(),
                Some(Lit::Str(text)) => text
                    .replace(';', ",")
                    .split(',')
                    .filter(|part| !part.trim().is_empty())
                    .filter_map(parse_int_auto)
                    .map(|value| (value & 0xFF) as u8)
                    .collect(),
                _ => Vec::new(),
            };
            if values.len() == 16 {
                group.data_id_list.copy_from_slice(&values);
            }
        }
        out.push(group);
    }
    out
}

// ---------- 词法 ----------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Number(String),
    Str(String),
    Op(String),
    Newline,
    Indent,
    Dedent,
}

const TWO_CHAR_OPS: [&str; 18] = [
    "==", "!=", "<=", ">=", "**", "//", "->", ":=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    "<<", ">>",
];

fn tokenize(source: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = source
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .collect();
    let mut tokens = Vec::new();
    let mut indents = vec![0usize];
    let mut depth = 0usize;
    let mut at_line_start = true;
    let mut index = 0usize;

    while index < chars.len() {
        if at_line_start && depth == 0 {
            let mut width = 0usize;
            while index < chars.len() {
                match chars[index] {
                    ' ' => {
                        width += 1;
                        index += 1;
                    }
                    '\t' => {
                        width = (width / 8 + 1) * 8;
                        index += 1;
                    }
                    _ => break,
                }
            }
            match chars.get(index) {
                None => break,
                Some('\n') => {
                    index += 1;
                    continue;
                }
                Some('#') => {
                    while index < chars.len() && chars[index] != '\n' {
                        index += 1;
                    }
                    continue;
                }
                _ => {}
            }
            let current = *indents.last().unwrap_or(&0);
            if width > current {
                indents.push(width);
                tokens.push(Tok::Indent);
            } else {
                while width < *indents.last().unwrap_or(&0) {
                    indents.pop();
                    tokens.push(Tok::Dedent);
                }
            }
            at_line_start = false;
            continue;
        }

        let c = chars[index];
        match c {
            ' ' | '\t' => index += 1,
            '\\' if chars.get(index + 1) == Some(&'\n') => index += 2,
            '#' => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
            }
            '\n' => {
                index += 1;
                if depth == 0 {
                    tokens.push(Tok::Newline);
                    at_line_start = true;
                }
            }
            '\'' | '"' => {
                let (text, next) = read_string(&chars, index, false)?;
                tokens.push(Tok::Str(text));
                index = next;
            }
            _ if c.is_ascii_digit()
                || (c == '.'
                    && chars
                        .get(index + 1)
                        .is_some_and(|next| next.is_ascii_digit())) =>
            {
                let start = index;
                while index < chars.len() {
                    let c = chars[index];
                    if c.is_alphanumeric() || c == '_' || c == '.' {
                        index += 1;
                    } else if (c == '+' || c == '-')
                        && index > start
                        && matches!(chars[index - 1], 'e' | 'E')
                    {
                        index += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Tok::Number(chars[start..index].iter().collect()));
            }
            _ if c.is_alphabetic() || c == '_' => {
                let start = index;
                while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '_')
                {
                    index += 1;
                }
                let word: String = chars[start..index].iter().collect();
                let prefix = word.to_ascii_lowercase();
                let quoted = matches!(chars.get(index), Some('\'') | Some('"'));
                if quoted
                    && matches!(
                        prefix.as_str(),
                        "r" | "b" | "u" | "f" | "rb" | "br" | "fr" | "rf"
                    )
                {
                    let (text, next) = read_string(&chars, index, prefix.contains('r'))?;
                    tokens.push(Tok::Str(text));
                    index = next;
                } else {
                    tokens.push(Tok::Name(word));
                }
            }
            _ => {
                let two: String = chars[index..(index + 2).min(chars.len())].iter().collect();
                let op = if TWO_CHAR_OPS.contains(&two.as_str()) {
                    index += 2;
                    two
                } else {
                    index += 1;
                    c.to_string()
                };
                match op.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth = depth.saturating_sub(1),
                    _ => {}
                }
                tokens.push(Tok::Op(op));
            }
        }
    }

    while indents.len() > 1 {
        indents.pop();
        tokens.push(Tok::Dedent);
    }
    if !matches!(tokens.last(), Some(Tok::Newline) | None) {
        tokens.push(Tok::Newline);
    }
    Ok(tokens)
}

fn read_string(chars: &[char], start: usize, raw: bool) -> Result<(String, usize), String> {
    let quote = chars[start];
    let triple = chars.get(start + 1) == Some(&quote) && chars.get(start + 2) == Some(&quote);
    let mut index = if triple { start + 3 } else { start + 1 };
    let mut text = String::new();
    loop {
        let Some(&c) = chars.get(index) else {
            return Err("字符串没有结束引号".to_string());
        };
        if c == quote {
            if !triple {
                return Ok((text, index + 1));
            }
            if chars.get(index + 1) == Some(&quote) && chars.get(index + 2) == Some(&quote) {
                return Ok((text, index + 3));
            }
            text.push(c);
            index += 1;
            continue;
        }
        if c == '\\' {
            if raw {
                text.push('\\');
                if let Some(&next) = chars.get(index + 1) {
                    text.push(next);
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
            index += 1;
            let Some(&escape) = chars.get(index) else {
                return Err("字符串没有结束引号".to_string());
            };
            match escape {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                'r' => text.push('\r'),
                '0' => text.push('\0'),
                '\\' => text.push('\\'),
                '\'' => text.push('\''),
                '"' => text.push('"'),
                '\n' => {}
                'x' => text.push(read_escape(chars, &mut index, 2)),
                'u' => text.push(read_escape(chars, &mut index, 4)),
                other => {
                    text.push('\\');
                    text.push(other);
                }
            }
            index += 1;
            continue;
        }
        text.push(c);
        index += 1;
    }
}

fn read_escape(chars: &[char], index: &mut usize, digits: usize) -> char {
    let start = (*index + 1).min(chars.len());
    let end = (start + digits).min(chars.len());
    let text: String = chars[start..end].iter().collect();
    *index = start + text.chars().count().saturating_sub(1);
    u32::from_str_radix(&text, 16)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or('\u{fffd}')
}

// ---------- 语句 ----------

#[derive(Debug, Clone)]
enum Stmt {
    Class { name: String, body: Vec<Stmt> },
    Assign { name: String, value: Lit },
}

const COMPOUND: [&str; 14] = [
    "def", "if", "elif", "else", "for", "while", "with", "try", "except", "finally", "async",
    "match", "case", "lambda",
];

struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn statements(&mut self) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        loop {
            match self.tokens.get(self.pos) {
                None => break,
                Some(Tok::Newline) => self.pos += 1,
                Some(Tok::Dedent) => {
                    self.pos += 1;
                    break;
                }
                Some(Tok::Indent) => {
                    self.pos += 1;
                    out.extend(self.statements()?);
                }
                Some(Tok::Name(name)) if name == "class" => {
                    self.pos += 1;
                    let Some(Tok::Name(class_name)) = self.tokens.get(self.pos).cloned() else {
                        return Err("class 后面没有类名".to_string());
                    };
                    self.pos += 1;
                    self.skip_header()?;
                    let body = self.block()?;
                    out.push(Stmt::Class {
                        name: class_name,
                        body,
                    });
                }
                Some(Tok::Name(name))
                    if COMPOUND.contains(&name.as_str())
                        && !matches!(self.tokens.get(self.pos + 1), Some(Tok::Op(op)) if op == "=") =>
                {
                    self.pos += 1;
                    self.skip_header()?;
                    self.skip_block();
                }
                Some(Tok::Op(op)) if op == "@" => {
                    self.pos += 1;
                    self.take_line();
                }
                _ => {
                    let line = self.take_line();
                    if let Some(statement) = assign_from(&line) {
                        out.push(statement);
                    }
                }
            }
        }
        Ok(out)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        while matches!(self.tokens.get(self.pos), Some(Tok::Newline)) {
            self.pos += 1;
        }
        if matches!(self.tokens.get(self.pos), Some(Tok::Indent)) {
            self.pos += 1;
            return self.statements();
        }
        Ok(Vec::new())
    }

    /// 跳到复合语句头部末尾的冒号。
    fn skip_header(&mut self) -> Result<(), String> {
        let mut depth = 0usize;
        loop {
            match self.tokens.get(self.pos) {
                None => return Err("复合语句缺少冒号".to_string()),
                Some(Tok::Newline) if depth == 0 => {
                    return Err("复合语句缺少冒号".to_string());
                }
                Some(Tok::Op(op)) => {
                    match op.as_str() {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => depth = depth.saturating_sub(1),
                        ":" if depth == 0 => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => {}
                    }
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
    }

    /// 整块跳过（函数体、分支体）：不解析内容，语法再怪也不会连累整份文件。
    fn skip_block(&mut self) {
        while matches!(self.tokens.get(self.pos), Some(Tok::Newline)) {
            self.pos += 1;
        }
        if !matches!(self.tokens.get(self.pos), Some(Tok::Indent)) {
            return;
        }
        self.pos += 1;
        let mut level = 1usize;
        while let Some(token) = self.tokens.get(self.pos) {
            match token {
                Tok::Indent => level += 1,
                Tok::Dedent => {
                    level -= 1;
                    self.pos += 1;
                    if level == 0 {
                        return;
                    }
                    continue;
                }
                _ => {}
            }
            self.pos += 1;
        }
    }

    fn take_line(&mut self) -> Vec<Tok> {
        let start = self.pos;
        while let Some(token) = self.tokens.get(self.pos) {
            match token {
                Tok::Newline | Tok::Dedent | Tok::Indent => break,
                _ => self.pos += 1,
            }
        }
        self.tokens[start..self.pos].to_vec()
    }
}

/// `name = <字面量>`，且整条语句只有一个赋值目标 —— 与 `_class_attrs` 一致。
fn assign_from(line: &[Tok]) -> Option<Stmt> {
    if line.len() < 3 {
        return None;
    }
    let Tok::Name(name) = &line[0] else {
        return None;
    };
    if !matches!(&line[1], Tok::Op(op) if op == "=") {
        return None;
    }
    if line[2..]
        .iter()
        .any(|token| matches!(token, Tok::Op(op) if op == "="))
    {
        return None;
    }
    let mut parser = LitParser {
        tokens: &line[2..],
        pos: 0,
    };
    let value = parser.parse();
    Some(Stmt::Assign {
        name: name.clone(),
        value,
    })
}

struct LitParser<'a> {
    tokens: &'a [Tok],
    pos: usize,
}

impl LitParser<'_> {
    fn parse(&mut self) -> Lit {
        let value = self.value();
        if self.pos != self.tokens.len() {
            return Lit::Other;
        }
        value
    }

    fn value(&mut self) -> Lit {
        match self.tokens.get(self.pos) {
            None => Lit::Other,
            Some(Tok::Str(text)) => {
                self.pos += 1;
                Lit::Str(text.clone())
            }
            Some(Tok::Number(text)) => {
                self.pos += 1;
                parse_number(text)
            }
            Some(Tok::Name(name)) => {
                self.pos += 1;
                match name.as_str() {
                    "None" => Lit::None,
                    "True" => Lit::True,
                    "False" => Lit::False,
                    _ => Lit::Other,
                }
            }
            Some(Tok::Op(op)) => match op.as_str() {
                "-" | "+" => {
                    self.pos += 1;
                    match (op.as_str(), self.value()) {
                        ("-", Lit::Int(value)) => Lit::Int(-value),
                        ("-", Lit::Float(value)) => Lit::Float(-value),
                        ("+", Lit::Int(value)) => Lit::Int(value),
                        ("+", Lit::Float(value)) => Lit::Float(value),
                        _ => Lit::Other,
                    }
                }
                "[" => {
                    self.pos += 1;
                    let (items, _) = self.items("]");
                    Lit::List(items)
                }
                "(" => {
                    self.pos += 1;
                    let (items, trailing) = self.items(")");
                    if items.len() == 1 && !trailing {
                        items.into_iter().next().unwrap_or(Lit::Other)
                    } else {
                        Lit::Tuple(items)
                    }
                }
                "{" => {
                    self.pos += 1;
                    self.dict()
                }
                _ => Lit::Other,
            },
            _ => Lit::Other,
        }
    }

    fn items(&mut self, close: &str) -> (Vec<Lit>, bool) {
        let mut out = Vec::new();
        let mut trailing = false;
        loop {
            match self.tokens.get(self.pos) {
                None => return (out, trailing),
                Some(Tok::Op(op)) if op == close => {
                    self.pos += 1;
                    return (out, trailing);
                }
                _ => {}
            }
            out.push(self.value());
            match self.tokens.get(self.pos) {
                Some(Tok::Op(op)) if op == "," => {
                    self.pos += 1;
                    trailing = true;
                }
                Some(Tok::Op(op)) if op == close => {
                    self.pos += 1;
                    return (out, trailing);
                }
                _ => return (out, trailing),
            }
        }
    }

    fn dict(&mut self) -> Lit {
        let mut out = Vec::new();
        loop {
            match self.tokens.get(self.pos) {
                None => return Lit::Dict(out),
                Some(Tok::Op(op)) if op == "}" => {
                    self.pos += 1;
                    return Lit::Dict(out);
                }
                _ => {}
            }
            let key = self.value();
            if !matches!(self.tokens.get(self.pos), Some(Tok::Op(op)) if op == ":") {
                return Lit::Other;
            }
            self.pos += 1;
            let value = self.value();
            out.push((key, value));
            match self.tokens.get(self.pos) {
                Some(Tok::Op(op)) if op == "," => self.pos += 1,
                Some(Tok::Op(op)) if op == "}" => {
                    self.pos += 1;
                    return Lit::Dict(out);
                }
                _ => return Lit::Other,
            }
        }
    }
}

fn parse_number(text: &str) -> Lit {
    let cleaned = text.replace('_', "");
    for (prefix, radix) in [
        ("0x", 16u32),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            return i64::from_str_radix(rest, radix)
                .map(Lit::Int)
                .unwrap_or(Lit::Other);
        }
    }
    if let Ok(value) = cleaned.parse::<i64>() {
        return Lit::Int(value);
    }
    cleaned.parse::<f64>().map(Lit::Float).unwrap_or(Lit::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"# -*- coding: utf-8 -*-
"""Legacy E2E class file (test fixture)."""

import os


class FrameOut:
    msg_name = 'FrameOut'
    # id=0x123 chn=0 len=8
    sig_group_dict = {'GroupA': ['isGuardChks_0_Chks', 'isGuardCntr_0_Cntr', 'isGuardValue_0'],
                      'NoProfile': ['isGuardValue_0']}
    sig_group_dataid_dict = {'GroupA': 4660}
    e2e_profile_dict = {'GroupA': 'PROFILE_1'}
    e2e_config_dict = {'GroupA': {'ByteOffset': 0, 'DataLengthBits': 64, 'CRCOffsetBits': 0,
                                 'CounterOffsetBits': 8, 'DataIDMode': 2,
                                 'DataIDList': [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]}}

    class isGuardChks_0_Chks:
        startbit = 8
        length = 8
        sig_byteorder = 'Motorola'

    class isGuardCntr_0_Cntr:
        startbit = 0
        length = 4
        sig_byteorder = 'Motorola'

    class isGuardValue_0:
        sig_start_bit = 12
        sig_length = 3
        sig_byteorder = 'Motorola'

    def helper(self):
        return {"x": [1, 2]}


class FrameLegacy:
    msg_name = 'FrameLegacy'
    sig_group_dict = {'GroupG': ['isGuardChks_0_Chks', 'isGuardCntr_0_Cntr']}
    e2e_profile_dict = {'GroupG': 'PROFILE_G'}

    class isGuardChks_0_Chks:
        startbit = 0
        length = 8

    class isGuardCntr_0_Cntr:
        startbit = 8
        length = 4
"#;

    #[test]
    fn parses_standard_profile_group() {
        let configs = parse_e2e_class_source(SOURCE).expect("应能解析");
        assert_eq!(configs.len(), 2);

        let config = configs.get("FrameOut").expect("FrameOut");
        assert_eq!(config.groups.len(), 1, "没有 profile 的组要跳过");
        let group = &config.groups[0];
        assert_eq!(group.name, "GroupA");
        assert_eq!(group.profile, "1");
        assert_eq!(group.data_id, 4660);
        assert_eq!(group.data_length_bits, 64);
        assert_eq!(group.counter_offset_bits, 8);
        assert_eq!(group.data_id_mode, 2);
        assert_eq!(group.data_id_list[15], 15);

        let names: Vec<&str> = group.signals.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["isGuardChks_0_Chks", "isGuardCntr_0_Cntr", "isGuardValue_0"]
        );
        assert!(group.signals[1].is_counter);
        assert!(!group.signals[0].is_counter);
        assert_eq!(
            group.crc_signal.as_ref().map(|signal| signal.name.as_str()),
            Some("isGuardChks_0_Chks")
        );
        assert_eq!(
            group
                .counter_signal
                .as_ref()
                .map(|signal| signal.name.as_str()),
            Some("isGuardCntr_0_Cntr")
        );
        assert_eq!(group.signals[2].start_bit, 12);
        assert_eq!(group.signals[2].length, 3);
        assert_eq!(group.signals[0].byte_order, "Motorola");
    }

    #[test]
    fn legacy_group_defaults_and_protects_a_frame() {
        let configs = parse_e2e_class_source(SOURCE).expect("应能解析");
        let mut config = configs.get("FrameLegacy").expect("FrameLegacy").clone();
        let group = &config.groups[0];
        assert_eq!(group.profile, "G");
        assert_eq!(group.data_id, 0);
        assert_eq!(group.data_length_bits, 0);
        assert_eq!(group.signals[0].byte_order, "Intel");

        let protected = config.apply(&[0u8; 8]);
        assert!(config.check(&protected)[0].1, "保护后的帧应通过自检");
    }

    #[test]
    fn signal_without_crc_or_counter_is_dropped() {
        let source = r#"
class Broken:
    msg_name = 'Broken'
    sig_group_dict = {'GroupA': ['isGuardValue_0']}
    e2e_profile_dict = {'GroupA': 'PROFILE_G'}

    class isGuardValue_0:
        startbit = 0
        length = 8
"#;
        let configs = parse_e2e_class_source(source).expect("应能解析");
        assert!(configs.is_empty());
    }

    #[test]
    fn rejects_unterminated_string() {
        assert!(parse_e2e_class_source("x = 'abc").is_err());
    }
}
