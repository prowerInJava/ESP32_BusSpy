//! 模拟设备：按固件的应答语义合成 BSTP 包，走真实的 Device 会话链路。
//!
//! 目的不是「假装有硬件」，而是让界面在没有接板子时能跑完整条收发路径：
//! HELLO 握手、端点能力、配置应答、过滤表、周期槽、TX 回显与按请求回 STAT。
//! STAT 只应答请求 —— 固件没有主动推送通道（bstp_link.c 只在 MSG_STAT 分支里发），
//! 模拟器自己按 1 Hz 推一份会让上位机的帧率算法拿到两个相隔几百微秒的采样。
//! 配置、过滤、E2E、总线状态与统计都按端点独立维护；
//! 物理装配与控制器健康是两件事，互不推导。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::bstp::{
    self, chn, ctrl, cyc_op, endpoint_bus, endpoint_mode, filter_action, filter_target,
    hello_flags, msg_type, CanFdConfig, CfgInfo, ConfigAck, CycSlot, DeviceInfo, EndpointInfo,
    FilterEntry, Frame, Packet, Stat, TxAck, CYC_HDR_SIZE, HDR_FLAG_ACK_REQ,
};
use crate::device::{CapabilitySource, DeviceCapabilities};
use crate::transport::Transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityMode {
    /// 完整的双 CAN-FD 清单（端点 0 / 3）
    Device,
    /// 老固件：只有端点 0
    Legacy,
    /// 声明了 DEVICE_INFO 却不应答，发送与配置应被禁用
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct Traffic {
    pub can_id: u32,
    pub size: usize,
    pub fd: bool,
    pub extended: bool,
}

const DEFAULT_TRAFFIC: [Traffic; 6] = [
    Traffic {
        can_id: 0x123,
        size: 8,
        fd: false,
        extended: false,
    },
    Traffic {
        can_id: 0x1A0,
        size: 8,
        fd: false,
        extended: false,
    },
    Traffic {
        can_id: 0x245,
        size: 64,
        fd: true,
        extended: false,
    },
    Traffic {
        can_id: 0x2B1,
        size: 32,
        fd: true,
        extended: false,
    },
    Traffic {
        can_id: 0x300,
        size: 8,
        fd: false,
        extended: false,
    },
    Traffic {
        can_id: 0x18FE_F100,
        size: 8,
        fd: false,
        extended: true,
    },
];

struct Inner {
    mode: CapabilityMode,
    frame_rate: u32,
    capabilities: DeviceCapabilities,
    manifest: DeviceInfo,
    t0: Instant,
    last_tick: Instant,
    credit: f64,
    rng: u64,
    seq: u16,
    traffic: Vec<Traffic>,
    configs: HashMap<u8, CanFdConfig>,
    bus_enabled: HashMap<u8, bool>,
    fw_stats: HashMap<u8, Stat>,
    hw_filters: HashMap<u8, Vec<FilterEntry>>,
    e2e_tables: HashMap<u8, Vec<Vec<u8>>>,
    cyc_slots: BTreeMap<u16, CycSlot>,
    paused: HashSet<u16>,
    phase: HashMap<u16, f64>,
    extra: Vec<Frame>,
    inbox: VecDeque<Packet>,
}

impl Inner {
    fn new(mode: CapabilityMode, frame_rate: u32) -> Self {
        let manifest = make_device_info(mode != CapabilityMode::Legacy);
        let capabilities = match mode {
            CapabilityMode::Device => DeviceCapabilities {
                source: CapabilitySource::Device,
                confirmed: true,
                info: Some(manifest.clone()),
            },
            CapabilityMode::Legacy => DeviceCapabilities {
                source: CapabilitySource::Legacy,
                confirmed: false,
                info: Some(manifest.clone()),
            },
            CapabilityMode::Unknown => DeviceCapabilities::default(),
        };
        let channels: Vec<u8> = manifest
            .present_endpoints()
            .iter()
            .map(|endpoint| endpoint.endpoint_id)
            .collect();
        let now = Instant::now();
        Self {
            mode,
            frame_rate,
            capabilities,
            manifest,
            t0: now,
            last_tick: now,
            credit: 0.0,
            rng: 0x2545_F491_4F6C_DD1D,
            seq: 0,
            traffic: DEFAULT_TRAFFIC.to_vec(),
            configs: channels
                .iter()
                .map(|channel| {
                    (
                        *channel,
                        CanFdConfig {
                            channel: *channel,
                            ..CanFdConfig::default()
                        },
                    )
                })
                .collect(),
            bus_enabled: channels.iter().map(|channel| (*channel, true)).collect(),
            fw_stats: channels
                .iter()
                .map(|channel| {
                    (
                        *channel,
                        Stat {
                            channel: *channel,
                            clock_valid: true,
                            tx_echo_drop: Some(0),
                            rx_queue_drop: Some(0),
                            rx_queue_depth: Some(0),
                            tx_echo_queue_depth: Some(0),
                            rx_overflow: Some(0),
                            ..Stat::default()
                        },
                    )
                })
                .collect(),
            hw_filters: HashMap::new(),
            e2e_tables: HashMap::new(),
            cyc_slots: BTreeMap::new(),
            paused: HashSet::new(),
            phase: HashMap::new(),
            extra: Vec::new(),
            inbox: VecDeque::new(),
        }
    }

    fn reset_clock(&mut self) {
        let now = Instant::now();
        self.t0 = now;
        self.last_tick = now;
        self.credit = 0.0;
    }

    fn now_us(&self) -> u64 {
        self.t0.elapsed().as_micros() as u64
    }

    fn next_u32(&mut self) -> u32 {
        // xorshift64*：够用且可复现，不引入随机数依赖
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    fn allowed(&self, channel: u8) -> bool {
        self.capabilities.can_tx(channel)
    }

    fn reply(&mut self, request: &Packet, kind: u8, payload: Vec<u8>) {
        self.inbox
            .push_back(Packet::new(kind, request.seq, 0, payload));
    }

    fn config_info(&self, channel: u8) -> CfgInfo {
        let config = self.configs.get(&channel).cloned().unwrap_or_default();
        CfgInfo {
            capabilities: 0x3FFF,
            ctrl_type: config.ctrl_type,
            ctrl_mode: config.ctrl_mode,
            timing_mode: config.timing_mode,
            sample_point: config.sample_point,
            tdc_mode: config.tdc_mode,
            tdc_offset: config.tdc_offset,
            filter_count: self
                .hw_filters
                .get(&channel)
                .map(|t| t.len() as u8)
                .unwrap_or(0),
            opt_flags: config.opt_flags,
            arb_kbps: config.arb_kbps,
            data_kbps: config.data_kbps,
            arb_nbcfg: config.arb_nbcfg,
            data_nbcfg: config.data_nbcfg,
            reserved: 0,
            channel,
        }
    }

    fn emit_stat(&mut self, channel: Option<u8>, seq: u16) {
        let channels: Vec<u8> = match channel {
            Some(channel) => vec![channel],
            None => self
                .capabilities
                .available_channels()
                .into_iter()
                .filter(|channel| self.capabilities.is_can(*channel))
                .collect(),
        };
        let now_us = self.now_us();
        for channel in channels {
            let cyc_slots_active = self
                .cyc_slots
                .values()
                .filter(|slot| {
                    slot.frame.chn == channel
                        && slot.period_us > 0
                        && !self.paused.contains(&slot.slot_id)
                })
                .count() as u32;
            let jitter = 20 + self.next_u32() % 61;
            let bus_load = if *self.bus_enabled.get(&channel).unwrap_or(&false) {
                250 + (self.next_u32() % 231) as u16
            } else {
                0
            };
            let Some(stat) = self.fw_stats.get_mut(&channel) else {
                continue;
            };
            stat.uptime_us = now_us;
            stat.cyc_slots_active = cyc_slots_active;
            stat.jitter_p99_us = jitter;
            stat.bus_load_permille = bus_load;
            stat.peak_load_permille = stat.peak_load_permille.max(bus_load as u32);
            let payload = stat.encode();
            self.inbox
                .push_back(Packet::new(msg_type::STAT, seq, 0, payload));
        }
    }

    fn hw_passes(&self, frame: &Frame) -> bool {
        let Some(entries) = self.hw_filters.get(&frame.chn) else {
            return true;
        };
        if entries.is_empty() {
            return true;
        }
        entries.iter().any(|entry| {
            entry.pass_all()
                || ((frame.can_id & entry.mask) == (entry.can_id & entry.mask)
                    && entry.extended == frame.ide
                    && (!entry.rtr || frame.rtr)
                    && (!entry.fd || frame.fd))
        })
    }

    fn deliver(&mut self, frames: Vec<Frame>) {
        let mut delivered: Vec<Frame> = Vec::new();
        for frame in frames {
            if !self.allowed(frame.chn) || !*self.bus_enabled.get(&frame.chn).unwrap_or(&false) {
                continue;
            }
            let passes = frame.tx || self.hw_passes(&frame);
            let Some(stat) = self.fw_stats.get_mut(&frame.chn) else {
                continue;
            };
            if frame.tx {
                stat.tx_frames += 1;
                stat.tx_echo += 1;
            } else {
                stat.rx_frames += 1;
                stat.rx_standard += u32::from(!frame.ide);
                stat.rx_extended += u32::from(frame.ide);
                stat.rx_remote += u32::from(frame.rtr);
                stat.rx_fd += u32::from(frame.fd);
                stat.rx_classic += u32::from(!frame.fd);
            }
            if passes {
                delivered.push(frame);
            }
        }
        if delivered.is_empty() {
            return;
        }
        let Ok(mut packets) = bstp::pack_frames(&delivered, msg_type::RX_FRAME, 0, 0) else {
            return;
        };
        for packet in packets.iter_mut() {
            self.seq = self.seq.wrapping_add(1);
            packet.seq = self.seq;
            self.inbox.push_back(packet.clone());
        }
    }

    fn generate(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        let now_us = self.now_us();
        let elapsed_s = now_us as f64 / 1_000_000.0;
        let channels: Vec<u8> = self
            .capabilities
            .available_channels()
            .into_iter()
            .filter(|channel| self.capabilities.is_can(*channel))
            .collect();

        let mut batch: Vec<Frame> = Vec::new();
        if !channels.is_empty() && !self.traffic.is_empty() {
            self.credit += self.frame_rate as f64 * elapsed;
            let mut count = self.credit.floor() as usize;
            self.credit -= count as f64;
            count = count.min(512);
            for index in 0..count {
                let traffic = self.traffic[index % self.traffic.len()];
                let size = traffic.size.clamp(1, 64);
                let mut data: Vec<u8> = (0..size).map(|_| self.next_u32() as u8).collect();
                let wave =
                    ((elapsed_s * 0.8 + traffic.can_id as f64 * 0.01).sin() * 0.5 + 0.5) * 255.0;
                data[0] = wave as u8;
                batch.push(Frame {
                    can_id: traffic.can_id,
                    data,
                    chn: channels[index % channels.len()],
                    ts_us: now_us + index as u64 * 120,
                    fd: traffic.fd,
                    brs: traffic.fd,
                    ide: traffic.extended,
                    ..Frame::default()
                });
            }
        }

        let slots: Vec<CycSlot> = self.cyc_slots.values().cloned().collect();
        for slot in slots {
            if slot.period_us == 0
                || self.paused.contains(&slot.slot_id)
                || !*self.bus_enabled.get(&slot.frame.chn).unwrap_or(&false)
            {
                continue;
            }
            let period_s = slot.period_us as f64 / 1_000_000.0;
            let last = self.phase.get(&slot.slot_id).copied().unwrap_or(0.0);
            if elapsed_s - last >= period_s {
                self.phase.insert(slot.slot_id, elapsed_s);
                batch.push(Frame {
                    ts_us: now_us,
                    tx: true,
                    ..slot.frame.clone()
                });
            }
        }

        if !self.extra.is_empty() {
            let extra = std::mem::take(&mut self.extra);
            batch.extend(extra);
        }
        self.deliver(batch);
    }

    fn handle(&mut self, packet: &Packet) -> bool {
        match packet.msg_type {
            msg_type::HELLO => {
                let mut flags = hello_flags::RX_SEQ | hello_flags::TX_ECHO;
                if self.mode == CapabilityMode::Device || self.mode == CapabilityMode::Unknown {
                    flags |= hello_flags::DEVICE_INFO;
                }
                let mut payload = vec![bstp::VERSION, flags, 0, 0];
                payload.extend_from_slice(b"0.4.5-mock\0");
                self.reply(packet, msg_type::HELLO_ACK, payload);
                true
            }
            msg_type::GET_DEVICE_INFO => {
                if self.mode == CapabilityMode::Unknown {
                    return true;
                }
                match self.manifest.encode() {
                    Ok(blob) => {
                        self.reply(packet, msg_type::DEVICE_INFO, blob);
                        true
                    }
                    Err(_) => false,
                }
            }
            msg_type::STAT => {
                let channel = packet.payload.first().copied().unwrap_or(chn::CANFD_1);
                if !self.fw_stats.contains_key(&channel) {
                    return false;
                }
                self.emit_stat(Some(channel), packet.seq);
                true
            }
            msg_type::CFG_GET => {
                let channel = packet.payload.first().copied().unwrap_or(chn::CANFD_1);
                if !self.allowed(channel) {
                    return false;
                }
                let blob = self.config_info(channel).encode();
                self.reply(packet, msg_type::CFG_INFO, blob);
                true
            }
            msg_type::CFG_SET | msg_type::CFG_CALIBRATE => {
                let Ok(mut config) = CanFdConfig::decode(&packet.payload) else {
                    return false;
                };
                if !self.allowed(config.channel) {
                    return false;
                }
                let mut recommended = -1i8;
                if packet.msg_type == msg_type::CFG_CALIBRATE {
                    config.tdc_mode = bstp::tdc_mode::MANUAL;
                    config.tdc_offset = 0;
                    recommended = 0;
                }
                let channel = config.channel;
                self.configs.insert(channel, config.clone());
                let ack = ConfigAck {
                    status: 0,
                    tdc_mode: config.tdc_mode,
                    tdc_offset: config.tdc_offset,
                    sample_point: config.sample_point,
                    arb_kbps: config.arb_kbps,
                    data_kbps: config.data_kbps,
                    recommended,
                    ctrl_type: config.ctrl_type,
                    ctrl_mode: config.ctrl_mode,
                    filter_count: self
                        .hw_filters
                        .get(&channel)
                        .map(|table| table.len() as u8)
                        .unwrap_or(0),
                    opt_flags: config.opt_flags,
                    arb_nbcfg: config.arb_nbcfg,
                    data_nbcfg: config.data_nbcfg,
                    channel,
                };
                self.reply(packet, msg_type::CFG_ACK, ack.encode());
                true
            }
            msg_type::TX_FRAME => {
                let Ok(frames) = packet.frames() else {
                    return false;
                };
                let now_us = self.now_us();
                let accepted: Vec<Frame> = frames
                    .iter()
                    .filter(|frame| {
                        self.allowed(frame.chn)
                            && *self.bus_enabled.get(&frame.chn).unwrap_or(&false)
                    })
                    .map(|frame| Frame {
                        tx: true,
                        ts_us: now_us,
                        ..frame.clone()
                    })
                    .collect();
                self.extra.extend(accepted.iter().cloned());
                if packet.flags & HDR_FLAG_ACK_REQ != 0 {
                    let failed = frames.len() - accepted.len();
                    let first_error = frames
                        .iter()
                        .position(|frame| !*self.bus_enabled.get(&frame.chn).unwrap_or(&false))
                        .map(|index| index as u32)
                        .unwrap_or(0xFFFF_FFFF);
                    let ack = TxAck {
                        count_ok: accepted.len() as u8,
                        count_fail: failed as u8,
                        first_error,
                        status: u32::from(failed > 0),
                    };
                    self.reply(packet, msg_type::TX_ACK, ack.encode());
                }
                true
            }
            msg_type::FILTER_SET => {
                if packet.payload.len() < 4 {
                    return false;
                }
                let action = packet.payload[0];
                let target = packet.payload[1];
                let count = packet.payload[2] as usize;
                let channel = packet.payload[3];
                if !self.allowed(channel) {
                    return false;
                }
                if target != filter_target::HARDWARE {
                    return true;
                }
                let mut entries = Vec::with_capacity(count);
                for index in 0..count {
                    let offset = 4 + index * 12;
                    if packet.payload.len() < offset + 12 {
                        return false;
                    }
                    let can_id = u32::from_le_bytes([
                        packet.payload[offset],
                        packet.payload[offset + 1],
                        packet.payload[offset + 2],
                        packet.payload[offset + 3],
                    ]);
                    let mask = u32::from_le_bytes([
                        packet.payload[offset + 4],
                        packet.payload[offset + 5],
                        packet.payload[offset + 6],
                        packet.payload[offset + 7],
                    ]);
                    let flags = packet.payload[offset + 8];
                    entries.push(FilterEntry {
                        can_id,
                        mask,
                        extended: flags & 1 != 0,
                        rtr: flags & 2 != 0,
                        fd: flags & 4 != 0,
                    });
                }
                let table = self.hw_filters.entry(channel).or_default();
                match action {
                    filter_action::CLEAR => table.clear(),
                    filter_action::DELETE => {
                        let ids: HashSet<u32> = entries.iter().map(|entry| entry.can_id).collect();
                        table.retain(|entry| !ids.contains(&entry.can_id));
                    }
                    _ => table.extend(entries),
                }
                true
            }
            msg_type::E2E_SET => {
                if packet.payload.len() < 4 {
                    return false;
                }
                let count = packet.payload[0] as usize;
                let channel = packet.payload[1];
                if !self.allowed(channel) {
                    return false;
                }
                let mut table = Vec::with_capacity(count);
                for index in 0..count {
                    let offset = 4 + index * 16;
                    if packet.payload.len() < offset + 16 {
                        return false;
                    }
                    table.push(packet.payload[offset..offset + 16].to_vec());
                }
                self.e2e_tables.insert(channel, table);
                true
            }
            msg_type::CYC_SET => {
                let mut offset = 0usize;
                while offset + CYC_HDR_SIZE <= packet.payload.len() {
                    let period = u32::from_le_bytes([
                        packet.payload[offset],
                        packet.payload[offset + 1],
                        packet.payload[offset + 2],
                        packet.payload[offset + 3],
                    ]);
                    let slot_id = u16::from_le_bytes([
                        packet.payload[offset + 4],
                        packet.payload[offset + 5],
                    ]);
                    let e2e_cfg_idx = u16::from_le_bytes([
                        packet.payload[offset + 6],
                        packet.payload[offset + 7],
                    ]);
                    let precise = packet.payload[offset + 8] != 0;
                    let mode_flags = packet.payload[offset + 9];
                    let op = u16::from_le_bytes([
                        packet.payload[offset + 10],
                        packet.payload[offset + 11],
                    ]) as u8;
                    let Ok((frame, next)) = Frame::decode(&packet.payload, offset + CYC_HDR_SIZE)
                    else {
                        return false;
                    };
                    offset = next;
                    if !self.allowed(frame.chn) {
                        return false;
                    }
                    match op {
                        cyc_op::PAUSE => {
                            self.paused.insert(slot_id);
                        }
                        cyc_op::DELETE => {
                            self.paused.remove(&slot_id);
                            self.cyc_slots.remove(&slot_id);
                            self.phase.remove(&slot_id);
                        }
                        cyc_op::RESUME => {
                            self.paused.remove(&slot_id);
                        }
                        _ => {
                            self.paused.remove(&slot_id);
                            self.cyc_slots.insert(
                                slot_id,
                                CycSlot {
                                    slot_id,
                                    frame,
                                    period_us: period,
                                    e2e_cfg_idx,
                                    precise,
                                    mode_flags,
                                    op,
                                },
                            );
                        }
                    }
                }
                true
            }
            msg_type::CTRL => {
                if packet.payload.len() < 4 {
                    return false;
                }
                let command = packet.payload[0];
                let channel = packet.payload[1];
                let arg = u16::from_le_bytes([packet.payload[2], packet.payload[3]]);
                let scoped = matches!(command, ctrl::BUS_ON | ctrl::BUS_OFF | ctrl::RESET);
                if scoped && !self.allowed(channel) {
                    return false;
                }
                match command {
                    ctrl::BUS_ON | ctrl::BUS_OFF => {
                        let enabled = command == ctrl::BUS_ON;
                        self.bus_enabled.insert(channel, enabled);
                        if let Some(stat) = self.fw_stats.get_mut(&channel) {
                            stat.link_up = enabled;
                        }
                    }
                    ctrl::RESET => {
                        if let Some(old) = self.fw_stats.get(&channel).cloned() {
                            self.fw_stats.insert(
                                channel,
                                Stat {
                                    channel,
                                    clock_valid: old.clock_valid,
                                    link_up: old.link_up,
                                    wifi_up: old.wifi_up,
                                    wifi_power_dbm: old.wifi_power_dbm,
                                    tx_echo_drop: Some(0),
                                    rx_queue_drop: Some(0),
                                    rx_queue_depth: Some(0),
                                    tx_echo_queue_depth: Some(0),
                                    rx_overflow: Some(0),
                                    ..Stat::default()
                                },
                            );
                        }
                        self.extra.retain(|frame| frame.chn != channel);
                        let removed: Vec<u16> = self
                            .cyc_slots
                            .values()
                            .filter(|slot| slot.frame.chn == channel)
                            .map(|slot| slot.slot_id)
                            .collect();
                        for slot_id in removed {
                            self.cyc_slots.remove(&slot_id);
                            self.paused.remove(&slot_id);
                            self.phase.remove(&slot_id);
                        }
                    }
                    ctrl::WIFI_ON | ctrl::WIFI_OFF => {
                        let up = command == ctrl::WIFI_ON;
                        for stat in self.fw_stats.values_mut() {
                            stat.wifi_up = up;
                        }
                    }
                    ctrl::WIFI_POWER => {
                        let dbm = arg.clamp(2, 20) as u8;
                        for stat in self.fw_stats.values_mut() {
                            stat.wifi_power_dbm = dbm;
                        }
                    }
                    _ => {}
                }
                self.reply(packet, msg_type::CTRL_ACK, vec![command, 0]);
                self.emit_stat(if scoped { Some(channel) } else { None }, packet.seq);
                true
            }
            _ => true,
        }
    }
}

fn make_device_info(dual: bool) -> DeviceInfo {
    let modes = endpoint_mode::CLASSIC
        | endpoint_mode::FD
        | endpoint_mode::ISO
        | endpoint_mode::NON_ISO
        | endpoint_mode::BRS
        | endpoint_mode::LISTEN_ONLY
        | endpoint_mode::LOOPBACK;
    let mut endpoints = BTreeMap::new();
    for channel in 0..chn::ENDPOINT_COUNT as u8 {
        let present = channel == chn::CANFD_1 || (dual && channel == chn::CANFD_2);
        let is_fd = matches!(channel, chn::CANFD_1 | chn::CANFD_2);
        let is_eth = channel == chn::ETH;
        endpoints.insert(
            channel,
            EndpointInfo {
                endpoint_id: channel,
                bus_type: if is_eth {
                    endpoint_bus::ETHERNET
                } else {
                    endpoint_bus::CAN
                },
                present,
                mode_bits: if is_fd {
                    modes
                } else if is_eth {
                    0
                } else {
                    endpoint_mode::CLASSIC
                },
                max_arb_kbps: if is_eth { 0 } else { 1000 },
                max_data_kbps: if is_fd { 8000 } else { 0 },
                feature_bits: if present { 0x3F } else { 0 },
                label: bstp::channel_name(channel).to_string(),
            },
        );
    }
    DeviceInfo {
        tlv_version: 1,
        model: "BusSpy Mock".into(),
        hw_version: "BSP-HW-0.2.0".into(),
        hw_profile: if dual {
            "mock dual MCP CAN-FD".into()
        } else {
            "mock single CAN-FD".into()
        },
        serial: "MOCK00000001".into(),
        firmware: "0.4.5-mock".into(),
        power_policy: "no-sleep".into(),
        endpoints,
    }
}

pub struct MockTransport {
    inner: Mutex<Inner>,
}

impl MockTransport {
    pub fn new(frame_rate: u32, mode: CapabilityMode) -> Self {
        Self {
            inner: Mutex::new(Inner::new(mode, frame_rate)),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 用数据库里的报文替换默认流量（最多 40 条）。
    pub fn load_traffic(&self, traffic: Vec<Traffic>) {
        let mut inner = self.inner();
        let limit = traffic.len().min(40);
        if limit > 0 {
            inner.traffic = traffic[..limit].to_vec();
        }
    }
}

impl Transport for MockTransport {
    fn open(&mut self) -> Result<(), String> {
        let mut inner = self.inner();
        inner.reset_clock();
        inner.inbox.clear();
        Ok(())
    }

    fn close(&mut self) {}

    fn send(&mut self, packet: &Packet) -> bool {
        self.inner().handle(packet)
    }

    fn recv(&mut self, timeout: Duration) -> Vec<Packet> {
        {
            let inner = self.inner();
            if inner.inbox.is_empty() {
                drop(inner);
                // 真实链路没数据时也会阻塞到超时，模拟层保持同样的节奏
                thread::sleep(timeout.min(Duration::from_millis(20)));
            }
        }
        let mut inner = self.inner();
        inner.generate();
        inner.inbox.drain(..).collect()
    }

    fn description(&self) -> String {
        let inner = self.inner();
        if inner.mode == CapabilityMode::Legacy {
            "Mock CAN-FD".to_string()
        } else {
            "Mock dual CAN-FD".to_string()
        }
    }

    fn bad_packets(&self) -> u64 {
        0
    }

    fn version_error(&self) -> Option<u8> {
        None
    }
}
