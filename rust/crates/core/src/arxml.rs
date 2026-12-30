//! ARXML 解析：通道/帧/方向/节点元数据、E2E 保护，以及与 cantools 等价的信号定义子集。
//!
//! 与 cantools 45.2.0 `SystemLoader` 对齐的部分：
//!
//! * 帧：`CAN-FRAME-TRIGGERING` 的 `IDENTIFIER` / `CAN-ADDRESSING-MODE` /
//!   `CAN-FRAME-RX|TX-BEHAVIOR`，`CAN-FRAME` 的 `FRAME-LENGTH` 与 `DESC`；
//! * 信号：`I-SIGNAL-TO-I-PDU-MAPPING` 的 `START-POSITION` / `PACKING-BYTE-ORDER`，
//!   `I-SIGNAL` 的 `LENGTH` / `INIT-VALUE` / `BASE-TYPE`（`2C`/`1C`/`SM` 记有符号，
//!   `IEEE754` 记浮点）；名字取 **I-SIGNAL 的 SHORT-NAME** —— cantools 的
//!   `_load_signal_name` 里 `len(system_signal_name_elem)` 恒为 0，实际落到 I-SIGNAL；
//! * 缩放与值表：`SYSTEM-SIGNAL` 的 `PHYSICAL-PROPS` → `COMPU-METHOD` 的
//!   `LINEAR` / `TEXTTABLE` / `SCALE_LINEAR_AND_TEXTTABLE`；
//! * 周期：`I-PDU-TIMING` → `CYCLIC-TIMING` → `TIME-PERIOD`（秒 → 毫秒）；
//! * 未使用位填充：PDU 的 `UNUSED-BIT-PATTERN`，缺省 0xFF；
//! * 信号按 `start_bit()` 稳定排序。
//!
//! 有意的偏差：悬空引用、非法数值只记 warning 并跳过对应帧/信号，不让整份文件失败；
//! 多语言注释只取第一段文本；不支持 `MULTIPLEXED-I-PDU` / `CONTAINER-I-PDU` /
//! `SECURED-I-PDU`（这类帧没有信号定义，由 database 层回退到对齐 DBC）。

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

use crate::dbc::{ByteOrder, DbcMessage, DbcSignal};

const MAX_WARNINGS: usize = 200;

/// 一条 ARXML 帧的网络元数据。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ArxmlFrame {
    pub name: String,
    pub channel: String,
    pub frame_id: i64,
    pub is_extended: bool,
    pub length: usize,
    pub is_fd: bool,
    /// 相对本 ECU extract 的方向：`tx` / `rx`。
    pub direction: String,
    pub sender: String,
    pub receivers: Vec<String>,
    pub cycle_ms: Option<f64>,
}

/// 一组 E2E 保护。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ArxmlE2E {
    pub name: String,
    pub profile: String,
    pub data_id: i64,
    pub crc_offset_bits: i64,
    pub counter_offset_bits: i64,
    pub data_id_mode: i32,
    pub targets: Vec<String>,
    pub group_name: String,
    pub signal_names: Vec<String>,
}

/// 通道、节点与帧方向元数据。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArxmlNetwork {
    pub ecu: String,
    pub channels: Vec<String>,
    pub nodes: Vec<String>,
    pub frames: Vec<ArxmlFrame>,
    pub e2e: Vec<ArxmlE2E>,
}

impl ArxmlNetwork {
    pub fn channel_frames(&self, channel: &str) -> Vec<&ArxmlFrame> {
        self.frames
            .iter()
            .filter(|frame| frame.channel == channel)
            .collect()
    }
}

/// 一份 ARXML 的全部解析结果。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ArxmlDatabase {
    pub network: ArxmlNetwork,
    /// 与 cantools 等价的报文定义，按触发器出现顺序。
    pub messages: Vec<DbcMessage>,
    pub warnings: Vec<String>,
}

pub fn load(path: &Path) -> Result<ArxmlDatabase, String> {
    let file =
        File::open(path).map_err(|error| format!("打开 {} 失败: {error}", path.display()))?;
    parse(BufReader::with_capacity(1 << 20, file))
}

pub fn parse<R: BufRead>(source: R) -> Result<ArxmlDatabase, String> {
    let mut reader = Reader::from_reader(source);
    reader.config_mut().trim_text(false);
    let mut parser = Parser::default();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element)) => parser.start(parser_tag(element.local_name().as_ref())),
            Ok(Event::Empty(element)) => {
                parser.start(parser_tag(element.local_name().as_ref()));
                parser.end();
            }
            Ok(Event::Text(text)) => {
                if let Ok(text) = text.unescape() {
                    parser.text(&text);
                }
            }
            Ok(Event::CData(text)) => parser.text(&String::from_utf8_lossy(text.as_ref())),
            Ok(Event::End(_)) => parser.end(),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(format!("ARXML 解析失败: {error}")),
        }
    }
    Ok(parser.finish())
}

fn parser_tag(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|byte| *byte == b':') {
        Some(position) => &name[position + 1..],
        None => name,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn as_f64(self) -> f64 {
        match self {
            Self::Int(value) => value as f64,
            Self::Float(value) => value,
        }
    }
}

/// 与 cantools `parse_number_string` 等价：true/false、ARXML 的八进制写法、
/// 0x/0b/0o 前缀，以及写成 `123.0` 的整数。
fn parse_number_string(text: &str, allow_float: bool) -> Result<Num, String> {
    let trimmed = text.trim();
    let lowered = trimmed.to_ascii_lowercase();
    if lowered.is_empty() {
        return Ok(Num::Int(0));
    }
    if lowered == "true" {
        return Ok(Num::Int(1));
    }
    if lowered == "false" {
        return Ok(Num::Int(0));
    }

    let bytes = lowered.as_bytes();
    let mut value: Option<Num> = None;
    if bytes.len() > 1 && bytes[0] == b'0' && bytes[1].is_ascii_digit() {
        value = i64::from_str_radix(&lowered, 8).ok().map(Num::Int);
    }
    if value.is_none() {
        value = parse_int_auto(&lowered).map(Num::Int);
    }
    if value.is_none() {
        value = lowered.parse::<f64>().ok().map(Num::Float);
    }
    let Some(value) = value else {
        return Err(format!("无法解析数值 {trimmed:?}"));
    };
    if !allow_float {
        let number = value.as_f64();
        if number.fract() != 0.0 {
            return Err(format!("需要整数却给了浮点值 {trimmed:?}"));
        }
        return Ok(Num::Int(number as i64));
    }
    Ok(value)
}

fn parse_int_auto(text: &str) -> Option<i64> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let cleaned: String = rest.chars().filter(|character| *character != '_').collect();
    let (radix, digits) = if let Some(digits) = cleaned.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = cleaned.strip_prefix("0b") {
        (2, digits)
    } else if let Some(digits) = cleaned.strip_prefix("0o") {
        (8, digits)
    } else {
        (10, cleaned.as_str())
    };
    if digits.is_empty() {
        return None;
    }
    let value = i64::from_str_radix(digits, radix).ok()?;
    Some(if negative { -value } else { value })
}

fn parse_int(text: &str, what: &str, warnings: &mut Vec<String>) -> Option<i64> {
    match parse_number_string(text, false) {
        Ok(Num::Int(value)) => Some(value),
        Ok(Num::Float(value)) => Some(value as i64),
        Err(error) => {
            push_warning(warnings, format!("{what}：{error}"));
            None
        }
    }
}

fn parse_float(text: &str, what: &str, warnings: &mut Vec<String>) -> Option<f64> {
    match parse_number_string(text, true) {
        Ok(value) => Some(value.as_f64()),
        Err(error) => {
            push_warning(warnings, format!("{what}：{error}"));
            None
        }
    }
}

/// 值表与缩放区间的边界：整数值保持整数，cantools 用它当枚举键。
fn parse_scale_limit(text: &str, what: &str, warnings: &mut Vec<String>) -> Option<Num> {
    match parse_number_string(text, true) {
        Ok(Num::Float(value)) if value.fract() == 0.0 => Some(Num::Int(value as i64)),
        Ok(value) => Some(value),
        Err(error) => {
            push_warning(warnings, format!("{what}：{error}"));
            None
        }
    }
}

fn push_warning(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(message);
    }
}

fn normalise_comment(text: &str) -> String {
    text.split('\n')
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn last_segment(path: &str) -> &str {
    match path.rfind('/') {
        Some(position) => &path[position + 1..],
        None => path,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ignore,
    ShortName,
    Length,
    FrameLength,
    Identifier,
    AddressingMode,
    FdSupport,
    TxBehavior,
    RxBehavior,
    FrameRef,
    FramePortRef,
    PduRef,
    ISignalRef,
    SystemSignalRef,
    BaseTypeRef,
    CompuMethodRef,
    UnitRef,
    ConstantRef,
    PackingByteOrder,
    StartPosition,
    UnusedBitPattern,
    BaseTypeEncoding,
    Category,
    LowerLimit,
    UpperLimit,
    Vt,
    V,
    Value,
    DisplayName,
    L2,
    L4,
    DataId,
    CrcOffset,
    CounterOffset,
    DataIdMode,
    TargetRef,
    EndPhysicalChannel,
    EndTriggering,
    EndMapping,
    EndScale,
    ProfileMarker,
}

impl Kind {
    fn wants_text(self) -> bool {
        !matches!(
            self,
            Self::Ignore
                | Self::EndPhysicalChannel
                | Self::EndTriggering
                | Self::EndMapping
                | Self::EndScale
                | Self::ProfileMarker
        )
    }
}

fn kind_of(name: &str) -> Kind {
    match name {
        "SHORT-NAME" => Kind::ShortName,
        "LENGTH" => Kind::Length,
        "FRAME-LENGTH" => Kind::FrameLength,
        "IDENTIFIER" => Kind::Identifier,
        "CAN-ADDRESSING-MODE" => Kind::AddressingMode,
        "CAN-FD-FRAME-SUPPORT" => Kind::FdSupport,
        "CAN-FRAME-TX-BEHAVIOR" => Kind::TxBehavior,
        "CAN-FRAME-RX-BEHAVIOR" => Kind::RxBehavior,
        "FRAME-REF" => Kind::FrameRef,
        "FRAME-PORT-REF" => Kind::FramePortRef,
        "PDU-REF" => Kind::PduRef,
        "I-SIGNAL-REF" => Kind::ISignalRef,
        "SYSTEM-SIGNAL-REF" => Kind::SystemSignalRef,
        "BASE-TYPE-REF" => Kind::BaseTypeRef,
        "COMPU-METHOD-REF" => Kind::CompuMethodRef,
        "UNIT-REF" => Kind::UnitRef,
        "CONSTANT-REF" => Kind::ConstantRef,
        "PACKING-BYTE-ORDER" => Kind::PackingByteOrder,
        "START-POSITION" => Kind::StartPosition,
        "UNUSED-BIT-PATTERN" => Kind::UnusedBitPattern,
        "BASE-TYPE-ENCODING" => Kind::BaseTypeEncoding,
        "CATEGORY" => Kind::Category,
        "LOWER-LIMIT" => Kind::LowerLimit,
        "UPPER-LIMIT" => Kind::UpperLimit,
        "VT" => Kind::Vt,
        "V" => Kind::V,
        "VALUE" => Kind::Value,
        "DISPLAY-NAME" => Kind::DisplayName,
        "L-2" => Kind::L2,
        "L-4" => Kind::L4,
        "DATA-ID" => Kind::DataId,
        "CRC-OFFSET" => Kind::CrcOffset,
        "COUNTER-OFFSET" => Kind::CounterOffset,
        "DATA-ID-MODE" => Kind::DataIdMode,
        "TARGET-DATA-PROTOTYPE-REF" => Kind::TargetRef,
        "CAN-PHYSICAL-CHANNEL" => Kind::EndPhysicalChannel,
        "CAN-FRAME-TRIGGERING" => Kind::EndTriggering,
        "I-SIGNAL-TO-I-PDU-MAPPING" | "I-SIGNAL-TO-PDU-MAPPING" => Kind::EndMapping,
        "COMPU-SCALE" => Kind::EndScale,
        "END-TO-END-PROFILE" => Kind::ProfileMarker,
        _ => Kind::Ignore,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecKind {
    Ecu,
    CanFrame,
    Cluster,
    Pdu,
    ISignal,
    SystemSignal,
    BaseType,
    Compu,
    Unit,
    Group,
    E2e,
    Constant,
}

fn rec_kind_of(name: &str) -> Option<RecKind> {
    match name {
        "ECU-INSTANCE" => Some(RecKind::Ecu),
        "CAN-FRAME" => Some(RecKind::CanFrame),
        "CAN-CLUSTER" => Some(RecKind::Cluster),
        "I-SIGNAL-I-PDU"
        | "NM-PDU"
        | "N-PDU"
        | "GENERAL-PURPOSE-I-PDU"
        | "GENERAL-PURPOSE-PDU"
        | "USER-DEFINED-I-PDU" => Some(RecKind::Pdu),
        "I-SIGNAL" => Some(RecKind::ISignal),
        "SYSTEM-SIGNAL" => Some(RecKind::SystemSignal),
        "SW-BASE-TYPE" => Some(RecKind::BaseType),
        "COMPU-METHOD" => Some(RecKind::Compu),
        "UNIT" => Some(RecKind::Unit),
        "SYSTEM-SIGNAL-GROUP" => Some(RecKind::Group),
        "END-TO-END-PROTECTION" => Some(RecKind::E2e),
        "CONSTANT-SPECIFICATION" => Some(RecKind::Constant),
        _ => None,
    }
}

#[derive(Default)]
struct Tags {
    ids: HashMap<String, u32>,
    names: Vec<String>,
    kinds: Vec<Kind>,
    recs: Vec<Option<RecKind>>,
}

impl Tags {
    fn intern(&mut self, bytes: &[u8]) -> u32 {
        match std::str::from_utf8(bytes) {
            Ok(name) => self.intern_name(name),
            Err(_) => self.intern_name("?"),
        }
    }

    fn intern_name(&mut self, name: &str) -> u32 {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push(name.to_string());
        self.kinds.push(kind_of(name));
        self.recs.push(rec_kind_of(name));
        self.ids.insert(name.to_string(), id);
        id
    }

    fn name(&self, id: u32) -> &str {
        self.names
            .get(id as usize)
            .map(|name| name.as_str())
            .unwrap_or("?")
    }
}

/// 按 ARXML 绝对路径存放的元素表，同时保留文档顺序供短名兜底。
#[derive(Default)]
struct Table<T> {
    order: Vec<(String, T)>,
    index: HashMap<String, usize>,
    short: HashMap<String, usize>,
}

impl<T> Table<T> {
    fn insert(&mut self, path: String, value: T) {
        if self.index.contains_key(&path) {
            return;
        }
        self.index.insert(path.clone(), self.order.len());
        self.order.push((path, value));
    }

    fn get(&self, path: &str) -> Option<&T> {
        self.index.get(path).map(|index| &self.order[*index].1)
    }

    /// 先按完整路径找，再退到短名；返回命中的那条记录的路径与值。
    fn entry(&self, reference: &str) -> Option<(&str, &T)> {
        let index = self
            .index
            .get(reference)
            .or_else(|| self.short.get(last_segment(reference)))?;
        self.order
            .get(*index)
            .map(|(path, value)| (path.as_str(), value))
    }

    fn by_short_name(&self, name: &str) -> Option<&T> {
        self.short.get(name).map(|index| &self.order[*index].1)
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.order
            .iter()
            .map(|(path, value)| (path.as_str(), value))
    }

    fn seal(&mut self) {
        for (index, (path, _)) in self.order.iter().enumerate() {
            self.short
                .entry(last_segment(path).to_string())
                .or_insert(index);
        }
    }
}

#[derive(Default)]
struct Triggering {
    frame_ref: String,
    frame_id: Option<i64>,
    is_extended: bool,
    fd_support: bool,
    tx_behavior: String,
    rx_behavior: String,
    ports: Vec<String>,
}

#[derive(Default)]
struct CanFrameRec {
    length: Option<i64>,
    comment: Option<String>,
    pdu_ref: Option<String>,
}

#[derive(Default)]
struct ClusterRec {
    channels: Vec<String>,
    triggerings: Vec<(String, Triggering)>,
    current: Triggering,
}

#[derive(Default)]
struct Mapping {
    i_signal_ref: String,
    byte_order: Option<String>,
    start: Option<i64>,
}

#[derive(Default)]
struct PduRec {
    length: Option<i64>,
    unused: Option<i64>,
    cycle: Option<String>,
    mappings: Vec<Mapping>,
    current: Mapping,
}

#[derive(Default)]
struct ISignalRec {
    length: Option<i64>,
    init_value: Option<String>,
    init_const_ref: Option<String>,
    base_type_ref: Option<String>,
    system_signal_ref: Option<String>,
    comment: Option<String>,
    long_name: Option<String>,
}

#[derive(Default)]
struct SystemSignalRec {
    comment: Option<String>,
    long_name: Option<String>,
    compu_ref: Option<String>,
    unit_display: Option<String>,
}

#[derive(Default)]
struct BaseTypeRec {
    encoding: Option<String>,
}

#[derive(Default)]
struct Scale {
    lower: Option<String>,
    upper: Option<String>,
    vt: Option<String>,
    numerators: Vec<String>,
    denominators: Vec<String>,
}

#[derive(Default)]
struct CompuRec {
    category: Option<String>,
    unit_ref: Option<String>,
    unit_display: Option<String>,
    scales: Vec<Scale>,
    current: Scale,
}

#[derive(Default)]
struct UnitRec {
    display: Option<String>,
}

#[derive(Default)]
struct GroupRec {
    signals: Vec<String>,
}

#[derive(Default)]
struct E2eRec {
    has_profile: bool,
    category: Option<String>,
    data_id: Option<String>,
    crc: Option<String>,
    counter: Option<String>,
    mode: Option<String>,
    targets: Vec<String>,
}

#[derive(Default)]
struct ConstantRec {
    value: Option<String>,
}

enum Rec {
    Ecu,
    CanFrame(CanFrameRec),
    Cluster(ClusterRec),
    Pdu(PduRec),
    ISignal(ISignalRec),
    SystemSignal(SystemSignalRec),
    BaseType(BaseTypeRec),
    Compu(CompuRec),
    Unit(UnitRec),
    Group(GroupRec),
    E2e(E2eRec),
    Constant(ConstantRec),
}

struct Frame {
    tag: u32,
    short_name: Option<String>,
    text: String,
    rec: Option<Rec>,
}

struct Ctx<'a> {
    kind: Kind,
    /// 收集器与当前元素之间的祖先。
    tail: &'a [Frame],
    collector_name: Option<&'a str>,
    frame: &'a Frame,
    tags: &'a Tags,
    text: &'a str,
}

impl Ctx<'_> {
    fn direct(&self) -> bool {
        self.tail.is_empty()
    }

    fn parent_tag(&self) -> Option<&str> {
        self.tail.last().map(|frame| self.tags.name(frame.tag))
    }

    fn grandparent_tag(&self) -> Option<&str> {
        if self.tail.len() < 2 {
            return None;
        }
        Some(self.tags.name(self.tail[self.tail.len() - 2].tag))
    }

    fn has_ancestor(&self, name: &str) -> bool {
        self.tail
            .iter()
            .any(|frame| self.tags.name(frame.tag) == name)
    }

    fn nearest_ancestor(&self, name: &str) -> Option<&Frame> {
        self.tail
            .iter()
            .rev()
            .find(|frame| self.tags.name(frame.tag) == name)
    }
}

#[derive(Default)]
struct Parser {
    stack: Vec<Frame>,
    rec_depths: Vec<usize>,
    tags: Tags,
    ecu_names: Vec<String>,
    channels: Vec<String>,
    triggerings: Vec<(String, Triggering)>,
    frames: Table<CanFrameRec>,
    pdus: Table<PduRec>,
    i_signals: Table<ISignalRec>,
    system_signals: Table<SystemSignalRec>,
    base_types: Table<BaseTypeRec>,
    compus: Table<CompuRec>,
    units: Table<UnitRec>,
    constants: Table<ConstantRec>,
    groups: Table<GroupRec>,
    e2e: Vec<(String, E2eRec)>,
    warnings: Vec<String>,
}

impl Parser {
    fn start(&mut self, tag: &[u8]) {
        let tag = self.tags.intern(tag);
        let rec = match self.tags.recs[tag as usize] {
            None => None,
            Some(RecKind::Ecu) => Some(Rec::Ecu),
            Some(RecKind::CanFrame) => Some(Rec::CanFrame(CanFrameRec::default())),
            Some(RecKind::Cluster) => Some(Rec::Cluster(ClusterRec::default())),
            Some(RecKind::Pdu) => Some(Rec::Pdu(PduRec::default())),
            Some(RecKind::ISignal) => Some(Rec::ISignal(ISignalRec::default())),
            Some(RecKind::SystemSignal) => Some(Rec::SystemSignal(SystemSignalRec::default())),
            Some(RecKind::BaseType) => Some(Rec::BaseType(BaseTypeRec::default())),
            Some(RecKind::Compu) => Some(Rec::Compu(CompuRec::default())),
            Some(RecKind::Unit) => Some(Rec::Unit(UnitRec::default())),
            Some(RecKind::Group) => Some(Rec::Group(GroupRec::default())),
            Some(RecKind::E2e) => Some(Rec::E2e(E2eRec::default())),
            Some(RecKind::Constant) => Some(Rec::Constant(ConstantRec::default())),
        };
        let depth = self.stack.len();
        self.stack.push(Frame {
            tag,
            short_name: None,
            text: String::new(),
            rec,
        });
        if self.stack[depth].rec.is_some() {
            self.rec_depths.push(depth);
        }
    }

    fn text(&mut self, text: &str) {
        let wants_text = match self.stack.last() {
            Some(frame) => self.tags.kinds[frame.tag as usize].wants_text(),
            None => false,
        };
        if wants_text {
            if let Some(frame) = self.stack.last_mut() {
                frame.text.push_str(text);
            }
        }
    }

    fn end(&mut self) {
        let Some(mut frame) = self.stack.pop() else {
            return;
        };
        let kind = self.tags.kinds[frame.tag as usize];

        if kind == Kind::ShortName {
            if let Some(parent) = self.stack.last_mut() {
                if parent.short_name.is_none() && !frame.text.is_empty() {
                    parent.short_name = Some(frame.text.trim().to_string());
                }
            }
            return;
        }

        if let Some(rec) = frame.rec.take() {
            self.rec_depths.pop();
            if let Rec::Unit(unit) = &rec {
                if let Some(display) = &unit.display {
                    self.propagate_unit_display(display);
                }
            }
            let path = path_of(&self.stack, &frame.short_name);
            self.finish_rec(rec, path, &frame);
            return;
        }

        let Some(&depth) = self.rec_depths.last() else {
            return;
        };
        if kind == Kind::Ignore {
            return;
        }

        let mut warnings = std::mem::take(&mut self.warnings);
        let tags = &self.tags;
        let text = frame.text.trim();
        let (head, tail) = self.stack.split_at_mut(depth + 1);
        let tail: &[Frame] = tail;
        let collector = &mut head[depth];
        let collector_name = collector.short_name.as_deref();
        let Some(rec) = collector.rec.as_mut() else {
            self.warnings = warnings;
            return;
        };
        let ctx = Ctx {
            kind,
            tail,
            collector_name,
            frame: &frame,
            tags,
            text,
        };
        feed(rec, &ctx, &mut warnings);
        self.warnings = warnings;
    }

    /// 内联写在 SYSTEM-SIGNAL / COMPU-METHOD 里的 UNIT，cantools 也当单位用。
    fn propagate_unit_display(&mut self, display: &str) {
        let Some(&depth) = self.rec_depths.last() else {
            return;
        };
        let Some(frame) = self.stack.get_mut(depth) else {
            return;
        };
        match frame.rec.as_mut() {
            Some(Rec::SystemSignal(signal)) => {
                if signal.unit_display.is_none() {
                    signal.unit_display = Some(display.to_string());
                }
            }
            Some(Rec::Compu(compu)) => {
                if compu.unit_display.is_none() {
                    compu.unit_display = Some(display.to_string());
                }
            }
            _ => {}
        }
    }

    fn finish_rec(&mut self, rec: Rec, path: String, frame: &Frame) {
        match rec {
            Rec::Ecu => {
                if let Some(name) = &frame.short_name {
                    if !self.ecu_names.contains(name) {
                        self.ecu_names.push(name.clone());
                    }
                }
            }
            Rec::CanFrame(record) => self.frames.insert(path, record),
            Rec::Cluster(record) => {
                self.channels.extend(record.channels);
                self.triggerings.extend(record.triggerings);
            }
            Rec::Pdu(record) => self.pdus.insert(path, record),
            Rec::ISignal(record) => self.i_signals.insert(path, record),
            Rec::SystemSignal(record) => self.system_signals.insert(path, record),
            Rec::BaseType(record) => self.base_types.insert(path, record),
            Rec::Compu(record) => self.compus.insert(path, record),
            Rec::Unit(record) => self.units.insert(path, record),
            Rec::Group(record) => self.groups.insert(path, record),
            Rec::E2e(record) => {
                if record.has_profile {
                    if let Some(name) = &frame.short_name {
                        self.e2e.push((name.clone(), record));
                    }
                }
            }
            Rec::Constant(record) => self.constants.insert(path, record),
        }
    }

    fn finish(mut self) -> ArxmlDatabase {
        self.frames.seal();
        self.pdus.seal();
        self.i_signals.seal();
        self.system_signals.seal();
        self.base_types.seal();
        self.compus.seal();
        self.units.seal();
        self.constants.seal();
        self.groups.seal();

        let ecu = self
            .ecu_names
            .first()
            .cloned()
            .unwrap_or_else(|| "ECU".to_string());
        let mut warnings = std::mem::take(&mut self.warnings);
        let (frames, nodes) = self.build_network_frames(&ecu);
        let messages = self.build_messages(&mut warnings);
        let e2e = self.build_e2e(&mut warnings);
        self.warnings = warnings;

        let mut channels: Vec<String> = Vec::new();
        for channel in self.channels {
            if !channels.contains(&channel) {
                channels.push(channel);
            }
        }

        ArxmlDatabase {
            network: ArxmlNetwork {
                ecu,
                channels,
                nodes,
                frames,
                e2e,
            },
            messages,
            warnings: self.warnings,
        }
    }

    fn build_network_frames(&self, ecu: &str) -> (Vec<ArxmlFrame>, Vec<String>) {
        let mut lengths: HashMap<&str, usize> = HashMap::new();
        for (path, record) in self.frames.iter() {
            if let Some(length) = record.length {
                lengths.insert(last_segment(path), length.max(0) as usize);
            }
        }

        let mut nodes: BTreeSet<String> = BTreeSet::new();
        nodes.insert(ecu.to_string());
        for name in &self.ecu_names {
            nodes.insert(name.clone());
        }

        let mut frames = Vec::new();
        for (channel, triggering) in &self.triggerings {
            let Some(frame_id) = triggering.frame_id else {
                continue;
            };
            if frame_id < 0 {
                continue;
            }
            let frame_name = last_segment(&triggering.frame_ref).to_string();
            let (out_ecus, in_ecus, has_out) = port_ecus(&triggering.ports);
            let prefix = prefix_from_name(&frame_name, &self.channels);

            let (sender, direction) = if let Some(sender) = out_ecus.first() {
                let direction = if *sender == ecu { "tx" } else { "rx" };
                (sender.clone(), direction)
            } else if has_out {
                (ecu.to_string(), "tx")
            } else {
                (canonical_node(&prefix, ecu), "rx")
            };

            for name in out_ecus.iter().chain(in_ecus.iter()) {
                nodes.insert(name.clone());
            }
            if out_ecus.is_empty() {
                nodes.insert(sender.clone());
            }
            if direction == "tx" && in_ecus.is_empty() {
                let peer = canonical_node(&prefix, ecu);
                if peer != ecu {
                    nodes.insert(peer);
                }
            }

            let receivers = if !in_ecus.is_empty() {
                in_ecus.clone()
            } else if direction == "rx" {
                vec![ecu.to_string()]
            } else {
                Vec::new()
            };

            let is_fd = triggering.fd_support
                || triggering
                    .tx_behavior
                    .to_ascii_uppercase()
                    .contains("CAN-FD");

            frames.push(ArxmlFrame {
                name: frame_name.clone(),
                channel: channel.clone(),
                frame_id,
                is_extended: triggering.is_extended,
                length: lengths.get(frame_name.as_str()).copied().unwrap_or(0),
                is_fd,
                direction: direction.to_string(),
                sender,
                receivers,
                cycle_ms: None,
            });
        }

        let mut ordered = vec![ecu.to_string()];
        ordered.extend(nodes.into_iter().filter(|node| node != ecu));
        (frames, ordered)
    }

    fn build_messages(&self, warnings: &mut Vec<String>) -> Vec<DbcMessage> {
        let mut messages = Vec::new();
        for (_channel, triggering) in &self.triggerings {
            let Some(frame_id) = triggering.frame_id else {
                continue;
            };
            if frame_id < 0 {
                continue;
            }
            let Some((frame_path, frame)) =
                resolve_entry(&self.frames, &triggering.frame_ref, "CAN-FRAME", warnings)
            else {
                continue;
            };
            let name = last_segment(frame_path).to_string();

            let is_fd = triggering.rx_behavior == "CAN-FD" || triggering.tx_behavior == "CAN-FD";
            let mut length = frame.length.unwrap_or(0);
            let mut unused_bit_pattern = 0xffu8;
            let mut cycle_time = None;
            let mut signals = Vec::new();

            if let Some(reference) = &frame.pdu_ref {
                if let Some(pdu) = resolve(&self.pdus, reference, "PDU", warnings) {
                    if let Some(unused) = pdu.unused {
                        if (0..=255).contains(&unused) {
                            unused_bit_pattern = unused as u8;
                        } else {
                            push_warning(
                                warnings,
                                format!("PDU {reference} 的 UNUSED-BIT-PATTERN {unused} 超出字节范围，按 0xFF 处理"),
                            );
                        }
                    }
                    if let Some(cycle) = &pdu.cycle {
                        match cycle.parse::<f64>() {
                            Ok(seconds) => cycle_time = Some((seconds * 1000.0) as i64),
                            Err(_) => push_warning(
                                warnings,
                                format!("PDU {reference} 的周期 {cycle:?} 不是数值，已忽略"),
                            ),
                        }
                    }
                    if frame.length.is_none() {
                        if let Some(pdu_length) = pdu.length {
                            length = pdu_length;
                        }
                    }
                    for mapping in &pdu.mappings {
                        if let Some(signal) = self.build_signal(mapping, warnings) {
                            signals.push(signal);
                        }
                    }
                }
            }
            if frame.length.is_none() && length == 0 {
                push_warning(
                    warnings,
                    format!("帧 {name} 没有 FRAME-LENGTH，长度按 0 处理"),
                );
            }

            signals.sort_by_key(|signal| signal.sequential_start_bit());

            messages.push(DbcMessage {
                name: name.clone(),
                short_name: name,
                frame_id: frame_id as u32,
                is_extended: triggering.is_extended,
                is_fd,
                length: length.max(0) as usize,
                cycle_time,
                senders: Vec::new(),
                comment: frame.comment.clone(),
                signals,
                unused_bit_pattern,
            });
        }
        messages
    }

    fn build_signal(&self, mapping: &Mapping, warnings: &mut Vec<String>) -> Option<DbcSignal> {
        let Some((signal_path, i_signal)) =
            resolve_entry(&self.i_signals, &mapping.i_signal_ref, "I-SIGNAL", warnings)
        else {
            return None;
        };
        let Some(start) = mapping.start else {
            push_warning(
                warnings,
                format!("信号 {} 缺少 START-POSITION，已跳过", mapping.i_signal_ref),
            );
            return None;
        };
        let Some(length) = i_signal.length else {
            push_warning(
                warnings,
                format!("信号 {} 缺少 LENGTH，已跳过", mapping.i_signal_ref),
            );
            return None;
        };
        if length <= 0 {
            push_warning(
                warnings,
                format!(
                    "信号 {} 的长度 {length} 不是正数，已跳过",
                    mapping.i_signal_ref
                ),
            );
            return None;
        }

        let byte_order = if mapping.byte_order.as_deref() == Some("MOST-SIGNIFICANT-BYTE-FIRST") {
            ByteOrder::BigEndian
        } else {
            ByteOrder::LittleEndian
        };

        let (is_signed, is_float) = match &i_signal.base_type_ref {
            None => (false, false),
            Some(reference) => match resolve(&self.base_types, reference, "SW-BASE-TYPE", warnings)
            {
                None => (false, false),
                Some(base) => match base.encoding.as_deref() {
                    Some("2C") | Some("1C") | Some("SM") => (true, false),
                    Some("IEEE754") => (false, true),
                    _ => (false, false),
                },
            },
        };

        let system_signal = match &i_signal.system_signal_ref {
            None => None,
            Some(reference) => {
                if self.system_signals.get(reference).is_some()
                    || self
                        .system_signals
                        .by_short_name(last_segment(reference))
                        .is_some()
                {
                    resolve(&self.system_signals, reference, "SYSTEM-SIGNAL", warnings)
                } else if self.groups.get(reference).is_some()
                    || self.groups.by_short_name(last_segment(reference)).is_some()
                {
                    // 指向信号组：cantools 直接丢弃这条信号
                    None
                } else {
                    push_warning(
                        warnings,
                        format!(
                            "I-SIGNAL {} 的 SYSTEM-SIGNAL-REF {reference} 找不到",
                            mapping.i_signal_ref
                        ),
                    );
                    None
                }
            }
        };

        let mut minimum = None;
        let mut maximum = None;
        let mut scale = 1.0;
        let mut offset = 0.0;
        let mut choices: Vec<(i64, String)> = Vec::new();
        let mut unit = None;
        let mut comment = i_signal.comment.clone();

        if let Some(system_signal) = system_signal {
            // I-SIGNAL 自己的 DESC 优先，没有才退到 SYSTEM-SIGNAL 的 DESC。
            if comment.is_none() {
                comment = system_signal.comment.clone();
            }
            let compu = system_signal
                .compu_ref
                .as_deref()
                .and_then(|reference| resolve(&self.compus, reference, "COMPU-METHOD", warnings));

            unit = system_signal.unit_display.clone().or_else(|| {
                compu.and_then(|compu| {
                    compu.unit_display.clone().or_else(|| {
                        compu
                            .unit_ref
                            .as_deref()
                            .and_then(|reference| resolve(&self.units, reference, "UNIT", warnings))
                            .and_then(|unit| unit.display.clone())
                    })
                })
            });
            if unit.as_deref() == Some("NoUnit") {
                unit = None;
            }

            if let Some(compu) = compu {
                match compu.category.as_deref() {
                    Some("TEXTTABLE") => {
                        choices = texttable(&compu.scales, warnings);
                    }
                    Some("LINEAR") => {
                        let (min, max, factor, shift) = linear(&compu.scales, warnings);
                        minimum = min;
                        maximum = max;
                        scale = factor;
                        offset = shift;
                    }
                    Some("SCALE_LINEAR_AND_TEXTTABLE") => {
                        let (min, max, factor, shift, table) =
                            scale_linear_and_texttable(&compu.scales, warnings);
                        minimum = min;
                        maximum = max;
                        scale = factor;
                        offset = shift;
                        choices = table;
                    }
                    _ => {}
                }
            }
        }

        // LONG-NAME 只作补充：有 DESC 就另起一行拼在后面，没有 DESC 才单独当注释。
        let long_name = i_signal
            .long_name
            .clone()
            .or_else(|| system_signal.and_then(|signal| signal.long_name.clone()));
        if let Some(long_name) = long_name.filter(|text| !text.is_empty()) {
            match &mut comment {
                Some(text) if !text.contains(&long_name) => {
                    text.push('\n');
                    text.push_str(&long_name);
                }
                Some(_) => {}
                None => comment = Some(long_name),
            }
        }

        let raw_initial = i_signal
            .init_value
            .clone()
            .or_else(|| {
                i_signal.init_const_ref.as_deref().and_then(|reference| {
                    resolve(
                        &self.constants,
                        reference,
                        "CONSTANT-SPECIFICATION",
                        warnings,
                    )
                    .and_then(|constant| constant.value.clone())
                })
            })
            .and_then(|text| {
                let what = format!("信号 {} 的 INIT-VALUE", mapping.i_signal_ref);
                parse_float(&text, &what, warnings)
            });

        let initial = raw_initial.and_then(|raw| {
            let key = raw.trunc() as i64;
            if choices.iter().any(|(value, _)| *value == key) {
                None
            } else {
                Some(raw * scale + offset)
            }
        });

        let name = last_segment(signal_path).to_string();

        Some(DbcSignal {
            name: name.clone(),
            short_name: name,
            start: start.max(0) as u32,
            length: length as u32,
            byte_order,
            is_signed,
            is_float,
            scale,
            offset,
            unit,
            minimum,
            maximum,
            comment,
            choices,
            raw_initial,
            initial,
            is_multiplexer: false,
            multiplexer_ids: None,
            multiplexer_signal: None,
            receivers: Vec::new(),
        })
    }

    fn build_e2e(&self, warnings: &mut Vec<String>) -> Vec<ArxmlE2E> {
        // 只有带成员的信号组才参与匹配，与 Python 版 `if name and refs` 一致
        let groups: Vec<(String, Vec<String>)> = self
            .groups
            .iter()
            .filter(|(_, group)| !group.signals.is_empty())
            .map(|(path, group)| (last_segment(path).to_string(), group.signals.clone()))
            .collect();

        let mut out = Vec::new();
        for (name, item) in &self.e2e {
            let category = item.category.clone().unwrap_or_default();
            let profile = if category.to_ascii_uppercase().starts_with("PROFILE_") {
                category.to_ascii_uppercase().replace("PROFILE_", "")
            } else {
                category.to_ascii_uppercase()
            };
            let data_id = item
                .data_id
                .as_deref()
                .and_then(|text| parse_int_auto(text.trim()))
                .unwrap_or(0);
            let crc_offset_bits = item
                .crc
                .as_deref()
                .and_then(|text| parse_int(text, "CRC-OFFSET", warnings))
                .unwrap_or(0);
            let counter_offset_bits = item
                .counter
                .as_deref()
                .and_then(|text| parse_int(text, "COUNTER-OFFSET", warnings))
                .unwrap_or(8);
            let data_id_mode = item
                .mode
                .as_deref()
                .and_then(|text| parse_int(text, "DATA-ID-MODE", warnings))
                .unwrap_or(-1);

            let mut group_name = String::new();
            for target in &item.targets {
                if let Some((group, _)) = groups.iter().find(|(group, _)| group == target) {
                    group_name = group.clone();
                    break;
                }
                if let Some((group, _)) = groups
                    .iter()
                    .find(|(_, refs)| refs.iter().any(|signal| signal == target))
                {
                    group_name = group.clone();
                    break;
                }
            }
            if group_name.is_empty() {
                if let Some(target) = item.targets.first() {
                    group_name = target.clone();
                }
            }
            let signal_names = groups
                .iter()
                .find(|(group, _)| *group == group_name)
                .map(|(_, refs)| refs.clone())
                .unwrap_or_else(|| item.targets.clone());

            out.push(ArxmlE2E {
                name: name.clone(),
                profile,
                data_id,
                crc_offset_bits,
                counter_offset_bits,
                data_id_mode: data_id_mode as i32,
                targets: item.targets.clone(),
                group_name,
                signal_names,
            });
        }
        out
    }
}

fn path_of(stack: &[Frame], own: &Option<String>) -> String {
    let mut path = String::new();
    for frame in stack {
        if let Some(name) = &frame.short_name {
            path.push('/');
            path.push_str(name);
        }
    }
    if let Some(name) = own {
        path.push('/');
        path.push_str(name);
    }
    path
}

fn resolve_entry<'a, T>(
    table: &'a Table<T>,
    reference: &str,
    what: &str,
    warnings: &mut Vec<String>,
) -> Option<(&'a str, &'a T)> {
    match table.entry(reference) {
        Some(entry) => Some(entry),
        None => {
            push_warning(warnings, format!("{what} 引用 {reference} 找不到"));
            None
        }
    }
}

fn resolve<'a, T>(
    table: &'a Table<T>,
    reference: &str,
    what: &str,
    warnings: &mut Vec<String>,
) -> Option<&'a T> {
    resolve_entry(table, reference, what, warnings).map(|(_, value)| value)
}

fn feed(rec: &mut Rec, ctx: &Ctx<'_>, warnings: &mut Vec<String>) {
    let text = ctx.text;
    match rec {
        Rec::Ecu => {}
        Rec::CanFrame(frame) => match ctx.kind {
            Kind::FrameLength if ctx.direct() => {
                frame.length = parse_int(text, "FRAME-LENGTH", warnings)
            }
            Kind::L2 if ctx.parent_tag() == Some("DESC") => {
                if frame.comment.is_none() {
                    frame.comment = Some(normalise_comment(text));
                }
            }
            Kind::PduRef if ctx.has_ancestor("PDU-TO-FRAME-MAPPING") => {
                if frame.pdu_ref.is_none() {
                    frame.pdu_ref = Some(text.to_string());
                }
            }
            _ => {}
        },
        Rec::Cluster(cluster) => match ctx.kind {
            Kind::EndPhysicalChannel => {
                let name = ctx
                    .frame
                    .short_name
                    .clone()
                    .or_else(|| ctx.collector_name.map(|name| name.to_string()))
                    .unwrap_or_else(|| "CAN".to_string());
                if !cluster.channels.contains(&name) {
                    cluster.channels.push(name);
                }
            }
            Kind::EndTriggering => {
                let Some(channel_frame) = ctx.nearest_ancestor("CAN-PHYSICAL-CHANNEL") else {
                    return;
                };
                let channel = channel_frame
                    .short_name
                    .clone()
                    .or_else(|| ctx.collector_name.map(|name| name.to_string()))
                    .unwrap_or_else(|| "CAN".to_string());
                let triggering = std::mem::take(&mut cluster.current);
                cluster.triggerings.push((channel, triggering));
            }
            Kind::FrameRef if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.frame_ref = text.to_string();
            }
            Kind::Identifier if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.frame_id = parse_int(text, "IDENTIFIER", warnings);
            }
            Kind::AddressingMode if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.is_extended = text.eq_ignore_ascii_case("EXTENDED");
            }
            Kind::FdSupport if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.fd_support = text.eq_ignore_ascii_case("true");
            }
            Kind::TxBehavior if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.tx_behavior = text.to_string();
            }
            Kind::RxBehavior if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.rx_behavior = text.to_string();
            }
            Kind::FramePortRef if ctx.has_ancestor("CAN-FRAME-TRIGGERING") => {
                cluster.current.ports.push(text.to_string());
            }
            _ => {}
        },
        Rec::Pdu(pdu) => {
            let in_mapping = ctx.has_ancestor("I-SIGNAL-TO-I-PDU-MAPPING")
                || ctx.has_ancestor("I-SIGNAL-TO-PDU-MAPPING");
            match ctx.kind {
                Kind::Length if ctx.direct() => {
                    pdu.length = parse_int(text, "PDU LENGTH", warnings)
                }
                Kind::UnusedBitPattern if ctx.direct() => {
                    pdu.unused = parse_int(text, "UNUSED-BIT-PATTERN", warnings)
                }
                Kind::Value
                    if ctx.parent_tag() == Some("TIME-PERIOD")
                        && ctx.grandparent_tag() == Some("CYCLIC-TIMING") =>
                {
                    if pdu.cycle.is_none() {
                        pdu.cycle = Some(text.to_string());
                    }
                }
                Kind::ISignalRef if in_mapping => pdu.current.i_signal_ref = text.to_string(),
                Kind::PackingByteOrder if in_mapping => {
                    pdu.current.byte_order = Some(text.to_string())
                }
                Kind::StartPosition if in_mapping => {
                    pdu.current.start = parse_int(text, "START-POSITION", warnings)
                }
                Kind::EndMapping => {
                    let mapping = std::mem::take(&mut pdu.current);
                    if !mapping.i_signal_ref.is_empty() {
                        pdu.mappings.push(mapping);
                    }
                }
                _ => {}
            }
        }
        Rec::ISignal(signal) => match ctx.kind {
            Kind::Length if ctx.direct() => {
                signal.length = parse_int(text, "I-SIGNAL LENGTH", warnings)
            }
            Kind::Value
                if ctx.parent_tag() == Some("NUMERICAL-VALUE-SPECIFICATION")
                    && ctx.grandparent_tag() == Some("INIT-VALUE") =>
            {
                if signal.init_value.is_none() {
                    signal.init_value = Some(text.to_string());
                }
            }
            Kind::ConstantRef
                if ctx.parent_tag() == Some("CONSTANT-REFERENCE")
                    && ctx.grandparent_tag() == Some("INIT-VALUE") =>
            {
                if signal.init_const_ref.is_none() {
                    signal.init_const_ref = Some(text.to_string());
                }
            }
            Kind::BaseTypeRef if ctx.has_ancestor("NETWORK-REPRESENTATION-PROPS") => {
                if signal.base_type_ref.is_none() {
                    signal.base_type_ref = Some(text.to_string());
                }
            }
            Kind::SystemSignalRef if ctx.direct() => {
                signal.system_signal_ref = Some(text.to_string())
            }
            Kind::L2 if ctx.tail.len() == 1 && ctx.parent_tag() == Some("DESC") => {
                if signal.comment.is_none() {
                    signal.comment = Some(normalise_comment(text));
                }
            }
            Kind::L2 | Kind::L4 if ctx.tail.len() == 1 && ctx.parent_tag() == Some("LONG-NAME") => {
                if signal.long_name.is_none() {
                    signal.long_name = Some(normalise_comment(text));
                }
            }
            _ => {}
        },
        Rec::SystemSignal(signal) => match ctx.kind {
            Kind::L2 if ctx.parent_tag() == Some("DESC") => {
                if signal.comment.is_none() {
                    signal.comment = Some(normalise_comment(text));
                }
            }
            Kind::L2 | Kind::L4 if ctx.tail.len() == 1 && ctx.parent_tag() == Some("LONG-NAME") => {
                if signal.long_name.is_none() {
                    signal.long_name = Some(normalise_comment(text));
                }
            }
            Kind::CompuMethodRef if ctx.has_ancestor("PHYSICAL-PROPS") => {
                if signal.compu_ref.is_none() {
                    signal.compu_ref = Some(text.to_string());
                }
            }
            Kind::DisplayName
                if ctx.parent_tag() == Some("UNIT") && ctx.has_ancestor("PHYSICAL-PROPS") =>
            {
                if signal.unit_display.is_none() {
                    signal.unit_display = Some(text.to_string());
                }
            }
            _ => {}
        },
        Rec::BaseType(base) => {
            if ctx.kind == Kind::BaseTypeEncoding && ctx.direct() {
                base.encoding = Some(text.to_string());
            }
        }
        Rec::Compu(compu) => match ctx.kind {
            Kind::Category if ctx.direct() => compu.category = Some(text.to_string()),
            Kind::UnitRef if ctx.direct() => compu.unit_ref = Some(text.to_string()),
            Kind::DisplayName if ctx.parent_tag() == Some("UNIT") => {
                compu.unit_display = Some(text.to_string())
            }
            Kind::EndScale => {
                let scale = std::mem::take(&mut compu.current);
                compu.scales.push(scale);
            }
            Kind::LowerLimit if ctx.has_ancestor("COMPU-SCALE") => {
                compu.current.lower = Some(text.to_string())
            }
            Kind::UpperLimit if ctx.has_ancestor("COMPU-SCALE") => {
                compu.current.upper = Some(text.to_string())
            }
            Kind::Vt if ctx.parent_tag() == Some("COMPU-CONST") => {
                compu.current.vt = Some(text.to_string())
            }
            Kind::V if ctx.parent_tag() == Some("COMPU-NUMERATOR") => {
                compu.current.numerators.push(text.to_string())
            }
            Kind::V if ctx.parent_tag() == Some("COMPU-DENOMINATOR") => {
                compu.current.denominators.push(text.to_string())
            }
            _ => {}
        },
        Rec::Unit(unit) => {
            if ctx.kind == Kind::DisplayName && ctx.direct() {
                unit.display = Some(text.to_string());
            }
        }
        Rec::Group(group) => {
            if ctx.kind == Kind::SystemSignalRef {
                group.signals.push(last_segment(text).to_string());
            }
        }
        Rec::E2e(e2e) => match ctx.kind {
            Kind::ProfileMarker if ctx.direct() => e2e.has_profile = true,
            Kind::Category if ctx.parent_tag() == Some("END-TO-END-PROFILE") => {
                e2e.category = Some(text.to_string())
            }
            Kind::DataId if ctx.has_ancestor("END-TO-END-PROFILE") => {
                if e2e.data_id.is_none() {
                    e2e.data_id = Some(text.to_string());
                }
            }
            Kind::CrcOffset if ctx.parent_tag() == Some("END-TO-END-PROFILE") => {
                e2e.crc = Some(text.to_string())
            }
            Kind::CounterOffset if ctx.parent_tag() == Some("END-TO-END-PROFILE") => {
                e2e.counter = Some(text.to_string())
            }
            Kind::DataIdMode if ctx.parent_tag() == Some("END-TO-END-PROFILE") => {
                e2e.mode = Some(text.to_string())
            }
            Kind::TargetRef => e2e.targets.push(last_segment(text).to_string()),
            _ => {}
        },
        Rec::Constant(constant) => {
            if ctx.kind == Kind::Value
                && ctx.parent_tag() == Some("NUMERICAL-VALUE-SPECIFICATION")
                && ctx.grandparent_tag() == Some("VALUE-SPEC")
                && constant.value.is_none()
            {
                constant.value = Some(text.to_string());
            }
        }
    }
}

fn scale_limits(scale: &Scale, warnings: &mut Vec<String>) -> (Option<Num>, Option<Num>) {
    let lower = scale
        .lower
        .as_deref()
        .and_then(|text| parse_scale_limit(text, "LOWER-LIMIT", warnings));
    let upper = scale
        .upper
        .as_deref()
        .and_then(|text| parse_scale_limit(text, "UPPER-LIMIT", warnings));
    (lower, upper)
}

fn push_choice(choices: &mut Vec<(i64, String)>, value: i64, text: String) {
    match choices.iter_mut().find(|(existing, _)| *existing == value) {
        Some(entry) => entry.1 = text,
        None => choices.push((value, text)),
    }
}

fn texttable(scales: &[Scale], warnings: &mut Vec<String>) -> Vec<(i64, String)> {
    let mut choices = Vec::new();
    for scale in scales {
        let Some(vt) = &scale.vt else {
            continue;
        };
        let (lower, upper) = scale_limits(scale, warnings);
        let (Some(lower), Some(upper)) = (lower, upper) else {
            push_warning(warnings, format!("值表 {vt} 缺少上下界，已跳过"));
            continue;
        };
        if lower.as_f64() != upper.as_f64() {
            push_warning(warnings, format!("值表 {vt} 的上下界不相等，已跳过"));
            continue;
        }
        let Num::Int(value) = lower else {
            push_warning(warnings, format!("值表 {vt} 的键不是整数，已跳过"));
            continue;
        };
        push_choice(&mut choices, value, vt.clone());
    }
    choices
}

fn linear_scale(scale: &Scale, warnings: &mut Vec<String>) -> (Option<f64>, Option<f64>, f64, f64) {
    let mut factor = 1.0;
    let mut offset = 0.0;
    if !scale.numerators.is_empty() || !scale.denominators.is_empty() {
        if scale.numerators.len() != 2 || scale.denominators.len() != 1 {
            push_warning(
                warnings,
                format!(
                    "线性缩放需要 2 个分子和 1 个分母，实际 {} / {}，按 1:0 处理",
                    scale.numerators.len(),
                    scale.denominators.len()
                ),
            );
        } else {
            let numerator0 = parse_float(&scale.numerators[0], "COMPU-NUMERATOR", warnings);
            let numerator1 = parse_float(&scale.numerators[1], "COMPU-NUMERATOR", warnings);
            let denominator = parse_float(&scale.denominators[0], "COMPU-DENOMINATOR", warnings);
            if let (Some(numerator0), Some(numerator1), Some(denominator)) =
                (numerator0, numerator1, denominator)
            {
                if denominator == 0.0 {
                    push_warning(warnings, "线性缩放的分母为 0，按 1:0 处理".to_string());
                } else {
                    factor = numerator1 / denominator;
                    offset = numerator0 / denominator;
                }
            }
        }
    }

    let (mut lower, mut upper) = scale_limits(scale, warnings);
    if let (Some(lower_value), Some(upper_value)) = (lower, upper) {
        if lower_value.as_f64() > upper_value.as_f64() {
            push_warning(warnings, "缩放区间的下界大于上界，已忽略".to_string());
            lower = None;
            upper = None;
        }
    }
    if factor <= 0.0 {
        push_warning(
            warnings,
            format!("缩放系数 {factor} 不是正数，解码结果可能异常"),
        );
    }

    let minimum = lower.map(|value| value.as_f64() * factor + offset);
    let maximum = upper.map(|value| value.as_f64() * factor + offset);
    (minimum, maximum, factor, offset)
}

fn linear(scales: &[Scale], warnings: &mut Vec<String>) -> (Option<f64>, Option<f64>, f64, f64) {
    let mut result = (None, None, 1.0, 0.0);
    for scale in scales {
        if result.0.is_some() || result.1.is_some() {
            push_warning(warnings, "线性缩放有多段区间，只保留最后一段".to_string());
        }
        result = linear_scale(scale, warnings);
    }
    result
}

fn scale_linear_and_texttable(
    scales: &[Scale],
    warnings: &mut Vec<String>,
) -> (Option<f64>, Option<f64>, f64, f64, Vec<(i64, String)>) {
    let mut minimum = None;
    let mut maximum = None;
    let mut factor = 1.0;
    let mut offset = 0.0;
    let mut choices = Vec::new();

    for scale in scales {
        if let Some(vt) = &scale.vt {
            let (lower, upper) = scale_limits(scale, warnings);
            let value = match (lower, upper) {
                (None, None) => {
                    push_warning(warnings, format!("值表 {vt} 缺少上下界，已跳过"));
                    continue;
                }
                (Some(lower), None) => lower,
                (None, Some(upper)) => upper,
                (Some(lower), Some(upper)) => {
                    if lower.as_f64() != upper.as_f64() {
                        push_warning(warnings, format!("值表 {vt} 的上下界不相等，已跳过"));
                        continue;
                    }
                    lower
                }
            };
            let Num::Int(value) = value else {
                push_warning(warnings, format!("值表 {vt} 的键不是整数，已跳过"));
                continue;
            };
            push_choice(&mut choices, value, vt.clone());
        } else {
            if minimum.is_some() || maximum.is_some() {
                push_warning(warnings, "线性缩放有多段区间，只保留最后一段".to_string());
            }
            let (min, max, scale_factor, scale_offset) = linear_scale(scale, warnings);
            minimum = min;
            maximum = max;
            factor = scale_factor;
            offset = scale_offset;
        }
    }

    (minimum, maximum, factor, offset, choices)
}

fn port_ecus(ports: &[String]) -> (Vec<String>, Vec<String>, bool) {
    let mut out_ecus: Vec<String> = Vec::new();
    let mut in_ecus: Vec<String> = Vec::new();
    let mut has_out = false;
    for port in ports {
        let is_out = port.contains("FramePort_Out");
        if is_out {
            has_out = true;
        }
        let Some(name) = ecu_from_port_path(port) else {
            continue;
        };
        let target = if is_out { &mut out_ecus } else { &mut in_ecus };
        if !target.contains(&name) {
            target.push(name);
        }
    }
    (out_ecus, in_ecus, has_out)
}

fn ecu_from_port_path(path: &str) -> Option<String> {
    let segments: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    for (index, segment) in segments.iter().enumerate() {
        if index + 1 >= segments.len() {
            break;
        }
        if segment.eq_ignore_ascii_case("ecuinstances") {
            return Some(segments[index + 1].to_string());
        }
    }
    None
}

fn normalise_channel(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

fn match_stem(name: &str, at: usize) -> Option<usize> {
    let rest = name.get(at..)?;
    let starts = |token: &str| {
        rest.as_bytes()
            .get(..token.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(token.as_bytes()))
    };
    let digits_at = |offset: usize| -> usize {
        rest.get(offset..)
            .map(|tail| {
                tail.chars()
                    .take_while(|character| character.is_ascii_digit())
                    .count()
            })
            .unwrap_or(0)
    };

    if starts("ZCU") {
        return Some(if starts("ZCUD") { 4 } else { 3 });
    }
    if starts("CHASSIS") {
        return Some(7);
    }
    if starts("CHAS") {
        return Some(4);
    }
    if starts("SAFETYCANFD") {
        let digits = digits_at(11);
        if digits > 0 {
            return Some(11 + digits);
        }
    }
    if starts("CANFD") {
        let digits = digits_at(5);
        if digits > 0 {
            return Some(5 + digits);
        }
    }
    if starts("ADREDUNDANCYCANFD") {
        return Some(17);
    }
    None
}

/// 在 `text` 的小写形式里找 `needle`，返回匹配起点在 `text` 中的字节位置。
/// 小写化可能改变长度（如 ẞ → ß），不能拿 lowered 的下标直接切原串。
fn find_lowercase(text: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let mut lowered = String::new();
    let mut origin = Vec::new();
    for (index, character) in text.char_indices() {
        for lower in character.to_lowercase() {
            for _ in 0..lower.len_utf8() {
                origin.push(index);
            }
            lowered.push(lower);
        }
    }
    lowered.find(needle).map(|position| origin[position])
}

/// 从帧名猜对端 ECU 前缀，与 Python 版 `_prefix_from_name` 等价。
fn prefix_from_name(name: &str, channels: &[String]) -> String {
    let mut prefix: Option<String> = None;
    for (index, _) in name.char_indices().skip(1) {
        if match_stem(name, index).is_some() {
            prefix = Some(name[..index].to_string());
            break;
        }
    }

    let mut prefix = match prefix {
        Some(prefix) => prefix,
        None => {
            let mut found = None;
            for channel in channels {
                let token = normalise_channel(channel);
                if token.is_empty() {
                    continue;
                }
                if let Some(position) = find_lowercase(name, &token) {
                    if position > 0 {
                        found = Some(name[..position].to_string());
                        break;
                    }
                }
            }
            match found {
                Some(prefix) => prefix,
                None => {
                    let mut end = 0;
                    let mut characters = name.chars().peekable();
                    if let Some(first) = characters.peek() {
                        if first.is_ascii_alphabetic() {
                            end = 1;
                            for character in characters.skip(1) {
                                if character.is_ascii_alphanumeric() {
                                    end += character.len_utf8();
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                    if end > 0 {
                        name[..end].to_string()
                    } else {
                        name.to_string()
                    }
                }
            }
        }
    };

    if let Some(position) = find_lowercase(&prefix, "toasdm") {
        prefix.truncate(position);
    }

    let mut trimmed = prefix.as_str();
    let digits = trimmed
        .chars()
        .rev()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits > 0 {
        let head = &trimmed[..trimmed.len() - digits];
        if head.len() >= 5 && head[head.len() - 5..].eq_ignore_ascii_case("frame") {
            trimmed = &head[..head.len() - 5];
        } else if head.len() >= 2 && head[head.len() - 2..].eq_ignore_ascii_case("fr") {
            trimmed = &head[..head.len() - 2];
        }
    }

    if trimmed.is_empty() {
        "UNKNOWN".to_string()
    } else {
        trimmed.to_string()
    }
}

const NODE_ALIASES: &[(&str, &str)] = &[
    ("bcm", "BCM"),
    ("rbcm", "RBCM"),
    ("rbcmad", "RBCM"),
    ("pscm", "PSCM"),
    ("pscm2b", "PSCM"),
    ("sccm", "SCCM"),
    ("scm", "SCM"),
    ("dhu", "DHU"),
    ("ihu", "IHU"),
    ("ihuhud", "IHU_HUD"),
    ("zcu", "ZCU"),
    ("zcud", "ZCU"),
    ("zcup", "ZCU_P"),
    ("pas", "PAS"),
    ("flr", "FLR"),
    ("fsrl", "FSRL"),
    ("fsrr", "FSRR"),
    ("sodl", "SODL"),
    ("sodr", "SODR"),
    ("ecm", "ECM"),
    ("dim", "DIM"),
    ("rasm", "RASM"),
    ("sas", "SAS"),
    ("clcp", "CLCP"),
    ("xcmxcu", "XCM_XCU"),
];

fn canonical_node(prefix: &str, ecu: &str) -> String {
    let lowered = prefix.to_lowercase();
    if lowered.starts_with("adcu") || lowered.starts_with("asdm") {
        return ecu.to_string();
    }
    if let Some((_, canonical)) = NODE_ALIASES.iter().find(|(alias, _)| *alias == lowered) {
        return (*canonical).to_string();
    }
    let cleaned: String = prefix
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect();
    if cleaned.is_empty() {
        "UNKNOWN".to_string()
    } else {
        cleaned.to_ascii_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const NETWORK: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0">
  <AR-PACKAGES>
    <AR-PACKAGE>
      <SHORT-NAME>Communication</SHORT-NAME>
      <AR-PACKAGES>
        <AR-PACKAGE>
          <SHORT-NAME>Clusters</SHORT-NAME>
          <ELEMENTS>
            <CAN-CLUSTER>
              <SHORT-NAME>ClusterA</SHORT-NAME>
              <CAN-CLUSTER-VARIANTS>
                <CAN-CLUSTER-CONDITIONAL>
                  <PHYSICAL-CHANNELS>
                    <CAN-PHYSICAL-CHANNEL>
                      <SHORT-NAME>ChanA</SHORT-NAME>
                      <FRAME-TRIGGERINGS>
                        <CAN-FRAME-TRIGGERING>
                          <SHORT-NAME>TrigOut</SHORT-NAME>
                          <FRAME-PORT-REFS>
                            <FRAME-PORT-REF DEST="FRAME-PORT">/EcuInstances/EcuA/ChanA/FramePort_Out</FRAME-PORT-REF>
                          </FRAME-PORT-REFS>
                          <FRAME-REF DEST="CAN-FRAME">/Communication/Frame/FrameOut</FRAME-REF>
                          <CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE>
                          <CAN-FD-FRAME-SUPPORT>true</CAN-FD-FRAME-SUPPORT>
                          <CAN-FRAME-TX-BEHAVIOR>CAN-FD</CAN-FRAME-TX-BEHAVIOR>
                          <IDENTIFIER>291</IDENTIFIER>
                        </CAN-FRAME-TRIGGERING>
                        <CAN-FRAME-TRIGGERING>
                          <SHORT-NAME>TrigIn</SHORT-NAME>
                          <FRAME-PORT-REFS>
                            <FRAME-PORT-REF DEST="FRAME-PORT">/EcuInstances/EcuA/ChanA/FramePort_In</FRAME-PORT-REF>
                          </FRAME-PORT-REFS>
                          <FRAME-REF DEST="CAN-FRAME">/Communication/Frame/FrameIn</FRAME-REF>
                          <CAN-ADDRESSING-MODE>EXTENDED</CAN-ADDRESSING-MODE>
                          <CAN-FD-FRAME-SUPPORT>false</CAN-FD-FRAME-SUPPORT>
                          <IDENTIFIER>1024</IDENTIFIER>
                        </CAN-FRAME-TRIGGERING>
                      </FRAME-TRIGGERINGS>
                    </CAN-PHYSICAL-CHANNEL>
                  </PHYSICAL-CHANNELS>
                </CAN-CLUSTER-CONDITIONAL>
              </CAN-CLUSTER-VARIANTS>
            </CAN-CLUSTER>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Frame</SHORT-NAME>
          <ELEMENTS>
            <CAN-FRAME>
              <SHORT-NAME>FrameOut</SHORT-NAME>
              <DESC><L-2 L="EN">outgoing frame</L-2></DESC>
              <FRAME-LENGTH>8</FRAME-LENGTH>
              <PDU-TO-FRAME-MAPPINGS>
                <PDU-TO-FRAME-MAPPING>
                  <SHORT-NAME>MapOut</SHORT-NAME>
                  <PDU-REF DEST="I-SIGNAL-I-PDU">/Communication/Pdu/PduOut</PDU-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>0</START-POSITION>
                </PDU-TO-FRAME-MAPPING>
              </PDU-TO-FRAME-MAPPINGS>
            </CAN-FRAME>
            <CAN-FRAME>
              <SHORT-NAME>FrameIn</SHORT-NAME>
              <FRAME-LENGTH>4</FRAME-LENGTH>
            </CAN-FRAME>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Pdu</SHORT-NAME>
          <ELEMENTS>
            <I-SIGNAL-I-PDU>
              <SHORT-NAME>PduOut</SHORT-NAME>
              <LENGTH>8</LENGTH>
              <UNUSED-BIT-PATTERN>0</UNUSED-BIT-PATTERN>
              <I-PDU-TIMING-SPECIFICATIONS>
                <I-PDU-TIMING>
                  <TRANSMISSION-MODE-DECLARATION>
                    <TRANSMISSION-MODE-TRUE-TIMING>
                      <CYCLIC-TIMING>
                        <TIME-PERIOD><VALUE>0.02</VALUE></TIME-PERIOD>
                      </CYCLIC-TIMING>
                    </TRANSMISSION-MODE-TRUE-TIMING>
                  </TRANSMISSION-MODE-DECLARATION>
                </I-PDU-TIMING>
              </I-PDU-TIMING-SPECIFICATIONS>
              <I-SIGNAL-TO-PDU-MAPPINGS>
                <I-SIGNAL-TO-I-PDU-MAPPING>
                  <SHORT-NAME>MapCounter</SHORT-NAME>
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isCounter_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>0</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
                <I-SIGNAL-TO-I-PDU-MAPPING>
                  <SHORT-NAME>MapTemp</SHORT-NAME>
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isTemp_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-FIRST</PACKING-BYTE-ORDER>
                  <START-POSITION>15</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
                <I-SIGNAL-TO-I-PDU-MAPPING>
                  <SHORT-NAME>MapMode</SHORT-NAME>
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isMode_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>16</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
              </I-SIGNAL-TO-PDU-MAPPINGS>
            </I-SIGNAL-I-PDU>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>ISignal</SHORT-NAME>
          <ELEMENTS>
            <I-SIGNAL>
              <SHORT-NAME>isCounter_1</SHORT-NAME>
              <INIT-VALUE>
                <NUMERICAL-VALUE-SPECIFICATION><VALUE>3</VALUE></NUMERICAL-VALUE-SPECIFICATION>
              </INIT-VALUE>
              <LENGTH>8</LENGTH>
              <NETWORK-REPRESENTATION-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <BASE-TYPE-REF DEST="SW-BASE-TYPE">/BaseTypes/UInt8_1</BASE-TYPE-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </NETWORK-REPRESENTATION-PROPS>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Counter</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
            <I-SIGNAL>
              <SHORT-NAME>isTemp_1</SHORT-NAME>
              <LENGTH>8</LENGTH>
              <NETWORK-REPRESENTATION-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <BASE-TYPE-REF DEST="SW-BASE-TYPE">/BaseTypes/SInt8_1</BASE-TYPE-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </NETWORK-REPRESENTATION-PROPS>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Temp</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
            <I-SIGNAL>
              <SHORT-NAME>isMode_1</SHORT-NAME>
              <INIT-VALUE>
                <CONSTANT-REFERENCE>
                  <CONSTANT-REF DEST="CONSTANT-SPECIFICATION">/Constants/ModeInit</CONSTANT-REF>
                </CONSTANT-REFERENCE>
              </INIT-VALUE>
              <LENGTH>4</LENGTH>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Mode</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Signal</SHORT-NAME>
          <ELEMENTS>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>Counter</SHORT-NAME>
              <DESC><L-2 L="EN">counter signal</L-2></DESC>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>Temp</SHORT-NAME>
              <PHYSICAL-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <COMPU-METHOD-REF DEST="COMPU-METHOD">/CompuMethods/Temp_1</COMPU-METHOD-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </PHYSICAL-PROPS>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>Mode</SHORT-NAME>
              <PHYSICAL-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <COMPU-METHOD-REF DEST="COMPU-METHOD">/CompuMethods/Mode_1</COMPU-METHOD-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </PHYSICAL-PROPS>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL-GROUP>
              <SHORT-NAME>GroupA</SHORT-NAME>
              <SYSTEM-SIGNAL-REFS>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Counter</SYSTEM-SIGNAL-REF>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Temp</SYSTEM-SIGNAL-REF>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/Mode</SYSTEM-SIGNAL-REF>
              </SYSTEM-SIGNAL-REFS>
            </SYSTEM-SIGNAL-GROUP>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Protection</SHORT-NAME>
          <ELEMENTS>
            <END-TO-END-PROTECTION>
              <SHORT-NAME>GroupAProtection</SHORT-NAME>
              <END-TO-END-PROFILE>
                <CATEGORY>PROFILE_1</CATEGORY>
                <DATA-IDS><DATA-ID>4660</DATA-ID></DATA-IDS>
                <DATA-ID-MODE>2</DATA-ID-MODE>
                <CRC-OFFSET>0</CRC-OFFSET>
                <COUNTER-OFFSET>8</COUNTER-OFFSET>
              </END-TO-END-PROFILE>
              <END-TO-END-PROTECTION-VARIABLE-PROTOTYPES>
                <END-TO-END-PROTECTION-VARIABLE-PROTOTYPE>
                  <RECEIVER-IREFS>
                    <RECEIVER-IREF>
                      <TARGET-DATA-PROTOTYPE-REF DEST="VARIABLE-DATA-PROTOTYPE">/PortInterfaces/GroupA/GroupA</TARGET-DATA-PROTOTYPE-REF>
                    </RECEIVER-IREF>
                  </RECEIVER-IREFS>
                </END-TO-END-PROTECTION-VARIABLE-PROTOTYPE>
              </END-TO-END-PROTECTION-VARIABLE-PROTOTYPES>
            </END-TO-END-PROTECTION>
          </ELEMENTS>
        </AR-PACKAGE>
      </AR-PACKAGES>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>BaseTypes</SHORT-NAME>
      <ELEMENTS>
        <SW-BASE-TYPE>
          <SHORT-NAME>UInt8_1</SHORT-NAME>
          <BASE-TYPE-SIZE>8</BASE-TYPE-SIZE>
          <BASE-TYPE-ENCODING>NONE</BASE-TYPE-ENCODING>
        </SW-BASE-TYPE>
        <SW-BASE-TYPE>
          <SHORT-NAME>SInt8_1</SHORT-NAME>
          <BASE-TYPE-SIZE>8</BASE-TYPE-SIZE>
          <BASE-TYPE-ENCODING>2C</BASE-TYPE-ENCODING>
        </SW-BASE-TYPE>
      </ELEMENTS>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>CompuMethods</SHORT-NAME>
      <ELEMENTS>
        <COMPU-METHOD>
          <SHORT-NAME>Temp_1</SHORT-NAME>
          <CATEGORY>LINEAR</CATEGORY>
          <UNIT-REF DEST="UNIT">/Units/DegC_1</UNIT-REF>
          <COMPU-INTERNAL-TO-PHYS>
            <COMPU-SCALES>
              <COMPU-SCALE>
                <LOWER-LIMIT INTERVAL-TYPE="CLOSED">0</LOWER-LIMIT>
                <UPPER-LIMIT INTERVAL-TYPE="CLOSED">255</UPPER-LIMIT>
                <COMPU-RATIONAL-COEFFS>
                  <COMPU-NUMERATOR><V>-40</V><V>0.5</V></COMPU-NUMERATOR>
                  <COMPU-DENOMINATOR><V>1</V></COMPU-DENOMINATOR>
                </COMPU-RATIONAL-COEFFS>
              </COMPU-SCALE>
            </COMPU-SCALES>
          </COMPU-INTERNAL-TO-PHYS>
        </COMPU-METHOD>
        <COMPU-METHOD>
          <SHORT-NAME>Mode_1</SHORT-NAME>
          <CATEGORY>TEXTTABLE</CATEGORY>
          <COMPU-INTERNAL-TO-PHYS>
            <COMPU-SCALES>
              <COMPU-SCALE>
                <LOWER-LIMIT INTERVAL-TYPE="CLOSED">0</LOWER-LIMIT>
                <UPPER-LIMIT INTERVAL-TYPE="CLOSED">0</UPPER-LIMIT>
                <COMPU-CONST><VT>Off</VT></COMPU-CONST>
              </COMPU-SCALE>
              <COMPU-SCALE>
                <LOWER-LIMIT INTERVAL-TYPE="CLOSED">1</LOWER-LIMIT>
                <UPPER-LIMIT INTERVAL-TYPE="CLOSED">1</UPPER-LIMIT>
                <COMPU-CONST><VT>On</VT></COMPU-CONST>
              </COMPU-SCALE>
            </COMPU-SCALES>
          </COMPU-INTERNAL-TO-PHYS>
        </COMPU-METHOD>
      </ELEMENTS>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>Units</SHORT-NAME>
      <ELEMENTS>
        <UNIT>
          <SHORT-NAME>DegC_1</SHORT-NAME>
          <DISPLAY-NAME>degC</DISPLAY-NAME>
        </UNIT>
      </ELEMENTS>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>EcuInstances</SHORT-NAME>
      <ELEMENTS>
        <ECU-INSTANCE>
          <SHORT-NAME>EcuA</SHORT-NAME>
        </ECU-INSTANCE>
      </ELEMENTS>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>Constants</SHORT-NAME>
      <ELEMENTS>
        <CONSTANT-SPECIFICATION>
          <SHORT-NAME>ModeInit</SHORT-NAME>
          <VALUE-SPEC>
            <NUMERICAL-VALUE-SPECIFICATION><VALUE>1</VALUE></NUMERICAL-VALUE-SPECIFICATION>
          </VALUE-SPEC>
        </CONSTANT-SPECIFICATION>
      </ELEMENTS>
    </AR-PACKAGE>
  </AR-PACKAGES>
</AUTOSAR>
"#;

    fn parse_text(text: &str) -> ArxmlDatabase {
        parse(Cursor::new(text.as_bytes())).expect("解析 ARXML")
    }

    #[test]
    fn reads_channels_frames_and_directions() {
        let database = parse_text(NETWORK);
        let network = &database.network;

        assert_eq!(network.ecu, "EcuA");
        assert_eq!(network.channels, vec!["ChanA".to_string()]);
        assert_eq!(network.nodes[0], "EcuA");
        assert_eq!(network.frames.len(), 2);

        let out = &network.frames[0];
        assert_eq!(out.name, "FrameOut");
        assert_eq!(out.channel, "ChanA");
        assert_eq!(out.frame_id, 291);
        assert!(!out.is_extended);
        assert!(out.is_fd);
        assert_eq!(out.length, 8);
        assert_eq!(out.direction, "tx");
        assert_eq!(out.sender, "EcuA");
        assert!(out.receivers.is_empty());

        let incoming = &network.frames[1];
        assert_eq!(incoming.name, "FrameIn");
        assert_eq!(incoming.frame_id, 1024);
        assert!(incoming.is_extended);
        assert!(!incoming.is_fd);
        assert_eq!(incoming.direction, "rx");
        assert_eq!(incoming.sender, "FRAMEIN");
        assert_eq!(incoming.receivers, vec!["EcuA".to_string()]);
    }

    #[test]
    fn reads_signals_like_cantools() {
        let database = parse_text(NETWORK);
        assert_eq!(database.messages.len(), 2);

        let message = &database.messages[0];
        assert_eq!(message.name, "FrameOut");
        assert_eq!(message.frame_id, 291);
        assert!(!message.is_extended);
        assert!(message.is_fd);
        assert_eq!(message.length, 8);
        assert_eq!(message.cycle_time, Some(20));
        assert_eq!(message.unused_bit_pattern, 0);
        assert_eq!(message.comment.as_deref(), Some("outgoing frame"));

        // 信号名取 I-SIGNAL 的 SHORT-NAME，并按 start_bit() 稳定排序
        let names: Vec<&str> = message
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["isCounter_1", "isTemp_1", "isMode_1"]);

        let counter = &message.signals[0];
        assert_eq!(counter.start, 0);
        assert_eq!(counter.length, 8);
        assert_eq!(counter.byte_order, ByteOrder::LittleEndian);
        assert!(!counter.is_signed);
        assert_eq!(counter.scale, 1.0);
        assert_eq!(counter.offset, 0.0);
        assert_eq!(counter.comment.as_deref(), Some("counter signal"));
        assert_eq!(counter.raw_initial, Some(3.0));
        assert_eq!(counter.initial, Some(3.0));

        let temp = &message.signals[1];
        assert_eq!(temp.start, 15);
        assert_eq!(temp.byte_order, ByteOrder::BigEndian);
        assert!(temp.is_signed);
        assert_eq!(temp.scale, 0.5);
        assert_eq!(temp.offset, -40.0);
        assert_eq!(temp.minimum, Some(-40.0));
        assert_eq!(temp.maximum, Some(87.5));
        assert_eq!(temp.unit.as_deref(), Some("degC"));

        let mode = &message.signals[2];
        assert_eq!(mode.start, 16);
        assert_eq!(mode.length, 4);
        assert_eq!(
            mode.choices,
            vec![(0, "Off".to_string()), (1, "On".to_string())]
        );
        assert_eq!(mode.raw_initial, Some(1.0));
        // 初值命中值表，cantools 给的是命名值，界面取不到数值
        assert_eq!(mode.initial, None);

        let without_pdu = &database.messages[1];
        assert_eq!(without_pdu.name, "FrameIn");
        assert!(without_pdu.signals.is_empty());
        assert_eq!(without_pdu.unused_bit_pattern, 0xff);
    }

    #[test]
    fn reads_i_signal_desc_and_long_name() {
        let text = NETWORK
            .replace(
                "<SHORT-NAME>isTemp_1</SHORT-NAME>",
                "<SHORT-NAME>isTemp_1</SHORT-NAME>\
                 <DESC><L-2 L=\"EN\">i-signal desc</L-2></DESC>\
                 <LONG-NAME><L-4>Temperature Long</L-4></LONG-NAME>",
            )
            .replace(
                "<SHORT-NAME>isMode_1</SHORT-NAME>",
                "<SHORT-NAME>isMode_1</SHORT-NAME>\
                 <LONG-NAME><L-4>Mode Long</L-4></LONG-NAME>",
            );
        let database = parse_text(&text);
        let message = &database.messages[0];
        let signal = |name: &str| {
            message
                .signals
                .iter()
                .find(|signal| signal.name == name)
                .expect("信号应存在")
        };

        // I-SIGNAL 的 DESC 优先，LONG-NAME 另起一行拼在后面。
        assert_eq!(
            signal("isTemp_1").comment.as_deref(),
            Some("i-signal desc\nTemperature Long")
        );
        // 没有 DESC 时 LONG-NAME 单独当注释。
        assert_eq!(signal("isMode_1").comment.as_deref(), Some("Mode Long"));
        // I-SIGNAL 没写 DESC 时仍回退到 SYSTEM-SIGNAL 的 DESC。
        assert_eq!(
            signal("isCounter_1").comment.as_deref(),
            Some("counter signal")
        );
    }

    #[test]
    fn reads_end_to_end_protections() {
        let database = parse_text(NETWORK);
        assert_eq!(database.network.e2e.len(), 1);

        let protection = &database.network.e2e[0];
        assert_eq!(protection.name, "GroupAProtection");
        assert_eq!(protection.profile, "1");
        assert_eq!(protection.data_id, 4660);
        assert_eq!(protection.crc_offset_bits, 0);
        assert_eq!(protection.counter_offset_bits, 8);
        assert_eq!(protection.data_id_mode, 2);
        assert_eq!(protection.group_name, "GroupA");
        assert_eq!(
            protection.signal_names,
            vec![
                "Counter".to_string(),
                "Temp".to_string(),
                "Mode".to_string()
            ]
        );
    }

    #[test]
    fn dangling_references_only_warn() {
        let text = NETWORK.replace(
            "/Communication/ISignal/isTemp_1",
            "/Communication/ISignal/isMissing_1",
        );
        let database = parse_text(&text);
        assert_eq!(database.messages.len(), 2);
        let message = &database.messages[0];
        let names: Vec<&str> = message
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["isCounter_1", "isMode_1"]);
        assert!(database
            .warnings
            .iter()
            .any(|warning| warning.contains("isMissing_1")));
    }

    #[test]
    fn parses_arxml_numbers_like_cantools() {
        assert_eq!(parse_number_string("0x1A", false), Ok(Num::Int(26)));
        assert_eq!(parse_number_string("012", false), Ok(Num::Int(10)));
        assert_eq!(parse_number_string("true", false), Ok(Num::Int(1)));
        assert_eq!(parse_number_string("123.0", false), Ok(Num::Int(123)));
        assert_eq!(parse_number_string("-40", true), Ok(Num::Int(-40)));
        assert_eq!(parse_number_string("0.5", true), Ok(Num::Float(0.5)));
        assert!(parse_number_string("1.5", false).is_err());
        assert!(parse_number_string("abc", true).is_err());
    }

    #[test]
    fn guesses_peer_prefixes_like_python() {
        assert_eq!(prefix_from_name("BcmChasCANFD1Fr04", &[]), "Bcm");
        assert_eq!(prefix_from_name("PscmZCUCANFD1Fr34", &[]), "Pscm");
        assert_eq!(prefix_from_name("AdcuZCUCANFD1Fr34", &[]), "Adcu");
        assert_eq!(prefix_from_name("PlainFrame12", &[]), "Plain");
        assert_eq!(prefix_from_name("SomethingToAsdmFr03", &[]), "Something");
        assert_eq!(prefix_from_name("Fr12", &[]), "UNKNOWN");
        assert_eq!(
            prefix_from_name("NodeChanAFr01", &["Chan A".to_string()]),
            "Node"
        );
    }

    #[test]
    fn guesses_peer_prefixes_with_non_ascii_names() {
        assert_eq!(prefix_from_name("😀ZCU1", &[]), "😀");
        assert_eq!(prefix_from_name("中文ZCUFr01", &[]), "中文");
        assert_eq!(prefix_from_name("ẞtoasdmXYZ", &[]), "ẞ");
        assert_eq!(prefix_from_name("ẞCHAN", &["CHAN".to_string()]), "ẞ");
    }

    #[test]
    fn canonicalises_node_names() {
        assert_eq!(canonical_node("Bcm", "EcuA"), "BCM");
        assert_eq!(canonical_node("rbcmad", "EcuA"), "RBCM");
        assert_eq!(canonical_node("Adcu", "EcuA"), "EcuA");
        assert_eq!(canonical_node("asdm", "EcuA"), "EcuA");
        assert_eq!(canonical_node("Some-Node", "EcuA"), "SOMENODE");
    }
}
