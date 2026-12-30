//! 数据库加载流程：加载方式 → 选文件 →（可选）DBC 对齐 → 后台加载进度。
//!
//! 大文件解析放到后台线程里跑，界面只画一个进度条；解析完把库交回主程序，
//! 由主程序入库并按需弹通道映射对话框。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use busspy_core::database::CanDatabase;
use egui::{Align, Align2, Label, Layout, RichText, Spinner, TextEdit, Vec2, Window};

use super::filer::{FileFilter, FileMode, FileOutcome, FilePicker, FileRequest};
use super::theme::{self, SECONDARY};

/// 加载方式，与 Python 版 `DatabaseModeDialog` 的四个选项一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadMode {
    Arxml,
    Dbc,
    ArxmlDbc,
    Raw,
}

impl LoadMode {
    const ALL: [LoadMode; 4] = [
        LoadMode::Arxml,
        LoadMode::Dbc,
        LoadMode::ArxmlDbc,
        LoadMode::Raw,
    ];

    fn label(self) -> &'static str {
        match self {
            LoadMode::Arxml => "仅 ARXML",
            LoadMode::Dbc => "仅 DBC",
            LoadMode::ArxmlDbc => "ARXML + DBC 对齐",
            LoadMode::Raw => "不加载数据库",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            LoadMode::Arxml => "只解析 ARXML 里的帧和本 ECU 的端口，对端节点按帧名前缀推断。",
            LoadMode::Dbc => "只按 DBC（或 KCD / SYM）的发送方 / 接收方解析，不做 ARXML 对齐。",
            LoadMode::ArxmlDbc => {
                "用 DBC 目录覆盖 ARXML 的发送方 / 接收方，并补进 ARXML 里没有的报文。"
            }
            LoadMode::Raw => "原始报文模式：Trace 只显示原始帧，发送页手动填 ID / 数据。",
        }
    }

    /// 这次加载认哪些扩展名；与所选方式不符的文件直接跳过。
    fn wanted(self) -> &'static [&'static str] {
        match self {
            LoadMode::Dbc => &["dbc", "kcd", "sym"],
            _ => &["arxml"],
        }
    }

    /// 选文件请求；对应类型排最前，过滤器默认就落在它上面。
    fn request(self) -> FileRequest {
        let filters = match self {
            LoadMode::Dbc => vec![
                FileFilter::new(
                    "DBC / KCD / SYM (*.dbc;*.kcd;*.sym)",
                    &["dbc", "kcd", "sym"],
                ),
                FileFilter::new("ARXML (*.arxml)", &["arxml"]),
                FileFilter::all_files(),
            ],
            _ => vec![
                FileFilter::new("ARXML (*.arxml)", &["arxml"]),
                FileFilter::new("DBC (*.dbc)", &["dbc"]),
                FileFilter::all_files(),
            ],
        };
        FileRequest::new("加载 CAN 数据库", FileMode::OpenFiles).filters(filters)
    }
}

/// 要主程序接手的事。
pub enum DbEvent {
    /// 原始报文模式：卸载全部数据库（确认与清理由主程序做）。
    EnterRawMode,
    /// 一条数据库解析完成；主程序入库并按需弹通道映射。
    Loaded(Box<CanDatabase>),
    /// 解析失败，弹窗告知。
    Failed { path: String, error: String },
    /// 与所选方式不符的文件，只记一行日志。
    Skipped { path: String },
}

enum LoadMessage {
    Progress(String),
    Done(Box<CanDatabase>),
}

struct Job {
    path: PathBuf,
    receiver: Receiver<LoadMessage>,
    handle: Option<JoinHandle<()>>,
}

struct LoadSpec {
    path: PathBuf,
    chn: u32,
    dbc_dir: Option<PathBuf>,
    extra_buses: Vec<String>,
}

#[derive(Default)]
struct ModeDialog {
    open: bool,
    mode: Option<LoadMode>,
}

impl ModeDialog {
    fn new() -> Self {
        Self {
            open: true,
            mode: Some(LoadMode::Arxml),
        }
    }

    /// 返回 `Some(mode)` 表示用户点了确定。
    fn ui(&mut self, ctx: &egui::Context) -> Option<LoadMode> {
        let mut chosen = None;
        let mut cancel = false;
        let mut open = true;
        Window::new("数据库加载方式")
            .id(egui::Id::unique("db_mode_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                for mode in LoadMode::ALL {
                    ui.radio_value(&mut self.mode, Some(mode), mode.label());
                    ui.add(
                        Label::new(RichText::new(mode.hint()).weak())
                            .wrap()
                            .halign(Align::Min),
                    );
                    ui.add_space(4.0);
                }
                ui.add_space(6.0);
                let button_row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(
                    button_row,
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if ui.add(theme::primary_button("确定")).clicked() {
                            chosen = self.mode;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    },
                );
            });
        if cancel || !open {
            self.open = false;
        }
        chosen
    }
}

#[derive(Default)]
struct AlignDialog {
    open: bool,
    dbc_dir: String,
    extra_buses: String,
    /// 点了「浏览…」；目录由外层的选择器选回来再填进来。
    browse_requested: bool,
}

impl AlignDialog {
    fn new(dbc_dir: &str, extra_buses: &str) -> Self {
        Self {
            open: true,
            dbc_dir: dbc_dir.to_string(),
            extra_buses: extra_buses.to_string(),
            browse_requested: false,
        }
    }

    /// `None` = 还在等；`Some(None)` = 取消；`Some(Some(..))` = 跳过或确定。
    fn ui(&mut self, ctx: &egui::Context) -> Option<Option<(String, Vec<String>)>> {
        let mut answer = None;
        let mut open = true;
        Window::new("对齐 DBC（可选）")
            .id(egui::Id::unique("db_align_dialog"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new("DBC 目录").strong());
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.dbc_dir).desired_width(320.0));
                    if ui.add(theme::outline_button("浏览…", SECONDARY)).clicked() {
                        self.browse_requested = true;
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("附加总线（逗号分隔，ARXML 里没有的总线）").strong());
                ui.add(TextEdit::singleline(&mut self.extra_buses).desired_width(320.0));
                ui.add_space(4.0);
                ui.add(
                    Label::new(
                        RichText::new(
                            "ECU 的 ARXML extract 只带本 ECU 自己的端口，对端节点要靠 DBC \
                             才能确定（例如 NM 唤醒帧的真实发送方）。留空则只按 ARXML 解析。",
                        )
                        .weak(),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                let button_row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(
                    button_row,
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if ui.add(theme::primary_button("确定")).clicked() {
                            answer = Some(Some((self.dbc_dir.trim().to_string(), self.buses())));
                        }
                        if ui.button("跳过").clicked() {
                            answer = Some(Some((String::new(), Vec::new())));
                        }
                        if ui.button("取消").clicked() {
                            answer = Some(None);
                        }
                    },
                );
            });
        if !open && answer.is_none() {
            answer = Some(None);
        }
        if answer.is_some() {
            self.open = false;
        }
        answer
    }

    fn buses(&self) -> Vec<String> {
        self.extra_buses
            .replace('，', ",")
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// 加载流程的界面状态；主程序每帧调一次 `ui`，把事件接走。
pub struct DbLoader {
    mode_dialog: Option<ModeDialog>,
    align_dialog: Option<AlignDialog>,
    picker: FilePicker,
    /// 加载方式已选、正在等用户挑文件。
    pending_mode: Option<LoadMode>,
    /// 选择器这次是给「浏览…」选 DBC 目录用的。
    pending_browse: bool,
    mode: Option<LoadMode>,
    queue: VecDeque<PathBuf>,
    job: Option<Job>,
    progress: String,
    /// 上一次对齐的结果：同一次加载里的多个 ARXML 共用，不必每个文件都问一遍。
    align_choice: Option<Option<(String, Vec<String>)>>,
}

impl Default for DbLoader {
    fn default() -> Self {
        Self {
            mode_dialog: None,
            align_dialog: None,
            picker: FilePicker::new(),
            pending_mode: None,
            pending_browse: false,
            mode: None,
            queue: VecDeque::new(),
            job: None,
            progress: String::new(),
            align_choice: None,
        }
    }
}

impl DbLoader {
    pub fn new() -> Self {
        Self::default()
    }

    /// 菜单「加载 DBC/ARXML…」：先弹加载方式。
    pub fn open(&mut self) {
        self.mode_dialog = Some(ModeDialog::new());
    }

    /// 画对话框、推进后台加载；`blocked` 为真时先不启动下一个文件
    /// （通道映射对话框开着的时候别抢在用户前头把队列跑完）。
    pub fn ui(&mut self, ctx: &egui::Context, chn: u32, blocked: bool) -> Vec<DbEvent> {
        let mut events = Vec::new();
        if let Some(mut dialog) = self.mode_dialog.take() {
            match dialog.ui(ctx) {
                Some(LoadMode::Raw) => events.push(DbEvent::EnterRawMode),
                Some(mode) => self.pending_mode = Some(mode),
                None if dialog.open => self.mode_dialog = Some(dialog),
                None => {}
            }
        }
        if let Some(mut dialog) = self.align_dialog.take() {
            // 选择器是模态的，它开着的时候别在底下再画一层对话框。
            if self.picker.is_open() {
                self.align_dialog = Some(dialog);
            } else {
                match dialog.ui(ctx) {
                    Some(answer) => self.align_choice = Some(answer),
                    None => {
                        if std::mem::take(&mut dialog.browse_requested) {
                            self.pending_browse = true;
                            self.picker
                                .open(FileRequest::new("选择 DBC 目录", FileMode::PickFolder));
                        }
                        self.align_dialog = Some(dialog);
                    }
                }
            }
        }
        if let Some(mode) = self.pending_mode {
            if !self.picker.is_open() {
                self.picker.open(mode.request());
            }
        }
        if let Some(outcome) = self.picker.ui(ctx) {
            self.handle_picked(outcome, &mut events);
        }
        self.poll(ctx, &mut events);
        if self.job.is_none() && !blocked {
            self.advance(chn);
        }
        events
    }

    /// 选择器有了结果：给「浏览…」填目录，或把选中的文件按加载方式入队。
    fn handle_picked(&mut self, outcome: FileOutcome, events: &mut Vec<DbEvent>) {
        if std::mem::take(&mut self.pending_browse) {
            if let FileOutcome::Picked(paths) = outcome {
                if let (Some(dir), Some(dialog)) = (paths.first(), self.align_dialog.as_mut()) {
                    dialog.dbc_dir = dir.to_string_lossy().into_owned();
                }
            }
            return;
        }
        let Some(mode) = self.pending_mode.take() else {
            return;
        };
        let FileOutcome::Picked(paths) = outcome else {
            return;
        };
        self.align_choice = None;
        self.mode = Some(mode);
        let wanted = mode.wanted();
        for path in paths {
            let matches = path
                .extension()
                .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
                .is_some_and(|extension| wanted.contains(&extension.as_str()));
            if matches {
                self.queue.push_back(path);
            } else {
                events.push(DbEvent::Skipped {
                    path: path.display().to_string(),
                });
            }
        }
        if self.queue.is_empty() {
            self.mode = None;
        }
    }

    /// 队列里还有文件就启动下一个；ARXML + DBC 对齐要先问目录。
    fn advance(&mut self, chn: u32) {
        let Some(mode) = self.mode else {
            return;
        };
        let Some(path) = self.queue.front().cloned() else {
            self.mode = None;
            return;
        };
        if mode == LoadMode::ArxmlDbc && self.align_choice.is_none() {
            // 对话框已经在等用户回答，别每帧重开一个把选好的目录冲掉。
            if self.align_dialog.is_none() {
                self.align_dialog = Some(AlignDialog::new("", ""));
            }
            return;
        }
        let mut dbc_dir = None;
        let mut extra_buses = Vec::new();
        if mode == LoadMode::ArxmlDbc {
            match self.align_choice.clone().flatten() {
                // 取消：这条不加载，接着处理队列里的下一个。
                None => {
                    self.queue.pop_front();
                    self.align_choice = None;
                    return;
                }
                // 跳过或目录留空：只按 ARXML 解析。
                Some((dir, buses)) => {
                    if !dir.is_empty() {
                        dbc_dir = Some(PathBuf::from(dir));
                        extra_buses = buses;
                    }
                }
            }
        }
        self.queue.pop_front();
        self.start(LoadSpec {
            path,
            chn,
            dbc_dir,
            extra_buses,
        });
    }

    fn start(&mut self, spec: LoadSpec) {
        let (sender, receiver) = mpsc::channel();
        let done = sender.clone();
        let path = spec.path.clone();
        let handle = thread::spawn(move || {
            let mut database = CanDatabase::with_align(
                spec.path.to_string_lossy().to_string(),
                spec.chn,
                spec.dbc_dir,
                spec.extra_buses,
            );
            database.load(move |text| {
                let _ = sender.send(LoadMessage::Progress(text.to_string()));
            });
            let _ = done.send(LoadMessage::Done(Box::new(database)));
        });
        self.progress = "正在解析…".to_string();
        self.job = Some(Job {
            path,
            receiver,
            handle: Some(handle),
        });
    }

    fn poll(&mut self, ctx: &egui::Context, events: &mut Vec<DbEvent>) {
        let Some(job) = self.job.as_mut() else {
            return;
        };
        let mut finished = None;
        let mut disconnected = false;
        loop {
            match job.receiver.try_recv() {
                Ok(LoadMessage::Progress(text)) => {
                    if !text.is_empty() {
                        self.progress = text;
                    }
                }
                Ok(LoadMessage::Done(database)) => {
                    finished = Some(database);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        let path = job.path.clone();
        if disconnected {
            if let Some(handle) = self.job.take().and_then(|job| job.handle) {
                let _ = handle.join();
            }
            events.push(DbEvent::Failed {
                path: path.display().to_string(),
                error: "后台解析线程异常退出，请重新加载".to_string(),
            });
            return;
        }
        if let Some(database) = finished {
            if let Some(handle) = self.job.take().and_then(|job| job.handle) {
                let _ = handle.join();
            }
            match &database.load_error {
                Some(error) => events.push(DbEvent::Failed {
                    path: path.display().to_string(),
                    error: error.clone(),
                }),
                None => events.push(DbEvent::Loaded(database)),
            }
            return;
        }
        // 进度条是动画，得持续要帧。
        ctx.request_repaint_after(Duration::from_millis(50));
        Window::new("加载数据库")
            .id(egui::Id::unique("db_load_progress"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(Spinner::new());
                    ui.label(RichText::new(format!("正在加载 {}…", file_name(&path))));
                });
                ui.add_space(6.0);
                ui.add(
                    Label::new(RichText::new(self.progress.as_str()).weak())
                        .wrap()
                        .halign(Align::Min),
                );
            });
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_panic_reports_failure_and_clears_job() {
        let (sender, receiver) = mpsc::channel::<LoadMessage>();
        drop(sender);
        let mut loader = DbLoader::new();
        loader.job = Some(Job {
            path: PathBuf::from("capture.arxml"),
            receiver,
            handle: Some(thread::spawn(|| panic!("解析线程崩溃"))),
        });
        let mut events = Vec::new();
        loader.poll(&egui::Context::default(), &mut events);
        assert!(loader.job.is_none(), "线程退出后应清掉 job");
        assert!(
            matches!(events.as_slice(), [DbEvent::Failed { error, .. }] if error.contains("异常退出")),
            "应上报后台线程异常退出"
        );
    }
}
