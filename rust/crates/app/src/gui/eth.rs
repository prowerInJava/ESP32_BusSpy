//! 以太网页 —— W5500 配置面与裸 UDP / SOME-IP 交互流程先行，固件就绪后接上。
//!
//! 这一页管的是「ESP32 经 W5500 接被测 ECU」那一段，不是上位机与设备之间的
//! 管理链路：电脑走 USB CDC，被测网段上设备是独立节点，两条网络互不干扰。

use busspy_core::device::Device;
use egui::{Align, Frame, Grid, Label, Layout, RichText, Ui, Vec2};

use super::theme::{self, DANGER, INFO, SECONDARY, SUCCESS, WARNING};

const ROW_HEIGHT: f32 = 18.0;

const UDP_COLUMNS: [(&str, f32, bool); 7] = [
    ("方向", 60.0, false),
    ("PDU 名称", 220.0, true),
    ("对端", 180.0, true),
    ("端口", 70.0, false),
    ("长度", 60.0, false),
    ("周期ms", 80.0, false),
    ("计数", 70.0, false),
];

const SOMEIP_COLUMNS: [(&str, f32, bool); 6] = [
    ("Service ID", 90.0, false),
    ("Instance", 80.0, false),
    ("类型", 110.0, false),
    ("Method/Event", 110.0, false),
    ("状态", 90.0, false),
    ("计数", 70.0, false),
];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Sub {
    #[default]
    Udp,
    SomeIp,
}

pub struct EthPage {
    ip: String,
    mask: String,
    gateway: String,
    mac: String,
    sub: Sub,
}

impl Default for EthPage {
    fn default() -> Self {
        Self::new()
    }
}

impl EthPage {
    pub fn new() -> Self {
        Self {
            ip: "192.168.2.100".to_string(),
            mask: "255.255.255.0".to_string(),
            gateway: "192.168.2.1".to_string(),
            mac: "02:00:5B:00:00:01".to_string(),
            sub: Sub::Udp,
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, device: Option<&Device>) {
        ui.label(
            RichText::new(
                "W5500 专用于被测以太网（接被测 ECU）。上位机连接走 USB CDC，两条网络互不干扰。\n\
                 当前固件未实现本页功能，界面与流程先行。",
            )
            .color(WARNING),
        );
        ui.add_space(8.0);

        theme::labelframe(ui, "设备以太网口（W5500）", |ui| {
            Grid::new("eth_w5500")
                .num_columns(4)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("IP 地址");
                    ui.add(egui::TextEdit::singleline(&mut self.ip).desired_width(200.0));
                    ui.label("子网掩码");
                    ui.add(egui::TextEdit::singleline(&mut self.mask).desired_width(200.0));
                    ui.end_row();
                    ui.label("网关");
                    ui.add(egui::TextEdit::singleline(&mut self.gateway).desired_width(200.0));
                    ui.label("MAC");
                    ui.add(egui::TextEdit::singleline(&mut self.mac).desired_width(200.0));
                    ui.end_row();
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_enabled(false, theme::primary_button("下发配置"));
                ui.add_enabled(false, theme::outline_button("读取当前", SECONDARY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, color) = match device {
                        None => ("链路：未连接", ui.visuals().weak_text_color()),
                        Some(device) if device.stat().link_up => ("链路：已连接", SUCCESS),
                        Some(_) => ("链路：断开", DANGER),
                    };
                    ui.label(RichText::new(text).color(color));
                });
            });
        });
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.sub, Sub::Udp, "裸 UDP 帧");
            ui.selectable_value(&mut self.sub, Sub::SomeIp, "SOME/IP");
        });
        ui.separator();
        match self.sub {
            Sub::Udp => {
                ui.label(
                    RichText::new(
                        "对接 arxml 生成的定长 UDP 帧（PDU）。周期发送复用 CAN 那套固件周期引擎，\n\
                         两种总线共用同一个时间基准 —— 跨总线的端到端时延比对才有意义。",
                    )
                    .weak(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_enabled(false, theme::primary_button("加载 PDU 定义…"));
                    ui.add_enabled(false, theme::outline_button("添加发送", SECONDARY));
                });
                ui.add_space(6.0);
                table_header(ui, &UDP_COLUMNS);
            }
            Sub::SomeIp => {
                ui.label(
                    RichText::new(
                        "设备作为被测网段上的 SOME/IP 端点：OfferService / FindService 响应 /\n\
                         Subscribe + SubscribeAck / Notify。SD 走多播 224.244.224.245:30490。\n\
                         不做 TCP 传输与 SOME/IP-TP 分段。",
                    )
                    .weak(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_enabled(false, theme::primary_button("加载服务定义…"));
                    ui.add_enabled(false, theme::outline_button("Offer 服务", SUCCESS));
                    ui.add_enabled(false, theme::outline_button("订阅事件组", INFO));
                });
                ui.add_space(6.0);
                table_header(ui, &SOMEIP_COLUMNS);
            }
        }
    }
}

fn table_header(ui: &mut Ui, columns: &[(&str, f32, bool)]) {
    let fill = ui.visuals().faint_bg_color;
    Frame::NONE.fill(fill).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (title, width, left) in columns {
                let rich = RichText::new(*title).strong();
                if *left {
                    ui.add_sized([*width, ROW_HEIGHT], Label::new(rich).truncate());
                } else {
                    ui.allocate_ui_with_layout(
                        Vec2::new(*width, ROW_HEIGHT),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.add(Label::new(rich).truncate());
                        },
                    );
                }
            }
        });
    });
    ui.separator();
}
