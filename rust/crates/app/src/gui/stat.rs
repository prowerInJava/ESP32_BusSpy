//! 统计页 —— 总线负载 / 错误状态 / 周期引擎时序质量。
//!
//! 设备侧（固件上报的 STAT）与上位机侧（本地收包计数）刻意分开显示：两边对不上
//! 本身就是有用的信号，说明链路在丢包。

use std::time::Duration;

use busspy_core::bstp::{self, Stat};
use busspy_core::device::Device;
use busspy_core::tracebuf::TraceBuffer;
use egui::{Align, Color32, Layout, RichText, TextStyle, Ui, Vec2};

use super::theme::{DANGER, SUCCESS, WARNING};

const STALE: Duration = Duration::from_secs(5);

const DEVICE_TITLES: [&str; 14] = [
    "运行时长",
    "时间戳时钟",
    "总线负载(估算)",
    "错误状态",
    "TEC / REC",
    "设备收 / 发",
    "RX丢弃下界 / TX失败",
    "硬件RX溢出次数",
    "主机队列RX丢帧",
    "TX回显入队 / 丢弃",
    "RX / 回显积压帧",
    "周期槽 / miss",
    "周期抖动 p99",
    "链路",
];

const GROUP_GAP: f32 = 12.0;
const GROUP_MARGIN: f32 = 12.0;

struct Row {
    title: String,
    value: String,
    color: Option<Color32>,
}

impl Row {
    fn new(title: &str, value: impl Into<String>) -> Self {
        Self {
            title: title.to_string(),
            value: value.into(),
            color: None,
        }
    }

    fn with_color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }
}

#[derive(Default)]
pub struct StatPage {
    channel: Option<u8>,
}

impl StatPage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_disconnect(&mut self) {
        self.channel = None;
    }

    /// 轮询只该针对选中的通道；没选中通道时返回 None，免得对所有通道空转查询。
    pub fn selected_channel(&self) -> Option<u8> {
        self.channel
    }

    pub fn ui(&mut self, ui: &mut Ui, device: Option<&Device>, buffer: &TraceBuffer) {
        let capabilities = device.map(Device::capabilities);
        let channels: Vec<u8> = capabilities
            .as_ref()
            .map(|capabilities| {
                capabilities
                    .available_channels()
                    .into_iter()
                    .filter(|channel| capabilities.is_can(*channel))
                    .collect()
            })
            .unwrap_or_default();
        if self
            .channel
            .map(|channel| !channels.contains(&channel))
            .unwrap_or(true)
        {
            self.channel = channels.first().copied();
        }

        ui.horizontal(|ui| {
            ui.label("统计通道");
            let selected = self
                .selected_channel()
                .map(channel_label)
                .unwrap_or_else(|| "未选择 CAN 通道".to_string());
            ui.add_enabled_ui(channels.len() > 1, |ui| {
                egui::ComboBox::from_id_salt("stat_channel")
                    .selected_text(selected)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for channel in &channels {
                            ui.selectable_value(
                                &mut self.channel,
                                Some(*channel),
                                channel_label(*channel),
                            );
                        }
                    });
            });
        });
        ui.add_space(8.0);

        let stats = device.map(Device::stats_by_channel).unwrap_or_default();
        let channel = self.selected_channel();
        let stat = channel.and_then(|channel| stats.get(&channel).cloned());
        let state = match (channel, device) {
            (Some(channel), Some(_)) if !stats.contains_key(&channel) => "等待 STAT 上报",
            (Some(channel), Some(device)) if device.stat_is_stale(channel, STALE) => {
                "STAT 超时，显示上次数据"
            }
            _ => "STAT 周期查询",
        };
        let title = channel
            .map(channel_label)
            .unwrap_or_else(|| "未选择 CAN 通道".to_string());

        let width = ((ui.available_width() - GROUP_GAP) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GROUP_GAP;
            group(
                ui,
                width,
                &format!("设备侧 · {title}（{state}）"),
                |ui| rows(ui, &device_rows(stat.as_ref())),
            );
            group(
                ui,
                width,
                "上位机侧（所选通道帧 / 全局链路）",
                |ui| rows(ui, &host_rows(device, channel, buffer)),
            );
        });

        ui.add_space(8.0);
        ui.label(
            "提示：设备统计及收发帧数跟随本页「统计通道」；包和缓冲为全局计数。\
             cyc_miss > 0 表示固件周期引擎错过了发送时刻，jitter p99 是周期发送的实测抖动。",
        );
    }
}

fn channel_label(channel: u8) -> String {
    format!("{} [{channel}]", bstp::channel_name(channel))
}

/// 带标题的分组框：设备侧与上位机侧的数据来源不同，视觉上也要分得开。
fn group(ui: &mut Ui, width: f32, title: &str, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::group(ui.style()).inner_margin(GROUP_MARGIN);
    // 传进来的是整框的外宽，扣掉内边距与描边才是内容可用的宽度。
    let content = (width - 2.0 * (GROUP_MARGIN + frame.stroke.width)).max(0.0);
    frame.show(ui, |ui| {
        ui.set_width(content);
        // Frame 的内容 Ui 继承父级布局，而父级是 horizontal_top，不显式竖排会把标题和数据行叠成一行。
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.label(RichText::new(title).strong());
            ui.add_space(4.0);
            add(ui);
        });
    });
}

fn rows(ui: &mut Ui, rows: &[Row]) {
    let font = TextStyle::Body.resolve(ui.style());
    let label_width = rows
        .iter()
        .map(|row| {
            ui.painter()
                .layout_no_wrap(row.title.clone(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    let value_width = (ui.available_width() - label_width - 32.0).max(1.0);
    let row_height = ui.text_style_height(&TextStyle::Body);
    egui::Grid::new(ui.scope_id().with("stat_rows"))
        .num_columns(2)
        .spacing([24.0, 8.0])
        .show(ui, |ui| {
            for row in rows {
                ui.label(row.title.as_str());
                let mut value = RichText::new(row.value.as_str()).monospace();
                if let Some(color) = row.color {
                    value = value.color(color);
                }
                ui.allocate_ui_with_layout(
                    Vec2::new(value_width, row_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add_space(8.0);
                        ui.label(value);
                    },
                );
                ui.end_row();
            }
        });
}

/// 千分位 + 1 位小数：长时间运行后的秒数和帧率不带分隔符就没法一眼读出量级。
fn group_f1(value: f64) -> String {
    let text = format!("{value:.1}");
    let Some((integer, fraction)) = text.split_once('.') else {
        return text;
    };
    let (sign, digits) = match integer.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", integer),
    };
    let mut out = String::with_capacity(text.len() + digits.len() / 3 + 1);
    out.push_str(sign);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.push('.');
    out.push_str(fraction);
    out
}

fn device_rows(stat: Option<&Stat>) -> Vec<Row> {
    let Some(stat) = stat else {
        return DEVICE_TITLES
            .iter()
            .map(|title| Row::new(title, "-"))
            .collect();
    };
    let (overflow, queue_drop, echo, backlog) = match stat.tx_echo_drop {
        None => (
            "固件未上报".to_string(),
            "固件未上报".to_string(),
            format!("{} / 未上报", super::group(u64::from(stat.tx_echo))),
            "固件未上报".to_string(),
        ),
        Some(echo_drop) => (
            super::group(u64::from(stat.rx_overflow.unwrap_or(0))),
            super::group(u64::from(stat.rx_queue_drop.unwrap_or(0))),
            format!(
                "{} / {}",
                super::group(u64::from(stat.tx_echo)),
                super::group(u64::from(echo_drop))
            ),
            format!(
                "{} / {}",
                super::group(u64::from(stat.rx_queue_depth.unwrap_or(0))),
                super::group(u64::from(stat.tx_echo_queue_depth.unwrap_or(0)))
            ),
        ),
    };
    let mut link = String::new();
    if stat.link_up {
        link.push_str("以太网 / ");
    }
    link.push_str(&format!(
        "Wi-Fi {}（{} dBm）",
        if stat.wifi_up { "开" } else { "关" },
        stat.wifi_power_dbm
    ));
    vec![
        Row::new(
            "运行时长",
            format!("{} s", group_f1(stat.uptime_us as f64 / 1e6)),
        ),
        Row::new(
            "时间戳时钟",
            if stat.clock_valid {
                "有效"
            } else {
                "未确认 / 无效"
            },
        )
        .with_color(if stat.clock_valid { SUCCESS } else { WARNING }),
        Row::new(
            "总线负载(估算)",
            format!("{:.1} %", stat.bus_load_percent()),
        ),
        Row::new("错误状态", stat.err_name()).with_color(
            if stat.err_state == bstp::err_state::ACTIVE {
                SUCCESS
            } else {
                DANGER
            },
        ),
        Row::new("TEC / REC", format!("{} / {}", stat.tec, stat.rec)),
        Row::new(
            "设备收 / 发",
            format!(
                "{} / {}",
                super::group(u64::from(stat.rx_frames)),
                super::group(u64::from(stat.tx_frames))
            ),
        ),
        Row::new(
            "RX丢弃下界 / TX失败",
            format!(
                "{} / {}",
                super::group(u64::from(stat.rx_drop)),
                super::group(u64::from(stat.tx_fail))
            ),
        ),
        Row::new("硬件RX溢出次数", overflow),
        Row::new("主机队列RX丢帧", queue_drop),
        Row::new("TX回显入队 / 丢弃", echo),
        Row::new("RX / 回显积压帧", backlog),
        Row::new(
            "周期槽 / miss",
            format!("{} 槽 / miss {}", stat.cyc_slots_active, stat.cyc_miss),
        )
        .with_color(if stat.cyc_miss == 0 { SUCCESS } else { DANGER }),
        Row::new(
            "周期抖动 p99",
            if stat.cyc_slots_active > 0 {
                format!("{} us", stat.jitter_p99_us)
            } else {
                "未采集".to_string()
            },
        ),
        Row::new("链路", link),
    ]
}

fn host_rows(device: Option<&Device>, channel: Option<u8>, buffer: &TraceBuffer) -> Vec<Row> {
    let channel_counters = device
        .map(Device::channel_counters)
        .and_then(|counters| channel.and_then(|channel| counters.get(&channel).cloned()));
    let rates = device.and_then(|device| channel.map(|channel| device.rates(channel)));
    let link = device.map(Device::counters);
    let (rx_frames, tx_frames) = match &channel_counters {
        Some(counters) => (
            super::group(counters.rx_frames),
            super::group(counters.tx_frames),
        ),
        None => ("-".to_string(), "-".to_string()),
    };
    vec![
        Row::new("收到帧", rx_frames),
        Row::new("发出帧", tx_frames),
        Row::new(
            "收 / 发帧率",
            rates
                .map(|(rx, tx)| format!("{} / {} fps", group_f1(rx), group_f1(tx)))
                .unwrap_or_else(|| "-".to_string()),
        ),
        Row::new(
            "收到包（全局）",
            link.as_ref()
                .map(|counters| super::group(counters.rx_packets))
                .unwrap_or_else(|| "-".to_string()),
        ),
        Row::new(
            "坏包（全局）",
            link.as_ref()
                .map(|counters| super::group(counters.bad_packets))
                .unwrap_or_else(|| "-".to_string()),
        ),
        Row::new(
            "序号断裂（全局）",
            link.as_ref()
                .map(|counters| super::group(counters.seq_gaps))
                .unwrap_or_else(|| "-".to_string()),
        ),
        Row::new(
            "缓冲占用（全局）",
            format!(
                "{} / {}",
                super::group(buffer.len() as u64),
                super::group(buffer.capacity() as u64)
            ),
        ),
    ]
}
