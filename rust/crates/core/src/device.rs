//! ESP32-BusSpyTool 设备会话：收发、周期槽、状态轮询、帧分发。
//!
//! 线程模型：一个 IO 线程独占传输层（读 + 写 + 1 Hz 状态轮询），
//! 调用方通过命令通道发包、通过一次性通道等回包。帧监听在 IO 线程里回调，
//! 界面侧应把帧放进缓冲或通道，不要在回调里直接碰控件。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::bstp::{
    self, chn, ctrl, ctrl_mode, cyc_op, endpoint_bus, endpoint_feature, endpoint_mode,
    filter_action, filter_target, hello_flags, msg_type, CanFdConfig, CfgInfo, ConfigAck, CycSlot,
    DeviceInfo, E2EEntry, EndpointInfo, FilterEntry, Frame, Packet, Stat, TxAck, CYC_FLAG_E2E_MASK,
    CYC_FLAG_NO_COMPENSATION, HDR_FLAG_ACK_REQ,
};
use crate::transport::{SerialTransport, Transport, UdpTransport};

/// 上位机侧统计。与固件 STAT 分开 —— 两边对不上本身就是有用的信号。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    pub rx_frames: u64,
    pub tx_frames: u64,
    pub rx_packets: u64,
    pub bad_packets: u64,
    pub seq_gaps: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySource {
    /// 设备应答了 GET_DEVICE_INFO（已确认）
    Device,
    /// 老固件没有该特性，只启用已验证的单路 CAN-FD 1，标记为未确认
    Legacy,
    /// 声明了特性但没有有效应答，仅诊断，发送与配置必须保持禁用
    Unknown,
}

#[derive(Debug, Clone)]
pub struct DeviceCapabilities {
    pub source: CapabilitySource,
    pub confirmed: bool,
    pub info: Option<DeviceInfo>,
}

impl Default for DeviceCapabilities {
    fn default() -> Self {
        Self {
            source: CapabilitySource::Unknown,
            confirmed: false,
            info: None,
        }
    }
}

impl DeviceCapabilities {
    pub fn present_endpoints(&self) -> Vec<EndpointInfo> {
        self.info
            .as_ref()
            .map(|info| info.present_endpoints().into_iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn available_channels(&self) -> Vec<u8> {
        match self.source {
            CapabilitySource::Legacy => vec![chn::CANFD_1],
            CapabilitySource::Device => self
                .present_endpoints()
                .iter()
                .map(|endpoint| endpoint.endpoint_id)
                .collect(),
            CapabilitySource::Unknown => Vec::new(),
        }
    }

    pub fn is_present(&self, channel: u8) -> bool {
        match self.source {
            CapabilitySource::Legacy => channel == chn::CANFD_1,
            CapabilitySource::Device => self
                .info
                .as_ref()
                .and_then(|info| info.endpoint(channel))
                .map(|endpoint| endpoint.present)
                .unwrap_or(false),
            CapabilitySource::Unknown => false,
        }
    }

    pub fn is_can(&self, channel: u8) -> bool {
        match self.source {
            CapabilitySource::Legacy => channel == chn::CANFD_1,
            CapabilitySource::Device => self
                .info
                .as_ref()
                .and_then(|info| info.endpoint(channel))
                .map(|endpoint| endpoint.present && endpoint.bus_type == endpoint_bus::CAN)
                .unwrap_or(false),
            CapabilitySource::Unknown => false,
        }
    }

    /// Unknown 与未装配端点永远不是合法的写入目标。
    pub fn can_tx(&self, channel: u8) -> bool {
        self.source != CapabilitySource::Unknown && self.is_can(channel)
    }

    pub fn can_configure(&self, channel: u8) -> bool {
        self.can_tx(channel)
    }

    pub fn supports_e2e_mask(&self, channel: u8) -> bool {
        match self.source {
            CapabilitySource::Legacy => false,
            CapabilitySource::Device => self
                .info
                .as_ref()
                .and_then(|info| info.endpoint(channel))
                .map(|endpoint| {
                    endpoint.present && endpoint.feature_bits & endpoint_feature::E2E_MASK != 0
                })
                .unwrap_or(false),
            CapabilitySource::Unknown => false,
        }
    }

    pub fn label(&self, channel: u8) -> String {
        if let Some(endpoint) = self.info.as_ref().and_then(|info| info.endpoint(channel)) {
            if !endpoint.label.is_empty() {
                return endpoint.label.clone();
            }
        }
        bstp::channel_name(channel).to_string()
    }

    pub fn hardware_text(&self) -> String {
        self.info
            .as_ref()
            .map(|info| info.hw_version.clone())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "-".to_string())
    }

    pub fn power_policy_text(&self) -> &'static str {
        match self.info.as_ref().map(|info| info.power_policy.as_str()) {
            Some("auto-sleep") => "自动深睡",
            Some("no-sleep") => "免深睡",
            _ => "电源策略未知",
        }
    }

    pub fn source_text(&self) -> &'static str {
        match self.source {
            CapabilitySource::Device => "设备确认",
            CapabilitySource::Legacy => "兼容模式（未由设备确认）",
            CapabilitySource::Unknown => "未知 profile（仅诊断）",
        }
    }
}

/// 一次请求的应答。类型与 BSTP 的应答包一一对应。
#[derive(Debug, Clone)]
pub enum Response {
    Hello(Vec<u8>),
    Ctrl(u8, u8),
    ConfigAck(ConfigAck),
    CfgInfo(CfgInfo),
    DeviceInfo(DeviceInfo),
    TxAck(TxAck),
}

/// 一次在途的 TDC 校准。丢句柄即放弃等待，序号随即归还。
pub struct TdcCalibration {
    seq: u16,
    rx: Receiver<Response>,
    shared: Arc<Shared>,
}

impl TdcCalibration {
    /// `None` = 还在等；`Some(None)` = 失败/超时；`Some(Some(ack))` = 拿到结果。
    pub fn poll(&self) -> Option<Option<ConfigAck>> {
        match self.rx.try_recv() {
            Ok(Response::ConfigAck(ack)) => Some(Some(ack)),
            Ok(_) => Some(None),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl Drop for TdcCalibration {
    fn drop(&mut self) {
        self.shared.release_seq(self.seq);
    }
}

type FrameListener = Arc<dyn Fn(&[Frame]) + Send + Sync>;
type StatListener = Arc<dyn Fn(&Stat) + Send + Sync>;
type ConfigListener = Arc<dyn Fn(&ConfigAck) + Send + Sync>;
type CfgInfoListener = Arc<dyn Fn(&CfgInfo) + Send + Sync>;
type DeviceInfoListener = Arc<dyn Fn(&DeviceInfo) + Send + Sync>;

#[derive(Default)]
struct Listeners {
    frames: Vec<FrameListener>,
    stats: Vec<StatListener>,
    configs: Vec<ConfigListener>,
    cfg_infos: Vec<CfgInfoListener>,
    device_infos: Vec<DeviceInfoListener>,
}

struct Pending {
    kind: u8,
    channel: Option<u8>,
    command: Option<u8>,
    expires: Option<Instant>,
    generation: u64,
    tx: Option<Sender<Response>>,
}

struct SeqState {
    seq: u16,
    reserved: HashSet<u16>,
    pending: HashMap<u16, Pending>,
    stale: HashMap<u16, Instant>,
}

#[derive(Default)]
struct WaitState {
    frames: Vec<Frame>,
    id: Option<u32>,
    ext: Option<bool>,
    channel: Option<u8>,
    event: bool,
}

struct State {
    connected: bool,
    generation: u64,
    counters: Counters,
    /// 分发阶段解析失败累加；与链路层 bad_packets 分开记，避免被覆盖。
    local_bad_packets: u64,
    link_bad_packets: u64,
    link_version_error: Option<u8>,
    channel_counters: HashMap<u8, Counters>,
    stats_by_channel: HashMap<u8, Stat>,
    stat_received_at: HashMap<u8, Instant>,
    rates_by_channel: HashMap<u8, (f64, f64)>,
    rate_baselines: HashMap<u8, Stat>,
    capabilities: DeviceCapabilities,
    device_info: Option<DeviceInfo>,
    cfg_info: Option<CfgInfo>,
    configs_by_channel: HashMap<u8, CfgInfo>,
    config_acks_by_channel: HashMap<u8, ConfigAck>,
    cyc_slots: BTreeMap<u16, CycSlot>,
    /// 已在固件侧释放、仅保留配置等待恢复的槽位。
    paused_cyc: HashSet<u16>,
    next_slot: u16,
    sw_filters: HashMap<u8, Vec<FilterEntry>>,
    filtered_frames: u64,
    rx_seq_capable: bool,
    tx_echo_capable: bool,
    device_info_capable: bool,
    firmware_version: Option<String>,
    last_ctrl_ack: Option<(u8, u8)>,
    last_rx_seq: Option<u16>,
    stat: Stat,
    rx_fps: f64,
    tx_fps: f64,
}

impl State {
    fn new() -> Self {
        let mut stats_by_channel = HashMap::new();
        stats_by_channel.insert(chn::CANFD_1, Stat::default());
        let mut channel_counters = HashMap::new();
        channel_counters.insert(chn::CANFD_1, Counters::default());
        Self {
            connected: false,
            generation: 0,
            counters: Counters::default(),
            local_bad_packets: 0,
            link_bad_packets: 0,
            link_version_error: None,
            channel_counters,
            stats_by_channel,
            stat_received_at: HashMap::new(),
            rates_by_channel: HashMap::new(),
            rate_baselines: HashMap::new(),
            capabilities: DeviceCapabilities::default(),
            device_info: None,
            cfg_info: None,
            configs_by_channel: HashMap::new(),
            config_acks_by_channel: HashMap::new(),
            cyc_slots: BTreeMap::new(),
            paused_cyc: HashSet::new(),
            next_slot: 0,
            sw_filters: HashMap::new(),
            filtered_frames: 0,
            rx_seq_capable: false,
            tx_echo_capable: false,
            device_info_capable: false,
            firmware_version: None,
            last_ctrl_ack: None,
            last_rx_seq: None,
            stat: Stat::default(),
            rx_fps: 0.0,
            tx_fps: 0.0,
        }
    }

    fn sync_bad_packets(&mut self) {
        self.counters.bad_packets = self.link_bad_packets + self.local_bad_packets;
    }
}

struct Shared {
    state: Mutex<State>,
    seq: Mutex<SeqState>,
    listeners: Mutex<Listeners>,
    wait: Mutex<WaitState>,
    wait_signal: Condvar,
    stop: AtomicBool,
    error: Mutex<Option<String>>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seq(&self) -> MutexGuard<'_, SeqState> {
        self.seq.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take_seq_locked(seq: &mut SeqState) -> u16 {
        let now = Instant::now();
        let expired: Vec<u16> = seq
            .stale
            .iter()
            .filter(|(_, until)| **until <= now)
            .map(|(key, _)| *key)
            .collect();
        for key in expired {
            seq.stale.remove(&key);
            seq.reserved.remove(&key);
        }
        let expired: Vec<u16> = seq
            .pending
            .iter()
            .filter(|(_, pending)| pending.expires.map(|at| at <= now).unwrap_or(false))
            .map(|(key, _)| *key)
            .collect();
        for key in expired {
            seq.pending.remove(&key);
            if !seq.stale.contains_key(&key) {
                seq.reserved.remove(&key);
            }
        }
        for _ in 0..0x10000 {
            seq.seq = seq.seq.wrapping_add(1);
            if !seq.reserved.contains(&seq.seq) {
                return seq.seq;
            }
        }
        seq.seq
    }

    fn new_pending(
        &self,
        kind: u8,
        channel: Option<u8>,
        command: Option<u8>,
        expires: Option<Instant>,
        tx: Option<Sender<Response>>,
    ) -> u16 {
        let mut seq = self.seq();
        let value = Self::take_seq_locked(&mut seq);
        let generation = self.state().generation;
        seq.reserved.insert(value);
        seq.pending.insert(
            value,
            Pending {
                kind,
                channel,
                command,
                expires,
                generation,
                tx,
            },
        );
        value
    }

    fn release_seq(&self, value: u16) {
        let mut seq = self.seq();
        seq.pending.remove(&value);
        if !seq.stale.contains_key(&value) {
            seq.reserved.remove(&value);
        }
    }

    fn invalidate_pending(&self) {
        let now = Instant::now();
        let mut seq = self.seq();
        let keys: Vec<(u16, Option<Instant>)> = seq
            .pending
            .iter()
            .map(|(key, pending)| (*key, pending.expires))
            .collect();
        for (key, expires) in keys {
            seq.stale
                .insert(key, expires.unwrap_or(now + Duration::from_secs(60)));
        }
        seq.pending.clear();
    }

    /// 匹配应答并唤醒等待方。返回命中 pending 的通道，供调用方修正应答里的通道字段。
    fn accept_reply(
        &self,
        packet: &Packet,
        response: Response,
        command: Option<u8>,
    ) -> Option<Option<u8>> {
        let mut seq = self.seq();
        let now = Instant::now();
        if let Some(until) = seq.stale.get(&packet.seq).copied() {
            if until > now {
                return None;
            }
            seq.stale.remove(&packet.seq);
            seq.reserved.remove(&packet.seq);
        }
        let generation = self.state().generation;
        let pending = seq.pending.get(&packet.seq)?;
        if pending.kind != packet.msg_type
            || pending.generation != generation
            || pending.tx.is_none()
            || pending.expires.map(|at| at <= now).unwrap_or(false)
        {
            return None;
        }
        if let (Some(expected), Some(actual)) = (pending.command, command) {
            if expected != actual {
                return None;
            }
        }
        let channel = pending.channel;
        if let Some(tx) = pending.tx.as_ref() {
            // 没有人等（如 fire-and-forget 的控制命令）时发送失败是预期的
            let _ = tx.send(response);
        }
        Some(channel)
    }

    fn endpoint_allowed(&self, channel: u8) -> bool {
        self.state().capabilities.can_tx(channel)
    }

    fn note_bad_packet(&self) {
        let mut state = self.state();
        state.local_bad_packets += 1;
        state.sync_bad_packets();
    }

    fn dispatch(self: &Arc<Self>, packet: Packet) {
        {
            let mut state = self.state();
            state.counters.rx_packets += 1;
        }
        match packet.msg_type {
            msg_type::RX_FRAME => self.dispatch_rx(packet),
            msg_type::STAT => self.dispatch_stat(packet),
            msg_type::HELLO_ACK => self.dispatch_hello(packet),
            msg_type::CTRL_ACK => self.dispatch_ctrl_ack(packet),
            msg_type::CFG_ACK => self.dispatch_cfg_ack(packet),
            msg_type::DEVICE_INFO => self.dispatch_device_info(packet),
            msg_type::CFG_INFO => self.dispatch_cfg_info(packet),
            msg_type::TX_ACK => {
                let Ok(ack) = TxAck::decode(&packet.payload) else {
                    self.note_bad_packet();
                    return;
                };
                self.accept_reply(&packet, Response::TxAck(ack), None);
            }
            msg_type::ERROR => {
                let preview: Vec<u8> = packet.payload.iter().copied().take(120).collect();
                eprintln!("设备报错: {preview:?}");
            }
            _ => {}
        }
    }

    fn dispatch_rx(self: &Arc<Self>, packet: Packet) {
        self.track_seq(packet.seq);
        let Ok(frames) = packet.frames() else {
            self.note_bad_packet();
            return;
        };
        let mut delivered: Vec<Frame> = Vec::with_capacity(frames.len());
        {
            let mut state = self.state();
            let rx_count = frames.iter().filter(|frame| !frame.tx).count() as u64;
            let tx_count = frames.len() as u64 - rx_count;
            state.counters.rx_frames += rx_count;
            if state.tx_echo_capable {
                state.counters.tx_frames += tx_count;
            }
            let mut channels: Vec<u8> = frames.iter().map(|frame| frame.chn).collect();
            channels.sort_unstable();
            channels.dedup();
            for channel in channels {
                state
                    .channel_counters
                    .entry(channel)
                    .or_default()
                    .rx_packets += 1;
            }
            let tx_echo = state.tx_echo_capable;
            for frame in &frames {
                let passes = passes_filter(frame, state.sw_filters.get(&frame.chn));
                {
                    let counters = state.channel_counters.entry(frame.chn).or_default();
                    if !frame.tx {
                        counters.rx_frames += 1;
                    } else if tx_echo {
                        counters.tx_frames += 1;
                    }
                }
                if !frame.tx && !passes {
                    state.filtered_frames += 1;
                    continue;
                }
                delivered.push(frame.clone());
            }
        }
        for frame in &delivered {
            if !frame.tx {
                self.buffer_wait_frame(frame);
            }
        }
        let listeners: Vec<FrameListener> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames
            .clone();
        for callback in listeners {
            callback(&delivered);
        }
    }

    fn track_seq(&self, seq: u16) {
        let mut state = self.state();
        // 老固件把 seq 写死为 0，只有声明了 RX_SEQ 的固件才做丢包检测
        if !state.rx_seq_capable {
            return;
        }
        if let Some(last) = state.last_rx_seq {
            let expected = last.wrapping_add(1);
            if seq != expected {
                state.counters.seq_gaps += 1;
            }
        }
        state.last_rx_seq = Some(seq);
    }

    fn dispatch_stat(self: &Arc<Self>, packet: Packet) {
        let Ok(stat) = Stat::decode(&packet.payload) else {
            self.note_bad_packet();
            return;
        };
        let channel = stat.channel;
        {
            // 不能按 uptime 回退丢包：设备重启后 uptime 归零，那样会把之后所有 STAT 永久丢掉，
            // 统计页再也刷不出来。重启由 update_rates 把速率归零来体现。
            let mut state = self.state();
            update_rates(&mut state, &stat);
            state.stats_by_channel.insert(channel, stat.clone());
            state.stat_received_at.insert(channel, Instant::now());
            if channel == chn::CANFD_1 {
                state.stat = stat.clone();
            }
        }
        let listeners: Vec<StatListener> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stats
            .clone();
        for callback in listeners {
            callback(&stat);
        }
    }

    fn dispatch_hello(&self, packet: Packet) {
        let payload = &packet.payload;
        {
            let mut state = self.state();
            state.rx_seq_capable = payload.len() >= 2 && payload[1] & hello_flags::RX_SEQ != 0;
            state.tx_echo_capable = payload.len() >= 2 && payload[1] & hello_flags::TX_ECHO != 0;
            state.device_info_capable =
                payload.len() >= 2 && payload[1] & hello_flags::DEVICE_INFO != 0;
            if payload.len() > 4 {
                let raw: Vec<u8> = payload[4..]
                    .iter()
                    .copied()
                    .take_while(|byte| *byte != 0)
                    .collect();
                if !raw.is_empty() {
                    state.firmware_version = Some(String::from_utf8_lossy(&raw).into_owned());
                }
            }
        }
        self.accept_reply(&packet, Response::Hello(payload.clone()), None);
    }

    fn dispatch_ctrl_ack(&self, packet: Packet) {
        if packet.payload.len() < 2 {
            return;
        }
        let command = packet.payload[0];
        let status = packet.payload[1];
        self.state().last_ctrl_ack = Some((command, status));
        let Some(channel) =
            self.accept_reply(&packet, Response::Ctrl(command, status), Some(command))
        else {
            return;
        };
        self.release_seq(packet.seq);
        if status != 0 {
            eprintln!("设备控制命令 {command} 失败: status={status}");
        } else if command == ctrl::RESET {
            self.reset_channel_state(channel.unwrap_or(chn::CANFD_1));
            // 双端点共用包序号流：单通道复位不能清掉另一个端口的基线
            let mut state = self.state();
            if state.capabilities.source == CapabilitySource::Legacy {
                state.last_rx_seq = None;
            }
        }
    }

    fn dispatch_cfg_ack(self: &Arc<Self>, packet: Packet) {
        let Ok(mut ack) = ConfigAck::decode(&packet.payload) else {
            self.note_bad_packet();
            return;
        };
        let Some(channel) = self.accept_reply(&packet, Response::ConfigAck(ack.clone()), None)
        else {
            return;
        };
        // 老固件的保留字节是 0：通道以请求为准
        if let Some(channel) = channel {
            ack.channel = channel;
        }
        self.state()
            .config_acks_by_channel
            .insert(ack.channel, ack.clone());
        let listeners: Vec<ConfigListener> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .configs
            .clone();
        for callback in listeners {
            callback(&ack);
        }
    }

    fn dispatch_device_info(self: &Arc<Self>, packet: Packet) {
        let Ok(info) = DeviceInfo::decode(&packet.payload) else {
            self.note_bad_packet();
            return;
        };
        self.state().device_info = Some(info.clone());
        self.accept_reply(&packet, Response::DeviceInfo(info.clone()), None);
        let listeners: Vec<DeviceInfoListener> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .device_infos
            .clone();
        for callback in listeners {
            callback(&info);
        }
    }

    fn dispatch_cfg_info(self: &Arc<Self>, packet: Packet) {
        let Ok(mut info) = CfgInfo::decode(&packet.payload) else {
            self.note_bad_packet();
            return;
        };
        let Some(channel) = self.accept_reply(&packet, Response::CfgInfo(info.clone()), None)
        else {
            return;
        };
        if let Some(channel) = channel {
            info.channel = channel;
        }
        {
            let mut state = self.state();
            state.configs_by_channel.insert(info.channel, info.clone());
            if info.channel == chn::CANFD_1 {
                state.cfg_info = Some(info.clone());
            }
        }
        let listeners: Vec<CfgInfoListener> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cfg_infos
            .clone();
        for callback in listeners {
            callback(&info);
        }
    }

    fn reset_channel_state(&self, channel: u8) {
        let mut state = self.state();
        let removed: Vec<u16> = state
            .cyc_slots
            .iter()
            .filter(|(_, slot)| slot.frame.chn == channel)
            .map(|(slot_id, _)| *slot_id)
            .collect();
        for slot_id in removed {
            state.cyc_slots.remove(&slot_id);
            state.paused_cyc.remove(&slot_id);
        }
        let previous = state
            .channel_counters
            .get(&channel)
            .cloned()
            .unwrap_or_default();
        state.counters.rx_frames = state.counters.rx_frames.saturating_sub(previous.rx_frames);
        state.counters.tx_frames = state.counters.tx_frames.saturating_sub(previous.tx_frames);
        state.channel_counters.insert(channel, Counters::default());
        let old = state
            .stats_by_channel
            .get(&channel)
            .cloned()
            .unwrap_or_default();
        state.stats_by_channel.insert(
            channel,
            Stat {
                channel,
                link_up: old.link_up,
                wifi_up: old.wifi_up,
                wifi_power_dbm: old.wifi_power_dbm,
                clock_valid: old.clock_valid,
                ..Stat::default()
            },
        );
        state.rate_baselines.remove(&channel);
        state.rates_by_channel.insert(channel, (0.0, 0.0));
        if channel == chn::CANFD_1 {
            let refreshed = state
                .stats_by_channel
                .get(&channel)
                .cloned()
                .unwrap_or_default();
            state.stat = refreshed;
            state.rx_fps = 0.0;
            state.tx_fps = 0.0;
        }
    }

    fn buffer_wait_frame(&self, frame: &Frame) {
        let mut wait = self.wait.lock().unwrap_or_else(|e| e.into_inner());
        if wait.event {
            return;
        }
        if let Some(id) = wait.id {
            if frame.can_id != id {
                return;
            }
        }
        if let Some(ext) = wait.ext {
            if frame.ide != ext {
                return;
            }
        }
        if let Some(channel) = wait.channel {
            if frame.chn != channel {
                return;
            }
        }
        wait.frames.push(frame.clone());
        wait.event = true;
        self.wait_signal.notify_all();
    }
}

fn update_rates(state: &mut State, stat: &Stat) {
    let previous = state.rate_baselines.get(&stat.channel).cloned();
    let mut rates = state
        .rates_by_channel
        .get(&stat.channel)
        .copied()
        .unwrap_or((0.0, 0.0));
    match previous {
        None => rates = (0.0, 0.0),
        Some(previous) if stat.uptime_us < previous.uptime_us => rates = (0.0, 0.0),
        Some(previous)
            if stat.rx_frames < previous.rx_frames || stat.tx_frames < previous.tx_frames =>
        {
            rates = (0.0, 0.0)
        }
        Some(previous) if stat.uptime_us > previous.uptime_us => {
            let elapsed = (stat.uptime_us - previous.uptime_us) as f64 / 1_000_000.0;
            rates = (
                (stat.rx_frames - previous.rx_frames) as f64 / elapsed,
                (stat.tx_frames - previous.tx_frames) as f64 / elapsed,
            );
        }
        Some(_) => {}
    }
    state.rate_baselines.insert(stat.channel, stat.clone());
    state.rates_by_channel.insert(stat.channel, rates);
    if stat.channel == chn::CANFD_1 {
        state.rx_fps = rates.0;
        state.tx_fps = rates.1;
    }
}

fn passes_filter(frame: &Frame, entries: Option<&Vec<FilterEntry>>) -> bool {
    let Some(entries) = entries else {
        return true;
    };
    if entries.is_empty() {
        return true;
    }
    for entry in entries {
        if entry.pass_all() {
            return true;
        }
        if (frame.can_id & entry.mask) != (entry.can_id & entry.mask) {
            continue;
        }
        if entry.extended != frame.ide {
            continue;
        }
        if entry.rtr && !frame.rtr {
            continue;
        }
        if entry.fd && !frame.fd {
            continue;
        }
        return true;
    }
    false
}

enum IoCommand {
    Send(Packet, Option<Sender<bool>>),
    Shutdown,
}

/// 连接方式。保留规格才能在断开后重连。
enum Link {
    Usb { port: String, baudrate: u32 },
    Udp { host: String, port: u16 },
    Custom(Option<Box<dyn Transport>>),
}

impl Link {
    fn build(&mut self) -> Result<Box<dyn Transport>, String> {
        match self {
            Link::Usb { port, baudrate } => Ok(Box::new(SerialTransport::new(port, *baudrate))),
            Link::Udp { host, port } => Ok(Box::new(UdpTransport::new(host, *port, None))),
            Link::Custom(slot) => slot
                .take()
                .ok_or_else(|| "自定义传输层已用完，无法重连".to_string()),
        }
    }

    fn description(&self) -> String {
        match self {
            Link::Usb { port, .. } => format!("USB {port}"),
            Link::Udp { host, port } => format!("UDP {host}:{port}"),
            Link::Custom(slot) => slot
                .as_ref()
                .map(|transport| transport.description())
                .unwrap_or_else(|| "自定义链路".to_string()),
        }
    }
}

pub struct Device {
    shared: Arc<Shared>,
    link: Link,
    out_tx: Option<Sender<IoCommand>>,
    io_thread: Option<JoinHandle<()>>,
}

impl Device {
    pub fn over_usb(port: &str, baudrate: u32) -> Self {
        Self::with_link(Link::Usb {
            port: port.to_string(),
            baudrate,
        })
    }

    pub fn over_udp(host: &str, port: u16) -> Self {
        Self::with_link(Link::Udp {
            host: host.to_string(),
            port,
        })
    }

    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self::with_link(Link::Custom(Some(transport)))
    }

    fn with_link(link: Link) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State::new()),
                seq: Mutex::new(SeqState {
                    seq: 0,
                    reserved: HashSet::new(),
                    pending: HashMap::new(),
                    stale: HashMap::new(),
                }),
                listeners: Mutex::new(Listeners::default()),
                wait: Mutex::new(WaitState::default()),
                wait_signal: Condvar::new(),
                stop: AtomicBool::new(false),
                error: Mutex::new(None),
            }),
            link,
            out_tx: None,
            io_thread: None,
        }
    }

    pub fn description(&self) -> String {
        self.link.description()
    }

    pub fn is_connected(&self) -> bool {
        self.shared.state().connected
    }

    // ---------- 生命周期 ----------

    pub fn connect(&mut self) -> Result<(), String> {
        if self.is_connected() {
            return Ok(());
        }
        let mut transport = self.link.build()?;
        transport.open()?;

        {
            let mut state = self.shared.state();
            state.generation += 1;
            state.connected = true;
            state.local_bad_packets = 0;
            state.link_bad_packets = 0;
            state.link_version_error = None;
            state.rx_seq_capable = false;
            state.tx_echo_capable = false;
            state.device_info_capable = false;
            state.device_info = None;
            state.capabilities = DeviceCapabilities::default();
            state.last_ctrl_ack = None;
            state.rate_baselines.clear();
            state.rates_by_channel.clear();
            state.stats_by_channel.clear();
            state.stat_received_at.clear();
            state.stat = Stat::default();
            state.stats_by_channel.insert(chn::CANFD_1, Stat::default());
            state.rx_fps = 0.0;
            state.tx_fps = 0.0;
            state.last_rx_seq = None;
        }
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.invalidate_pending();

        let (out_tx, out_rx) = channel();
        self.out_tx = Some(out_tx);
        let shared = Arc::clone(&self.shared);
        self.io_thread = Some(thread::spawn(move || io_loop(transport, shared, out_rx)));

        if self
            .request_with(
                msg_type::HELLO_ACK,
                Duration::from_millis(1500),
                None,
                None,
                |seq| Packet::new(msg_type::HELLO, seq, 0, Vec::new()),
            )
            .is_none()
        {
            let version = self.shared.state().link_version_error;
            self.teardown();
            return Err(match version {
                Some(version) => format!(
                    "协议主版本不兼容：设备 BSTP v{version}，本程序 v{}（{}）",
                    bstp::VERSION,
                    self.link.description()
                ),
                None => format!("设备未响应 HELLO：{}", self.link.description()),
            });
        }
        self.resolve_capabilities();
        Ok(())
    }

    fn teardown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(tx) = self.out_tx.take() {
            let _ = tx.send(IoCommand::Shutdown);
        }
        if let Some(handle) = self.io_thread.take() {
            let _ = handle.join();
        }
        self.shared.state().connected = false;
        self.shared.invalidate_pending();
    }

    pub fn disconnect(&mut self) {
        if !self.is_connected() {
            return;
        }
        self.teardown();
    }

    fn resolve_capabilities(&self) {
        let capable = self.shared.state().device_info_capable;
        if !capable {
            let mut info = DeviceInfo {
                model: "BusSpy (legacy)".into(),
                hw_profile: "legacy single CAN-FD profile".into(),
                ..DeviceInfo::default()
            };
            info.endpoints.insert(
                chn::CANFD_1,
                EndpointInfo {
                    endpoint_id: chn::CANFD_1,
                    bus_type: endpoint_bus::CAN,
                    present: true,
                    mode_bits: endpoint_mode::CLASSIC | endpoint_mode::FD | endpoint_mode::BRS,
                    max_arb_kbps: 1000,
                    max_data_kbps: 8000,
                    feature_bits: endpoint_feature::HW_FILTER | endpoint_feature::TIMESTAMP,
                    label: bstp::channel_name(chn::CANFD_1).to_string(),
                },
            );
            let mut state = self.shared.state();
            state.capabilities = DeviceCapabilities {
                source: CapabilitySource::Legacy,
                confirmed: false,
                info: Some(info),
            };
            return;
        }
        let info = self.get_device_info(Duration::from_millis(1000));
        let mut state = self.shared.state();
        match info {
            None => {
                state.capabilities = DeviceCapabilities::default();
            }
            Some(info) => {
                state.device_info = Some(info.clone());
                let capabilities = DeviceCapabilities {
                    source: CapabilitySource::Device,
                    confirmed: true,
                    info: Some(info),
                };
                for channel in capabilities.available_channels() {
                    if capabilities.is_can(channel) {
                        state.channel_counters.entry(channel).or_default();
                        state
                            .stats_by_channel
                            .entry(channel)
                            .or_insert_with(|| Stat {
                                channel,
                                ..Stat::default()
                            });
                        state.rates_by_channel.entry(channel).or_insert((0.0, 0.0));
                    }
                }
                state.capabilities = capabilities;
            }
        }
    }

    // ---------- 订阅 ----------

    pub fn add_frame_listener<F>(&self, callback: F)
    where
        F: Fn(&[Frame]) + Send + Sync + 'static,
    {
        self.shared
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames
            .push(Arc::new(callback));
    }

    pub fn add_stat_listener<F>(&self, callback: F)
    where
        F: Fn(&Stat) + Send + Sync + 'static,
    {
        self.shared
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stats
            .push(Arc::new(callback));
    }

    pub fn add_config_listener<F>(&self, callback: F)
    where
        F: Fn(&ConfigAck) + Send + Sync + 'static,
    {
        self.shared
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .configs
            .push(Arc::new(callback));
    }

    pub fn add_cfg_info_listener<F>(&self, callback: F)
    where
        F: Fn(&CfgInfo) + Send + Sync + 'static,
    {
        self.shared
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cfg_infos
            .push(Arc::new(callback));
    }

    pub fn add_device_info_listener<F>(&self, callback: F)
    where
        F: Fn(&DeviceInfo) + Send + Sync + 'static,
    {
        self.shared
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .device_infos
            .push(Arc::new(callback));
    }

    // ---------- 收发原语 ----------

    fn send_packet(&self, packet: Packet) -> bool {
        // 固件对超长包整包静默丢弃，这里宁可报错也不能让它悄悄丢帧。
        if packet.payload.len() > bstp::DEVICE_MAX_PAYLOAD {
            let mut slot = self.shared.error.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(format!(
                "下发包 0x{:02X} 的负载 {} 字节超过固件上限 {} 字节，已拒绝发送",
                packet.msg_type,
                packet.payload.len(),
                bstp::DEVICE_MAX_PAYLOAD
            ));
            return false;
        }
        let Some(tx) = self.out_tx.as_ref() else {
            return false;
        };
        let (reply_tx, reply_rx) = channel();
        if tx.send(IoCommand::Send(packet, Some(reply_tx))).is_err() {
            return false;
        }
        reply_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or(false)
    }

    fn request_with<F>(
        &self,
        reply: u8,
        timeout: Duration,
        channel: Option<u8>,
        command: Option<u8>,
        make: F,
    ) -> Option<Response>
    where
        F: FnOnce(u16) -> Packet,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let seq = self.shared.new_pending(
            reply,
            channel,
            command,
            Some(Instant::now() + timeout),
            Some(tx),
        );
        if !self.send_packet(make(seq)) {
            self.shared.release_seq(seq);
            return None;
        }
        let response = rx.recv_timeout(timeout).ok();
        self.shared.release_seq(seq);
        response
    }

    fn take_seq(&self) -> u16 {
        let mut seq = self.shared.seq();
        Shared::take_seq_locked(&mut seq)
    }

    /// 取走并清空最近一次下发被拒的原因（例如负载超过固件上限）。
    pub fn take_last_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    fn set_error(&self, text: impl Into<String>) {
        *self.shared.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.into());
    }

    fn clear_error(&self) {
        *self.shared.error.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    // ---------- CAN-FD / TDC 配置 ----------

    pub fn set_canfd_config(&self, config: &CanFdConfig, timeout: Duration) -> Option<ConfigAck> {
        if !self.shared.endpoint_allowed(config.channel) {
            return None;
        }
        let payload = config.encode();
        match self.request_with(
            msg_type::CFG_ACK,
            timeout,
            Some(config.channel),
            None,
            |seq| Packet::new(msg_type::CFG_SET, seq, 0, payload),
        ) {
            Some(Response::ConfigAck(ack)) => Some(ack),
            _ => None,
        }
    }

    pub fn set_config(&self, config: &CanFdConfig, timeout: Duration) -> Option<ConfigAck> {
        self.set_canfd_config(config, timeout)
    }

    /// 让固件扫 TDC 偏移并返回建议值。
    pub fn calibrate_tdc(&self, config: &CanFdConfig, timeout: Duration) -> Option<ConfigAck> {
        if !self.shared.endpoint_allowed(config.channel) {
            return None;
        }
        let payload = config.encode();
        match self.request_with(
            msg_type::CFG_ACK,
            timeout,
            Some(config.channel),
            None,
            |seq| Packet::new(msg_type::CFG_CALIBRATE, seq, 0, payload),
        ) {
            Some(Response::ConfigAck(ack)) => Some(ack),
            _ => None,
        }
    }

    /// 发起 TDC 校准但不阻塞：调用方拿句柄轮询，界面线程不会被卡住。
    pub fn start_calibrate_tdc(
        &self,
        config: &CanFdConfig,
        timeout: Duration,
    ) -> Option<TdcCalibration> {
        if !self.shared.endpoint_allowed(config.channel) {
            return None;
        }
        let payload = config.encode();
        let (tx, rx) = std::sync::mpsc::channel();
        let seq = self.shared.new_pending(
            msg_type::CFG_ACK,
            Some(config.channel),
            None,
            Some(Instant::now() + timeout),
            Some(tx),
        );
        if !self.send_packet(Packet::new(msg_type::CFG_CALIBRATE, seq, 0, payload)) {
            self.shared.release_seq(seq);
            return None;
        }
        Some(TdcCalibration {
            seq,
            rx,
            shared: Arc::clone(&self.shared),
        })
    }

    pub fn get_device_info(&self, timeout: Duration) -> Option<DeviceInfo> {
        match self.request_with(msg_type::DEVICE_INFO, timeout, None, None, |seq| {
            bstp::device_info_packet(seq)
        }) {
            Some(Response::DeviceInfo(info)) => Some(info),
            _ => None,
        }
    }

    pub fn get_config(&self, channel: u8, timeout: Duration) -> Option<CfgInfo> {
        if !self.shared.endpoint_allowed(channel) {
            return None;
        }
        match self.request_with(msg_type::CFG_INFO, timeout, Some(channel), None, |seq| {
            bstp::cfg_get_packet(channel, seq)
        }) {
            Some(Response::CfgInfo(info)) => Some(info),
            _ => None,
        }
    }

    // ---------- 发送 ----------

    fn valid_can_id(frame: &Frame) -> bool {
        let limit = if frame.ide { 0x1FFF_FFFF } else { 0x7FF };
        frame.can_id <= limit
    }

    /// 批量发帧，按 MTU 自动切包。`sync=true` 时置 ACK_REQ 并等固件 TX_ACK。
    pub fn send_frames(&self, frames: &[Frame], sync: bool, timeout: Duration) -> bool {
        if frames.is_empty() {
            return true;
        }
        self.clear_error();
        for frame in frames {
            if !Self::valid_can_id(frame) {
                self.set_error(format!(
                    "CAN ID 0x{:X} 超出{}帧范围",
                    frame.can_id,
                    if frame.ide { "扩展" } else { "标准" }
                ));
                return false;
            }
            if !self.shared.endpoint_allowed(frame.chn) {
                self.set_error(format!(
                    "通道 {}（{}）未装配或不可发送",
                    frame.chn,
                    bstp::channel_name(frame.chn)
                ));
                return false;
            }
        }
        let Ok(mut packets) = bstp::pack_frames(
            frames,
            msg_type::TX_FRAME,
            0,
            if sync { HDR_FLAG_ACK_REQ } else { 0 },
        ) else {
            self.set_error("TX_FRAME 打包失败：帧数据或批量长度不合法");
            return false;
        };
        let deadline = Instant::now() + timeout;
        // 先把所有批次的序号占住（含回绕），并发的配置请求才不会复用
        let mut reservations: Vec<(u16, Receiver<Response>)> = Vec::new();
        for packet in packets.iter_mut() {
            let (tx, rx) = channel();
            let seq =
                self.shared
                    .new_pending(msg_type::TX_ACK, None, None, Some(deadline), Some(tx));
            packet.seq = seq;
            reservations.push((seq, rx));
        }
        let result = (|| {
            let mut ok = true;
            for packet in packets {
                ok = self.send_packet(packet) && ok;
            }
            if !ok {
                let has_error = self
                    .shared
                    .error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some();
                if !has_error {
                    self.set_error("TX_FRAME 下发失败：串口/网络写入未完成");
                }
                return false;
            }
            if sync {
                for (_, rx) in &reservations {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(remaining) {
                        Ok(Response::TxAck(ack)) if ack.ok() => {}
                        Ok(Response::TxAck(ack)) => {
                            self.set_error(format!("设备拒绝发送，TX_ACK status={}", ack.status));
                            return false;
                        }
                        _ => {
                            self.set_error("等待设备 TX_ACK 超时");
                            return false;
                        }
                    }
                }
            }
            true
        })();
        for (seq, _) in &reservations {
            self.shared.release_seq(*seq);
        }
        if !result {
            return false;
        }
        // 固件回 TX 回显时，发送计数由回显累加，避免重复计数
        let mut state = self.shared.state();
        if !state.tx_echo_capable {
            state.counters.tx_frames += frames.len() as u64;
            for frame in frames {
                state
                    .channel_counters
                    .entry(frame.chn)
                    .or_default()
                    .tx_frames += 1;
            }
        }
        true
    }

    pub fn send_frame(&self, frame: &Frame, sync: bool, timeout: Duration) -> bool {
        self.send_frames(std::slice::from_ref(frame), sync, timeout)
    }

    /// 等一帧 RX，可限定端点。
    pub fn wait_for_frame(
        &self,
        can_id: Option<u32>,
        extended: Option<bool>,
        channel: Option<u8>,
        timeout: Duration,
    ) -> Option<Frame> {
        if let Some(channel) = channel {
            if !self.shared.endpoint_allowed(channel) {
                return None;
            }
        }
        let mut wait = self.shared.wait.lock().unwrap_or_else(|e| e.into_inner());
        wait.frames.clear();
        wait.id = can_id;
        wait.ext = extended;
        wait.channel = channel;
        wait.event = false;
        let deadline = Instant::now() + timeout;
        while !wait.event {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            wait = self
                .shared
                .wait_signal
                .wait_timeout(wait, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        wait.frames.first().cloned()
    }

    // ---------- 周期发送 ----------

    /// 新增周期槽，返回 slot_id。周期调度在固件本地，不受链路抖动影响。
    ///
    /// `no_compensation=true` 时每帧从实际发送时刻重新起算周期，误差会累积；
    /// 默认使用绝对时间补偿。
    pub fn add_cyc(
        &self,
        frame: Frame,
        period_us: u32,
        precise: bool,
        e2e_cfg_idx: u16,
        no_compensation: bool,
    ) -> Option<u16> {
        let mode_flags = if no_compensation {
            CYC_FLAG_NO_COMPENSATION
        } else {
            0
        };
        self.add_cyc_mode(frame, period_us, precise, e2e_cfg_idx, mode_flags)
    }

    pub fn add_cyc_e2e_mask(
        &self,
        frame: Frame,
        period_us: u32,
        e2e_mask: u16,
        no_compensation: bool,
    ) -> Option<u16> {
        let mode_flags = CYC_FLAG_E2E_MASK
            | if no_compensation {
                CYC_FLAG_NO_COMPENSATION
            } else {
                0
            };
        self.add_cyc_mode(frame, period_us, false, e2e_mask, mode_flags)
    }

    fn add_cyc_mode(
        &self,
        frame: Frame,
        period_us: u32,
        precise: bool,
        e2e_cfg_idx: u16,
        mode_flags: u8,
    ) -> Option<u16> {
        if !Self::valid_can_id(&frame) || !self.shared.endpoint_allowed(frame.chn) {
            return None;
        }
        let slot_id = {
            let mut state = self.shared.state();
            let slot_id = state.next_slot;
            state.next_slot += 1;
            slot_id
        };
        let slot = CycSlot {
            slot_id,
            frame,
            period_us,
            e2e_cfg_idx,
            precise,
            mode_flags,
            op: cyc_op::SET,
        };
        if !self.push_cyc(&[slot.clone()]) {
            return None;
        }
        self.shared.state().cyc_slots.insert(slot_id, slot);
        Some(slot_id)
    }

    /// 改槽。固件原地改、不重置 next_due_us —— 改值不扰乱相位。
    /// 槽位处于暂停（已从固件释放）时只更新本地配置，恢复时随整条配置下发。
    pub fn update_cyc(&self, slot_id: u16, frame: Option<Frame>, period_us: Option<u32>) -> bool {
        let (slot, paused) = {
            let state = self.shared.state();
            let Some(slot) = state.cyc_slots.get(&slot_id).cloned() else {
                return false;
            };
            (slot, state.paused_cyc.contains(&slot_id))
        };
        let replacement = frame.unwrap_or_else(|| slot.frame.clone());
        if replacement.chn != slot.frame.chn
            || !self.shared.endpoint_allowed(replacement.chn)
            || !Self::valid_can_id(&replacement)
        {
            return false;
        }
        let updated = CycSlot {
            frame: replacement,
            period_us: period_us.unwrap_or(slot.period_us),
            ..slot
        };
        if paused {
            self.shared.state().cyc_slots.insert(slot_id, updated);
            return true;
        }
        if !self.push_cyc(&[updated.clone()]) {
            return false;
        }
        self.shared.state().cyc_slots.insert(slot_id, updated);
        true
    }

    pub fn update_cyc_e2e_mask(&self, slot_id: u16, e2e_mask: u16) -> bool {
        let (slot, paused) = {
            let state = self.shared.state();
            let Some(slot) = state.cyc_slots.get(&slot_id).cloned() else {
                return false;
            };
            (slot, state.paused_cyc.contains(&slot_id))
        };
        let updated = CycSlot {
            e2e_cfg_idx: e2e_mask,
            mode_flags: (slot.mode_flags & !CYC_FLAG_E2E_MASK) | CYC_FLAG_E2E_MASK,
            ..slot
        };
        if paused {
            self.shared.state().cyc_slots.insert(slot_id, updated);
            return true;
        }
        if !self.push_cyc(&[updated.clone()]) {
            return false;
        }
        self.shared.state().cyc_slots.insert(slot_id, updated);
        true
    }

    /// 暂停周期槽：让固件释放槽位，配置留在上位机，恢复时整条重发。
    pub fn pause_cyc(&self, slot_id: u16) -> bool {
        let (slot, paused) = {
            let state = self.shared.state();
            let Some(slot) = state.cyc_slots.get(&slot_id).cloned() else {
                return false;
            };
            (slot, state.paused_cyc.contains(&slot_id))
        };
        if paused {
            return true;
        }
        // period_us=0 在老固件上同样是删除
        let deleting = CycSlot {
            period_us: 0,
            op: cyc_op::DELETE,
            ..slot
        };
        if !self.push_cyc(&[deleting]) {
            return false;
        }
        self.shared.state().paused_cyc.insert(slot_id);
        true
    }

    /// 恢复周期槽：把保留的配置整条重新下发，固件按新槽位重新起相位。
    pub fn resume_cyc(&self, slot_id: u16) -> bool {
        let (slot, paused) = {
            let state = self.shared.state();
            let Some(slot) = state.cyc_slots.get(&slot_id).cloned() else {
                return false;
            };
            (slot, state.paused_cyc.contains(&slot_id))
        };
        if !paused {
            return self.cyc_op(slot_id, cyc_op::RESUME);
        }
        let mut slot = slot;
        slot.op = cyc_op::SET;
        if !self.push_cyc(&[slot.clone()]) {
            return false;
        }
        let mut state = self.shared.state();
        state.paused_cyc.remove(&slot_id);
        state.cyc_slots.insert(slot_id, slot);
        true
    }

    fn cyc_op(&self, slot_id: u16, op: u8) -> bool {
        let Some(mut slot) = self.shared.state().cyc_slots.get(&slot_id).cloned() else {
            return false;
        };
        slot.op = op;
        self.push_cyc(&[slot])
    }

    pub fn remove_cyc(&self, slot_id: u16) -> bool {
        let (slot, paused) = {
            let state = self.shared.state();
            let Some(slot) = state.cyc_slots.get(&slot_id).cloned() else {
                return false;
            };
            (slot, state.paused_cyc.contains(&slot_id))
        };
        if paused {
            // 固件侧已经释放，不必再发删除。
            let mut state = self.shared.state();
            state.paused_cyc.remove(&slot_id);
            state.cyc_slots.remove(&slot_id);
            return true;
        }
        // period_us=0 在老固件上同样是删除
        let deleting = CycSlot {
            period_us: 0,
            op: cyc_op::DELETE,
            ..slot
        };
        if !self.push_cyc(&[deleting]) {
            return false;
        }
        self.shared.state().cyc_slots.remove(&slot_id);
        true
    }

    pub fn clear_cyc(&self, channel: Option<u8>) -> bool {
        let (paused, live): (Vec<CycSlot>, Vec<CycSlot>) = {
            let state = self.shared.state();
            state
                .cyc_slots
                .values()
                .filter(|slot| channel.map(|c| slot.frame.chn == c).unwrap_or(true))
                .cloned()
                .partition(|slot| state.paused_cyc.contains(&slot.slot_id))
        };
        if paused.is_empty() && live.is_empty() {
            return true;
        }
        if !live.is_empty() {
            let deleting: Vec<CycSlot> = live
                .iter()
                .map(|slot| CycSlot {
                    period_us: 0,
                    op: cyc_op::DELETE,
                    ..slot.clone()
                })
                .collect();
            if !self.push_cyc(&deleting) {
                return false;
            }
        }
        let mut state = self.shared.state();
        for slot in paused.iter().chain(live.iter()) {
            state.paused_cyc.remove(&slot.slot_id);
            state.cyc_slots.remove(&slot.slot_id);
        }
        true
    }

    pub fn cyc_slots(&self) -> Vec<CycSlot> {
        self.shared.state().cyc_slots.values().cloned().collect()
    }

    fn push_cyc(&self, slots: &[CycSlot]) -> bool {
        if slots
            .iter()
            .any(|slot| !self.shared.endpoint_allowed(slot.frame.chn))
        {
            return false;
        }
        let mut payload: Vec<u8> = Vec::new();
        for slot in slots {
            let Ok(blob) = slot.encode() else {
                return false;
            };
            if !payload.is_empty() && payload.len() + blob.len() > bstp::DEVICE_MAX_PAYLOAD {
                let seq = self.take_seq();
                if !self.send_packet(Packet::new(msg_type::CYC_SET, seq, 0, payload)) {
                    return false;
                }
                payload = Vec::new();
            }
            payload.extend_from_slice(&blob);
        }
        if payload.is_empty() {
            return true;
        }
        let seq = self.take_seq();
        self.send_packet(Packet::new(msg_type::CYC_SET, seq, 0, payload))
    }

    // ---------- 过滤 / 控制 ----------

    pub fn set_filter(&self, can_id: u32, channel: u8, action: u8) -> bool {
        if !self.shared.endpoint_allowed(channel) {
            return false;
        }
        let seq = self.take_seq();
        self.send_packet(bstp::filter_packet(can_id, channel, action, seq))
    }

    pub fn clear_filters(&self, channel: u8) -> bool {
        self.set_filter(0, channel, filter_action::CLEAR)
    }

    /// 下发过滤表。硬件路径写控制器，软件路径由主机在分发前过滤。
    pub fn set_filters(
        &self,
        entries: &[FilterEntry],
        target: u8,
        action: u8,
        channel: u8,
    ) -> bool {
        if !self.shared.endpoint_allowed(channel) {
            return false;
        }
        let seq = self.take_seq();
        if !self.send_packet(bstp::filters_packet(entries, action, target, seq, channel)) {
            return false;
        }
        if target == filter_target::SOFTWARE {
            let mut state = self.shared.state();
            let table = state.sw_filters.entry(channel).or_default();
            match action {
                filter_action::CLEAR => table.clear(),
                filter_action::DELETE => {
                    let ids: HashSet<u32> = entries.iter().map(|entry| entry.can_id).collect();
                    table.retain(|entry| !ids.contains(&entry.can_id));
                }
                _ => table.extend_from_slice(entries),
            }
        }
        true
    }

    pub fn clear_software_filters(&self, channel: u8) -> bool {
        if !self.shared.endpoint_allowed(channel) {
            return false;
        }
        self.shared.state().sw_filters.remove(&channel);
        true
    }

    /// 上传某个 CAN 端点独立的发送前 E2E 表。
    pub fn upload_e2e(&self, entries: &[E2EEntry], channel: u8) -> bool {
        if !self.shared.endpoint_allowed(channel) {
            return false;
        }
        let seq = self.take_seq();
        self.send_packet(bstp::e2e_packet(entries, seq, channel))
    }

    /// 发控制命令，不等应答（应答仍会记录在 `last_ctrl_ack`）。
    pub fn control(&self, command: u8, arg: u16, channel: u8) -> bool {
        let scoped = matches!(command, ctrl::BUS_ON | ctrl::BUS_OFF | ctrl::RESET);
        if scoped && !self.shared.endpoint_allowed(channel) {
            return false;
        }
        let (tx, _rx) = std::sync::mpsc::channel();
        let seq = self.shared.new_pending(
            msg_type::CTRL_ACK,
            if scoped { Some(channel) } else { None },
            Some(command),
            Some(Instant::now() + Duration::from_secs(5)),
            Some(tx),
        );
        let ok = self.send_packet(bstp::ctrl_packet(command, arg, seq, channel));
        if !ok {
            self.shared.release_seq(seq);
        }
        ok
    }

    pub fn bus_on(&self, channel: u8) -> bool {
        self.control(ctrl::BUS_ON, 0, channel)
    }

    pub fn bus_off(&self, channel: u8) -> bool {
        self.control(ctrl::BUS_OFF, 0, channel)
    }

    pub fn reset(&self, channel: u8) -> bool {
        self.control(ctrl::RESET, 0, channel)
    }

    fn ctrl_request(&self, command: u8, arg: u16, timeout: Duration) -> bool {
        match self.request_with(msg_type::CTRL_ACK, timeout, None, Some(command), |seq| {
            bstp::ctrl_packet(command, arg, seq, 0)
        }) {
            Some(Response::Ctrl(_, status)) => status == 0,
            _ => false,
        }
    }

    fn ctrl_request_channel(&self, command: u8, channel: u8, timeout: Duration) -> bool {
        match self.request_with(
            msg_type::CTRL_ACK,
            timeout,
            Some(channel),
            Some(command),
            |seq| bstp::ctrl_packet(command, 0, seq, channel),
        ) {
            Some(Response::Ctrl(_, status)) => status == 0,
            _ => false,
        }
    }

    /// 恢复测试基线：Normal、Wi-Fi 关闭，清空周期槽、队列与过滤，保留位时序。
    pub fn reset_to_baseline(&self) -> bool {
        if !self.is_connected() {
            return false;
        }
        let channels: Vec<u8> = self
            .capabilities()
            .available_channels()
            .into_iter()
            .filter(|channel| self.capabilities().is_can(*channel))
            .collect();
        if channels.is_empty() {
            return false;
        }
        let timeout = Duration::from_secs(3);
        let mut ok = true;
        for channel in &channels {
            ok = self.ctrl_request_channel(ctrl::BUS_OFF, *channel, timeout) && ok;
            let reset = self.ctrl_request_channel(ctrl::RESET, *channel, timeout);
            ok = reset && ok;
            if reset {
                // IO 线程先应答 RESET，再清理主机周期槽。
                let deadline = Instant::now() + timeout;
                loop {
                    if !self
                        .shared
                        .state()
                        .cyc_slots
                        .values()
                        .any(|slot| slot.frame.chn == *channel)
                    {
                        break;
                    }
                    if Instant::now() >= deadline {
                        ok = false;
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            }
            // RESET 会重新启用控制器；校验前再次离线，避免活跃总线重新填满队列。
            ok = self.ctrl_request_channel(ctrl::BUS_OFF, *channel, timeout) && ok;
            ok = self.clear_filters(*channel) && ok;
            ok = self.clear_software_filters(*channel) && ok;
            let Some(info) = self.get_config(*channel, timeout) else {
                ok = false;
                continue;
            };
            let config = CanFdConfig {
                channel: *channel,
                tdc_mode: info.tdc_mode,
                tdc_offset: info.tdc_offset,
                sample_point: info.sample_point,
                arb_kbps: info.arb_kbps,
                data_kbps: info.data_kbps,
                ctrl_type: info.ctrl_type,
                ctrl_mode: ctrl_mode::NORMAL,
                timing_mode: info.timing_mode,
                opt_flags: info.opt_flags,
                arb_nbcfg: info.arb_nbcfg,
                data_nbcfg: info.data_nbcfg,
                ..CanFdConfig::default()
            };
            ok = self
                .set_canfd_config(&config, timeout)
                .is_some_and(|ack| ack.ok())
                && ok;
            let config_ok = self.get_config(*channel, timeout).is_some_and(|verified| {
                verified.ctrl_mode == ctrl_mode::NORMAL && verified.filter_count == 0
            });
            ok = config_ok && ok;

            let requested_at = Instant::now();
            if self.request_stat(*channel) {
                let deadline = requested_at + timeout;
                loop {
                    let state = self.shared.state();
                    let verified = state
                        .stat_received_at
                        .get(channel)
                        .is_some_and(|received| *received >= requested_at)
                        && state.stats_by_channel.get(channel).is_some_and(|stat| {
                            stat.uptime_us > 0
                                && stat.cyc_slots_active == 0
                                && stat.rx_queue_depth == Some(0)
                                && stat.tx_echo_queue_depth == Some(0)
                        });
                    drop(state);
                    if verified {
                        break;
                    }
                    if Instant::now() >= deadline {
                        ok = false;
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            } else {
                ok = false;
            }
        }

        // UDP 在线才能执行最后的 Wi-Fi 关闭命令。
        let wifi_link = matches!(self.link, Link::Udp { .. });
        if !wifi_link {
            ok = self.set_wifi_enabled(false) && ok;
        }
        for channel in &channels {
            ok = self.ctrl_request_channel(ctrl::BUS_ON, *channel, timeout) && ok;
        }
        if wifi_link {
            ok = self.set_wifi_enabled(false) && ok;
        }
        ok
    }

    pub fn set_wifi_enabled(&self, enabled: bool) -> bool {
        let command = if enabled {
            ctrl::WIFI_ON
        } else {
            ctrl::WIFI_OFF
        };
        self.ctrl_request(command, 0, Duration::from_secs(3))
    }

    pub fn set_wifi_power(&self, dbm: u16) -> bool {
        self.ctrl_request(ctrl::WIFI_POWER, dbm, Duration::from_secs(2))
    }

    /// 让固件重启进 ROM USB 下载模式。
    pub fn enter_download_mode(&self) -> bool {
        self.control(ctrl::DOWNLOAD, 0, 0)
    }

    // ---------- 状态 ----------

    /// 未知硬件仍允许发原始诊断 STAT 请求。
    pub fn request_stat(&self, channel: u8) -> bool {
        let state = self.shared.state();
        let allowed = state.capabilities.can_tx(channel)
            || (state.capabilities.source == CapabilitySource::Unknown && channel == chn::CANFD_1);
        drop(state);
        if !allowed {
            return false;
        }
        let seq = self.take_seq();
        self.send_packet(bstp::stat_packet(channel, seq))
    }

    pub fn stat_age(&self, channel: u8) -> Option<Duration> {
        self.shared
            .state()
            .stat_received_at
            .get(&channel)
            .map(|at| at.elapsed())
    }

    pub fn stat_is_stale(&self, channel: u8, timeout: Duration) -> bool {
        match self.stat_age(channel) {
            None => true,
            Some(age) => age > timeout,
        }
    }

    pub fn counters(&self) -> Counters {
        self.shared.state().counters.clone()
    }

    pub fn channel_counters(&self) -> HashMap<u8, Counters> {
        self.shared.state().channel_counters.clone()
    }

    pub fn stat(&self) -> Stat {
        self.shared.state().stat.clone()
    }

    pub fn stats_by_channel(&self) -> HashMap<u8, Stat> {
        self.shared.state().stats_by_channel.clone()
    }

    pub fn rates(&self, channel: u8) -> (f64, f64) {
        self.shared
            .state()
            .rates_by_channel
            .get(&channel)
            .copied()
            .unwrap_or((0.0, 0.0))
    }

    pub fn rx_fps(&self) -> f64 {
        self.shared.state().rx_fps
    }

    pub fn tx_fps(&self) -> f64 {
        self.shared.state().tx_fps
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.shared.state().capabilities.clone()
    }

    pub fn device_info(&self) -> Option<DeviceInfo> {
        self.shared.state().device_info.clone()
    }

    pub fn firmware_version(&self) -> Option<String> {
        self.shared.state().firmware_version.clone()
    }

    pub fn cfg_info(&self) -> Option<CfgInfo> {
        self.shared.state().cfg_info.clone()
    }

    pub fn configs_by_channel(&self) -> HashMap<u8, CfgInfo> {
        self.shared.state().configs_by_channel.clone()
    }

    pub fn config_acks_by_channel(&self) -> HashMap<u8, ConfigAck> {
        self.shared.state().config_acks_by_channel.clone()
    }

    pub fn filtered_frames(&self) -> u64 {
        self.shared.state().filtered_frames
    }

    pub fn last_ctrl_ack(&self) -> Option<(u8, u8)> {
        self.shared.state().last_ctrl_ack
    }

    pub fn supports(&self, bit: u32) -> bool {
        self.shared
            .state()
            .cfg_info
            .as_ref()
            .map(|info| info.supports(bit))
            .unwrap_or(false)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn io_loop(mut transport: Box<dyn Transport>, shared: Arc<Shared>, out_rx: Receiver<IoCommand>) {
    let mut last_poll = Instant::now();
    while !shared.stop.load(Ordering::SeqCst) {
        loop {
            match out_rx.try_recv() {
                Ok(IoCommand::Send(packet, reply)) => {
                    let ok = transport.send(&packet);
                    if let Some(reply) = reply {
                        let _ = reply.send(ok);
                    }
                }
                Ok(IoCommand::Shutdown) => {
                    transport.close();
                    return;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    transport.close();
                    return;
                }
            }
        }
        // 读超时必须短：发包排在这轮读之后，超时越长控制延迟越大
        let packets = transport.recv(Duration::from_millis(10));
        {
            let mut state = shared.state();
            state.link_bad_packets = transport.bad_packets();
            state.link_version_error = transport.version_error();
            state.sync_bad_packets();
        }
        for packet in packets {
            shared.dispatch(packet);
        }
        if last_poll.elapsed() >= Duration::from_secs(1) {
            last_poll = Instant::now();
            poll_stats(&shared, transport.as_mut());
        }
    }
    transport.close();
}

fn poll_stats(shared: &Arc<Shared>, transport: &mut dyn Transport) {
    let channels: Vec<u8> = {
        let state = shared.state();
        if state.capabilities.source == CapabilitySource::Unknown {
            vec![chn::CANFD_1]
        } else {
            state
                .capabilities
                .available_channels()
                .into_iter()
                .filter(|channel| state.capabilities.is_can(*channel))
                .collect()
        }
    };
    for channel in channels {
        let allowed = shared.endpoint_allowed(channel)
            || shared.state().capabilities.source == CapabilitySource::Unknown;
        if !allowed {
            continue;
        }
        let seq = {
            let mut seq = shared.seq();
            Shared::take_seq_locked(&mut seq)
        };
        let _ = transport.send(&bstp::stat_packet(channel, seq));
    }
}
