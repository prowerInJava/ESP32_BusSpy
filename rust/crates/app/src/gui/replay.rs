//! 回放控制条：导入 ASC / BLF、文件通道到硬件端点的映射、播放控制。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use busspy_core::bstp::{self, Frame};
use busspy_core::logfile::{read_log, LogFile, ReplayPlayer};
use egui::{Align, Layout, RichText, Ui, Vec2};

use super::filer::{FileFilter, FileMode, FileOutcome, FilePicker, FileRequest};
use super::theme::{self, DANGER, INFO, SECONDARY};

/// 回放线程里调用，签名与设备监听一致。
pub type FrameSink = Arc<dyn Fn(&[Frame]) + Send + Sync>;
/// `on_reset` 可能在回放线程里被调用，实现里不能直接碰界面状态。
pub type ReplayCallback = Arc<dyn Fn() + Send + Sync>;

const SPEEDS: [(&str, f64); 6] = [
    ("0.25x", 0.25),
    ("0.5x", 0.5),
    ("1x", 1.0),
    ("2x", 2.0),
    ("4x", 4.0),
    ("最快", 0.0),
];

const DEFAULT_SPEED: usize = 2;
const INFO_WIDTH: f32 = 230.0;
const MIN_SLIDER_WIDTH: f32 = 120.0;

/// 主代理提供的回调。`sink` 与 `on_reset` 在回放线程里被调用，`on_begin` /
/// `on_end` 只在界面线程里被调用。
pub struct ReplayHooks {
    pub sink: FrameSink,
    pub on_reset: Option<ReplayCallback>,
    pub on_begin: Option<ReplayCallback>,
    pub on_end: Option<ReplayCallback>,
}

struct ChannelRow {
    number: u32,
    count: usize,
    options: Vec<u32>,
    endpoint: u32,
}

struct ChannelDialog {
    log: LogFile,
    rows: Vec<ChannelRow>,
}

struct PendingReplay {
    frames: Vec<Frame>,
    title: String,
    duration: f64,
    total: usize,
}

impl ChannelDialog {
    fn new(log: LogFile, endpoints: &[u32]) -> Self {
        let rows = log
            .channel_counts()
            .into_iter()
            .map(|(number, count)| {
                let fallback = number.saturating_sub(1);
                let mut options = endpoints.to_vec();
                if !options.contains(&fallback) {
                    options.push(fallback);
                }
                options.sort_unstable();
                options.dedup();
                ChannelRow {
                    number,
                    count,
                    options,
                    endpoint: fallback,
                }
            })
            .collect();
        Self { log, rows }
    }
}

enum Action {
    None,
    Toggle,
    Step(i64),
    Seek(usize),
    Stop,
}

pub struct ReplayPanel {
    hooks: ReplayHooks,
    player: Option<ReplayPlayer>,
    pending_start: Option<PendingReplay>,
    title: String,
    speed: usize,
    looped: bool,
    dragging: bool,
    pending_index: usize,
    picker: FilePicker,
    endpoints: Vec<u32>,
    dialog: Option<ChannelDialog>,
    message: Option<String>,
    error: Option<String>,
    debug: bool,
    debug_messages: Vec<String>,
}

impl ReplayPanel {
    pub fn new(hooks: ReplayHooks) -> Self {
        Self {
            hooks,
            player: None,
            pending_start: None,
            title: String::new(),
            speed: DEFAULT_SPEED,
            looped: false,
            dragging: false,
            pending_index: 0,
            picker: FilePicker::new(),
            endpoints: Vec::new(),
            dialog: None,
            message: None,
            error: None,
            debug: false,
            debug_messages: Vec::new(),
        }
    }

    pub fn set_debug(&mut self, enabled: bool) {
        self.debug = enabled;
        if !enabled {
            self.debug_messages.clear();
        }
    }

    pub fn take_debug(&mut self) -> Vec<String> {
        std::mem::take(&mut self.debug_messages)
    }

    fn debug(&mut self, message: impl Into<String>) {
        if self.debug {
            self.debug_messages.push(message.into());
        }
    }

    /// 回放期间主代理要拦掉连接、发送等入口。
    pub fn is_active(&self) -> bool {
        self.player.is_some() || self.pending_start.is_some()
    }

    /// 导入 / 结束回放时留给主代理写日志的一行字。
    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    /// 导入失败留给主代理写日志的一行字。
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }

    /// 弹应用内文件选择器；选完在 `dialogs` 里读日志并确认通道映射。
    pub fn request_open(&mut self, endpoints: &[u32]) {
        self.endpoints = endpoints.to_vec();
        let directory = crate::paths::writable_dir().join("trace");
        self.picker.open(
            FileRequest::new("导入 ASC / BLF 回放", FileMode::OpenFile)
                .filters(vec![
                    FileFilter::new("CAN 日志 (*.asc;*.blf)", &["asc", "blf"]),
                    FileFilter::new("ASC (*.asc)", &["asc"]),
                    FileFilter::new("BLF (*.blf)", &["blf"]),
                    FileFilter::all_files(),
                ])
                .start_dir(directory.is_dir().then_some(directory)),
        );
    }

    /// 通道映射对话框；没有待确认的日志时什么都不画。
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(FileOutcome::Picked(paths)) = self.picker.ui(ctx) {
            if let Some(path) = paths.first() {
                match read_log(path) {
                    Ok(log) => {
                        let frames = log.frames.len();
                        let duration = log.duration_s();
                        let channels = log
                            .channel_counts()
                            .iter()
                            .map(|(number, count)| format!("{number}:{count}"))
                            .collect::<Vec<_>>()
                            .join(",");
                        self.debug(format!(
                            "读取回放文件 {}：{} 帧，{:.3} s，通道 {}",
                            path.display(),
                            frames,
                            duration,
                            channels
                        ));
                        self.dialog = Some(ChannelDialog::new(log, &self.endpoints));
                    }
                    Err(error) => self.error = Some(format!("导入回放文件失败：{error}")),
                }
            }
        }
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut confirmed = false;
        let mut cancelled = false;
        let response = egui::Modal::new(egui::Id::unique("replay_channel_map")).show(ctx, |ui| {
            ui.label(
                RichText::new("端点决定用哪个数据库通道解码；默认按「通道号 - 1」对应。").weak(),
            );
            ui.add_space(8.0);
            egui::Grid::new("replay_channel_rows")
                .num_columns(3)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for row in &mut dialog.rows {
                        ui.label(format!(
                            "通道 {}（{} 帧）",
                            row.number,
                            super::group(row.count as u64)
                        ));
                        egui::ComboBox::from_id_salt(("replay_channel", row.number))
                            .selected_text(row.endpoint.to_string())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for endpoint in &row.options {
                                    ui.selectable_value(
                                        &mut row.endpoint,
                                        *endpoint,
                                        format!("{endpoint} · {}", endpoint_name(*endpoint)),
                                    );
                                }
                            });
                        ui.label(RichText::new(endpoint_name(row.endpoint)).weak());
                        ui.end_row();
                    }
                });
            ui.add_space(12.0);
            let button_row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(button_row, Layout::right_to_left(Align::Center), |ui| {
                if ui.add(theme::outline_button("取消", SECONDARY)).clicked() {
                    cancelled = true;
                }
                if ui.add(theme::primary_button("开始回放")).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() {
            cancelled = true;
        }
        if confirmed {
            self.start(dialog);
        } else if !cancelled {
            self.dialog = Some(dialog);
        }
    }

    pub fn stop(&mut self) {
        let was_active = self.player.is_some() || self.pending_start.is_some();
        self.pending_start = None;
        if let Some(player) = self.player.take() {
            player.stop();
            if let Some(on_end) = &self.hooks.on_end {
                on_end();
            }
            // 回放帧留在波形上会误导观察，停完再清一次。
            if let Some(on_reset) = &self.hooks.on_reset {
                on_reset();
            }
            self.message = Some("回放结束".to_string());
        }
        self.title.clear();
        self.dragging = false;
        self.pending_index = 0;
        if was_active {
            self.debug("停止回放并清空回放轨迹");
        }
    }

    /// 回放条本体；没有回放时不画任何东西。
    pub fn ui(&mut self, ui: &mut Ui) {
        let mut action = Action::None;
        let mut debug_events = Vec::new();
        {
            let ReplayPanel {
                player,
                speed,
                looped,
                dragging,
                pending_index,
                title,
                ..
            } = self;
            let Some(player) = player.as_ref() else {
                return;
            };
            let state = player.state();
            let total = player.total();
            ui.ctx().request_repaint_after(Duration::from_millis(100));

            ui.horizontal(|ui| {
                ui.label(RichText::new(title.as_str()).color(INFO));
                if ui
                    .add(theme::outline_button("跳到开头", SECONDARY))
                    .clicked()
                {
                    action = Action::Seek(0);
                }
                if ui
                    .add(theme::outline_button("单步后退", SECONDARY))
                    .clicked()
                {
                    action = Action::Step(-1);
                }
                let label = if state.playing { "暂停" } else { "播放" };
                if ui.add(theme::primary_button(label)).clicked() {
                    action = Action::Toggle;
                }
                if ui
                    .add(theme::outline_button("单步前进", SECONDARY))
                    .clicked()
                {
                    action = Action::Step(1);
                }
                if ui.add(theme::outline_button("停止", DANGER)).clicked() {
                    action = Action::Stop;
                }
                ui.add_space(8.0);
                ui.label("倍速");
                let before = *speed;
                egui::ComboBox::from_id_salt("replay_speed")
                    .selected_text(SPEEDS[*speed].0)
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for (index, (text, _)) in SPEEDS.iter().enumerate() {
                            ui.selectable_value(&mut *speed, index, *text);
                        }
                    });
                if *speed != before {
                    player.set_speed(SPEEDS[*speed].1);
                    if self.debug {
                        debug_events.push(format!("回放倍速改为 {}", SPEEDS[*speed].0));
                    }
                }
                let before = *looped;
                ui.checkbox(&mut *looped, "循环");
                if *looped != before {
                    player.set_loop(*looped);
                    if self.debug {
                        debug_events.push(format!("回放循环={looped}"));
                    }
                }

                let mut position = if *dragging {
                    *pending_index
                } else {
                    state.index
                };
                let width = (ui.available_width() - INFO_WIDTH).max(MIN_SLIDER_WIDTH);
                ui.spacing_mut().slider_width = width;
                let response =
                    ui.add(egui::Slider::new(&mut position, 0..=total.max(1)).show_value(false));
                if response.changed() {
                    *dragging = true;
                    *pending_index = position.min(total);
                }
                // 拖动期间只记位置，松开（或键盘改值）才真跳。
                if *dragging && !ui.input(|input| input.pointer.any_down()) {
                    *dragging = false;
                    action = Action::Seek(*pending_index);
                }
                ui.label(
                    RichText::new(format!(
                        "{:.3} / {:.3} s · 帧 {}/{}",
                        state.time_s,
                        state.duration_s,
                        super::group(state.index as u64),
                        super::group(total as u64)
                    ))
                    .weak(),
                );
            });
        }

        match action {
            Action::None => {}
            Action::Toggle => {
                if let Some(player) = self.player.as_ref() {
                    if player.state().playing {
                        player.pause();
                        self.debug("回放暂停");
                    } else {
                        player.play();
                        self.debug("回放继续");
                    }
                }
            }
            Action::Step(delta) => {
                if let Some(player) = self.player.as_ref() {
                    player.pause();
                    player.step(delta);
                    self.debug(format!(
                        "回放单步 {delta:+}，当前位置 {}",
                        player.state().index
                    ));
                }
            }
            Action::Seek(index) => {
                if let Some(player) = self.player.as_ref() {
                    player.seek(index);
                    self.debug(format!("回放跳转到帧 {index}"));
                }
            }
            Action::Stop => self.stop(),
        }
        self.debug_messages.extend(debug_events);
    }

    fn start(&mut self, dialog: ChannelDialog) {
        let ChannelDialog { mut log, rows } = dialog;
        let mapping: HashMap<u32, u32> =
            rows.iter().map(|row| (row.number, row.endpoint)).collect();
        if self.debug {
            let mut mapping = mapping
                .iter()
                .map(|(channel, endpoint)| format!("{channel}->{endpoint}"))
                .collect::<Vec<_>>();
            mapping.sort();
            self.debug(format!("回放通道映射 {}", mapping.join(", ")));
        }
        log.remap(&mapping);
        self.stop();

        let duration = log.duration_s();
        let total = log.frames.len();
        let path = log.path.clone();
        let title = format!("回放 {}", file_name(&path));
        if let Some(on_reset) = &self.hooks.on_reset {
            on_reset();
        }
        self.pending_start = Some(PendingReplay {
            frames: log.frames,
            title,
            duration,
            total,
        });
    }

    pub fn begin_pending(&mut self) {
        let Some(pending) = self.pending_start.take() else {
            return;
        };
        if let Some(on_begin) = &self.hooks.on_begin {
            on_begin();
        }
        let player = ReplayPlayer::new(
            pending.frames,
            Arc::clone(&self.hooks.sink),
            self.hooks.on_reset.clone(),
            None,
        );
        player.set_speed(SPEEDS[self.speed].1);
        player.set_loop(self.looped);
        player.start();
        self.debug(format!(
            "回放线程启动：{} 帧，倍速 {}，循环 {}",
            pending.total, SPEEDS[self.speed].0, self.looped
        ));

        self.title = pending.title;
        self.player = Some(player);
        self.dragging = false;
        self.pending_index = 0;
        self.message = Some(format!(
            "回放 {}：{} 帧，时长 {:.3} s",
            self.title, pending.total, pending.duration
        ));
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn endpoint_name(endpoint: u32) -> String {
    let Ok(chn) = u8::try_from(endpoint) else {
        return format!("端点 {endpoint}");
    };
    let name = bstp::channel_name(chn);
    // channel_name 对没登记的端点只回一句「未知通道」，这里换成端点号。
    if name == "未知通道" {
        format!("端点 {endpoint}")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    #[test]
    fn replay_waits_for_clear_before_dispatching() {
        let (sender, receiver) = mpsc::channel();
        let sink: FrameSink = Arc::new(move |frames: &[Frame]| {
            let _ = sender.send(frames.len());
        });
        let resets = Arc::new(AtomicUsize::new(0));
        let reset_counter = Arc::clone(&resets);
        let mut panel = ReplayPanel::new(ReplayHooks {
            sink,
            on_reset: Some(Arc::new(move || {
                reset_counter.fetch_add(1, Ordering::SeqCst);
            })),
            on_begin: None,
            on_end: None,
        });
        let log = LogFile {
            path: Path::new("capture.blf").to_path_buf(),
            frames: vec![
                Frame {
                    can_id: 0x123,
                    chn: 0,
                    ts_us: 1_000,
                    ..Frame::default()
                },
                Frame {
                    can_id: 0x123,
                    chn: 0,
                    ts_us: 11_000,
                    ..Frame::default()
                },
            ],
            channels: vec![1, 1],
        };

        panel.start(ChannelDialog {
            log,
            rows: Vec::new(),
        });
        assert_eq!(resets.load(Ordering::SeqCst), 1);
        assert!(receiver.try_recv().is_err());

        panel.begin_pending();
        assert_eq!(receiver.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
        panel.stop();
    }
}
