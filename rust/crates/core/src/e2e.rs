//! E2E Protect/Check —— 与 Python 版 `core/e2e.py` 逐算法对齐。
//!
//! 支持两种布局：
//!
//! * legacy `PROFILE_G`：CRC 覆盖 DataID + counter + 每个受保护信号值，counter 模 15；
//! * 标准 AUTOSAR profile 1 / 2 / 4 / 5 / 6 / 7 / 11 / 22。
//!
//! Profile G 保持历史语义「先自增再写入」；标准 profile 用 AUTOSAR 顺序：
//! 先写当前 counter 再自增（第一帧保护后 counter 为 0）。
//!
//! 已知答案向量与 `tools/e2e_vectors.py` 一致，见本文件底部测试。

// ---------------------------------------------------------------------------
// CRC 原语
// ---------------------------------------------------------------------------

pub fn crc8(data: &[u8], init: u8, xorout: u8, polynomial: u8) -> u8 {
    let mut crc = init;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ polynomial
            } else {
                crc << 1
            };
        }
    }
    crc ^ xorout
}

/// CRC8/SAE-J1850 "zero" 变体：poly 0x1D，init 0，无收尾异或。
pub fn crc8_sae_j1850_zero(data: &[u8]) -> u8 {
    crc8(data, 0x00, 0x00, 0x1D)
}

pub fn crc8_sae_j1850(data: &[u8]) -> u8 {
    crc8(data, 0xFF, 0xFF, 0x1D)
}

/// CRC8/AUTOSAR (H2F)：poly 0x2F，init 0xFF，xorout 0xFF。
pub fn crc8_autosar(data: &[u8]) -> u8 {
    crc8(data, 0xFF, 0xFF, 0x2F)
}

pub fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CRC32/AUTOSAR：poly 0xF4ACFB13（反射后 0xC8DF352F），init/xorout 0xFFFFFFFF。
pub fn crc32_autosar(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xC8DF_352F
            } else {
                crc >> 1
            };
        }
    }
    crc ^ 0xFFFF_FFFF
}

/// Profile 7 用的 CRC64（CRC-64/XZ 参数）。
pub fn crc64_autosar(data: &[u8]) -> u64 {
    const POLY: u64 = 0xC96C_5795_D787_0F42;
    let mut crc: u64 = u64::MAX;
    for &byte in data {
        crc ^= byte as u64;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ POLY
            } else {
                crc >> 1
            };
        }
    }
    crc ^ u64::MAX
}

/// 历史命名保留：Profile 1 的 CRC8，按 DataIDMode 拼 DataID 字节。
pub fn profile1_crc8(
    data_id: u32,
    data: &[u8],
    data_id_mode: i32,
    counter: Option<u64>,
) -> Result<u8, String> {
    let low = (data_id & 0xFF) as u8;
    let high = ((data_id >> 8) & 0xFF) as u8;
    let id_bytes: Vec<u8> = match data_id_mode {
        0 => vec![low, high],
        1 => {
            let counter = counter.ok_or("Profile 1 ALT 模式需要 counter")?;
            vec![if counter % 2 == 0 { low } else { high }]
        }
        2 => vec![low],
        3 => vec![low, 0],
        other => return Err(format!("不支持的 Profile 1 DataIDMode: {other}")),
    };
    let mut feed = id_bytes;
    feed.extend_from_slice(data);
    Ok(crc8_sae_j1850_zero(&feed))
}

pub fn profile11_crc8(data_id: u32, data: &[u8]) -> u8 {
    let mut feed = vec![(data_id & 0xFF) as u8, 0x00];
    feed.extend_from_slice(data);
    crc8(&feed, 0x00, 0x00, 0x1D)
}

pub fn profile4_crc32(data: &[u8]) -> u32 {
    crc32_autosar(data)
}

// ---------------------------------------------------------------------------
// 信号位辅助（legacy G 组）
// ---------------------------------------------------------------------------

/// 单个信号值最多支持的位宽。CAN-FD 帧里超过 128 位的信号在 DBC 中极罕见，
/// 这里直接放弃而不是给一个错的数。
pub const MAX_SIGNAL_BITS: usize = 128;

fn is_little_endian(byte_order: &str) -> bool {
    let lowered = byte_order.to_lowercase();
    lowered.starts_with('l') || lowered.starts_with('i')
}

/// DBC 起始位序列；Motorola 时 MSB 在前。
pub fn signal_positions(start_bit: usize, length: usize, byte_order: &str) -> Vec<usize> {
    if length == 0 {
        return Vec::new();
    }
    if is_little_endian(byte_order) {
        return (start_bit..start_bit + length).collect();
    }
    let mut positions = Vec::with_capacity(length);
    let mut position = start_bit;
    for _ in 0..length {
        positions.push(position);
        if position % 8 == 0 {
            position += 15;
        } else {
            position -= 1;
        }
    }
    positions
}

/// 读一个 DBC 信号。数据被截断（越界）时返回 0，与 Python 版一致。
pub fn read_signal(data: &[u8], start_bit: usize, length: usize, byte_order: &str) -> u128 {
    if length == 0 || length > MAX_SIGNAL_BITS {
        return 0;
    }
    let positions = signal_positions(start_bit, length, byte_order);
    let mut value: u128 = 0;
    for (index, position) in positions.iter().enumerate() {
        let byte_index = position / 8;
        if byte_index >= data.len() {
            return 0;
        }
        let bit = ((data[byte_index] >> (position % 8)) & 1) as u128;
        value |= bit << (length - 1 - index);
    }
    value
}

/// 写一个 DBC 信号。越界的位直接跳过。
pub fn write_signal(
    data: &mut [u8],
    start_bit: usize,
    length: usize,
    byte_order: &str,
    value: u128,
) {
    if length == 0 || length > MAX_SIGNAL_BITS {
        return;
    }
    let positions = signal_positions(start_bit, length, byte_order);
    for (index, position) in positions.iter().enumerate() {
        let byte_index = position / 8;
        if byte_index >= data.len() {
            continue;
        }
        let bit = (value >> (length - 1 - index)) & 1;
        let mask = 1u8 << (position % 8);
        if bit == 1 {
            data[byte_index] |= mask;
        } else {
            data[byte_index] &= !mask;
        }
    }
}

/// 在绝对位偏移处写一个 Intel（LSB 递增）字段。
pub fn write_bits(data: &mut [u8], bit_offset: usize, length: usize, value: u128) {
    for index in 0..length {
        let bit_index = bit_offset + index;
        let byte_index = bit_index / 8;
        if byte_index >= data.len() {
            return;
        }
        let bit = if index < MAX_SIGNAL_BITS {
            (value >> index) & 1
        } else {
            0
        };
        let mask = 1u8 << (bit_index % 8);
        if bit == 1 {
            data[byte_index] |= mask;
        } else {
            data[byte_index] &= !mask;
        }
    }
}

/// 在绝对位偏移处读一个 Intel（LSB 递增）字段；越界时返回已读到的部分。
pub fn read_bits(data: &[u8], bit_offset: usize, length: usize) -> u128 {
    let mut value: u128 = 0;
    for index in 0..length {
        let bit_index = bit_offset + index;
        let byte_index = bit_index / 8;
        if byte_index >= data.len() {
            return value;
        }
        if index < MAX_SIGNAL_BITS {
            value |= (((data[byte_index] >> (bit_index % 8)) & 1) as u128) << index;
        }
    }
    value
}

fn value_to_bytes(value: u128, nbytes: usize, big_endian: bool) -> Vec<u8> {
    let mut out = vec![0u8; nbytes];
    for (index, slot) in out.iter_mut().enumerate() {
        let shift = if big_endian {
            (nbytes - 1 - index) * 8
        } else {
            index * 8
        };
        *slot = if shift < 128 {
            ((value >> shift) & 0xFF) as u8
        } else {
            0
        };
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct E2ESignal {
    pub name: String,
    pub start_bit: usize,
    pub length: usize,
    pub byte_order: String,
    pub is_counter: bool,
}

impl E2ESignal {
    pub fn new(
        name: impl Into<String>,
        start_bit: usize,
        length: usize,
        byte_order: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            start_bit,
            length,
            byte_order: byte_order.into(),
            is_counter: false,
        }
    }

    pub fn read(&self, data: &[u8]) -> u128 {
        read_signal(data, self.start_bit, self.length, &self.byte_order)
    }

    pub fn write(&self, data: &mut [u8], value: u128) {
        write_signal(data, self.start_bit, self.length, &self.byte_order, value);
    }
}

fn counter_width_for(profile: &str) -> usize {
    match profile {
        "1" | "11" | "2" | "22" => 4,
        "4" => 16,
        "5" | "6" => 8,
        "7" => 32,
        _ => 4,
    }
}

fn counter_mod_for(profile: &str) -> u64 {
    match profile {
        "1" | "11" => 15,
        "2" | "22" => 16,
        "4" => 65_536,
        "5" | "6" => 256,
        "7" => 4_294_967_296,
        _ => 15,
    }
}

fn counter_max_invalid_for(profile: &str) -> u128 {
    match profile {
        "1" | "11" => 0x0F,
        "2" | "22" => 0xFF,
        "4" => 0xFFFF,
        "5" | "6" => 0xFF,
        "7" => 0xFFFF_FFFF,
        _ => 0x0F,
    }
}

/// 归一化 profile 名：G / 1 / 2 / 4 / 5 / 6 / 7 / 11 / 22，认不出的一律按 G。
pub fn normalise_profile(profile: &str) -> String {
    let mut text = profile.trim().to_uppercase();
    if text.is_empty() {
        text = "G".to_string();
    }
    if let Some(rest) = text.strip_prefix("PROFILE_") {
        text = rest.to_string();
    }
    let text = text.trim().to_string();
    if text == "G" || text == "PROFILEG" {
        return "G".to_string();
    }
    for number in ["22", "11", "7", "6", "5", "4", "2", "1"] {
        if text == number || text == format!("P{number}") || text == format!("P0{number}") {
            return number.to_string();
        }
    }
    "G".to_string()
}

/// 故障注入：故意写坏 CRC 或 counter，用来验证对端/自检能发现。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fault {
    #[default]
    None,
    Crc,
    Counter,
}

impl Fault {
    pub fn parse(text: &str) -> Fault {
        match text.trim().to_lowercase().as_str() {
            "crc" => Fault::Crc,
            "counter" => Fault::Counter,
            _ => Fault::None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Fault::None => "none",
            Fault::Crc => "crc",
            Fault::Counter => "counter",
        }
    }
}

#[derive(Debug, Clone)]
pub struct E2EGroup {
    pub name: String,
    /// 归一化后的 profile：G / 1 / 2 / 4 / 5 / 6 / 7 / 11 / 22
    pub profile: String,
    pub data_id: u32,
    pub signals: Vec<E2ESignal>,
    pub crc_signal: Option<E2ESignal>,
    pub counter_signal: Option<E2ESignal>,
    /// 标准 profile 布局；偏移相对 `byte_offset`（ARXML 来源的组用绝对偏移，byte_offset = 0）
    pub byte_offset: usize,
    pub data_length_bits: usize,
    pub crc_offset_bits: usize,
    pub counter_offset_bits: usize,
    /// -1 表示未指定：Profile 1 默认 DATAID_LOW(2)，其他默认 BOTH(0)
    pub data_id_mode: i32,
    pub counter_mod: u64,
    pub data_id_list: [u8; 16],
    pub fault: Fault,
    pub last_rx_counter: Option<u64>,
}

impl E2EGroup {
    pub fn new(name: impl Into<String>, profile: &str, data_id: u32) -> Self {
        let profile = normalise_profile(profile);
        let data_id_mode = default_data_id_mode(&profile);
        let counter_mod = counter_mod_for(&profile);
        Self {
            name: name.into(),
            profile,
            data_id,
            signals: Vec::new(),
            crc_signal: None,
            counter_signal: None,
            byte_offset: 0,
            data_length_bits: 0,
            crc_offset_bits: 0,
            counter_offset_bits: 8,
            data_id_mode,
            counter_mod,
            data_id_list: [0u8; 16],
            fault: Fault::None,
            last_rx_counter: None,
        }
    }

    /// 显式指定 DataIDMode；负数表示沿用该 profile 的默认值。
    pub fn set_data_id_mode(&mut self, mode: i32) {
        self.data_id_mode = if mode < 0 {
            default_data_id_mode(&self.profile)
        } else {
            mode
        };
    }

    /// 覆盖 counter 模数；0 表示沿用该 profile 的默认值。
    pub fn set_counter_mod(&mut self, counter_mod: u64) {
        self.counter_mod = if counter_mod == 0 {
            counter_mod_for(&self.profile)
        } else {
            counter_mod
        };
    }

    pub fn is_standard(&self) -> bool {
        self.profile != "G"
    }

    pub fn counter_width(&self) -> usize {
        counter_width_for(&self.profile)
    }

    pub fn next_counter(&self, counter: u64) -> u64 {
        (counter + 1) % self.counter_mod.max(1)
    }

    fn protected_length(&self, data_len: usize, limit: usize) -> usize {
        let mut length = if self.data_length_bits > 0 {
            self.data_length_bits / 8
        } else {
            data_len
        };
        length = length.min(data_len);
        if limit > 0 {
            length = length.min(limit);
        }
        length
    }

    fn payload_values(&self, data: &[u8]) -> Vec<(u128, usize)> {
        let mut values = Vec::new();
        for signal in &self.signals {
            if self.crc_signal.as_ref() == Some(signal)
                || self.counter_signal.as_ref() == Some(signal)
                || signal.is_counter
            {
                continue;
            }
            values.push((signal.read(data), signal.length));
        }
        values
    }

    // -- legacy Profile G -------------------------------------------------

    fn apply_g(&mut self, data: &mut [u8], counter: u64) -> u64 {
        let counter = self.next_counter(counter);
        if let Some(signal) = &self.counter_signal {
            signal.write(data, counter as u128);
        }
        let mut crc_input: Vec<u8> = Vec::new();
        crc_input.extend_from_slice(&(self.data_id as u16).to_le_bytes());
        crc_input.push((counter & 0xFF) as u8);
        for (value, length) in self.payload_values(data) {
            let nbytes = std::cmp::max(1, length.div_ceil(8));
            crc_input.extend_from_slice(&value_to_bytes(value, nbytes, false));
        }
        let crc = crc8(&crc_input, 0xFF, 0x00, 0x1D);
        if let Some(signal) = &self.crc_signal {
            signal.write(data, crc as u128);
        }
        match self.fault {
            Fault::Counter => {
                if let Some(signal) = &self.counter_signal {
                    signal.write(data, 0x0F);
                }
            }
            Fault::Crc => {
                if let Some(signal) = &self.crc_signal {
                    signal.write(data, 0xFF);
                }
            }
            Fault::None => {}
        }
        counter
    }

    fn check_g(&self, data: &[u8], counter: Option<u64>) -> (bool, Option<u64>) {
        let Some(crc_signal) = &self.crc_signal else {
            return (false, None);
        };
        let actual = crc_signal.read(data);
        let counter_value = match counter {
            Some(value) => value,
            None => self
                .counter_signal
                .as_ref()
                .map(|signal| signal.read(data) as u64)
                .unwrap_or(0),
        };
        let mut crc_input: Vec<u8> = Vec::new();
        crc_input.extend_from_slice(&(self.data_id as u16).to_le_bytes());
        crc_input.push((counter_value & 0xFF) as u8);
        for (value, length) in self.payload_values(data) {
            let nbytes = std::cmp::max(1, length.div_ceil(8));
            crc_input.extend_from_slice(&value_to_bytes(value, nbytes, false));
        }
        let expected = crc8(&crc_input, 0xFF, 0x00, 0x1D);
        let reported = self
            .counter_signal
            .as_ref()
            .map(|signal| signal.read(data) as u64);
        (actual == expected as u128, reported)
    }

    // -- 标准 profile -----------------------------------------------------

    fn apply_standard(&mut self, data: &mut [u8], counter: u64) {
        match self.profile.as_str() {
            "1" | "11" => self.apply_p01_p11(data, counter),
            "2" | "22" => self.apply_p02_p22(data, counter),
            "4" => self.apply_p04(data, counter),
            "5" => self.apply_p05(data, counter),
            "6" => self.apply_p06(data, counter),
            "7" => self.apply_p07(data, counter),
            _ => {}
        }
    }

    fn write_counter_field(&self, data: &mut [u8], bit_offset: usize, length: usize, value: u128) {
        let mask = if length >= 128 {
            u128::MAX
        } else {
            (1u128 << length) - 1
        };
        write_bits(data, bit_offset, length, value & mask);
    }

    fn write_crc_field(
        &self,
        data: &mut [u8],
        bit_offset: usize,
        width: usize,
        value: u128,
        big_endian: bool,
    ) {
        let nbytes = std::cmp::max(1, width / 8);
        if bit_offset % 8 == 0 {
            let start = bit_offset / 8;
            let blob = value_to_bytes(value, nbytes, big_endian);
            for (index, byte) in blob.iter().enumerate() {
                if start + index < data.len() {
                    data[start + index] = *byte;
                }
            }
        } else {
            self.write_counter_field(data, bit_offset, width, value);
        }
    }

    fn apply_p01_p11(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start >= data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 0);
        let crc_bit = start * 8 + self.crc_offset_bits;
        let counter_bit = start * 8 + self.counter_offset_bits;
        let mut mode = self.data_id_mode.max(0);
        if self.profile == "11" && mode != 0 && mode != 3 {
            mode = 0;
        }
        self.write_counter_field(data, counter_bit, self.counter_width(), counter as u128);
        let low = (self.data_id & 0xFF) as u8;
        let high = ((self.data_id >> 8) & 0xFF) as u8;
        let mut feed: Vec<u8> = Vec::new();
        if mode == 3 {
            feed.extend_from_slice(&[low, 0x00]);
            // DataID 高半字节随 counter 头字节一起走
            write_bits(
                data,
                counter_bit + 4,
                4,
                ((self.data_id >> 8) & 0x0F) as u128,
            );
        } else if mode == 1 && self.profile == "1" {
            feed.push(if counter % 2 == 0 { low } else { high });
        } else if mode == 2 && self.profile == "1" {
            feed.push(low);
        } else {
            feed.extend_from_slice(&[low, high]);
        }
        if start + 1 < length {
            feed.extend_from_slice(&data[start + 1..length]);
        }
        let crc = crc8_sae_j1850_zero(&feed);
        self.write_crc_field(data, crc_bit, 8, crc as u128, false);
        match self.fault {
            Fault::Crc => self.write_crc_field(data, crc_bit, 8, 0xFF, false),
            Fault::Counter => self.write_counter_field(
                data,
                counter_bit,
                self.counter_width(),
                counter_max_invalid_for(&self.profile),
            ),
            Fault::None => {}
        }
    }

    fn apply_p02_p22(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start >= data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 0);
        let crc_bit = start * 8 + self.crc_offset_bits;
        let counter_bit = start * 8 + self.counter_offset_bits;
        self.write_counter_field(data, counter_bit, self.counter_width(), counter as u128);
        let entry = self.data_id_list[(counter & 0x0F) as usize];
        let mut feed: Vec<u8> = Vec::new();
        if start + 1 < length {
            feed.extend_from_slice(&data[start + 1..length]);
        }
        feed.push(entry);
        let crc = crc8_autosar(&feed);
        self.write_crc_field(data, crc_bit, 8, crc as u128, false);
        match self.fault {
            Fault::Crc => self.write_crc_field(data, crc_bit, 8, 0xFF, false),
            Fault::Counter => self.write_counter_field(
                data,
                counter_bit,
                self.counter_width(),
                counter_max_invalid_for(&self.profile),
            ),
            Fault::None => {}
        }
    }

    fn apply_p04(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start + 12 > data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 0);
        let total = data.len() as u16;
        data[start..start + 2].copy_from_slice(&total.to_be_bytes());
        data[start + 2..start + 4].copy_from_slice(&(counter as u16).to_be_bytes());
        data[start + 4..start + 8].copy_from_slice(&self.data_id.to_be_bytes());
        let mut feed: Vec<u8> = data[..start + 8].to_vec();
        if start + 12 < length {
            feed.extend_from_slice(&data[start + 12..length]);
        }
        let crc = crc32_autosar(&feed);
        data[start + 8..start + 12].copy_from_slice(&crc.to_be_bytes());
        match self.fault {
            Fault::Crc => data[start + 8..start + 12].copy_from_slice(&[0xFF; 4]),
            Fault::Counter => data[start + 2..start + 4].copy_from_slice(&[0xFF, 0xFF]),
            Fault::None => {}
        }
    }

    fn apply_p05(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start + 4 > data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 56);
        data[start + 2] = (counter & 0xFF) as u8;
        let mut feed: Vec<u8> = data[..start].to_vec();
        if start + 2 < length {
            feed.extend_from_slice(&data[start + 2..length]);
        }
        feed.extend_from_slice(&(self.data_id as u16).to_le_bytes());
        let crc = crc16_ccitt(&feed);
        data[start..start + 2].copy_from_slice(&crc.to_le_bytes());
        match self.fault {
            Fault::Crc => data[start..start + 2].copy_from_slice(&[0xFF, 0xFF]),
            Fault::Counter => data[start + 2] = 0xFF,
            Fault::None => {}
        }
    }

    fn apply_p06(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start + 5 > data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 0);
        let total = data.len() as u16;
        data[start + 2..start + 4].copy_from_slice(&total.to_be_bytes());
        data[start + 4] = (counter & 0xFF) as u8;
        let mut feed: Vec<u8> = data[..start].to_vec();
        if start + 2 < length {
            feed.extend_from_slice(&data[start + 2..length]);
        }
        feed.extend_from_slice(&(self.data_id as u16).to_be_bytes());
        let crc = crc16_ccitt(&feed);
        data[start..start + 2].copy_from_slice(&crc.to_be_bytes());
        match self.fault {
            Fault::Crc => data[start..start + 2].copy_from_slice(&[0xFF, 0xFF]),
            Fault::Counter => data[start + 4] = 0xFF,
            Fault::None => {}
        }
    }

    fn apply_p07(&mut self, data: &mut [u8], counter: u64) {
        let start = self.byte_offset;
        if start + 20 > data.len() {
            return;
        }
        let length = self.protected_length(data.len(), 0);
        let total = data.len() as u32;
        data[start + 8..start + 12].copy_from_slice(&total.to_be_bytes());
        data[start + 12..start + 16].copy_from_slice(&(counter as u32).to_be_bytes());
        data[start + 16..start + 20].copy_from_slice(&self.data_id.to_be_bytes());
        let mut feed: Vec<u8> = data[..start].to_vec();
        if start + 8 < length {
            feed.extend_from_slice(&data[start + 8..length]);
        }
        let crc = crc64_autosar(&feed);
        data[start..start + 8].copy_from_slice(&crc.to_be_bytes());
        match self.fault {
            Fault::Crc => data[start..start + 8].copy_from_slice(&[0xFF; 8]),
            Fault::Counter => data[start + 12..start + 16].copy_from_slice(&[0xFF; 4]),
            Fault::None => {}
        }
    }

    // -- 对外 protect / check ---------------------------------------------

    /// 写入 E2E 字段，返回下一帧应使用的 counter。
    pub fn apply(&mut self, data: &mut [u8], counter: u64) -> u64 {
        if !self.is_standard() {
            return self.apply_g(data, counter);
        }
        self.apply_standard(data, counter);
        self.next_counter(counter)
    }

    /// 只读校验，返回 (CRC 是否正确, 帧里的 counter)。
    pub fn check(&self, data: &[u8], counter: Option<u64>) -> (bool, Option<u64>) {
        if !self.is_standard() {
            return self.check_g(data, counter);
        }
        let (rx_crc, rx_counter) = self.read_fields(data);
        let expected = self.expected_crc(data, rx_counter);
        let ok = match (rx_crc, expected) {
            (Some(actual), Some(expected)) => actual == expected,
            _ => false,
        };
        (ok, rx_counter)
    }

    fn read_fields(&self, data: &[u8]) -> (Option<u128>, Option<u64>) {
        let start = self.byte_offset;
        match self.profile.as_str() {
            "1" | "11" | "2" | "22" => {
                let crc_bit = start * 8 + self.crc_offset_bits;
                let counter_bit = start * 8 + self.counter_offset_bits;
                (
                    Some(read_bits(data, crc_bit, 8)),
                    Some(read_bits(data, counter_bit, 4) as u64),
                )
            }
            "4" => {
                if start + 12 > data.len() {
                    return (None, None);
                }
                let crc = u32::from_be_bytes([
                    data[start + 8],
                    data[start + 9],
                    data[start + 10],
                    data[start + 11],
                ]);
                let counter = u16::from_be_bytes([data[start + 2], data[start + 3]]);
                (Some(crc as u128), Some(counter as u64))
            }
            "5" => {
                if start + 4 > data.len() {
                    return (None, None);
                }
                let crc = u16::from_le_bytes([data[start], data[start + 1]]);
                (Some(crc as u128), Some(data[start + 2] as u64))
            }
            "6" => {
                if start + 5 > data.len() {
                    return (None, None);
                }
                let crc = u16::from_be_bytes([data[start], data[start + 1]]);
                (Some(crc as u128), Some(data[start + 4] as u64))
            }
            "7" => {
                if start + 20 > data.len() {
                    return (None, None);
                }
                let mut crc_bytes = [0u8; 8];
                crc_bytes.copy_from_slice(&data[start..start + 8]);
                let crc = u64::from_be_bytes(crc_bytes);
                let counter = u32::from_be_bytes([
                    data[start + 12],
                    data[start + 13],
                    data[start + 14],
                    data[start + 15],
                ]);
                (Some(crc as u128), Some(counter as u64))
            }
            _ => (None, None),
        }
    }

    fn expected_crc(&self, data: &[u8], counter: Option<u64>) -> Option<u128> {
        let start = self.byte_offset;
        let length = self.protected_length(data.len(), 0);
        match self.profile.as_str() {
            "1" | "11" => {
                let mut mode = self.data_id_mode.max(0);
                if self.profile == "11" && mode != 0 && mode != 3 {
                    mode = 0;
                }
                let low = (self.data_id & 0xFF) as u8;
                let high = ((self.data_id >> 8) & 0xFF) as u8;
                let mut feed: Vec<u8> = Vec::new();
                if mode == 3 {
                    feed.extend_from_slice(&[low, 0x00]);
                } else if mode == 1 {
                    let counter = counter.unwrap_or(0);
                    feed.push(if counter % 2 == 0 { low } else { high });
                } else if mode == 2 {
                    feed.push(low);
                } else {
                    feed.extend_from_slice(&[low, high]);
                }
                if start + 1 < length {
                    feed.extend_from_slice(&data[start + 1..length]);
                }
                Some(crc8_sae_j1850_zero(&feed) as u128)
            }
            "2" | "22" => {
                let entry = self.data_id_list[(counter.unwrap_or(0) & 0x0F) as usize];
                let mut feed: Vec<u8> = Vec::new();
                if start + 1 < length {
                    feed.extend_from_slice(&data[start + 1..length]);
                }
                feed.push(entry);
                Some(crc8_autosar(&feed) as u128)
            }
            "4" => {
                let mut feed: Vec<u8> = data[..(start + 8).min(data.len())].to_vec();
                if start + 12 < length {
                    feed.extend_from_slice(&data[start + 12..length]);
                }
                Some(crc32_autosar(&feed) as u128)
            }
            "5" => {
                let limit = length.min(56);
                let mut feed: Vec<u8> = data[..start.min(data.len())].to_vec();
                if start + 2 < limit {
                    feed.extend_from_slice(&data[start + 2..limit]);
                }
                feed.extend_from_slice(&(self.data_id as u16).to_le_bytes());
                Some(crc16_ccitt(&feed) as u128)
            }
            "6" => {
                let mut feed: Vec<u8> = data[..start.min(data.len())].to_vec();
                if start + 2 < length {
                    feed.extend_from_slice(&data[start + 2..length]);
                }
                feed.extend_from_slice(&(self.data_id as u16).to_be_bytes());
                Some(crc16_ccitt(&feed) as u128)
            }
            "7" => {
                let mut feed: Vec<u8> = data[..start.min(data.len())].to_vec();
                if start + 8 < length {
                    feed.extend_from_slice(&data[start + 8..length]);
                }
                Some(crc64_autosar(&feed) as u128)
            }
            _ => None,
        }
    }

    /// AUTOSAR 连续性检查；第一帧建立基准。
    pub fn counter_ok(&mut self, counter: Option<u64>, max_delta: u64) -> bool {
        let Some(counter) = counter else {
            return false;
        };
        let Some(last) = self.last_rx_counter else {
            self.last_rx_counter = Some(counter);
            return true;
        };
        let delta = (counter as i128 - last as i128).rem_euclid(self.counter_mod.max(1) as i128);
        self.last_rx_counter = Some(counter);
        delta <= max_delta as i128
    }
}

fn default_data_id_mode(profile: &str) -> i32 {
    if profile == "1" {
        2
    } else {
        0
    }
}

/// 一条报文上的全部 E2E 组。
#[derive(Debug, Clone)]
pub struct E2EConfig {
    pub message_name: String,
    pub groups: Vec<E2EGroup>,
    pub counters: Vec<u64>,
    pub fault: Fault,
}

impl E2EConfig {
    pub fn new(message_name: impl Into<String>, groups: Vec<E2EGroup>) -> Self {
        let counters = vec![0; groups.len()];
        Self {
            message_name: message_name.into(),
            groups,
            counters,
            fault: Fault::None,
        }
    }

    fn sync_counters(&mut self) {
        while self.counters.len() < self.groups.len() {
            self.counters.push(0);
        }
    }

    /// 保护一帧，返回新数据。
    pub fn apply(&mut self, data: &[u8]) -> Vec<u8> {
        self.sync_counters();
        let mut out = data.to_vec();
        for index in 0..self.groups.len() {
            if self.fault != Fault::None {
                self.groups[index].fault = self.fault;
            }
            let counter = self.counters[index];
            self.counters[index] = self.groups[index].apply(&mut out, counter);
        }
        out
    }

    /// 只校验 CRC，不改状态。
    pub fn check(&self, data: &[u8]) -> Vec<(String, bool, Option<u64>)> {
        self.groups
            .iter()
            .map(|group| {
                let (ok, counter) = group.check(data, None);
                (group.name.clone(), ok, counter)
            })
            .collect()
    }

    /// 校验 CRC + counter 连续性。
    pub fn check_continuity(&mut self, data: &[u8]) -> Vec<(String, bool, Option<u64>, bool)> {
        self.groups
            .iter_mut()
            .map(|group| {
                let (ok, counter) = group.check(data, None);
                let continuity = group.counter_ok(counter, 1);
                (group.name.clone(), ok, counter, continuity)
            })
            .collect()
    }

    pub fn all_ok(&mut self, data: &[u8]) -> bool {
        self.check_continuity(data)
            .iter()
            .all(|(_, ok, _, continuity)| *ok && *continuity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(profile: &str) -> E2EGroup {
        E2EGroup::new("REF", profile, 0)
    }

    fn protect(
        profile: &str,
        data: &[u8],
        counter: u64,
        configure: impl FnOnce(&mut E2EGroup),
    ) -> (Vec<u8>, E2EGroup) {
        let mut cfg = group(profile);
        configure(&mut cfg);
        let mut out = data.to_vec();
        cfg.apply(&mut out, counter);
        (out, cfg)
    }

    fn hex(data: &[u8]) -> String {
        data.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn crc_known_answers() {
        assert_eq!(crc8_sae_j1850(b"123456789"), 0x4B);
        assert_eq!(crc8_sae_j1850(&[0u8; 4]), 0x59);
        assert_eq!(crc8_autosar(b"123456789"), 0xDF);
        assert_eq!(crc16_ccitt(b"123456789"), 0x29B1);
        assert_eq!(crc32_autosar(b"123456789"), 0x1697_D06A);
        assert_eq!(crc64_autosar(b"123456789"), 0x995D_C9BB_DF19_39FA);
    }

    #[test]
    fn profile_1_and_11_both_mode() {
        for profile in ["1", "11"] {
            let extra_mode = if profile == "1" { Some(0) } else { None };
            let (first, cfg) = protect(profile, &[0u8; 8], 0, |cfg| {
                cfg.data_id = 0x0123;
                if let Some(mode) = extra_mode {
                    cfg.set_data_id_mode(mode);
                }
            });
            assert_eq!(hex(&first), "cc00000000000000", "P{profile} #1");
            let (second, _) = protect(profile, &[0u8; 8], 1, |cfg| {
                cfg.data_id = 0x0123;
                if let Some(mode) = extra_mode {
                    cfg.set_data_id_mode(mode);
                }
            });
            assert_eq!(hex(&second), "9101000000000000", "P{profile} #2");
            assert_eq!(cfg.check(&first, None), (true, Some(0)));
        }
    }

    #[test]
    fn profile_1_default_mode_is_low() {
        let (data, _) = protect("1", &[0u8; 8], 0, |cfg| cfg.data_id = 0x0123);
        assert_eq!(hex(&data), "ce00000000000000");
        assert_eq!(profile1_crc8(0x0123, &[0u8; 7], 2, None).unwrap(), 0xCE);
        assert_eq!(profile1_crc8(0x0123, &[0u8; 7], 0, None).unwrap(), 0xCC);
    }

    #[test]
    fn profile_1_alt_low_nibble_and_profile_11_nibble() {
        let (alt0, _) = protect("1", &[0u8; 8], 0, |cfg| {
            cfg.data_id = 0x0123;
            cfg.set_data_id_mode(1);
        });
        let (alt1, _) = protect("1", &[0u8; 8], 1, |cfg| {
            cfg.data_id = 0x0123;
            cfg.set_data_id_mode(1);
        });
        assert_eq!(hex(&alt0), "ce00000000000000");
        assert_eq!(hex(&alt1), "0201000000000000");

        let (low0, _) = protect("1", &[0u8; 8], 0, |cfg| {
            cfg.data_id = 0x0123;
            cfg.set_data_id_mode(2);
        });
        let (low1, _) = protect("1", &[0u8; 8], 1, |cfg| {
            cfg.data_id = 0x0123;
            cfg.set_data_id_mode(2);
        });
        assert_eq!(hex(&low0), "ce00000000000000");
        assert_eq!(hex(&low1), "9301000000000000");

        for profile in ["1", "11"] {
            let (nib0, cfg) = protect(profile, &[0u8; 8], 0, |cfg| {
                cfg.data_id = 0x0123;
                cfg.set_data_id_mode(3);
            });
            let (nib1, _) = protect(profile, &[0u8; 8], 1, |cfg| {
                cfg.data_id = 0x0123;
                cfg.set_data_id_mode(3);
            });
            assert_eq!(hex(&nib0), "2a10000000000000", "P{profile} nibble #1");
            assert_eq!(hex(&nib1), "7711000000000000", "P{profile} nibble #2");
            assert!(cfg.check(&nib0, None).0);
        }
    }

    #[test]
    fn profile_2_and_22() {
        let (p02, _) = protect("2", &[0u8; 8], 1, |_| {});
        assert_eq!(hex(&p02), "4501000000000000");

        let mut list = [0u8; 16];
        for (index, slot) in list.iter_mut().enumerate() {
            *slot = index as u8;
        }
        let (p02b, _) = protect("2", &[0, 2, 2, 3, 4, 5, 6, 7], 2, |cfg| {
            cfg.data_id_list = list;
        });
        assert_eq!(hex(&p02b), "bc02020304050607");

        let mut list22 = [0u8; 16];
        for (index, slot) in list22.iter_mut().enumerate() {
            *slot = (index + 1) as u8;
        }
        for (counter, expected) in [
            (1u64, 0x1Bu8),
            (2, 0x98),
            (3, 0x31),
            (4, 0x0D),
            (5, 0x18),
            (15, 0xCD),
            (0, 0x0E),
        ] {
            let (data, _) = protect("22", &[0u8; 8], counter, |cfg| {
                cfg.data_id_list = list22;
            });
            assert_eq!(data[0], expected, "P22 counter {counter}");
        }
    }

    #[test]
    fn profile_4_5_6_7() {
        let (p04a, cfg4) = protect("4", &[0u8; 16], 0, |cfg| cfg.data_id = 0x0A0B_0C0D);
        let (p04b, _) = protect("4", &[0u8; 16], 1, |cfg| cfg.data_id = 0x0A0B_0C0D);
        assert_eq!(hex(&p04a), "001000000a0b0c0d862b055600000000");
        assert_eq!(hex(&p04b), "001000010a0b0c0da58e680700000000");
        assert_eq!(cfg4.check(&p04a, None), (true, Some(0)));

        let (p05a, cfg5) = protect("5", &[0u8; 8], 0, |cfg| cfg.data_id = 0x1234);
        let (p05b, _) = protect("5", &[0u8; 8], 1, |cfg| cfg.data_id = 0x1234);
        assert_eq!(hex(&p05a), "1cca000000000000");
        assert_eq!(hex(&p05b), "cf8d010000000000");
        assert_eq!(cfg5.check(&p05a, None), (true, Some(0)));

        let (p06a, cfg6) = protect("6", &[0u8; 8], 0, |cfg| cfg.data_id = 0x1234);
        let (p06b, _) = protect("6", &[0u8; 8], 1, |cfg| cfg.data_id = 0x1234);
        assert_eq!(hex(&p06a), "b155000800000000");
        assert_eq!(hex(&p06b), "f4f5000801000000");
        assert_eq!(cfg6.check(&p06a, None), (true, Some(0)));

        let (p07a, cfg7) = protect("7", &[0u8; 24], 0, |cfg| cfg.data_id = 0x0A0B_0C0D);
        let (p07b, _) = protect("7", &[0u8; 24], 1, |cfg| cfg.data_id = 0x0A0B_0C0D);
        assert_eq!(
            hex(&p07a),
            "1fb2e737fcedbcd900000018000000000a0b0c0d00000000"
        );
        assert_eq!(
            hex(&p07b),
            "7bde7268b8e9bc2700000018000000010a0b0c0d00000000"
        );
        assert_eq!(cfg7.check(&p07a, None), (true, Some(0)));
    }

    #[test]
    fn fault_injection_and_continuity() {
        let mut cfg = group("11");
        cfg.data_id = 0x0123;
        cfg.set_data_id_mode(3);
        cfg.fault = Fault::Crc;
        let mut data = [0u8; 8];
        cfg.apply(&mut data, 0);
        let crc = data[0];
        cfg.fault = Fault::None;
        assert!(!cfg.check(&data, None).0, "P11 CRC 故障必须被发现");
        assert_eq!(crc, 0xFF);

        let mut cfg = group("11");
        cfg.data_id = 0x0123;
        cfg.set_data_id_mode(3);
        cfg.fault = Fault::Counter;
        let mut data = [0u8; 8];
        cfg.apply(&mut data, 0);
        cfg.fault = Fault::None;
        assert_eq!(data[1] & 0x0F, 0x0F);

        let mut cfg = group("11");
        cfg.data_id = 0x0123;
        cfg.set_data_id_mode(3);
        let mut frame0 = [0u8; 8];
        cfg.apply(&mut frame0, 0);
        assert!(cfg.counter_ok(Some(0), 1));
        assert!(cfg.counter_ok(Some(0), 1));
        assert!(cfg.counter_ok(Some(1), 1));
        assert!(!cfg.counter_ok(Some(3), 1));

        let mut group = group("11");
        group.data_id = 0x0123;
        group.set_data_id_mode(3);
        let mut config = E2EConfig::new("Msg", vec![group]);
        let frame = config.apply(&[0u8; 8]);
        let results = config.check_continuity(&frame);
        assert_eq!(results[0].1, true);
        assert_eq!(results[0].2, Some(0));
        assert_eq!(results[0].3, true);
    }

    #[test]
    fn signal_bit_helpers_round_trip() {
        // Intel：起始位 4，长度 12
        let mut data = [0u8; 4];
        write_signal(&mut data, 4, 12, "Intel", 0xABC);
        assert_eq!(read_signal(&data, 4, 12, "Intel"), 0xABC);

        // Motorola：起始位是 MSB
        let mut data = [0u8; 4];
        write_signal(&mut data, 7, 12, "Motorola", 0xABC);
        assert_eq!(read_signal(&data, 7, 12, "Motorola"), 0xABC);

        let mut data = [0u8; 4];
        write_bits(&mut data, 9, 6, 0x2A);
        assert_eq!(read_bits(&data, 9, 6), 0x2A);
    }

    #[test]
    fn truncated_data_reads_zero_and_writes_skip() {
        assert_eq!(read_signal(&[0xFF], 8, 8, "Intel"), 0);
        let mut data = [0u8; 1];
        write_signal(&mut data, 8, 8, "Intel", 0xFF);
        assert_eq!(data, [0u8; 1]);
    }

    #[test]
    fn profile_names_normalise() {
        assert_eq!(normalise_profile("PROFILE_11"), "11");
        assert_eq!(normalise_profile("p01"), "1");
        assert_eq!(normalise_profile("P22"), "22");
        assert_eq!(normalise_profile("PROFILEG"), "G");
        assert_eq!(normalise_profile(""), "G");
        assert_eq!(normalise_profile("9"), "G");
    }

    #[test]
    fn legacy_g_profile_protects_and_checks() {
        let counter = E2ESignal::new("DemoCntr", 0, 4, "Intel");
        let crc = E2ESignal::new("DemoChks", 4, 8, "Intel");
        let payload = E2ESignal::new("DemoValue", 12, 12, "Intel");
        let mut cfg = E2EGroup::new("Guard", "G", 0x0123);
        cfg.signals = vec![counter.clone(), crc.clone(), payload.clone()];
        cfg.counter_signal = Some(counter);
        cfg.crc_signal = Some(crc);

        let mut data = [0u8; 8];
        write_signal(&mut data, 12, 12, "Intel", 0x123);
        let next = cfg.apply(&mut data, 0);
        assert_eq!(next, 1, "G 先自增再写入");
        let (ok, counter_value) = cfg.check(&data, None);
        assert!(ok);
        assert_eq!(counter_value, Some(1));
    }
}
