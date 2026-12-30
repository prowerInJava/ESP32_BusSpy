//! CAN 数据库（DBC / ARXML / KCD / SYM）运行时加载、索引与信号编解码。
//!
//! 与 Python 版 `core/database.py` 逐条对齐：同样的 `(通道, frame_id, 扩展位)` 键、
//! 同样的 ARXML→DBC 信号定义回退、同样的节点角色与方向判断、同样的 E2E 组匹配。
//! 与 Python 版的差别：缓存只存解析结果（对齐 DBC 每次现算）；KCD / SYM 与 DBC 走
//! 同一条加载路径，只有 ARXML 额外带通道、方向与 E2E 元数据。

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::arxml::ArxmlNetwork;
use crate::codec::{MessageCodec, SignalValues};
use crate::dbc::{self, DbcMessage, DbcSignal};
use crate::dbc_align::{self, DbcBus};
use crate::dbcache;
use crate::e2e::{normalise_profile, E2EConfig, E2EGroup, E2ESignal};

static NEXT_DB_ID: AtomicU64 = AtomicU64::new(1);

fn next_db_id() -> u64 {
    NEXT_DB_ID.fetch_add(1, Ordering::Relaxed)
}

/// 一份数据库的解析快照：工程目录靠它脱离原始 ARXML / DBC 运行。
///
/// 存的是「解析 + DBC 对齐」跑完后的状态，所以重新打开工程时不需要原始文件，
/// 也不需要再跑一遍对齐。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DatabaseSnapshot {
    /// 原始数据库格式：`dbc` / `arxml` / `kcd` / `sym`。
    pub kind: String,
    /// 解析结果自带的报文定义；ARXML 只含本 ECU extract 的那部分。
    pub messages: Vec<DbcMessage>,
    pub warnings: Vec<String>,
    /// 已完成 DBC 对齐的网络；非 ARXML 为空。
    pub network: Option<ArxmlNetwork>,
    /// 对齐用到的各总线 DBC 解析结果。
    pub buses: Vec<(String, dbc::Dbc)>,
}

/// 一条信号的静态定义，供界面树与发送面板用。
#[derive(Debug, Clone, PartialEq)]
pub struct SignalInfo {
    pub name: String,
    pub start_bit: u32,
    pub length: u32,
    pub byte_order: String,
    pub is_signed: bool,
    pub factor: f64,
    pub offset: f64,
    pub unit: String,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub comment: String,
    pub choices: Vec<(i64, String)>,
    pub is_multiplexer: bool,
    pub is_multiplexed: bool,
    pub mux_value: i64,
    /// `GenSigStartValue` / `INITIAL-VALUE`。
    pub initial: Option<f64>,
}

impl SignalInfo {
    pub fn range_text(&self) -> String {
        match (self.minimum, self.maximum) {
            (None, None) => String::new(),
            (minimum, maximum) => format!("{} ~ {}", bound_text(minimum), bound_text(maximum)),
        }
    }
}

fn bound_text(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:?}"),
        None => "None".to_string(),
    }
}

/// 一条报文的静态定义。
#[derive(Debug, Clone)]
pub struct MessageInfo {
    pub name: String,
    pub frame_id: i64,
    pub length: usize,
    pub is_extended: bool,
    pub is_fd: bool,
    pub cycle_ms: Option<f64>,
    pub senders: Vec<String>,
    pub comment: String,
    pub signals: Vec<SignalInfo>,
    /// ARXML 路由元数据；DBC 条目保持默认。
    pub channel: Option<String>,
    /// 相对本 ECU extract 的方向：`tx` / `rx` / `both`。
    pub direction: String,
    pub sender: String,
    pub receivers: Vec<String>,
    /// 物理端点，不是 ARXML 通道。
    pub chn: u32,
    db_id: u64,
}

impl MessageInfo {
    pub fn id_text(&self) -> String {
        if self.is_extended {
            format!("{:08X}x", self.frame_id)
        } else {
            format!("{:03X}", self.frame_id)
        }
    }

    /// DBC 只有发送方列表，ARXML 才有权威发送方。
    pub fn sender_name(&self) -> String {
        if !self.sender.is_empty() {
            return self.sender.clone();
        }
        self.senders.first().cloned().unwrap_or_default()
    }

    /// 所属数据库实例编号。
    pub fn db_id(&self) -> u64 {
        self.db_id
    }
}

/// 一条报文的编解码定义：信号来自哪份解析结果，编解码器就按哪份建。
struct Definition {
    message: DbcMessage,
    codec: MessageCodec,
}

impl Definition {
    fn new(message: DbcMessage) -> Self {
        let codec = MessageCodec::new(&message);
        Self { message, codec }
    }
}

/// 待入库的一条报文：键、静态定义、信号定义来源、填充值覆盖编码器。
struct Pending {
    key: (Option<String>, i64, bool),
    info: MessageInfo,
    source: Option<usize>,
    encode_override: Option<MessageCodec>,
}

fn dedup_choices(choices: &[(i64, String)]) -> Vec<(i64, String)> {
    let mut out: Vec<(i64, String)> = Vec::with_capacity(choices.len());
    for (value, text) in choices {
        match out.iter_mut().find(|(existing, _)| existing == value) {
            Some(slot) => slot.1 = text.clone(),
            None => out.push((*value, text.clone())),
        }
    }
    out
}

/// Python `_signal_info`：注意三个复用字段在 Python 版里根本没赋值，保持默认。
fn signal_info(signal: &DbcSignal) -> SignalInfo {
    SignalInfo {
        name: signal.name.clone(),
        start_bit: signal.start,
        length: signal.length,
        byte_order: signal.byte_order.as_str().to_string(),
        is_signed: signal.is_signed,
        factor: if signal.scale == 0.0 {
            1.0
        } else {
            signal.scale
        },
        offset: signal.offset,
        unit: signal.unit.clone().unwrap_or_default(),
        minimum: signal.minimum,
        maximum: signal.maximum,
        comment: signal.comment.clone().unwrap_or_default(),
        choices: dedup_choices(&signal.choices),
        is_multiplexer: false,
        is_multiplexed: false,
        mux_value: 0,
        initial: signal.initial,
    }
}

fn message_info_from_dbc(message: &DbcMessage, chn: u32, db_id: u64) -> MessageInfo {
    let mut receivers = message.receivers();
    receivers.retain(|node| node != "Vector__XXX");
    MessageInfo {
        name: message.name.clone(),
        frame_id: i64::from(message.frame_id),
        length: message.length,
        is_extended: message.is_extended,
        is_fd: message.is_fd,
        cycle_ms: message.cycle_time.map(|value| value as f64),
        senders: message.senders.clone(),
        comment: message.comment.clone().unwrap_or_default(),
        signals: message.signals.iter().map(signal_info).collect(),
        channel: None,
        direction: "both".to_string(),
        sender: String::new(),
        receivers,
        chn,
        db_id,
    }
}

/// E2E 信号名归一化：去掉前导 `is` 与尾部 `_数字`。
fn norm_e2e_name(name: &str) -> String {
    let mut value = name;
    if name.len() > 2 && name.starts_with("is") {
        let third = name.as_bytes()[2];
        if third.is_ascii_uppercase() {
            value = &name[2..];
        }
    }
    let bytes = value.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1].is_ascii_digit() {
        end -= 1;
    }
    if end > 0 && bytes[end - 1] == b'_' {
        value = &value[..end - 1];
    }
    value.to_string()
}

/// 把 ARXML 的 E2E 保护项落到已加载报文的信号名上。
fn e2e_configs_for(network: &ArxmlNetwork, messages: &[MessageInfo]) -> HashMap<String, E2EConfig> {
    // 每个报文的信号名只归一化一次：按保护项重扫全部信号是保护项数 × 信号总数次。
    let names_per_message: Vec<HashSet<String>> = messages
        .iter()
        .map(|info| {
            info.signals
                .iter()
                .map(|signal| norm_e2e_name(&signal.name))
                .collect()
        })
        .collect();

    let mut configs: HashMap<String, E2EConfig> = HashMap::new();
    for protection in &network.e2e {
        let group_names: HashSet<String> = if protection.signal_names.is_empty() {
            protection
                .targets
                .iter()
                .map(|name| norm_e2e_name(name))
                .collect()
        } else {
            protection
                .signal_names
                .iter()
                .map(|name| norm_e2e_name(name))
                .collect()
        };

        // 稳定排序取最大重叠：并列时保留报文列表里靠前的那条。
        let mut best: Option<(usize, usize)> = None;
        for (index, names) in names_per_message.iter().enumerate() {
            let overlap = group_names
                .iter()
                .filter(|name| names.contains(*name))
                .count();
            if overlap == 0 {
                continue;
            }
            if best.map(|(top, _)| overlap > top).unwrap_or(true) {
                best = Some((overlap, index));
            }
        }
        let Some((_, index)) = best else {
            continue;
        };

        let info = &messages[index];
        let wanted: HashSet<String> = protection
            .signal_names
            .iter()
            .map(|name| norm_e2e_name(name))
            .collect();
        // 保持报文里的信号顺序：legacy G 的 CRC 按报文顺序喂信号值。
        let mut signals = Vec::new();
        for signal in &info.signals {
            let normalised = norm_e2e_name(&signal.name);
            if !wanted.contains(&normalised) {
                continue;
            }
            let mut entry = E2ESignal::new(
                signal.name.clone(),
                signal.start_bit as usize,
                signal.length as usize,
                signal.byte_order.clone(),
            );
            entry.is_counter = normalised.ends_with("Cntr");
            signals.push(entry);
        }
        let crc = signals
            .iter()
            .find(|signal| norm_e2e_name(&signal.name).ends_with("Chks"))
            .cloned();
        let counter = signals
            .iter()
            .find(|signal| norm_e2e_name(&signal.name).ends_with("Cntr"))
            .cloned();
        if signals.is_empty() || crc.is_none() || counter.is_none() {
            continue;
        }

        let profile = if protection.profile.is_empty() {
            "G".to_string()
        } else {
            protection.profile.clone()
        };
        let standard = normalise_profile(&profile) != "G";
        let mut group = E2EGroup::new(
            protection.name.clone(),
            &profile,
            u32::try_from(protection.data_id).unwrap_or(0),
        );
        group.signals = signals;
        group.crc_signal = crc;
        group.counter_signal = counter;
        // AUTOSAR profile 的偏移相对帧起点；legacy G 用信号表。
        group.byte_offset = 0;
        group.data_length_bits = if standard { info.length * 8 } else { 0 };
        group.crc_offset_bits = protection.crc_offset_bits.max(0) as usize;
        group.counter_offset_bits = protection.counter_offset_bits.max(0) as usize;
        group.set_data_id_mode(protection.data_id_mode);

        match configs.get_mut(&info.name) {
            Some(config) => {
                config.groups.push(group);
                config.counters.push(0);
            }
            None => {
                configs.insert(
                    info.name.clone(),
                    E2EConfig::new(info.name.clone(), vec![group]),
                );
            }
        }
    }
    configs
}

/// 一个已加载的数据库文件。
///
/// 键是 `(通道, frame_id, 扩展位)` —— 同一数值 ID 的标准帧与扩展帧是两条不同报文。
pub struct CanDatabase {
    pub path: String,
    pub name: String,
    pub chn: u32,
    pub dbc_dir: Option<PathBuf>,
    pub extra_buses: Vec<String>,
    pub load_error: Option<String>,
    pub warnings: Vec<String>,
    pub network: Option<ArxmlNetwork>,
    pub active_channel: Option<String>,
    /// ARXML 通道名 → 硬件端点；未映射的通道不解码，但仍可手动发送。
    pub channel_map: Vec<(String, u32)>,
    pub simulated_nodes: BTreeSet<String>,
    pub monitored_nodes: BTreeSet<String>,
    pub e2e_configs: HashMap<String, E2EConfig>,

    db_id: u64,
    messages: Vec<MessageInfo>,
    index: HashMap<(Option<String>, i64, bool), usize>,
    by_name: HashMap<String, usize>,
    definitions: Vec<Definition>,
    /// 解析结果自身的按名索引（与 cantools `get_message_by_name` 一样后写覆盖）。
    own_by_name: HashMap<String, usize>,
    /// 解析结果自身的报文定义下标，按解析顺序；生成快照时用。
    own_definitions: Vec<usize>,
    /// 对齐用到的各总线 DBC；生成快照时用。
    aligned_buses: Vec<(String, dbc::Dbc)>,
    /// 原始数据库格式；生成快照时用。
    kind: String,
    /// 每条报文真正提供信号定义的解析结果下标。
    signal_sources: Vec<Option<usize>>,
    /// ARXML 声明的填充值与信号来源不一致时的编码器。
    encode_overrides: Vec<Option<MessageCodec>>,
    decode_warned: Cell<bool>,
    decode_warning: Cell<Option<String>>,
}

impl CanDatabase {
    pub fn new(path: impl Into<String>, chn: u32) -> Self {
        Self::with_align(path, chn, None, Vec::new())
    }

    pub fn with_align(
        path: impl Into<String>,
        chn: u32,
        dbc_dir: Option<PathBuf>,
        extra_buses: Vec<String>,
    ) -> Self {
        let path = path.into();
        let name = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        Self {
            path,
            name,
            chn,
            dbc_dir,
            extra_buses,
            load_error: None,
            warnings: Vec::new(),
            network: None,
            active_channel: None,
            channel_map: Vec::new(),
            simulated_nodes: BTreeSet::new(),
            monitored_nodes: BTreeSet::new(),
            e2e_configs: HashMap::new(),
            db_id: next_db_id(),
            messages: Vec::new(),
            index: HashMap::new(),
            by_name: HashMap::new(),
            definitions: Vec::new(),
            own_by_name: HashMap::new(),
            own_definitions: Vec::new(),
            aligned_buses: Vec::new(),
            kind: String::new(),
            signal_sources: Vec::new(),
            encode_overrides: Vec::new(),
            decode_warned: Cell::new(false),
            decode_warning: Cell::new(None),
        }
    }

    pub fn id(&self) -> u64 {
        self.db_id
    }

    pub fn channels(&self) -> Vec<String> {
        self.network
            .as_ref()
            .map(|network| network.channels.clone())
            .unwrap_or_default()
    }

    pub fn ecu(&self) -> Option<&str> {
        self.network.as_ref().map(|network| network.ecu.as_str())
    }

    pub fn messages(&self) -> &[MessageInfo] {
        &self.messages
    }

    pub fn mapped_channels(&self) -> Vec<String> {
        self.channels()
            .into_iter()
            .filter(|channel| self.channel_map.iter().any(|(name, _)| name == channel))
            .collect()
    }

    pub fn endpoint_for_channel(&self, channel: Option<&str>) -> Option<u32> {
        let channel = channel?;
        if self.network.is_none() {
            return None;
        }
        self.channel_map
            .iter()
            .find(|(name, _)| name == channel)
            .map(|(_, endpoint)| *endpoint)
    }

    pub fn channel_for_endpoint(&self, chn: Option<u32>) -> Option<String> {
        let chn = chn?;
        if self.network.is_none() {
            return None;
        }
        self.channel_map
            .iter()
            .find(|(_, endpoint)| *endpoint == chn)
            .map(|(channel, _)| channel.clone())
    }

    pub fn serves_endpoint(&self, chn: Option<u32>) -> bool {
        if self.network.is_none() {
            return chn.is_none() || self.chn == chn.unwrap_or(self.chn);
        }
        self.channel_for_endpoint(chn).is_some()
    }

    /// 绑定 ARXML 通道与硬件端点，一个端点只服务一条通道。
    ///
    /// 未映射的通道不解码，但仍可手动发送。重复端点（只可能来自手改的工程文件）
    /// 保留第一条绑定。
    pub fn set_channel_map(&mut self, mapping: &[(String, u32)]) {
        let channels = self.channels();
        let mut wanted: Vec<(String, u32)> = Vec::new();
        for (channel, endpoint) in mapping {
            if !channels.contains(channel) {
                continue;
            }
            if wanted.iter().any(|(_, value)| value == endpoint) {
                continue;
            }
            wanted.push((channel.clone(), *endpoint));
        }
        self.channel_map = wanted;
        let fallback = self.chn;
        let map = &self.channel_map;
        for info in &mut self.messages {
            info.chn = map
                .iter()
                .find(|(channel, _)| Some(channel.as_str()) == info.channel.as_deref())
                .map(|(_, endpoint)| *endpoint)
                .unwrap_or(fallback);
        }
    }

    /// 解析数据库。
    pub fn load(&mut self, progress: impl FnMut(&str)) -> bool {
        self.load_inner(None, progress)
    }

    /// 解析数据库，优先读默认缓存目录里的解析缓存。
    pub fn load_with_cache(&mut self, progress: impl FnMut(&str)) -> bool {
        self.load_inner(Some(&dbcache::default_dir()), progress)
    }

    /// 解析数据库，优先读指定目录里的解析缓存。
    pub fn load_with_cache_in(&mut self, dir: &Path, progress: impl FnMut(&str)) -> bool {
        self.load_inner(Some(dir), progress)
    }

    /// 生成解析快照；没加载成功的数据库没有快照。
    pub fn snapshot(&self) -> Option<DatabaseSnapshot> {
        if self.load_error.is_some() || self.kind.is_empty() {
            return None;
        }
        Some(DatabaseSnapshot {
            kind: self.kind.clone(),
            messages: self
                .own_definitions
                .iter()
                .map(|&index| self.definitions[index].message.clone())
                .collect(),
            warnings: self.warnings.clone(),
            network: self.network.clone(),
            buses: self.aligned_buses.clone(),
        })
    }

    /// 直接用快照重建索引，不再碰原始数据库文件。
    pub fn load_snapshot(&mut self, snapshot: DatabaseSnapshot) -> bool {
        self.kind = snapshot.kind;
        self.warnings = snapshot.warnings;
        match snapshot.network {
            Some(network) => {
                self.active_channel = network.channels.first().cloned();
                self.simulated_nodes = if network.ecu.is_empty() {
                    BTreeSet::new()
                } else {
                    BTreeSet::from([network.ecu.clone()])
                };
                self.network = Some(network);
                self.aligned_buses = snapshot.buses.clone();
                self.push_definitions(&snapshot.messages);
                let buses: HashMap<String, DbcBus> = snapshot
                    .buses
                    .into_iter()
                    .map(|(name, db)| (name, DbcBus::new(PathBuf::new(), db)))
                    .collect();
                self.index_arxml(&buses);
                self.build_e2e_configs();
            }
            None => {
                let definitions = self.push_definitions(&snapshot.messages);
                self.index_dbc(&definitions);
            }
        }
        true
    }

    fn load_inner(&mut self, cache: Option<&Path>, mut progress: impl FnMut(&str)) -> bool {
        let extension = Path::new(&self.path)
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        self.kind = extension.clone();
        match extension.as_str() {
            "dbc" => self.load_dbc(cache, &mut progress),
            "arxml" => self.load_arxml(cache, &mut progress),
            "kcd" => self.load_kcd(cache, &mut progress),
            "sym" => self.load_sym(cache, &mut progress),
            _ => {
                self.load_error = Some(format!("不认识的数据库格式：{}", self.path));
                false
            }
        }
    }

    fn cache_key(&self, kind: &str) -> Option<String> {
        let stamp = dbcache::file_stamp(Path::new(&self.path))?;
        Some(format!(
            "{kind}|{}|{stamp}|{}|{}|{}",
            normalise_path(&self.path),
            crate::meta::HOST_VERSION,
            dbcache::CACHE_SCHEMA,
            dbc::DECODE_REVISION
        ))
    }

    fn read_cache<T: serde::de::DeserializeOwned>(
        &self,
        cache: Option<&Path>,
        kind: &str,
    ) -> Option<T> {
        let key = self.cache_key(kind)?;
        dbcache::read(cache?, kind, &key)
    }

    fn write_cache<T: serde::Serialize>(&self, cache: Option<&Path>, kind: &str, payload: &T) {
        if let (Some(dir), Some(key)) = (cache, self.cache_key(kind)) {
            dbcache::write(dir, kind, &key, payload);
        }
    }

    fn load_dbc(&mut self, cache: Option<&Path>, progress: &mut impl FnMut(&str)) -> bool {
        self.load_flat(cache, "dbc", progress, dbc::load)
    }

    fn load_kcd(&mut self, cache: Option<&Path>, progress: &mut impl FnMut(&str)) -> bool {
        self.load_flat(cache, "kcd", progress, crate::kcd::load)
    }

    fn load_sym(&mut self, cache: Option<&Path>, progress: &mut impl FnMut(&str)) -> bool {
        self.load_flat(cache, "sym", progress, crate::sym::load)
    }

    /// DBC / KCD / SYM 共用的加载路径：读缓存 → 解析 → 写缓存 → 建索引。
    fn load_flat(
        &mut self,
        cache: Option<&Path>,
        kind: &str,
        progress: &mut impl FnMut(&str),
        parse: impl FnOnce(&Path) -> Result<dbc::Dbc, String>,
    ) -> bool {
        let database: dbc::Dbc = match self.read_cache(cache, kind) {
            Some(database) => {
                progress("读取解析缓存…");
                database
            }
            None => {
                progress("加载信号定义…");
                match parse(Path::new(&self.path)) {
                    Ok(database) => {
                        self.write_cache(cache, kind, &database);
                        database
                    }
                    Err(error) => {
                        self.load_error = Some(error);
                        return false;
                    }
                }
            }
        };
        self.warnings.extend(database.warnings.iter().cloned());
        let definitions = self.push_definitions(&database.messages);
        self.index_dbc(&definitions);
        true
    }

    fn load_arxml(&mut self, cache: Option<&Path>, progress: &mut impl FnMut(&str)) -> bool {
        let database = match self.read_cache(cache, "arxml") {
            Some(database) => {
                progress("读取解析缓存…");
                database
            }
            None => {
                progress("加载信号定义…");
                match crate::arxml::load(Path::new(&self.path)) {
                    Ok(database) => {
                        self.write_cache(cache, "arxml", &database);
                        database
                    }
                    Err(error) => {
                        self.load_error = Some(error);
                        return false;
                    }
                }
            }
        };
        self.warnings.extend(database.warnings.iter().cloned());

        let mut network = database.network;
        let aligned = match &self.dbc_dir {
            Some(dbc_dir) => {
                let extra_buses = self.extra_buses.clone();
                dbc_align::align_network(&mut network, dbc_dir, &extra_buses, &mut *progress)
            }
            None => dbc_align::Aligned::default(),
        };
        self.warnings.extend(aligned.warnings.iter().cloned());
        self.aligned_buses = aligned
            .buses
            .iter()
            .map(|(name, bus)| (name.clone(), bus.db.clone()))
            .collect();

        self.active_channel = network.channels.first().cloned();
        self.simulated_nodes = if network.ecu.is_empty() {
            BTreeSet::new()
        } else {
            BTreeSet::from([network.ecu.clone()])
        };
        self.network = Some(network);

        self.push_definitions(&database.messages);
        self.index_arxml(&aligned.buses);
        self.build_e2e_configs();
        true
    }

    fn push_definition(&mut self, message: DbcMessage) -> usize {
        self.definitions.push(Definition::new(message));
        self.definitions.len() - 1
    }

    fn push_definitions(&mut self, messages: &[DbcMessage]) -> Vec<usize> {
        let mut indices = Vec::with_capacity(messages.len());
        for message in messages {
            let index = self.push_definition(message.clone());
            self.own_by_name.insert(message.name.clone(), index);
            self.own_definitions.push(index);
            indices.push(index);
        }
        indices
    }

    fn clear_index(&mut self) {
        self.messages.clear();
        self.index.clear();
        self.by_name.clear();
        self.signal_sources.clear();
        self.encode_overrides.clear();
    }

    fn insert_message(&mut self, pending: Pending) {
        let Pending {
            key,
            info,
            source,
            encode_override,
        } = pending;
        let name = info.name.clone();
        let slot = match self.index.get(&key) {
            Some(&slot) => {
                self.messages[slot] = info;
                slot
            }
            None => {
                self.messages.push(info);
                self.signal_sources.push(None);
                self.encode_overrides.push(None);
                let slot = self.messages.len() - 1;
                self.index.insert(key, slot);
                slot
            }
        };
        self.signal_sources[slot] = source;
        self.encode_overrides[slot] = encode_override;
        self.by_name.insert(name, slot);
    }

    fn index_dbc(&mut self, definitions: &[usize]) {
        self.clear_index();
        let db_id = self.db_id;
        let chn = self.chn;
        let pending: Vec<Pending> = definitions
            .iter()
            .map(|&index| {
                let message = &self.definitions[index].message;
                Pending {
                    key: (None, i64::from(message.frame_id), message.is_extended),
                    info: message_info_from_dbc(message, chn, db_id),
                    // DBC 没有 `_signal_messages`，解码按报文名回退到解析结果。
                    source: None,
                    encode_override: None,
                }
            })
            .collect();
        for entry in pending {
            self.insert_message(entry);
        }
    }

    fn index_arxml(&mut self, buses: &HashMap<String, DbcBus>) {
        self.clear_index();
        let Some(network) = self.network.take() else {
            return;
        };

        let db_id = self.db_id;
        let chn = self.chn;
        let mut dbc_definitions: HashMap<(String, String), usize> = HashMap::new();
        let mut pending: Vec<Pending> = Vec::with_capacity(network.frames.len());

        for frame in &network.frames {
            let mut source = self.own_by_name.get(&frame.name).copied();
            let has_signals = source
                .map(|index| !self.definitions[index].message.signals.is_empty())
                .unwrap_or(false);
            if source.is_none() || !has_signals {
                // extract 只带本 ECU 的端口，对端帧在文件里只有帧端口、没有信号定义；
                // 这种帧的信号只能来自对齐用的 DBC。
                if let Some(bus) = buses.get(&frame.channel) {
                    if let Some(message) = bus.message_by_name(&frame.name) {
                        let key = (frame.channel.clone(), frame.name.clone());
                        source = Some(match dbc_definitions.get(&key) {
                            Some(&index) => index,
                            None => {
                                let index = self.push_definition(message.clone());
                                dbc_definitions.insert(key, index);
                                index
                            }
                        });
                    }
                }
            }

            let message = source.map(|index| &self.definitions[index].message);
            let length = if frame.length != 0 {
                frame.length
            } else {
                message.map(|message| message.length).unwrap_or(0)
            };
            let is_fd = frame.is_fd || message.map(|message| message.is_fd).unwrap_or(false);
            let cycle_ms = frame.cycle_ms.or_else(|| {
                message.and_then(|message| message.cycle_time.map(|value| value as f64))
            });
            let encode_override = match (source, self.own_by_name.get(&frame.name).copied()) {
                (Some(source), Some(own)) => {
                    let pattern = self.definitions[own].message.unused_bit_pattern;
                    let message = &self.definitions[source].message;
                    if message.unused_bit_pattern == pattern {
                        None
                    } else {
                        let mut copy = message.clone();
                        copy.unused_bit_pattern = pattern;
                        Some(MessageCodec::new(&copy))
                    }
                }
                _ => None,
            };

            pending.push(Pending {
                key: (
                    Some(frame.channel.clone()),
                    frame.frame_id,
                    frame.is_extended,
                ),
                info: MessageInfo {
                    name: frame.name.clone(),
                    frame_id: frame.frame_id,
                    length,
                    is_extended: frame.is_extended,
                    is_fd,
                    cycle_ms,
                    senders: vec![frame.sender.clone()],
                    comment: message
                        .and_then(|message| message.comment.clone())
                        .unwrap_or_default(),
                    signals: message
                        .map(|message| message.signals.iter().map(signal_info).collect())
                        .unwrap_or_default(),
                    channel: Some(frame.channel.clone()),
                    direction: frame.direction.clone(),
                    sender: frame.sender.clone(),
                    receivers: frame.receivers.clone(),
                    chn,
                    db_id,
                },
                source,
                encode_override,
            });
        }

        self.network = Some(network);
        for entry in pending {
            self.insert_message(entry);
        }
    }

    fn build_e2e_configs(&mut self) {
        self.e2e_configs.clear();
        let Some(network) = &self.network else {
            return;
        };
        let configs = e2e_configs_for(network, &self.messages);
        self.e2e_configs = configs;
    }

    // ---------- 查询 ----------

    pub fn nodes(&self) -> Vec<String> {
        if let Some(network) = &self.network {
            return network.nodes.clone();
        }
        let mut names: BTreeSet<String> = BTreeSet::new();
        for info in &self.messages {
            names.extend(info.senders.iter().cloned());
            names.extend(info.receivers.iter().cloned());
        }
        names.remove("Vector__XXX");
        names.into_iter().collect()
    }

    pub fn message_by_id(
        &self,
        frame_id: i64,
        is_extended: bool,
        chn: Option<u32>,
    ) -> Option<&MessageInfo> {
        let key = if self.network.is_some() {
            let channel = match chn {
                Some(chn) => self.channel_for_endpoint(Some(chn))?,
                None => self.active_channel.clone()?,
            };
            (Some(channel), frame_id, is_extended)
        } else {
            (None, frame_id, is_extended)
        };
        self.index.get(&key).map(|&slot| &self.messages[slot])
    }

    pub fn message_by_name(&self, name: &str) -> Option<&MessageInfo> {
        self.by_name.get(name).map(|&slot| &self.messages[slot])
    }

    /// 选中的 ARXML 通道与要模拟的节点。
    ///
    /// DBC 没有 cluster 概念，`channel` 会被忽略；`simulated_nodes` 仍决定一条报文
    /// 相对被模拟节点是 TX 还是 RX。`monitored_nodes` 只用于界面标识。
    pub fn set_selection(
        &mut self,
        channel: Option<&str>,
        nodes: Option<&[String]>,
        monitored_nodes: Option<&[String]>,
    ) {
        if self.network.is_some() {
            if let (Some(channel), Some(network)) = (channel, &self.network) {
                if network.channels.iter().any(|name| name == channel) {
                    self.active_channel = Some(channel.to_string());
                }
            }
            if let Some(nodes) = nodes {
                if let Some(network) = &self.network {
                    self.simulated_nodes = nodes
                        .iter()
                        .filter(|node| network.nodes.contains(node))
                        .cloned()
                        .collect();
                }
            }
            if let Some(monitored_nodes) = monitored_nodes {
                if let Some(network) = &self.network {
                    self.monitored_nodes = monitored_nodes
                        .iter()
                        .filter(|node| network.nodes.contains(node))
                        .cloned()
                        .collect();
                }
            }
            let simulated = self.simulated_nodes.clone();
            self.monitored_nodes = self
                .monitored_nodes
                .difference(&simulated)
                .cloned()
                .collect();
            self.build_e2e_configs();
            return;
        }

        if let Some(nodes) = nodes {
            let known: BTreeSet<String> = self.nodes().into_iter().collect();
            self.simulated_nodes = nodes
                .iter()
                .filter(|node| known.contains(*node))
                .cloned()
                .collect();
        }
        if let Some(monitored_nodes) = monitored_nodes {
            let known: BTreeSet<String> = self.nodes().into_iter().collect();
            self.monitored_nodes = monitored_nodes
                .iter()
                .filter(|node| known.contains(*node))
                .cloned()
                .collect();
        }
        let simulated = self.simulated_nodes.clone();
        self.monitored_nodes = self
            .monitored_nodes
            .difference(&simulated)
            .cloned()
            .collect();
    }

    /// `simulated` / `monitored` / 空串（未标记）。
    pub fn node_role(&self, node: &str) -> &'static str {
        if self.simulated_nodes.contains(node) {
            "simulated"
        } else if self.monitored_nodes.contains(node) {
            "monitored"
        } else {
            ""
        }
    }

    /// 选中的模拟节点是否发送这一帧。
    pub fn message_is_tx(&self, info: &MessageInfo, nodes: Option<&[String]>) -> bool {
        let selected: BTreeSet<String> = match nodes {
            Some(nodes) => nodes.iter().cloned().collect(),
            None => self.simulated_nodes.clone(),
        };
        if self.network.is_none() {
            // 没选节点时保持旧行为：DBC 里的报文都可以发。
            if selected.is_empty() {
                return true;
            }
            return info.senders.iter().any(|sender| selected.contains(sender));
        }
        if selected.is_empty() {
            return false;
        }
        match info.direction.as_str() {
            "rx" => selected.contains(&info.sender),
            "tx" => self
                .network
                .as_ref()
                .map(|network| selected.contains(&network.ecu))
                .unwrap_or(false),
            _ => true,
        }
    }

    pub fn messages_for_tx(&self, nodes: Option<&[String]>) -> Vec<&MessageInfo> {
        self.messages
            .iter()
            .filter(|info| self.message_is_tx(info, nodes))
            .collect()
    }

    pub fn message_is_rx(&self, info: &MessageInfo, nodes: Option<&[String]>) -> bool {
        !self.message_is_tx(info, nodes)
    }

    // ---------- 编解码 ----------

    fn signal_source(&self, info: Option<&MessageInfo>, name: Option<&str>) -> Option<usize> {
        let info = match info {
            Some(info) => Some(info),
            None => name.and_then(|name| self.message_by_name(name)),
        };
        if let Some(info) = info {
            let key = (info.channel.clone(), info.frame_id, info.is_extended);
            if let Some(&slot) = self.index.get(&key) {
                if let Some(source) = self.signal_sources[slot] {
                    return Some(source);
                }
            }
        }
        let lookup = info.map(|info| info.name.as_str()).or(name)?;
        if lookup.is_empty() {
            return None;
        }
        self.own_by_name.get(lookup).copied()
    }

    /// 按报文定义解码，避免同 ID 跨通道时取错定义。
    pub fn decode(&self, info: &MessageInfo, data: &[u8]) -> Option<SignalValues> {
        let source = self.signal_source(Some(info), None)?;
        match self.definitions[source].codec.decode(data) {
            Ok(values) => Some(values),
            Err(error) => {
                // Trace 是热路径，解不开就当 raw 显示，不能每帧刷日志；
                // 但第一次失败必须留一笔，否则「波形图是空的」毫无线索。
                if !self.decode_warned.replace(true) {
                    self.decode_warning.set(Some(format!(
                        "解码失败 {} id=0x{:X}: {error}",
                        self.name, info.frame_id
                    )));
                }
                None
            }
        }
    }

    /// 取走首次解码失败的记录。
    pub fn take_decode_warning(&self) -> Option<String> {
        self.decode_warning.take()
    }

    /// 按信号值编码一帧。
    pub fn encode(&self, name: &str, values: &HashMap<String, f64>) -> Option<Vec<u8>> {
        if let Some(&slot) = self.by_name.get(name) {
            if let Some(codec) = &self.encode_overrides[slot] {
                return codec.encode(values).ok();
            }
        }
        let source = self.signal_source(None, Some(name))?;
        self.definitions[source].codec.encode(values).ok()
    }
}

/// 多数据库管理：解码时按加载顺序找第一个认得的。
#[derive(Default)]
pub struct DatabaseManager {
    databases: Vec<CanDatabase>,
}

/// `add_with_options` 的加载参数，对齐 Python 版 `load_database_with_progress`。
#[derive(Debug, Clone, Default)]
pub struct AddOptions {
    /// 旧工程只存了一个通道名时用它；`channel_map` 存在时以映射为准。
    pub channel: Option<String>,
    pub nodes: Option<Vec<String>>,
    pub monitored_nodes: Option<Vec<String>>,
    pub dbc_dir: Option<PathBuf>,
    pub extra_buses: Vec<String>,
    pub channel_map: Option<Vec<(String, u32)>>,
    /// 走解析结果缓存（默认缓存目录）。
    pub cache: bool,
}

/// 加载完成后套用工程里记下的通道映射与节点角色。
fn apply_options(database: &mut CanDatabase, chn: u32, options: &AddOptions) {
    let nodes = options.nodes.as_deref();
    let monitored = options.monitored_nodes.as_deref();
    if database.network.is_some() {
        if let Some(mapping) = &options.channel_map {
            database.set_channel_map(mapping);
            database.set_selection(None, nodes, monitored);
        } else if let Some(channel) = options.channel.as_deref() {
            database.set_selection(Some(channel), nodes, monitored);
            database.set_channel_map(&[(channel.to_string(), chn)]);
        }
    } else if nodes.is_some() || monitored.is_some() {
        database.set_selection(None, nodes, monitored);
    }
}

impl DatabaseManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn databases(&self) -> &[CanDatabase] {
        &self.databases
    }

    pub fn database(&self, index: usize) -> Option<&CanDatabase> {
        self.databases.get(index)
    }

    pub fn database_mut(&mut self, index: usize) -> Option<&mut CanDatabase> {
        self.databases.get_mut(index)
    }

    pub fn len(&self) -> usize {
        self.databases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.databases.is_empty()
    }

    pub fn message_count(&self) -> usize {
        self.databases
            .iter()
            .map(|database| database.messages().len())
            .sum()
    }

    /// 已加载数据库绑定的硬件端点 ID。
    pub fn endpoints(&self) -> Vec<u32> {
        let mut found: BTreeSet<u32> = BTreeSet::new();
        for database in &self.databases {
            if database.network.is_some() {
                found.extend(database.channel_map.iter().map(|(_, endpoint)| *endpoint));
            } else {
                found.insert(database.chn);
            }
        }
        found.into_iter().collect()
    }

    pub fn add(
        &mut self,
        path: impl Into<String>,
        chn: u32,
        progress: impl FnMut(&str),
        channel: Option<&str>,
        nodes: Option<&[String]>,
    ) -> usize {
        let mut database = CanDatabase::new(path, chn);
        database.load(progress);
        if database.network.is_some() {
            if let Some(channel) = channel {
                database.set_selection(Some(channel), nodes, None);
                database.set_channel_map(&[(channel.to_string(), chn)]);
            }
        } else if let Some(nodes) = nodes {
            database.set_selection(None, Some(nodes), None);
        }
        self.databases.push(database);
        self.databases.len() - 1
    }

    pub fn add_loaded(&mut self, database: CanDatabase) -> usize {
        self.databases.push(database);
        self.databases.len() - 1
    }

    /// 带对齐目录、监视节点与通道映射的加载；`add` 是它不带额外参数的旧形态。
    pub fn add_with_options(
        &mut self,
        path: impl Into<String>,
        chn: u32,
        mut progress: impl FnMut(&str),
        options: &AddOptions,
    ) -> usize {
        let mut database = CanDatabase::with_align(
            path,
            chn,
            options.dbc_dir.clone(),
            options.extra_buses.clone(),
        );
        if options.cache {
            database.load_with_cache(&mut progress);
        } else {
            database.load(&mut progress);
        }
        apply_options(&mut database, chn, options);
        self.databases.push(database);
        self.databases.len() - 1
    }

    /// 用解析快照建库，不再需要原始数据库文件。
    pub fn add_snapshot(
        &mut self,
        path: impl Into<String>,
        chn: u32,
        snapshot: DatabaseSnapshot,
        options: &AddOptions,
    ) -> usize {
        let mut database = CanDatabase::with_align(
            path,
            chn,
            options.dbc_dir.clone(),
            options.extra_buses.clone(),
        );
        database.load_snapshot(snapshot);
        apply_options(&mut database, chn, options);
        self.databases.push(database);
        self.databases.len() - 1
    }

    pub fn remove(&mut self, path: &str) {
        self.databases.retain(|database| database.path != path);
    }

    pub fn clear(&mut self) {
        self.databases.clear();
    }

    /// 按 `(通道, frame_id, extended)` 查找。
    ///
    /// 同一 ID 在不同通道可以是完全不同的报文，不能跨通道借用定义；端点没映射任何
    /// 通道时返回 `None`，帧照常显示，只是不解码。
    pub fn lookup(
        &self,
        frame_id: i64,
        is_extended: bool,
        chn: Option<u32>,
    ) -> Option<&MessageInfo> {
        for database in &self.databases {
            if chn.is_some() && !database.serves_endpoint(chn) {
                continue;
            }
            if let Some(info) = database.message_by_id(frame_id, is_extended, chn) {
                return Some(info);
            }
        }
        None
    }

    /// 返回 `(报文定义, 信号值)`，认不出返回 `(None, None)`。
    pub fn decode(
        &self,
        frame_id: i64,
        data: &[u8],
        is_extended: bool,
        chn: Option<u32>,
    ) -> (Option<&MessageInfo>, Option<SignalValues>) {
        for database in &self.databases {
            if chn.is_some() && !database.serves_endpoint(chn) {
                continue;
            }
            let Some(info) = database.message_by_id(frame_id, is_extended, chn) else {
                continue;
            };
            return (Some(info), database.decode(info, data));
        }
        (None, None)
    }

    pub fn decode_message(&self, info: &MessageInfo, data: &[u8]) -> Option<SignalValues> {
        let database = self.database_for_message(info)?;
        database.decode(info, data)
    }

    /// 拥有这条报文定义的数据库。
    pub fn database_for_message(&self, info: &MessageInfo) -> Option<&CanDatabase> {
        self.databases
            .iter()
            .find(|database| database.id() == info.db_id())
    }

    pub fn database_index_for_message(&self, info: &MessageInfo) -> Option<usize> {
        self.databases
            .iter()
            .position(|database| database.id() == info.db_id())
    }

    /// 节点在任一数据库里的角色。
    pub fn node_role(&self, node: &str) -> &'static str {
        for database in &self.databases {
            let role = database.node_role(node);
            if !role.is_empty() {
                return role;
            }
        }
        ""
    }

    /// 报文发送方节点的角色。
    pub fn message_role(&self, info: Option<&MessageInfo>) -> &'static str {
        let Some(info) = info else {
            return "";
        };
        let sender = info.sender_name();
        if sender.is_empty() {
            return "";
        }
        self.node_role(&sender)
    }

    pub fn e2e_config_for_message(&self, info: &MessageInfo) -> Option<&E2EConfig> {
        let database = self.database_for_message(info)?;
        database.e2e_configs.get(&info.name)
    }

    pub fn messages_for_identity(
        &self,
        name: &str,
        frame_id: i64,
        is_extended: bool,
        chn: Option<u32>,
        channel: Option<&str>,
        database_path: Option<&str>,
    ) -> Vec<&MessageInfo> {
        let wanted_path = database_path.map(normalise_path);
        let mut matches = Vec::new();
        for database in &self.databases {
            if let Some(wanted) = &wanted_path {
                if normalise_path(&database.path) != *wanted {
                    continue;
                }
            }
            for info in database.messages() {
                if info.name != name || info.frame_id != frame_id || info.is_extended != is_extended
                {
                    continue;
                }
                match channel {
                    // ARXML：通道名已经唯一确定定义，端点可能因改映射而变。
                    Some(channel) => {
                        if info.channel.as_deref() != Some(channel) {
                            continue;
                        }
                    }
                    None => {
                        if let Some(chn) = chn {
                            if info.chn != chn {
                                continue;
                            }
                        }
                    }
                }
                matches.push(info);
            }
        }
        matches
    }

    /// 用拥有这条报文的数据库编码。
    pub fn encode_message(
        &self,
        info: &MessageInfo,
        values: &HashMap<String, f64>,
    ) -> Option<Vec<u8>> {
        let database = self.database_for_message(info)?;
        database.encode(&info.name, values)
    }

    pub fn all_messages(&self, tx_only: bool) -> Vec<&MessageInfo> {
        let mut out = Vec::new();
        for database in &self.databases {
            if tx_only {
                out.extend(database.messages_for_tx(None));
            } else {
                out.extend(database.messages());
            }
        }
        out
    }

    pub fn set_selection(&mut self, channel: &str, nodes: &[String]) {
        for database in &mut self.databases {
            let channel = if database.network.is_some() {
                Some(channel)
            } else {
                None
            };
            database.set_selection(channel, Some(nodes), None);
        }
    }

    /// 同时带上监视节点；DBC 没有 cluster 概念，通道参数对它无效。
    pub fn set_selection_with_monitored(
        &mut self,
        channel: Option<&str>,
        nodes: &[String],
        monitored_nodes: Option<&[String]>,
    ) {
        for database in &mut self.databases {
            let channel = if database.network.is_some() {
                channel
            } else {
                None
            };
            database.set_selection(channel, Some(nodes), monitored_nodes);
        }
    }

    /// 取走各数据库首次解码失败的记录。
    pub fn take_decode_warnings(&self) -> Vec<String> {
        self.databases
            .iter()
            .filter_map(|database| database.take_decode_warning())
            .collect()
    }
}

/// 路径身份比较用：转绝对路径，Windows 下再统一分隔符并忽略大小写。
pub fn normalise_path(path: &str) -> String {
    let absolute = std::path::absolute(Path::new(path))
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|_| path.to_string());
    if cfg!(windows) {
        absolute.replace('/', "\\").to_lowercase()
    } else {
        absolute
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DBC: &str = r#"VERSION ""

NS_ :

BS_:

BU_: ECU_A ECU_B

BO_ 291 FrameOut: 8 ECU_A
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" ECU_B

BO_ 1024 FrameIn: 8 ECU_B
 SG_ SigB : 8|8@1+ (0.5,-10) [0|255] "km/h" ECU_A

BA_DEF_ BO_ "GenMsgCycleTime" INT 0 65535;
BA_DEF_DEF_ "GenMsgCycleTime" 0;
BA_ "GenMsgCycleTime" BO_ 291 20;
"#;

    const ALIGN_DBC: &str = r#"VERSION ""

NS_ :

BS_:

BU_: NodeB NodeC

BO_ 1024 FrameIn: 8 NodeB
 SG_ SigIn : 0|8@1+ (1,0) [0|255] "" EcuA

BO_ 2048 DbcOnly: 16 NodeC
 SG_ SigOnly : 0|8@1+ (1,0) [0|255] "" NodeB
"#;

    const ARXML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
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
                          <CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE>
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
              <FRAME-LENGTH>8</FRAME-LENGTH>
              <PDU-TO-FRAME-MAPPINGS>
                <PDU-TO-FRAME-MAPPING>
                  <SHORT-NAME>MapIn</SHORT-NAME>
                  <PDU-REF DEST="I-SIGNAL-I-PDU">/Communication/Pdu/PduIn</PDU-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>0</START-POSITION>
                </PDU-TO-FRAME-MAPPING>
              </PDU-TO-FRAME-MAPPINGS>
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
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isGuardCntr_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>0</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
                <I-SIGNAL-TO-I-PDU-MAPPING>
                  <SHORT-NAME>MapChks</SHORT-NAME>
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isGuardChks_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>8</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
                <I-SIGNAL-TO-I-PDU-MAPPING>
                  <SHORT-NAME>MapValue</SHORT-NAME>
                  <I-SIGNAL-REF DEST="I-SIGNAL">/Communication/ISignal/isGuardValue_1</I-SIGNAL-REF>
                  <PACKING-BYTE-ORDER>MOST-SIGNIFICANT-BYTE-LAST</PACKING-BYTE-ORDER>
                  <START-POSITION>16</START-POSITION>
                </I-SIGNAL-TO-I-PDU-MAPPING>
              </I-SIGNAL-TO-PDU-MAPPINGS>
            </I-SIGNAL-I-PDU>
            <I-SIGNAL-I-PDU>
              <SHORT-NAME>PduIn</SHORT-NAME>
              <LENGTH>8</LENGTH>
              <UNUSED-BIT-PATTERN>0</UNUSED-BIT-PATTERN>
            </I-SIGNAL-I-PDU>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>ISignal</SHORT-NAME>
          <ELEMENTS>
            <I-SIGNAL>
              <SHORT-NAME>isGuardCntr_1</SHORT-NAME>
              <LENGTH>4</LENGTH>
              <NETWORK-REPRESENTATION-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <BASE-TYPE-REF DEST="SW-BASE-TYPE">/BaseTypes/UInt8_1</BASE-TYPE-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </NETWORK-REPRESENTATION-PROPS>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardCntr</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
            <I-SIGNAL>
              <SHORT-NAME>isGuardChks_1</SHORT-NAME>
              <LENGTH>8</LENGTH>
              <NETWORK-REPRESENTATION-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <BASE-TYPE-REF DEST="SW-BASE-TYPE">/BaseTypes/UInt8_1</BASE-TYPE-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </NETWORK-REPRESENTATION-PROPS>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardChks</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
            <I-SIGNAL>
              <SHORT-NAME>isGuardValue_1</SHORT-NAME>
              <LENGTH>8</LENGTH>
              <NETWORK-REPRESENTATION-PROPS>
                <SW-DATA-DEF-PROPS-VARIANTS>
                  <SW-DATA-DEF-PROPS-CONDITIONAL>
                    <BASE-TYPE-REF DEST="SW-BASE-TYPE">/BaseTypes/SInt8_1</BASE-TYPE-REF>
                  </SW-DATA-DEF-PROPS-CONDITIONAL>
                </SW-DATA-DEF-PROPS-VARIANTS>
              </NETWORK-REPRESENTATION-PROPS>
              <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardValue</SYSTEM-SIGNAL-REF>
            </I-SIGNAL>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Signal</SHORT-NAME>
          <ELEMENTS>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>GuardCntr</SHORT-NAME>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>GuardChks</SHORT-NAME>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL>
              <SHORT-NAME>GuardValue</SHORT-NAME>
            </SYSTEM-SIGNAL>
            <SYSTEM-SIGNAL-GROUP>
              <SHORT-NAME>GroupA</SHORT-NAME>
              <SYSTEM-SIGNAL-REFS>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardCntr</SYSTEM-SIGNAL-REF>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardChks</SYSTEM-SIGNAL-REF>
                <SYSTEM-SIGNAL-REF DEST="SYSTEM-SIGNAL">/Communication/Signal/GuardValue</SYSTEM-SIGNAL-REF>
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
      <SHORT-NAME>EcuInstances</SHORT-NAME>
      <ELEMENTS>
        <ECU-INSTANCE>
          <SHORT-NAME>EcuA</SHORT-NAME>
        </ECU-INSTANCE>
      </ELEMENTS>
    </AR-PACKAGE>
  </AR-PACKAGES>
</AUTOSAR>
"#;

    const KCD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<NetworkDefinition xmlns="http://kayak.2codeornot2code.org/1.0">
  <Document name="Fixture" version="1.0"/>
  <Node id="1" name="EcuA"/>
  <Node id="2" name="EcuB"/>
  <Bus name="ChanA" baudrate="500000">
    <Message id="0x123" name="FrameOut" length="8" interval="20">
      <Notes>frame note</Notes>
      <Producer><NodeRef id="1"/></Producer>
      <Signal name="SigA" offset="0" length="8">
        <Consumer><NodeRef id="2"/></Consumer>
        <Value type="unsigned" slope="0.5" intercept="-10" unit="km/h" min="0" max="255"/>
        <LabelSet>
          <Label name="Off" value="0"/>
          <Label name="On" value="1"/>
        </LabelSet>
      </Signal>
    </Message>
  </Bus>
</NetworkDefinition>
"#;

    const SYM: &str = r#"FormatVersion=6.0 // fixture
Title="Fixture"

{ENUMS}
Enum=ModeEnum(0="Off", 1="On")

{SIGNALS}
Sig=SigA signed 8 /f:2 /o:3 /u:"A" // sig comment

{SEND}
[FrameOut]
ID=123h // frame comment
Len=8
CycleTime=20
Sig=SigA 0
Var="VarC" ModeEnum 4, 20 -m /e:ModeEnum
"#;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("busspy-database-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    fn loaded_dbc(name: &str) -> (PathBuf, CanDatabase) {
        let dir = temp_dir(name);
        let path = dir.join("Main.dbc");
        std::fs::write(&path, DBC).unwrap();
        let mut database = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        assert!(database.load(|_| {}), "{:?}", database.load_error);
        (dir, database)
    }

    fn loaded_arxml(name: &str) -> (PathBuf, CanDatabase) {
        let dir = temp_dir(name);
        let path = dir.join("Main.arxml");
        std::fs::write(&path, ARXML).unwrap();
        let dbc_dir = dir.join("dbc");
        std::fs::create_dir_all(&dbc_dir).unwrap();
        std::fs::write(dbc_dir.join("ChanA_Main.dbc"), ALIGN_DBC).unwrap();
        let mut database = CanDatabase::with_align(
            path.to_string_lossy().to_string(),
            0,
            Some(dbc_dir),
            Vec::new(),
        );
        assert!(database.load(|_| {}), "{:?}", database.load_error);
        (dir, database)
    }

    #[test]
    fn dbc_index_keeps_id_extended_and_name_lookups() {
        let (dir, database) = loaded_dbc("index");

        assert_eq!(database.messages().len(), 2);
        let out = database.message_by_id(291, false, None).expect("291");
        assert_eq!(out.id_text(), "123");
        assert_eq!(out.sender_name(), "ECU_A");
        assert_eq!(out.cycle_ms, Some(20.0));
        assert_eq!(out.receivers, vec!["ECU_B".to_string()]);
        assert_eq!(out.signals[0].name, "SigA");

        let incoming = database.message_by_id(1024, false, None).expect("1024");
        assert_eq!(incoming.signals[0].factor, 0.5);
        assert_eq!(incoming.signals[0].offset, -10.0);
        assert_eq!(incoming.signals[0].unit, "km/h");
        assert_eq!(incoming.signals[0].range_text(), "0.0 ~ 255.0");

        assert!(database.message_by_id(291, true, None).is_none());
        assert!(database.message_by_name("FrameOut").is_some());
        assert_eq!(
            database.nodes(),
            vec!["ECU_A".to_string(), "ECU_B".to_string()]
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dbc_decodes_and_encodes_through_the_manager() {
        let (dir, database) = loaded_dbc("codec");
        let mut manager = DatabaseManager::new();
        let index = manager.add_loaded(database);

        let (info, values) = manager.decode(1024, &[0x00, 0x20, 0, 0, 0, 0, 0, 0], false, Some(0));
        let info = info.expect("应认出 1024");
        let values = values.expect("应解出信号");
        assert_eq!(values.get("SigB"), Some(6.0));
        assert_eq!(
            manager.database_for_message(info).map(|db| db.id()),
            Some(manager.database(index).unwrap().id())
        );

        let encoded = manager
            .encode_message(info, &HashMap::from([("SigB".to_string(), 6.0)]))
            .expect("应能编码");
        assert_eq!(encoded[1], 0x20);
        assert_eq!(encoded[2], 0xFF, "未占用位按 DBC 的 0xff 填充");

        let missing = manager.lookup(0x7FF, false, Some(0));
        assert!(missing.is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dbc_selection_decides_tx_and_rx() {
        let (dir, mut database) = loaded_dbc("selection");
        let out = database.message_by_name("FrameOut").unwrap().clone();
        let incoming = database.message_by_name("FrameIn").unwrap().clone();

        assert!(database.message_is_tx(&out, None), "没选节点时全部可发");
        assert!(database.message_is_tx(&incoming, None));

        database.set_selection(None, Some(&["ECU_B".to_string()]), None);
        assert!(!database.message_is_tx(&out, None));
        assert!(database.message_is_tx(&incoming, None));
        assert_eq!(database.node_role("ECU_B"), "simulated");
        assert_eq!(database.node_role("ECU_A"), "");

        database.set_selection(None, None, Some(&["ECU_A".to_string()]));
        assert_eq!(database.node_role("ECU_A"), "monitored");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arxml_falls_back_to_aligned_dbc_for_signalless_frames() {
        let (dir, database) = loaded_arxml("fallback");

        let names: Vec<&str> = database
            .messages()
            .iter()
            .map(|info| info.name.as_str())
            .collect();
        assert_eq!(names, vec!["FrameOut", "FrameIn", "DbcOnly"]);

        let incoming = database.message_by_name("FrameIn").expect("FrameIn");
        assert_eq!(incoming.direction, "rx");
        assert_eq!(incoming.sender, "NodeB");
        assert_eq!(incoming.signals.len(), 1);
        assert_eq!(incoming.signals[0].name, "SigIn");
        assert_eq!(incoming.length, 8);

        let dbc_only = database.message_by_name("DbcOnly").expect("DbcOnly");
        assert_eq!(dbc_only.frame_id, 2048);
        assert!(dbc_only.is_fd, "长度超过 8 字节按 CAN-FD 处理");
        assert_eq!(dbc_only.direction, "rx");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arxml_padding_follows_the_arxml_declaration() {
        let (dir, database) = loaded_arxml("padding");
        let incoming = database.message_by_name("FrameIn").expect("FrameIn");
        assert_eq!(incoming.frame_id, 1024);

        let data = database
            .encode("FrameIn", &HashMap::from([("SigIn".to_string(), 10.0)]))
            .expect("应能编码");
        assert_eq!(data[0], 0x0A);
        assert_eq!(data[1], 0x00, "ARXML 声明的填充值是 0，覆盖 DBC 的 0xff");

        // 信号来自 ARXML 自己，填充值本来就一致，不建覆盖编码器。
        let out = database.message_by_name("FrameOut").expect("FrameOut");
        let data = database
            .encode(
                "FrameOut",
                &HashMap::from([
                    ("isGuardCntr_1".to_string(), 1.0),
                    ("isGuardChks_1".to_string(), 2.0),
                    ("isGuardValue_1".to_string(), 3.0),
                ]),
            )
            .expect("应能编码");
        assert_eq!(data, vec![0x01, 0x02, 0x03, 0, 0, 0, 0, 0]);
        assert_eq!(out.signals.len(), 3);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arxml_channel_map_and_selection() {
        let (dir, mut database) = loaded_arxml("mapping");
        assert_eq!(database.channels(), vec!["ChanA".to_string()]);
        assert_eq!(database.ecu(), Some("EcuA"));

        database.set_channel_map(&[("ChanA".to_string(), 1), ("ChanA".to_string(), 1)]);
        assert_eq!(database.channel_map, vec![("ChanA".to_string(), 1)]);
        assert!(database.message_by_id(291, false, Some(1)).is_some());
        assert!(database.message_by_id(291, false, Some(0)).is_none());
        assert_eq!(database.endpoint_for_channel(Some("ChanA")), Some(1));

        let out = database.message_by_name("FrameOut").unwrap().clone();
        assert_eq!(out.chn, 1);

        database.set_selection(Some("ChanA"), Some(&["EcuA".to_string()]), None);
        assert_eq!(database.active_channel.as_deref(), Some("ChanA"));
        assert!(database.message_is_tx(&out, None));
        let incoming = database.message_by_name("FrameIn").unwrap().clone();
        assert!(!database.message_is_tx(&incoming, None));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arxml_builds_e2e_groups_from_message_signals() {
        let (dir, database) = loaded_arxml("e2e");
        let config = database
            .e2e_configs
            .get("FrameOut")
            .expect("应匹配到 FrameOut");
        assert_eq!(config.groups.len(), 1);

        let group = &config.groups[0];
        assert_eq!(group.name, "GroupAProtection");
        assert_eq!(group.profile, "1");
        assert_eq!(group.data_id, 4660);
        assert_eq!(group.crc_offset_bits, 0);
        assert_eq!(group.counter_offset_bits, 8);
        assert_eq!(group.data_id_mode, 2);
        assert_eq!(group.data_length_bits, 64);

        let names: Vec<&str> = group
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["isGuardCntr_1", "isGuardChks_1", "isGuardValue_1"]
        );
        assert!(group.signals[0].is_counter);
        assert!(!group.signals[1].is_counter);
        assert_eq!(
            group.crc_signal.as_ref().map(|signal| signal.name.as_str()),
            Some("isGuardChks_1")
        );
        assert_eq!(
            group
                .counter_signal
                .as_ref()
                .map(|signal| signal.name.as_str()),
            Some("isGuardCntr_1")
        );

        let mut config = config.clone();
        let protected = config.apply(&[0u8; 8]);
        assert!(config.check(&protected)[0].1, "保护后的帧应通过自检");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn malformed_and_unknown_formats_report_load_error() {
        let dir = temp_dir("unsupported");

        let kcd = dir.join("Main.kcd");
        std::fs::write(&kcd, "<xml/>").unwrap();
        let mut database = CanDatabase::new(kcd.to_string_lossy().to_string(), 0);
        assert!(!database.load(|_| {}));
        assert!(database.load_error.is_some());

        let sym = dir.join("Main.sym");
        std::fs::write(&sym, "{SEND}\n").unwrap();
        let mut database = CanDatabase::new(sym.to_string_lossy().to_string(), 0);
        assert!(!database.load(|_| {}));
        assert!(database.load_error.is_some());

        let other = dir.join("Main.cdd");
        std::fs::write(&other, "<xml/>").unwrap();
        let mut database = CanDatabase::new(other.to_string_lossy().to_string(), 0);
        assert!(!database.load(|_| {}));
        assert!(database.load_error.is_some());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kcd_loads_through_the_same_path_as_dbc() {
        let dir = temp_dir("kcd");
        let path = dir.join("Main.kcd");
        std::fs::write(&path, KCD).unwrap();
        let mut database = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        assert!(database.load(|_| {}), "{:?}", database.load_error);

        assert_eq!(database.messages().len(), 1);
        let out = database.message_by_id(0x123, false, None).expect("0x123");
        assert_eq!(out.name, "FrameOut");
        assert_eq!(out.length, 8);
        assert_eq!(out.cycle_ms, Some(20.0));
        assert_eq!(out.sender_name(), "EcuA");
        assert_eq!(out.receivers, vec!["EcuB".to_string()]);
        assert_eq!(out.comment, "frame note");
        assert_eq!(out.signals[0].name, "SigA");
        assert_eq!(out.signals[0].factor, 0.5);
        assert_eq!(out.signals[0].offset, -10.0);
        assert_eq!(out.signals[0].unit, "km/h");
        assert_eq!(
            out.signals[0].choices,
            vec![(0, "Off".to_string()), (1, "On".to_string())]
        );
        assert_eq!(
            database.nodes(),
            vec!["EcuA".to_string(), "EcuB".to_string()]
        );

        let mut manager = DatabaseManager::new();
        manager.add_loaded(database);
        let (info, values) = manager.decode(0x123, &[0x02, 0, 0, 0, 0, 0, 0, 0], false, Some(0));
        assert!(info.is_some());
        assert_eq!(values.expect("应解出信号").get("SigA"), Some(-9.0));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sym_loads_through_the_same_path_as_dbc() {
        let dir = temp_dir("sym");
        let path = dir.join("Main.sym");
        std::fs::write(&path, SYM).unwrap();
        let mut database = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        assert!(database.load(|_| {}), "{:?}", database.load_error);

        assert_eq!(database.messages().len(), 1);
        let out = database.message_by_id(0x123, false, None).expect("0x123");
        assert_eq!(out.name, "FrameOut");
        assert_eq!(out.length, 8);
        assert_eq!(out.cycle_ms, Some(20.0));
        assert_eq!(out.sender_name(), "ECU");
        assert!(out.receivers.is_empty());
        assert_eq!(out.comment, "frame comment");

        let names: Vec<&str> = out
            .signals
            .iter()
            .map(|signal| signal.name.as_str())
            .collect();
        assert_eq!(names, vec!["SigA", "VarC"]);
        assert_eq!(out.signals[0].unit, "A");
        assert_eq!(out.signals[0].factor, 2.0);
        assert_eq!(out.signals[0].offset, 3.0);
        assert!(out.signals[0].is_signed);
        assert_eq!(out.signals[1].byte_order, "big_endian");
        assert_eq!(
            out.signals[1].choices,
            vec![(0, "Off".to_string()), (1, "On".to_string())]
        );
        assert_eq!(database.nodes(), vec!["ECU".to_string()]);

        let mut manager = DatabaseManager::new();
        manager.add_loaded(database);
        let (info, values) = manager.decode(0x123, &[0x02, 0, 0, 0, 0, 0, 0, 0], false, Some(0));
        assert!(info.is_some());
        assert_eq!(values.expect("应解出信号").get("SigA"), Some(7.0));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn add_with_options_restores_align_monitored_nodes_and_mapping() {
        let dir = temp_dir("add-options");
        let path = dir.join("Main.arxml");
        std::fs::write(&path, ARXML).unwrap();
        let dbc_dir = dir.join("dbc");
        std::fs::create_dir_all(&dbc_dir).unwrap();
        std::fs::write(dbc_dir.join("ChanA_Main.dbc"), ALIGN_DBC).unwrap();

        let mut manager = DatabaseManager::new();
        let options = AddOptions {
            nodes: Some(vec!["EcuA".to_string(), "NotInNetwork".to_string()]),
            monitored_nodes: Some(vec!["NodeB".to_string(), "EcuA".to_string()]),
            dbc_dir: Some(dbc_dir),
            channel_map: Some(vec![("ChanA".to_string(), 1)]),
            ..AddOptions::default()
        };
        let index =
            manager.add_with_options(path.to_string_lossy().to_string(), 1, |_| {}, &options);
        assert_eq!(index, 0);

        let database = manager.database(0).expect("应已加载");
        assert!(database.load_error.is_none(), "{:?}", database.load_error);
        assert_eq!(database.channel_map, vec![("ChanA".to_string(), 1)]);
        assert!(
            database.message_by_name("DbcOnly").is_some(),
            "对齐目录里的报文也要在"
        );
        assert_eq!(database.node_role("EcuA"), "simulated");
        assert_eq!(database.node_role("NodeB"), "monitored");
        assert!(!database.simulated_nodes.contains("NotInNetwork"));
        assert!(
            !database.monitored_nodes.contains("EcuA"),
            "模拟节点要从监视集合里去掉"
        );
        assert_eq!(manager.endpoints(), vec![1]);

        manager.set_selection_with_monitored(
            Some("ChanA"),
            &["EcuA".to_string()],
            Some(&["NodeC".to_string()]),
        );
        let database = manager.database(0).expect("应已加载");
        assert_eq!(database.active_channel.as_deref(), Some("ChanA"));
        assert_eq!(database.node_role("NodeC"), "monitored");
        assert_eq!(database.node_role("NodeB"), "");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dbc_cache_serves_second_load_and_follows_file_changes() {
        let dir = temp_dir("dbc-cache");
        let path = dir.join("Main.dbc");
        std::fs::write(&path, DBC).unwrap();
        let cache = dir.join("dbcache");

        let mut first = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        let mut first_log: Vec<String> = Vec::new();
        assert!(first.load_with_cache_in(&cache, |text: &str| first_log.push(text.to_string())));
        assert!(first_log.iter().any(|text| text.contains("加载信号定义")));
        assert_eq!(first.messages().len(), 2);

        let mut second = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        let mut second_log: Vec<String> = Vec::new();
        assert!(second.load_with_cache_in(&cache, |text: &str| second_log.push(text.to_string())));
        assert!(
            second_log.iter().any(|text| text.contains("读取解析缓存")),
            "{second_log:?}"
        );
        assert_eq!(second.messages().len(), 2);
        let out = second
            .message_by_id(291, false, None)
            .expect("缓存里也要能按 ID 查");
        assert_eq!(out.cycle_ms, Some(20.0));
        assert_eq!(out.signals[0].name, "SigA");

        std::fs::write(&path, DBC.replace("FrameOut", "FrameRenamed")).unwrap();
        let mut third = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        let mut third_log: Vec<String> = Vec::new();
        assert!(third.load_with_cache_in(&cache, |text: &str| third_log.push(text.to_string())));
        assert!(
            third_log.iter().any(|text| text.contains("加载信号定义")),
            "文件变了必须重新解析：{third_log:?}"
        );
        assert!(third.message_by_name("FrameRenamed").is_some());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn arxml_cache_still_aligns_with_dbc_dir() {
        let dir = temp_dir("arxml-cache");
        let path = dir.join("Main.arxml");
        std::fs::write(&path, ARXML).unwrap();
        let dbc_dir = dir.join("dbc");
        std::fs::create_dir_all(&dbc_dir).unwrap();
        std::fs::write(dbc_dir.join("ChanA_Main.dbc"), ALIGN_DBC).unwrap();
        let cache = dir.join("dbcache");

        let mut first = CanDatabase::with_align(
            path.to_string_lossy().to_string(),
            0,
            Some(dbc_dir.clone()),
            Vec::new(),
        );
        assert!(first.load_with_cache_in(&cache, |_| {}));
        assert!(first.message_by_name("DbcOnly").is_some());

        let mut second = CanDatabase::with_align(
            path.to_string_lossy().to_string(),
            0,
            Some(dbc_dir.clone()),
            Vec::new(),
        );
        let mut log: Vec<String> = Vec::new();
        assert!(second.load_with_cache_in(&cache, |text: &str| log.push(text.to_string())));
        assert!(
            log.iter().any(|text| text.contains("读取解析缓存")),
            "{log:?}"
        );
        assert!(
            second.message_by_name("DbcOnly").is_some(),
            "命中缓存后仍要重新对齐"
        );
        assert_eq!(
            second.message_by_name("FrameIn").unwrap().signals[0].name,
            "SigIn"
        );
        assert!(second.e2e_configs.contains_key("FrameOut"));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_rebuilds_arxml_without_the_original_files() {
        let dir = temp_dir("arxml-snapshot");
        let path = dir.join("Main.arxml");
        std::fs::write(&path, ARXML).unwrap();
        let dbc_dir = dir.join("dbc");
        std::fs::create_dir_all(&dbc_dir).unwrap();
        std::fs::write(dbc_dir.join("ChanA_Main.dbc"), ALIGN_DBC).unwrap();

        let mut source = CanDatabase::with_align(
            path.to_string_lossy().to_string(),
            0,
            Some(dbc_dir.clone()),
            Vec::new(),
        );
        assert!(source.load(|_| {}));
        let snapshot = source.snapshot().expect("加载成功的库应有快照");

        // 原始 ARXML 与对齐用的 DBC 目录全没了
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir_all(&dbc_dir).unwrap();

        let mut restored = CanDatabase::new(path.to_string_lossy().to_string(), 0);
        assert!(restored.load_snapshot(snapshot));
        assert!(restored.network.is_some());
        assert!(!restored.channels().is_empty());
        assert!(
            restored.message_by_name("DbcOnly").is_some(),
            "对齐补进来的报文要还在"
        );
        assert_eq!(
            restored.message_by_name("FrameIn").unwrap().signals[0].name,
            "SigIn",
            "信号定义要仍然来自对齐的 DBC"
        );
        assert!(restored.e2e_configs.contains_key("FrameOut"));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
