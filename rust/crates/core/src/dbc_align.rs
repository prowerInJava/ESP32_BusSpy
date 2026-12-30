//! 用 DBC 目录对齐 ARXML 的发送方 / 接收方 / 节点。
//!
//! ECU extract 只带本 ECU 自己的 frame port，对端 ECU 在文件里根本不存在，所以
//! 「谁发的这帧」不能靠帧名前缀猜。做法是让 DBC 覆盖 ARXML 的 tx/rx，并把 ARXML
//! 里完全没有的总线整条从 DBC 补进来，与 Python 版 `core/dbc_align.py` 的规则一致：
//!
//! * 报文先按名字匹配 DBC，名字查不到再按 `(frame_id, 扩展位)` 兜底；
//! * 发送方：DBC sender 不含 `ADCU`/`ASDM` 时覆盖；`ECU_ALIASES` 里的别名归一到本 ECU；
//! * 接收方：ARXML 端口里的接收方与 DBC receivers 取并集，别名同样归一；
//! * ARXML 里没有的报文从 DBC 补进对应通道（跳过带 `VectFr` 的帧）。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::arxml::{ArxmlFrame, ArxmlNetwork};
use crate::dbc::{self, Dbc, DbcMessage};

/// DBC 里这些节点名指的就是本 ECU，统一改写成 ARXML 的 ECU 名。
pub const ECU_ALIASES: [&str; 3] = ["ASDM", "ADCU9", "ADCU20"];

/// 挑出某条总线对应的 DBC：目录里第一个文件名含 `<总线>_` 的条目（排除 `.ini`）。
///
/// 故意不排序——superset 目录里同一条总线有几十个按 ECU 组合切出来的变体，发送方
/// 互相矛盾，排序会让两个工具的输出悄悄分叉。
pub fn find_bus_dbc(dbc_dir: &Path, bus_name: &str) -> Option<PathBuf> {
    if dbc_dir.as_os_str().is_empty() || !dbc_dir.is_dir() {
        return None;
    }
    let token = format!("{bus_name}_");
    let entries = std::fs::read_dir(dbc_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.contains(&token) && !name.contains(".ini") {
            return Some(entry.path());
        }
    }
    None
}

/// 一条总线的 DBC，报文按名优先查找。
pub struct DbcBus {
    pub path: PathBuf,
    pub db: Dbc,
    by_name: HashMap<String, usize>,
    by_id: HashMap<(u32, bool), usize>,
}

impl DbcBus {
    pub fn load(path: &Path) -> Result<Self, String> {
        let db = dbc::load(path)?;
        Ok(Self::new(path.to_path_buf(), db))
    }

    pub fn new(path: PathBuf, db: Dbc) -> Self {
        let mut by_name = HashMap::new();
        let mut by_id = HashMap::new();
        for (index, message) in db.messages.iter().enumerate() {
            by_name.insert(message.name.clone(), index);
            by_id
                .entry((message.frame_id, message.is_extended))
                .or_insert(index);
        }
        Self {
            path,
            db,
            by_name,
            by_id,
        }
    }

    pub fn find(&self, name: &str, frame_id: i64, is_extended: bool) -> Option<&DbcMessage> {
        let index = self.by_name.get(name).copied().or_else(|| {
            let id = u32::try_from(frame_id).ok()?;
            self.by_id.get(&(id, is_extended)).copied()
        })?;
        self.db.messages.get(index)
    }

    /// 只按名字查，与 Python 版 `bus.by_name` 一样后写覆盖。
    pub fn message_by_name(&self, name: &str) -> Option<&DbcMessage> {
        let index = self.by_name.get(name).copied()?;
        self.db.messages.get(index)
    }
}

/// 按 DBC 覆盖一帧的发送方 / 接收方，并重算相对本 ECU 的方向。
pub fn apply_nodes(frame: &mut ArxmlFrame, message: Option<&DbcMessage>, ecu: &str) {
    let mut receivers: Vec<String> = frame
        .receivers
        .iter()
        .map(|node| {
            if ECU_ALIASES.contains(&node.as_str()) {
                ecu.to_string()
            } else {
                node.clone()
            }
        })
        .collect();

    if let Some(message) = message {
        if let Some(sender) = message.senders.first() {
            if !sender.contains("ADCU") && !sender.contains("ASDM") {
                frame.sender = sender.clone();
            } else if ECU_ALIASES.contains(&sender.as_str()) {
                frame.sender = ecu.to_string();
            }
        }
        for node in message.receivers() {
            let name = if ECU_ALIASES.contains(&node.as_str()) {
                ecu.to_string()
            } else {
                node
            };
            if !receivers.contains(&name) {
                receivers.push(name);
            }
        }
    }

    receivers.sort();
    receivers.dedup();
    frame.receivers = receivers;
    frame.direction = if frame.sender == ecu { "tx" } else { "rx" }.to_string();
}

fn frame_from_message(message: &DbcMessage, channel: &str, ecu: &str) -> ArxmlFrame {
    let length = message.length;
    let mut frame = ArxmlFrame {
        name: message.name.clone(),
        channel: channel.to_string(),
        frame_id: i64::from(message.frame_id),
        is_extended: message.is_extended,
        length,
        is_fd: message.is_fd || length > 8,
        direction: "rx".to_string(),
        sender: String::new(),
        receivers: Vec::new(),
        cycle_ms: None,
    };
    apply_nodes(&mut frame, Some(message), ecu);
    if frame.sender.is_empty() {
        // DBC 发送方是别的 ECU 变体时保留原名，节点才不会被吞掉。
        frame.sender = message
            .senders
            .first()
            .cloned()
            .unwrap_or_else(|| ecu.to_string());
        frame.direction = if frame.sender == ecu { "tx" } else { "rx" }.to_string();
    }
    if let Some(cycle) = message.cycle_time.filter(|cycle| *cycle != 0) {
        frame.cycle_ms = Some(cycle as f64);
    }
    frame
}

/// 对齐结果：各总线已加载的 DBC，以及跳过对齐的原因。
#[derive(Default)]
pub struct Aligned {
    pub buses: HashMap<String, DbcBus>,
    pub warnings: Vec<String>,
}

/// 用 DBC 目录对齐 ARXML 网络元数据。
pub fn align_network(
    network: &mut ArxmlNetwork,
    dbc_dir: &Path,
    extra_buses: &[String],
    mut progress: impl FnMut(&str),
) -> Aligned {
    let ecu = network.ecu.clone();
    let mut channels = network.channels.clone();
    for bus in extra_buses {
        if !bus.is_empty() && !channels.contains(bus) {
            channels.push(bus.clone());
        }
    }

    let mut by_channel: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, frame) in network.frames.iter().enumerate() {
        by_channel
            .entry(frame.channel.clone())
            .or_default()
            .push(index);
    }

    let mut buses = HashMap::new();
    let mut warnings = Vec::new();

    for channel in &channels {
        let Some(path) = find_bus_dbc(dbc_dir, channel) else {
            warnings.push(format!("DBC 目录里没有 {channel} 对应的 DBC，跳过对齐"));
            continue;
        };
        progress(&format!("对齐 DBC：{channel}…"));
        let bus = match DbcBus::load(&path) {
            Ok(bus) => bus,
            Err(error) => {
                warnings.push(format!("加载 {} 失败，跳过对齐: {error}", path.display()));
                continue;
            }
        };

        let existing = by_channel.get(channel).cloned().unwrap_or_default();
        for index in &existing {
            let (name, frame_id, is_extended) = {
                let frame = &network.frames[*index];
                (frame.name.clone(), frame.frame_id, frame.is_extended)
            };
            let message = bus.find(&name, frame_id, is_extended);
            let cycle = message
                .and_then(|message| message.cycle_time)
                .filter(|cycle| *cycle != 0)
                .map(|cycle| cycle as f64);
            let frame = &mut network.frames[*index];
            apply_nodes(frame, message, &ecu);
            if let Some(cycle) = cycle {
                frame.cycle_ms = Some(cycle);
            }
        }

        let known: HashSet<String> = existing
            .iter()
            .map(|index| network.frames[*index].name.clone())
            .collect();
        let extra: Vec<ArxmlFrame> = bus
            .db
            .messages
            .iter()
            .filter(|message| !known.contains(&message.name) && !message.name.contains("VectFr"))
            .map(|message| frame_from_message(message, channel, &ecu))
            .collect();
        network.frames.extend(extra);

        buses.insert(channel.clone(), bus);
    }

    let mut nodes: BTreeSet<String> = network.nodes.iter().cloned().collect();
    nodes.insert(ecu.clone());
    for frame in &network.frames {
        if !frame.sender.is_empty() {
            nodes.insert(frame.sender.clone());
        }
        nodes.extend(frame.receivers.iter().cloned());
    }
    network.nodes = std::iter::once(ecu.clone())
        .chain(nodes.into_iter().filter(|node| *node != ecu))
        .collect();
    network.channels = channels;

    Aligned { buses, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arxml::ArxmlNetwork;

    const DBC: &str = r#"VERSION ""

NS_ :

BS_:

BU_: ECU_A ECU_B ECU_C

BO_ 291 FrameOut: 8 ECU_A
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" ECU_B

BO_ 1024 FrameIn: 8 ECU_B
 SG_ SigB : 0|8@1+ (1,0) [0|255] "" ECU_A

BO_ 2048 DbcOnly: 16 ECU_C
 SG_ SigC : 0|8@1+ (1,0) [0|255] "" ECU_B

BO_ 4096 VectFrSkip: 8 ECU_C
 SG_ SigD : 0|8@1+ (1,0) [0|255] "" ECU_B

BA_DEF_ BO_ "GenMsgCycleTime" INT 0 65535;
BA_DEF_DEF_ "GenMsgCycleTime" 0;
BA_ "GenMsgCycleTime" BO_ 291 20;
"#;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("busspy-align-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    fn frame(name: &str, id: i64, sender: &str, receivers: &[&str]) -> ArxmlFrame {
        ArxmlFrame {
            name: name.to_string(),
            channel: "ChanA".to_string(),
            frame_id: id,
            is_extended: false,
            length: 8,
            is_fd: false,
            direction: "rx".to_string(),
            sender: sender.to_string(),
            receivers: receivers.iter().map(|node| node.to_string()).collect(),
            cycle_ms: None,
        }
    }

    #[test]
    fn finds_first_matching_dbc_and_skips_ini() {
        let dir = temp_dir("find");
        std::fs::write(dir.join("BusA_Other.ini"), "").unwrap();
        std::fs::write(dir.join("BusA_Main.dbc"), DBC).unwrap();
        std::fs::write(dir.join("BusB_Main.dbc"), DBC).unwrap();

        let found = find_bus_dbc(&dir, "BusA").expect("应找到 BusA 的 DBC");
        assert_eq!(found.file_name().unwrap(), "BusA_Main.dbc");
        assert!(find_bus_dbc(&dir, "BusC").is_none());
        assert!(find_bus_dbc(Path::new(""), "BusA").is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dbc_sender_overrides_arxml_guess() {
        let db = dbc::parse(DBC);
        let bus = DbcBus::new(PathBuf::from("mem.dbc"), db);

        // 名字优先
        let message = bus.find("FrameIn", 999, false).expect("按名字命中");
        assert_eq!(message.name, "FrameIn");
        // 名字查不到再按 (id, 扩展位)
        let message = bus.find("Missing", 291, false).expect("按 ID 命中");
        assert_eq!(message.name, "FrameOut");
        assert!(bus.find("Missing", 291, true).is_none());

        let mut incoming = frame("FrameIn", 1024, "GUESSED", &["EcuA"]);
        apply_nodes(&mut incoming, bus.find("FrameIn", 1024, false), "EcuA");
        assert_eq!(incoming.sender, "ECU_B");
        assert_eq!(incoming.direction, "rx");
        assert_eq!(
            incoming.receivers,
            vec!["ECU_A".to_string(), "EcuA".to_string()]
        );

        let mut outgoing = frame("FrameOut", 291, "EcuA", &[]);
        apply_nodes(&mut outgoing, bus.find("FrameOut", 291, false), "ECU_A");
        assert_eq!(outgoing.sender, "ECU_A");
        assert_eq!(outgoing.direction, "tx");
        assert_eq!(outgoing.receivers, vec!["ECU_B".to_string()]);
    }

    #[test]
    fn aliases_normalise_to_this_ecu() {
        let db = dbc::parse(
            r#"VERSION ""

NS_ :

BS_:

BU_: ASDM ECU_B

BO_ 291 AliasFrame: 8 ASDM
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" ADCU20
"#,
        );
        let bus = DbcBus::new(PathBuf::from("mem.dbc"), db);
        let mut frame = frame("AliasFrame", 291, "EcuA", &["ADCU9"]);
        apply_nodes(&mut frame, bus.find("AliasFrame", 291, false), "EcuA");
        assert_eq!(frame.sender, "EcuA");
        assert_eq!(frame.direction, "tx");
        assert_eq!(frame.receivers, vec!["EcuA".to_string()]);
    }

    #[test]
    fn aligns_existing_frames_and_appends_dbc_only_messages() {
        let dir = temp_dir("align");
        std::fs::write(dir.join("ChanA_Main.dbc"), DBC).unwrap();

        let mut network = ArxmlNetwork {
            ecu: "ECU_A".to_string(),
            channels: vec!["ChanA".to_string()],
            nodes: vec!["ECU_A".to_string(), "GUESSED".to_string()],
            frames: vec![frame("FrameOut", 291, "ECU_A", &[])],
            e2e: Vec::new(),
        };

        let aligned = align_network(&mut network, &dir, &[], |_| {});
        assert!(aligned.warnings.is_empty());
        assert!(aligned.buses.contains_key("ChanA"));

        let out = &network.frames[0];
        assert_eq!(out.sender, "ECU_A");
        assert_eq!(out.direction, "tx");
        assert_eq!(out.cycle_ms, Some(20.0));

        let names: Vec<&str> = network
            .frames
            .iter()
            .map(|frame| frame.name.as_str())
            .collect();
        assert_eq!(names, vec!["FrameOut", "FrameIn", "DbcOnly"]);

        let dbc_only = &network.frames[2];
        assert_eq!(dbc_only.sender, "ECU_C");
        assert_eq!(dbc_only.direction, "rx");
        assert_eq!(dbc_only.length, 16);
        assert!(dbc_only.is_fd, "长度超过 8 字节按 CAN-FD 处理");
        assert_eq!(dbc_only.receivers, vec!["ECU_B".to_string()]);

        assert_eq!(network.nodes[0], "ECU_A");
        assert_eq!(
            network.nodes,
            vec![
                "ECU_A".to_string(),
                "ECU_B".to_string(),
                "ECU_C".to_string(),
                "GUESSED".to_string()
            ]
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_bus_dbc_only_warns() {
        let dir = temp_dir("missing");
        let mut network = ArxmlNetwork {
            ecu: "ECU_A".to_string(),
            channels: vec!["ChanA".to_string()],
            nodes: vec!["ECU_A".to_string()],
            frames: vec![frame("FrameOut", 291, "ECU_A", &[])],
            e2e: Vec::new(),
        };
        let aligned = align_network(&mut network, &dir, &["ChanB".to_string()], |_| {});
        assert_eq!(aligned.warnings.len(), 2);
        assert!(aligned.buses.is_empty());
        assert_eq!(
            network.channels,
            vec!["ChanA".to_string(), "ChanB".to_string()]
        );
        assert_eq!(network.frames.len(), 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
