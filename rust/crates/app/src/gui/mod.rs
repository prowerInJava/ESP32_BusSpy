//! 图形界面。

mod dbdlg;
mod dbtree;
mod devdlg;
mod eth;
mod filer;
mod fonts;
mod graph;
mod logsink;
mod msgbox;
mod picker;
mod replay;
mod search;
mod send;
mod settings;
mod signal;
mod stat;
mod theme;
mod trace;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use busspy_core::bstp::{self, Frame};
use busspy_core::database::{CanDatabase, DatabaseManager, MessageInfo, SignalInfo};
use busspy_core::device::{CapabilitySource, Device};
use busspy_core::mock::{CapabilityMode, MockTransport};
use busspy_core::project::{load_databases, Project};
use busspy_core::tracebuf::TraceBuffer;
use busspy_core::{meta, transport};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    vec2, Align, Context, FontFamily, FontId, Label, Layout, Margin, RichText, Sense, Stroke,
    TextStyle, Ui,
};
use serde_json::{Map, Value};

use logsink::{Entry, Level, LogSink};
use settings::Settings;
use theme::{DANGER, SUCCESS, WARNING};

const REFRESH: Duration = Duration::from_millis(100);
/// 波形页有数据滚动时用更高的重绘频率：10 FPS 看滚动的曲线明显发卡。
const REFRESH_GRAPH: Duration = Duration::from_millis(33);
/// 没连设备也没在回放时没有数据可画，整屏重绘是白烧的；留一个慢心跳只为捡后台日志这类低频变化。
const REFRESH_IDLE: Duration = Duration::from_millis(500);
const STAT_POLL: Duration = Duration::from_millis(500);
const LOG_PAGE_LINES: usize = 2000;
const LOG_DOCK_LINES: usize = 5;
const LOG_DOCK_KEEP: usize = 600;

/// 没连设备时通道映射对话框里仍然列出的全部端点。
const ALL_ENDPOINTS: [u8; 6] = [
    bstp::chn::CANFD_1,
    bstp::chn::CAN_CLASSIC_1,
    bstp::chn::ETH,
    bstp::chn::CANFD_2,
    bstp::chn::CAN_CLASSIC_2,
    bstp::chn::CAN_CLASSIC_3,
];

/// 变更记录直接编进程序：Python 版是运行时去读仓库里的 CHANGELOG.md，
/// 打包后读不到就空了。
const CHANGELOG: &str = include_str!("../../../../../CHANGELOG.md");

/// 窗口图标编进程序，单文件分发时不用再带一份 data/app.png。
const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/app.png");

/// X11 单条请求上限约 256 KB，256×256 的 RGBA 图标刚好超出，属性会写不进去
/// （winit 静默忽略），所以统一缩到这个边长再交给窗口。
const ICON_MAX_SIDE: u32 = 128;

/// 解码失败就退回系统默认图标，不能因为图标起不来。
fn app_icon() -> Option<Arc<egui::IconData>> {
    match eframe::icon_data::from_png_bytes(APP_ICON_PNG) {
        Ok(icon) => Some(Arc::new(shrink_icon(icon, ICON_MAX_SIDE))),
        Err(error) => {
            eprintln!("图标解码失败，改用系统默认图标: {error}");
            None
        }
    }
}

/// 反复对半取 2×2 均值，直到边长不超过 `limit`。
fn shrink_icon(icon: egui::IconData, limit: u32) -> egui::IconData {
    let mut icon = icon;
    while !icon.is_empty() && (icon.width > limit || icon.height > limit) {
        let width = (icon.width / 2).max(1);
        let height = (icon.height / 2).max(1);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0u32; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let source_x = (x * 2 + dx).min(icon.width - 1);
                        let source_y = (y * 2 + dy).min(icon.height - 1);
                        let index = ((source_y * icon.width + source_x) * 4) as usize;
                        for (channel, total) in sum.iter_mut().enumerate() {
                            *total += u32::from(icon.rgba[index + channel]);
                        }
                    }
                }
                rgba.extend(sum.iter().map(|total| (total / 4) as u8));
            }
        }
        icon = egui::IconData {
            rgba,
            width,
            height,
        };
    }
    icon
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Trace,
    Graph,
    Send,
    Signal,
    Stat,
    Eth,
    Log,
}

impl Tab {
    const ALL: [Tab; 7] = [
        Tab::Trace,
        Tab::Graph,
        Tab::Send,
        Tab::Signal,
        Tab::Stat,
        Tab::Eth,
        Tab::Log,
    ];

    fn title(self) -> &'static str {
        match self {
            Tab::Trace => "Trace",
            Tab::Graph => "波形",
            Tab::Send => "发送",
            Tab::Signal => "信号",
            Tab::Stat => "统计",
            Tab::Eth => "以太网",
            Tab::Log => "日志",
        }
    }

    fn index(self) -> usize {
        Tab::ALL
            .iter()
            .position(|tab| *tab == self)
            .unwrap_or_default()
    }

    fn from_index(index: usize) -> Tab {
        Tab::ALL.get(index).copied().unwrap_or(Tab::Trace)
    }

    fn from_key(text: &str) -> Option<Tab> {
        Tab::ALL.iter().copied().find(|tab| tab.key() == text)
    }

    fn key(self) -> &'static str {
        match self {
            Tab::Trace => "trace",
            Tab::Graph => "graph",
            Tab::Send => "send",
            Tab::Signal => "signal",
            Tab::Stat => "stat",
            Tab::Eth => "eth",
            Tab::Log => "log",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnMode {
    Usb,
    Udp,
    Mock,
}

impl ConnMode {
    fn text(self) -> &'static str {
        match self {
            ConnMode::Usb => "USB (CDC)",
            ConnMode::Udp => "网络 (UDP)",
            ConnMode::Mock => "模拟设备",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ConnMode::Usb => "usb",
            ConnMode::Udp => "udp",
            ConnMode::Mock => "mock",
        }
    }

    fn from_key(text: &str) -> Self {
        match text {
            "udp" => ConnMode::Udp,
            "mock" => ConnMode::Mock,
            _ => ConnMode::Usb,
        }
    }
}

/// 改值时这条报文属于哪一类节点：无色节点既不发也不 Override。
#[derive(Clone, Copy, PartialEq, Eq)]
enum EditState {
    Simulated,
    Monitored,
    Ignored,
}

/// 帧分发：接收线程只做记账，解码一律留给界面线程。
struct Feed {
    buffer: Arc<TraceBuffer>,
    inbox: graph::SharedInbox,
}

impl Feed {
    fn push(&self, frames: &[Frame]) {
        self.buffer.extend(frames);
        graph::collect(&self.inbox, frames);
    }
}

/// 等待文件选择器结果的工程 / 导出动作。
enum PendingFile {
    OpenProject,
    OpenProjectFolder,
    SaveProject,
    ExportTrace { kind: trace::ExportKind },
}

pub struct App {
    buffer: Arc<TraceBuffer>,
    feed: Arc<Feed>,
    device: Option<Device>,
    baseline_reset: Option<Receiver<(Device, bool)>>,
    databases: DatabaseManager,
    project: Project,
    settings: Settings,
    log: LogSink,
    log_seq: u64,
    log_lines: Vec<Entry>,
    tab: Tab,
    trace: trace::TracePage,
    graph: graph::GraphPage,
    send: send::SendPage,
    signal: signal::SignalPage,
    overrides: signal::Overrides,
    stat: stat::StatPage,
    eth: eth::EthPage,
    dbtree: dbtree::DbTree,
    db_loader: dbdlg::DbLoader,
    msgbox: msgbox::MessageBox,
    filer: filer::FilePicker,
    pending_file: Option<PendingFile>,
    pending_channel_map: Option<String>,
    pending_raw_mode: bool,
    replay: replay::ReplayPanel,
    replay_reset: Arc<AtomicBool>,
    devdlg: devdlg::DeviceDialogs,
    conn_mode: ConnMode,
    target: String,
    udp_host: String,
    udp_port: u16,
    candidates: Vec<(String, String)>,
    paused: bool,
    status: String,
    last_stat_poll: Option<Instant>,
    show_about: bool,
    show_changelog: bool,
    log_auto_scroll: bool,
    last_debug_report: Instant,
    last_debug_rx: u64,
    udp_target: String,
    title: String,
    auto_connect: bool,
}

pub fn run(project: Option<PathBuf>, mock: bool, tab: Option<String>) -> i32 {
    let settings = Settings::load();
    let size = settings.window_size.unwrap_or([1280.0, 800.0]);
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        // Trace 表的固定列宽已经占掉近 900 点，再窄就只能截断。
        .with_min_inner_size([1020.0, 620.0])
        .with_title(format!("{} {}", meta::APP_NAME, meta::host_version_text()));
    // 与 Python 版共用同一份图标。
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }
    if let Some(position) = settings.window_pos {
        viewport = viewport.with_position(position);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        meta::APP_NAME,
        options,
        Box::new(move |cc| {
            let mut app = App::new(settings, project, mock, tab);
            app.setup(cc);
            Ok(Box::new(app))
        }),
    );
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("界面启动失败: {error}");
            1
        }
    }
}

impl App {
    fn new(settings: Settings, project: Option<PathBuf>, mock: bool, tab: Option<String>) -> Self {
        let buffer = Arc::new(TraceBuffer::default());
        let graph = graph::GraphPage::new();
        let feed = Arc::new(Feed {
            buffer: Arc::clone(&buffer),
            inbox: graph.inbox(),
        });
        let replay_reset = Arc::new(AtomicBool::new(false));
        let reset_flag = Arc::clone(&replay_reset);
        let log = LogSink::default();
        let sink: replay::FrameSink = {
            let feed = Arc::clone(&feed);
            Arc::new(move |frames: &[Frame]| feed.push(frames))
        };
        let replay = replay::ReplayPanel::new(replay::ReplayHooks {
            sink,
            // 回放线程里也会调，只能置标志位，界面线程下一帧再清数据。
            on_reset: Some(Arc::new(move || reset_flag.store(true, Ordering::SeqCst))),
            on_begin: None,
            on_end: None,
        });
        let mut app = Self {
            buffer,
            feed,
            device: None,
            baseline_reset: None,
            databases: DatabaseManager::new(),
            project: Project::new("未命名工程"),
            conn_mode: if mock {
                ConnMode::Mock
            } else {
                ConnMode::from_key(&settings.conn_mode)
            },
            target: settings.target.clone(),
            udp_host: settings.udp_host.clone(),
            udp_port: settings.udp_port,
            udp_target: format!("{}:{}", settings.udp_host, settings.udp_port),
            settings,
            log: log.clone(),
            log_seq: 0,
            log_lines: Vec::new(),
            tab: tab.as_deref().and_then(Tab::from_key).unwrap_or(Tab::Trace),
            trace: trace::TracePage::new(),
            graph,
            send: send::SendPage::new(log),
            signal: signal::SignalPage::new(),
            overrides: signal::Overrides::default(),
            stat: stat::StatPage::new(),
            eth: eth::EthPage::new(),
            dbtree: dbtree::DbTree::new(),
            db_loader: dbdlg::DbLoader::new(),
            msgbox: msgbox::MessageBox::new(),
            filer: filer::FilePicker::new(),
            pending_file: None,
            pending_channel_map: None,
            pending_raw_mode: false,
            replay,
            replay_reset,
            devdlg: devdlg::DeviceDialogs::new(),
            candidates: Vec::new(),
            paused: false,
            status: "未连接".to_string(),
            last_stat_poll: None,
            show_about: false,
            show_changelog: false,
            log_auto_scroll: true,
            last_debug_report: Instant::now(),
            last_debug_rx: 0,
            title: String::new(),
            auto_connect: mock,
        };
        app.refresh_ports();
        let startup = project.or_else(|| {
            if app.settings.auto_open_project && !app.settings.last_project.is_empty() {
                Some(PathBuf::from(&app.settings.last_project))
            } else {
                None
            }
        });
        if let Some(path) = startup {
            app.open_project(&path);
        }
        app.debug(format!(
            "上位机 {} 启动，数据库 {} 个 / 报文 {} 条",
            meta::host_version_text(),
            app.databases.len(),
            app.databases.message_count()
        ));
        app
    }

    fn setup(&mut self, cc: &eframe::CreationContext<'_>) {
        if !fonts::install(&cc.egui_ctx) {
            self.log.warn("没有找到中文字体，界面文字可能显示为方块");
        }
        self.apply_theme(&cc.egui_ctx);
        if let Some(scale) = self.settings.ui_scale {
            cc.egui_ctx.set_pixels_per_point(scale);
        }
        self.trace
            .set_visible(self.tab == Tab::Trace, &self.buffer, &self.databases);
        if self.auto_connect {
            self.connect();
        }
    }

    fn debug(&self, message: impl Into<String>) {
        if self.settings.debug_logging {
            self.log.debug(message);
        }
    }

    fn set_debug_logging(&mut self, enabled: bool) {
        if self.settings.debug_logging == enabled {
            return;
        }
        self.settings.debug_logging = enabled;
        self.settings.save();
        self.replay.set_debug(enabled);
        self.last_debug_report = Instant::now();
        self.last_debug_rx = self.buffer.total_received();
        self.log.info(if enabled {
            "调试日志已开启"
        } else {
            "调试日志已关闭"
        });
    }

    fn apply_theme(&self, ctx: &Context) {
        let dark = self.settings.theme != "light";
        let mode = if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        // 只改 visuals 不够：默认跟随系统主题，窗口创建时系统主题还没上报，
        // 写进的那套样式到第一帧就被另一套顶掉了。
        ctx.set_theme(mode);
        ctx.set_style_of(mode, theme::style(dark));
    }

    // ---------- 连接 ----------

    fn refresh_ports(&mut self) {
        self.candidates = transport::list_candidates();
        self.debug(format!(
            "发现通信端点 {} 个：{}",
            self.candidates.len(),
            self.candidates
                .iter()
                .map(|(port, label)| format!("{port}({label})"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let known = self.candidates.iter().any(|(port, _)| *port == self.target);
        if !known {
            self.target = self
                .candidates
                .first()
                .map(|(port, _)| port.clone())
                .unwrap_or_default();
        }
    }

    /// 工具栏里那个「host:port」输入框：边打边解析，端口写坏就只换主机名。
    fn apply_udp_target(&mut self) {
        let text = self.udp_target.trim().to_string();
        if let Some((host, port)) = text.rsplit_once(':') {
            if let Ok(port) = port.trim().parse::<u16>() {
                self.udp_host = host.trim().to_string();
                self.udp_port = port;
                return;
            }
        }
        if !text.is_empty() {
            self.udp_host = text;
        }
    }

    fn connect(&mut self) {
        if self.baseline_reset.is_some() {
            self.log.warn("正在恢复测试基线，请稍候");
            return;
        }
        if self.replay.is_active() {
            self.log.warn("回放期间不能连接设备，请先停止回放");
            return;
        }
        if self.conn_mode == ConnMode::Udp {
            self.apply_udp_target();
        }
        let destination = match self.conn_mode {
            ConnMode::Usb => self.target.clone(),
            ConnMode::Udp => format!("{}:{}", self.udp_host, self.udp_port),
            ConnMode::Mock => "内置模拟器".to_string(),
        };
        self.debug(format!("正在连接 {destination}"));
        let mut device = match self.conn_mode {
            ConnMode::Usb => {
                if self.target.is_empty() {
                    self.log.error("没有选择串口");
                    return;
                }
                Device::over_usb(&self.target, 115_200)
            }
            ConnMode::Udp => Device::over_udp(&self.udp_host, self.udp_port),
            ConnMode::Mock => {
                Device::new(Box::new(MockTransport::new(200, CapabilityMode::Device)))
            }
        };
        if let Err(error) = device.connect() {
            self.log.error(format!("连接失败：{error}"));
            return;
        }
        let capabilities = device.capabilities();
        if let Some(info) = &capabilities.info {
            self.debug(format!(
                "设备 {} / {} / 固件 {} / 电源策略 {}",
                info.model, info.hw_profile, info.firmware, info.power_policy
            ));
        }
        for endpoint in capabilities.present_endpoints() {
            self.debug(format!(
                "端点 {}：{}，模式 {}，能力 {}，上限 {}k/{}k",
                endpoint.endpoint_id,
                endpoint.label,
                endpoint.mode_text(),
                endpoint.feature_text(),
                endpoint.max_arb_kbps,
                endpoint.max_data_kbps
            ));
        }
        let feed = Arc::clone(&self.feed);
        device.add_frame_listener(move |frames| feed.push(frames));
        self.status = format!("已连接  {}", device.description());
        self.log.info(self.status.clone());
        self.device = Some(device);
        self.last_stat_poll = None;
        self.validate_project_hardware();
    }

    fn disconnect(&mut self) {
        if self.baseline_reset.is_some() {
            self.log.warn("正在恢复测试基线，请稍候");
            return;
        }
        if let Some(mut device) = self.device.take() {
            self.debug(format!("断开 {}", device.description()));
            device.disconnect();
            self.log.info("已断开连接");
        }
        self.devdlg.on_disconnect();
        self.status = "未连接".to_string();
        self.stat.on_disconnect();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.buffer.set_paused(paused);
        self.log.info(if paused {
            "已暂停采集"
        } else {
            "已恢复采集"
        });
    }

    fn clear(&mut self) {
        let frames = self.buffer.len();
        self.buffer.clear();
        self.trace.rebuild(&self.buffer, &self.databases);
        self.debug(format!("清空 Trace 缓冲（{frames} 帧）"));
    }

    // ---------- 工程 ----------

    fn new_project(&mut self) {
        self.project = Project::new("未命名工程");
        self.databases.clear();
        self.clear();
        self.graph.from_config(&[], &self.databases);
        self.signal.clear();
        self.send.from_config(&[]);
        self.overrides.clear();
        self.log.info("已新建工程");
    }

    fn open_project_dialog(&mut self) {
        self.request_file(
            PendingFile::OpenProject,
            filer::FileRequest::new("打开工程", filer::FileMode::OpenFile)
                .filters(vec![
                    filer::FileFilter::new("BusSpy 工程 (*.bsp)", &["bsp"]),
                    filer::FileFilter::all_files(),
                ])
                .start_dir(
                    self.project
                        .path
                        .as_ref()
                        .and_then(|path| path.parent().map(Path::to_path_buf)),
                ),
        );
    }

    fn open_project_folder_dialog(&mut self) {
        self.request_file(
            PendingFile::OpenProjectFolder,
            filer::FileRequest::new("打开工程目录", filer::FileMode::PickFolder),
        );
    }

    /// 弹应用内文件选择器；结果回来后在 `handle_file_outcome` 里落地。
    fn request_file(&mut self, pending: PendingFile, request: filer::FileRequest) {
        self.pending_file = Some(pending);
        self.filer.open(request);
    }

    fn handle_file_outcome(&mut self, outcome: filer::FileOutcome) {
        let Some(pending) = self.pending_file.take() else {
            return;
        };
        let filer::FileOutcome::Picked(paths) = outcome else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        match pending {
            PendingFile::OpenProject | PendingFile::OpenProjectFolder => self.open_project(&path),
            PendingFile::SaveProject => self.save_project(Some(&path)),
            PendingFile::ExportTrace { kind } => self.write_export(&path, kind),
        }
    }

    fn open_project(&mut self, path: &Path) {
        match Project::load(path) {
            Ok(project) => {
                self.project = project;
                self.databases.clear();
                self.clear();
                for warning in load_databases(&self.project, &mut self.databases, |_| {}) {
                    self.log.warn(warning);
                }
                let trace_config = Value::Object(self.project.trace.clone());
                self.trace
                    .from_config(&trace_config, &self.buffer, &self.databases);
                let graph_config = self.project.graph.clone();
                self.graph.from_config(&graph_config, &self.databases);
                let watch_config = self.project.watch.clone();
                for warning in self.signal.from_config(&watch_config, &self.databases) {
                    self.log.warn(warning);
                }
                let transmit_config = self.project.transmit.clone();
                self.send.from_config(&transmit_config);
                self.overrides.clear();
                if let Some(mode) = self.project.device.get("mode").and_then(Value::as_str) {
                    self.conn_mode = ConnMode::from_key(mode);
                }
                if let Some(target) = self.project.device.get("target").and_then(Value::as_str) {
                    if !target.is_empty() {
                        self.target = target.to_string();
                    }
                }
                if let Some(index) = self
                    .project
                    .layout
                    .get("active_tab")
                    .and_then(Value::as_u64)
                {
                    self.tab = Tab::from_index(index as usize);
                }
                self.settings.last_project = path.to_string_lossy().into_owned();
                self.debug(format!(
                    "工程数据库加载完成：{} 个数据库 / {} 条报文",
                    self.databases.len(),
                    self.databases.message_count()
                ));
                self.log.info(format!("已打开工程 {}", path.display()));
            }
            Err(error) => self.log.error(error),
        }
    }

    fn collect_project(&mut self) {
        if let Some(object) = self.trace.to_config().as_object().cloned() {
            self.project.trace = object;
        }
        self.project.graph = self.graph.to_config(&self.databases);
        self.project.watch = self.signal.to_config();
        self.project.transmit = self.send.to_config();
        self.project.databases = self
            .databases
            .databases()
            .iter()
            .map(database_entry)
            .collect();
        self.project.hardware = self.hardware_snapshot();
        let mut device = Map::new();
        device.insert("mode".to_string(), Value::from(self.conn_mode.key()));
        device.insert("target".to_string(), Value::from(self.target.clone()));
        self.project.device = device;
        self.project
            .layout
            .insert("active_tab".to_string(), Value::from(self.tab.index()));
    }

    fn save_project(&mut self, dir: Option<&Path>) {
        self.collect_project();
        match self.project.save(dir, Some(&self.databases)) {
            Ok(()) => {
                self.debug(format!(
                    "工程保存完成：{} 个数据库，发送 {} 项，监视 {} 项，波形 {} 条",
                    self.project.databases.len(),
                    self.project.transmit.len(),
                    self.project.watch.len(),
                    self.project.graph.len()
                ));
                if let Some(path) = &self.project.path {
                    self.settings.last_project = path.to_string_lossy().into_owned();
                    let directory = path.parent().unwrap_or(path);
                    self.log.info(format!(
                        "工程已保存到 {}（数据库快照在 dbcache；分发时复制整个工程文件夹）",
                        directory.display()
                    ));
                } else {
                    self.log.info("工程已保存");
                }
            }
            Err(error) => self.log.error(error),
        }
    }

    fn save_project_dialog(&mut self) {
        self.request_file(
            PendingFile::SaveProject,
            filer::FileRequest::new("工程另存为（选择父目录）", filer::FileMode::SaveFolder)
                .suggested_name(&self.project.name)
                .start_dir(
                    self.project
                        .path
                        .as_ref()
                        .and_then(|path| path.parent().map(Path::to_path_buf)),
                ),
        );
    }

    fn open_last_project(&mut self) {
        if self.settings.last_project.is_empty() {
            self.log.warn("没有上次打开的工程记录");
            return;
        }
        let path = PathBuf::from(&self.settings.last_project);
        self.open_project(&path);
    }

    // ---------- 数据库 ----------

    /// 加载流程交回来的事：入库、ARXML 按需弹通道映射、失败与提示走弹窗。
    fn handle_db_event(&mut self, event: dbdlg::DbEvent) {
        match event {
            dbdlg::DbEvent::Loaded(database) => {
                let path = database.path.clone();
                let network = database.network.is_some();
                let index = self.databases.add_loaded(*database);
                let messages = self
                    .databases
                    .database(index)
                    .map(|database| database.messages().len())
                    .unwrap_or(0);
                self.project.mark_dirty();
                self.log
                    .info(format!("已加载数据库 {path}（{messages} 条报文）"));
                if network {
                    match self.dbtree.request_channel_map_for(&self.databases, &path) {
                        Ok(()) => self.pending_channel_map = Some(path),
                        Err(reason) => self.log.warn(reason),
                    }
                }
            }
            dbdlg::DbEvent::Failed { path, error } => {
                self.log.error(format!("加载失败 {path}：{error}"));
                self.msgbox.error("加载失败", &format!("{path}\n\n{error}"));
            }
            dbdlg::DbEvent::Skipped { path } => {
                self.log.warn(format!("跳过与所选方式不符的文件：{path}"));
            }
            dbdlg::DbEvent::EnterRawMode => {
                if self.databases.is_empty() {
                    self.log.info("原始报文模式：未加载数据库");
                } else {
                    self.pending_raw_mode = true;
                    let count = self.databases.len();
                    self.msgbox.confirm(
                        "切换到原始报文模式",
                        &format!("当前已加载 {count} 个数据库，切换后会全部卸载。\n继续？"),
                    );
                }
            }
        }
    }

    /// 通道映射对话框没点确定就关了：与 Python 版一致，这条库不加载。
    fn finish_pending_channel_map(&mut self) {
        let Some(path) = self.pending_channel_map.clone() else {
            return;
        };
        if self.dbtree.channel_map_open() {
            return;
        }
        self.pending_channel_map = None;
        self.databases.remove(&path);
        self.graph.retain_databases(&self.databases);
        self.trace.rebuild(&self.buffer, &self.databases);
        self.log.info(format!("已取消通道映射，未加载 {path}"));
    }

    // ---------- 导出 ----------

    fn export_trace(&mut self, kind: trace::ExportKind) {
        if self.buffer.all_frames().is_empty() {
            self.log.warn("Trace 缓冲是空的，没有可导出的报文");
            return;
        }
        let (title, extension) = match kind {
            trace::ExportKind::Csv => ("导出 Trace 为 CSV", "csv"),
            trace::ExportKind::Blf => ("导出 Trace 为 BLF", "blf"),
            trace::ExportKind::Asc => ("导出 Trace 为 ASC", "asc"),
        };
        let trace_dir = crate::paths::writable_dir().join("trace");
        self.request_file(
            PendingFile::ExportTrace { kind },
            filer::FileRequest::new(title, filer::FileMode::SaveFile)
                .filters(vec![
                    filer::FileFilter::new(
                        &format!("{} (*.{})", extension.to_ascii_uppercase(), extension),
                        &[extension],
                    ),
                    filer::FileFilter::all_files(),
                ])
                .suggested_name(&format!("trace.{extension}"))
                .start_dir(trace_dir.is_dir().then_some(trace_dir)),
        );
    }

    fn write_export(&mut self, path: &Path, kind: trace::ExportKind) {
        let frames = self.buffer.all_frames();
        let extension = match kind {
            trace::ExportKind::Csv => "csv",
            trace::ExportKind::Blf => "blf",
            trace::ExportKind::Asc => "asc",
        };
        let path = if path.extension().is_some() {
            path.to_path_buf()
        } else {
            path.with_extension(extension)
        };
        let result =
            match kind {
                trace::ExportKind::Csv => self
                    .write_csv(&frames, &path)
                    .map_err(|error| error.to_string()),
                trace::ExportKind::Blf => busspy_core::logfile::export_blf(&frames, &path)
                    .map_err(|error| error.to_string()),
                trace::ExportKind::Asc => busspy_core::logfile::export_asc(&frames, &path)
                    .map_err(|error| error.to_string()),
            };
        match result {
            Ok(count) => self
                .log
                .info(format!("已导出 {count} 帧到 {}", path.display())),
            Err(error) => self.log.error(format!("导出失败：{error}")),
        }
    }

    /// 与 Python 版导出格式一致：utf-8-sig BOM，Excel 直接双击不乱码。
    fn write_csv(&self, frames: &[Frame], path: &Path) -> std::io::Result<usize> {
        write_csv_file(&self.databases, frames, path)
    }

    // ---------- 定时 ----------

    /// 收数据时波形页 30 FPS、其余页 10 FPS；空闲时只留慢心跳。
    fn refresh_interval(&self) -> Duration {
        if self.device.is_none() && !self.replay.is_active() {
            return REFRESH_IDLE;
        }
        if self.tab == Tab::Graph && !self.graph.is_paused() {
            REFRESH_GRAPH
        } else {
            REFRESH
        }
    }

    fn tick(&mut self, ctx: &Context) {
        if let Some(receiver) = &self.baseline_reset {
            if let Ok((device, ok)) = receiver.try_recv() {
                self.device = Some(device);
                self.baseline_reset = None;
                self.status = if ok {
                    "测试基线已恢复".to_string()
                } else {
                    "测试基线恢复失败".to_string()
                };
                if ok {
                    self.log
                        .info("已恢复测试基线：Normal、Wi-Fi 关闭、周期槽/队列/过滤清零");
                } else {
                    self.log.error("恢复测试基线失败，请检查设备连接");
                }
            }
        }
        let (entries, seq) = self.log.since(self.log_seq);
        if !entries.is_empty() {
            self.log_seq = seq;
            self.log_lines.extend(entries);
            let overflow = self.log_lines.len().saturating_sub(LOG_PAGE_LINES);
            if overflow > 0 {
                self.log_lines.drain(..overflow);
            }
        }

        if self.settings.debug_logging && self.last_debug_report.elapsed() >= Duration::from_secs(1)
        {
            let total = self.buffer.total_received();
            let delta = total.saturating_sub(self.last_debug_rx);
            self.last_debug_rx = total;
            self.last_debug_report = Instant::now();
            let mut parts = vec![format!(
                "RX 累计 {total}，本轮 {delta} 帧，缓冲 {}，丢弃 {}，覆盖 {}，待渲染 {}",
                self.buffer.len(),
                self.buffer.dropped(),
                self.buffer.history_overwritten(),
                self.buffer.pending_count()
            )];
            if let Some(device) = &self.device {
                let stats = device.stats_by_channel();
                for channel in device.capabilities().available_channels() {
                    if let Some(stat) = stats.get(&channel) {
                        let (rx_fps, tx_fps) = device.rates(channel);
                        parts.push(format!(
                            "ep{channel} {rx_fps:.1}/{tx_fps:.1} fps，rx={} tx={} drop={}/{} overflow={} tx_fail={} cyc_miss={} link={} clock={}",
                            stat.rx_frames,
                            stat.tx_frames,
                            stat.rx_drop,
                            stat.rx_queue_drop.unwrap_or(0),
                            stat.rx_overflow.unwrap_or(0),
                            stat.tx_fail,
                            stat.cyc_miss,
                            stat.link_up,
                            stat.clock_valid
                        ));
                    }
                }
            }
            self.log.debug(parts.join(" | "));
        }

        if self.replay_reset.swap(false, Ordering::SeqCst) {
            self.buffer.clear();
            self.trace.rebuild(&self.buffer, &self.databases);
            self.graph.clear_data();
        }
        self.replay.begin_pending();
        if self.replay.is_active() && self.device.is_some() {
            self.disconnect();
            self.log.warn("回放期间不允许收发总线报文，已断开设备连接");
        }
        if let Some(message) = self.replay.take_message() {
            self.log.info(message);
        }
        if let Some(error) = self.replay.take_error() {
            self.log.error(error);
        }
        for message in self.replay.take_debug() {
            self.log.debug(message);
        }
        self.replay.set_debug(self.settings.debug_logging);
        for event in self.devdlg.take_events() {
            match event {
                devdlg::DeviceEvent::WifiApplied { enabled, power_dbm } => self.log.info(format!(
                    "Wi-Fi 已设置：{}，功率 {power_dbm} dBm",
                    if enabled { "启用" } else { "关闭" }
                )),
                devdlg::DeviceEvent::DownloadModeRequested => {
                    self.log.info("已请求进入 ROM 下载模式")
                }
                devdlg::DeviceEvent::DownloadModeEntered => {
                    self.disconnect();
                    self.status = "设备处于 ROM 下载模式，可执行烧录".to_string();
                    self.log.info("设备已进入 ROM 下载模式，连接已断开");
                }
            }
        }
        for request in self.send.take_requests() {
            match request {
                send::SendRequest::SetArxmlChannel(channel) => self.set_arxml_channel(&channel),
                send::SendRequest::E2eLoaded { messages } => self
                    .log
                    .info(format!("已手动导入 {messages} 条报文的 E2E 组")),
                send::SendRequest::Status(text) => self.status = text,
            }
        }
        self.send.background(self.device.as_ref());

        let device = self.device.as_ref();
        self.trace.refresh(&self.buffer, &self.databases, device);
        // 隐藏页也要继续收点，否则切回波形页时窗口是空的。
        self.graph.ingest(&self.databases, &mut self.overrides);
        if self.tab == Tab::Signal {
            self.signal
                .refresh(&self.buffer, &self.databases, &mut self.overrides);
        }
        if let Some(device) = device {
            let due = self
                .last_stat_poll
                .map(|at| at.elapsed() >= STAT_POLL)
                .unwrap_or(true);
            if due {
                self.last_stat_poll = Some(Instant::now());
                for channel in device.capabilities().available_channels() {
                    device.request_stat(channel);
                }
            }
        }

        let outer = ctx.input(|input| input.viewport().outer_rect);
        if let Some(rect) = outer {
            self.settings.window_size = Some([rect.width(), rect.height()]);
            self.settings.window_pos = Some([rect.left(), rect.top()]);
        }
    }

    // ---------- 界面 ----------

    fn menu_bar(&mut self, ui: &mut Ui, ctx: &Context) {
        egui::menu::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("工程", |ui| {
                if ui.button("新建工程").clicked() {
                    ui.close();
                    self.new_project();
                }
                if ui.button("打开工程…").clicked() {
                    ui.close();
                    self.open_project_dialog();
                }
                if ui.button("打开工程目录…").clicked() {
                    ui.close();
                    self.open_project_folder_dialog();
                }
                if ui.button("打开上次工程").clicked() {
                    ui.close();
                    self.open_last_project();
                }
                ui.separator();
                if ui.button("保存工程").clicked() {
                    ui.close();
                    self.save_project(None);
                }
                if ui.button("工程另存为…").clicked() {
                    ui.close();
                    self.save_project_dialog();
                }
                ui.separator();
                if ui.button("导出 Trace 为 CSV…").clicked() {
                    ui.close();
                    self.export_trace(trace::ExportKind::Csv);
                }
                if ui.button("导出 Trace 为 BLF…").clicked() {
                    ui.close();
                    self.export_trace(trace::ExportKind::Blf);
                }
                if ui.button("导出 Trace 为 ASC…").clicked() {
                    ui.close();
                    self.export_trace(trace::ExportKind::Asc);
                }
                ui.separator();
                if ui.button("退出").clicked() {
                    ui.close();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("数据库", |ui| {
                if ui.button("加载 DBC/ARXML…").clicked() {
                    ui.close();
                    self.db_loader.open();
                }
                if ui.button("通道映射…").clicked() {
                    ui.close();
                    if let Err(reason) = self.dbtree.request_channel_map(&self.databases) {
                        self.log.warn(reason);
                    }
                }
                ui.separator();
                if ui.button("移除选中").clicked() {
                    ui.close();
                    self.remove_selected_database();
                }
                if ui.button("全部卸载").clicked() {
                    ui.close();
                    self.databases.clear();
                    self.graph.retain_databases(&self.databases);
                    self.overrides.clear();
                    self.log.info("已卸载全部数据库");
                }
            });
            ui.menu_button("设备", |ui| {
                if ui.button("连接").clicked() {
                    ui.close();
                    self.connect();
                }
                if ui.button("断开").clicked() {
                    ui.close();
                    self.disconnect();
                }
                ui.separator();
                ui.add_enabled(
                    self.device.is_some() && self.baseline_reset.is_none(),
                    egui::Button::new("恢复测试基线…"),
                )
                .clicked()
                .then(|| {
                    ui.close();
                    self.start_baseline_reset();
                });
                if ui.button("CAN-FD · TDC 配置…").clicked() {
                    ui.close();
                    self.devdlg.open_canfd();
                }
                if ui.button("Wi-Fi 设置…").clicked() {
                    ui.close();
                    self.devdlg.open_wifi();
                }
                if ui.button("进入下载模式…").clicked() {
                    ui.close();
                    self.devdlg.open_download();
                }
            });
            ui.menu_button("回放", |ui| {
                if ui.button("导入 ASC/BLF…").clicked() {
                    ui.close();
                    let endpoints = self.databases.endpoints();
                    self.replay.request_open(&endpoints);
                }
                if ui
                    .add_enabled(self.replay.is_active(), egui::Button::new("停止回放"))
                    .clicked()
                {
                    ui.close();
                    self.replay.stop();
                }
            });
            ui.menu_button("主题", |ui| {
                if ui.button("浅色").clicked() {
                    ui.close();
                    self.settings.theme = "light".to_string();
                    self.apply_theme(ctx);
                }
                if ui.button("深色").clicked() {
                    ui.close();
                    self.settings.theme = "dark".to_string();
                    self.apply_theme(ctx);
                }
            });
            ui.menu_button("视图", |ui| {
                let mut debug = self.settings.debug_logging;
                if ui.checkbox(&mut debug, "调试日志").changed() {
                    self.set_debug_logging(debug);
                }
                ui.separator();
                ui.label(RichText::new("界面缩放").weak());
                for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
                    if ui.button(format!("{:.0}%", scale * 100.0)).clicked() {
                        ui.close();
                        self.settings.ui_scale = Some(scale);
                        ctx.set_pixels_per_point(scale);
                    }
                }
                ui.separator();
                if ui.button("重新检测缩放").clicked() {
                    ui.close();
                    self.settings.ui_scale = None;
                    let native = ctx.native_pixels_per_point().unwrap_or(1.0);
                    ctx.set_pixels_per_point(native);
                }
            });
            ui.menu_button("帮助", |ui| {
                if ui.button("关于").clicked() {
                    ui.close();
                    self.show_about = true;
                }
                if ui.button("历史变更记录").clicked() {
                    ui.close();
                    self.show_changelog = true;
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("连接方式");
            egui::ComboBox::from_id_salt("conn_mode")
                .selected_text(self.conn_mode.text())
                .width(120.0)
                .show_ui(ui, |ui| {
                    for mode in [ConnMode::Usb, ConnMode::Udp, ConnMode::Mock] {
                        ui.selectable_value(&mut self.conn_mode, mode, mode.text());
                    }
                });
            match self.conn_mode {
                ConnMode::Usb => {
                    let candidates = self.candidates.clone();
                    let selected = self
                        .candidates
                        .iter()
                        .find(|(port, _)| *port == self.target)
                        .map(|(_, text)| text.clone())
                        .unwrap_or_else(|| "（未选择）".to_string());
                    egui::ComboBox::from_id_salt("target")
                        .selected_text(selected)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (port, text) in candidates {
                                ui.selectable_value(&mut self.target, port, text);
                            }
                        });
                }
                ConnMode::Udp => {
                    if ui
                        .add(egui::TextEdit::singleline(&mut self.udp_target).desired_width(180.0))
                        .changed()
                    {
                        self.apply_udp_target();
                    }
                }
                ConnMode::Mock => {
                    let mut text = "内置模拟器（无需硬件）".to_string();
                    ui.add_enabled(
                        false,
                        egui::TextEdit::singleline(&mut text).desired_width(180.0),
                    );
                }
            }
            if ui.button("刷新").clicked() {
                self.refresh_ports();
            }
            ui.add_space(8.0);
            let connected = self.device.is_some();
            if ui
                .add_enabled(!connected, egui::Button::new("连接"))
                .clicked()
            {
                self.connect();
            }
            if ui
                .add_enabled(connected, egui::Button::new("断开"))
                .clicked()
            {
                self.disconnect();
            }
            let mut paused = self.paused;
            if ui.checkbox(&mut paused, "暂停采集").changed() {
                self.set_paused(paused);
            }
            if ui.button("清空").clicked() {
                self.clear();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let databases = self.databases.len();
        let messages = self.databases.message_count();
        let db_text = if messages == 0 {
            "无数据库".to_string()
        } else {
            format!("{databases} 个数据库 / {messages} 条报文")
        };
        ui.horizontal(|ui| {
            match &self.device {
                Some(device) => {
                    let capabilities = device.capabilities();
                    let confirmed = capabilities.source == CapabilitySource::Device;
                    let tail = if confirmed {
                        capabilities.power_policy_text()
                    } else {
                        capabilities.source_text()
                    };
                    let color = if confirmed { SUCCESS } else { WARNING };
                    ui.label(RichText::new(format!("{}  ·  {tail}", self.status)).color(color));
                    let stats = device.stats_by_channel();
                    for channel in capabilities.available_channels() {
                        ui.add_space(8.0);
                        let label = capabilities.label(channel);
                        let stale = device.stat_is_stale(channel, Duration::from_secs(5));
                        match stats.get(&channel) {
                            Some(stat) if !stale => {
                                let active = stat.err_state == bstp::err_state::ACTIVE;
                                let color = if active && stat.clock_valid {
                                    SUCCESS
                                } else if active {
                                    WARNING
                                } else {
                                    DANGER
                                };
                                let clock = if stat.clock_valid {
                                    ""
                                } else {
                                    " · 时钟未确认"
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "{label} · {}{clock} · {:.1}% · Rx {}  Tx {}",
                                        stat.err_name(),
                                        stat.bus_load_percent(),
                                        group(u64::from(stat.rx_frames)),
                                        group(u64::from(stat.tx_frames)),
                                    ))
                                    .color(color),
                                );
                            }
                            _ => {
                                ui.label(RichText::new(format!("{label} · 等待 STAT")).weak());
                            }
                        }
                    }
                    ui.add_space(8.0);
                    match stats.values().next() {
                        Some(stat) if stat.wifi_up => {
                            ui.label(
                                RichText::new(format!("Wi-Fi 开 · {} dBm", stat.wifi_power_dbm))
                                    .color(WARNING),
                            );
                        }
                        Some(stat) => {
                            ui.label(
                                RichText::new(format!("Wi-Fi 关 · {} dBm", stat.wifi_power_dbm))
                                    .weak(),
                            );
                        }
                        None => {
                            ui.label(RichText::new("Wi-Fi -").weak());
                        }
                    }
                }
                None => {
                    ui.label(RichText::new(&self.status).weak());
                    ui.add_space(8.0);
                    ui.label(RichText::new("CAN -").weak());
                    ui.add_space(8.0);
                    ui.label(RichText::new("Wi-Fi -").weak());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(db_text).weak());
            });
        });
    }

    fn log_dock(&mut self, ui: &mut Ui) {
        ui.set_min_height((LOG_DOCK_LINES + 1) as f32 * 14.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("日志").weak());
            ui.checkbox(&mut self.log_auto_scroll, "自动滚动");
        });
        egui::ScrollArea::vertical()
            .max_height(LOG_DOCK_LINES as f32 * 14.0)
            .auto_shrink([false, false])
            .stick_to_bottom(self.log_auto_scroll)
            .show(ui, |ui| {
                let skip = self.log_lines.len().saturating_sub(LOG_DOCK_KEEP);
                for entry in &self.log_lines[skip..] {
                    if self.settings.debug_logging || !matches!(entry.level, Level::Debug) {
                        ui.label(entry_rich(ui, entry));
                    }
                }
            });
    }

    fn log_page(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.log_auto_scroll, "自动滚动");
            let mut debug = self.settings.debug_logging;
            if ui.checkbox(&mut debug, "调试日志").changed() {
                self.set_debug_logging(debug);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(theme::outline_button("清空", WARNING)).clicked() {
                    self.log.clear();
                    self.log_lines.clear();
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(self.log_auto_scroll)
            .show(ui, |ui| {
                for entry in &self.log_lines {
                    if self.settings.debug_logging || !matches!(entry.level, Level::Debug) {
                        ui.label(entry_rich(ui, entry));
                    }
                }
            });
    }

    fn central(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            theme::segmented(ui, &mut self.tab, &Tab::ALL, |tab| tab.title().to_string());
        });
        ui.add_space(6.0);
        let endpoints = self.endpoint_options();
        let databases = &self.databases;
        let dbtree = &mut self.dbtree;
        let events = egui::Panel::left("databases")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| dbtree.ui(ui, databases, &endpoints))
            .inner;
        for event in events {
            self.handle_tree_event(event);
        }
        self.finish_pending_channel_map();
        self.trace
            .set_visible(self.tab == Tab::Trace, &self.buffer, &self.databases);
        match self.tab {
            Tab::Trace => {
                let mut actions: Vec<trace::ChannelAction> = Vec::new();
                let edit = self.trace.ui(
                    ui,
                    &self.buffer,
                    &self.databases,
                    &mut self.overrides,
                    &mut actions,
                );
                if let Some(edit) = edit {
                    self.apply_signal_edit(edit);
                }
                for action in actions {
                    self.apply_channel_action(action);
                }
            }
            Tab::Graph => self
                .graph
                .ui(ui, &self.databases, &self.buffer, &mut self.overrides),
            Tab::Send => self.send.ui(ui, self.device.as_ref(), &self.databases),
            Tab::Signal => {
                if let Some(edit) =
                    self.signal
                        .ui(ui, &self.buffer, &self.databases, self.device.as_ref())
                {
                    self.apply_signal_edit(edit);
                }
            }
            Tab::Stat => self.stat.ui(ui, self.device.as_ref(), &self.buffer),
            Tab::Eth => self.eth.ui(ui, self.device.as_ref()),
            Tab::Log => self.log_page(ui),
        }
        if let Some(kind) = self.trace.take_export_request() {
            self.export_trace(kind);
        }
    }

    // ---------- 数据库树 ----------

    /// 通道映射对话框里可选的端点；没连设备时也列全部，免得界面变成死路。
    fn endpoint_options(&self) -> Vec<(u32, String)> {
        let capabilities = self.device.as_ref().map(|device| device.capabilities());
        let mut channels: Vec<u8> = match &capabilities {
            Some(capabilities) => capabilities
                .available_channels()
                .into_iter()
                .filter(|channel| capabilities.is_can(*channel))
                .collect(),
            None => Vec::new(),
        };
        if channels.is_empty() {
            channels = ALL_ENDPOINTS.to_vec();
        }
        channels
            .into_iter()
            .map(|channel| {
                let label = match &capabilities {
                    Some(capabilities) => capabilities.label(channel),
                    None => bstp::channel_name(channel).to_string(),
                };
                (u32::from(channel), label)
            })
            .collect()
    }

    fn database_index(&self, path: &str) -> Option<usize> {
        self.databases
            .databases()
            .iter()
            .position(|database| database.path == path)
    }

    fn handle_tree_event(&mut self, event: dbtree::TreeEvent) {
        match event {
            dbtree::TreeEvent::SetNodeRole {
                database,
                node,
                role,
            } => {
                let Some(index) = self.database_index(&database) else {
                    return;
                };
                let Some(target) = self.databases.database_mut(index) else {
                    return;
                };
                dbtree::set_node_role(target, &node, role);
                if role != dbtree::NodeRole::Monitored {
                    self.overrides.clear_for_node(target, &node);
                }
                let state = target.node_role(&node);
                self.trace.rebuild(&self.buffer, &self.databases);
                self.project.mark_dirty();
                self.log
                    .info(format!("节点 {node} -> {state}；模拟与监视集合已更新"));
            }
            dbtree::TreeEvent::MonitorAllNodes { database } => {
                let Some(index) = self.database_index(&database) else {
                    return;
                };
                let Some(target) = self.databases.database_mut(index) else {
                    return;
                };
                dbtree::monitor_all_nodes(target);
                self.trace.rebuild(&self.buffer, &self.databases);
                self.project.mark_dirty();
                self.log.info("已把非模拟节点全部设为监视");
            }
            dbtree::TreeEvent::ClearMonitoredNodes { database } => {
                let Some(index) = self.database_index(&database) else {
                    return;
                };
                let Some(target) = self.databases.database_mut(index) else {
                    return;
                };
                dbtree::clear_monitored_nodes(target);
                for node in target.nodes() {
                    self.overrides.clear_for_node(target, &node);
                }
                self.trace.rebuild(&self.buffer, &self.databases);
                self.project.mark_dirty();
                self.log.info("已清空监视节点");
            }
            dbtree::TreeEvent::AddToSend { messages } => {
                let infos: Vec<&MessageInfo> = messages
                    .iter()
                    .filter_map(|message| message.locate(&self.databases))
                    .collect();
                if infos.is_empty() {
                    return;
                }
                let added = self.send.add_message_infos(&infos, &self.databases);
                self.project.mark_dirty();
                self.log.info(format!("已加入 {added} 条报文到发送列表"));
            }
            dbtree::TreeEvent::AddToSignal { pairs } => {
                let mut resolved: Vec<(&MessageInfo, &SignalInfo)> = Vec::new();
                for pair in &pairs {
                    let Some(info) = pair.message.locate(&self.databases) else {
                        continue;
                    };
                    let Some(signal) = info
                        .signals
                        .iter()
                        .find(|signal| signal.name == pair.signal)
                    else {
                        continue;
                    };
                    resolved.push((info, signal));
                }
                if resolved.is_empty() {
                    return;
                }
                let added = self.signal.add_pairs(&resolved, &self.databases);
                self.project.mark_dirty();
                self.log.info(format!("已加入 {added} 个信号到监视列表"));
            }
            dbtree::TreeEvent::ApplyChannelMap {
                database,
                mapping,
                simulated,
            } => {
                let Some(index) = self.database_index(&database) else {
                    return;
                };
                let Some(target) = self.databases.database_mut(index) else {
                    return;
                };
                dbtree::apply_channel_map(target, &mapping, &simulated);
                self.pending_channel_map = None;
                self.trace.rebuild(&self.buffer, &self.databases);
                self.project.mark_dirty();
            }
        }
    }

    fn remove_selected_database(&mut self) {
        let Some(path) = self.dbtree.selected_database().map(str::to_string) else {
            self.log.warn("请先在数据库树里选中要移除的数据库");
            return;
        };
        let Some(index) = self.database_index(&path) else {
            return;
        };
        if let Some(database) = self.databases.database(index) {
            for node in database.nodes() {
                self.overrides.clear_for_node(database, &node);
            }
        }
        self.databases.remove(&path);
        self.graph.retain_databases(&self.databases);
        self.trace.rebuild(&self.buffer, &self.databases);
        self.project.mark_dirty();
        self.log.info(format!("已移除数据库 {path}"));
    }

    /// 发送页切 ARXML 通道：只动含这个通道的 ARXML 库，DBC 的节点选择保持原样。
    fn set_arxml_channel(&mut self, channel: &str) {
        let old = self
            .databases
            .databases()
            .iter()
            .find(|database| database.network.is_some())
            .and_then(|database| database.active_channel.clone())
            .unwrap_or_else(|| "-".to_string());
        for index in 0..self.databases.len() {
            let Some(database) = self.databases.database_mut(index) else {
                continue;
            };
            if database.network.is_none() || !database.channels().iter().any(|name| name == channel)
            {
                continue;
            }
            let simulated: Vec<String> = database.simulated_nodes.iter().cloned().collect();
            let monitored: Vec<String> = database.monitored_nodes.iter().cloned().collect();
            database.set_selection(Some(channel), Some(&simulated), Some(&monitored));
        }
        self.send.clear_current_message();
        self.trace.rebuild(&self.buffer, &self.databases);
        self.project.mark_dirty();
        self.log
            .info(format!("切换 ARXML 通道: {old} -> {channel}"));
    }

    // ---------- 工程硬件清单 ----------

    fn hardware_snapshot(&self) -> Map<String, Value> {
        let Some(capabilities) = self.device.as_ref().map(|device| device.capabilities()) else {
            return Map::new();
        };
        let source = match capabilities.source {
            CapabilitySource::Device => "device",
            CapabilitySource::Legacy => "legacy",
            CapabilitySource::Unknown => "unknown",
        };
        let mut snapshot = Map::new();
        snapshot.insert("source".to_string(), Value::from(source));
        if let Some(info) = &capabilities.info {
            for (key, value) in [
                ("profile", &info.hw_profile),
                ("version", &info.hw_version),
                ("model", &info.model),
                ("serial", &info.serial),
                ("power_policy", &info.power_policy),
            ] {
                if !value.is_empty() {
                    snapshot.insert(key.to_string(), Value::from(value.clone()));
                }
            }
        }
        snapshot.insert(
            "endpoints".to_string(),
            Value::Array(
                capabilities
                    .available_channels()
                    .into_iter()
                    .map(Value::from)
                    .collect(),
            ),
        );
        snapshot
    }

    /// 工程里记的硬件清单和当前设备对不上时提醒，别让旧端点映射悄悄错位。
    fn validate_project_hardware(&mut self) {
        if self.project.hardware.is_empty() {
            return;
        }
        let Some(capabilities) = self.device.as_ref().map(|device| device.capabilities()) else {
            return;
        };
        let stored: BTreeSet<u64> = self
            .project
            .hardware
            .get("endpoints")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let current: BTreeSet<u64> = capabilities
            .available_channels()
            .into_iter()
            .map(u64::from)
            .collect();
        let missing: Vec<u64> = stored.difference(&current).copied().collect();
        if !missing.is_empty() {
            self.log.warn(format!(
                "工程绑定的端点 {missing:?} 在当前设备上不存在，相关发送/接收不会自动路由"
            ));
            self.status = format!("{}  ·  缺少端点 {missing:?}，请重新绑定", self.status);
            return;
        }
        let stored_profile = self
            .project
            .hardware
            .get("profile")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let current_profile = capabilities
            .info
            .as_ref()
            .map(|info| info.hw_profile.as_str())
            .unwrap_or_default();
        if !stored_profile.is_empty()
            && !current_profile.is_empty()
            && stored_profile != current_profile
        {
            self.log.warn(format!(
                "工程硬件 profile '{stored_profile}' 与当前设备 '{current_profile}' 不一致，未自动恢复旧端点映射"
            ));
            self.status = format!("{}  ·  硬件 profile 不一致", self.status);
        }
    }

    // ---------- 对话框 ----------

    fn about_rows(&self) -> Vec<(&'static str, String)> {
        let capabilities = self.device.as_ref().map(|device| device.capabilities());
        let (hardware, endpoints, profile) = match &capabilities {
            Some(capabilities) if capabilities.source == CapabilitySource::Device => {
                match &capabilities.info {
                    Some(info) => {
                        let labels: Vec<String> = capabilities
                            .present_endpoints()
                            .iter()
                            .map(|endpoint| {
                                if endpoint.label.is_empty() {
                                    format!("端点 {}", endpoint.endpoint_id)
                                } else {
                                    endpoint.label.clone()
                                }
                            })
                            .collect();
                        (
                            format!(
                                "{} / {}",
                                or_unknown(&info.model),
                                or_unknown(&info.hw_version)
                            ),
                            if labels.is_empty() {
                                "无".to_string()
                            } else {
                                labels.join("、")
                            },
                            or_dash(&info.hw_profile),
                        )
                    }
                    None => (
                        "设备清单不可用".to_string(),
                        "-".to_string(),
                        "-".to_string(),
                    ),
                }
            }
            Some(capabilities) if capabilities.source == CapabilitySource::Legacy => (
                "旧固件（未上报设备清单）".to_string(),
                "单路 CAN-FD 1（兼容模式）".to_string(),
                "legacy".to_string(),
            ),
            Some(_) => (
                "设备清单不可用".to_string(),
                "-".to_string(),
                "-".to_string(),
            ),
            None => (
                "未连接（连接后按设备上报显示）".to_string(),
                "-".to_string(),
                "-".to_string(),
            ),
        };
        let power = capabilities
            .as_ref()
            .map(|capabilities| capabilities.power_policy_text())
            .unwrap_or("-")
            .to_string();
        let firmware = self
            .device
            .as_ref()
            .and_then(|device| device.firmware_version())
            .unwrap_or_else(|| "未知".to_string());
        vec![
            ("硬件", hardware),
            ("端点", endpoints),
            ("硬件配置", profile),
            ("电源策略", power),
            ("上位机", meta::host_version_text().to_string()),
            ("固件", firmware),
            (
                "协议",
                format!("{} v{}", meta::PROTOCOL_NAME, meta::PROTOCOL_VERSION),
            ),
            ("作者", meta::AUTHOR.to_string()),
            ("邮箱", meta::AUTHOR_EMAIL.to_string()),
        ]
    }

    fn about_window(&mut self, ctx: &Context) {
        let rows = self.about_rows();
        egui::Window::new("关于")
            .open(&mut self.show_about)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(meta::DEVICE_NAME).strong());
                ui.label(meta::DESCRIPTION);
                ui.separator();
                egui::Grid::new("about_rows")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        for (key, value) in rows {
                            ui.label(RichText::new(key).weak());
                            ui.label(value);
                            ui.end_row();
                        }
                    });
            });
    }

    fn changelog_window(&mut self, ctx: &Context) {
        egui::Window::new("历史变更记录")
            .open(&mut self.show_changelog)
            .collapsible(false)
            .default_size([820.0, 560.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(480.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| render_markdown(ui, CHANGELOG));
            });
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let pressed =
            |key: egui::Key| ctx.input(|input| input.modifiers.ctrl && input.key_pressed(key));
        if pressed(egui::Key::S) {
            self.save_project(None);
        }
        if pressed(egui::Key::O) {
            self.open_project_dialog();
        }
        let tab_keys = [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
        ];
        for (tab, key) in Tab::ALL.into_iter().zip(tab_keys) {
            if pressed(key) {
                self.tab = tab;
            }
        }
    }

    // ---------- 信号改值 ----------

    fn start_baseline_reset(&mut self) {
        if self.baseline_reset.is_some() {
            return;
        }
        let Some(device) = self.device.take() else {
            self.log.error("未连接设备，无法恢复测试基线");
            return;
        };
        self.status = "正在恢复测试基线…".to_string();
        self.log.info("正在恢复测试基线…");
        let (sender, receiver) = std::sync::mpsc::channel();
        self.baseline_reset = Some(receiver);
        std::thread::spawn(move || {
            let ok = device.reset_to_baseline();
            let _ = sender.send((device, ok));
        });
    }

    /// Trace 页通道右键菜单的下发入口；命令结果只进日志，不打断界面。
    fn apply_channel_action(&mut self, action: trace::ChannelAction) {
        if let trace::ChannelAction::ResetBaseline = action {
            self.start_baseline_reset();
            return;
        }
        if let trace::ChannelAction::Configure(channel) = action {
            self.devdlg.open_canfd_on(channel);
            return;
        }
        let outcome = match self.device.as_ref() {
            Some(device) => match action {
                trace::ChannelAction::BusOn(channel) => {
                    Some((channel, "开启通道", device.bus_on(channel)))
                }
                trace::ChannelAction::BusOff(channel) => {
                    Some((channel, "关闭通道", device.bus_off(channel)))
                }
                trace::ChannelAction::Reset(channel) => {
                    Some((channel, "复位 CAN 通道", device.reset(channel)))
                }
                trace::ChannelAction::ResetBaseline => None,
                trace::ChannelAction::Configure(_) => None,
            },
            None => None,
        };
        let Some((channel, name, accepted)) = outcome else {
            self.log.error("未连接设备，通道操作未下发");
            return;
        };
        let label = bstp::channel_name(channel);
        if accepted {
            self.log.info(format!("{label} [{channel}] {name}已下发"));
        } else {
            self.log
                .error(format!("{label} [{channel}] {name}失败：设备未接受命令"));
        }
    }

    fn apply_signal_edit(&mut self, edit: signal::Edit) {
        let signal::Edit {
            message,
            signal,
            frame,
            text,
        } = edit;
        if let Err(reason) = self.signal_edit(&message, &signal, &frame, &text) {
            self.log.warn(format!("信号修改被拒绝：{reason}"));
        }
    }

    /// 绿色节点立即发一帧；黄色节点记 Override，下一条真实帧到来即失效。
    fn signal_edit(
        &mut self,
        info: &MessageInfo,
        signal: &SignalInfo,
        frame: &Frame,
        text: &str,
    ) -> Result<(), String> {
        if let Some(config) = self
            .databases
            .e2e_config_for_message(info)
            .or_else(|| self.send.manual_e2e().get(&info.name))
        {
            for group in &config.groups {
                for guard in [&group.crc_signal, &group.counter_signal]
                    .into_iter()
                    .flatten()
                {
                    if guard.name == signal.name {
                        return Err("CRC/counter 由 E2E 自动生成，不能手改".to_string());
                    }
                }
            }
        }
        let raw = text.trim();
        let choice = signal
            .choices
            .iter()
            .find(|(_, label)| label == raw)
            .map(|(number, _)| *number as f64);
        let Some(value) = choice.or_else(|| raw.parse::<f64>().ok()) else {
            return Err("值格式错误".to_string());
        };
        if let Some(minimum) = signal.minimum {
            if value < minimum {
                return Err(format!("低于最小值 {minimum}"));
            }
        }
        if let Some(maximum) = signal.maximum {
            if value > maximum {
                return Err(format!("高于最大值 {maximum}"));
            }
        }

        match self.message_edit_state(info) {
            EditState::Ignored => Err("节点为无色；请先设为绿色模拟或黄色监视".to_string()),
            EditState::Monitored => {
                self.overrides.set(info, &signal.name, value, frame);
                self.graph
                    .apply_override(info, &signal.name, value, frame.ts_us);
                self.log.info(format!(
                    "信号 Override {}.{} = {raw}（下一真实帧清除）",
                    info.name, signal.name
                ));
                Ok(())
            }
            EditState::Simulated => {
                let Some(device) = self.device.as_ref() else {
                    return Err("未连接设备".to_string());
                };
                let mut values: HashMap<String, f64> = self
                    .databases
                    .decode_message(info, &frame.data)
                    .map(|values| {
                        values
                            .iter()
                            .map(|(name, value)| (name.to_string(), value))
                            .collect()
                    })
                    .unwrap_or_default();
                values.insert(signal.name.clone(), value);
                let Some(mut data) = self.databases.encode_message(info, &values) else {
                    return Err("编码失败".to_string());
                };
                if let Some(index) = self.databases.database_index_for_message(info) {
                    if let Some(config) = self
                        .databases
                        .database_mut(index)
                        .and_then(|database| database.e2e_configs.get_mut(&info.name))
                    {
                        data = config.apply(&data);
                    }
                }
                let edited = Frame {
                    can_id: frame.can_id,
                    data,
                    chn: frame.chn,
                    ts_us: 0,
                    fd: frame.fd,
                    brs: frame.brs,
                    esi: false,
                    tx: true,
                    ide: frame.ide,
                    rtr: false,
                    err: false,
                };
                if !device.send_frame(&edited, false, Duration::from_secs(1)) {
                    return Err("发送失败".to_string());
                }
                self.log
                    .info(format!("信号注入 {}.{} = {raw}", info.name, signal.name));
                Ok(())
            }
        }
    }

    fn message_edit_state(&self, info: &MessageInfo) -> EditState {
        let Some(database) = self.databases.database_for_message(info) else {
            return EditState::Ignored;
        };
        let mut nodes: Vec<&str> = Vec::new();
        if database.network.is_some() {
            if info.direction == "tx" {
                nodes.extend(database.ecu());
            } else if !info.sender.is_empty() {
                nodes.push(&info.sender);
            }
        } else {
            nodes.extend(info.senders.iter().map(String::as_str));
        }
        if nodes
            .iter()
            .any(|node| database.simulated_nodes.contains(*node))
        {
            EditState::Simulated
        } else if nodes
            .iter()
            .any(|node| database.monitored_nodes.contains(*node))
        {
            EditState::Monitored
        } else {
            EditState::Ignored
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        ctx.request_repaint_after(self.refresh_interval());
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let title = format!("{} — {}", meta::DEVICE_NAME, self.project.display_name());
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        self.shortcuts(&ctx);
        let blocked = self.dbtree.channel_map_open() || self.msgbox.is_open();
        for event in self.db_loader.ui(&ctx, 0, blocked) {
            self.handle_db_event(event);
        }
        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui, &ctx));
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status_bar").show(ui, |ui| self.status_bar(ui));
        egui::Panel::bottom("log_dock").show(ui, |ui| self.log_dock(ui));
        if self.replay.is_active() {
            egui::Panel::bottom("replay").show(ui, |ui| self.replay.ui(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.central(ui));
        self.finish_pending_channel_map();

        if let Some(outcome) = self.filer.ui(&ctx) {
            self.handle_file_outcome(outcome);
        }
        self.replay.dialogs(&ctx);
        self.devdlg.ui(&ctx, self.device.as_ref());
        if let Some(answer) = self.msgbox.ui(&ctx) {
            if std::mem::take(&mut self.pending_raw_mode) && answer == msgbox::Answer::Yes {
                self.databases.clear();
                self.graph.retain_databases(&self.databases);
                self.overrides.clear();
                self.trace.rebuild(&self.buffer, &self.databases);
                self.project.mark_dirty();
                self.log.info("原始报文模式：已卸载全部数据库");
            }
        }

        if self.show_about {
            self.about_window(&ctx);
        }
        if self.show_changelog {
            self.changelog_window(&ctx);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.conn_mode = self.conn_mode.key().to_string();
        self.settings.target = self.target.clone();
        self.settings.udp_host = self.udp_host.clone();
        self.settings.udp_port = self.udp_port;
        self.settings.save();
        self.replay.stop();
        self.disconnect();
    }
}

/// 工程里的一条数据库记录，字段名与 Python 版 `_collect_project` 一致。
fn database_entry(database: &CanDatabase) -> Value {
    let mut item = Map::new();
    item.insert("path".to_string(), Value::from(database.path.clone()));
    item.insert("channel".to_string(), Value::from(database.chn));
    if database.network.is_some() {
        let mapping: Map<String, Value> = database
            .channel_map
            .iter()
            .map(|(channel, endpoint)| (channel.clone(), Value::from(*endpoint)))
            .collect();
        item.insert("channel_map".to_string(), Value::Object(mapping));
    }
    if let Some(dbc_dir) = &database.dbc_dir {
        item.insert(
            "dbc_dir".to_string(),
            Value::from(dbc_dir.to_string_lossy().to_string()),
        );
    }
    if !database.extra_buses.is_empty() {
        item.insert(
            "extra_buses".to_string(),
            Value::from(database.extra_buses.clone()),
        );
    }
    if !database.simulated_nodes.is_empty() {
        item.insert(
            "nodes".to_string(),
            Value::from(
                database
                    .simulated_nodes
                    .iter()
                    .cloned()
                    .collect::<Vec<String>>(),
            ),
        );
    }
    if !database.monitored_nodes.is_empty() {
        item.insert(
            "monitored_nodes".to_string(),
            Value::from(
                database
                    .monitored_nodes
                    .iter()
                    .cloned()
                    .collect::<Vec<String>>(),
            ),
        );
    }
    Value::Object(item)
}

fn entry_rich(ui: &Ui, entry: &Entry) -> RichText {
    // 与 Python 版 apply_theme 的取值一致：深浅主题各一套。
    let dark = ui.visuals().dark_mode;
    let (label, color) = match entry.level {
        Level::Debug => (
            "DEBUG",
            Some(if dark {
                egui::Color32::from_rgb(0x8a, 0xb4, 0xf8)
            } else {
                egui::Color32::from_rgb(0x2f, 0x5d, 0xa8)
            }),
        ),
        Level::Info => ("INFO", None),
        Level::Warn => (
            "WARNING",
            Some(if dark {
                egui::Color32::from_rgb(0xe3, 0x9b, 0x1c)
            } else {
                egui::Color32::from_rgb(0xb3, 0x6b, 0x00)
            }),
        ),
        Level::Error => (
            "ERROR",
            Some(if dark {
                egui::Color32::from_rgb(0xff, 0x6b, 0x6b)
            } else {
                egui::Color32::from_rgb(0xc0, 0x39, 0x2b)
            }),
        ),
    };
    let mut rich = RichText::new(format!("{} {label:<7} {}", entry.stamp, entry.text)).monospace();
    if let Some(color) = color {
        rich = rich.color(color);
    }
    rich
}

fn or_dash(text: &str) -> String {
    if text.is_empty() {
        "-".to_string()
    } else {
        text.to_string()
    }
}

fn or_unknown(text: &str) -> String {
    if text.is_empty() {
        "?".to_string()
    } else {
        text.to_string()
    }
}

fn frame_type_text(frame: &Frame) -> String {
    if frame.err {
        return "ERR".to_string();
    }
    if frame.rtr {
        return "RTR".to_string();
    }
    if !frame.fd {
        return "CAN".to_string();
    }
    let mut text = String::from("CAN-FD");
    if frame.brs {
        text.push_str("/BRS");
    }
    if frame.esi {
        text.push_str("/ESI");
    }
    text
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// 变更记录只用到标题、列表、代码块与行内强调，够用就不引 Markdown 依赖。
fn render_markdown(ui: &mut Ui, content: &str) {
    let md = Markdown::new(ui);
    let mut code: Vec<&str> = Vec::new();
    let mut in_code = false;

    for line in content.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            if !in_code {
                md.code_block(ui, &code);
                code.clear();
            }
            continue;
        }
        if in_code {
            code.push(line);
            continue;
        }
        let trimmed = line.trim_start();
        let level = (line.len() - trimmed.len()) / 2;
        if trimmed.is_empty() {
            ui.add_space(6.0);
        } else if let Some(text) = trimmed.strip_prefix("### ") {
            md.heading(ui, 2, text);
        } else if let Some(text) = trimmed.strip_prefix("## ") {
            md.heading(ui, 1, text);
        } else if let Some(text) = trimmed.strip_prefix("# ") {
            md.heading(ui, 0, text);
        } else if let Some(text) = trimmed.strip_prefix("- ") {
            md.bullet(ui, level, text);
        } else {
            md.paragraph(ui, trimmed);
        }
    }
    if in_code {
        md.code_block(ui, &code);
    }
}

/// 变更记录的排版参数：字体与配色统一在这里取，渲染只管块结构。
struct Markdown {
    body: FontId,
    bold: FontId,
    mono: FontId,
    text: egui::Color32,
    strong: egui::Color32,
    code_bg: egui::Color32,
    rule: egui::Color32,
}

impl Markdown {
    fn new(ui: &Ui) -> Self {
        let style = ui.style();
        let body_font = style.text_styles.get(&TextStyle::Body).cloned();
        let body_size = body_font.as_ref().map_or(12.0, |font| font.size);
        let body_family = body_font
            .map(|font| font.family)
            .unwrap_or(FontFamily::Proportional);
        let mono_size = style
            .text_styles
            .get(&TextStyle::Monospace)
            .map_or(body_size, |font| font.size);
        let visuals = ui.visuals();
        Self {
            body: FontId::new(body_size, body_family.clone()),
            bold: FontId::new(body_size, fonts::bold_family().unwrap_or(body_family)),
            mono: FontId::new(mono_size, FontFamily::Monospace),
            text: visuals.text_color(),
            strong: visuals.strong_text_color(),
            // 与 Python 版同一套代码块底色。
            code_bg: if visuals.dark_mode {
                egui::Color32::from_gray(43)
            } else {
                egui::Color32::from_gray(240)
            },
            rule: visuals.widgets.noninteractive.bg_stroke.color,
        }
    }

    fn plain(&self) -> TextFormat {
        TextFormat {
            font_id: self.body.clone(),
            color: self.text,
            ..TextFormat::default()
        }
    }

    /// 行内只认 `**粗体**` 与 `` `代码` ``，其余按正文排。
    fn inline(&self, job: &mut LayoutJob, text: &str) {
        let plain = self.plain();
        let mut rest = text;
        while !rest.is_empty() {
            let bold_at = rest.find("**");
            let code_at = rest.find('`');
            let next = match (bold_at, code_at) {
                (Some(a), Some(b)) => Some(if a <= b { (a, "**") } else { (b, "`") }),
                (Some(a), None) => Some((a, "**")),
                (None, Some(b)) => Some((b, "`")),
                (None, None) => None,
            };
            let Some((start, marker)) = next else {
                job.append(rest, 0.0, plain.clone());
                return;
            };
            let inner_start = start + marker.len();
            let Some(end) = rest[inner_start..].find(marker) else {
                job.append(rest, 0.0, plain.clone());
                return;
            };
            let end = inner_start + end;
            if start > 0 {
                job.append(&rest[..start], 0.0, plain.clone());
            }
            let format = if marker == "**" {
                TextFormat {
                    font_id: self.bold.clone(),
                    color: self.strong,
                    ..TextFormat::default()
                }
            } else {
                TextFormat {
                    font_id: self.mono.clone(),
                    color: self.text,
                    background: self.code_bg,
                    ..TextFormat::default()
                }
            };
            job.append(&rest[inner_start..end], 0.0, format);
            rest = &rest[end + marker.len()..];
        }
    }

    fn heading(&self, ui: &mut Ui, level: usize, text: &str) {
        let (scale, above, below) = match level {
            0 => (1.5, 2.0, 8.0),
            1 => (1.25, 12.0, 6.0),
            _ => (1.1, 8.0, 4.0),
        };
        ui.add_space(above);
        let mut job = LayoutJob::default();
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: FontId::new(self.body.size * scale, self.bold.family.clone()),
                color: self.strong,
                ..TextFormat::default()
            },
        );
        ui.add(Label::new(job).wrap());
        if level == 1 {
            // 版本标题下压一条细线，长列表里好定位。
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
            ui.painter()
                .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, self.rule));
        }
        ui.add_space(below);
    }

    fn bullet(&self, ui: &mut Ui, level: usize, text: &str) {
        let mut job = LayoutJob::default();
        self.inline(&mut job, text);
        ui.horizontal_top(|ui| {
            ui.add_space(14.0 * level as f32);
            let (rect, _) =
                ui.allocate_exact_size(vec2(10.0, self.body.size + 4.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 2.0, self.text);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width());
                ui.add(Label::new(job).wrap());
            });
        });
    }

    fn paragraph(&self, ui: &mut Ui, text: &str) {
        let mut job = LayoutJob::default();
        self.inline(&mut job, text);
        ui.add(Label::new(job).wrap());
    }

    fn code_block(&self, ui: &mut Ui, lines: &[&str]) {
        egui::Frame::new()
            .fill(self.code_bg)
            .corner_radius(egui::CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for line in lines {
                    ui.label(
                        RichText::new(*line)
                            .font(self.mono.clone())
                            .color(self.text),
                    );
                }
            });
    }
}

/// 千分位，便于读大计数。
pub fn group(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && (text.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 与 Python 版导出格式一致：utf-8-sig BOM，Excel 直接双击不乱码。
fn write_csv_file(
    databases: &DatabaseManager,
    frames: &[Frame],
    path: &Path,
) -> std::io::Result<usize> {
    let mut text = String::from("\u{feff}time_s,chn,dir,id,name,dlc,type,data\r\n");
    let start_us = frames.first().map(|frame| frame.ts_us).unwrap_or(0);
    for frame in frames {
        let name = databases
            .lookup(
                i64::from(frame.can_id),
                frame.ide,
                Some(u32::from(frame.chn)),
            )
            .map(|info| info.name.as_str())
            .unwrap_or("");
        let fields = [
            format!("{:.6}", frame.ts_us.saturating_sub(start_us) as f64 / 1e6),
            frame.chn.to_string(),
            frame.direction().to_string(),
            frame.id_text(),
            name.to_string(),
            frame.data.len().to_string(),
            frame_type_text(frame),
            frame.data_text(),
        ];
        let row: Vec<String> = fields.iter().map(|field| csv_field(field)).collect();
        text.push_str(&row.join(","));
        text.push_str("\r\n");
    }
    std::fs::write(path, text)?;
    Ok(frames.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_export_rebases_timestamps_to_first_frame() {
        let path = std::env::temp_dir().join(format!("busspy-csv-{}.csv", std::process::id()));
        let frames = vec![
            Frame {
                can_id: 0x123,
                ts_us: 1,
                ..Frame::default()
            },
            Frame {
                can_id: 0x124,
                chn: 1,
                ts_us: 1_501,
                ..Frame::default()
            },
        ];
        write_csv_file(&DatabaseManager::new(), &frames, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(rows.len(), 2);
        assert!(
            rows[0].starts_with("0.000000,"),
            "首帧应从 0 起：{}",
            rows[0]
        );
        assert!(
            rows[1].starts_with("0.001500,"),
            "第二帧应为 1500µs：{}",
            rows[1]
        );
        std::fs::remove_file(&path).unwrap();
    }
}
