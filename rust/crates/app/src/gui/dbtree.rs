//! 数据库树（库根 → 通道映射 → 节点 → 报文 → 信号）与 ARXML 通道映射对话框。

use std::collections::{BTreeMap, BTreeSet};

use busspy_core::database::{CanDatabase, DatabaseManager, MessageInfo};
use egui::{
    collapsing_header::CollapsingState, Align, Button, CollapsingHeader, Color32, ComboBox, Label,
    Layout, Response, RichText, ScrollArea, Sense, TextEdit, Ui, UiBuilder, Vec2,
};

use super::graph::role_background;
use super::search::Query;
use super::theme::{self, DANGER, SECONDARY};

const ROW_HEIGHT: f32 = 18.0;
/// 只挂前 500 条报文：几万条全挂进树里会卡住界面。
const MESSAGE_LIMIT: usize = 500;
/// 一条报文展开时最多列 200 个信号。
const SIGNAL_LIMIT: usize = 200;
/// 行内注释摘要的字符上限；完整注释走 tooltip。
const COMMENT_INLINE_MAX: usize = 80;
/// 节点名补齐上限（字符数），与 Python 原版的固定列宽一致。
const NODE_NAME_WIDTH_MAX: usize = 10;
const UNMAPPED: &str = "不映射";

/// 节点角色，与 core 的 `node_role()` 字符串一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    Ignored,
    Simulated,
    Monitored,
}

impl NodeRole {
    fn of(database: &CanDatabase, node: &str) -> Self {
        match database.node_role(node) {
            "simulated" => Self::Simulated,
            "monitored" => Self::Monitored,
            _ => Self::Ignored,
        }
    }

    /// 双击循环：未选 → 模拟 → 监视 → 未选。
    fn next(self) -> Self {
        match self {
            Self::Ignored => Self::Simulated,
            Self::Simulated => Self::Monitored,
            Self::Monitored => Self::Ignored,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Simulated => "模拟",
            Self::Monitored => "监视",
            Self::Ignored => "未选",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Simulated => "simulated",
            Self::Monitored => "monitored",
            Self::Ignored => "",
        }
    }

    fn menu_label(self) -> &'static str {
        match self {
            Self::Simulated => "绿色：模拟并发送",
            Self::Monitored => "黄色：监视 / 允许 Override",
            Self::Ignored => "无色：忽略",
        }
    }
}

/// 报文快照：只存重新定位定义要用的身份字段，不持有数据库借用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRef {
    pub database: String,
    pub name: String,
    pub frame_id: i64,
    pub is_extended: bool,
    pub chn: u32,
    pub channel: Option<String>,
}

impl MessageRef {
    fn new(database: &CanDatabase, info: &MessageInfo) -> Self {
        Self {
            database: database.path.clone(),
            name: info.name.clone(),
            frame_id: info.frame_id,
            is_extended: info.is_extended,
            chn: info.chn,
            channel: info.channel.clone(),
        }
    }

    /// 按身份回数据库里重新定位定义（通道映射改了端点也不怕）。
    pub fn locate<'a>(&self, databases: &'a DatabaseManager) -> Option<&'a MessageInfo> {
        databases
            .messages_for_identity(
                &self.name,
                self.frame_id,
                self.is_extended,
                Some(self.chn),
                self.channel.as_deref(),
                Some(&self.database),
            )
            .into_iter()
            .next()
    }
}

/// 一条报文里的一个信号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalRef {
    pub message: MessageRef,
    pub signal: String,
}

/// 树只读数据库、不改 app 状态；所有要动别处状态的动作都以事件返回。
#[derive(Clone, Debug)]
pub enum TreeEvent {
    /// 某节点换成指定角色；主代理还要清该节点 Override、刷新角色视图、标脏。
    SetNodeRole {
        database: String,
        node: String,
        role: NodeRole,
    },
    /// 该库除模拟节点外全部转监视（黄色）。
    MonitorAllNodes { database: String },
    /// 清空该库全部监视节点（模拟节点不动），并清它们的 Override。
    ClearMonitoredNodes { database: String },
    /// 把这些报文加进发送页。
    AddToSend { messages: Vec<MessageRef> },
    /// 把这些（报文, 信号）对加进信号监视页。
    AddToSignal { pairs: Vec<SignalRef> },
    /// 通道映射对话框点了确定；监视节点保持不变。
    ApplyChannelMap {
        database: String,
        mapping: Vec<(String, u32)>,
        simulated: Vec<String>,
    },
}

/// 左侧数据库树 + 通道映射对话框的界面状态。
#[derive(Default)]
pub struct DbTree {
    selected: Option<String>,
    query: String,
    dialog: Option<ChannelMapDialog>,
}

impl DbTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前选中的库路径，供菜单「移除选中」用。
    pub fn selected_database(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// 菜单「通道映射…」：按 Python `_edit_channel_map` 的三条提示决定能不能开。
    pub fn request_channel_map(&mut self, databases: &DatabaseManager) -> Result<(), &'static str> {
        let selected = self.selected.clone();
        let picked = selected.as_deref().and_then(|path| {
            databases
                .databases()
                .iter()
                .find(|database| database.path == path)
        });
        let database = match picked {
            Some(database) => database,
            None => {
                let networks: Vec<&CanDatabase> = databases
                    .databases()
                    .iter()
                    .filter(|database| database.network.is_some() && database.load_error.is_none())
                    .collect();
                match networks.len() {
                    0 => return Err("当前没有已加载的 ARXML 数据库。"),
                    1 => networks[0],
                    _ => return Err("已加载多个 ARXML，请先在数据库树里选中要改映射的那一个。"),
                }
            }
        };
        if database.network.is_none() {
            return Err("DBC 没有通道概念，不需要映射。");
        }
        self.dialog = Some(ChannelMapDialog::new(
            database,
            taken_endpoints(databases, &database.path),
        ));
        Ok(())
    }

    /// 通道映射对话框是否开着；加载队列要等用户答完再启动下一个文件。
    pub fn channel_map_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// 加载完 ARXML 直接弹映射：认路径，不用先在树里选中。
    pub fn request_channel_map_for(
        &mut self,
        databases: &DatabaseManager,
        path: &str,
    ) -> Result<(), &'static str> {
        let Some(database) = databases
            .databases()
            .iter()
            .find(|database| database.path == path)
        else {
            return Err("数据库已不在列表里。");
        };
        if database.network.is_none() {
            return Err("DBC 没有通道概念，不需要映射。");
        }
        self.dialog = Some(ChannelMapDialog::new(
            database,
            taken_endpoints(databases, path),
        ));
        Ok(())
    }

    /// 画整棵树与对话框，返回这一帧产生的事件。
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        databases: &DatabaseManager,
        endpoints: &[(u32, String)],
    ) -> Vec<TreeEvent> {
        let mut events = Vec::new();
        let stale = match self.selected.as_deref() {
            Some(path) => databases
                .databases()
                .iter()
                .all(|database| database.path != path),
            None => false,
        };
        if stale {
            self.selected = None;
        }

        ui.label(RichText::new("数据库").strong());
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("搜信号名 / ID / 注释")
                    .desired_width(150.0),
            );
            if !self.query.is_empty() && ui.button("清除").clicked() {
                self.query.clear();
            }
        });
        let query = Query::new(&self.query);
        if !query.is_empty() {
            let hits: usize = databases
                .databases()
                .iter()
                .map(|database| hit_count(database, &query))
                .sum();
            ui.label(RichText::new(format!("命中 {hits} 条报文")).weak());
        }
        ui.separator();
        if databases.is_empty() {
            ui.label(RichText::new("未加载数据库").weak());
            ui.label(RichText::new("菜单「数据库 → 加载 DBC/ARXML…」").weak());
        } else {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for database in databases.databases() {
                        if !query.is_empty() && hit_count(database, &query) == 0 {
                            continue;
                        }
                        let hit = database_node(
                            ui,
                            database,
                            endpoints,
                            self.selected.as_deref(),
                            &query,
                            &mut events,
                        );
                        if hit.select {
                            self.selected = Some(database.path.clone());
                        }
                        if hit.channel_map && database.network.is_some() {
                            self.dialog = Some(ChannelMapDialog::new(
                                database,
                                taken_endpoints(databases, &database.path),
                            ));
                        }
                    }
                });
        }

        if let Some(dialog) = self.dialog.as_mut() {
            let event = dialog.ui(ui, endpoints);
            if !dialog.open {
                self.dialog = None;
            }
            events.extend(event);
        }
        events
    }
}

#[derive(Default)]
struct RootHit {
    select: bool,
    channel_map: bool,
}

fn database_node(
    ui: &mut Ui,
    database: &CanDatabase,
    endpoints: &[(u32, String)],
    selected: Option<&str>,
    query: &Query,
    events: &mut Vec<TreeEvent>,
) -> RootHit {
    let dark = ui.visuals().dark_mode;
    let failed = database.load_error.is_some();
    let filtering = !query.is_empty();
    let fill = (selected == Some(database.path.as_str())).then(|| ui.visuals().selection.bg_fill);
    let label = root_label(database, endpoints);
    let tooltip = root_tooltip(database, endpoints);
    let id = ui.make_persistent_id(("busspy-db-root", database.path.as_str()));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, true);
    if filtering {
        state.set_open(true);
    }
    let header = state.show_header(ui, |ui| {
        let mut text = RichText::new(label.clone());
        if failed {
            text = text.color(DANGER);
        }
        leaf_row(ui, text, fill)
    });
    let (_toggle, header_response, _body) = header.body(|ui| {
        if failed {
            return;
        }
        let channels = database.channels();
        if database.network.is_some() {
            let mapped = database.mapped_channels();
            CollapsingHeader::new(format!("通道映射 ({}/{})", mapped.len(), channels.len()))
                .id_salt(("busspy-db-map", database.path.as_str()))
                .default_open(true)
                .show(ui, |ui| {
                    for channel in &mapped {
                        let text = format!(
                            "{channel} → {}",
                            endpoint_label(endpoints, database.endpoint_for_channel(Some(channel)))
                        );
                        let _ = leaf_row(ui, RichText::new(text), None);
                    }
                    let unmapped = channels.len().saturating_sub(mapped.len());
                    if unmapped > 0 {
                        let _ = leaf_row(
                            ui,
                            RichText::new(format!("未映射 {unmapped} 条（不解码）")).weak(),
                            None,
                        );
                    }
                });
        }

        let counts = node_counts(database);
        if !counts.is_empty() {
            CollapsingHeader::new(format!("节点 ({})", counts.len()))
                .id_salt(("busspy-db-nodes", database.path.as_str()))
                .default_open(true)
                .show(ui, |ui| {
                    // 名字列按本库最长节点名补齐，超过上限的名字才会把 TX / RX 顶歪。
                    let name_width = counts
                        .iter()
                        .map(|(node, _, _)| node.chars().count())
                        .max()
                        .unwrap_or(0)
                        .min(NODE_NAME_WIDTH_MAX);
                    for (node, tx, rx) in &counts {
                        node_row(ui, database, node, *tx, *rx, name_width, dark, events);
                    }
                });
        }

        let messages = database.messages();
        let multi_channel = database.network.is_some() && channels.len() > 1;
        CollapsingHeader::new("报文")
            .id_salt(("busspy-db-messages", database.path.as_str()))
            .open(filtering.then_some(true))
            .show(ui, |ui| {
                let mut shown = 0usize;
                for (index, info) in messages.iter().enumerate() {
                    let Some(hits) = signal_hits(info, query) else {
                        continue;
                    };
                    if !filtering && shown >= MESSAGE_LIMIT {
                        break;
                    }
                    message_row(
                        ui,
                        database,
                        info,
                        index,
                        multi_channel,
                        &hits,
                        filtering,
                        events,
                    );
                    shown += 1;
                }
                if !filtering && messages.len() > MESSAGE_LIMIT {
                    let _ = leaf_row(
                        ui,
                        RichText::new(format!("…另有 {} 条", messages.len() - MESSAGE_LIMIT))
                            .weak(),
                        None,
                    );
                }
            });
    });

    let row = header_response.inner;
    let hit = RootHit {
        select: row.clicked(),
        channel_map: row.double_clicked(),
    };
    row.on_hover_text(tooltip);
    hit
}

fn node_row(
    ui: &mut Ui,
    database: &CanDatabase,
    node: &str,
    tx: usize,
    rx: usize,
    name_width: usize,
    dark: bool,
    events: &mut Vec<TreeEvent>,
) {
    let role = NodeRole::of(database, node);
    let text = format!("{} {node:<name_width$} TX {tx:>3} RX {rx:>3}", role.label());
    // 等宽才谈得上按字符数补齐：比例字体下 TX / RX 列会随节点名字形宽度左右漂。
    let response = leaf_row(
        ui,
        RichText::new(text).monospace(),
        role_background(role.key(), dark),
    );
    let double_clicked = response.double_clicked();
    let response = response.on_hover_text(format!(
        "{}：{node}\n双击按 未选→模拟→监视→未选 循环；右键可选择状态",
        role.menu_label()
    ));
    if double_clicked {
        events.push(TreeEvent::SetNodeRole {
            database: database.path.clone(),
            node: node.to_string(),
            role: role.next(),
        });
    }
    response.context_menu(|ui| {
        for candidate in [NodeRole::Simulated, NodeRole::Monitored, NodeRole::Ignored] {
            if ui
                .add(Button::selectable(
                    role == candidate,
                    candidate.menu_label(),
                ))
                .clicked()
            {
                events.push(TreeEvent::SetNodeRole {
                    database: database.path.clone(),
                    node: node.to_string(),
                    role: candidate,
                });
                ui.close();
            }
        }
        ui.separator();
        if ui.button("全部监视（黄色）").clicked() {
            events.push(TreeEvent::MonitorAllNodes {
                database: database.path.clone(),
            });
            ui.close();
        }
        if ui.button("全部取消监视").clicked() {
            events.push(TreeEvent::ClearMonitoredNodes {
                database: database.path.clone(),
            });
            ui.close();
        }
    });
}

fn message_row(
    ui: &mut Ui,
    database: &CanDatabase,
    info: &MessageInfo,
    index: usize,
    multi_channel: bool,
    hits: &[usize],
    filtering: bool,
    events: &mut Vec<TreeEvent>,
) {
    let direction = if database.message_is_tx(info, None) {
        "TX "
    } else {
        "RX "
    };
    let mut text = format!("{direction}{}  {}", info.id_text(), info.name);
    let mut unmapped = false;
    if multi_channel {
        if let Some(channel) = &info.channel {
            text.push_str(&format!("  [{channel}]"));
        }
        unmapped = database
            .endpoint_for_channel(info.channel.as_deref())
            .is_none();
        if unmapped {
            text.push_str("  未映射");
        }
    }
    if let Some(config) = database.e2e_configs.get(&info.name) {
        if !config.groups.is_empty() {
            let mut profiles: Vec<&str> = config
                .groups
                .iter()
                .map(|group| group.profile.as_str())
                .collect();
            profiles.sort_unstable();
            profiles.dedup();
            text.push_str(&format!("  [E2E {}]", profiles.join("/")));
        }
    }
    let mut rich = RichText::new(text);
    if unmapped {
        rich = rich.weak();
    }

    let reference = MessageRef::new(database, info);
    let pairs: Vec<SignalRef> = info
        .signals
        .iter()
        .map(|signal| SignalRef {
            message: reference.clone(),
            signal: signal.name.clone(),
        })
        .collect();

    if info.signals.is_empty() {
        let response = leaf_row_note(ui, rich, &info.comment, None);
        pick_menu(&response, reference, pairs, events);
        return;
    }

    let id = ui.make_persistent_id(("busspy-db-msg", database.path.as_str(), index));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if filtering {
        state.set_open(true);
    }
    let header = state.show_header(ui, |ui| leaf_row_note(ui, rich, &info.comment, None));
    let (_toggle, header_response, _body) = header.body(|ui| {
        let limit = if filtering { usize::MAX } else { SIGNAL_LIMIT };
        for &signal_index in hits.iter().take(limit) {
            let signal = &info.signals[signal_index];
            let text = if signal.unit.is_empty() {
                signal.name.clone()
            } else {
                format!("{}  [{}]", signal.name, signal.unit)
            };
            let response = leaf_row_note(ui, RichText::new(text), &signal.comment, None);
            pick_menu(
                &response,
                reference.clone(),
                vec![SignalRef {
                    message: reference.clone(),
                    signal: signal.name.clone(),
                }],
                events,
            );
        }
        let extra = hits.len().saturating_sub(limit);
        if extra > 0 {
            let _ = leaf_row(
                ui,
                RichText::new(format!("…另有 {extra} 个信号")).weak(),
                None,
            );
        }
    });
    pick_menu(&header_response.inner, reference, pairs, events);
}

/// 关键字命中的报文条数（报文自身或它的任一信号命中）。
fn hit_count(database: &CanDatabase, query: &Query) -> usize {
    database
        .messages()
        .iter()
        .filter(|info| signal_hits(info, query).is_some())
        .count()
}

/// 报文自身命中时给全部信号下标；只有信号命中时只给命中的下标；都没命中返回 None。
fn signal_hits(info: &MessageInfo, query: &Query) -> Option<Vec<usize>> {
    if query.is_empty() || query.hits_message(info) {
        return Some((0..info.signals.len()).collect());
    }
    let hits: Vec<usize> = info
        .signals
        .iter()
        .enumerate()
        .filter(|(_, signal)| query.hits_signal(signal))
        .map(|(index, _)| index)
        .collect();
    (!hits.is_empty()).then_some(hits)
}

fn pick_menu(
    response: &Response,
    message: MessageRef,
    pairs: Vec<SignalRef>,
    events: &mut Vec<TreeEvent>,
) {
    response.context_menu(|ui| {
        if ui.button("添加到发送列表").clicked() {
            events.push(TreeEvent::AddToSend {
                messages: vec![message.clone()],
            });
            ui.close();
        }
        if ui.button("添加到信号监视").clicked() {
            events.push(TreeEvent::AddToSignal { pairs });
            ui.close();
        }
    });
}

fn leaf_row(ui: &mut Ui, text: RichText, fill: Option<Color32>) -> Response {
    leaf_row_note(ui, text, "", fill)
}

/// 行内再挂一段单行注释摘要，悬停显示完整注释。
fn leaf_row_note(ui: &mut Ui, text: RichText, note: &str, fill: Option<Color32>) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add(Label::new(text).truncate().selectable(false));
            if !note.is_empty() {
                ui.add(
                    Label::new(RichText::new(summarize(note)).weak())
                        .truncate()
                        .selectable(false),
                );
            }
        },
    );
    if note.is_empty() {
        response
    } else {
        response.on_hover_text(note.to_string())
    }
}

/// 注释压成一行并截断，完整文本留给 tooltip。
fn summarize(comment: &str) -> String {
    let single = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text: String = single.chars().take(COMMENT_INLINE_MAX).collect();
    if single.chars().count() > COMMENT_INLINE_MAX {
        text.push('…');
    }
    format!("  // {text}")
}

fn root_label(database: &CanDatabase, endpoints: &[(u32, String)]) -> String {
    let short = shorten(&database.name, 30);
    let label = if database.load_error.is_some() {
        format!("[加载失败] {short}")
    } else if !database.simulated_nodes.is_empty() || !database.monitored_nodes.is_empty() {
        format!(
            "{} | {short} ({})",
            role_summary(database),
            database.messages().len()
        )
    } else {
        format!("{short} ({})", database.messages().len())
    };
    if database.network.is_some() {
        label
    } else {
        format!(
            "{} | {label}",
            endpoint_label(endpoints, Some(database.chn))
        )
    }
}

fn root_tooltip(database: &CanDatabase, endpoints: &[(u32, String)]) -> String {
    let mut text = String::new();
    if !database.simulated_nodes.is_empty() || !database.monitored_nodes.is_empty() {
        text.push_str(&role_summary(database));
        text.push('\n');
    }
    text.push_str(&database.name);
    if database.network.is_none() {
        text = format!(
            "{} [{}]\n{text}",
            endpoint_label(endpoints, Some(database.chn)),
            database.chn
        );
    }
    if let Some(error) = &database.load_error {
        text.push_str(&format!("\n加载失败：{error}"));
    }
    text
}

fn role_summary(database: &CanDatabase) -> String {
    let mut text = format!("模拟 {}", join_or_dash(&database.simulated_nodes));
    if !database.monitored_nodes.is_empty() {
        text.push_str(&format!(
            " | 监视 {}",
            join_or_dash(&database.monitored_nodes)
        ));
    }
    text
}

fn join_or_dash(nodes: &BTreeSet<String>) -> String {
    if nodes.is_empty() {
        "-".to_string()
    } else {
        nodes.iter().cloned().collect::<Vec<_>>().join(",")
    }
}

fn shorten(name: &str, limit: usize) -> String {
    if name.chars().count() > limit {
        let head: String = name.chars().take(limit - 3).collect();
        format!("{head}...")
    } else {
        name.to_string()
    }
}

fn endpoint_label(endpoints: &[(u32, String)], id: Option<u32>) -> String {
    match id {
        None => UNMAPPED.to_string(),
        Some(id) => endpoints
            .iter()
            .find(|(endpoint, _)| *endpoint == id)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| format!("端点 {id}")),
    }
}

/// 已被别的数据库占用的端点 → 说明。
fn taken_endpoints(databases: &DatabaseManager, current: &str) -> BTreeMap<u32, String> {
    let mut taken = BTreeMap::new();
    for other in databases.databases() {
        if other.path == current || other.network.is_none() {
            continue;
        }
        for (channel, endpoint) in &other.channel_map {
            taken.insert(*endpoint, format!("{} / {channel}", other.name));
        }
    }
    taken
}

/// 每个节点的 (名字, TX 数, RX 数)，一次扫完报文。
fn node_counts(database: &CanDatabase) -> Vec<(String, usize, usize)> {
    let mut counts: Vec<(String, usize, usize)> = database
        .nodes()
        .into_iter()
        .map(|node| (node, 0, 0))
        .collect();
    for info in database.messages() {
        for (node, tx, rx) in counts.iter_mut() {
            if database.network.is_some() {
                if node_is_tx(database, info, node) {
                    *tx += 1;
                } else {
                    *rx += 1;
                }
            } else {
                if info.senders.iter().any(|sender| sender == node) {
                    *tx += 1;
                }
                if info.receivers.iter().any(|receiver| receiver == node) {
                    *rx += 1;
                }
            }
        }
    }
    counts
}

/// 复刻 core 的 `message_is_tx`（单节点），免得每帧给每个节点建一次集合。
fn node_is_tx(database: &CanDatabase, info: &MessageInfo, node: &str) -> bool {
    let Some(network) = &database.network else {
        return info.senders.iter().any(|sender| sender == node);
    };
    match info.direction.as_str() {
        "rx" => info.sender == node,
        "tx" => network.ecu == node,
        _ => true,
    }
}

struct ChannelRow {
    channel: String,
    endpoint: Option<u32>,
    messages: usize,
}

struct NodeRow {
    name: String,
    tx: usize,
    rx: usize,
    selected: bool,
}

struct ChannelMapDialog {
    database: String,
    open: bool,
    rows: Vec<ChannelRow>,
    nodes: Vec<NodeRow>,
    taken: BTreeMap<u32, String>,
}

impl ChannelMapDialog {
    fn new(database: &CanDatabase, taken: BTreeMap<u32, String>) -> Self {
        let mut per_channel: BTreeMap<&str, usize> = BTreeMap::new();
        for info in database.messages() {
            if let Some(channel) = info.channel.as_deref() {
                *per_channel.entry(channel).or_default() += 1;
            }
        }
        let rows = database
            .channels()
            .into_iter()
            .map(|channel| {
                let endpoint = database.endpoint_for_channel(Some(&channel));
                let messages = per_channel.get(channel.as_str()).copied().unwrap_or(0);
                ChannelRow {
                    channel,
                    endpoint,
                    messages,
                }
            })
            .collect();
        let nodes = node_counts(database)
            .into_iter()
            .map(|(name, tx, rx)| NodeRow {
                selected: database.simulated_nodes.contains(&name),
                name,
                tx,
                rx,
            })
            .collect();
        Self {
            database: database.path.clone(),
            open: true,
            rows,
            nodes,
            taken,
        }
    }

    fn ui(&mut self, ui: &mut Ui, endpoints: &[(u32, String)]) -> Option<TreeEvent> {
        let mut result = None;
        let mut open = self.open;
        let mut chosen: Option<(usize, Option<u32>)> = None;
        let mut cancel = false;

        let mut options: Vec<(u32, String)> = endpoints
            .iter()
            .filter(|(id, _)| !self.taken.contains_key(id))
            .cloned()
            .collect();
        for row in &self.rows {
            if let Some(id) = row.endpoint {
                let known = options.iter().any(|(existing, _)| *existing == id);
                if !known && !self.taken.contains_key(&id) {
                    options.push((id, endpoint_label(endpoints, Some(id))));
                }
            }
        }
        options.sort_by_key(|(id, _)| *id);

        egui::Window::new("通道映射 / 模拟节点")
            .id(egui::Id::unique("busspy-channel-map"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_size([560.0, 460.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                theme::labelframe(ui, "通道 → 硬件端点", |ui| {
                    ui.label(
                        RichText::new(
                            "一个端点只能映射一个通道；未映射的通道不解码，报文仍可在发送页手动发送。",
                        )
                        .weak(),
                    );
                    ui.add_space(4.0);
                    for (index, row) in self.rows.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_sized([180.0, ROW_HEIGHT], Label::new(row.channel.clone()));
                            ui.add_sized(
                                [84.0, ROW_HEIGHT],
                                Label::new(RichText::new(format!("{} 条报文", row.messages)).weak()),
                            );
                            ComboBox::from_id_salt(("busspy-chanmap", index))
                                .width(180.0)
                                .selected_text(endpoint_label(endpoints, row.endpoint))
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(row.endpoint.is_none(), UNMAPPED).clicked()
                                    {
                                        chosen = Some((index, None));
                                    }
                                    for (id, label) in &options {
                                        if ui
                                            .selectable_label(row.endpoint == Some(*id), label)
                                            .clicked()
                                        {
                                            chosen = Some((index, Some(*id)));
                                        }
                                    }
                                });
                        });
                    }
                });

                ui.add_space(6.0);
                theme::labelframe(ui, "模拟节点（可多选）", |ui| {
                    ui.label(
                        RichText::new(
                            "勾选节点后，工具按该节点的方向收发它的报文；全部取消勾选表示仅监听，不发送任何节点报文。",
                        )
                        .weak(),
                    );
                    ui.add_space(4.0);
                    ScrollArea::vertical()
                        .max_height(220.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for row in self.nodes.iter_mut() {
                                let text = format!(
                                    "{:<12}  TX {:>3} / RX {:>3}",
                                    row.name, row.tx, row.rx
                                );
                                if ui
                                    .add(Button::selectable(row.selected, text).truncate())
                                    .clicked()
                                {
                                    row.selected = !row.selected;
                                }
                            }
                        });
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::outline_button("全选", SECONDARY)).clicked() {
                        self.nodes.iter_mut().for_each(|row| row.selected = true);
                    }
                    if ui.add(theme::outline_button("清空", SECONDARY)).clicked() {
                        self.nodes.iter_mut().for_each(|row| row.selected = false);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(theme::primary_button("确定")).clicked() {
                            result = Some(TreeEvent::ApplyChannelMap {
                                database: self.database.clone(),
                                mapping: self
                                    .rows
                                    .iter()
                                    .filter_map(|row| {
                                        row.endpoint.map(|endpoint| (row.channel.clone(), endpoint))
                                    })
                                    .collect(),
                                simulated: self
                                    .nodes
                                    .iter()
                                    .filter(|row| row.selected)
                                    .map(|row| row.name.clone())
                                    .collect(),
                            });
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if let Some((index, endpoint)) = chosen {
            self.rows[index].endpoint = endpoint;
            if let Some(endpoint) = endpoint {
                for (other, row) in self.rows.iter_mut().enumerate() {
                    if other != index && row.endpoint == Some(endpoint) {
                        row.endpoint = None;
                    }
                }
            }
        }
        self.open = open && !cancel && result.is_none();
        result
    }
}

/// 把节点角色落到数据库上；清 Override、刷新视图、标脏仍由主代理做。
pub fn set_node_role(database: &mut CanDatabase, node: &str, role: NodeRole) {
    let mut simulated = database.simulated_nodes.clone();
    let mut monitored = database.monitored_nodes.clone();
    match role {
        NodeRole::Simulated => {
            simulated.insert(node.to_string());
            monitored.remove(node);
        }
        NodeRole::Monitored => {
            simulated.remove(node);
            monitored.insert(node.to_string());
        }
        NodeRole::Ignored => {
            simulated.remove(node);
            monitored.remove(node);
        }
    }
    let simulated: Vec<String> = simulated.into_iter().collect();
    let monitored: Vec<String> = monitored.into_iter().collect();
    database.set_selection(None, Some(&simulated), Some(&monitored));
}

/// 除模拟节点外全部转监视。
pub fn monitor_all_nodes(database: &mut CanDatabase) {
    let simulated: Vec<String> = database.simulated_nodes.iter().cloned().collect();
    let monitored: Vec<String> = database
        .nodes()
        .into_iter()
        .filter(|node| !database.simulated_nodes.contains(node))
        .collect();
    database.set_selection(None, Some(&simulated), Some(&monitored));
}

/// 清空全部监视节点，模拟节点不动。
pub fn clear_monitored_nodes(database: &mut CanDatabase) {
    let simulated: Vec<String> = database.simulated_nodes.iter().cloned().collect();
    database.set_selection(None, Some(&simulated), Some(&[]));
}

/// 应用通道映射与模拟节点；监视节点保持数据库现状。
pub fn apply_channel_map(
    database: &mut CanDatabase,
    mapping: &[(String, u32)],
    simulated: &[String],
) {
    database.set_channel_map(mapping);
    database.set_selection(None, Some(simulated), None);
}
