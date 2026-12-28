//! 回放控制条：导入 ASC / BLF、文件通道到硬件端点的映射、播放控制。

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use busspy_core::bstp::{self, Frame};
use busspy_core::logfile::{read_log, LogFile, ReplayPlayer};
use egui::{Align, Layout, RichText, Ui};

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
    title: String,
    speed: usize,
    looped: bool,
    dragging: bool,
    pending_index: usize,
    dialog: Option<ChannelDialog>,
    message: Option<String>,
}

impl ReplayPanel {
    pub fn new(hooks: ReplayHooks) -> Self {
        Self {
            hooks,
            player: None,
            title: String::new(),
            speed: DEFAULT_SPEED,
            looped: false,
            dragging: false,
            pending_index: 0,
            dialog: None,
            message: None,
        }
    }

    /// 回放期间主代理要拦掉连接、发送等入口。
    pub fn is_active(&self) -> bool {
        self.player.is_some()
    }

    /// 导入 / 结束回放时留给主代理写日志的一行字。
    pub fn take_message(&mut self) -> Option<String> {
        self.message.take()
    }

    /// 弹文件对话框并读日志；确认通道映射后由 `dialogs` 真正开始回放。
    pub fn open_file(&mut self, endpoints: &[u32]) -> Result<(), String> {
        let mut dialog = rfd::FileDialog::new()
            .set_title("导入 ASC / BLF 回放")
            .add_filter("CAN 日志", &["asc", "blf"])
            .add_filter("ASC", &["asc"])
            .add_filter("BLF", &["blf"]);
        let directory = crate::paths::writable_dir().join("trace");
        if directory.is_dir() {
            dialog = dialog.set_directory(directory);
        }
        let Some(path) = dialog.pick_file() else {
            return Ok(());
        };
        let log = read_log(&path).map_err(|error| error.to_string())?;
        self.dialog = Some(ChannelDialog::new(log, endpoints));
        Ok(())
    }

    /// 通道映射对话框；没有待确认的日志时什么都不画。
    pub fn dialogs(&mut self, ctx: &egui::Context) {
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
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
    }

    /// 回放条本体；没有回放时不画任何东西。
    pub fn ui(&mut self, ui: &mut Ui) {
        let mut action = Action::None;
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
            ui.ctx()
                .request_repaint_after(Duration::from_millis(100));

            ui.horizontal(|ui| {
                ui.label(RichText::new(title.as_str()).color(INFO));
                if ui.add(theme::outline_button("跳到开头", SECONDARY)).clicked() {
                    action = Action::Seek(0);
                }
                if ui.add(theme::outline_button("单步后退", SECONDARY)).clicked() {
                    action = Action::Step(-1);
                }
                let label = if state.playing { "暂停" } else { "播放" };
                if ui.add(theme::primary_button(label)).clicked() {
                    action = Action::Toggle;
                }
                if ui.add(theme::outline_button("单步前进", SECONDARY)).clicked() {
                    action = Action::Step(1);
                }
                if ui.add(theme::outline_button("停止", DANGER)).clicked() {
                    action = Action::Stop;
                }
                ui.separator();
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
                }
                let before = *looped;
                ui.checkbox(&mut *looped, "循环");
                if *looped != before {
                    player.set_loop(*looped);
                }

                let mut position = if *dragging { *pending_index } else { state.index };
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
                    } else {
                        player.play();
                    }
                }
            }
            Action::Step(delta) => {
                if let Some(player) = self.player.as_ref() {
                    player.pause();
                    player.step(delta);
                }
            }
            Action::Seek(index) => {
                if let Some(player) = self.player.as_ref() {
                    player.seek(index);
                }
            }
            Action::Stop => self.stop(),
        }
    }

    fn start(&mut self, dialog: ChannelDialog) {
        let ChannelDialog { mut log, rows } = dialog;
        let mapping: HashMap<u32, u32> =
            rows.iter().map(|row| (row.number, row.endpoint)).collect();
        log.remap(&mapping);
        self.stop();

        let duration = log.duration_s();
        let total = log.frames.len();
        let path = log.path.clone();
        let title = format!("回放 {}", file_name(&path));

        if let Some(on_begin) = &self.hooks.on_begin {
            on_begin();
        }
        // 上一次采集的帧留在波形上会误导观察，回放从干净的缓冲开始。
        if let Some(on_reset) = &self.hooks.on_reset {
            on_reset();
        }

        let player = ReplayPlayer::new(
            log.frames,
            Arc::clone(&self.hooks.sink),
            self.hooks.on_reset.clone(),
            None,
        );
        player.set_speed(SPEEDS[self.speed].1);
        player.set_loop(self.looped);
        player.start();

        self.title = title;
        self.player = Some(player);
        self.dragging = false;
        self.pending_index = 0;
        self.message = Some(format!(
            "回放 {}：{total} 帧，时长 {duration:.3} s",
            path.display()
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
