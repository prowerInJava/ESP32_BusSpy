//! 信号页 —— 仿 CANoe 的 Data 窗口 / TSMaster 的信号面板。
//!
//! 从已加载的数据库里挑信号加入监视列表，实时显示物理值。**只解码被监视的那些
//! 报文**：监视 20 个信号就只解 20 条报文，和总线上跑了多少帧无关。

use std::collections::{BTreeSet, HashMap};

use busspy_core::bstp::{self, Frame};
use busspy_core::codec::SignalValues;
use busspy_core::database::{
    normalise_path, CanDatabase, DatabaseManager, MessageInfo, SignalInfo,
};
use busspy_core::device::Device;
use busspy_core::e2e::E2EConfig;
use busspy_core::tracebuf::TraceBuffer;
use egui::{
    Align, Align2, Button, Color32, Key, Label, Layout, RichText, ScrollArea, Sense, TextEdit, Ui,
    UiBuilder, Vec2,
};
use serde_json::{json, Value};

use super::graph::{format_g, role_background};
use super::picker::{PickMessage, PickSignal, Picker};
use super::theme::{self, DANGER, INFO, WARNING};

const ROW_HEIGHT: f32 = 18.0;
const HINT: &str = "绿色改值立即发送；黄色改值 Override，下一真实帧恢复";

struct Column {
    title: &'static str,
    width: f32,
}

/// 节点列固定宽度（节点名很短）；注释列排在节点后面，吃掉剩下的宽度。
const COLUMNS: [Column; 10] = [
    Column {
        title: "物理通道",
        width: 100.0,
    },
    Column {
        title: "报文",
        width: 150.0,
    },
    Column {
        title: "ID",
        width: 76.0,
    },
    Column {
        title: "方向",
        width: 46.0,
    },
    Column {
        title: "信号",
        width: 170.0,
    },
    Column {
        title: "值",
        width: 110.0,
    },
    Column {
        title: "单位",
        width: 56.0,
    },
    Column {
        title: "范围",
        width: 110.0,
    },
    Column {
        title: "更新次数",
        width: 64.0,
    },
    Column {
        title: "E2E",
        width: 84.0,
    },
];
const NODE_WIDTH: f32 = 130.0;
/// 注释列的最小宽度：窗口再窄也保住这么多，窄到放不下就整表溢出。
const COMMENT_MIN_WIDTH: f32 = 180.0;

/// 黄色节点的软件 Override：按（数据库, 报文, 信号）记值，带上改值那一刻的帧令牌，
/// 下一条真实帧到来即失效 —— 总线上的值才是权威。
#[derive(Default)]
pub struct Overrides {
    records: Vec<Record>,
}

struct Record {
    db_id: u64,
    message: String,
    signal: String,
    value: f64,
    token: (u64, Vec<u8>),
}

impl Overrides {
    pub fn set(&mut self, info: &MessageInfo, signal: &str, value: f64, frame: &Frame) {
        self.records.retain(|record| {
            !(record.db_id == info.db_id()
                && record.message == info.name
                && record.signal == signal)
        });
        self.records.push(Record {
            db_id: info.db_id(),
            message: info.name.clone(),
            signal: signal.to_string(),
            value,
            token: (frame.ts_us, frame.data.clone()),
        });
    }

    /// 解码后调用：令牌对不上的记录先作废，再把还活着的值盖到解码结果上。
    pub fn apply(&mut self, info: &MessageInfo, frame: &Frame, values: &mut SignalValues) {
        self.records.retain(|record| {
            record.db_id != info.db_id()
                || record.message != info.name
                || record.token == (frame.ts_us, frame.data.clone())
        });
        for record in &self.records {
            if record.db_id == info.db_id() && record.message == info.name {
                values.set(&record.signal, record.value);
            }
        }
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// 节点角色变了：作废这个节点名下的全部 Override。
    pub fn clear_for_node(&mut self, database: &CanDatabase, node: &str) {
        let owned: BTreeSet<&str> = database
            .messages()
            .iter()
            .filter(|info| message_has_node(database, info, node))
            .map(|info| info.name.as_str())
            .collect();
        let id = database.id();
        self.records
            .retain(|record| record.db_id != id || !owned.contains(record.message.as_str()));
    }
}

/// 一条报文算不算某个节点发的（对齐 Python `_message_nodes`）。
fn message_has_node(database: &CanDatabase, info: &MessageInfo, node: &str) -> bool {
    if database.network.is_some() {
        if info.direction == "tx" {
            return database.ecu() == Some(node);
        }
        return info.sender == node;
    }
    info.senders.iter().any(|sender| sender == node)
}

struct WatchItem {
    message: MessageInfo,
    signal: SignalInfo,
    database_path: String,
    direction: &'static str,
    value: Option<f64>,
    updates: u64,
    e2e: String,
}

impl WatchItem {
    fn same(&self, other: &WatchItem) -> bool {
        self.database_path == other.database_path
            && self.message.chn == other.message.chn
            && self.message.channel == other.message.channel
            && self.message.frame_id == other.message.frame_id
            && self.message.is_extended == other.message.is_extended
            && self.signal.name == other.signal.name
    }

    /// 注释列与注释过滤用：信号没写注释就退到报文注释。
    fn comment_text(&self) -> &str {
        if self.signal.comment.is_empty() {
            &self.message.comment
        } else {
            &self.signal.comment
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DirFilter {
    #[default]
    All,
    Tx,
    Rx,
}

impl DirFilter {
    fn text(self) -> &'static str {
        match self {
            DirFilter::All => "ALL",
            DirFilter::Tx => "TX",
            DirFilter::Rx => "RX",
        }
    }
}

/// 值单元格提交的改值请求：绿色节点立即发一帧，黄色节点记 Override。
pub struct Edit {
    pub message: MessageInfo,
    pub signal: SignalInfo,
    pub frame: Frame,
    pub text: String,
}

struct Editor {
    item: usize,
    text: String,
    focused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterKind {
    Message,
    Signal,
    Direction,
    Comment,
}

/// 表头点出来的过滤小窗：Python 版是点表头弹对话框，egui 里做成小窗口。
struct FilterDialog {
    kind: FilterKind,
    text: String,
    focused: bool,
}

#[derive(Default)]
pub struct SignalPage {
    items: Vec<WatchItem>,
    channels: Vec<String>,
    channel: String,
    filter_message: String,
    filter_signal: String,
    filter_comment: String,
    dir_filter: DirFilter,
    filter_dialog: Option<FilterDialog>,
    selected: Vec<usize>,
    picker: Picker,
    editor: Option<Editor>,
    notice: Option<String>,
    node_label: String,
}

impl SignalPage {
    pub fn new() -> Self {
        Self {
            channel: "ALL".to_string(),
            ..Self::default()
        }
    }

    // ---------- 刷新 ----------

    /// 每个 tick 调一次：同步通道与节点标签，再按报文分组惰性解码。
    pub fn refresh(
        &mut self,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        overrides: &mut Overrides,
    ) {
        self.sync_channel(databases);
        if self.items.is_empty() {
            return;
        }
        // 模拟节点变了，方向列要跟着变。
        for item in &mut self.items {
            item.direction = direction_for(databases, &item.message);
        }

        let latest: HashMap<(u8, u32, bool), Frame> = buffer
            .aggregates()
            .into_iter()
            .filter_map(|aggregate| {
                let key = (aggregate.chn, aggregate.can_id, aggregate.ide);
                aggregate.last.map(|frame| (key, frame))
            })
            .collect();

        // 一条报文只解码一次，供它所有被监视信号共享。
        let mut decoded: HashMap<MessageKey, Option<SignalValues>> = HashMap::new();
        let mut e2e: HashMap<MessageKey, String> = HashMap::new();
        for item in &mut self.items {
            let Some(chn) = u8::try_from(item.message.chn).ok() else {
                continue;
            };
            let Some(frame) =
                latest.get(&(chn, item.message.frame_id as u32, item.message.is_extended))
            else {
                continue;
            };
            let key = message_key(&item.message);
            let values = decoded.entry(key.clone()).or_insert_with(|| {
                let mut values = databases.decode_message(&item.message, &frame.data)?;
                overrides.apply(&item.message, frame, &mut values);
                Some(values)
            });
            let Some(values) = values.as_ref() else {
                continue;
            };
            let Some(value) = values.get(&item.signal.name) else {
                continue;
            };
            item.updates += 1;
            item.value = Some(value);
            if let Some(config) = databases.e2e_config_for_message(&item.message) {
                item.e2e = e2e
                    .entry(key)
                    .or_insert_with(|| e2e_text(config, &frame.data))
                    .clone();
            }
        }
    }

    fn sync_channel(&mut self, databases: &DatabaseManager) {
        self.node_label = match databases
            .databases()
            .iter()
            .find(|database| database.network.is_some())
        {
            Some(database) => format!(
                "模拟: {} | 监视: {}",
                join_or_dash(&database.simulated_nodes),
                join_or_dash(&database.monitored_nodes)
            ),
            None => "模拟节点: raw / 无 ARXML".to_string(),
        };
        let mut channels = vec!["ALL".to_string()];
        for database in databases.databases() {
            for channel in database.mapped_channels() {
                if !channels.contains(&channel) {
                    channels.push(channel);
                }
            }
        }
        if !channels.contains(&self.channel) {
            self.channel = "ALL".to_string();
        }
        self.channels = channels;
    }

    // ---------- 列表维护 ----------

    pub fn clear(&mut self) {
        self.items.clear();
        self.selected.clear();
        self.editor = None;
    }

    fn remove_selected(&mut self) {
        let mut selected = std::mem::take(&mut self.selected);
        selected.sort_unstable_by(|left, right| right.cmp(left));
        for index in selected {
            if index < self.items.len() {
                self.items.remove(index);
            }
        }
        self.editor = None;
    }

    /// 数据库树「添加到信号监视」：返回真正新增的条数。
    pub fn add_pairs(
        &mut self,
        pairs: &[(&MessageInfo, &SignalInfo)],
        databases: &DatabaseManager,
    ) -> usize {
        let before = self.items.len();
        for (info, signal) in pairs {
            self.add_item(info, signal, databases);
        }
        self.items.len() - before
    }

    fn add_item(
        &mut self,
        info: &MessageInfo,
        signal: &SignalInfo,
        databases: &DatabaseManager,
    ) -> bool {
        let item = WatchItem {
            message: info.clone(),
            signal: signal.clone(),
            database_path: databases
                .database_for_message(info)
                .map(|database| database.path.clone())
                .unwrap_or_default(),
            direction: direction_for(databases, info),
            value: None,
            updates: 0,
            e2e: "-".to_string(),
        };
        if self.items.iter().any(|existing| existing.same(&item)) {
            return false;
        }
        self.items.push(item);
        true
    }

    // ---------- 工程序列化 ----------

    pub fn to_config(&self) -> Vec<Value> {
        self.items
            .iter()
            .map(|item| {
                json!({
                    "message": item.message.name,
                    "signal": item.signal.name,
                    "database": item.database_path,
                    "channel": item.message.channel,
                    "chn": item.message.chn,
                    "frame_id": item.message.frame_id,
                    "is_extended": item.message.is_extended,
                })
            })
            .collect()
    }

    /// 返回没能还原的监视项，交给调用方记日志。
    pub fn from_config(&mut self, items: &[Value], databases: &DatabaseManager) -> Vec<String> {
        self.clear();
        let mut warnings = Vec::new();
        for entry in items {
            let Some(object) = entry.as_object() else {
                continue;
            };
            let name = object
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let signal_name = object
                .get("signal")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let database = object.get("database").and_then(Value::as_str);
            let channel = object.get("channel").and_then(Value::as_str);
            let chn = object.get("chn").and_then(Value::as_u64);
            let frame_id = object.get("frame_id").and_then(Value::as_i64);
            let is_extended = object.get("is_extended").and_then(Value::as_bool);

            let candidates: Vec<&MessageInfo> = databases
                .databases()
                .iter()
                .filter(|candidate| {
                    database
                        .is_none_or(|path| normalise_path(&candidate.path) == normalise_path(path))
                })
                .flat_map(|candidate| candidate.messages().iter())
                .filter(|info| {
                    info.name == name
                        && channel.is_none_or(|channel| info.channel.as_deref() == Some(channel))
                        && (channel.is_some() || chn.is_none_or(|chn| info.chn == chn as u32))
                        && frame_id.is_none_or(|frame_id| info.frame_id == frame_id)
                        && is_extended.is_none_or(|value| info.is_extended == value)
                })
                .collect();
            if candidates.len() > 1 {
                warnings.push(format!(
                    "工程监视项匹配到多个数据库定义，需重新选择后保存：{name} / {signal_name}"
                ));
                continue;
            }
            let Some(info) = candidates.first().copied() else {
                warnings.push(format!(
                    "工程监视项未找到报文定义，已跳过：{name} / {signal_name}"
                ));
                continue;
            };
            let Some(signal) = info
                .signals
                .iter()
                .find(|signal| signal.name == signal_name)
            else {
                warnings.push(format!(
                    "工程监视项未找到信号定义，已跳过：{name} / {signal_name}"
                ));
                continue;
            };
            self.add_item(info, signal, databases);
        }
        warnings
    }

    // ---------- 界面 ----------

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        device: Option<&Device>,
    ) -> Option<Edit> {
        self.toolbar(ui, databases, device);
        ui.separator();
        let mut edit = None;
        self.table(ui, buffer, databases, &mut edit);
        self.filter_window(ui);
        if let Some(picks) = self.picker.window(ui, "signal_picker") {
            for (message_index, signal_index) in picks {
                let pick = &self.picker.messages[message_index];
                let Some(info) = databases
                    .messages_for_identity(
                        &pick.name,
                        pick.frame_id,
                        pick.is_extended,
                        Some(pick.chn),
                        pick.channel.as_deref(),
                        pick.database.as_deref(),
                    )
                    .first()
                    .copied()
                else {
                    continue;
                };
                let Some(signal) = info.signals.get(signal_index) else {
                    continue;
                };
                self.add_item(info, signal, databases);
            }
        }
        self.notice_window(ui);
        edit
    }

    fn toolbar(&mut self, ui: &mut Ui, databases: &DatabaseManager, device: Option<&Device>) {
        ui.horizontal(|ui| {
            ui.label("ARXML 通道");
            egui::ComboBox::from_id_salt("signal_channel")
                .selected_text(&self.channel)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for channel in self.channels.clone() {
                        ui.selectable_value(&mut self.channel, channel.clone(), channel);
                    }
                });
            if ui.add(theme::primary_button("添加信号…")).clicked() {
                self.open_picker(databases, device, false);
            }
            let rx_label = match self.selected_channel() {
                Some(channel) => format!("选择 {channel} RX 信号…"),
                None => "选择所有通道 RX 信号…".to_string(),
            };
            if ui.add(theme::outline_button(&rx_label, INFO)).clicked() {
                self.open_picker(databases, device, true);
            }
            ui.add_space(8.0);
            if ui.add(theme::outline_button("删除选中", DANGER)).clicked() {
                self.remove_selected();
            }
            if ui.add(theme::outline_button("清空监视", WARNING)).clicked() {
                self.clear();
            }
            // 提示与节点标签靠右：先量宽度，够宽才留空隙，窄窗口里直接跟在后面不重叠。
            let gap = ui.spacing().item_spacing.x;
            let needed = text_width(ui, HINT) + text_width(ui, &self.node_label) + gap * 2.0;
            let rest = ui.available_width();
            if rest > needed {
                ui.add_space(rest - needed);
            }
            let weak = ui.visuals().weak_text_color();
            ui.label(RichText::new(HINT).color(weak));
            ui.label(RichText::new(&self.node_label).color(weak));
        });
    }

    fn table(
        &mut self,
        ui: &mut Ui,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        edit: &mut Option<Edit>,
    ) {
        let fixed: f32 = COLUMNS.iter().map(|column| column.width).sum::<f32>() + NODE_WIDTH;
        let comment_width = (ui.available_width() - fixed).max(COMMENT_MIN_WIDTH);
        let dark = ui.visuals().dark_mode;
        let selection_fill = ui.visuals().selection.bg_fill;
        let header_fill = ui.visuals().faint_bg_color;
        let visible: Vec<usize> = (0..self.items.len())
            .filter(|&index| self.passes(&self.items[index]))
            .collect();

        // 表头：报文/ID、方向、信号、注释四列可点，点开过滤小窗（Python 版是点表头弹对话框）。
        let mut want_filter: Option<usize> = None;
        let mut want_comment_filter = false;
        egui::Frame::NONE.fill(header_fill).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (index, column) in COLUMNS.iter().enumerate() {
                    let rich = RichText::new(self.heading(index)).strong();
                    if matches!(index, 1 | 2 | 3 | 4) {
                        let response = ui.add_sized(
                            [column.width, ROW_HEIGHT],
                            Button::new(rich.underline()).frame(false).truncate(),
                        );
                        if response.clicked() {
                            want_filter = Some(index);
                        }
                        response.on_hover_text("点击过滤");
                    } else {
                        ui.add_sized([column.width, ROW_HEIGHT], Label::new(rich).truncate());
                    }
                }
                ui.add_sized(
                    [NODE_WIDTH, ROW_HEIGHT],
                    Label::new(RichText::new("节点").strong()).truncate(),
                );
                let response = ui.add_sized(
                    [comment_width, ROW_HEIGHT],
                    Button::new(RichText::new(self.comment_heading()).strong().underline())
                        .frame(false)
                        .truncate(),
                );
                if response.clicked() {
                    want_comment_filter = true;
                }
                response.on_hover_text("点击过滤");
            });
        });
        ui.separator();
        if let Some(index) = want_filter {
            let (kind, text) = match index {
                1 | 2 => (FilterKind::Message, self.filter_message.clone()),
                3 => (FilterKind::Direction, String::new()),
                _ => (FilterKind::Signal, self.filter_signal.clone()),
            };
            self.filter_dialog = Some(FilterDialog {
                kind,
                text,
                focused: false,
            });
        }
        if want_comment_filter {
            self.filter_dialog = Some(FilterDialog {
                kind: FilterKind::Comment,
                text: self.filter_comment.clone(),
                focused: false,
            });
        }

        let mut toggles: Vec<usize> = Vec::new();
        let mut commit: Option<(usize, String)> = None;
        let mut cancel = false;
        let mut want_edit: Option<usize> = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ROW_HEIGHT, visible.len(), |ui, range| {
                let Self {
                    items,
                    editor,
                    selected,
                    ..
                } = self;
                for &index in &visible[range] {
                    let item = &items[index];
                    let role = databases.message_role(Some(&item.message));
                    let is_selected = selected.contains(&index);
                    let fill = if is_selected {
                        selection_fill
                    } else {
                        role_background(role, dark).unwrap_or(Color32::TRANSPARENT)
                    };
                    let (row_rect, row_response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), ROW_HEIGHT),
                        Sense::click(),
                    );
                    ui.painter().rect_filled(row_rect, 0.0, fill);
                    ui.scope_builder(
                        UiBuilder::new()
                            .max_rect(row_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            cell(
                                ui,
                                COLUMNS[0].width,
                                &channel_text(item.message.chn),
                                true,
                                false,
                            );
                            cell(ui, COLUMNS[1].width, &item.message.name, false, false);
                            cell(ui, COLUMNS[2].width, &item.message.id_text(), true, true);
                            cell(ui, COLUMNS[3].width, item.direction, true, false);
                            cell(ui, COLUMNS[4].width, &item.signal.name, false, false);
                            match editor.as_mut() {
                                Some(state) if state.item == index => {
                                    let response = ui.add(
                                        TextEdit::singleline(&mut state.text)
                                            .desired_width(COLUMNS[5].width - 4.0),
                                    );
                                    if !state.focused {
                                        response.request_focus();
                                        state.focused = true;
                                    }
                                    let focused = response.has_focus() || response.lost_focus();
                                    let enter = ui.input(|input| input.key_pressed(Key::Enter));
                                    let escape = ui.input(|input| input.key_pressed(Key::Escape));
                                    if focused && enter {
                                        commit = Some((index, state.text.clone()));
                                    } else if (focused && escape) || response.lost_focus() {
                                        cancel = true;
                                    }
                                }
                                _ => {
                                    let response = ui.add_sized(
                                        [COLUMNS[5].width, ROW_HEIGHT],
                                        Button::new(RichText::new(value_text(item)).monospace())
                                            .frame(false)
                                            .truncate(),
                                    );
                                    if response.double_clicked() {
                                        want_edit = Some(index);
                                    } else if response.clicked() {
                                        toggles.push(index);
                                    }
                                }
                            }
                            cell(ui, COLUMNS[6].width, &item.signal.unit, true, false);
                            cell(ui, COLUMNS[7].width, &item.signal.range_text(), true, false);
                            cell(ui, COLUMNS[8].width, &item.updates.to_string(), true, true);
                            cell(ui, COLUMNS[9].width, &item.e2e, true, false);
                            cell(ui, NODE_WIDTH, &item.message.sender_name(), true, false);
                            cell_note(ui, comment_width, item.comment_text());
                        },
                    );
                    if row_response.clicked() {
                        toggles.push(index);
                    }
                }
            });

        for index in toggles {
            let ctrl = ui.input(|input| input.modifiers.ctrl);
            if ctrl {
                match self.selected.iter().position(|item| *item == index) {
                    Some(position) => {
                        self.selected.remove(position);
                    }
                    None => self.selected.push(index),
                }
            } else {
                self.selected.clear();
                self.selected.push(index);
            }
        }

        if let Some(index) = want_edit {
            let item = &self.items[index];
            match latest_frame(buffer, &item.message) {
                Some(_) => {
                    let text = item
                        .value
                        .map(|value| format_g(value, 6))
                        .unwrap_or_default();
                    self.editor = Some(Editor {
                        item: index,
                        text,
                        focused: false,
                    });
                }
                None => {
                    self.notice = Some(format!("没有收到过 {}，无法注入信号", item.message.name));
                }
            }
        }
        let committed = commit.is_some();
        if let Some((index, text)) = commit {
            let item = &self.items[index];
            match latest_frame(buffer, &item.message) {
                Some(frame) => {
                    *edit = Some(Edit {
                        message: item.message.clone(),
                        signal: item.signal.clone(),
                        frame,
                        text,
                    });
                }
                None => {
                    self.notice = Some(format!("没有收到过 {}，无法注入信号", item.message.name));
                }
            }
        }
        if committed || cancel {
            self.editor = None;
        }
    }

    fn heading(&self, index: usize) -> String {
        let title = COLUMNS[index].title;
        match index {
            1 | 2 => {
                if self.filter_message.trim().is_empty() {
                    title.to_string()
                } else {
                    format!("{title} *")
                }
            }
            3 => match self.dir_filter {
                DirFilter::All => title.to_string(),
                filter => format!("{title} [{}]", filter.text()),
            },
            4 => {
                if self.filter_signal.trim().is_empty() {
                    title.to_string()
                } else {
                    format!("{title} *")
                }
            }
            _ => title.to_string(),
        }
    }

    /// 注释列标题：有过滤时带星号。
    fn comment_heading(&self) -> String {
        if self.filter_comment.trim().is_empty() {
            "注释".to_string()
        } else {
            "注释 *".to_string()
        }
    }

    fn filter_window(&mut self, ui: &mut Ui) {
        let Some(mut dialog) = self.filter_dialog.take() else {
            return;
        };
        let kind = dialog.kind;
        let current = self.dir_filter;
        let title = match kind {
            FilterKind::Message => "过滤报文/ID",
            FilterKind::Signal => "过滤信号",
            FilterKind::Direction => "过滤方向",
            FilterKind::Comment => "过滤注释",
        };
        let mut open = true;
        let mut apply = false;
        let mut clear = false;
        let mut chosen: Option<DirFilter> = None;
        egui::Window::new(title)
            .id(egui::Id::unique("signal_filter"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                if kind == FilterKind::Direction {
                    ui.horizontal(|ui| {
                        for filter in [DirFilter::All, DirFilter::Tx, DirFilter::Rx] {
                            if ui
                                .selectable_label(current == filter, filter.text())
                                .clicked()
                            {
                                chosen = Some(filter);
                            }
                        }
                    });
                    return;
                }
                ui.label("输入包含的文本（空 = 全部）");
                let response = ui.add(TextEdit::singleline(&mut dialog.text).desired_width(240.0));
                if !dialog.focused {
                    response.request_focus();
                    dialog.focused = true;
                }
                if ui.input(|input| input.key_pressed(Key::Enter)) {
                    apply = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("应用").clicked() {
                        apply = true;
                    }
                    if ui.button("清除").clicked() {
                        clear = true;
                    }
                });
            });

        if let Some(filter) = chosen {
            self.dir_filter = filter;
        }
        if apply || clear {
            let value = if clear {
                String::new()
            } else {
                dialog.text.trim().to_string()
            };
            match kind {
                FilterKind::Message => self.filter_message = value,
                FilterKind::Signal => self.filter_signal = value,
                FilterKind::Comment => self.filter_comment = value,
                FilterKind::Direction => {}
            }
        }
        if open && !apply && !clear && chosen.is_none() {
            self.filter_dialog = Some(dialog);
        }
    }

    fn passes(&self, item: &WatchItem) -> bool {
        if !self.channel_matches(&item.message) {
            return false;
        }
        let wanted = self.filter_message.trim().to_lowercase();
        if !wanted.is_empty()
            && !item.message.name.to_lowercase().contains(&wanted)
            && !item.message.id_text().to_lowercase().contains(&wanted)
        {
            return false;
        }
        let wanted = self.filter_signal.trim().to_lowercase();
        if !wanted.is_empty() && !item.signal.name.to_lowercase().contains(&wanted) {
            return false;
        }
        let wanted = self.filter_comment.trim().to_lowercase();
        if !wanted.is_empty() && !item.comment_text().to_lowercase().contains(&wanted) {
            return false;
        }
        match self.dir_filter {
            DirFilter::All => true,
            DirFilter::Tx => item.direction == "TX",
            DirFilter::Rx => item.direction == "RX",
        }
    }

    fn selected_channel(&self) -> Option<&str> {
        if self.channel.is_empty() || self.channel == "ALL" {
            None
        } else {
            Some(&self.channel)
        }
    }

    fn channel_matches(&self, info: &MessageInfo) -> bool {
        self.selected_channel()
            .is_none_or(|channel| info.channel.as_deref() == Some(channel))
    }

    fn open_picker(&mut self, databases: &DatabaseManager, device: Option<&Device>, rx_only: bool) {
        let channel = self.selected_channel().map(str::to_string);
        let capabilities = device.map(|device| device.capabilities());
        let present = |chn: u32| match &capabilities {
            None => true,
            // 能力未知时不筛，否则连上设备后一个信号都挑不出来。
            Some(capabilities) if capabilities.available_channels().is_empty() => true,
            Some(capabilities) => u8::try_from(chn).is_ok_and(|chn| capabilities.is_present(chn)),
        };

        let mapped = databases
            .databases()
            .iter()
            .flat_map(|database| database.mapped_channels())
            .next()
            .is_some();
        if rx_only && channel.is_none() && !mapped {
            self.notice =
                Some("请先加载 ARXML 并在「数据库 -> 通道映射…」里把通道映射到端点。".to_string());
            return;
        }

        let mut messages: Vec<PickMessage> = Vec::new();
        for database in databases.databases() {
            if rx_only && database.network.is_none() {
                continue;
            }
            for info in database.messages() {
                if database.network.is_some()
                    && database
                        .endpoint_for_channel(info.channel.as_deref())
                        .is_none()
                {
                    continue;
                }
                if !self.channel_matches(info) || !present(info.chn) {
                    continue;
                }
                if rx_only && (info.signals.is_empty() || !database.message_is_rx(info, None)) {
                    continue;
                }
                messages.push(PickMessage {
                    name: info.name.clone(),
                    id_text: info.id_text(),
                    frame_id: info.frame_id,
                    is_extended: info.is_extended,
                    chn: info.chn,
                    channel: info.channel.clone(),
                    database: Some(database.path.clone()),
                    comment: info.comment.clone(),
                    signals: info
                        .signals
                        .iter()
                        .map(|signal| PickSignal {
                            name: signal.name.clone(),
                            unit: signal.unit.clone(),
                            comment: signal.comment.clone(),
                        })
                        .collect(),
                });
            }
        }
        if messages.is_empty() {
            self.notice = Some(match (rx_only, &channel) {
                (true, Some(channel)) => {
                    format!("ARXML 通道 {channel} 没有当前模拟节点接收的信号。")
                }
                (true, None) => "所有已映射的 ARXML 通道都没有当前模拟节点接收的信号。".to_string(),
                (false, _) => "请先通过「数据库 -> 加载 DBC/ARXML」载入数据库".to_string(),
            });
            return;
        }
        self.picker = Picker::new(messages);
    }

    fn notice_window(&mut self, ui: &mut Ui) {
        let Some(text) = self.notice.clone() else {
            return;
        };
        let mut open = true;
        let mut closed = false;
        egui::Window::new("提示")
            .open(&mut open)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(text);
                if ui.button("确定").clicked() {
                    closed = true;
                }
            });
        if closed || !open {
            self.notice = None;
        }
    }
}

type MessageKey = (u64, String, u32, i64, bool);

fn message_key(info: &MessageInfo) -> MessageKey {
    (
        info.db_id(),
        info.name.clone(),
        info.chn,
        info.frame_id,
        info.is_extended,
    )
}

fn direction_for(databases: &DatabaseManager, info: &MessageInfo) -> &'static str {
    match databases.database_for_message(info) {
        Some(database) if database.message_is_tx(info, None) => "TX",
        Some(_) => "RX",
        None => "-",
    }
}

fn latest_frame(buffer: &TraceBuffer, info: &MessageInfo) -> Option<Frame> {
    let chn = u8::try_from(info.chn).ok()?;
    buffer
        .aggregates()
        .into_iter()
        .find(|aggregate| {
            aggregate.chn == chn
                && aggregate.can_id == info.frame_id as u32
                && aggregate.ide == info.is_extended
        })
        .and_then(|aggregate| aggregate.last)
}

fn channel_text(chn: u32) -> String {
    match u8::try_from(chn) {
        Ok(chn) => bstp::channel_name(chn).to_string(),
        Err(_) => chn.to_string(),
    }
}

fn value_text(item: &WatchItem) -> String {
    let Some(value) = item.value else {
        return "-".to_string();
    };
    let shown = format_g(value, 6);
    match item
        .signal
        .choices
        .iter()
        .find(|(number, _)| *number == value.trunc() as i64)
    {
        Some((_, label)) => format!("{shown} ({label})"),
        None => shown,
    }
}

fn e2e_text(config: &E2EConfig, data: &[u8]) -> String {
    let ok = config.check(data).iter().all(|(_, ok, _)| *ok);
    let mut profiles: Vec<&str> = config
        .groups
        .iter()
        .map(|group| group.profile.as_str())
        .collect();
    profiles.sort_unstable();
    profiles.dedup();
    format!("{} {}", profiles.join("/"), if ok { "OK" } else { "FAIL" })
}

fn join_or_dash(nodes: &BTreeSet<String>) -> String {
    if nodes.is_empty() {
        "-".to_string()
    } else {
        nodes.iter().cloned().collect::<Vec<_>>().join(", ")
    }
}

fn cell(ui: &mut Ui, width: f32, text: &str, center: bool, monospace: bool) {
    let mut rich = RichText::new(text);
    if monospace {
        rich = rich.monospace();
    }
    if center {
        ui.allocate_ui_with_layout(
            Vec2::new(width, ROW_HEIGHT),
            Layout::top_down(Align::Center),
            |ui| {
                ui.add(Label::new(rich).truncate().selectable(false));
            },
        );
    } else {
        ui.add_sized(
            [width, ROW_HEIGHT],
            Label::new(rich).truncate().selectable(false),
        );
    }
}

/// 可截断的注释单元格：悬停给全文。
fn cell_note(ui: &mut Ui, width: f32, text: &str) {
    let response = ui.add_sized(
        [width, ROW_HEIGHT],
        Label::new(RichText::new(text)).truncate().selectable(false),
    );
    if !text.is_empty() {
        response.on_hover_text(text.to_string());
    }
}

fn text_width(ui: &Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER)
        .size()
        .x
}
