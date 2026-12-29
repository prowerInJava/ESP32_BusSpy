//! 发送页 —— 仿 CANoe 的 Interactive Generator / TSMaster 发送面板。
//! 周期发送下发到固件本地调度；E2E 周期发送没有独立线程，只能跟着界面刷新节拍走。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use busspy_core::bstp::{self, Frame};
use busspy_core::database::{DatabaseManager, MessageInfo};
use busspy_core::device::{Device, DeviceCapabilities};
use busspy_core::e2e::E2EConfig;
use egui::{
    Align, Align2, Button, Color32, Key, Label, Layout, Rect, Response, RichText, ScrollArea, Sense,
    TextEdit, Ui, UiBuilder, Vec2,
};
use serde_json::{json, Value};

use super::filer::{FileFilter, FileMode, FileOutcome, FilePicker, FileRequest};
use super::graph::format_g;
use super::theme::{self, DANGER, INFO, SECONDARY, SUCCESS, WARNING};

const ROW_HEIGHT: f32 = 18.0;
const SLOT_SYNC: Duration = Duration::from_millis(500);
const SEND_TIMEOUT: Duration = Duration::from_secs(1);
const PICK_LIMIT: usize = 2000;

const ALL_CHANNELS: [u8; 6] = [
    bstp::chn::CANFD_1,
    bstp::chn::CAN_CLASSIC_1,
    bstp::chn::ETH,
    bstp::chn::CANFD_2,
    bstp::chn::CAN_CLASSIC_2,
    bstp::chn::CAN_CLASSIC_3,
];

struct Column {
    title: &'static str,
    width: f32,
    left: bool,
}

/// 最后一列宽度为 0：吃掉剩余空间。
const COLUMNS: [Column; 8] = [
    Column { title: "名称", width: 150.0, left: false },
    Column { title: "状态", width: 58.0, left: false },
    Column { title: "通道", width: 70.0, left: false },
    Column { title: "ID", width: 86.0, left: false },
    Column { title: "类型", width: 88.0, left: false },
    Column { title: "长度", width: 50.0, left: false },
    Column { title: "周期ms", width: 70.0, left: false },
    Column { title: "数据", width: 0.0, left: true },
];

const PICK_COLUMNS: [Column; 4] = [
    Column { title: "ID", width: 90.0, left: false },
    Column { title: "名称", width: 0.0, left: true },
    Column { title: "长度", width: 60.0, left: false },
    Column { title: "周期ms", width: 80.0, left: false },
];

const SIGNAL_COLUMNS: [Column; 5] = [
    Column { title: "信号", width: 240.0, left: true },
    Column { title: "物理值", width: 130.0, left: false },
    Column { title: "单位", width: 70.0, left: false },
    Column { title: "范围", width: 150.0, left: false },
    Column { title: "选项", width: 0.0, left: true },
];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum StateFilter {
    #[default]
    All,
    Running,
    Stopped,
}

impl StateFilter {
    fn text(self) -> &'static str {
        match self {
            StateFilter::All => "ALL",
            StateFilter::Running => "RUNNING",
            StateFilter::Stopped => "STOPPED",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterKind {
    Name,
    State,
    Channel,
}

struct FilterDialog {
    kind: FilterKind,
    text: String,
    focused: bool,
}

struct Notice {
    title: String,
    text: String,
}

enum E2eSlot {
    Unknown,
    None,
    IdentityError,
    Ready(E2EConfig),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum E2eKind {
    None,
    IdentityError,
    Ready,
}

/// 发送列表里的一行。`slot_id` 非空表示周期已在固件上跑着。
struct Entry {
    frame: Frame,
    period_ms: f64,
    name: String,
    message_name: String,
    database_path: String,
    message_channel: Option<String>,
    slot_id: Option<u16>,
    host_running: bool,
    host_next: Option<Instant>,
    e2e: E2eSlot,
    sent: u64,
}

impl Entry {
    fn new(
        frame: Frame,
        period_ms: f64,
        name: String,
        message_name: String,
        database_path: String,
        message_channel: Option<String>,
    ) -> Self {
        Self {
            frame,
            period_ms,
            name,
            message_name,
            database_path,
            message_channel,
            slot_id: None,
            host_running: false,
            host_next: None,
            e2e: E2eSlot::Unknown,
            sent: 0,
        }
    }

    fn running(&self) -> bool {
        self.slot_id.is_some() || self.host_running
    }

    fn kind_text(&self) -> String {
        if !self.frame.fd {
            return "CAN".to_string();
        }
        if self.frame.brs {
            "CAN-FD+BRS".to_string()
        } else {
            "CAN-FD".to_string()
        }
    }

    fn period_text(&self) -> String {
        if self.period_ms == 0.0 {
            String::new()
        } else {
            format_g(self.period_ms, 6)
        }
    }
}

struct Picker {
    messages: Vec<MessageInfo>,
    filter: String,
    shown: Vec<usize>,
    selected: Option<usize>,
    for_signal: bool,
}

struct SignalEditor {
    message: MessageInfo,
    values: HashMap<String, f64>,
    auto: HashSet<String>,
    selected: Option<usize>,
    text: String,
    focused: bool,
}

/// 要主代理接手的事：切 ARXML 通道得改数据库选择，导入 E2E 只留一行日志。
pub enum SendRequest {
    SetArxmlChannel(String),
    E2eLoaded { messages: usize },
}

pub struct SendPage {
    entries: Vec<Entry>,
    selected: Vec<usize>,
    last_click: Option<usize>,
    channel: u8,
    channel_explicit: bool,
    id_text: String,
    ext: bool,
    fd: bool,
    brs: bool,
    sync: bool,
    no_compensation: bool,
    period_text: String,
    name_text: String,
    data_text: String,
    current_message: Option<MessageInfo>,
    current_e2e: Option<E2EConfig>,
    name_filter: String,
    channel_filter: String,
    state_filter: StateFilter,
    filter_dialog: Option<FilterDialog>,
    notices: Vec<Notice>,
    picker: Option<Picker>,
    e2e_picker: FilePicker,
    signal_editor: Option<SignalEditor>,
    /// 手动导入的旧版 E2E 类文件配置；数据库里没有这条报文时才用它。
    manual_e2e: HashMap<String, E2EConfig>,
    requests: Vec<SendRequest>,
    last_slot_sync: Option<Instant>,
    had_device: bool,
}

impl Default for SendPage {
    fn default() -> Self {
        Self::new()
    }
}

impl SendPage {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            selected: Vec::new(),
            last_click: None,
            channel: bstp::chn::CANFD_1,
            channel_explicit: false,
            id_text: String::new(),
            ext: false,
            fd: false,
            brs: false,
            sync: false,
            no_compensation: false,
            period_text: "0".to_string(),
            name_text: String::new(),
            data_text: String::new(),
            current_message: None,
            current_e2e: None,
            name_filter: String::new(),
            channel_filter: "ALL".to_string(),
            state_filter: StateFilter::All,
            filter_dialog: None,
            notices: Vec::new(),
            picker: None,
            e2e_picker: FilePicker::new(),
            signal_editor: None,
            manual_e2e: HashMap::new(),
            requests: Vec::new(),
            last_slot_sync: None,
            had_device: false,
        }
    }

    // ---------- 工程序列化 ----------

    pub fn to_config(&self) -> Vec<Value> {
        self.entries
            .iter()
            .map(|entry| {
                json!({
                    "name": entry.name,
                    "chn": entry.frame.chn,
                    "id": format!("0x{:X}", entry.frame.can_id),
                    "ext": entry.frame.ide,
                    "fd": entry.frame.fd,
                    "brs": entry.frame.brs,
                    "data": entry.frame.data_text(),
                    "period_ms": entry.period_ms,
                    "message": entry.message_name,
                    "database": entry.database_path,
                    "channel": entry.message_channel,
                })
            })
            .collect()
    }

    pub fn from_config(&mut self, items: &[Value]) {
        self.stop_all(None);
        self.entries.clear();
        self.selected.clear();
        self.last_click = None;
        for item in items {
            if let Some(entry) = entry_from_config(item) {
                self.entries.push(entry);
            }
        }
    }

    pub fn take_requests(&mut self) -> Vec<SendRequest> {
        std::mem::take(&mut self.requests)
    }

    /// 主代理改信号值时也要挡住手动导入的 E2E CRC / counter。
    pub fn manual_e2e(&self) -> &HashMap<String, E2EConfig> {
        &self.manual_e2e
    }

    /// 切 ARXML 通道后当前报文定义已经失效。
    pub fn clear_current_message(&mut self) {
        self.current_message = None;
        self.current_e2e = None;
    }

    /// 数据库树「添加到发送列表」：按报文定义建全 0 发送项。
    pub fn add_message_infos(&mut self, infos: &[&MessageInfo], databases: &DatabaseManager) -> usize {
        let mut added = 0;
        for info in infos {
            let length = if info.length == 0 { 8 } else { info.length }.clamp(1, 64);
            let fd = info.is_fd || length > 8;
            let frame = Frame {
                can_id: info.frame_id.max(0) as u32,
                data: vec![0; length],
                chn: u8::try_from(info.chn).unwrap_or(0),
                ide: info.is_extended,
                fd,
                brs: fd,
                tx: true,
                ..Frame::default()
            };
            let database_path = databases
                .database_for_message(info)
                .map(|database| absolute(&database.path))
                .unwrap_or_default();
            self.entries.push(Entry::new(
                frame,
                info.cycle_ms.unwrap_or(0.0),
                info.name.clone(),
                info.name.clone(),
                database_path,
                info.channel.clone(),
            ));
            added += 1;
        }
        added
    }

    /// 页面不可见时也要跑的设备侧同步与 E2E 周期补发。
    pub fn background(&mut self, device: Option<&Device>) {
        self.sync_device(device);
        self.tick_host_e2e(device);
    }

    fn e2e_for<'a>(
        &'a self,
        info: &MessageInfo,
        databases: &'a DatabaseManager,
    ) -> Option<&'a E2EConfig> {
        databases
            .e2e_config_for_message(info)
            .or_else(|| self.manual_e2e.get(&info.name))
    }

    fn e2e_known_count(&self, databases: &DatabaseManager) -> usize {
        let mut names: HashSet<&str> = HashSet::new();
        for database in databases.databases() {
            names.extend(database.e2e_configs.keys().map(String::as_str));
        }
        names.extend(self.manual_e2e.keys().map(String::as_str));
        names.len()
    }

    fn request_e2e_files(&mut self) {
        self.e2e_picker.open(
            FileRequest::new(
                "选择旧版 E2E 生成类文件（可选，ARXML 已自动解析）",
                FileMode::OpenFiles,
            )
            .filters(vec![
                FileFilter::new("Python 生成类", &["py"]),
                FileFilter::all_files(),
            ]),
        );
    }

    fn apply_e2e_files(
        &mut self,
        paths: &[PathBuf],
        databases: &DatabaseManager,
    ) -> Result<usize, String> {
        let mut configs = HashMap::new();
        for path in paths {
            configs.extend(busspy_core::e2e_config::load_e2e_class_file(path)?);
        }
        let count = configs.len();
        self.manual_e2e.extend(configs);
        for entry in &mut self.entries {
            entry.e2e = E2eSlot::Unknown;
        }
        if let Some(info) = self.current_message.clone() {
            let config = self.e2e_for(&info, databases).cloned();
            self.current_e2e = config;
        }
        Ok(count)
    }

    // ---------- 界面 ----------

    pub fn ui(&mut self, ui: &mut Ui, device: Option<&Device>, databases: &DatabaseManager) {
        self.sync_slots(device);
        let capabilities = device.map(Device::capabilities);
        let capabilities = capabilities.as_ref();
        let bulk = ui.input(|input| {
            if input.key_pressed(egui::Key::F6) {
                Some(true)
            } else if input.key_pressed(egui::Key::F7) {
                Some(false)
            } else {
                None
            }
        });
        if let Some(running) = bulk {
            self.bulk(running, device, databases, capabilities);
        }
        self.editor(ui, device, databases, capabilities);
        ui.add_space(6.0);
        self.list(ui, device, databases, capabilities);
        self.filter_window(ui);
        self.pick_window(ui, databases);
        self.signal_window(ui, databases);
        self.notice_window(ui);
        if let Some(FileOutcome::Picked(paths)) = self.e2e_picker.ui(ui.ctx()) {
            match self.apply_e2e_files(&paths, databases) {
                Ok(count) => {
                    self.notice("E2E 配置", format!("已加载 {count} 条报文的 E2E 组"));
                    self.requests.push(SendRequest::E2eLoaded { messages: count });
                }
                Err(error) => self.notice("E2E 配置加载失败", error),
            }
        }
    }

    fn sync_device(&mut self, device: Option<&Device>) {
        match device {
            Some(_) => self.had_device = true,
            None => {
                // 断开时固件侧的槽位已失效，本地状态要跟着复位。
                if self.had_device {
                    self.had_device = false;
                    for entry in &mut self.entries {
                        entry.slot_id = None;
                        entry.host_running = false;
                        entry.host_next = None;
                    }
                }
                self.last_slot_sync = None;
            }
        }
    }

    /// 固件侧槽位可能被复位或被别的窗口删掉，本地状态要跟着对齐。
    fn sync_slots(&mut self, device: Option<&Device>) {
        let Some(device) = device else {
            return;
        };
        if self
            .last_slot_sync
            .is_some_and(|at| at.elapsed() < SLOT_SYNC)
        {
            return;
        }
        self.last_slot_sync = Some(Instant::now());
        let live: HashSet<u16> = device.cyc_slots().iter().map(|slot| slot.slot_id).collect();
        for entry in &mut self.entries {
            if entry.slot_id.is_some_and(|slot| !live.contains(&slot)) {
                entry.slot_id = None;
            }
        }
    }

    /// E2E 周期发送：Python 版用独立线程，Rust 版只能借界面刷新节拍补发。
    fn tick_host_e2e(&mut self, device: Option<&Device>) {
        let Some(device) = device else {
            return;
        };
        let now = Instant::now();
        for entry in &mut self.entries {
            if !entry.host_running {
                continue;
            }
            let Some(next) = entry.host_next else {
                continue;
            };
            if now < next {
                continue;
            }
            let mut frame = entry.frame.clone();
            if let E2eSlot::Ready(config) = &mut entry.e2e {
                frame.data = config.apply(&entry.frame.data);
                entry.frame.data = frame.data.clone();
            }
            device.send_frame(&frame, false, SEND_TIMEOUT);
            entry.sent += 1;
            let period = Duration::from_secs_f64((entry.period_ms / 1000.0).max(0.001));
            entry.host_next = Some(if now - next > period { now + period } else { next + period });
        }
    }

    fn editor(
        &mut self,
        ui: &mut Ui,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let channels = self.gate_channels(capabilities);
        let e2e_label = self.e2e_label(databases);
        let sim_label = sim_label(databases);
        let arxml_channel = current_arxml_channel(databases);
        let arxml_channels = arxml_channels(databases);
        theme::labelframe(ui, "报文编辑", |ui| {
            ui.horizontal(|ui| {
                ui.label("ARXML 通道");
                if arxml_channels.is_empty() {
                    ui.add_enabled(false, Button::new(RichText::new(arxml_channel.clone()).weak()))
                        .on_disabled_hover_text("没有加载 ARXML 数据库");
                } else {
                    let mut picked = arxml_channel.clone();
                    let before = picked.clone();
                    egui::ComboBox::from_id_salt("send_arxml_channel")
                        .selected_text(picked.clone())
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for channel in &arxml_channels {
                                ui.selectable_value(&mut picked, channel.clone(), channel);
                            }
                        });
                    if picked != before {
                        self.requests.push(SendRequest::SetArxmlChannel(picked));
                    }
                }
                if ui
                    .add(theme::outline_button("导入旧 E2E 类文件…（可选）", WARNING))
                    .clicked()
                {
                    self.request_e2e_files();
                }
            });
            // 状态文字各占一行：节点多的时候和 E2E 提示挤在同一行会互相压住。
            ui.label(RichText::new(e2e_label).weak());
            ui.add(Label::new(RichText::new(sim_label.as_str()).weak()).truncate())
                .on_hover_text(sim_label.as_str());
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label("通道");
                let before = self.channel;
                let labels: Vec<(u8, String)> = channels
                    .iter()
                    .map(|channel| (*channel, channel_label(*channel)))
                    .collect();
                egui::ComboBox::from_id_salt("send_channel")
                    .selected_text(channel_label(self.channel))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for (channel, label) in &labels {
                            ui.selectable_value(&mut self.channel, *channel, label);
                        }
                    });
                if self.channel != before {
                    self.channel_explicit = true;
                }

                ui.label("ID(hex)");
                ui.add(TextEdit::singleline(&mut self.id_text).desired_width(90.0));
                ui.checkbox(&mut self.ext, "扩展帧");
                ui.checkbox(&mut self.fd, "FD");
                ui.checkbox(&mut self.brs, "BRS");
                ui.checkbox(&mut self.sync, "同步");
                ui.checkbox(&mut self.no_compensation, "无补偿");
                ui.label("周期ms");
                ui.add(TextEdit::singleline(&mut self.period_text).desired_width(70.0));
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("名称");
                ui.add(TextEdit::singleline(&mut self.name_text).desired_width(150.0));
                ui.label("数据(hex)");
                ui.add(
                    TextEdit::singleline(&mut self.data_text)
                        .desired_width((ui.available_width() - 960.0).max(120.0)),
                );
                if ui.add(theme::outline_button("从数据库选…", SECONDARY)).clicked() {
                    self.open_picker(databases, false);
                }
                if ui.add(theme::outline_button("信号编辑…", INFO)).clicked() {
                    self.open_signal_editor(databases);
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary_button("加入列表")).clicked() {
                    self.add_entry(databases, capabilities);
                }
                ui.separator();
                if ui.add(theme::outline_button("单次发送", WARNING)).clicked() {
                    self.send_once(device, capabilities);
                }
            });
        });
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let visible = self.visible_indices();
        let selected_now = self.selected_indices();
        theme::labelframe(ui, "发送列表（周期发送由固件本地调度）", |ui| {
            ui.horizontal(|ui| {
                if ui.add(theme::outline_button("发送选中", SUCCESS)).clicked() {
                    self.send_entries(&selected_now, device, databases, capabilities);
                }
                if ui.add(theme::outline_button("启动周期", INFO)).clicked() {
                    for index in selected_now.clone() {
                        self.start_entry(index, device, databases, capabilities);
                    }
                }
                if ui.add(theme::outline_button("停止周期", WARNING)).clicked() {
                    for index in selected_now.clone() {
                        self.stop_entry(index, device);
                    }
                }
                ui.add_space(8.0);
                if ui.add(theme::outline_button("全部启动", INFO)).clicked() {
                    self.bulk(true, device, databases, capabilities);
                }
                if ui.add(theme::outline_button("全部停止", WARNING)).clicked() {
                    self.bulk(false, device, databases, capabilities);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::outline_button("删除选中", DANGER)).clicked() {
                        self.remove_selected(device);
                    }
                });
            });

            ui.horizontal(|ui| {
                if ui.add(theme::outline_button("全选可见", SECONDARY)).clicked() {
                    self.selected = visible.clone();
                }
                if ui.add(theme::outline_button("清除选择", SECONDARY)).clicked() {
                    self.selected.clear();
                }
                ui.label(format!("已选 {} 条", self.selected.len()));
                ui.label(
                    RichText::new("Ctrl+单击多选 · Shift+单击连续选择 · Ctrl+A 全选可见").weak(),
                );
            });

            if ui.input(|input| input.modifiers.ctrl && input.key_pressed(Key::A)) {
                self.selected = visible.clone();
            }

            // 上一排按钮可能刚删过行或改过运行状态，画表前要重新取一次可见集合。
            let visible = self.visible_indices();
            ui.add_space(4.0);
            let fixed: f32 = fixed_width(&COLUMNS, COLUMNS.len() - 1);
            let data_width = (ui.available_width() - fixed).max(120.0);
            let header_fill = ui.visuals().faint_bg_color;
            let selection_fill = ui.visuals().selection.bg_fill;
            let text_color = ui.visuals().text_color();
            let mut want_filter: Option<usize> = None;
            egui::Frame::NONE.fill(header_fill).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (index, column) in COLUMNS.iter().enumerate() {
                        let width = if index == COLUMNS.len() - 1 {
                            data_width
                        } else {
                            column.width
                        };
                        let rich = RichText::new(self.heading(index)).strong();
                        if index < 3 {
                            let response = ui.add_sized(
                                [width, ROW_HEIGHT],
                                Button::new(rich.underline()).frame(false).truncate(),
                            );
                            if response.clicked() {
                                want_filter = Some(index);
                            }
                            response.on_hover_text("点击过滤");
                        } else {
                            cell(ui, width, rich, true);
                        }
                    }
                });
            });
            ui.separator();
            if let Some(index) = want_filter {
                let (kind, text) = match index {
                    0 => (FilterKind::Name, self.name_filter.clone()),
                    1 => (FilterKind::State, String::new()),
                    _ => (FilterKind::Channel, String::new()),
                };
                self.filter_dialog = Some(FilterDialog {
                    kind,
                    text,
                    focused: false,
                });
            }

            let mut clicks: Vec<(usize, bool, bool)> = Vec::new();
            let mut double_click: Option<usize> = None;
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, visible.len(), |ui, range| {
                    for &index in &visible[range] {
                        let entry = &self.entries[index];
                        let fill = if self.selected.contains(&index) {
                            selection_fill
                        } else {
                            Color32::TRANSPARENT
                        };
                        let (rect, response) = begin_row(ui, fill);
                        ui.scope_builder(
                            UiBuilder::new()
                                .max_rect(rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let state = if entry.running() { "运行中" } else { "停止" };
                                let state_color = if entry.running() {
                                    SUCCESS
                                } else {
                                    text_color
                                };
                                cell(ui, COLUMNS[0].width, RichText::new(&entry.name), false);
                                cell(
                                    ui,
                                    COLUMNS[1].width,
                                    RichText::new(state).color(state_color),
                                    true,
                                );
                                cell(
                                    ui,
                                    COLUMNS[2].width,
                                    RichText::new(channel_label(entry.frame.chn)),
                                    true,
                                );
                                cell(
                                    ui,
                                    COLUMNS[3].width,
                                    RichText::new(entry.frame.id_text()).monospace(),
                                    true,
                                );
                                cell(ui, COLUMNS[4].width, RichText::new(entry.kind_text()), true);
                                cell(
                                    ui,
                                    COLUMNS[5].width,
                                    RichText::new(entry.frame.data.len().to_string()),
                                    true,
                                );
                                cell(
                                    ui,
                                    COLUMNS[6].width,
                                    RichText::new(entry.period_text()),
                                    true,
                                );
                                cell(
                                    ui,
                                    data_width,
                                    RichText::new(entry.frame.data_text()).monospace(),
                                    false,
                                );
                            },
                        );
                        let (ctrl, shift) = ui.input(|input| {
                            (input.modifiers.ctrl, input.modifiers.shift)
                        });
                        if response.double_clicked() {
                            double_click = Some(index);
                        } else if response.clicked() {
                            clicks.push((index, ctrl, shift));
                        }
                    }
                });

            for (index, ctrl, shift) in clicks {
                self.click_row(index, ctrl, shift);
            }
            if let Some(index) = double_click {
                self.send_entries(&[index], device, databases, capabilities);
            }
        });
    }

    fn click_row(&mut self, index: usize, ctrl: bool, shift: bool) {
        if shift {
            let visible = self.visible_indices();
            let anchor = self.last_click.unwrap_or(index);
            let (left, right) = (
                visible.iter().position(|item| *item == anchor),
                visible.iter().position(|item| *item == index),
            );
            if let (Some(left), Some(right)) = (left, right) {
                let (low, high) = if left <= right { (left, right) } else { (right, left) };
                for item in &visible[low..=high] {
                    if !self.selected.contains(item) {
                        self.selected.push(*item);
                    }
                }
            } else {
                self.selected = vec![index];
            }
        } else if ctrl {
            match self.selected.iter().position(|item| *item == index) {
                Some(position) => {
                    self.selected.remove(position);
                }
                None => self.selected.push(index),
            }
        } else {
            self.selected = vec![index];
        }
        self.last_click = Some(index);
    }

    fn heading(&self, index: usize) -> String {
        match index {
            0 => {
                if self.name_filter.trim().is_empty() {
                    COLUMNS[0].title.to_string()
                } else {
                    format!("{} *", COLUMNS[0].title)
                }
            }
            1 => match self.state_filter {
                StateFilter::All => COLUMNS[1].title.to_string(),
                filter => format!("{} [{}]", COLUMNS[1].title, filter.text()),
            },
            2 => {
                if self.channel_filter == "ALL" {
                    COLUMNS[2].title.to_string()
                } else {
                    format!("{} [{}]", COLUMNS[2].title, self.channel_filter)
                }
            }
            _ => COLUMNS[index].title.to_string(),
        }
    }

    fn filter_window(&mut self, ui: &mut Ui) {
        let Some(mut dialog) = self.filter_dialog.take() else {
            return;
        };
        let kind = dialog.kind;
        let title = match kind {
            FilterKind::Name => "过滤名称/ID",
            FilterKind::State => "过滤状态",
            FilterKind::Channel => "过滤通道",
        };
        let mut open = true;
        let mut apply = false;
        let mut clear = false;
        let mut chosen_state: Option<StateFilter> = None;
        let mut chosen_channel: Option<String> = None;
        egui::Window::new(title)
            .id(egui::Id::unique("send_filter"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| match kind {
                FilterKind::Name => {
                    ui.label("输入名称或 ID 包含的文本（空=全部）");
                    let response =
                        ui.add(TextEdit::singleline(&mut dialog.text).desired_width(240.0));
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
                }
                FilterKind::State => {
                    ui.horizontal(|ui| {
                        for filter in [
                            StateFilter::All,
                            StateFilter::Running,
                            StateFilter::Stopped,
                        ] {
                            if ui
                                .selectable_label(self.state_filter == filter, filter.text())
                                .clicked()
                            {
                                chosen_state = Some(filter);
                            }
                        }
                    });
                }
                FilterKind::Channel => {
                    let mut options = vec!["ALL".to_string()];
                    options.extend(ALL_CHANNELS.iter().map(|channel| channel_label(*channel)));
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for option in options {
                                if ui
                                    .selectable_label(self.channel_filter == option, &option)
                                    .clicked()
                                {
                                    chosen_channel = Some(option);
                                }
                            }
                        });
                }
            });

        let chosen = chosen_state.is_some() || chosen_channel.is_some();
        if let Some(filter) = chosen_state {
            self.state_filter = filter;
        }
        if let Some(channel) = chosen_channel {
            self.channel_filter = channel;
        }
        if apply || clear {
            let value = if clear {
                String::new()
            } else {
                dialog.text.trim().to_string()
            };
            if kind == FilterKind::Name {
                self.name_filter = value;
            }
        }
        let done = apply || clear || chosen;
        if open && !done {
            self.filter_dialog = Some(dialog);
        }
    }

    fn pick_window(&mut self, ui: &mut Ui, databases: &DatabaseManager) {
        let Some(mut picker) = self.picker.take() else {
            return;
        };
        let mut open = true;
        let mut choose: Option<usize> = None;
        egui::Window::new("选择报文")
            .id(egui::Id::unique("send_picker"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([560.0, 420.0])
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("搜索");
                    if ui
                        .add(TextEdit::singleline(&mut picker.filter).desired_width(240.0))
                        .changed()
                    {
                        reload_picker(&mut picker);
                    }
                });
                ui.add_space(4.0);
                let fixed: f32 = fixed_width(&PICK_COLUMNS, 1);
                let name_width = (ui.available_width() - fixed).max(120.0);
                let header_fill = ui.visuals().faint_bg_color;
                let selection_fill = ui.visuals().selection.bg_fill;
                egui::Frame::NONE.fill(header_fill).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (index, column) in PICK_COLUMNS.iter().enumerate() {
                            let width = if index == 1 { name_width } else { column.width };
                            cell(ui, width, RichText::new(column.title).strong(), !column.left);
                        }
                    });
                });
                ui.separator();
                let mut clicked: Option<usize> = None;
                let mut double: Option<usize> = None;
                ScrollArea::vertical()
                    .max_height(300.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, picker.shown.len(), |ui, range| {
                        for row in range {
                            let index = picker.shown[row];
                            let info = &picker.messages[index];
                            let fill = if picker.selected == Some(row) {
                                selection_fill
                            } else {
                                Color32::TRANSPARENT
                            };
                            let (rect, response) = begin_row(ui, fill);
                            ui.scope_builder(
                                UiBuilder::new()
                                    .max_rect(rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    cell(
                                        ui,
                                        PICK_COLUMNS[0].width,
                                        RichText::new(info.id_text()).monospace(),
                                        true,
                                    );
                                    cell(ui, name_width, RichText::new(&info.name), false);
                                    cell(
                                        ui,
                                        PICK_COLUMNS[2].width,
                                        RichText::new(info.length.to_string()),
                                        true,
                                    );
                                    cell(
                                        ui,
                                        PICK_COLUMNS[3].width,
                                        RichText::new(
                                            info.cycle_ms
                                                .filter(|cycle| *cycle != 0.0)
                                                .map(|cycle| format_g(cycle, 6))
                                                .unwrap_or_default(),
                                        ),
                                        true,
                                    );
                                },
                            );
                            if response.double_clicked() {
                                double = Some(row);
                            } else if response.clicked() {
                                clicked = Some(row);
                            }
                        }
                    });
                if let Some(row) = clicked {
                    picker.selected = Some(row);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::primary_button("选择")).clicked() {
                        choose = picker.selected;
                    }
                });
                if let Some(row) = double {
                    choose = Some(row);
                }
            });

        let picked = choose.and_then(|row| picker.shown.get(row).copied());
        if let Some(index) = picked {
            let info = picker.messages[index].clone();
            if picker.for_signal {
                self.open_editor_for(&info, databases);
            } else {
                self.apply_message(&info, None, databases);
            }
        }
        if open && picked.is_none() {
            self.picker = Some(picker);
        }
    }

    fn signal_window(&mut self, ui: &mut Ui, databases: &DatabaseManager) {
        let Some(mut editor) = self.signal_editor.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut commit: Option<(usize, String)> = None;
        let title = format!("编辑信号 - {}", editor.message.name);
        let e2e_groups: Option<String> = self.e2e_for(&editor.message, databases).map(|config| {
            config
                .groups
                .iter()
                .map(|group| group.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        });
        egui::Window::new(title)
            .id(egui::Id::unique("send_signal_editor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([760.0, 520.0])
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{}  {}  {} bytes",
                        editor.message.id_text(),
                        editor.message.name,
                        editor.message.length
                    ))
                    .weak(),
                );
                if let Some(names) = &e2e_groups {
                    ui.label(RichText::new(format!("E2E: {names}")).color(WARNING));
                }
                ui.add_space(4.0);
                let fixed: f32 = fixed_width(&SIGNAL_COLUMNS, SIGNAL_COLUMNS.len() - 1);
                let note_width = (ui.available_width() - fixed).max(120.0);
                let header_fill = ui.visuals().faint_bg_color;
                let selection_fill = ui.visuals().selection.bg_fill;
                egui::Frame::NONE.fill(header_fill).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (index, column) in SIGNAL_COLUMNS.iter().enumerate() {
                            let width = if index == 4 { note_width } else { column.width };
                            cell(ui, width, RichText::new(column.title).strong(), !column.left);
                        }
                    });
                });
                ui.separator();
                let signals = &editor.message.signals;
                let mut clicked: Option<usize> = None;
                let mut double: Option<usize> = None;
                ScrollArea::vertical()
                    .max_height(380.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, signals.len(), |ui, range| {
                        for row in range {
                            let signal = &signals[row];
                            let value = editor.values.get(&signal.name).copied().unwrap_or(0.0);
                            let note = if editor.auto.contains(&signal.name) {
                                "E2E 自动生成".to_string()
                            } else {
                                signal
                                    .choices
                                    .iter()
                                    .find(|(number, _)| *number == value.trunc() as i64)
                                    .map(|(_, label)| label.clone())
                                    .unwrap_or_default()
                            };
                            let fill = if editor.selected == Some(row) {
                                selection_fill
                            } else {
                                Color32::TRANSPARENT
                            };
                            let (rect, response) = begin_row(ui, fill);
                            ui.scope_builder(
                                UiBuilder::new()
                                    .max_rect(rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    cell(ui, SIGNAL_COLUMNS[0].width, RichText::new(&signal.name), false);
                                    cell(
                                        ui,
                                        SIGNAL_COLUMNS[1].width,
                                        RichText::new(format_g(value, 6)),
                                        true,
                                    );
                                    cell(
                                        ui,
                                        SIGNAL_COLUMNS[2].width,
                                        RichText::new(&signal.unit),
                                        true,
                                    );
                                    cell(
                                        ui,
                                        SIGNAL_COLUMNS[3].width,
                                        RichText::new(signal.range_text()),
                                        true,
                                    );
                                    cell(ui, note_width, RichText::new(note), false);
                                },
                            );
                            if response.double_clicked() {
                                double = Some(row);
                            } else if response.clicked() {
                                clicked = Some(row);
                            }
                        }
                    });
                if let Some(row) = clicked.or(double) {
                    editor.selected = Some(row);
                    if let Some(signal) = editor.message.signals.get(row) {
                        let value = editor.values.get(&signal.name).copied().unwrap_or(0.0);
                        editor.text = format_g(value, 6);
                        editor.focused = false;
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("修改选中信号");
                    let response =
                        ui.add(TextEdit::singleline(&mut editor.text).desired_width(140.0));
                    if !editor.focused {
                        response.request_focus();
                        editor.focused = true;
                    }
                    if ui
                        .add(theme::outline_button("修改", SECONDARY))
                        .clicked()
                        || ui.input(|input| input.key_pressed(Key::Enter))
                    {
                        if let Some(row) = editor.selected {
                            commit = Some((row, editor.text.clone()));
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(theme::primary_button("编码并应用")).clicked() {
                            apply = true;
                        }
                        if ui.add(theme::outline_button("取消", DANGER)).clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if let Some((row, text)) = commit {
            self.commit_signal(&mut editor, row, &text);
        }
        let mut encoded: Option<Vec<u8>> = None;
        if apply {
            match databases.encode_message(&editor.message, &editor.values) {
                Some(data) => encoded = Some(data),
                None => self.notice("编码失败", "当前数据库无法编码这条报文"),
            }
        }
        if let Some(data) = encoded {
            let message = editor.message.clone();
            self.apply_message(&message, Some(data), databases);
        }
        if open && !apply && !cancel {
            self.signal_editor = Some(editor);
        }
    }

    fn commit_signal(&mut self, editor: &mut SignalEditor, row: usize, text: &str) {
        let Some(signal) = editor.message.signals.get(row).cloned() else {
            return;
        };
        if editor.auto.contains(&signal.name) {
            self.notice(
                "E2E 自动生成",
                format!(
                    "{} 是 E2E 的 CRC / counter，发送时自动计算，不能手改。",
                    signal.name
                ),
            );
            return;
        }
        let raw = text.trim();
        let value = match raw.parse::<f64>() {
            Ok(value) => value,
            Err(_) => match signal
                .choices
                .iter()
                .find(|(_, label)| label == raw)
                .map(|(number, _)| *number as f64)
            {
                Some(value) => value,
                None => {
                    self.notice("值格式错误", "请输入数字或选项名称");
                    return;
                }
            },
        };
        if let Some(minimum) = signal.minimum {
            if value < minimum {
                self.notice("超出范围", format!("最小值 {minimum}"));
                return;
            }
        }
        if let Some(maximum) = signal.maximum {
            if value > maximum {
                self.notice("超出范围", format!("最大值 {maximum}"));
                return;
            }
        }
        editor.values.insert(signal.name.clone(), value);
    }

    fn notice_window(&mut self, ui: &mut Ui) {
        let Some(notice) = self.notices.first() else {
            return;
        };
        let mut open = true;
        let mut closed = false;
        egui::Window::new(notice.title.clone())
            .id(egui::Id::unique("send_notice"))
            .open(&mut open)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(&notice.text);
                if ui.button("确定").clicked() {
                    closed = true;
                }
            });
        if closed || !open {
            self.notices.remove(0);
        }
    }

    fn notice(&mut self, title: impl Into<String>, text: impl Into<String>) {
        self.notices.push(Notice {
            title: title.into(),
            text: text.into(),
        });
    }

    // ---------- 编辑区 ----------

    fn gate_channels(&mut self, capabilities: Option<&DeviceCapabilities>) -> Vec<u8> {
        let channels: Vec<u8> = match capabilities {
            None => ALL_CHANNELS.to_vec(),
            Some(capabilities) => capabilities
                .available_channels()
                .into_iter()
                .filter(|channel| capabilities.can_tx(*channel))
                .collect(),
        };
        // 换了硬件清单不能悄悄改掉已经手动选好的绑定。
        if !channels.contains(&self.channel) && !self.channel_explicit {
            if let Some(first) = channels.first() {
                self.channel = *first;
            }
        }
        channels
    }

    fn e2e_label(&self, databases: &DatabaseManager) -> String {
        if let Some(config) = self.current_e2e.as_ref() {
            let mut profiles: Vec<&str> = config
                .groups
                .iter()
                .map(|group| group.profile.as_str())
                .collect();
            profiles.sort_unstable();
            profiles.dedup();
            return format!(
                "E2E: {} ({} 组, Profile {})",
                config.message_name,
                config.groups.len(),
                profiles.join("/")
            );
        }
        let parsed = self.e2e_known_count(databases);
        if parsed > 0 {
            format!("E2E: 该报文未配置（ARXML 已解析 {parsed} 条）")
        } else {
            "E2E: 未配置".to_string()
        }
    }

    fn build_frame(&mut self, capabilities: Option<&DeviceCapabilities>) -> Option<Frame> {
        let data = match parse_data(&self.data_text) {
            Ok(data) => data,
            Err(reason) => {
                self.notice("数据格式错误", reason);
                return None;
            }
        };
        let Some(can_id) = parse_id(&self.id_text) else {
            self.notice("ID 格式错误", "ID 应为十六进制，如 123 或 1A0");
            return None;
        };
        let limit = if self.ext { 0x1FFF_FFFF } else { 0x7FF };
        if can_id > limit {
            self.notice(
                "ID 越界",
                format!(
                    "{}帧 ID 最大 0x{limit:X}",
                    if self.ext { "扩展" } else { "标准" }
                ),
            );
            return None;
        }
        if !endpoint_ok(self.channel, capabilities) {
            self.notice("通道未装配", "当前选择的物理端点未装配或不可发送。");
            return None;
        }
        Some(Frame {
            can_id,
            data,
            chn: self.channel,
            fd: self.fd,
            brs: self.brs && self.fd,
            ide: self.ext,
            tx: true,
            ..Frame::default()
        })
    }

    fn add_entry(
        &mut self,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let Some(frame) = self.build_frame(capabilities) else {
            return;
        };
        let period = self.period_text.trim().parse::<f64>().unwrap_or(0.0);
        let mut name = self.name_text.trim().to_string();
        if name.is_empty() {
            name = databases
                .lookup(i64::from(frame.can_id), frame.ide, Some(u32::from(frame.chn)))
                .map(|info| info.name.clone())
                .unwrap_or_else(|| frame.id_text());
        }
        let info = self
            .current_message
            .clone()
            .filter(|info| message_matches_frame(info, &frame));
        let (message_name, database_path, message_channel) = match &info {
            Some(info) => (
                info.name.clone(),
                databases
                    .database_for_message(info)
                    .map(|database| absolute(&database.path))
                    .unwrap_or_default(),
                info.channel.clone(),
            ),
            None => (String::new(), String::new(), None),
        };
        self.entries.push(Entry::new(
            frame,
            period,
            name,
            message_name,
            database_path,
            message_channel,
        ));
    }

    fn send_once(&mut self, device: Option<&Device>, capabilities: Option<&DeviceCapabilities>) {
        let Some(mut frame) = self.build_frame(capabilities) else {
            return;
        };
        let Some(device) = device else {
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            return;
        };
        if let Some(info) = self.current_message.clone() {
            if message_matches_frame(&info, &frame) {
                if let Some(config) = self.current_e2e.as_mut() {
                    frame.data = config.apply(&frame.data);
                    self.data_text = hex_text(&frame.data);
                }
            } else if self.current_e2e.is_some() {
                self.notice(
                    "E2E 未应用",
                    "当前 ID、帧格式或物理通道与所选数据库报文不一致；本次将按原始数据发送。",
                );
            }
        }
        device.send_frame(&frame, self.sync, SEND_TIMEOUT);
    }

    // ---------- 数据库选择 / 信号编辑 ----------

    fn open_picker(&mut self, databases: &DatabaseManager, for_signal: bool) {
        let messages: Vec<MessageInfo> = databases
            .all_messages(true)
            .into_iter()
            .cloned()
            .collect();
        if messages.is_empty() {
            self.notice(
                "没有数据库",
                "请先通过「数据库 -> 加载数据库…」载入数据库，或直接手填 ID / 数据发送原始帧",
            );
            return;
        }
        let mut picker = Picker {
            messages,
            filter: String::new(),
            shown: Vec::new(),
            selected: None,
            for_signal,
        };
        reload_picker(&mut picker);
        self.picker = Some(picker);
    }

    fn open_signal_editor(&mut self, databases: &DatabaseManager) {
        match self.current_message.clone() {
            Some(info) => self.open_editor_for(&info, databases),
            None => self.open_picker(databases, true),
        }
    }

    fn open_editor_for(&mut self, info: &MessageInfo, databases: &DatabaseManager) {
        let initial = if self
            .current_message
            .as_ref()
            .is_some_and(|current| same_message(current, info))
        {
            parse_data(&self.data_text).unwrap_or_default()
        } else {
            Vec::new()
        };
        let decoded = if initial.is_empty() {
            None
        } else {
            databases.decode_message(info, &initial)
        };
        let mut values = HashMap::new();
        let mut auto = HashSet::new();
        if let Some(config) = self.e2e_for(info, databases) {
            for group in &config.groups {
                for guard in [&group.crc_signal, &group.counter_signal]
                    .into_iter()
                    .flatten()
                {
                    auto.insert(guard.name.clone());
                }
            }
        }
        for signal in &info.signals {
            let value = decoded
                .as_ref()
                .and_then(|values| values.get(&signal.name))
                .or(signal.initial)
                .unwrap_or(0.0);
            values.insert(signal.name.clone(), value);
        }
        self.signal_editor = Some(SignalEditor {
            message: info.clone(),
            values,
            auto,
            selected: None,
            text: String::new(),
            focused: false,
        });
    }

    fn apply_message(
        &mut self,
        info: &MessageInfo,
        data: Option<Vec<u8>>,
        databases: &DatabaseManager,
    ) {
        let changed = !self
            .current_message
            .as_ref()
            .is_some_and(|current| same_message(current, info));
        self.current_message = Some(info.clone());
        let config = self.e2e_for(info, databases).cloned();
        self.current_e2e = config;
        self.id_text = format!("{:X}", info.frame_id);
        self.ext = info.is_extended;
        self.fd = info.is_fd || info.length > 8;
        self.data_text = match data {
            Some(data) => hex_text(&data),
            None => vec!["00"; info.length.max(1)].join(" "),
        };
        if self.name_text.trim().is_empty() {
            self.name_text = info.name.clone();
        }
        if let Some(cycle) = info.cycle_ms.filter(|cycle| *cycle != 0.0) {
            self.period_text = format_g(cycle, 6);
        }
        if changed {
            if let Ok(channel) = u8::try_from(info.chn) {
                self.channel = channel;
                self.channel_explicit = true;
            }
        }
    }

    // ---------- 列表操作 ----------

    fn visible_indices(&self) -> Vec<usize> {
        let wanted = self.name_filter.trim().to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if !wanted.is_empty()
                    && !entry.name.to_lowercase().contains(&wanted)
                    && !entry.frame.id_text().to_lowercase().contains(&wanted)
                {
                    return false;
                }
                if self.channel_filter != "ALL"
                    && channel_label(entry.frame.chn) != self.channel_filter
                {
                    return false;
                }
                match self.state_filter {
                    StateFilter::All => true,
                    StateFilter::Running => entry.running(),
                    StateFilter::Stopped => !entry.running(),
                }
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn selected_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .selected
            .iter()
            .copied()
            .filter(|index| *index < self.entries.len())
            .collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    fn send_entries(
        &mut self,
        indices: &[usize],
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let Some(device) = device else {
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            return;
        };
        let mut plain: Vec<Frame> = Vec::new();
        let mut identity_errors: Vec<String> = Vec::new();
        let mut blocked: Vec<String> = Vec::new();
        for &index in indices {
            let Some(entry) = self.entries.get_mut(index) else {
                continue;
            };
            if !endpoint_ok(entry.frame.chn, capabilities) {
                blocked.push(entry.name.clone());
                continue;
            }
            match ensure_e2e(entry, databases, &self.manual_e2e) {
                E2eKind::IdentityError => identity_errors.push(entry.name.clone()),
                E2eKind::Ready => {
                    if let E2eSlot::Ready(config) = &mut entry.e2e {
                        entry.frame.data = config.apply(&entry.frame.data);
                    }
                    device.send_frame(&entry.frame, false, SEND_TIMEOUT);
                }
                E2eKind::None => plain.push(entry.frame.clone()),
            }
        }
        if !plain.is_empty() && !device.send_frames(&plain, false, SEND_TIMEOUT) {
            if let Some(error) = device.take_last_error() {
                self.notice("发送失败", error);
            }
        }
        if !identity_errors.is_empty() {
            self.notice(
                "发送项数据库身份错误",
                format!(
                    "以下发送项的数据库定义不唯一或已不存在，未发送：\n{}",
                    identity_errors.join("\n")
                ),
            );
        }
        if !blocked.is_empty() {
            self.notice(
                "端点未装配",
                format!(
                    "以下发送项的物理端点未装配或不可发送：\n{}",
                    blocked.join("\n")
                ),
            );
        }
    }

    fn start_entry(
        &mut self,
        index: usize,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let no_compensation = self.no_compensation;
        let Some(device) = device else {
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            return;
        };
        let Some(entry) = self.entries.get_mut(index) else {
            return;
        };
        if entry.running() || entry.period_ms <= 0.0 {
            return;
        }
        let name = entry.name.clone();
        if !endpoint_ok(entry.frame.chn, capabilities) {
            self.notice(
                "端点未装配",
                format!("{name} 的物理端点未装配或不可发送。"),
            );
            return;
        }
        let kind = ensure_e2e(entry, databases, &self.manual_e2e);
        if kind == E2eKind::IdentityError {
            self.notice(
                "发送项数据库身份错误",
                format!("无法唯一确认 {name} 的数据库定义，未启动周期发送。"),
            );
            return;
        }
        let period_us = (entry.period_ms * 1000.0) as u32;
        if kind == E2eKind::Ready {
            entry.host_running = true;
            entry.sent = 0;
            entry.host_next =
                Some(Instant::now() + Duration::from_secs_f64((entry.period_ms / 1000.0).max(0.001)));
            return;
        }
        let frame = entry.frame.clone();
        let id_text = entry.frame.id_text();
        match device.add_cyc(frame, period_us, false, 0xFFFF, no_compensation) {
            Some(slot) => entry.slot_id = Some(slot),
            None => self.notice(
                "周期发送启动失败",
                format!("{name} / {id_text}（固件拒绝），可手动重试"),
            ),
        }
    }

    fn stop_entry(&mut self, index: usize, device: Option<&Device>) {
        let Some(entry) = self.entries.get_mut(index) else {
            return;
        };
        entry.host_running = false;
        entry.host_next = None;
        if let Some(slot) = entry.slot_id.take() {
            if let Some(device) = device {
                device.remove_cyc(slot);
            }
        }
    }

    fn stop_all(&mut self, device: Option<&Device>) {
        if let Some(device) = device {
            if !device.clear_cyc(None) {
                self.notice("停止失败", "批量停止命令发送失败，请重试或复位对应通道");
            }
        }
        // 批量删除已经覆盖固件侧，逐槽再发既慢又可能在中途留下残槽。
        for entry in &mut self.entries {
            entry.host_running = false;
            entry.host_next = None;
            entry.slot_id = None;
        }
    }

    fn bulk(
        &mut self,
        start: bool,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        if start && device.is_none() {
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            return;
        }
        for index in 0..self.entries.len() {
            if start {
                self.start_entry(index, device, databases, capabilities);
            }
        }
        if !start {
            self.stop_all(device);
        }
    }

    fn remove_selected(&mut self, device: Option<&Device>) {
        let mut indices = self.selected_indices();
        indices.sort_unstable_by(|left, right| right.cmp(left));
        for index in indices {
            self.stop_entry(index, device);
            self.entries.remove(index);
        }
        self.selected.clear();
        self.last_click = None;
    }
}

// ---------- 自由函数 ----------

/// 弹性列之外各列宽度之和。
fn fixed_width(columns: &[Column], flex: usize) -> f32 {
    columns
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != flex)
        .map(|(_, column)| column.width)
        .sum()
}

fn begin_row(ui: &mut Ui, fill: Color32) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_HEIGHT),
        Sense::click(),
    );
    ui.painter().rect_filled(rect, 0.0, fill);
    (rect, response)
}

fn cell(ui: &mut Ui, width: f32, rich: RichText, center: bool) {
    // 子 Ui 只按 min_rect 推进父光标，文字短的列会把后面的列整体往左挤，
    // 所以先把整列宽度占掉，再在固定矩形里排版。
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::hover());
    let align = if center { Align::Center } else { Align::Min };
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(align)));
    child.add(Label::new(rich).truncate());
}

fn channel_label(chn: u8) -> String {
    match chn {
        bstp::chn::CANFD_1
        | bstp::chn::CAN_CLASSIC_1
        | bstp::chn::ETH
        | bstp::chn::CANFD_2
        | bstp::chn::CAN_CLASSIC_2
        | bstp::chn::CAN_CLASSIC_3 => bstp::channel_name(chn).to_string(),
        other => other.to_string(),
    }
}

fn endpoint_ok(chn: u8, capabilities: Option<&DeviceCapabilities>) -> bool {
    capabilities.is_none_or(|capabilities| capabilities.can_tx(chn))
}

fn hex_text(data: &[u8]) -> String {
    data.iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

const DATA_FORMAT_HINT: &str = "数据应为十六进制，如 00 11 22 或 001122";

fn parse_data(text: &str) -> Result<Vec<u8>, String> {
    let cleaned = text.replace(',', " ");
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    let raw = if parts.len() == 1 && parts[0].len() > 2 {
        let bytes = parts[0].as_bytes();
        if bytes.len() % 2 != 0 {
            return Err(DATA_FORMAT_HINT.to_string());
        }
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.chunks(2) {
            let high = hex_digit(pair[0]).ok_or_else(|| DATA_FORMAT_HINT.to_string())?;
            let low = hex_digit(pair[1]).ok_or_else(|| DATA_FORMAT_HINT.to_string())?;
            out.push((high << 4) | low);
        }
        out
    } else {
        let mut out = Vec::with_capacity(parts.len());
        for part in parts {
            let part = part
                .strip_prefix("0x")
                .or_else(|| part.strip_prefix("0X"))
                .unwrap_or(part);
            out.push(
                u8::from_str_radix(part, 16).map_err(|_| DATA_FORMAT_HINT.to_string())?,
            );
        }
        out
    };
    if raw.len() > 64 {
        return Err(format!("CAN-FD 最多 64 字节，给了 {}", raw.len()));
    }
    Ok(raw)
}

fn parse_id(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if text.is_empty() {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

fn message_matches_frame(info: &MessageInfo, frame: &Frame) -> bool {
    info.frame_id == i64::from(frame.can_id)
        && info.is_extended == frame.ide
        && info.chn == u32::from(frame.chn)
}

fn same_message(left: &MessageInfo, right: &MessageInfo) -> bool {
    left.db_id() == right.db_id()
        && left.name == right.name
        && left.channel == right.channel
        && left.frame_id == right.frame_id
        && left.is_extended == right.is_extended
}

fn absolute(path: &str) -> String {
    std::path::absolute(path)
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|_| path.to_string())
}

fn ensure_e2e(
    entry: &mut Entry,
    databases: &DatabaseManager,
    manual: &HashMap<String, E2EConfig>,
) -> E2eKind {
    if matches!(entry.e2e, E2eSlot::Unknown) {
        let slot = resolve_e2e(entry, databases, manual);
        entry.e2e = slot;
    }
    match entry.e2e {
        E2eSlot::Ready(_) => E2eKind::Ready,
        E2eSlot::IdentityError => E2eKind::IdentityError,
        _ => E2eKind::None,
    }
}

fn resolve_e2e(
    entry: &Entry,
    databases: &DatabaseManager,
    manual: &HashMap<String, E2EConfig>,
) -> E2eSlot {
    if entry.message_name.is_empty() {
        return E2eSlot::None;
    }
    let matches = databases.messages_for_identity(
        &entry.message_name,
        i64::from(entry.frame.can_id),
        entry.frame.ide,
        Some(u32::from(entry.frame.chn)),
        entry.message_channel.as_deref(),
        (!entry.database_path.is_empty()).then_some(entry.database_path.as_str()),
    );
    if matches.len() > 1 {
        return E2eSlot::IdentityError;
    }
    if let Some(info) = matches.first() {
        return match databases
            .e2e_config_for_message(info)
            .or_else(|| manual.get(&info.name))
        {
            Some(config) => E2eSlot::Ready(config.clone()),
            None => E2eSlot::None,
        };
    }
    if !entry.database_path.is_empty() {
        return E2eSlot::IdentityError;
    }
    match manual.get(&entry.message_name) {
        Some(config) => E2eSlot::Ready(config.clone()),
        None => E2eSlot::None,
    }
}

fn arxml_channels(databases: &DatabaseManager) -> Vec<String> {
    let mut channels: Vec<String> = Vec::new();
    for database in databases.databases() {
        for channel in database.channels() {
            if !channels.contains(&channel) {
                channels.push(channel);
            }
        }
    }
    channels
}

fn entry_from_config(item: &Value) -> Option<Entry> {
    let object = item.as_object()?;
    let text = object
        .get("data")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .replace(',', " ");
    let data = parse_data(&text).unwrap_or_default();
    let can_id = parse_id(object.get("id").and_then(Value::as_str).unwrap_or("0"))?;
    let chn = object
        .get("chn")
        .and_then(Value::as_u64)
        .map(|value| value as u8)
        .unwrap_or(bstp::chn::CANFD_1);
    let frame = Frame {
        can_id,
        data,
        chn,
        fd: object.get("fd").and_then(Value::as_bool).unwrap_or(false),
        brs: object.get("brs").and_then(Value::as_bool).unwrap_or(false),
        ide: object.get("ext").and_then(Value::as_bool).unwrap_or(false),
        tx: true,
        ..Frame::default()
    };
    let period_ms = object
        .get("period_ms")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    Some(Entry::new(
        frame,
        period_ms,
        object
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        object
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        object
            .get("database")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        object
            .get("channel")
            .and_then(Value::as_str)
            .map(str::to_string),
    ))
}

fn reload_picker(picker: &mut Picker) {
    let text = picker.filter.trim().to_lowercase();
    picker.shown.clear();
    picker.selected = None;
    for (index, info) in picker.messages.iter().enumerate() {
        if !text.is_empty()
            && !info.name.to_lowercase().contains(&text)
            && !info.id_text().to_lowercase().contains(&text)
        {
            continue;
        }
        picker.shown.push(index);
        if picker.shown.len() >= PICK_LIMIT {
            break;
        }
    }
}

fn current_arxml_channel(databases: &DatabaseManager) -> String {
    databases
        .databases()
        .iter()
        .find(|database| database.network.is_some())
        .and_then(|database| database.active_channel.clone())
        .unwrap_or_else(|| "-".to_string())
}

fn sim_label(databases: &DatabaseManager) -> String {
    match databases
        .databases()
        .iter()
        .find(|database| database.network.is_some())
    {
        Some(database) => {
            let nodes: Vec<&str> = database
                .simulated_nodes
                .iter()
                .map(String::as_str)
                .collect();
            format!(
                "模拟节点: {}",
                if nodes.is_empty() {
                    "-".to_string()
                } else {
                    nodes.join(", ")
                }
            )
        }
        None => "模拟节点: raw / 无 ARXML".to_string(),
    }
}
