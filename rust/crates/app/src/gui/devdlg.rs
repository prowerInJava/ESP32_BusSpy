//! 设备菜单三个对话框：CAN-FD / TDC 配置、Wi-Fi 设置、进入下载模式（行为以 Python 版为准）。

use std::time::{Duration, Instant};

use busspy_core::bstp::{chn, ctrl_mode, ctrl_type, tdc_mode, CanFdConfig, ConfigAck};
use busspy_core::device::{Device, TdcCalibration};
use egui::{
    Align, Align2, Button, Checkbox, Color32, ComboBox, Context, DragValue, Grid, Label, Layout,
    RichText, ScrollArea, Slider, TextEdit, Ui, Vec2, Window,
};

use super::theme::{self, DANGER, INFO, SECONDARY, SUCCESS, WARNING};

const ARB_PRESETS: [&str; 4] = ["125", "250", "500", "1000"];
const DATA_PRESETS: [&str; 5] = ["500", "1000", "2000", "5000", "8000"];
const DEFAULT_NBCFG: &str = "0x003E0F0E";
const DEFAULT_DBCFG: &str = "0x000E0404";
const BODY_MAX_HEIGHT: f32 = 520.0;

const APPLY_TIMEOUT: Duration = Duration::from_secs(3);
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const CALIBRATE_TIMEOUT: Duration = Duration::from_secs(60);
const WIFI_REFRESH_FIRST: Duration = Duration::from_millis(200);
const WIFI_REFRESH_INTERVAL: Duration = Duration::from_millis(400);
const WIFI_REFRESH_ROUNDS: u8 = 5;
const DOWNLOAD_SETTLE: Duration = Duration::from_secs(1);

/// 对话框里已经做完、需要主程序接手的事（记日志 / 断开连接）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEvent {
    WifiApplied { enabled: bool, power_dbm: u8 },
    DownloadModeRequested,
    DownloadModeEntered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Level {
    #[default]
    Info,
    Warning,
    Danger,
    Success,
}

impl Level {
    fn color(self) -> Color32 {
        match self {
            Level::Info => INFO,
            Level::Warning => WARNING,
            Level::Danger => DANGER,
            Level::Success => SUCCESS,
        }
    }
}

#[derive(Default)]
struct Status {
    text: String,
    level: Level,
}

impl Status {
    fn set(&mut self, text: impl Into<String>, level: Level) {
        self.text = text.into();
        self.level = level;
    }

    fn show(&self, ui: &mut Ui) {
        if self.text.is_empty() {
            return;
        }
        ui.add(Label::new(RichText::new(self.text.as_str()).color(self.level.color())).wrap());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ModalKind {
    #[default]
    Alert,
    WifiEnable,
    DownloadMode,
}

/// 主题化弹窗：对应 Python 版 ttkbootstrap 的 Messagebox。
#[derive(Default)]
struct Modal {
    open: bool,
    title: String,
    message: String,
    level: Level,
    kind: ModalKind,
    confirm: bool,
}

impl Modal {
    fn alert(&mut self, title: &str, message: &str, level: Level) {
        self.title = title.to_string();
        self.message = message.to_string();
        self.level = level;
        self.kind = ModalKind::Alert;
        self.confirm = false;
        self.open = true;
    }

    fn confirm(&mut self, kind: ModalKind, title: &str, message: &str) {
        self.alert(title, message, Level::Warning);
        self.kind = kind;
        self.confirm = true;
    }

    fn is_open(&self) -> bool {
        self.open
    }

    /// 关闭按钮等同「否」，确认类弹窗因此不会误触发。
    fn show(&mut self, ctx: &Context) -> Option<bool> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut answer = None;
        Window::new(self.title.as_str())
            .id(egui::Id::unique("devdlg_modal"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.add(
                    Label::new(RichText::new(self.message.as_str()).color(self.level.color()))
                        .wrap(),
                );
                ui.add_space(10.0);
                let button_row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(button_row, Layout::right_to_left(Align::Center), |ui| {
                    if self.confirm {
                        if ui.add(filled_button("是", self.level.color())).clicked() {
                            answer = Some(true);
                        }
                        if ui.add(theme::outline_button("否", SECONDARY)).clicked() {
                            answer = Some(false);
                        }
                    } else if ui.add(filled_button("确定", self.level.color())).clicked() {
                        answer = Some(true);
                    }
                });
            });
        if !open {
            answer = Some(false);
        }
        if answer.is_some() {
            self.open = false;
        }
        answer
    }
}

fn filled_button(label: &str, color: Color32) -> Button<'_> {
    Button::new(RichText::new(label).color(Color32::WHITE)).fill(color)
}

fn pick_name(names: &[&str], value: u8) -> String {
    names
        .get(value as usize)
        .map(|name| (*name).to_string())
        .unwrap_or_else(|| format!("?{value}"))
}

fn in_range(names: &[&str], value: u8, fallback: u8) -> u8 {
    if (value as usize) < names.len() {
        value
    } else {
        fallback
    }
}

/// Python 版 `int(text, 0)` 的子集：只收 0x 十六进制与十进制，范围 0..=0xFFFFFFFF。
fn parse_register(text: &str) -> Option<u32> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse::<u32>().ok(),
    }
}

/// 波特率文本解析失败时按 Python 版整体回落默认值。
fn parse_kbps(arb: &str, data: &str) -> (u32, u32) {
    match (arb.trim().parse::<u32>(), data.trim().parse::<u32>()) {
        (Ok(arb), Ok(data)) => (arb, data),
        _ => (500, 2000),
    }
}

fn kbps_field(ui: &mut Ui, salt: &str, value: &mut String, presets: &[&str]) {
    ui.add(TextEdit::singleline(value).desired_width(90.0));
    ComboBox::from_id_salt(salt)
        .selected_text("预设")
        .width(76.0)
        .show_ui(ui, |ui| {
            for preset in presets {
                if ui.selectable_label(value == *preset, *preset).clicked() {
                    *value = (*preset).to_string();
                }
            }
        });
}

enum FormError {
    NotOperable,
    RawRegisters,
}

enum CanFdAction {
    Apply,
    Read,
    Calibrate,
}

#[derive(Default)]
struct CanFdDialog {
    pending: bool,
    pending_channel: Option<u8>,
    open: bool,
    device_key: Option<String>,
    synced_channel: Option<u8>,
    channels: Vec<u8>,
    channel: Option<u8>,
    arb: String,
    data: String,
    sample: u8,
    ctrl_type: u8,
    ctrl_mode: u8,
    tdc_mode: u8,
    tdc_offset: i8,
    echo: bool,
    stats: bool,
    raw: bool,
    nbcfg: String,
    dbcfg: String,
    status: Status,
    calibrating: bool,
    calibration: Option<(TdcCalibration, CanFdConfig, Instant)>,
}

impl CanFdDialog {
    fn close(&mut self) {
        self.open = false;
        self.device_key = None;
        self.synced_channel = None;
        self.calibrating = false;
        self.calibration = None;
    }

    fn reset_form(&mut self) {
        let defaults = CanFdConfig::default();
        self.arb = defaults.arb_kbps.to_string();
        self.data = defaults.data_kbps.to_string();
        self.sample = defaults.sample_point;
        self.ctrl_type = defaults.ctrl_type;
        self.ctrl_mode = defaults.ctrl_mode;
        self.tdc_mode = defaults.tdc_mode;
        self.tdc_offset = defaults.tdc_offset;
        self.echo = defaults.opt_flags & 0x01 != 0;
        self.stats = defaults.opt_flags & 0x02 != 0;
        self.raw = false;
        self.nbcfg = DEFAULT_NBCFG.to_string();
        self.dbcfg = DEFAULT_DBCFG.to_string();
        self.status = Status::default();
    }

    fn channel_label(&self, device: &Device) -> String {
        match self.channel {
            Some(channel) => format!("{} [{channel}]", device.capabilities().label(channel)),
            None => "无可用 CAN 通道".to_string(),
        }
    }

    fn can_operate(&self, device: &Device) -> bool {
        !self.calibrating
            && self
                .channel
                .map(|channel| device.capabilities().can_configure(channel))
                .unwrap_or(false)
    }

    fn build(&self) -> Result<CanFdConfig, FormError> {
        let Some(channel) = self.channel else {
            return Err(FormError::NotOperable);
        };
        let (arb_nbcfg, data_nbcfg) = if self.raw {
            match (parse_register(&self.nbcfg), parse_register(&self.dbcfg)) {
                (Some(arb), Some(data)) => (arb, data),
                _ => return Err(FormError::RawRegisters),
            }
        } else {
            (0, 0)
        };
        let (arb_kbps, data_kbps) = parse_kbps(&self.arb, &self.data);
        Ok(CanFdConfig {
            channel,
            tdc_mode: self.tdc_mode,
            tdc_offset: self.tdc_offset,
            sample_point: self.sample,
            arb_kbps,
            data_kbps,
            flags: 0,
            ctrl_type: self.ctrl_type,
            ctrl_mode: self.ctrl_mode,
            timing_mode: u8::from(self.raw),
            opt_flags: u8::from(self.echo) | (u8::from(self.stats) << 1),
            arb_nbcfg,
            data_nbcfg,
        })
    }

    fn config(&self, device: &Device) -> Result<CanFdConfig, FormError> {
        if !self.can_operate(device) {
            return Err(FormError::NotOperable);
        }
        self.build()
    }

    fn reject(&self, error: FormError, modal: &mut Modal) -> bool {
        if let FormError::RawRegisters = error {
            modal.alert(
                "参数错误",
                "原始寄存器必须是 0..0xFFFFFFFF 的整数",
                Level::Warning,
            );
            return true;
        }
        false
    }

    /// 通道或设备变了才重置表单并自动读回，跟随的是当前端点而不是别的端口的旧值。
    fn sync(&mut self, device: &Device) {
        let capabilities = device.capabilities();
        self.channels = capabilities
            .available_channels()
            .into_iter()
            .filter(|channel| capabilities.is_can(*channel))
            .collect();
        if self
            .channel
            .map(|channel| !self.channels.contains(&channel))
            .unwrap_or(true)
        {
            self.channel = self.channels.first().copied();
        }
        let key = device.description();
        if self.device_key.as_deref() == Some(key.as_str()) && self.synced_channel == self.channel {
            return;
        }
        self.device_key = Some(key);
        self.synced_channel = self.channel;
        self.reset_form();
        if self.calibrating {
            self.status.set(
                "原通道仍在校准；当前通道显示默认参数，校准结束后请读回。",
                Level::Warning,
            );
        } else if self.channel.is_some() {
            self.read(device);
        } else {
            self.status.set("无可用 CAN 通道", Level::Warning);
        }
    }

    fn apply(&mut self, device: &Device, modal: &mut Modal) {
        let config = match self.config(device) {
            Ok(config) => config,
            Err(error) => {
                self.reject(error, modal);
                return;
            }
        };
        match device.set_canfd_config(&config, APPLY_TIMEOUT) {
            None => self.status.set("下发超时：设备未响应 CFG_ACK", Level::Danger),
            Some(ack) if ack.channel != config.channel => self
                .status
                .set("忽略其他通道的 CFG_ACK，请重新读回确认。", Level::Warning),
            Some(ack) if !ack.ok() => self.status.set(
                format!(
                    "设备拒绝配置 status={}；检查波特率/采样点组合",
                    ack.status
                ),
                Level::Danger,
            ),
            Some(ack) => self.show_ack(&ack),
        }
    }

    fn show_ack(&mut self, ack: &ConfigAck) {
        self.tdc_offset = ack.tdc_offset;
        self.arb = ack.arb_kbps.to_string();
        self.data = ack.data_kbps.to_string();
        self.sample = ack.sample_point;
        self.ctrl_type = in_range(&ctrl_type::NAMES, ack.ctrl_type, ctrl_type::ISO_FD);
        self.ctrl_mode = in_range(&ctrl_mode::NAMES, ack.ctrl_mode, ctrl_mode::NORMAL);
        self.tdc_mode = in_range(&tdc_mode::NAMES, ack.tdc_mode, tdc_mode::OFF);
        self.echo = ack.opt_flags & 0x01 != 0;
        self.stats = ack.opt_flags & 0x02 != 0;
        self.status.set(
            format!(
                "已应用：{}k/{}k，SP={}%，{} / {}，TDC={}，TDCO={}，过滤器 {} 个",
                ack.arb_kbps,
                ack.data_kbps,
                ack.sample_point,
                pick_name(&ctrl_type::NAMES, ack.ctrl_type),
                pick_name(&ctrl_mode::NAMES, ack.ctrl_mode),
                pick_name(&tdc_mode::NAMES, ack.tdc_mode),
                ack.tdc_offset,
                ack.filter_count
            ),
            Level::Success,
        );
    }

    fn read(&mut self, device: &Device) {
        let Some(channel) = self.channel else {
            return;
        };
        match device.get_config(channel, READ_TIMEOUT) {
            None => self.status.set(
                "读回超时：当前编辑参数未与设备确认；设备不支持 CFG_GET 或链路丢失。",
                Level::Danger,
            ),
            Some(info) if info.channel != channel => self
                .status
                .set("忽略其他通道的配置，请重新读回确认。", Level::Warning),
            Some(info) => {
                self.arb = info.arb_kbps.to_string();
                self.data = info.data_kbps.to_string();
                self.sample = info.sample_point;
                self.ctrl_type = in_range(&ctrl_type::NAMES, info.ctrl_type, ctrl_type::ISO_FD);
                self.ctrl_mode = in_range(&ctrl_mode::NAMES, info.ctrl_mode, ctrl_mode::NORMAL);
                self.tdc_mode = in_range(&tdc_mode::NAMES, info.tdc_mode, tdc_mode::OFF);
                self.tdc_offset = info.tdc_offset;
                self.echo = info.opt_flags & 0x01 != 0;
                self.stats = info.opt_flags & 0x02 != 0;
                self.raw = info.timing_mode != 0;
                self.nbcfg = format!("0x{:08X}", info.arb_nbcfg);
                self.dbcfg = format!("0x{:08X}", info.data_nbcfg);
                self.status.set(
                    format!(
                        "已读回：{} / {}，TDC={}，过滤器 {} 个，能力 0x{:04X}",
                        pick_name(&ctrl_type::NAMES, info.ctrl_type),
                        pick_name(&ctrl_mode::NAMES, info.ctrl_mode),
                        pick_name(&tdc_mode::NAMES, info.tdc_mode),
                        info.filter_count,
                        info.capabilities
                    ),
                    Level::Info,
                );
            }
        }
    }

    fn calibrate(&mut self, device: &Device, modal: &mut Modal) {
        let config = match self.config(device) {
            Ok(config) => config,
            Err(error) => {
                self.reject(error, modal);
                return;
            }
        };
        let label = self.channel_label(device);
        match device.start_calibrate_tdc(&config, CALIBRATE_TIMEOUT) {
            Some(handle) => {
                self.calibration = Some((handle, config, Instant::now() + CALIBRATE_TIMEOUT));
                self.calibrating = true;
                self.status.set(
                    format!("{label} 正在扫 TDCO，需要对端 ACK，约几秒…"),
                    Level::Warning,
                );
            }
            None => {
                self.calibrating = false;
                self.status
                    .set("校准请求没发出去：通道不可用或写串口失败", Level::Danger);
            }
        }
    }

    /// 每帧轮询在途校准，界面不会被最长 60 秒的等待卡住。
    fn poll_calibration(&mut self) {
        let Some((handle, config, deadline)) = self.calibration.take() else {
            return;
        };
        let outcome = match handle.poll() {
            Some(outcome) => Some(outcome),
            None if Instant::now() >= deadline => Some(None),
            None => None,
        };
        match outcome {
            Some(ack) => {
                self.calibrating = false;
                self.finish_calibration(ack, &config);
            }
            None => self.calibration = Some((handle, config, deadline)),
        }
    }

    fn finish_calibration(&mut self, ack: Option<ConfigAck>, config: &CanFdConfig) {
        if self.channel != Some(config.channel) {
            self.status.set(
                format!(
                    "端点 {} 校准已结束；未修改当前通道，请读回或重新测量。",
                    config.channel
                ),
                Level::Info,
            );
            return;
        }
        let Some(ack) = ack else {
            self.status
                .set("校准超时：设备未返回 CFG_ACK", Level::Danger);
            return;
        };
        if ack.channel != config.channel {
            self.status
                .set("忽略其他通道的校准响应，请重新测量。", Level::Warning);
            return;
        }
        if !ack.ok() || ack.recommended < 0 {
            self.status.set(
                "校准失败：没有找到零错误的 TDCO；检查对端 ACK/终端/线束",
                Level::Danger,
            );
            return;
        }
        if self.build().ok().as_ref() != Some(config) {
            self.status.set(
                "编辑参数已改变，未套用旧参数的 TDCO；请重新测量。",
                Level::Warning,
            );
            return;
        }
        self.tdc_mode = tdc_mode::MANUAL;
        self.tdc_offset = ack.recommended;
        self.status.set(
            format!(
                "建议：TDC=Manual，TDCO={}。点「应用」下发并保存。",
                ack.recommended
            ),
            Level::Success,
        );
    }

    fn ui(&mut self, ctx: &Context, device: Option<&Device>, modal: &mut Modal, blocked: bool) {
        self.poll_calibration();
        if self.calibration.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.pending {
            self.pending = false;
            let wanted = self.pending_channel.take();
            match device {
                None => modal.alert(
                    "未连接",
                    "请先连接设备（可先用「模拟设备」试界面）",
                    Level::Warning,
                ),
                Some(device) => {
                    let capabilities = device.capabilities();
                    let usable = capabilities
                        .available_channels()
                        .into_iter()
                        .any(|channel| capabilities.can_configure(channel));
                    if usable {
                        self.open = true;
                        self.device_key = None;
                        self.synced_channel = None;
                        if let Some(channel) = wanted {
                            self.channel = Some(channel);
                        }
                    } else {
                        modal.alert(
                            "无可用 CAN 通道",
                            "请选择设备清单中已装配的 CAN 端点。",
                            Level::Warning,
                        );
                    }
                }
            }
        }
        if !self.open {
            return;
        }
        let Some(device) = device else {
            self.close();
            return;
        };
        self.sync(device);

        let label = self.channel_label(device);
        let title = format!("{label} / 控制器配置");
        let heading = format!("{label}  ·  Timing / Controller");
        let channels: Vec<(u8, String)> = self
            .channels
            .iter()
            .map(|channel| {
                (
                    *channel,
                    format!("{} [{channel}]", device.capabilities().label(*channel)),
                )
            })
            .collect();
        let operable = self.can_operate(device) && !blocked;
        let manual = self.tdc_mode == tdc_mode::MANUAL;
        let mut action: Option<CanFdAction> = None;
        let mut open = true;

        Window::new(title)
            .id(egui::Id::unique("devdlg_canfd"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([600.0, 720.0])
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .max_height(BODY_MAX_HEIGHT)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(RichText::new(heading.as_str()).strong().size(15.0));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("控制 / 统计通道");
                            ui.add_enabled_ui(!channels.is_empty(), |ui| {
                                ComboBox::from_id_salt("devdlg_canfd_channel")
                                    .selected_text(label.as_str())
                                    .width(260.0)
                                    .show_ui(ui, |ui| {
                                        for (channel, text) in &channels {
                                            ui.selectable_value(
                                                &mut self.channel,
                                                Some(*channel),
                                                text.as_str(),
                                            );
                                        }
                                    });
                            });
                        });
                        ui.label(
                            RichText::new("类型 / 模式 / 位时序 / 原始寄存器 / 回读（仅所选端点）")
                                .weak(),
                        );
                        ui.add_space(6.0);

                        theme::labelframe(ui, "波特率 / 采样点", |ui| {
                            Grid::new("devdlg_canfd_timing")
                                .num_columns(2)
                                .spacing([16.0, 6.0])
                                .show(ui, |ui| {
                                    ui.label("仲裁 kbit/s");
                                    ui.horizontal(|ui| {
                                        kbps_field(
                                            ui,
                                            "devdlg_canfd_arb",
                                            &mut self.arb,
                                            &ARB_PRESETS,
                                        );
                                    });
                                    ui.end_row();
                                    ui.label("数据 kbit/s");
                                    ui.horizontal(|ui| {
                                        kbps_field(
                                            ui,
                                            "devdlg_canfd_data",
                                            &mut self.data,
                                            &DATA_PRESETS,
                                        );
                                    });
                                    ui.end_row();
                                    ui.label("采样点 %");
                                    ui.add(
                                        DragValue::new(&mut self.sample)
                                            .range(50..=95)
                                            .clamp_existing_to_range(false),
                                    );
                                    ui.end_row();
                                });
                        });
                        ui.add_space(6.0);

                        theme::labelframe(ui, "控制器", |ui| {
                            Grid::new("devdlg_canfd_controller")
                                .num_columns(2)
                                .spacing([16.0, 6.0])
                                .show(ui, |ui| {
                                    ui.label("类型");
                                    ComboBox::from_id_salt("devdlg_canfd_type")
                                        .selected_text(pick_name(
                                            &ctrl_type::NAMES,
                                            self.ctrl_type,
                                        ))
                                        .width(220.0)
                                        .show_ui(ui, |ui| {
                                            for (index, name) in
                                                ctrl_type::NAMES.iter().enumerate()
                                            {
                                                ui.selectable_value(
                                                    &mut self.ctrl_type,
                                                    index as u8,
                                                    *name,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                    ui.label("模式");
                                    ComboBox::from_id_salt("devdlg_canfd_mode")
                                        .selected_text(pick_name(
                                            &ctrl_mode::NAMES,
                                            self.ctrl_mode,
                                        ))
                                        .width(220.0)
                                        .show_ui(ui, |ui| {
                                            for (index, name) in
                                                ctrl_mode::NAMES.iter().enumerate()
                                            {
                                                ui.selectable_value(
                                                    &mut self.ctrl_mode,
                                                    index as u8,
                                                    *name,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                });
                            ui.add_space(4.0);
                            ui.checkbox(&mut self.echo, "TX 回显（主机看到自己发出的帧）");
                            ui.checkbox(
                                &mut self.stats,
                                "自动总线统计（峰值负载 / 分类型计数）",
                            );
                        });
                        ui.add_space(6.0);

                        theme::labelframe(ui, "原始位时序（可选）", |ui| {
                            ui.checkbox(&mut self.raw, "使用原始 NBTCFG / DBTCFG 寄存器");
                            ui.add_space(4.0);
                            Grid::new("devdlg_canfd_raw")
                                .num_columns(2)
                                .spacing([16.0, 6.0])
                                .show(ui, |ui| {
                                    ui.label("NBTCFG");
                                    ui.add_enabled(
                                        self.raw,
                                        TextEdit::singleline(&mut self.nbcfg).desired_width(160.0),
                                    );
                                    ui.end_row();
                                    ui.label("DBTCFG");
                                    ui.add_enabled(
                                        self.raw,
                                        TextEdit::singleline(&mut self.dbcfg).desired_width(160.0),
                                    );
                                    ui.end_row();
                                });
                        });
                        ui.add_space(6.0);

                        theme::labelframe(ui, "TDC", |ui| {
                            Grid::new("devdlg_canfd_tdc")
                                .num_columns(2)
                                .spacing([16.0, 6.0])
                                .show(ui, |ui| {
                                    ui.label("TDC 模式");
                                    ComboBox::from_id_salt("devdlg_canfd_tdc_mode")
                                        .selected_text(pick_name(
                                            &tdc_mode::NAMES,
                                            self.tdc_mode,
                                        ))
                                        .width(160.0)
                                        .show_ui(ui, |ui| {
                                            for (index, name) in
                                                tdc_mode::NAMES.iter().enumerate()
                                            {
                                                ui.selectable_value(
                                                    &mut self.tdc_mode,
                                                    index as u8,
                                                    *name,
                                                );
                                            }
                                        });
                                    ui.end_row();
                                    ui.label("TDCO 偏移");
                                    ui.add_enabled(
                                        manual,
                                        DragValue::new(&mut self.tdc_offset)
                                            .range(-64..=63)
                                            .clamp_existing_to_range(false),
                                    );
                                    ui.end_row();
                                });
                        });
                        ui.add_space(8.0);
                        ui.add(
                            Label::new(RichText::new(
                                "波特率模式由固件计算寄存器；勾选原始时序后直接写 NBTCFG/DBTCFG。",
                            )
                            .weak())
                            .wrap(),
                        );
                    });

                ui.add_space(6.0);
                self.status.show(ui);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(operable, theme::primary_button("应用并下发"))
                        .clicked()
                    {
                        action = Some(CanFdAction::Apply);
                    }
                    if ui
                        .add_enabled(operable, theme::outline_button("从设备读回", INFO))
                        .clicked()
                    {
                        action = Some(CanFdAction::Read);
                    }
                    if ui
                        .add_enabled(operable, theme::outline_button("测建议值", SECONDARY))
                        .clicked()
                    {
                        action = Some(CanFdAction::Calibrate);
                    }
                });
                if operable
                    && ui
                        .ctx()
                        .input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::Enter))
                {
                    action = Some(CanFdAction::Apply);
                }
            });
        self.open = open;
        if !self.open {
            self.close();
            return;
        }
        match action {
            Some(CanFdAction::Apply) => self.apply(device, modal),
            Some(CanFdAction::Read) => self.read(device),
            Some(CanFdAction::Calibrate) => self.calibrate(device, modal),
            None => {}
        }
    }
}

#[derive(Default)]
struct WifiDialog {
    pending: bool,
    open: bool,
    enabled: bool,
    power: u8,
    device_up: bool,
    refresh_left: u8,
    refresh_at: Option<Instant>,
}

impl WifiDialog {
    fn apply(&mut self, device: &Device, modal: &mut Modal, events: &mut Vec<DeviceEvent>) {
        let ok = device.set_wifi_power(u16::from(self.power));
        let ok = device.set_wifi_enabled(self.enabled) && ok;
        if !ok {
            modal.alert("Wi-Fi 设置失败", "设备未接受命令", Level::Danger);
            return;
        }
        events.push(DeviceEvent::WifiApplied {
            enabled: self.enabled,
            power_dbm: self.power,
        });
        self.open = false;
        self.refresh_left = WIFI_REFRESH_ROUNDS;
        self.refresh_at = Some(Instant::now() + WIFI_REFRESH_FIRST);
    }

    fn ui(
        &mut self,
        ctx: &Context,
        device: Option<&Device>,
        modal: &mut Modal,
        blocked: bool,
        events: &mut Vec<DeviceEvent>,
    ) {
        if self.pending {
            self.pending = false;
            match device {
                None => modal.alert(
                    "未连接",
                    "请先连接设备（可先用「模拟设备」试界面）",
                    Level::Warning,
                ),
                Some(device) => {
                    let stat = device.stat();
                    self.enabled = stat.wifi_up;
                    self.device_up = stat.wifi_up;
                    self.power = stat.wifi_power_dbm.clamp(2, 20);
                    self.open = true;
                }
            }
        }
        if !self.open {
            return;
        }
        let Some(device) = device else {
            self.open = false;
            return;
        };

        let mut apply = false;
        let mut close = false;
        let mut ask = false;
        let mut open = true;
        Window::new("Wi-Fi 设置")
            .id(egui::Id::unique("devdlg_wifi"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new("2.4 GHz 射频会干扰 CAN；测试总线时请保持关闭。").weak());
                ui.add_space(8.0);
                theme::labelframe(ui, "射频", |ui| {
                    Grid::new("devdlg_wifi_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("射频开关");
                            let state = if self.enabled { "已开启" } else { "已关闭" };
                            let response = ui.add_enabled(
                                !blocked,
                                Checkbox::new(&mut self.enabled, state),
                            );
                            if response.changed() && self.enabled && !self.device_up {
                                ask = true;
                            }
                            ui.end_row();
                            ui.label("发射功率");
                            ui.add_enabled(
                                self.enabled && !blocked,
                                Slider::new(&mut self.power, 2..=20)
                                    .integer()
                                    .suffix(" dBm"),
                            );
                            ui.end_row();
                            ui.label("设备当前");
                            ui.label(if self.device_up { "已开启" } else { "已关闭" });
                            ui.end_row();
                        });
                });
                ui.add_space(10.0);
                let button_row = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(button_row, Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::quiet_button("关闭")).clicked() {
                        close = true;
                    }
                    if ui
                        .add_enabled(!blocked, theme::primary_button("应用"))
                        .clicked()
                    {
                        apply = true;
                    }
                });
            });
        self.open = open && !close;
        if ask {
            modal.confirm(
                ModalKind::WifiEnable,
                "开启 Wi-Fi 射频",
                "开启后 2.4 GHz 射频会干扰 CAN 总线。实测本板 Wi-Fi 打开时 CAN 收发会完全失效\
                 （NO ACK、对端 0 帧）。\n\n确定仍要开启？",
            );
            return;
        }
        if apply && self.open {
            self.apply(device, modal, events);
        }
    }
}

#[derive(Default)]
struct DownloadDialog {
    pending: bool,
    settle_at: Option<Instant>,
}

/// 「设备」菜单下三个对话框的宿主；主程序每帧调 `ui`，菜单点击调三个 `open_*`。
#[derive(Default)]
pub struct DeviceDialogs {
    canfd: CanFdDialog,
    wifi: WifiDialog,
    download: DownloadDialog,
    modal: Modal,
    events: Vec<DeviceEvent>,
}

impl DeviceDialogs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_canfd(&mut self) {
        self.canfd.pending = true;
        self.canfd.pending_channel = None;
    }

    /// 从 Trace 页右键进来的：直接落在被操作的那条通道上。
    pub fn open_canfd_on(&mut self, channel: u8) {
        self.canfd.pending = true;
        self.canfd.pending_channel = Some(channel);
    }

    pub fn open_wifi(&mut self) {
        self.wifi.pending = true;
    }

    pub fn open_download(&mut self) {
        self.download.pending = true;
    }

    pub fn take_events(&mut self) -> Vec<DeviceEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn on_disconnect(&mut self) {
        self.canfd.close();
        self.wifi.open = false;
        self.download.pending = false;
    }

    pub fn ui(&mut self, ctx: &Context, device: Option<&Device>) {
        let blocked = self.modal.is_open();
        self.canfd.ui(ctx, device, &mut self.modal, blocked);
        self.wifi
            .ui(ctx, device, &mut self.modal, blocked, &mut self.events);

        if self.download.pending {
            self.download.pending = false;
            match device {
                None => self.modal.alert(
                    "未连接",
                    "请先连接设备（可先用「模拟设备」试界面）",
                    Level::Warning,
                ),
                Some(_) => self.modal.confirm(
                    ModalKind::DownloadMode,
                    "进入下载模式",
                    "设备将重启到 ROM USB 下载模式，当前连接会断开。\n\n确定继续？",
                ),
            }
        }

        if let Some(answer) = self.modal.show(ctx) {
            self.answer_modal(answer, device);
        }

        if let (Some(device), Some(at)) = (device, self.wifi.refresh_at) {
            if Instant::now() >= at {
                device.request_stat(chn::CANFD_1);
                self.wifi.refresh_left = self.wifi.refresh_left.saturating_sub(1);
                self.wifi.refresh_at = (self.wifi.refresh_left > 0)
                    .then(|| Instant::now() + WIFI_REFRESH_INTERVAL);
            }
        }
        if self
            .download
            .settle_at
            .is_some_and(|at| Instant::now() >= at)
        {
            self.download.settle_at = None;
            self.events.push(DeviceEvent::DownloadModeEntered);
        }
    }

    fn answer_modal(&mut self, answer: bool, device: Option<&Device>) {
        match self.modal.kind {
            ModalKind::Alert => {}
            ModalKind::WifiEnable => {
                if !answer {
                    self.wifi.enabled = false;
                }
            }
            ModalKind::DownloadMode => {
                if !answer {
                    return;
                }
                let Some(device) = device else {
                    self.modal.alert(
                        "未连接",
                        "请先连接设备（可先用「模拟设备」试界面）",
                        Level::Warning,
                    );
                    return;
                };
                if device.enter_download_mode() {
                    self.events.push(DeviceEvent::DownloadModeRequested);
                    self.download.settle_at = Some(Instant::now() + DOWNLOAD_SETTLE);
                } else {
                    self.modal
                        .alert("进入下载模式失败", "设备未接受命令", Level::Danger);
                }
            }
        }
    }
}
