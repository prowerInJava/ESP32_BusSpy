//! BSTP v1（Bus Spy Tool Protocol）编解码，与 ESP32-BusSpyTool 固件线上格式逐字节对齐。
//!
//! 全协议小端：ESP32-S3 与 x86_64 都是小端，无需字节序转换。
//! 解析失败一律整包丢弃并计数，不做部分解析。

use std::collections::BTreeMap;
use std::fmt;

pub const MAGIC: u32 = 0x5054_5342; // "BSTP" 小端
pub const VERSION: u8 = 1;
pub const HDR_SIZE: usize = 12;
pub const FRAME_HDR_SIZE: usize = 16;
pub const CYC_HDR_SIZE: usize = 12;

/// UDP payload 上限：MTU 1500 - 20(IP) - 8(UDP)
pub const MTU_PAYLOAD: usize = 1472;
pub const MAX_BATCH_PAYLOAD: usize = MTU_PAYLOAD - HDR_SIZE;
/// 固件 `BSTP_MAX_PAYLOAD`：超长的包固件整包丢弃，所以下发方向按它切。
pub const DEVICE_MAX_PAYLOAD: usize = 512;

/// CAN-FD 合法数据长度。索引即 DLC code，值为字节数。
pub const DLC_TO_LEN: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];

pub mod msg_type {
    pub const HELLO: u8 = 0x01;
    pub const CFG_SET: u8 = 0x02;
    pub const CFG_GET: u8 = 0x03;
    pub const GET_DEVICE_INFO: u8 = 0x04;
    pub const TX_FRAME: u8 = 0x10;
    pub const CYC_SET: u8 = 0x11;
    pub const FILTER_SET: u8 = 0x12;
    pub const CTRL: u8 = 0x13;
    pub const CFG_CALIBRATE: u8 = 0x14;
    pub const E2E_SET: u8 = 0x17;
    pub const HELLO_ACK: u8 = 0x81;
    pub const CFG_ACK: u8 = 0x82;
    pub const CTRL_ACK: u8 = 0x83;
    pub const CFG_INFO: u8 = 0x84;
    pub const DEVICE_INFO: u8 = 0x85;
    pub const RX_FRAME: u8 = 0x90;
    pub const STAT: u8 = 0x91;
    pub const TX_ACK: u8 = 0x92;
    pub const ERROR: u8 = 0x9F;
}

pub mod hello_flags {
    /// HELLO_ACK payload[1] bit0：RX_FRAME.seq 是真实包计数
    pub const RX_SEQ: u8 = 0x01;
    pub const TX_ECHO: u8 = 0x02;
    pub const DEVICE_INFO: u8 = 0x04;
}

pub mod endpoint_bus {
    pub const CAN: u8 = 0;
    pub const ETHERNET: u8 = 1;
}

pub mod endpoint_mode {
    pub const CLASSIC: u8 = 1 << 0;
    pub const FD: u8 = 1 << 1;
    pub const ISO: u8 = 1 << 2;
    pub const NON_ISO: u8 = 1 << 3;
    pub const BRS: u8 = 1 << 4;
    pub const LISTEN_ONLY: u8 = 1 << 5;
    pub const LOOPBACK: u8 = 1 << 6;
}

pub mod endpoint_feature {
    pub const HW_FILTER: u16 = 1 << 0;
    pub const TIMESTAMP: u16 = 1 << 1;
    pub const TX_ACK: u16 = 1 << 2;
    pub const E2E_PRETX: u16 = 1 << 3;
    pub const CYC_PAUSE: u16 = 1 << 4;
    pub const NO_COMPENSATION: u16 = 1 << 5;
    pub const E2E_MASK: u16 = 1 << 6;
}

pub mod capability {
    pub const RAW_TIMING: u32 = 1 << 0;
    pub const HW_FILTER: u32 = 1 << 1;
    pub const CLASSIC: u32 = 1 << 2;
    pub const ISO_FD: u32 = 1 << 3;
    pub const NON_ISO_FD: u32 = 1 << 4;
    pub const LISTEN_ONLY: u32 = 1 << 5;
    pub const ECHO_TX: u32 = 1 << 6;
    pub const AUTO_STATS: u32 = 1 << 7;
    pub const CYC_PAUSE: u32 = 1 << 8;
    pub const NO_COMPENSATION: u32 = 1 << 9;
    pub const E2E_PRETX: u32 = 1 << 10;
    pub const TYPED_STATS: u32 = 1 << 11;
    pub const TX_ACK: u32 = 1 << 12;
    pub const CFG_GET: u32 = 1 << 13;
    pub const E2E_MASK: u32 = 1 << 14;
}

pub mod ctrl_type {
    pub const CLASSIC: u8 = 0;
    pub const ISO_FD: u8 = 1;
    pub const NON_ISO_FD: u8 = 2;
    pub const NAMES: [&str; 3] = ["Classic CAN", "ISO CAN-FD", "non-ISO CAN-FD"];
}

pub mod ctrl_mode {
    pub const NORMAL: u8 = 0;
    pub const LISTEN_ONLY: u8 = 1;
    pub const LOOPBACK: u8 = 2;
    pub const NAMES: [&str; 3] = ["Normal", "Listen only (ACK off)", "Internal loopback"];
}

pub mod tdc_mode {
    pub const OFF: u8 = 0;
    pub const AUTO: u8 = 1;
    pub const MANUAL: u8 = 2;
    pub const NAMES: [&str; 3] = ["Off", "Auto", "Manual"];
}

pub mod filter_target {
    pub const HARDWARE: u8 = 0;
    pub const SOFTWARE: u8 = 1;
}

pub mod filter_action {
    pub const DELETE: u8 = 0;
    pub const ADD: u8 = 1;
    pub const CLEAR: u8 = 2;
}

pub mod cyc_op {
    pub const SET: u8 = 0;
    pub const DELETE: u8 = 1;
    pub const PAUSE: u8 = 2;
    pub const RESUME: u8 = 3;
}

pub const CYC_FLAG_NO_COMPENSATION: u8 = 0x01;
pub const CYC_FLAG_E2E_MASK: u8 = 0x02;
pub const HDR_FLAG_ACK_REQ: u8 = 0x01;

pub mod ctrl {
    pub const START: u8 = 1;
    pub const STOP: u8 = 2;
    pub const RESET: u8 = 3;
    pub const BUS_ON: u8 = 4;
    pub const BUS_OFF: u8 = 5;
    pub const CYC_START: u8 = 6;
    pub const CYC_STOP: u8 = 7;
    pub const WIFI_ON: u8 = 8;
    pub const WIFI_OFF: u8 = 9;
    pub const E2E_FAULT: u8 = 10;
    pub const WIFI_POWER: u8 = 11;
    pub const DOWNLOAD: u8 = 12;
}

/// 端点编号。保持 v1 的 ID 稳定，新物理通道只能追加。
pub mod chn {
    pub const CANFD_1: u8 = 0;
    pub const CAN_CLASSIC_1: u8 = 1;
    pub const ETH: u8 = 2;
    pub const CANFD_2: u8 = 3;
    pub const CAN_CLASSIC_2: u8 = 4;
    pub const CAN_CLASSIC_3: u8 = 5;

    pub const CAN_COUNT: usize = 5;
    pub const ENDPOINT_COUNT: usize = 6;
}

pub fn channel_name(chn: u8) -> &'static str {
    match chn {
        chn::CANFD_1 => "CAN-FD 1",
        chn::CAN_CLASSIC_1 => "CAN 2.0B 1 (预留)",
        chn::ETH => "ETH (预留)",
        chn::CANFD_2 => "CAN-FD 2",
        chn::CAN_CLASSIC_2 => "CAN 2.0B 2 (预留)",
        chn::CAN_CLASSIC_3 => "CAN 2.0B 3 (预留)",
        _ => "未知通道",
    }
}

pub mod err_state {
    pub const ACTIVE: u8 = 0;
    pub const WARN: u8 = 1;
    pub const PASSIVE: u8 = 2;
    pub const BUSOFF: u8 = 3;
    pub const DEVICE_MISSING: u8 = 4;
    pub const BUS_FAULT: u8 = 5;
    pub const NAMES: [&str; 6] = [
        "ACTIVE",
        "WARN",
        "PASSIVE",
        "BUSOFF",
        "DEVICE MISSING",
        "NO ACK",
    ];
}

// ---- 帧标志位 ----
pub const F_FD: u8 = 0x01;
pub const F_BRS: u8 = 0x02;
pub const F_ESI: u8 = 0x04;
pub const F_TX: u8 = 0x08;

// ---- can_id 标志位 ----
pub const ID_MASK: u32 = 0x1FFF_FFFF;
pub const ID_ERR: u32 = 1 << 29;
pub const ID_RTR: u32 = 1 << 30;
pub const ID_IDE: u32 = 1 << 31;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BstpError {
    Truncated(&'static str),
    BadMagic(u32),
    UnsupportedVersion(u8),
    TrailingBytes { declared: usize, actual: usize },
    FrameLength(u8),
    NonZeroPadding,
    IllegalPayloadLength(usize),
    DuplicateEndpoint(u8),
    UnsupportedDeviceInfoVersion(u8),
    EndpointCountMismatch { decoded: usize, declared: usize },
    StringTooLong(u8),
}

impl fmt::Display for BstpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(what) => write!(f, "{what} 截断"),
            Self::BadMagic(magic) => write!(f, "bad magic {magic:#010x}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported BSTP version {v}"),
            Self::TrailingBytes { declared, actual } => {
                write!(f, "trailing bytes: declared {declared}, got {actual}")
            }
            Self::FrameLength(len) => write!(f, "frame length {len} > 64"),
            Self::NonZeroPadding => write!(f, "non-zero frame padding"),
            Self::IllegalPayloadLength(len) => write!(f, "illegal CAN payload length {len}"),
            Self::DuplicateEndpoint(id) => write!(f, "duplicate endpoint {id}"),
            Self::UnsupportedDeviceInfoVersion(v) => {
                write!(f, "unsupported DEVICE_INFO version {v}")
            }
            Self::EndpointCountMismatch { decoded, declared } => write!(
                f,
                "DEVICE_INFO endpoint count mismatch: {decoded} != {declared}"
            ),
            Self::StringTooLong(tag) => write!(f, "DEVICE_INFO string too long: {tag}"),
        }
    }
}

impl std::error::Error for BstpError {}

/// 字节数 -> DLC code。CAN-FD 只允许 DLC_TO_LEN 里的长度，9/10/11 向上取整到 12。
pub fn len_to_dlc(length: usize) -> Result<u8, BstpError> {
    if length > 64 {
        return Err(BstpError::IllegalPayloadLength(length));
    }
    for (code, size) in DLC_TO_LEN.iter().enumerate() {
        if *size as usize >= length {
            return Ok(code as u8);
        }
    }
    Err(BstpError::IllegalPayloadLength(length))
}

/// 字节数向上取整到合法的 CAN-FD 长度。
pub fn round_up_len(length: usize) -> Result<u8, BstpError> {
    Ok(DLC_TO_LEN[len_to_dlc(length)? as usize])
}

fn pad4(n: usize) -> usize {
    (4 - (n & 3)) & 3
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8], what: &'static str) -> Self {
        Self { buf, pos: 0, what }
    }

    fn at(buf: &'a [u8], pos: usize, what: &'static str) -> Self {
        Self { buf, pos, what }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], BstpError> {
        if self.remaining() < n {
            return Err(BstpError::Truncated(self.what));
        }
        let out = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, BstpError> {
        Ok(self.take(1)?[0])
    }

    fn i8(&mut self) -> Result<i8, BstpError> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, BstpError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, BstpError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, BstpError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn skip(&mut self, n: usize) -> Result<(), BstpError> {
        self.take(n).map(|_| ())
    }
}

#[derive(Default)]
struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self::default()
    }

    fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    fn i8(&mut self, v: i8) -> &mut Self {
        self.buf.push(v as u8);
        self
    }

    fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(v);
        self
    }

    fn pad(&mut self, n: usize) -> &mut Self {
        self.buf.extend(std::iter::repeat(0u8).take(n));
        self
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// 一条 CAN / CAN-FD 帧。
///
/// `ts_us` 是固件侧硬件时间戳（微秒），不是上位机收到的时刻 —— 无线连接下时序仍然可信。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub can_id: u32,
    pub data: Vec<u8>,
    pub chn: u8,
    pub ts_us: u64,
    pub fd: bool,
    pub brs: bool,
    pub esi: bool,
    pub tx: bool,
    pub ide: bool,
    pub rtr: bool,
    pub err: bool,
}

impl Frame {
    pub fn dlc(&self) -> Result<u8, BstpError> {
        len_to_dlc(self.data.len())
    }

    pub fn direction(&self) -> &'static str {
        if self.tx {
            "Tx"
        } else {
            "Rx"
        }
    }

    pub fn id_text(&self) -> String {
        if self.ide {
            format!("{:08X}x", self.can_id)
        } else {
            format!("{:03X}", self.can_id)
        }
    }

    pub fn data_text(&self) -> String {
        self.data
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn wire_size(&self) -> usize {
        let n = self.data.len();
        FRAME_HDR_SIZE + n + pad4(n)
    }

    pub fn encode(&self) -> Result<Vec<u8>, BstpError> {
        if self.data.len() > 64 {
            return Err(BstpError::IllegalPayloadLength(self.data.len()));
        }
        let mut raw_id = self.can_id & ID_MASK;
        if self.ide {
            raw_id |= ID_IDE;
        }
        if self.rtr {
            raw_id |= ID_RTR;
        }
        if self.err {
            raw_id |= ID_ERR;
        }
        let mut flags = 0u8;
        if self.fd {
            flags |= F_FD;
        }
        if self.brs {
            flags |= F_BRS;
        }
        if self.esi {
            flags |= F_ESI;
        }
        if self.tx {
            flags |= F_TX;
        }
        let mut w = Writer::new();
        w.u64(self.ts_us)
            .u32(raw_id)
            .u8(self.chn)
            .u8(self.data.len() as u8)
            .u8(flags)
            .u8(0)
            .bytes(&self.data)
            .pad(pad4(self.data.len()));
        Ok(w.finish())
    }

    /// 从 `buf[offset..]` 解一条帧，返回 `(Frame, 新 offset)`。
    pub fn decode(buf: &[u8], offset: usize) -> Result<(Frame, usize), BstpError> {
        if buf.len().saturating_sub(offset) < FRAME_HDR_SIZE {
            return Err(BstpError::Truncated("frame record"));
        }
        let mut r = Reader::at(buf, offset, "frame record");
        let ts_us = r.u64()?;
        let raw_id = r.u32()?;
        let chn = r.u8()?;
        let length = r.u8()?;
        let flags = r.u8()?;
        r.skip(1)?;
        let mut pos = r.pos;
        if length > 64 {
            return Err(BstpError::FrameLength(length));
        }
        let padded = pad4(length as usize);
        if buf.len().saturating_sub(pos) < length as usize + padded {
            return Err(BstpError::Truncated("frame payload/padding"));
        }
        if buf[pos + length as usize..pos + length as usize + padded]
            .iter()
            .any(|b| *b != 0)
        {
            return Err(BstpError::NonZeroPadding);
        }
        let data = buf[pos..pos + length as usize].to_vec();
        pos += length as usize + padded;
        Ok((
            Frame {
                can_id: raw_id & ID_MASK,
                data,
                chn,
                ts_us,
                fd: flags & F_FD != 0,
                brs: flags & F_BRS != 0,
                esi: flags & F_ESI != 0,
                tx: flags & F_TX != 0,
                ide: raw_id & ID_IDE != 0,
                rtr: raw_id & ID_RTR != 0,
                err: raw_id & ID_ERR != 0,
            },
            pos,
        ))
    }
}

/// 周期发送槽。语义是增量更新：改 data 只发这一条，固件原地改槽、不重置相位。
#[derive(Debug, Clone)]
pub struct CycSlot {
    pub slot_id: u16,
    pub frame: Frame,
    pub period_us: u32,
    pub e2e_cfg_idx: u16,
    pub precise: bool,
    pub mode_flags: u8,
    pub op: u8,
}

impl CycSlot {
    pub fn encode(&self) -> Result<Vec<u8>, BstpError> {
        let mut w = Writer::new();
        w.u32(self.period_us)
            .u16(self.slot_id)
            .u16(self.e2e_cfg_idx)
            .u8(u8::from(self.precise))
            .u8(self.mode_flags)
            .u16(self.op as u16);
        let mut out = w.finish();
        out.extend_from_slice(&self.frame.encode()?);
        Ok(out)
    }
}

/// 固件 1 Hz 上报的状态。`cyc_miss` 与 `jitter_p99_us` 是周期引擎的时序质量指标。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stat {
    pub uptime_us: u64,
    pub rx_frames: u32,
    pub tx_frames: u32,
    pub rx_drop: u32,
    pub tx_fail: u32,
    pub cyc_slots_active: u32,
    pub cyc_miss: u32,
    pub jitter_p99_us: u32,
    pub bus_load_permille: u16,
    pub err_state: u8,
    pub tec: u8,
    pub rec: u8,
    pub link_up: bool,
    pub wifi_up: bool,
    // 扩展字段（固件 >= 0.3.0），老固件直接省略
    pub peak_load_permille: u32,
    pub rx_standard: u32,
    pub rx_extended: u32,
    pub rx_remote: u32,
    pub rx_fd: u32,
    pub rx_classic: u32,
    pub tx_echo: u32,
    pub rx_pending: bool,
    pub txq_free: u8,
    pub wifi_power_dbm: u8,
    pub channel: u8,
    pub clock_valid: bool,
    // 队列统计，老固件没有；缺失时为 None
    pub tx_echo_drop: Option<u32>,
    pub rx_queue_drop: Option<u32>,
    pub rx_queue_depth: Option<u32>,
    pub tx_echo_queue_depth: Option<u32>,
    pub rx_overflow: Option<u32>,
}

const STAT_BASE_SIZE: usize = 43;
const STAT_EXT_SIZE: usize = 32;
const STAT_QUEUE_SIZE: usize = 20;

impl Stat {
    pub fn bus_load_percent(&self) -> f64 {
        self.bus_load_permille as f64 / 10.0
    }

    pub fn peak_load_percent(&self) -> f64 {
        self.peak_load_permille as f64 / 10.0
    }

    pub fn err_name(&self) -> String {
        err_state::NAMES
            .get(self.err_state as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.err_state))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u64(self.uptime_us)
            .u32(self.rx_frames)
            .u32(self.tx_frames)
            .u32(self.rx_drop)
            .u32(self.tx_fail)
            .u32(self.cyc_slots_active)
            .u32(self.cyc_miss)
            .u32(self.jitter_p99_us)
            .u16(self.bus_load_permille)
            .u8(self.err_state)
            .u8(self.tec)
            .u8(self.rec)
            .u8(u8::from(self.link_up))
            .u8(u8::from(self.wifi_up))
            .u32(self.peak_load_permille)
            .u32(self.rx_standard)
            .u32(self.rx_extended)
            .u32(self.rx_remote)
            .u32(self.rx_fd)
            .u32(self.rx_classic)
            .u32(self.tx_echo)
            .u8(u8::from(self.rx_pending))
            .u8(self.txq_free)
            .u8(self.wifi_power_dbm)
            .pad(1)
            .u8(self.channel)
            .u8(u8::from(self.clock_valid));
        let mut out = w.finish();
        if let Some(tx_echo_drop) = self.tx_echo_drop {
            let mut q = Writer::new();
            q.u32(tx_echo_drop)
                .u32(self.rx_queue_drop.unwrap_or(0))
                .u32(self.rx_queue_depth.unwrap_or(0))
                .u32(self.tx_echo_queue_depth.unwrap_or(0))
                .u32(self.rx_overflow.unwrap_or(0));
            out.extend_from_slice(&q.finish());
        }
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Stat, BstpError> {
        if buf.len() < STAT_BASE_SIZE {
            return Err(BstpError::Truncated("STAT payload"));
        }
        let mut r = Reader::new(buf, "STAT payload");
        let mut stat = Stat {
            uptime_us: r.u64()?,
            rx_frames: r.u32()?,
            tx_frames: r.u32()?,
            rx_drop: r.u32()?,
            tx_fail: r.u32()?,
            cyc_slots_active: r.u32()?,
            cyc_miss: r.u32()?,
            jitter_p99_us: r.u32()?,
            bus_load_permille: r.u16()?,
            err_state: r.u8()?,
            tec: r.u8()?,
            rec: r.u8()?,
            link_up: r.u8()? != 0,
            wifi_up: r.u8()? != 0,
            ..Stat::default()
        };
        if buf.len() >= STAT_BASE_SIZE + STAT_EXT_SIZE {
            let mut e = Reader::at(buf, STAT_BASE_SIZE, "STAT ext");
            stat.peak_load_permille = e.u32()?;
            stat.rx_standard = e.u32()?;
            stat.rx_extended = e.u32()?;
            stat.rx_remote = e.u32()?;
            stat.rx_fd = e.u32()?;
            stat.rx_classic = e.u32()?;
            stat.tx_echo = e.u32()?;
            stat.rx_pending = e.u8()? != 0;
            stat.txq_free = e.u8()?;
            let wifi_power = e.u8()?;
            stat.wifi_power_dbm = if (2..=20).contains(&wifi_power) {
                wifi_power
            } else {
                2
            };
        }
        let tail = STAT_BASE_SIZE + STAT_EXT_SIZE;
        if buf.len() >= tail + 1 {
            stat.channel = buf[tail];
        }
        if buf.len() >= tail + 2 {
            stat.clock_valid = buf[tail + 1] != 0;
        }
        let queue_offset = tail + 2;
        if buf.len() >= queue_offset + STAT_QUEUE_SIZE {
            let mut q = Reader::at(buf, queue_offset, "STAT queue");
            stat.tx_echo_drop = Some(q.u32()?);
            stat.rx_queue_drop = Some(q.u32()?);
            stat.rx_queue_depth = Some(q.u32()?);
            stat.tx_echo_queue_depth = Some(q.u32()?);
            stat.rx_overflow = Some(q.u32()?);
        }
        Ok(stat)
    }
}

/// CAN-FD 通道时序 / TDC 配置，随 CFG_SET 下发。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanFdConfig {
    pub channel: u8,
    pub tdc_mode: u8,
    pub tdc_offset: i8,
    pub sample_point: u8,
    pub arb_kbps: u32,
    pub data_kbps: u32,
    pub flags: u8,
    pub ctrl_type: u8,
    pub ctrl_mode: u8,
    pub timing_mode: u8,
    pub opt_flags: u8,
    pub arb_nbcfg: u32,
    pub data_nbcfg: u32,
}

impl Default for CanFdConfig {
    fn default() -> Self {
        Self {
            channel: 0,
            tdc_mode: tdc_mode::OFF,
            tdc_offset: 0,
            sample_point: 80,
            arb_kbps: 500,
            data_kbps: 2000,
            flags: 0,
            ctrl_type: ctrl_type::ISO_FD,
            ctrl_mode: ctrl_mode::NORMAL,
            timing_mode: 0,
            opt_flags: 0x03,
            arb_nbcfg: 0,
            data_nbcfg: 0,
        }
    }
}

impl CanFdConfig {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(self.channel)
            .u8(self.tdc_mode)
            .i8(self.tdc_offset)
            .u8(self.sample_point)
            .u32(self.arb_kbps)
            .u32(self.data_kbps)
            .u8(self.flags)
            .pad(3)
            .u8(self.ctrl_type)
            .u8(self.ctrl_mode)
            .u8(self.timing_mode)
            .u8(self.opt_flags)
            .u32(self.arb_nbcfg)
            .u32(self.data_nbcfg)
            .u32(0);
        w.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<CanFdConfig, BstpError> {
        if payload.len() < 32 {
            return Err(BstpError::Truncated("CFG_SET payload"));
        }
        let mut r = Reader::new(payload, "CFG_SET payload");
        let mut config = CanFdConfig {
            channel: r.u8()?,
            tdc_mode: r.u8()?,
            tdc_offset: r.i8()?,
            sample_point: r.u8()?,
            arb_kbps: r.u32()?,
            data_kbps: r.u32()?,
            flags: r.u8()?,
            ..CanFdConfig::default()
        };
        r.skip(3)?;
        config.ctrl_type = r.u8()?;
        config.ctrl_mode = r.u8()?;
        config.timing_mode = r.u8()?;
        config.opt_flags = r.u8()?;
        config.arb_nbcfg = r.u32()?;
        config.data_nbcfg = r.u32()?;
        Ok(config)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigAck {
    pub status: u8,
    pub tdc_mode: u8,
    pub tdc_offset: i8,
    pub sample_point: u8,
    pub arb_kbps: u32,
    pub data_kbps: u32,
    pub recommended: i8,
    pub ctrl_type: u8,
    pub ctrl_mode: u8,
    pub filter_count: u8,
    pub opt_flags: u8,
    pub arb_nbcfg: u32,
    pub data_nbcfg: u32,
    pub channel: u8,
}

impl Default for ConfigAck {
    fn default() -> Self {
        Self {
            status: 0,
            tdc_mode: tdc_mode::OFF,
            tdc_offset: 0,
            sample_point: 80,
            arb_kbps: 500,
            data_kbps: 2000,
            recommended: -1,
            ctrl_type: ctrl_type::ISO_FD,
            ctrl_mode: ctrl_mode::NORMAL,
            filter_count: 0,
            opt_flags: 0x03,
            arb_nbcfg: 0,
            data_nbcfg: 0,
            channel: chn::CANFD_1,
        }
    }
}

impl ConfigAck {
    pub fn ok(&self) -> bool {
        self.status == 0
    }

    pub fn tdc_name(&self) -> String {
        tdc_mode::NAMES
            .get(self.tdc_mode as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.tdc_mode))
    }

    pub fn type_name(&self) -> String {
        ctrl_type::NAMES
            .get(self.ctrl_type as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.ctrl_type))
    }

    pub fn mode_name(&self) -> String {
        ctrl_mode::NAMES
            .get(self.ctrl_mode as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.ctrl_mode))
    }

    /// 通道号借用保留字节（老固件这里是 0，所以上位机以请求为准）。
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(self.status)
            .u8(self.tdc_mode)
            .i8(self.tdc_offset)
            .u8(self.sample_point)
            .u32(self.arb_kbps)
            .u32(self.data_kbps)
            .i8(self.recommended)
            .u8(self.channel)
            .pad(2)
            .u8(self.ctrl_type)
            .u8(self.ctrl_mode)
            .u8(self.filter_count)
            .u8(self.opt_flags)
            .u32(self.arb_nbcfg)
            .u32(self.data_nbcfg)
            .pad(4);
        w.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<ConfigAck, BstpError> {
        if payload.len() < 16 {
            return Err(BstpError::Truncated("CFG_ACK payload"));
        }
        let mut r = Reader::new(payload, "CFG_ACK payload");
        let mut ack = ConfigAck {
            status: r.u8()?,
            tdc_mode: r.u8()?,
            tdc_offset: r.i8()?,
            sample_point: r.u8()?,
            arb_kbps: r.u32()?,
            data_kbps: r.u32()?,
            recommended: r.i8()?,
            ..ConfigAck::default()
        };
        ack.channel = payload[13];
        if payload.len() >= 32 {
            let mut e = Reader::at(payload, 16, "CFG_ACK ext");
            ack.ctrl_type = e.u8()?;
            ack.ctrl_mode = e.u8()?;
            ack.filter_count = e.u8()?;
            ack.opt_flags = e.u8()?;
            ack.arb_nbcfg = e.u32()?;
            ack.data_nbcfg = e.u32()?;
        }
        Ok(ack)
    }
}

/// CFG_GET 读回的完整控制器配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfgInfo {
    pub capabilities: u32,
    pub ctrl_type: u8,
    pub ctrl_mode: u8,
    pub timing_mode: u8,
    pub sample_point: u8,
    pub tdc_mode: u8,
    pub tdc_offset: i8,
    pub filter_count: u8,
    pub opt_flags: u8,
    pub arb_kbps: u32,
    pub data_kbps: u32,
    pub arb_nbcfg: u32,
    pub data_nbcfg: u32,
    pub reserved: u32,
    pub channel: u8,
}

impl Default for CfgInfo {
    fn default() -> Self {
        Self {
            capabilities: 0,
            ctrl_type: ctrl_type::ISO_FD,
            ctrl_mode: ctrl_mode::NORMAL,
            timing_mode: 0,
            sample_point: 80,
            tdc_mode: tdc_mode::OFF,
            tdc_offset: 0,
            filter_count: 0,
            opt_flags: 0x03,
            arb_kbps: 500,
            data_kbps: 2000,
            arb_nbcfg: 0,
            data_nbcfg: 0,
            reserved: 0,
            channel: chn::CANFD_1,
        }
    }
}

const CFG_INFO_SIZE: usize = 32;

impl CfgInfo {
    pub fn supports(&self, bit: u32) -> bool {
        self.capabilities & bit != 0
    }

    pub fn type_name(&self) -> String {
        ctrl_type::NAMES
            .get(self.ctrl_type as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.ctrl_type))
    }

    pub fn mode_name(&self) -> String {
        ctrl_mode::NAMES
            .get(self.ctrl_mode as usize)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("?{}", self.ctrl_mode))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(self.capabilities)
            .u8(self.ctrl_type)
            .u8(self.ctrl_mode)
            .u8(self.timing_mode)
            .u8(self.sample_point)
            .u8(self.tdc_mode)
            .i8(self.tdc_offset)
            .u8(self.filter_count)
            .u8(self.opt_flags)
            .u32(self.arb_kbps)
            .u32(self.data_kbps)
            .u32(self.arb_nbcfg)
            .u32(self.data_nbcfg)
            .u32((self.reserved & 0xFFFF_FF00) | self.channel as u32);
        w.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<CfgInfo, BstpError> {
        if payload.len() < CFG_INFO_SIZE {
            return Err(BstpError::Truncated("CFG_INFO payload"));
        }
        let mut r = Reader::new(payload, "CFG_INFO payload");
        Ok(CfgInfo {
            capabilities: r.u32()?,
            ctrl_type: r.u8()?,
            ctrl_mode: r.u8()?,
            timing_mode: r.u8()?,
            sample_point: r.u8()?,
            tdc_mode: r.u8()?,
            tdc_offset: r.i8()?,
            filter_count: r.u8()?,
            opt_flags: r.u8()?,
            arb_kbps: r.u32()?,
            data_kbps: r.u32()?,
            arb_nbcfg: r.u32()?,
            data_nbcfg: r.u32()?,
            reserved: 0,
            channel: payload[28],
        })
    }
}

/// DEVICE_INFO 里的一个物理端点。`present` 是硬件事实，
/// 预留 ID 即使宣称了能力也绝不能路由过去。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndpointInfo {
    pub endpoint_id: u8,
    pub bus_type: u8,
    pub present: bool,
    pub mode_bits: u8,
    pub max_arb_kbps: u32,
    pub max_data_kbps: u32,
    pub feature_bits: u16,
    pub label: String,
}

impl EndpointInfo {
    pub fn bus_name(&self) -> &'static str {
        match self.bus_type {
            endpoint_bus::CAN => "CAN",
            endpoint_bus::ETHERNET => "Ethernet",
            other => {
                let _ = other;
                "?"
            }
        }
    }

    pub fn mode_text(&self) -> String {
        describe_bits(
            self.mode_bits as u32,
            &[
                "Classic", "FD", "ISO", "non-ISO", "BRS", "Listen", "Loopback",
            ],
        )
    }

    pub fn feature_text(&self) -> String {
        describe_bits(
            self.feature_bits as u32,
            &[
                "filter",
                "timestamp",
                "tx-ack",
                "e2e-pretx",
                "cyc-pause",
                "no-comp",
            ],
        )
    }

    pub fn supports_mode(&self, bit: u8) -> bool {
        self.mode_bits & bit != 0
    }
}

fn describe_bits(bits: u32, names: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if bits & (1 << index) != 0 {
            out.push(name);
        }
    }
    if out.is_empty() {
        "-".to_string()
    } else {
        out.join(", ")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    pub tlv_version: u8,
    pub model: String,
    pub hw_version: String,
    pub hw_profile: String,
    pub serial: String,
    pub firmware: String,
    pub power_policy: String,
    pub endpoints: BTreeMap<u8, EndpointInfo>,
}

impl DeviceInfo {
    pub fn present_endpoints(&self) -> Vec<&EndpointInfo> {
        self.endpoints.values().filter(|e| e.present).collect()
    }

    pub fn endpoint(&self, endpoint_id: u8) -> Option<&EndpointInfo> {
        self.endpoints.get(&endpoint_id)
    }

    pub fn encode(&self) -> Result<Vec<u8>, BstpError> {
        let mut items: Vec<u8> = Vec::new();
        for (tag, text) in [
            (1u8, &self.model),
            (2, &self.hw_version),
            (3, &self.hw_profile),
            (4, &self.serial),
            (6, &self.firmware),
            (7, &self.power_policy),
        ] {
            if text.is_empty() {
                continue;
            }
            let blob = text.as_bytes();
            if blob.len() > 255 {
                return Err(BstpError::StringTooLong(tag));
            }
            items.push(tag);
            items.push(blob.len() as u8);
            items.extend_from_slice(blob);
        }
        for info in self.endpoints.values() {
            let label = info.label.as_bytes();
            let label = &label[..label.len().min(255)];
            let mut value = Writer::new();
            value
                .u8(info.endpoint_id)
                .u8(info.bus_type)
                .u8(u8::from(info.present))
                .u8(info.mode_bits)
                .u32(info.max_arb_kbps)
                .u32(info.max_data_kbps)
                .u16(info.feature_bits)
                .u8(label.len() as u8)
                .u8(0)
                .bytes(label);
            let value = value.finish();
            items.push(5);
            items.push(value.len() as u8);
            items.extend_from_slice(&value);
        }
        let mut w = Writer::new();
        w.u8(self.tlv_version)
            .u8(self.endpoints.len() as u8)
            .u16(0)
            .bytes(&items);
        Ok(w.finish())
    }

    pub fn decode(payload: &[u8]) -> Result<DeviceInfo, BstpError> {
        if payload.len() < 4 {
            return Err(BstpError::Truncated("DEVICE_INFO payload"));
        }
        let version = payload[0];
        let count = payload[1] as usize;
        if version < 1 {
            return Err(BstpError::UnsupportedDeviceInfoVersion(version));
        }
        let mut info = DeviceInfo {
            tlv_version: version,
            ..DeviceInfo::default()
        };
        let mut offset = 4usize;
        while offset < payload.len() {
            if payload.len() - offset < 2 {
                return Err(BstpError::Truncated("DEVICE_INFO TLV"));
            }
            let tag = payload[offset];
            let length = payload[offset + 1] as usize;
            offset += 2;
            if payload.len() - offset < length {
                return Err(BstpError::Truncated("DEVICE_INFO TLV value"));
            }
            let value = &payload[offset..offset + length];
            offset += length;
            match tag {
                5 => {
                    if length < 16 {
                        return Err(BstpError::Truncated("endpoint descriptor"));
                    }
                    let mut r = Reader::new(value, "endpoint descriptor");
                    let endpoint_id = r.u8()?;
                    let bus_type = r.u8()?;
                    let present = r.u8()? != 0;
                    let mode_bits = r.u8()?;
                    let max_arb_kbps = r.u32()?;
                    let max_data_kbps = r.u32()?;
                    let feature_bits = r.u16()?;
                    let label_len = r.u8()? as usize;
                    r.skip(1)?;
                    if 16 + label_len > length {
                        return Err(BstpError::Truncated("endpoint label"));
                    }
                    if info.endpoints.contains_key(&endpoint_id) {
                        return Err(BstpError::DuplicateEndpoint(endpoint_id));
                    }
                    let label = String::from_utf8_lossy(&value[16..16 + label_len]).into_owned();
                    info.endpoints.insert(
                        endpoint_id,
                        EndpointInfo {
                            endpoint_id,
                            bus_type,
                            present,
                            mode_bits,
                            max_arb_kbps,
                            max_data_kbps,
                            feature_bits,
                            label,
                        },
                    );
                }
                1 => info.model = String::from_utf8_lossy(value).into_owned(),
                2 => info.hw_version = String::from_utf8_lossy(value).into_owned(),
                3 => info.hw_profile = String::from_utf8_lossy(value).into_owned(),
                4 => info.serial = String::from_utf8_lossy(value).into_owned(),
                6 => info.firmware = String::from_utf8_lossy(value).into_owned(),
                7 => info.power_policy = String::from_utf8_lossy(value).into_owned(),
                // 未知 TLV 忽略，保持向前兼容
                _ => {}
            }
        }
        if info.endpoints.len() != count {
            return Err(BstpError::EndpointCountMismatch {
                decoded: info.endpoints.len(),
                declared: count,
            });
        }
        Ok(info)
    }
}

/// 每个发送包的结果（TX_FRAME 带 HDR_FLAG_ACK_REQ 时固件回 TX_ACK）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxAck {
    pub count_ok: u8,
    pub count_fail: u8,
    pub first_error: u32,
    pub status: u32,
}

impl TxAck {
    pub fn ok(&self) -> bool {
        self.status == 0 && self.count_fail == 0
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(self.count_ok)
            .u8(self.count_fail)
            .pad(2)
            .u32(self.first_error)
            .u32(self.status);
        w.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<TxAck, BstpError> {
        if payload.len() < 12 {
            return Err(BstpError::Truncated("TX_ACK payload"));
        }
        let mut r = Reader::new(payload, "TX_ACK payload");
        Ok(TxAck {
            count_ok: r.u8()?,
            count_fail: r.u8()?,
            first_error: {
                r.skip(2)?;
                r.u32()?
            },
            status: r.u32()?,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterEntry {
    pub can_id: u32, // 0 + mask 0 = 放行整条总线
    pub mask: u32,
    pub extended: bool,
    pub rtr: bool,
    pub fd: bool,
}

impl FilterEntry {
    pub fn pass_all(&self) -> bool {
        self.can_id == 0 && self.mask == 0
    }
}

/// 固件发送前 E2E 组（Profile 1 / 11）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct E2EEntry {
    pub profile: u8,
    pub counter_mod: u8,
    pub byte_offset: u8,
    pub data_length_bytes: u8,
    pub data_id: u16,
    pub counter_offset_bits: u16,
    pub crc_offset_bits: u8,
    pub data_id_mode: u8,
    pub counter_bits: u8,
    pub counter_init: u32,
}

impl Default for E2EEntry {
    fn default() -> Self {
        Self {
            profile: 11,
            counter_mod: 15,
            byte_offset: 0,
            data_length_bytes: 0,
            data_id: 0,
            counter_offset_bits: 8,
            crc_offset_bits: 0,
            data_id_mode: 0,
            counter_bits: 4,
            counter_init: 0,
        }
    }
}

impl E2EEntry {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(self.profile)
            .u8(self.counter_mod)
            .u8(self.byte_offset)
            .u8(self.data_length_bytes)
            .u16(self.data_id)
            .u16(self.counter_offset_bits)
            .u8(self.crc_offset_bits)
            .u8(self.data_id_mode)
            .u8(self.counter_bits)
            .u8(0)
            .u32(self.counter_init);
        w.finish()
    }
}

/// 一个 BSTP 包。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packet {
    pub msg_type: u8,
    pub seq: u16,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn new(msg_type: u8, seq: u16, flags: u8, payload: Vec<u8>) -> Self {
        Self {
            msg_type,
            seq,
            flags,
            payload,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(MAGIC)
            .u8(VERSION)
            .u8(self.msg_type)
            .u16(self.seq)
            .u16(self.payload.len() as u16)
            .u8(self.flags)
            .u8(0)
            .bytes(&self.payload);
        w.finish()
    }

    pub fn decode(raw: &[u8]) -> Result<Packet, BstpError> {
        if raw.len() < HDR_SIZE {
            return Err(BstpError::Truncated("packet header"));
        }
        let mut r = Reader::new(raw, "packet header");
        let magic = r.u32()?;
        let ver = r.u8()?;
        let msg_type = r.u8()?;
        let seq = r.u16()?;
        let plen = r.u16()? as usize;
        let flags = r.u8()?;
        r.skip(1)?;
        if magic != MAGIC {
            return Err(BstpError::BadMagic(magic));
        }
        if ver != VERSION {
            return Err(BstpError::UnsupportedVersion(ver));
        }
        if raw.len() - HDR_SIZE < plen {
            return Err(BstpError::Truncated("packet payload"));
        }
        if raw.len() != HDR_SIZE + plen {
            return Err(BstpError::TrailingBytes {
                declared: plen,
                actual: raw.len() - HDR_SIZE,
            });
        }
        Ok(Packet {
            msg_type,
            seq,
            flags,
            payload: raw[HDR_SIZE..HDR_SIZE + plen].to_vec(),
        })
    }

    /// 把 TX_FRAME / RX_FRAME 的批量负载拆成帧列表。
    pub fn frames(&self) -> Result<Vec<Frame>, BstpError> {
        let mut out = Vec::new();
        let mut offset = 0usize;
        while offset < self.payload.len() {
            let (frame, next) = Frame::decode(&self.payload, offset)?;
            out.push(frame);
            offset = next;
        }
        Ok(out)
    }
}

/// 把帧列表按 MTU 切成多个批量包。
pub fn pack_frames(
    frames: &[Frame],
    msg_type: u8,
    mut seq: u16,
    flags: u8,
) -> Result<Vec<Packet>, BstpError> {
    // 下发方向（TX_FRAME）受固件 512 字节上限约束，上行方向仍按 MTU 切。
    let limit = if msg_type == msg_type::TX_FRAME {
        DEVICE_MAX_PAYLOAD
    } else {
        MAX_BATCH_PAYLOAD
    };
    let mut packets = Vec::new();
    let mut chunk: Vec<u8> = Vec::new();
    let mut used = 0usize;
    for frame in frames {
        let blob = frame.encode()?;
        if !chunk.is_empty() && used + blob.len() > limit {
            packets.push(Packet::new(msg_type, seq, flags, chunk));
            seq = seq.wrapping_add(1);
            chunk = Vec::new();
            used = 0;
        }
        chunk.extend_from_slice(&blob);
        used += blob.len();
    }
    if !chunk.is_empty() {
        packets.push(Packet::new(msg_type, seq, flags, chunk));
    }
    Ok(packets)
}

/// 只有总线类控制是端点作用域；射频 / 下载等仍是全局。
pub fn ctrl_packet(command: u8, arg: u16, seq: u16, channel: u8) -> Packet {
    let endpoint = if matches!(command, ctrl::BUS_ON | ctrl::BUS_OFF | ctrl::RESET) {
        channel
    } else {
        0
    };
    let mut w = Writer::new();
    w.u8(command).u8(endpoint).u16(arg);
    Packet::new(msg_type::CTRL, seq, 0, w.finish())
}

/// 兼容保留的单 ID 过滤器。
pub fn filter_packet(can_id: u32, chn: u8, action: u8, seq: u16) -> Packet {
    let entry = FilterEntry {
        can_id,
        mask: if can_id != 0 { ID_MASK } else { 0 },
        ..FilterEntry::default()
    };
    let (entries, action) = if action == filter_action::CLEAR {
        (Vec::new(), filter_action::CLEAR)
    } else {
        (vec![entry], action)
    };
    filters_packet(&entries, action, filter_target::HARDWARE, seq, chn)
}

pub fn filters_packet(
    entries: &[FilterEntry],
    action: u8,
    target: u8,
    seq: u16,
    channel: u8,
) -> Packet {
    let mut w = Writer::new();
    w.u8(action).u8(target).u8(entries.len() as u8).u8(channel);
    for entry in entries {
        let flags =
            (u8::from(entry.extended)) | (u8::from(entry.rtr) << 1) | (u8::from(entry.fd) << 2);
        w.u32(entry.can_id & ID_MASK)
            .u32(entry.mask & ID_MASK)
            .u8(flags)
            .pad(3);
    }
    Packet::new(msg_type::FILTER_SET, seq, 0, w.finish())
}

pub fn e2e_packet(entries: &[E2EEntry], seq: u16, channel: u8) -> Packet {
    let mut w = Writer::new();
    w.u8(entries.len().min(16) as u8).u8(channel).pad(2);
    for entry in entries.iter().take(16) {
        w.bytes(&entry.encode());
    }
    Packet::new(msg_type::E2E_SET, seq, 0, w.finish())
}

/// 空请求保持 CAN-FD 1 的原始线上表示。
pub fn stat_packet(channel: u8, seq: u16) -> Packet {
    let payload = if channel == chn::CANFD_1 {
        Vec::new()
    } else {
        vec![channel]
    };
    Packet::new(msg_type::STAT, seq, 0, payload)
}

pub fn cfg_get_packet(channel: u8, seq: u16) -> Packet {
    let mut w = Writer::new();
    w.u8(channel).pad(3);
    Packet::new(msg_type::CFG_GET, seq, 0, w.finish())
}

pub fn device_info_packet(seq: u16) -> Packet {
    Packet::new(msg_type::GET_DEVICE_INFO, seq, 0, Vec::new())
}

/// TX_FRAME 请求标记：让固件回 TX_ACK。
pub fn tx_ack_packet(seq: u16) -> Packet {
    Packet::new(msg_type::TX_FRAME, seq, HDR_FLAG_ACK_REQ, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_frame() -> Frame {
        Frame {
            can_id: 0x132,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
            chn: chn::CANFD_1,
            ts_us: 123_456,
            fd: true,
            brs: true,
            ..Frame::default()
        }
    }

    #[test]
    fn dlc_rounding() {
        assert_eq!(len_to_dlc(0).unwrap(), 0);
        assert_eq!(len_to_dlc(8).unwrap(), 8);
        assert_eq!(len_to_dlc(9).unwrap(), 9);
        assert_eq!(round_up_len(9).unwrap(), 12);
        assert_eq!(round_up_len(64).unwrap(), 64);
        assert!(len_to_dlc(65).is_err());
    }

    #[test]
    fn frame_round_trip() {
        let frame = sample_frame();
        let blob = frame.encode().unwrap();
        assert_eq!(blob.len(), frame.wire_size());
        let (decoded, offset) = Frame::decode(&blob, 0).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(offset, blob.len());
    }

    #[test]
    fn frame_rejects_non_zero_padding() {
        let mut blob = Frame {
            data: vec![1, 2, 3, 4, 5],
            ..sample_frame()
        }
        .encode()
        .unwrap();
        let last = blob.len() - 1;
        blob[last] = 0xAA;
        assert_eq!(Frame::decode(&blob, 0), Err(BstpError::NonZeroPadding));
    }

    #[test]
    fn packet_round_trip_and_frames() {
        let frames = vec![sample_frame(), sample_frame()];
        let packets = pack_frames(&frames, msg_type::TX_FRAME, 7, 0).unwrap();
        assert_eq!(packets.len(), 1);
        let raw = packets[0].encode();
        let packet = Packet::decode(&raw).unwrap();
        assert_eq!(packet.seq, 7);
        assert_eq!(packet.frames().unwrap(), frames);
    }

    #[test]
    fn packet_rejects_trailing_bytes() {
        let mut raw = Packet::new(msg_type::HELLO, 0, 0, vec![1, 2]).encode();
        raw.push(0);
        assert!(matches!(
            Packet::decode(&raw),
            Err(BstpError::TrailingBytes { .. })
        ));
    }

    #[test]
    fn stat_round_trip_with_queue() {
        let stat = Stat {
            uptime_us: 42,
            rx_frames: 10,
            tx_frames: 3,
            cyc_miss: 1,
            jitter_p99_us: 470,
            bus_load_permille: 123,
            err_state: err_state::ACTIVE,
            link_up: true,
            peak_load_permille: 200,
            txq_free: 8,
            wifi_power_dbm: 17,
            channel: chn::CANFD_2,
            clock_valid: true,
            tx_echo_drop: Some(1),
            rx_queue_drop: Some(2),
            rx_queue_depth: Some(3),
            tx_echo_queue_depth: Some(4),
            rx_overflow: Some(5),
            ..Stat::default()
        };
        let blob = stat.encode();
        assert_eq!(Stat::decode(&blob).unwrap(), stat);
    }

    #[test]
    fn stat_accepts_base_only() {
        let stat = Stat {
            uptime_us: 7,
            ..Stat::default()
        };
        let mut blob = stat.encode();
        blob.truncate(STAT_BASE_SIZE);
        let decoded = Stat::decode(&blob).unwrap();
        assert_eq!(decoded.uptime_us, 7);
        assert_eq!(decoded.tx_echo_drop, None);
    }

    #[test]
    fn cfg_info_round_trip() {
        let info = CfgInfo {
            capabilities: capability::ISO_FD | capability::TX_ACK,
            ctrl_type: ctrl_type::ISO_FD,
            ctrl_mode: ctrl_mode::LISTEN_ONLY,
            sample_point: 75,
            tdc_mode: tdc_mode::AUTO,
            tdc_offset: -3,
            filter_count: 4,
            arb_kbps: 500,
            data_kbps: 2000,
            channel: chn::CANFD_2,
            ..CfgInfo::default()
        };
        let blob = info.encode();
        assert_eq!(blob.len(), CFG_INFO_SIZE);
        let decoded = CfgInfo::decode(&blob).unwrap();
        assert_eq!(decoded.capabilities, info.capabilities);
        assert_eq!(decoded.ctrl_mode, info.ctrl_mode);
        assert_eq!(decoded.tdc_offset, info.tdc_offset);
        assert_eq!(decoded.channel, info.channel);
    }

    #[test]
    fn device_info_round_trip() {
        let mut info = DeviceInfo {
            tlv_version: 1,
            model: "ESP32-BusSpyTool".into(),
            firmware: "0.6.0".into(),
            power_policy: "always-on".into(),
            ..DeviceInfo::default()
        };
        info.endpoints.insert(
            chn::CANFD_1,
            EndpointInfo {
                endpoint_id: chn::CANFD_1,
                bus_type: endpoint_bus::CAN,
                present: true,
                mode_bits: endpoint_mode::FD | endpoint_mode::ISO,
                max_arb_kbps: 1000,
                max_data_kbps: 5000,
                feature_bits: endpoint_feature::TIMESTAMP,
                label: "CAN-FD 1".into(),
            },
        );
        let blob = info.encode().unwrap();
        assert_eq!(DeviceInfo::decode(&blob).unwrap(), info);
    }

    #[test]
    fn device_info_rejects_endpoint_count_mismatch() {
        let info = DeviceInfo {
            tlv_version: 1,
            ..DeviceInfo::default()
        };
        let mut blob = info.encode().unwrap();
        blob[1] = 3;
        assert!(matches!(
            DeviceInfo::decode(&blob),
            Err(BstpError::EndpointCountMismatch { .. })
        ));
    }

    #[test]
    fn ctrl_packet_scopes_bus_commands() {
        let bus = ctrl_packet(ctrl::BUS_ON, 0, 1, chn::CANFD_2);
        assert_eq!(bus.payload[1], chn::CANFD_2);
        let wifi = ctrl_packet(ctrl::WIFI_ON, 0, 1, chn::CANFD_2);
        assert_eq!(wifi.payload[1], 0);
    }

    #[test]
    fn e2e_entry_is_16_bytes() {
        assert_eq!(E2EEntry::default().encode().len(), 16);
    }

    #[test]
    fn canfd_config_round_trips() {
        let config = CanFdConfig {
            channel: chn::CANFD_2,
            tdc_mode: tdc_mode::MANUAL,
            tdc_offset: -5,
            sample_point: 80,
            arb_kbps: 1000,
            data_kbps: 5000,
            flags: 0x07,
            ctrl_type: ctrl_type::NON_ISO_FD,
            ctrl_mode: ctrl_mode::LOOPBACK,
            timing_mode: 1,
            opt_flags: 0x01,
            arb_nbcfg: 0xAABB_CCDD,
            data_nbcfg: 0x0102_0304,
        };
        assert_eq!(CanFdConfig::decode(&config.encode()).unwrap(), config);
    }

    #[test]
    fn config_ack_round_trips() {
        let ack = ConfigAck {
            status: 0,
            tdc_mode: tdc_mode::MANUAL,
            tdc_offset: 3,
            sample_point: 75,
            arb_kbps: 500,
            data_kbps: 2000,
            recommended: -1,
            ctrl_type: ctrl_type::ISO_FD,
            ctrl_mode: ctrl_mode::NORMAL,
            filter_count: 4,
            opt_flags: 0x03,
            arb_nbcfg: 0x1122_3344,
            data_nbcfg: 0x5566_7788,
            channel: chn::CANFD_2,
        };
        let blob = ack.encode();
        assert_eq!(blob.len(), 32);
        assert_eq!(blob[13], chn::CANFD_2);
        assert_eq!(ConfigAck::decode(&blob).unwrap(), ack);
    }

    #[test]
    fn tx_ack_round_trips() {
        let ack = TxAck {
            count_ok: 3,
            count_fail: 1,
            first_error: 0xDEAD_BEEF,
            status: 1,
        };
        assert_eq!(TxAck::decode(&ack.encode()).unwrap(), ack);
        assert!(!ack.ok());
    }
}
