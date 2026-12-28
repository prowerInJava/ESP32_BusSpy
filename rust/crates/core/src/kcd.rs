//! KCD（Kayak CAN Definition）解析：节点、报文、信号、复用与值表，产出与 DBC 等价的模型。
//!
//! 与 cantools 45.2.0 的 `kcd` 加载器逐条对齐：
//!
//! * 报文：`id`（`int(x, 0)`，支持 0x/0b/0o）、`format="extended"`、`interval`（毫秒周期）、
//!   `length`（缺省或 `auto` 时按信号最高位换算）、`Notes` 注释、`Producer/NodeRef` 发送节点；
//! * 信号：`offset`（big endian 先换算成 DBC 位号）、`length`（缺省 1）、`endianess`、
//!   `Value` 的 `type`/`slope`/`intercept`/`unit`/`min`/`max`、`LabelSet/Label` 值表、
//!   `Consumer/NodeRef` 接收节点；
//! * 复用：`Multiplex` 自身是复用器信号，`MuxGroup count=` 里的信号挂在该复用器下；
//! * 信号按顺序位号稳定排序，未使用位填 0xFF，节点表取根下的 `Node`。
//!
//! 有意的偏差：cantools 遇到悬空 NodeRef、缺属性或非法数值会让整份文件失败，这里记一条
//! warning 后只跳过对应的报文/信号；元素按本地名匹配，不强制 KCD 命名空间；KCD 没有
//! CAN-FD 与初值概念，`is_fd` 恒为 false、`initial` 恒为 None。

use std::collections::HashMap;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::dbc::{ByteOrder, Dbc, DbcMessage, DbcSignal};

const MAX_WARNINGS: usize = 100;

/// 读文件并解析。KCD 按 cantools 的默认编码 utf-8 解码，非法字节替换成 U+FFFD。
pub fn load(path: &Path) -> Result<Dbc, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("读取 {} 失败: {error}", path.display()))?;
    parse(&String::from_utf8_lossy(&bytes))
}

/// 解析 KCD 文本。
pub fn parse(text: &str) -> Result<Dbc, String> {
    let mut warnings: Vec<String> = Vec::new();
    let document = build(text, &mut warnings)?;
    let Some(root) = document.children.first() else {
        return Err("KCD 解析失败：文件里没有根元素".to_string());
    };
    if root.name != "NetworkDefinition" {
        return Err(format!(
            "不是 KCD 文件：根元素是 {}，应为 NetworkDefinition",
            root.name
        ));
    }

    let version = root
        .child("Document")
        .and_then(|document| document.attr("version"))
        .map(str::to_string);

    let mut nodes: Vec<String> = Vec::new();
    let mut node_by_id: HashMap<String, String> = HashMap::new();
    for node in root.children_named("Node") {
        let Some(name) = node.attr("name") else {
            push_warning(&mut warnings, "Node 缺少 name 属性，已跳过".to_string());
            continue;
        };
        // cantools 的 `_get_node_name_by_id` 取第一条同 id 的节点。
        if let Some(id) = node.attr("id") {
            node_by_id
                .entry(id.to_string())
                .or_insert_with(|| name.to_string());
        }
        nodes.push(name.to_string());
    }

    let mut messages: Vec<DbcMessage> = Vec::new();
    for bus in root.children_named("Bus") {
        if bus.attr("name").is_none() {
            push_warning(
                &mut warnings,
                "Bus 缺少 name 属性，已跳过整条总线".to_string(),
            );
            continue;
        }
        for element in bus.children_named("Message") {
            if let Some(message) = build_message(element, &node_by_id, &mut warnings) {
                messages.push(message);
            }
        }
    }

    Ok(Dbc {
        version,
        nodes,
        messages,
        warnings,
    })
}

// ---------------------------------------------------------------------------
// 极简 DOM：KCD 的属性与层级很浅，建树后按名字取子元素最直观。
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Element>,
    /// 第一个子元素之前的文本。
    text: String,
    /// 紧跟在本元素结束标签之后、属于父元素的文本。
    tail: String,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children
            .iter()
            .filter(move |child| child.name == name)
    }

    /// 与 ElementTree 的 `itertext()` 等价：自身文本 + 各子树的文本 + 子元素尾部文本。
    fn text_content(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        out.push_str(&self.text);
        for child in &self.children {
            child.collect_text(out);
            out.push_str(&child.tail);
        }
    }
}

fn build(text: &str, warnings: &mut Vec<String>) -> Result<Element, String> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element)) => stack.push(element_from(&element)?),
            Ok(Event::Empty(element)) => {
                let node = element_from(&element)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                }
            }
            Ok(Event::Text(text)) => match text.unescape() {
                Ok(value) => push_text(stack.last_mut(), &value),
                Err(error) => push_warning(
                    warnings,
                    format!("KCD 文本实体无法解析，已跳过：{error}"),
                ),
            },
            Ok(Event::CData(text)) => {
                push_text(stack.last_mut(), &String::from_utf8_lossy(text.as_ref()))
            }
            Ok(Event::End(_)) => {
                if stack.len() > 1 {
                    let node = stack.pop().unwrap_or_default();
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(format!("KCD 解析失败：{error}")),
        }
    }
    Ok(stack.pop().unwrap_or_default())
}

fn element_from(element: &BytesStart<'_>) -> Result<Element, String> {
    let name = String::from_utf8_lossy(element.local_name().as_ref()).to_string();
    let mut attrs = Vec::new();
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| format!("KCD 属性解析失败：{error}"))?;
        let key = String::from_utf8_lossy(attribute.key.local_name().as_ref()).to_string();
        let value = attribute
            .unescape_value()
            .map_err(|error| format!("KCD 属性 {key} 解析失败：{error}"))?
            .to_string();
        attrs.push((key, value));
    }
    Ok(Element {
        name,
        attrs,
        ..Element::default()
    })
}

fn push_text(current: Option<&mut Element>, text: &str) {
    let Some(current) = current else {
        return;
    };
    match current.children.last_mut() {
        Some(last) => last.tail.push_str(text),
        None => current.text.push_str(text),
    }
}

// ---------------------------------------------------------------------------
// 报文与信号
// ---------------------------------------------------------------------------

fn build_message(
    element: &Element,
    nodes: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Option<DbcMessage> {
    let Some(name) = element.attr("name") else {
        push_warning(warnings, "Message 缺少 name 属性，已跳过".to_string());
        return None;
    };
    let Some(id_text) = element.attr("id") else {
        push_warning(warnings, format!("报文 {name} 缺少 id 属性，已跳过"));
        return None;
    };
    let Some(frame_id) = parse_int_auto(id_text) else {
        push_warning(
            warnings,
            format!("报文 {name} 的 id {id_text:?} 不是整数，已跳过"),
        );
        return None;
    };
    if !(0..=i64::from(u32::MAX)).contains(&frame_id) {
        push_warning(
            warnings,
            format!("报文 {name} 的 id {id_text:?} 超出 32 位范围，已跳过"),
        );
        return None;
    }

    let is_extended = element.attr("format") == Some("extended");
    let cycle_time = match element.attr("interval") {
        None => None,
        Some(text) => match parse_int(text) {
            Some(value) => Some(value),
            None => {
                push_warning(
                    warnings,
                    format!("报文 {name} 的 interval {text:?} 不是整数，已忽略"),
                );
                None
            }
        },
    };

    let comment = element.child("Notes").map(Element::text_content);
    let mut senders: Vec<String> = Vec::new();
    if let Some(producer) = element.child("Producer") {
        collect_nodes(
            producer,
            nodes,
            &mut senders,
            &format!("报文 {name} 的发送节点"),
            warnings,
        );
    }

    // cantools 先收 Multiplex 再收 Signal，并列位号时靠这个顺序决定先后。
    let mut signals: Vec<DbcSignal> = Vec::new();
    for mux in element.children_named("Multiplex") {
        let Some(mux_signal) = build_signal(mux, nodes, warnings, true) else {
            continue;
        };
        let mux_name = mux_signal.short_name.clone();
        signals.push(mux_signal);
        for group in mux.children_named("MuxGroup") {
            let Some(count_text) = group.attr("count") else {
                push_warning(
                    warnings,
                    format!("报文 {name} 的 MuxGroup 缺少 count 属性，已跳过"),
                );
                continue;
            };
            let Some(count) = parse_int(count_text) else {
                push_warning(
                    warnings,
                    format!("报文 {name} 的 MuxGroup count {count_text:?} 不是整数，已跳过"),
                );
                continue;
            };
            for child in group.children_named("Signal") {
                let Some(mut signal) = build_signal(child, nodes, warnings, false) else {
                    continue;
                };
                signal.multiplexer_ids = Some(vec![count]);
                signal.multiplexer_signal = Some(mux_name.clone());
                signals.push(signal);
            }
        }
    }
    for child in element.children_named("Signal") {
        if let Some(signal) = build_signal(child, nodes, warnings, false) {
            signals.push(signal);
        }
    }

    let length = match element.attr("length").unwrap_or("auto") {
        "auto" => match signals
            .iter()
            .map(|signal| signal.sequential_start_bit() + u64::from(signal.length))
            .max()
        {
            Some(last_bit) => ((last_bit + 7) / 8) as usize,
            None => 0,
        },
        text => match parse_int(text) {
            Some(value) if value >= 0 => value as usize,
            _ => {
                push_warning(
                    warnings,
                    format!("报文 {name} 的 length {text:?} 无法解析，已跳过"),
                );
                return None;
            }
        },
    };

    signals.sort_by_key(DbcSignal::sequential_start_bit);

    Some(DbcMessage {
        name: name.to_string(),
        short_name: name.to_string(),
        frame_id: frame_id as u32,
        is_extended,
        is_fd: false,
        length,
        cycle_time,
        senders,
        comment,
        signals,
        unused_bit_pattern: 0xff,
    })
}

fn build_signal(
    element: &Element,
    nodes: &HashMap<String, String>,
    warnings: &mut Vec<String>,
    is_multiplexer: bool,
) -> Option<DbcSignal> {
    let what = if is_multiplexer { "Multiplex" } else { "Signal" };
    let Some(name) = element.attr("name") else {
        push_warning(warnings, format!("{what} 缺少 name 属性，已跳过"));
        return None;
    };
    let Some(offset_text) = element.attr("offset") else {
        push_warning(
            warnings,
            format!("{what} {name} 缺少 offset 属性，已跳过"),
        );
        return None;
    };
    let Some(offset) = parse_int(offset_text) else {
        push_warning(
            warnings,
            format!("{what} {name} 的 offset {offset_text:?} 不是整数，已跳过"),
        );
        return None;
    };
    if !(0..=i64::from(u32::MAX)).contains(&offset) {
        push_warning(
            warnings,
            format!("{what} {name} 的 offset {offset_text:?} 超出范围，已跳过"),
        );
        return None;
    }

    let length = match element.attr("length") {
        None => 1,
        Some(text) => match parse_int(text) {
            Some(value) if value >= 0 => value as u32,
            _ => {
                push_warning(
                    warnings,
                    format!("{what} {name} 的 length {text:?} 无法解析，已跳过"),
                );
                return None;
            }
        },
    };

    let byte_order = match element.attr("endianess") {
        None | Some("little") => ByteOrder::LittleEndian,
        Some("big") => ByteOrder::BigEndian,
        Some(other) => {
            push_warning(
                warnings,
                format!("信号 {name} 的 endianess {other:?} 不认识，按 little 处理"),
            );
            ByteOrder::LittleEndian
        }
    };

    let mut is_signed = false;
    let mut is_float = false;
    let mut minimum = None;
    let mut maximum = None;
    let mut scale = 1.0;
    let mut offset_value = 0.0;
    let mut unit: Option<String> = None;
    if let Some(value) = element.child("Value") {
        for (key, text) in &value.attrs {
            match key.as_str() {
                "min" => minimum = num(text),
                "max" => maximum = num(text),
                "slope" => scale = num_or(text, 1.0, name, "slope", warnings),
                "intercept" => {
                    offset_value = num_or(text, 0.0, name, "intercept", warnings)
                }
                "unit" => unit = Some(text.clone()),
                "type" => {
                    is_signed = text == "signed";
                    is_float = text == "single" || text == "double";
                }
                _ => {}
            }
        }
    }

    let mut choices: Vec<(i64, String)> = Vec::new();
    if let Some(labels) = element.child("LabelSet") {
        for label in labels.children_named("Label") {
            let (Some(label_name), Some(label_value)) = (label.attr("name"), label.attr("value"))
            else {
                push_warning(
                    warnings,
                    format!("信号 {name} 的 Label 缺少 name 或 value 属性，已跳过"),
                );
                continue;
            };
            let Some(value) = parse_int(label_value) else {
                push_warning(
                    warnings,
                    format!("信号 {name} 的 Label value {label_value:?} 不是整数，已跳过"),
                );
                continue;
            };
            push_choice(&mut choices, value, label_name.to_string());
        }
    }

    let mut receivers: Vec<String> = Vec::new();
    if let Some(consumer) = element.child("Consumer") {
        collect_nodes(
            consumer,
            nodes,
            &mut receivers,
            &format!("信号 {name} 的接收节点"),
            warnings,
        );
    }

    Some(DbcSignal {
        name: name.to_string(),
        short_name: name.to_string(),
        start: start_bit(offset as u32, byte_order),
        length,
        byte_order,
        is_signed,
        is_float,
        scale,
        offset: offset_value,
        unit: unit.filter(|unit| !unit.is_empty()),
        minimum,
        maximum,
        comment: element.child("Notes").map(Element::text_content),
        choices,
        raw_initial: None,
        initial: None,
        is_multiplexer,
        multiplexer_ids: None,
        multiplexer_signal: None,
        receivers,
    })
}

fn collect_nodes(
    element: &Element,
    nodes: &HashMap<String, String>,
    out: &mut Vec<String>,
    what: &str,
    warnings: &mut Vec<String>,
) {
    for node_ref in element.children_named("NodeRef") {
        let Some(id) = node_ref.attr("id") else {
            push_warning(warnings, format!("{what}：NodeRef 缺少 id 属性，已跳过"));
            continue;
        };
        match nodes.get(id) {
            Some(name) => out.push(name.clone()),
            None => push_warning(
                warnings,
                format!("{what}：NodeRef {id} 没有对应的 Node，已跳过"),
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// 数值与告警
// ---------------------------------------------------------------------------

fn push_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(message);
    }
}

/// KCD 的 `offset` 是线性位号，big endian 要换算成 DBC 的锯齿位号。
fn start_bit(offset: u32, byte_order: ByteOrder) -> u32 {
    match byte_order {
        ByteOrder::LittleEndian => offset,
        ByteOrder::BigEndian => 8 * (offset / 8) + (7 - offset % 8),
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

fn num_or(
    text: &str,
    fallback: f64,
    name: &str,
    what: &str,
    warnings: &mut Vec<String>,
) -> f64 {
    match num(text) {
        Some(value) => value,
        None => {
            push_warning(
                warnings,
                format!("信号 {name} 的 {what} {text:?} 不是数值，按 {fallback} 处理"),
            );
            fallback
        }
    }
}

/// 十进制整数，对应 Python 的 `int(text)`。
fn parse_int(text: &str) -> Option<i64> {
    text.trim().replace('_', "").parse::<i64>().ok()
}

/// 报文 id 用的 `int(text, 0)`，支持 0x/0b/0o 前缀。
fn parse_int_auto(text: &str) -> Option<i64> {
    let cleaned = text.trim().replace('_', "");
    let (negative, rest) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, cleaned.strip_prefix('+').unwrap_or(&cleaned)),
    };
    let (radix, digits) = if let Some(digits) = rest
        .strip_prefix("0x")
        .or_else(|| rest.strip_prefix("0X"))
    {
        (16, digits)
    } else if let Some(digits) = rest
        .strip_prefix("0b")
        .or_else(|| rest.strip_prefix("0B"))
    {
        (2, digits)
    } else if let Some(digits) = rest
        .strip_prefix("0o")
        .or_else(|| rest.strip_prefix("0O"))
    {
        (8, digits)
    } else {
        (10, rest)
    };
    if digits.is_empty() {
        return None;
    }
    let value = i64::from_str_radix(digits, radix).ok()?;
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASIC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<NetworkDefinition xmlns="http://kayak.2codeornot2code.org/1.0">
  <Document name="Fixture" version="1.2"/>
  <Node id="1" name="EcuA"/>
  <Node id="2" name="EcuB"/>
  <Bus name="ChanA" baudrate="500000">
    <Message id="0x123" name="FrameOut" length="8" interval="20">
      <Notes>frame note
line two</Notes>
      <Producer>
        <NodeRef id="1"/>
      </Producer>
      <Signal name="SigA" offset="0" length="8" endianess="little">
        <Notes>sig note</Notes>
        <Consumer>
          <NodeRef id="2"/>
        </Consumer>
        <Value type="unsigned" slope="0.5" intercept="-10" unit="km/h" min="0" max="255"/>
        <LabelSet>
          <Label name="Off" value="0"/>
          <Label name="On" value="1"/>
        </LabelSet>
      </Signal>
      <Signal name="SigB" offset="8" length="12" endianess="big">
        <Value type="signed"/>
      </Signal>
    </Message>
  </Bus>
</NetworkDefinition>
"#;

    const MUX: &str = r#"<NetworkDefinition xmlns="http://kayak.2codeornot2code.org/1.0">
  <Node id="1" name="EcuA"/>
  <Bus name="ChanA">
    <Message id="291" name="FrameMux" length="auto" format="extended">
      <Producer><NodeRef id="1"/></Producer>
      <Multiplex name="MuxSel" offset="0" length="8">
        <MuxGroup count="1">
          <Signal name="MuxA" offset="8" length="8"/>
        </MuxGroup>
        <MuxGroup count="2">
          <Signal name="MuxB" offset="8" length="8"/>
        </MuxGroup>
      </Multiplex>
      <Signal name="Plain" offset="16" length="8"/>
    </Message>
    <Message id="0x7FF" name="FrameAuto" length="auto">
      <Signal name="Wide" offset="0" length="12"/>
    </Message>
  </Bus>
</NetworkDefinition>
"#;

    fn message<'a>(dbc: &'a Dbc, name: &str) -> &'a DbcMessage {
        dbc.messages
            .iter()
            .find(|message| message.name == name)
            .unwrap_or_else(|| panic!("找不到报文 {name}"))
    }

    #[test]
    fn parses_messages_signals_and_nodes() {
        let dbc = parse(BASIC).expect("应能解析");
        assert_eq!(dbc.version.as_deref(), Some("1.2"));
        assert_eq!(dbc.nodes, vec!["EcuA", "EcuB"]);
        assert_eq!(dbc.messages.len(), 1);

        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.frame_id, 0x123);
        assert!(!frame.is_extended);
        assert!(!frame.is_fd);
        assert_eq!(frame.length, 8);
        assert_eq!(frame.cycle_time, Some(20));
        assert_eq!(frame.senders, vec!["EcuA"]);
        assert_eq!(frame.comment.as_deref(), Some("frame note\nline two"));
        assert_eq!(frame.receivers(), vec!["EcuB"]);
        assert_eq!(frame.unused_bit_pattern, 0xff);

        // 按顺序位号排序：SigA(0) SigB(BE 起始 15 → 网络位 8)
        let names: Vec<&str> = frame
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["SigA", "SigB"]);

        let sig_a = frame.signal("SigA").expect("SigA");
        assert_eq!((sig_a.start, sig_a.length), (0, 8));
        assert_eq!(sig_a.byte_order, ByteOrder::LittleEndian);
        assert!(!sig_a.is_signed);
        assert!(!sig_a.is_float);
        assert_eq!((sig_a.scale, sig_a.offset), (0.5, -10.0));
        assert_eq!(sig_a.unit.as_deref(), Some("km/h"));
        assert_eq!((sig_a.minimum, sig_a.maximum), (Some(0.0), Some(255.0)));
        assert_eq!(sig_a.comment.as_deref(), Some("sig note"));
        assert_eq!(
            sig_a.choices,
            vec![(0, "Off".to_string()), (1, "On".to_string())]
        );
        assert_eq!(sig_a.receivers, vec!["EcuB"]);
        assert_eq!(sig_a.initial, None);

        let sig_b = frame.signal("SigB").expect("SigB");
        assert_eq!(sig_b.start, 15, "big endian 的 offset 8 换算成 DBC 位号 15");
        assert_eq!(sig_b.sequential_start_bit(), 8);
        assert_eq!(sig_b.byte_order, ByteOrder::BigEndian);
        assert!(sig_b.is_signed);
        assert_eq!(sig_b.receivers, Vec::<String>::new());
    }

    #[test]
    fn resolves_multiplexing_and_auto_length() {
        let dbc = parse(MUX).expect("应能解析");
        let muxed = message(&dbc, "FrameMux");
        assert!(muxed.is_extended);
        assert_eq!(muxed.length, 3, "auto 长度按最高位 24 位换算");
        assert_eq!(muxed.cycle_time, None);

        let selector = muxed.signal("MuxSel").expect("MuxSel");
        assert!(selector.is_multiplexer);
        assert_eq!(selector.multiplexer_ids, None);
        assert_eq!(selector.multiplexer_signal, None);

        let first = muxed.signal("MuxA").expect("MuxA");
        assert_eq!(first.multiplexer_ids, Some(vec![1]));
        assert_eq!(first.multiplexer_signal.as_deref(), Some("MuxSel"));

        let second = muxed.signal("MuxB").expect("MuxB");
        assert_eq!(second.multiplexer_ids, Some(vec![2]));

        let plain = muxed.signal("Plain").expect("Plain");
        assert_eq!(plain.multiplexer_ids, None);

        let auto = message(&dbc, "FrameAuto");
        assert_eq!(auto.length, 2, "12 位信号按 auto 换算成 2 字节");
        assert!(auto.senders.is_empty());
    }

    #[test]
    fn keeps_other_messages_when_one_is_broken() {
        let dbc = parse(
            r#"<NetworkDefinition>
  <Node id="1" name="EcuA"/>
  <Bus name="ChanA">
    <Message id="0x10" name="Broken">
      <Signal name="NoOffset" length="8"/>
    </Message>
    <Message name="NoId">
      <Signal name="Sig" offset="0" length="8"/>
    </Message>
    <Message id="0x20" name="Good" length="1">
      <Signal name="Sig" offset="0" length="8"/>
    </Message>
  </Bus>
</NetworkDefinition>"#,
        )
        .expect("应能解析");

        assert_eq!(dbc.messages.len(), 2, "只丢掉缺 id 的报文，缺信号的报文保留");
        assert_eq!(dbc.messages[0].name, "Broken");
        assert!(dbc.messages[0].signals.is_empty());
        assert_eq!(dbc.messages[0].length, 0, "没有信号时 auto 长度为 0");
        assert_eq!(dbc.messages[1].name, "Good");
        assert_eq!(dbc.messages[1].signals.len(), 1);
        assert_eq!(dbc.warnings.len(), 2);
    }

    #[test]
    fn dangling_node_ref_and_bad_numbers_only_warn() {
        let dbc = parse(
            r#"<NetworkDefinition>
  <Node id="1" name="EcuA"/>
  <Bus name="ChanA">
    <Message id="16" name="FrameOut" length="8" interval="abc">
      <Producer><NodeRef id="1"/><NodeRef id="9"/></Producer>
      <Signal name="Sig" offset="0" length="8">
        <Value slope="x" intercept="2" unit=""/>
        <Consumer><NodeRef id="9"/></Consumer>
      </Signal>
    </Message>
  </Bus>
</NetworkDefinition>"#,
        )
        .expect("应能解析");

        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.senders, vec!["EcuA"], "悬空 NodeRef 只记 warning");
        assert_eq!(frame.cycle_time, None);
        let signal = frame.signal("Sig").expect("Sig");
        assert_eq!(signal.scale, 1.0, "非法 slope 回到默认 1");
        assert_eq!(signal.offset, 2.0);
        assert_eq!(signal.unit, None, "空单位按没有处理");
        assert!(signal.receivers.is_empty());
        assert_eq!(dbc.warnings.len(), 4, "interval、两处悬空 NodeRef、非法 slope");
    }

    #[test]
    fn rejects_files_that_are_not_kcd() {
        assert!(parse("<xml/>").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn accepts_namespace_prefixes_and_self_closing_elements() {
        let dbc = parse(
            r#"<ns0:NetworkDefinition xmlns:ns0="http://kayak.2codeornot2code.org/1.0">
  <ns0:Node id="1" name="EcuA"/>
  <ns0:Bus name="ChanA">
    <ns0:Message id="0b1010" name="FrameOut" length="2">
      <ns0:Producer><ns0:NodeRef id="1"/></ns0:Producer>
      <ns0:Signal name="Sig" offset="0" length="8"/>
    </ns0:Message>
  </ns0:Bus>
</ns0:NetworkDefinition>"#,
        )
        .expect("应能解析");

        let frame = message(&dbc, "FrameOut");
        assert_eq!(frame.frame_id, 10);
        assert_eq!(frame.senders, vec!["EcuA"]);
        assert_eq!(frame.signals.len(), 1);
    }
}
