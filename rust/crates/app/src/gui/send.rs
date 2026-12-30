//! 发送页 —— 仿 CANoe 的 Interactive Generator / TSMaster 发送面板。
//! 周期发送优先下发到固件本地调度；不支持的 E2E 配置回退到宿主节拍。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use busspy_core::bstp::{self, Frame};
use busspy_core::database::{DatabaseManager, MessageInfo};
use busspy_core::device::{Device, DeviceCapabilities};
use busspy_core::e2e::E2EConfig;
use egui::{
    Align, Align2, Button, Color32, Key, Label, Layout, Rect, Response, RichText, ScrollArea,
    Sense, TextEdit, Ui, UiBuilder, Vec2,
};
use serde_json::{json, Value};

use super::filer::{FileFilter, FileMode, FileOutcome, FilePicker, FileRequest};
use super::graph::format_g;
use super::logsink::LogSink;
use super::theme::{self, DANGER, INFO, SECONDARY, SUCCESS, WARNING};

const ROW_HEIGHT: f32 = 18.0;
const SIGNAL_ROW_HEIGHT: f32 = 22.0;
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
    Column {
        title: "名称",
        width: 150.0,
        left: false,
    },
    Column {
        title: "状态",
        width: 58.0,
        left: false,
    },
    Column {
        title: "通道",
        width: 70.0,
        left: false,
    },
    Column {
        title: "ID",
        width: 86.0,
        left: false,
    },
    Column {
        title: "类型",
        width: 88.0,
        left: false,
    },
    Column {
        title: "长度",
        width: 50.0,
        left: false,
    },
    Column {
        title: "周期ms",
        width: 70.0,
        left: false,
    },
    Column {
        title: "数据",
        width: 0.0,
        left: true,
    },
];

const PICK_COLUMNS: [Column; 4] = [
    Column {
        title: "ID",
        width: 90.0,
        left: false,
    },
    Column {
        title: "名称",
        width: 0.0,
        left: true,
    },
    Column {
        title: "长度",
        width: 60.0,
        left: false,
    },
    Column {
        title: "周期ms",
        width: 80.0,
        left: false,
    },
];

const SIGNAL_COLUMNS: [Column; 5] = [
    Column {
        title: "信号",
        width: 240.0,
        left: true,
    },
    Column {
        title: "物理值",
        width: 130.0,
        left: false,
    },
    Column {
        title: "单位",
        width: 70.0,
        left: false,
    },
    Column {
        title: "范围",
        width: 150.0,
        left: false,
    },
    Column {
        title: "选项",
        width: 0.0,
        left: true,
    },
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

#[derive(Clone)]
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

#[derive(Clone)]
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
    send_failures: u64,
    failure_reported: bool,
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
            send_failures: 0,
            failure_reported: false,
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
    texts: HashMap<String, String>,
    auto: HashSet<String>,
    selected: Option<usize>,
}

struct EntryEditor {
    index: usize,
    name: String,
    channel: u8,
    id_text: String,
    ext: bool,
    fd: bool,
    brs: bool,
    data_text: String,
    period_text: String,
}

impl EntryEditor {
    fn frame(&self, capabilities: Option<&DeviceCapabilities>) -> Result<Frame, String> {
        let data =
            parse_data(&self.data_text).map_err(|reason| format!("数据格式错误：{reason}"))?;
        let can_id =
            parse_id(&self.id_text).ok_or_else(|| "ID 应为十六进制，如 123 或 1A0".to_string())?;
        let limit = if self.ext { 0x1FFF_FFFF } else { 0x7FF };
        if can_id > limit {
            return Err(format!(
                "{}帧 ID 最大 0x{limit:X}",
                if self.ext { "扩展" } else { "标准" }
            ));
        }
        if !self.fd && data.len() > 8 {
            return Err(format!("标准 CAN 最多 8 字节，当前为 {} 字节", data.len()));
        }
        if !endpoint_ok(self.channel, capabilities) {
            return Err("当前选择的物理端点未装配或不可发送。".to_string());
        }
        Ok(Frame {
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
}

/// 要主代理接手的事：切 ARXML 通道得改数据库选择，导入 E2E 只留一行日志。
pub enum SendRequest {
    SetArxmlChannel(String),
    E2eLoaded { messages: usize },
    Status(String),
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
    entry_editor: Option<EntryEditor>,
    /// 手动导入的旧版 E2E 类文件配置；数据库里没有这条报文时才用它。
    manual_e2e: HashMap<String, E2EConfig>,
    firmware_e2e: HashMap<u8, Vec<bstp::E2EEntry>>,
    requests: Vec<SendRequest>,
    log: LogSink,
    last_slot_sync: Option<Instant>,
    had_device: bool,
}

impl Default for SendPage {
    fn default() -> Self {
        Self::new(LogSink::default())
    }
}

impl SendPage {
    pub fn new(log: LogSink) -> Self {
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
            entry_editor: None,
            manual_e2e: HashMap::new(),
            firmware_e2e: HashMap::new(),
            requests: Vec::new(),
            log,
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
        self.firmware_e2e.clear();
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
    pub fn add_message_infos(
        &mut self,
        infos: &[&MessageInfo],
        databases: &DatabaseManager,
    ) -> usize {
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
                FileFilter::new("Python 生成类 (*.py)", &["py"]),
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
            let e2e = resolve_e2e(entry, databases, &self.manual_e2e);
            if entry.host_running && !matches!(e2e, E2eSlot::Ready(_)) {
                entry.host_running = false;
                entry.host_next = None;
                self.log.warn(format!(
                    "E2E 配置重载后无法解析，已暂停宿主周期发送：{}",
                    entry.name
                ));
            }
            entry.e2e = e2e;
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
        self.signal_window(ui, device, databases, capabilities);
        self.entry_editor_window(ui, device, databases, capabilities);
        self.notice_window(ui);
        if let Some(FileOutcome::Picked(paths)) = self.e2e_picker.ui(ui.ctx()) {
            match self.apply_e2e_files(&paths, databases) {
                Ok(count) => {
                    self.notice("E2E 配置", format!("已加载 {count} 条报文的 E2E 组"));
                    self.requests
                        .push(SendRequest::E2eLoaded { messages: count });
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
                    self.firmware_e2e.clear();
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
        let log = self.log.clone();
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
            if device.send_frame(&frame, false, SEND_TIMEOUT) {
                entry.sent += 1;
                if entry.failure_reported {
                    log.info(format!("周期发送已恢复：{}", frame_summary(&frame)));
                    entry.failure_reported = false;
                }
            } else {
                entry.send_failures += 1;
                if !entry.failure_reported {
                    let reason = device
                        .take_last_error()
                        .unwrap_or_else(|| "设备未返回 TX_ACK".to_string());
                    log.error(format!(
                        "周期发送失败：{}；{}（后续失败不重复刷日志）",
                        frame_summary(&frame),
                        reason
                    ));
                    entry.failure_reported = true;
                }
            }
            let period = Duration::from_secs_f64((entry.period_ms / 1000.0).max(0.001));
            entry.host_next = Some(if now - next > period {
                now + period
            } else {
                next + period
            });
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
        let identity_before = (self.id_text.clone(), self.channel, self.ext, self.fd);
        theme::labelframe(ui, "报文编辑", |ui| {
            ui.horizontal(|ui| {
                ui.label("ARXML 通道");
                if arxml_channels.is_empty() {
                    ui.add_enabled(
                        false,
                        Button::new(RichText::new(arxml_channel.clone()).weak()),
                    )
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
                if ui
                    .add(theme::outline_button("从数据库选…", SECONDARY))
                    .clicked()
                {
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
                ui.add_space(8.0);
                if ui.add(theme::outline_button("单次发送", WARNING)).clicked() {
                    self.send_once(device, capabilities);
                }
            });
        });
        if identity_before != (self.id_text.clone(), self.channel, self.ext, self.fd) {
            self.refresh_message_identity(databases);
        }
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
        theme::labelframe(
            ui,
            "发送列表（周期发送由固件本地调度）",
            |ui| {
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
                    if ui
                        .add(theme::outline_button("移到顶部", SECONDARY))
                        .clicked()
                    {
                        self.move_selected_to_top();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(theme::outline_button("删除选中", DANGER)).clicked() {
                            self.remove_selected(device);
                        }
                    });
                });

                ui.horizontal(|ui| {
                    if ui
                        .add(theme::outline_button("全选可见", SECONDARY))
                        .clicked()
                    {
                        self.selected = visible.clone();
                    }
                    if ui
                        .add(theme::outline_button("清除选择", SECONDARY))
                        .clicked()
                    {
                        self.selected.clear();
                    }
                    ui.label(format!("已选 {} 条", self.selected.len()));
                    ui.label(
                        RichText::new("Ctrl+单击多选 · Shift+单击连续选择 · Ctrl+A 全选可见")
                            .weak(),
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
                                    let state = if entry.running() {
                                        "运行中"
                                    } else {
                                        "停止"
                                    };
                                    let state_color =
                                        if entry.running() { SUCCESS } else { text_color };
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
                                    cell(
                                        ui,
                                        COLUMNS[4].width,
                                        RichText::new(entry.kind_text()),
                                        true,
                                    );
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
                            let (ctrl, shift) =
                                ui.input(|input| (input.modifiers.ctrl, input.modifiers.shift));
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
                    self.open_entry_editor(index);
                }
            },
        );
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
                let (low, high) = if left <= right {
                    (left, right)
                } else {
                    (right, left)
                };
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
                        for filter in [StateFilter::All, StateFilter::Running, StateFilter::Stopped]
                        {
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
                            cell(
                                ui,
                                width,
                                RichText::new(column.title).strong(),
                                !column.left,
                            );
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

    fn signal_window(
        &mut self,
        ui: &mut Ui,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let Some(mut editor) = self.signal_editor.take() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let mut commits: Vec<(usize, String)> = Vec::new();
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
                ui.label(
                    RichText::new(
                        "物理值可直接编辑，Enter 或失去焦点后确认；E2E CRC / counter 自动生成。",
                    )
                    .weak(),
                );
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
                            cell_with_height(
                                ui,
                                width,
                                SIGNAL_ROW_HEIGHT,
                                RichText::new(column.title).strong(),
                                !column.left,
                            );
                        }
                    });
                });
                ui.separator();
                let signals = &editor.message.signals;
                let mut clicked: Option<usize> = None;
                ScrollArea::vertical()
                    .max_height(380.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, SIGNAL_ROW_HEIGHT, signals.len(), |ui, range| {
                        for row in range {
                            let signal = &signals[row];
                            let value = editor.values.get(&signal.name).copied().unwrap_or(0.0);
                            let automatic = editor.auto.contains(&signal.name);
                            let note = if automatic {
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
                            let (rect, response) =
                                begin_row_with_height(ui, fill, SIGNAL_ROW_HEIGHT);
                            ui.scope_builder(
                                UiBuilder::new()
                                    .max_rect(rect)
                                    .layout(Layout::left_to_right(Align::Center)),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    cell_with_height(
                                        ui,
                                        SIGNAL_COLUMNS[0].width,
                                        SIGNAL_ROW_HEIGHT,
                                        RichText::new(&signal.name),
                                        false,
                                    );
                                    if automatic {
                                        cell_with_height(
                                            ui,
                                            SIGNAL_COLUMNS[1].width,
                                            SIGNAL_ROW_HEIGHT,
                                            RichText::new("自动").color(WARNING),
                                            true,
                                        );
                                    } else {
                                        let text = editor
                                            .texts
                                            .entry(signal.name.clone())
                                            .or_insert_with(|| format_g(value, 6));
                                        let response = ui.add_sized(
                                            [
                                                SIGNAL_COLUMNS[1].width - 4.0,
                                                SIGNAL_ROW_HEIGHT - 2.0,
                                            ],
                                            TextEdit::singleline(text).align(Align2::CENTER_CENTER),
                                        );
                                        if response.lost_focus()
                                            || (response.has_focus()
                                                && ui.input(|input| input.key_pressed(Key::Enter)))
                                        {
                                            commits.push((row, text.clone()));
                                        }
                                    }
                                    cell_with_height(
                                        ui,
                                        SIGNAL_COLUMNS[2].width,
                                        SIGNAL_ROW_HEIGHT,
                                        RichText::new(&signal.unit),
                                        true,
                                    );
                                    cell_with_height(
                                        ui,
                                        SIGNAL_COLUMNS[3].width,
                                        SIGNAL_ROW_HEIGHT,
                                        RichText::new(signal.range_text()),
                                        true,
                                    );
                                    cell_with_height(
                                        ui,
                                        note_width,
                                        SIGNAL_ROW_HEIGHT,
                                        RichText::new(note),
                                        false,
                                    );
                                },
                            );
                            if response.clicked() {
                                clicked = Some(row);
                            }
                        }
                    });
                if let Some(row) = clicked {
                    editor.selected = Some(row);
                }
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("编码并加入列表")).clicked() {
                        apply = true;
                    }
                    if ui.add(theme::outline_button("取消", DANGER)).clicked() {
                        cancel = true;
                    }
                });
            });

        for (row, text) in commits {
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
            self.upsert_current_entry(device, databases, capabilities);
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
        if !value.is_finite() {
            self.notice("值格式错误", "请输入有限数字或选项名称");
            return;
        }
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
        editor.texts.insert(signal.name.clone(), format_g(value, 6));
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
        match self.frame_from_editor(capabilities) {
            Ok(frame) => Some(frame),
            Err(reason) => {
                self.notice("帧配置无效", reason);
                None
            }
        }
    }

    fn frame_from_editor(
        &self,
        capabilities: Option<&DeviceCapabilities>,
    ) -> Result<Frame, String> {
        let data =
            parse_data(&self.data_text).map_err(|reason| format!("数据格式错误：{reason}"))?;
        let can_id =
            parse_id(&self.id_text).ok_or_else(|| "ID 应为十六进制，如 123 或 1A0".to_string())?;
        let limit = if self.ext { 0x1FFF_FFFF } else { 0x7FF };
        if can_id > limit {
            return Err(format!(
                "{}帧 ID 最大 0x{limit:X}",
                if self.ext { "扩展" } else { "标准" }
            ));
        }
        if !self.fd && data.len() > 8 {
            return Err(format!("标准 CAN 最多 8 字节，当前为 {} 字节", data.len()));
        }
        if !endpoint_ok(self.channel, capabilities) {
            return Err("当前选择的物理端点未装配或不可发送。".to_string());
        }
        Ok(Frame {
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
                .lookup(
                    i64::from(frame.can_id),
                    frame.ide,
                    Some(u32::from(frame.chn)),
                )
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

    fn upsert_current_entry(
        &mut self,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let Some(frame) = self.build_frame(capabilities) else {
            return;
        };
        let period = self
            .period_text
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            .max(0.0);
        let name = if self.name_text.trim().is_empty() {
            frame.id_text()
        } else {
            self.name_text.trim().to_string()
        };
        let info = self
            .current_message
            .clone()
            .filter(|info| message_matches_frame(info, &frame));
        let (message_name, database_path, message_channel) =
            message_metadata(info.as_ref(), databases);
        let existing = info.as_ref().and_then(|info| {
            self.entries.iter().position(|entry| {
                entry.message_name == info.name
                    && entry.message_channel == info.channel
                    && entry.frame.can_id == frame.can_id
                    && entry.frame.ide == frame.ide
                    && entry.frame.fd == frame.fd
                    && entry.frame.chn == frame.chn
            })
        });
        if let Some(index) = existing {
            let running = self.entries[index].running();
            self.stop_entry(index, device);
            let entry = &mut self.entries[index];
            entry.frame = frame.clone();
            entry.period_ms = period;
            entry.name = name;
            entry.message_name = message_name;
            entry.database_path = database_path;
            entry.message_channel = message_channel;
            entry.e2e = E2eSlot::Unknown;
            entry.sent = 0;
            entry.send_failures = 0;
            entry.failure_reported = false;
            if running {
                self.start_entry(index, device, databases, capabilities);
            }
            self.selected = vec![index];
            self.log.info(format!(
                "信号已编码并更新发送列表：{}",
                frame_summary(&frame)
            ));
        } else {
            let index = self.entries.len();
            self.entries.push(Entry::new(
                frame.clone(),
                period,
                name,
                message_name,
                database_path,
                message_channel,
            ));
            self.selected = vec![index];
            self.log.info(format!(
                "信号已编码并加入发送列表：{}",
                frame_summary(&frame)
            ));
        }
        self.requests.push(SendRequest::Status(
            "信号已编码并同步到发送列表".to_string(),
        ));
    }

    fn send_once(&mut self, device: Option<&Device>, capabilities: Option<&DeviceCapabilities>) {
        let started = Instant::now();
        let mut frame = match self.frame_from_editor(capabilities) {
            Ok(frame) => frame,
            Err(reason) => {
                let text = format!("单次发送中止：{reason}");
                self.log.error(&text);
                self.notice("发送失败", &text);
                self.requests.push(SendRequest::Status(text));
                return;
            }
        };
        let mut summary = frame_summary(&frame);
        self.log.info(format!(
            "单次发送开始：{summary}，同步={}，补偿={}",
            self.sync,
            if self.no_compensation { "关" } else { "开" }
        ));
        let Some(device) = device else {
            let text = format!("单次发送失败：设备未连接；{summary}");
            self.log.error(&text);
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            self.requests.push(SendRequest::Status(text));
            return;
        };
        if let Some(info) = self.current_message.clone() {
            if message_matches_frame(&info, &frame) {
                if let Some(config) = self.current_e2e.as_mut() {
                    frame.data = config.apply(&frame.data);
                    self.data_text = hex_text(&frame.data);
                    summary = frame_summary(&frame);
                    self.log.info(format!("单次发送已应用 E2E：{summary}"));
                }
            } else if self.current_e2e.is_some() {
                let text = "当前 ID、帧格式或物理通道与所选数据库报文不一致；本次按原始数据发送，未应用 E2E。".to_string();
                self.log.warn(&text);
                self.notice("E2E 未应用", &text);
            }
        }
        let ok = device.send_frame(&frame, self.sync, SEND_TIMEOUT);
        let elapsed = started.elapsed();
        if ok {
            let text = format!(
                "单次发送成功：{summary}，耗时 {:.1} ms",
                elapsed.as_secs_f64() * 1000.0
            );
            self.log.info(&text);
            self.requests.push(SendRequest::Status(text));
        } else {
            let reason = device
                .take_last_error()
                .unwrap_or_else(|| "设备未返回 TX_ACK".to_string());
            let text = format!("单次发送失败：{summary}；{reason}");
            self.log.error(&text);
            self.notice("发送失败", &text);
            self.requests.push(SendRequest::Status(text));
        }
    }

    // ---------- 数据库选择 / 信号编辑 ----------

    fn open_picker(&mut self, databases: &DatabaseManager, for_signal: bool) {
        let messages: Vec<MessageInfo> =
            databases.all_messages(true).into_iter().cloned().collect();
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
        let mut texts = HashMap::new();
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
            texts.insert(signal.name.clone(), format_g(value, 6));
        }
        self.signal_editor = Some(SignalEditor {
            message: info.clone(),
            values,
            texts,
            auto,
            selected: None,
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
        self.name_text = info.name.clone();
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

    fn refresh_message_identity(&mut self, databases: &DatabaseManager) {
        let previous_name = self.current_message.as_ref().map(|info| info.name.clone());
        let can_id = parse_id(&self.id_text);
        let info = can_id
            .and_then(|can_id| {
                databases.lookup(i64::from(can_id), self.ext, Some(u32::from(self.channel)))
            })
            .filter(|info| (info.is_fd || info.length > 8) == self.fd)
            .cloned();
        if let Some(info) = info {
            self.current_e2e = self.e2e_for(&info, databases).cloned();
            self.current_message = Some(info.clone());
            self.name_text = info.name;
        } else {
            self.current_message = None;
            self.current_e2e = None;
            if previous_name
                .as_deref()
                .is_some_and(|name| name == self.name_text.trim())
            {
                self.name_text = can_id
                    .map(|can_id| format!("0x{can_id:X}"))
                    .unwrap_or_default();
            }
        }
    }

    fn open_entry_editor(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        self.entry_editor = Some(EntryEditor {
            index,
            name: entry.name.clone(),
            channel: entry.frame.chn,
            id_text: entry.frame.id_text(),
            ext: entry.frame.ide,
            fd: entry.frame.fd,
            brs: entry.frame.brs,
            data_text: entry.frame.data_text(),
            period_text: format_g(entry.period_ms, 6),
        });
    }

    fn entry_editor_window(
        &mut self,
        ui: &mut Ui,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) {
        let Some(mut editor) = self.entry_editor.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        egui::Window::new("编辑发送项")
            .id(egui::Id::unique("send_entry_editor"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_size([620.0, 300.0])
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                let channels: Vec<u8> = capabilities
                    .map(DeviceCapabilities::available_channels)
                    .unwrap_or_else(|| ALL_CHANNELS.to_vec())
                    .into_iter()
                    .filter(|channel| {
                        capabilities.is_none_or(|capabilities| capabilities.can_tx(*channel))
                    })
                    .collect();
                ui.horizontal(|ui| {
                    ui.label("名称");
                    ui.add(TextEdit::singleline(&mut editor.name).desired_width(220.0));
                    ui.label("周期ms");
                    ui.add(TextEdit::singleline(&mut editor.period_text).desired_width(90.0));
                });
                ui.horizontal(|ui| {
                    ui.label("通道");
                    let mut channel = editor.channel;
                    egui::ComboBox::from_id_salt("send_entry_channel")
                        .selected_text(channel_label(channel))
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for candidate in channels {
                                ui.selectable_value(
                                    &mut channel,
                                    candidate,
                                    channel_label(candidate),
                                );
                            }
                        });
                    editor.channel = channel;
                    ui.label("ID(hex)");
                    ui.add(TextEdit::singleline(&mut editor.id_text).desired_width(110.0));
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut editor.ext, "扩展帧");
                    ui.checkbox(&mut editor.fd, "FD");
                    ui.checkbox(&mut editor.brs, "BRS");
                });
                ui.label("数据(hex)");
                ui.add(
                    TextEdit::singleline(&mut editor.data_text)
                        .desired_width((ui.available_width() - 16.0).max(240.0)),
                );
                ui.label(
                    RichText::new("保存后会更新发送列表；正在运行的周期任务会按新配置重启。")
                        .weak(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("保存")).clicked() {
                        save = true;
                    }
                    if ui.add(theme::outline_button("取消", SECONDARY)).clicked() {
                        cancel = true;
                    }
                });
            });
        let mut saved = false;
        if save {
            saved = self.save_entry_editor(&editor, device, databases, capabilities);
        }
        if open && !saved && !cancel {
            self.entry_editor = Some(editor);
        }
    }

    fn save_entry_editor(
        &mut self,
        editor: &EntryEditor,
        device: Option<&Device>,
        databases: &DatabaseManager,
        capabilities: Option<&DeviceCapabilities>,
    ) -> bool {
        let frame = match editor.frame(capabilities) {
            Ok(frame) => frame,
            Err(reason) => {
                self.notice("发送项配置无效", reason);
                return false;
            }
        };
        let period = match editor.period_text.trim().parse::<f64>() {
            Ok(period) if period.is_finite() && period >= 0.0 => period,
            _ => {
                self.notice("周期无效", "周期应为大于或等于 0 的数字，单位 ms。");
                return false;
            }
        };
        let Some(old) = self.entries.get(editor.index) else {
            return false;
        };
        let running = old.running();
        let old_name = old.name.clone();
        let old_message_name = old.message_name.clone();
        let info = databases
            .lookup(
                i64::from(frame.can_id),
                frame.ide,
                Some(u32::from(frame.chn)),
            )
            .filter(|info| (info.is_fd || info.length > 8) == frame.fd)
            .cloned();
        let name = if editor.name.trim().is_empty()
            || (editor.name.trim() == old_name && info.is_some())
            || (editor.name.trim() == old_name && info.is_none() && !old_message_name.is_empty())
        {
            info.as_ref()
                .map(|info| info.name.clone())
                .unwrap_or_else(|| frame.id_text())
        } else {
            editor.name.trim().to_string()
        };
        let (message_name, database_path, message_channel) =
            message_metadata(info.as_ref(), databases);
        self.stop_entry(editor.index, device);
        let entry = &mut self.entries[editor.index];
        entry.frame = frame.clone();
        entry.period_ms = period;
        entry.name = name;
        entry.message_name = message_name;
        entry.database_path = database_path;
        entry.message_channel = message_channel;
        entry.e2e = E2eSlot::Unknown;
        entry.sent = 0;
        entry.send_failures = 0;
        entry.failure_reported = false;
        if running {
            self.start_entry(editor.index, device, databases, capabilities);
        }
        self.selected = vec![editor.index];
        let text = format!("发送项已更新：{}", frame_summary(&frame));
        self.log.info(&text);
        self.requests.push(SendRequest::Status(text));
        true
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
            let text = "发送失败：设备未连接".to_string();
            self.log.error(&text);
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            self.requests.push(SendRequest::Status(text));
            return;
        };
        let log = self.log.clone();
        let mut plain: Vec<Frame> = Vec::new();
        let mut plain_indices: Vec<usize> = Vec::new();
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
                    if device.send_frame(&entry.frame, false, SEND_TIMEOUT) {
                        entry.sent += 1;
                        entry.failure_reported = false;
                    } else {
                        entry.send_failures += 1;
                        let reason = device
                            .take_last_error()
                            .unwrap_or_else(|| "设备未返回 TX_ACK".to_string());
                        log.error(format!(
                            "选中发送失败：{}；{reason}",
                            frame_summary(&entry.frame)
                        ));
                    }
                }
                E2eKind::None => {
                    plain.push(entry.frame.clone());
                    plain_indices.push(index);
                }
            }
        }
        if !plain.is_empty() {
            let summary = plain
                .iter()
                .map(frame_summary)
                .collect::<Vec<_>>()
                .join("；");
            log.info(format!("批量发送开始：{} 条；{summary}", plain.len()));
            if device.send_frames(&plain, false, SEND_TIMEOUT) {
                for index in plain_indices {
                    self.entries[index].sent += 1;
                    self.entries[index].failure_reported = false;
                }
                log.info(format!("批量发送成功：{} 条", plain.len()));
            } else {
                for index in plain_indices {
                    self.entries[index].send_failures += 1;
                }
                let reason = device
                    .take_last_error()
                    .unwrap_or_else(|| "设备未返回 TX_ACK".to_string());
                let text = format!("批量发送失败：{} 条；{reason}", plain.len());
                log.error(&text);
                self.notice("发送失败", &text);
                self.requests.push(SendRequest::Status(text));
            }
        }
        if !identity_errors.is_empty() {
            let text = format!(
                "以下发送项的数据库定义不唯一或已不存在，未发送：\n{}",
                identity_errors.join("\n")
            );
            log.error(&text);
            self.notice("发送项数据库身份错误", &text);
        }
        if !blocked.is_empty() {
            let text = format!(
                "以下发送项的物理端点未装配或不可发送：\n{}",
                blocked.join("\n")
            );
            log.error(&text);
            self.notice("端点未装配", &text);
        }
    }

    fn upload_firmware_e2e(&mut self, device: &Device, channel: u8, current: usize) -> Option<u16> {
        let live_slots: HashMap<u16, _> = device
            .cyc_slots()
            .into_iter()
            .map(|slot| (slot.slot_id, slot))
            .collect();
        let live_e2e_slots: HashSet<u16> = live_slots
            .values()
            .filter(|slot| slot.mode_flags & bstp::CYC_FLAG_E2E_MASK != 0)
            .map(|slot| slot.slot_id)
            .collect();
        let has_running_e2e = self.entries.iter().enumerate().any(|(index, entry)| {
            index != current
                && entry.frame.chn == channel
                && entry
                    .slot_id
                    .is_some_and(|slot| live_e2e_slots.contains(&slot))
        });
        let mut table = if has_running_e2e {
            self.firmware_e2e.get(&channel).cloned()?
        } else {
            Vec::new()
        };
        let mut masks = HashMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let live_slot = entry.slot_id.and_then(|slot| live_slots.get(&slot));
            if entry.frame.chn != channel
                || (index != current
                    && !entry
                        .slot_id
                        .is_some_and(|slot| live_e2e_slots.contains(&slot)))
            {
                continue;
            }
            match &entry.e2e {
                E2eSlot::Ready(config) => {
                    let groups = firmware_e2e_entries(config, entry.frame.data.len())?;
                    let mask = if index == current {
                        append_firmware_e2e_groups(&mut table, &groups)?
                    } else {
                        let old_mask = live_slot.map(|slot| slot.e2e_cfg_idx).unwrap_or(0);
                        match firmware_e2e_mask_matches(&table, old_mask, &groups) {
                            Some(mask) => mask,
                            None => append_firmware_e2e_groups(&mut table, &groups)?,
                        }
                    };
                    masks.insert(index, mask);
                }
                E2eSlot::Unknown => {
                    if index == current
                        || entry
                            .slot_id
                            .is_some_and(|slot| live_e2e_slots.contains(&slot))
                    {
                        self.log
                            .warn("仍有运行中的 E2E 槽等待重载配置，新周期改用宿主 E2E");
                        return None;
                    }
                }
                _ => {}
            }
        }
        let current_mask = masks.get(&current).copied()?;
        if !device.upload_e2e(&table, channel) {
            self.log.warn("固件 E2E 表上传失败，本轮改用宿主 E2E");
            return None;
        }
        self.firmware_e2e.insert(channel, table);
        for (index, mask) in masks {
            if index == current {
                continue;
            }
            if let Some(slot) = self.entries[index].slot_id {
                if !device.update_cyc_e2e_mask(slot, mask) {
                    self.log.error("固件 E2E 组掩码更新失败，未启动新的周期槽");
                    return None;
                }
            }
        }
        Some(current_mask)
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
            let text = "周期发送启动失败：设备未连接".to_string();
            self.log.error(&text);
            self.notice("未连接", "请先连接设备（可先用「模拟设备」试界面）");
            self.requests.push(SendRequest::Status(text));
            return;
        };
        let (kind, frame, period_us, name, id_text, period_text) = {
            let Some(entry) = self.entries.get_mut(index) else {
                return;
            };
            if entry.running() || entry.period_ms <= 0.0 {
                return;
            }
            let name = entry.name.clone();
            if !endpoint_ok(entry.frame.chn, capabilities) {
                let text = format!("{name} 的物理端点未装配或不可发送。");
                self.log.error(&text);
                self.notice("端点未装配", &text);
                return;
            }
            let kind = ensure_e2e(entry, databases, &self.manual_e2e);
            if kind == E2eKind::IdentityError {
                let text = format!("无法唯一确认 {name} 的数据库定义，未启动周期发送。");
                self.log.error(&text);
                self.notice("发送项数据库身份错误", &text);
                return;
            }
            entry.sent = 0;
            entry.send_failures = 0;
            entry.failure_reported = false;
            (
                kind,
                entry.frame.clone(),
                (entry.period_ms * 1000.0) as u32,
                name,
                entry.frame.id_text(),
                entry.period_text(),
            )
        };
        if kind == E2eKind::Ready {
            if capabilities.is_some_and(|caps| caps.supports_e2e_mask(frame.chn)) {
                if let Some(mask) = self.upload_firmware_e2e(device, frame.chn, index) {
                    match device.add_cyc_e2e_mask(frame.clone(), period_us, mask, no_compensation) {
                        Some(slot) => {
                            if let Some(entry) = self.entries.get_mut(index) {
                                entry.slot_id = Some(slot);
                            }
                            self.log.info(format!(
                                "周期发送已启动（固件 E2E 槽 {}，组掩码 0x{mask:04X}）：{}，周期 {} ms",
                                slot,
                                frame_summary(&frame),
                                period_text
                            ));
                        }
                        None => {
                            let text =
                                format!("{name} / {id_text}（固件拒绝 E2E 周期槽），可手动重试");
                            self.log.error(format!("周期发送启动失败：{text}"));
                            self.notice("周期发送启动失败", text);
                        }
                    }
                    return;
                }
                self.log
                    .warn("当前 E2E 配置无法全部下发到固件，本轮改用宿主 E2E");
            }
            if let Some(entry) = self.entries.get_mut(index) {
                entry.host_running = true;
                entry.host_next = Some(
                    Instant::now()
                        + Duration::from_secs_f64((period_us as f64 / 1000.0).max(0.001)),
                );
            }
            self.log.info(format!(
                "周期发送已启动（宿主 E2E）：{}，周期 {} ms",
                frame_summary(&frame),
                period_text
            ));
            return;
        }
        match device.add_cyc(frame.clone(), period_us, false, 0xFFFF, no_compensation) {
            Some(slot) => {
                if let Some(entry) = self.entries.get_mut(index) {
                    entry.slot_id = Some(slot);
                }
                self.log.info(format!(
                    "周期发送已启动（固件槽 {}）：{}，周期 {} ms",
                    slot,
                    frame_summary(&frame),
                    period_text
                ));
            }
            None => {
                let text = format!("{name} / {id_text}（固件拒绝），可手动重试");
                self.log.error(format!("周期发送启动失败：{text}"));
                self.notice("周期发送启动失败", text);
            }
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

    fn move_selected_to_top(&mut self) {
        let selected = self.selected_indices();
        if selected.is_empty() {
            return;
        }
        let running = selected
            .iter()
            .filter(|index| self.entries[**index].running())
            .count();
        let mut moving = Vec::with_capacity(selected.len());
        let mut remaining = Vec::with_capacity(self.entries.len() - selected.len());
        for (index, entry) in self.entries.drain(..).enumerate() {
            if selected.binary_search(&index).is_ok() {
                moving.push(entry);
            } else {
                remaining.push(entry);
            }
        }
        let count = moving.len();
        moving.append(&mut remaining);
        self.entries = moving;
        self.selected = (0..count).collect();
        self.last_click = None;
        let text = if running == 0 {
            format!("已将 {count} 个发送项移到顶部")
        } else {
            format!(
                "已将 {count} 个发送项移到顶部；{running} 个运行中的槽位保持原时序，停止后重新启动即按新顺序下发"
            )
        };
        self.log.info(&text);
        self.requests.push(SendRequest::Status(text));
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
    begin_row_with_height(ui, fill, ROW_HEIGHT)
}

fn begin_row_with_height(ui: &mut Ui, fill: Color32, height: f32) -> (Rect, Response) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    ui.painter().rect_filled(rect, 0.0, fill);
    (rect, response)
}

fn cell(ui: &mut Ui, width: f32, rich: RichText, center: bool) {
    cell_with_height(ui, width, ROW_HEIGHT, rich, center);
}

fn cell_with_height(ui: &mut Ui, width: f32, height: f32, rich: RichText, center: bool) {
    // 子 Ui 只按 min_rect 推进父光标，文字短的列会把后面的列整体往左挤，
    // 所以先把整列宽度占掉，再在固定矩形里排版。
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let align = if center { Align::Center } else { Align::Min };
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(align)),
    );
    child.add(Label::new(rich).truncate().selectable(false));
}

fn message_metadata(
    info: Option<&MessageInfo>,
    databases: &DatabaseManager,
) -> (String, String, Option<String>) {
    match info {
        Some(info) => (
            info.name.clone(),
            databases
                .database_for_message(info)
                .map(|database| absolute(&database.path))
                .unwrap_or_default(),
            info.channel.clone(),
        ),
        None => (String::new(), String::new(), None),
    }
}

fn frame_summary(frame: &Frame) -> String {
    let kind = if !frame.fd {
        "CAN"
    } else if frame.brs {
        "CAN-FD+BRS"
    } else {
        "CAN-FD"
    };
    format!(
        "{} {} {} DLC={} [{}]",
        channel_label(frame.chn),
        frame.id_text(),
        kind,
        frame.data.len(),
        frame.data_text()
    )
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
            out.push(u8::from_str_radix(part, 16).map_err(|_| DATA_FORMAT_HINT.to_string())?);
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
        && (info.is_fd || info.length > 8) == frame.fd
        && info.chn == u32::from(frame.chn)
}

fn same_message(left: &MessageInfo, right: &MessageInfo) -> bool {
    left.db_id() == right.db_id()
        && left.name == right.name
        && left.channel == right.channel
        && left.frame_id == right.frame_id
        && left.is_extended == right.is_extended
        && left.is_fd == right.is_fd
        && left.length == right.length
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

fn firmware_e2e_mask_matches(
    table: &[bstp::E2EEntry],
    mask: u16,
    groups: &[bstp::E2EEntry],
) -> Option<u16> {
    if groups.is_empty() {
        return None;
    }
    let mut group_index = 0;
    for index in 0..16 {
        if mask & (1u16 << index) != 0 {
            if table.get(index)? != groups.get(group_index)? {
                return None;
            }
            group_index += 1;
        }
    }
    (group_index == groups.len()).then_some(mask)
}

fn append_firmware_e2e_groups(
    table: &mut Vec<bstp::E2EEntry>,
    groups: &[bstp::E2EEntry],
) -> Option<u16> {
    if groups.is_empty() || table.len() + groups.len() > 16 {
        return None;
    }
    let mut mask = 0u16;
    for group in groups {
        mask |= 1u16 << table.len();
        table.push(group.clone());
    }
    Some(mask)
}

fn firmware_e2e_entries(config: &E2EConfig, frame_len: usize) -> Option<Vec<bstp::E2EEntry>> {
    use busspy_core::e2e::Fault;

    if config.fault != Fault::None || config.groups.len() > 16 || frame_len < 2 {
        return None;
    }
    let mut entries = Vec::with_capacity(config.groups.len());
    for (index, group) in config.groups.iter().enumerate() {
        if group.fault != Fault::None || group.byte_offset >= frame_len {
            return None;
        }
        let profile = match group.profile.as_str() {
            "1" => 1,
            "11" => 11,
            _ => return None,
        };
        let length = if group.data_length_bits > 0 {
            group.data_length_bits / 8
        } else {
            frame_len
        }
        .min(frame_len);
        if !(2..=64).contains(&length) || length <= group.byte_offset {
            return None;
        }
        let counter_bit = group.byte_offset * 8 + group.counter_offset_bits;
        let crc_bit = group.byte_offset * 8 + group.crc_offset_bits;
        let counter_bits = if group.data_id_mode == 3 { 8 } else { 4 };
        if counter_bit + counter_bits > length * 8
            || crc_bit > u8::MAX as usize
            || crc_bit + 8 > length * 8
        {
            return None;
        }
        let counter_mod = u8::try_from(group.counter_mod).ok()?;
        if counter_mod == 0
            || group.data_id > u16::MAX as u32
            || !(-1..=3).contains(&group.data_id_mode)
        {
            return None;
        }
        entries.push(bstp::E2EEntry {
            profile,
            counter_mod,
            byte_offset: u8::try_from(group.byte_offset).ok()?,
            data_length_bytes: u8::try_from(length).ok()?,
            data_id: u16::try_from(group.data_id).ok()?,
            counter_offset_bits: u16::try_from(counter_bit).ok()?,
            crc_offset_bits: crc_bit as u8,
            data_id_mode: group.data_id_mode.max(0) as u8,
            counter_bits: 4,
            counter_init: u32::try_from(*config.counters.get(index)?).ok()?,
        });
    }
    Some(entries)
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

#[cfg(test)]
mod tests {
    use super::*;
    use busspy_core::e2e::E2EGroup;

    fn e2e_group(
        data_id_mode: i32,
        counter_offset_bits: usize,
        crc_offset_bits: usize,
    ) -> E2EGroup {
        let mut group = E2EGroup::new("Group", "11", 0);
        group.data_id_mode = data_id_mode;
        group.counter_offset_bits = counter_offset_bits;
        group.crc_offset_bits = crc_offset_bits;
        group
    }

    #[test]
    fn reloading_e2e_files_resolves_running_host_slots() {
        let root = std::env::temp_dir().join(format!(
            "busspy-e2e-reload-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("e2e.py");
        std::fs::write(
            &path,
            r#"class FrameReload:
    msg_name = 'FrameReload'
    sig_group_dict = {'GroupG': ['CrcChks', 'CounterCntr']}
    e2e_profile_dict = {'GroupG': 'PROFILE_G'}
    class CrcChks:
        startbit = 0
        length = 8
    class CounterCntr:
        startbit = 8
        length = 4
"#,
        )
        .unwrap();
        let mut page = SendPage::default();
        let mut entry = Entry::new(
            Frame::default(),
            10.0,
            "FrameReload".to_string(),
            "FrameReload".to_string(),
            String::new(),
            None,
        );
        entry.e2e = E2eSlot::Ready(E2EConfig::new("FrameReload", Vec::new()));
        entry.host_running = true;
        page.entries.push(entry);
        let mut unresolved = Entry::new(
            Frame::default(),
            10.0,
            "Missing".to_string(),
            "Missing".to_string(),
            "missing.arxml".to_string(),
            None,
        );
        unresolved.e2e = E2eSlot::Ready(E2EConfig::new("Missing", Vec::new()));
        unresolved.host_running = true;
        page.entries.push(unresolved);

        assert_eq!(
            page.apply_e2e_files(&[path.clone()], &DatabaseManager::new()),
            Ok(1)
        );
        let config = page.manual_e2e.get("FrameReload").unwrap();
        assert!(matches!(&page.entries[0].e2e, E2eSlot::Ready(actual)
            if actual.message_name == config.message_name
                && actual.groups.len() == config.groups.len()
                && actual.groups[0].profile == config.groups[0].profile));
        assert!(page.entries[0].host_running);
        assert!(matches!(page.entries[1].e2e, E2eSlot::IdentityError));
        assert!(!page.entries[1].host_running);
        assert!(page.entries[1].host_next.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn firmware_e2e_groups_keep_existing_indices() {
        let first = bstp::E2EEntry::default();
        let second = bstp::E2EEntry {
            data_id: 1,
            ..bstp::E2EEntry::default()
        };
        let mut table = Vec::new();
        assert_eq!(
            append_firmware_e2e_groups(&mut table, std::slice::from_ref(&first)),
            Some(1)
        );
        assert_eq!(
            firmware_e2e_mask_matches(&table, 1, std::slice::from_ref(&first)),
            Some(1)
        );
        assert_eq!(
            append_firmware_e2e_groups(&mut table, &[second.clone()]),
            Some(2)
        );
        assert_eq!(table, vec![first, second]);
    }

    #[test]
    fn identical_firmware_e2e_groups_keep_independent_counters() {
        let group = bstp::E2EEntry::default();
        let mut table = Vec::new();
        assert_eq!(
            append_firmware_e2e_groups(&mut table, std::slice::from_ref(&group)),
            Some(1)
        );
        assert_eq!(
            append_firmware_e2e_groups(&mut table, std::slice::from_ref(&group)),
            Some(2)
        );
        assert_eq!(table, vec![group.clone(), group]);
    }

    #[test]
    fn firmware_e2e_mask_rejects_changed_group_order() {
        let first = bstp::E2EEntry::default();
        let second = bstp::E2EEntry {
            data_id: 1,
            ..bstp::E2EEntry::default()
        };
        assert_eq!(
            firmware_e2e_mask_matches(&[first.clone(), second.clone()], 3, &[second, first]),
            None
        );
    }

    #[test]
    fn firmware_e2e_group_overflow_does_not_change_table() {
        let table: Vec<_> = (0..16)
            .map(|data_id| bstp::E2EEntry {
                data_id,
                ..bstp::E2EEntry::default()
            })
            .collect();
        let mut actual = table.clone();
        let extra = bstp::E2EEntry {
            data_id: 100,
            ..bstp::E2EEntry::default()
        };
        assert_eq!(append_firmware_e2e_groups(&mut actual, &[extra]), None);
        assert_eq!(actual, table);
    }

    #[test]
    fn firmware_e2e_groups_reject_empty_config() {
        let mut table = Vec::new();
        assert_eq!(append_firmware_e2e_groups(&mut table, &[]), None);
        assert!(table.is_empty());
    }

    #[test]
    fn firmware_e2e_mode3_rejects_counter_without_high_nibble_room() {
        let config = E2EConfig::new("Frame", vec![e2e_group(3, 60, 0)]);
        assert!(firmware_e2e_entries(&config, 8).is_none());
    }

    #[test]
    fn firmware_e2e_non_mode3_keeps_four_bit_counter_limit() {
        let config = E2EConfig::new("Frame", vec![e2e_group(0, 60, 0)]);
        let entries = firmware_e2e_entries(&config, 8).unwrap();
        assert_eq!(entries[0].counter_offset_bits, 60);
        assert_eq!(entries[0].counter_bits, 4);
    }

    #[test]
    fn firmware_e2e_mode3_accepts_exact_fit() {
        let config = E2EConfig::new("Frame", vec![e2e_group(3, 56, 0)]);
        let entries = firmware_e2e_entries(&config, 8).unwrap();
        assert_eq!(entries[0].counter_offset_bits, 56);
        assert_eq!(entries[0].data_id_mode, 3);
    }
}
