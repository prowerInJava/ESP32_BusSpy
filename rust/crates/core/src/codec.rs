//! 与 cantools 等价的信号编解码：位区间提取/打包、复用树、截断与填充。
//!
//! 语义对齐 `cantools.database.utils.decode_data` / `encode_data` 与
//! `Message._decode` / `_encode`：
//!
//! * 解码：短帧补 0xFF、超长裁剪，越过实际数据的信号整条丢弃（不报错）；
//!   复用器按物理值向零截断取分支，未知 id 报错。
//! * 编码：本节点与选中分支的信号必须全部给值；各层按位 OR 合并，重叠信号不互相
//!   覆盖；未被任何已选信号占用的位填 `unused_bit_pattern`；原始值越界报错，
//!   取整用银行家舍入。
//!
//! cantools 按信号长名做复用父子链接，长符号下子分支会失效；这里统一用短名。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::dbc::{ByteOrder, DbcMessage, DbcSignal};

/// 不超过这个宽度的信号走 u128 快路径，更宽的走按肢体存放的任意宽度路径。
const FAST_PATH_BITS: u32 = 128;

/// 解码结果，按 cantools 的插入顺序：本节点信号在前，各复用分支在后。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalValues {
    entries: Vec<(String, f64)>,
}

impl SignalValues {
    pub fn get(&self, name: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| *value)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|(key, _)| key == name)
    }

    /// 按名字覆盖已有值，没有就追加；Override 用。
    pub fn set(&mut self, name: &str, value: f64) {
        match self.entries.iter_mut().find(|(key, _)| key == name) {
            Some(slot) => slot.1 = value,
            None => self.entries.push((name.to_string(), value)),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, f64)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), *value))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 编解码只需要信号的几何与缩放信息。
#[derive(Debug, Clone)]
struct CodecSignal {
    name: String,
    start: u32,
    length: u32,
    byte_order: ByteOrder,
    is_signed: bool,
    is_float: bool,
    scale: f64,
    offset: f64,
}

impl CodecSignal {
    fn from_signal(signal: &DbcSignal) -> Self {
        Self {
            name: signal.name.clone(),
            start: signal.start,
            length: signal.length,
            byte_order: signal.byte_order,
            is_signed: signal.is_signed,
            is_float: signal.is_float,
            scale: signal.scale,
            offset: signal.offset,
        }
    }

    fn sequential_start_bit(&self) -> u64 {
        self.byte_order.sequential_start_bit(self.start)
    }

    fn end_bit(&self) -> u64 {
        self.sequential_start_bit() + u64::from(self.length)
    }
}

#[derive(Debug, Default)]
struct Node {
    signals: Vec<usize>,
    /// (复用器信号下标, 分支 id → 子节点)，保持报文里的出现顺序。
    multiplexers: Vec<(usize, BTreeMap<i64, Node>)>,
}

/// 一条报文的编解码器。
#[derive(Debug)]
pub struct MessageCodec {
    signals: Vec<CodecSignal>,
    root: Node,
    length: usize,
    unused_bit_pattern: u8,
}

impl MessageCodec {
    pub fn new(message: &DbcMessage) -> Self {
        let signals: Vec<CodecSignal> = message
            .signals
            .iter()
            .map(CodecSignal::from_signal)
            .collect();

        let mut by_parent: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
        for (index, signal) in message.signals.iter().enumerate() {
            by_parent
                .entry(signal.multiplexer_signal.as_deref())
                .or_default()
                .push(index);
        }

        let root = build_node(message, &by_parent, None, None);

        Self {
            signals,
            root,
            length: message.length,
            unused_bit_pattern: message.unused_bit_pattern,
        }
    }

    pub fn length(&self) -> usize {
        self.length
    }

    /// 解码一帧报文。
    pub fn decode(&self, data: &[u8]) -> Result<SignalValues, String> {
        let actual = data.len();
        let mut padded = data.to_vec();
        if actual < self.length {
            padded.resize(self.length, 0xFF);
        } else if actual > self.length {
            padded.truncate(self.length);
        }

        let available_bits = if actual < self.length {
            u64::from(actual as u32) * 8
        } else {
            u64::MAX
        };

        let mut values = SignalValues::default();
        self.decode_node(&self.root, &padded, available_bits, &mut values)?;
        Ok(values)
    }

    fn decode_node(
        &self,
        node: &Node,
        data: &[u8],
        available_bits: u64,
        out: &mut SignalValues,
    ) -> Result<(), String> {
        let mut decoded: Vec<(usize, f64)> = Vec::with_capacity(node.signals.len());
        for &index in &node.signals {
            let signal = &self.signals[index];
            if signal.end_bit() > (data.len() as u64) * 8 {
                return Err(format!(
                    "信号 {} 超出报文长度（需要 {} 位，报文只有 {} 位）",
                    signal.name,
                    signal.end_bit(),
                    data.len() * 8
                ));
            }
            if signal.end_bit() > available_bits {
                // 截断帧里这一段是补出来的 0xFF，整条丢弃
                continue;
            }
            decoded.push((
                index,
                extract_raw(data, signal)? * signal.scale + signal.offset,
            ));
        }

        for (index, value) in &decoded {
            out.entries
                .push((self.signals[*index].name.clone(), *value));
        }

        for (multiplexer_index, branches) in &node.multiplexers {
            let Some((_, value)) = decoded.iter().find(|(index, _)| index == multiplexer_index)
            else {
                // 复用器信号被截断丢弃，跳过这一组
                continue;
            };
            let mux_id = value.trunc() as i64;
            let Some(branch) = branches.get(&mux_id) else {
                return Err(format!(
                    "信号 {} 的复用 id {mux_id} 未定义（可选 {:?}）",
                    self.signals[*multiplexer_index].name,
                    branches.keys().collect::<Vec<_>>()
                ));
            };
            self.decode_node(branch, data, available_bits, out)?;
        }

        Ok(())
    }

    /// 按物理值编码一帧报文；未给出的信号报错。
    pub fn encode(&self, values: &HashMap<String, f64>) -> Result<Vec<u8>, String> {
        let mut data = vec![0u8; self.length];
        let mut covered = vec![0u8; self.length];
        self.encode_node(&self.root, values, &mut data, &mut covered)?;

        for (index, byte) in data.iter_mut().enumerate() {
            *byte |= !covered[index] & self.unused_bit_pattern;
        }
        Ok(data)
    }

    fn encode_node(
        &self,
        node: &Node,
        values: &HashMap<String, f64>,
        data: &mut [u8],
        covered: &mut [u8],
    ) -> Result<(), String> {
        for &index in &node.signals {
            let signal = &self.signals[index];
            let value = *values
                .get(&signal.name)
                .ok_or_else(|| format!("缺少信号 {} 的值", signal.name))?;
            place_signal(signal, value, data, covered)?;
        }

        for (multiplexer_index, branches) in &node.multiplexers {
            let signal = &self.signals[*multiplexer_index];
            let value = *values
                .get(&signal.name)
                .ok_or_else(|| format!("缺少复用器信号 {} 的值", signal.name))?;
            let mux_id = value.trunc() as i64;
            let Some(branch) = branches.get(&mux_id) else {
                return Err(format!(
                    "复用器 {} 的 id {mux_id} 未定义（可选 {:?}）",
                    signal.name,
                    branches.keys().collect::<Vec<_>>()
                ));
            };
            self.encode_node(branch, values, data, covered)?;
        }

        Ok(())
    }
}

fn build_node(
    message: &DbcMessage,
    by_parent: &HashMap<Option<&str>, Vec<usize>>,
    parent: Option<&str>,
    multiplexer_id: Option<i64>,
) -> Node {
    let mut node = Node::default();

    for &index in by_parent.get(&parent).map(Vec::as_slice).unwrap_or(&[]) {
        let signal = &message.signals[index];
        if let Some(id) = multiplexer_id {
            let matches = signal
                .multiplexer_ids
                .as_ref()
                .map(|ids| ids.contains(&id))
                .unwrap_or(false);
            if !matches {
                continue;
            }
        }

        if signal.is_multiplexer {
            let mut children_ids: BTreeSet<i64> = BTreeSet::new();
            for &child in by_parent
                .get(&Some(signal.short_name.as_str()))
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                if let Some(ids) = &message.signals[child].multiplexer_ids {
                    children_ids.extend(ids.iter().copied());
                }
            }
            // 复用器自带值表时，每个值都是一个分支
            children_ids.extend(signal.choices.iter().map(|(value, _)| *value));

            let mut branches = BTreeMap::new();
            for id in children_ids {
                branches.insert(
                    id,
                    build_node(
                        message,
                        by_parent,
                        Some(signal.short_name.as_str()),
                        Some(id),
                    ),
                );
            }
            node.multiplexers.push((index, branches));
        }

        node.signals.push(index);
    }

    node
}

fn extract_raw(data: &[u8], signal: &CodecSignal) -> Result<f64, String> {
    if signal.length == 0 {
        return Ok(0.0);
    }
    if signal.length > FAST_PATH_BITS {
        return extract_wide(data, signal);
    }

    let length = signal.length;
    let mut raw: u128 = 0;
    match signal.byte_order {
        ByteOrder::LittleEndian => {
            for offset in 0..length {
                let position = u64::from(signal.start) + u64::from(offset);
                let byte = (position / 8) as usize;
                let bit = position % 8;
                if data[byte] >> bit & 1 == 1 {
                    raw |= 1u128 << offset;
                }
            }
        }
        ByteOrder::BigEndian => {
            let first = signal.sequential_start_bit();
            for offset in 0..length {
                let position = first + u64::from(offset);
                let byte = (position / 8) as usize;
                let bit = 7 - position % 8;
                if data[byte] >> bit & 1 == 1 {
                    raw |= 1u128 << (length - 1 - offset);
                }
            }
        }
    }

    if signal.is_float {
        return match length {
            32 => Ok(f64::from(f32::from_bits(raw as u32))),
            64 => Ok(f64::from_bits(raw as u64)),
            _ => Err(format!(
                "信号 {} 标成浮点但宽度是 {} 位（只支持 32/64 位）",
                signal.name, length
            )),
        };
    }

    if signal.is_signed {
        let value = if length == 128 {
            raw as i128
        } else {
            let sign_bit = 1u128 << (length - 1);
            if raw & sign_bit != 0 {
                (raw as i128) - (1i128 << length)
            } else {
                raw as i128
            }
        };
        Ok(value as f64)
    } else {
        Ok(raw as f64)
    }
}

/// 物理值 → 原始值；整数信号用银行家舍入。
fn scaled_to_raw(value: f64, signal: &CodecSignal) -> f64 {
    let raw = if signal.scale == 1.0 && signal.offset == 0.0 {
        value
    } else {
        (value - signal.offset) / signal.scale
    };
    if signal.is_float {
        raw
    } else {
        raw.round_ties_even()
    }
}

fn place_signal(
    signal: &CodecSignal,
    value: f64,
    data: &mut [u8],
    covered: &mut [u8],
) -> Result<(), String> {
    let length = signal.length;
    if length == 0 {
        return Ok(());
    }
    if length > FAST_PATH_BITS {
        return place_wide(signal, value, data, covered);
    }

    let raw = scaled_to_raw(value, signal);
    let bits: u128 = if signal.is_float {
        match length {
            32 => u128::from((raw as f32).to_bits()),
            64 => u128::from(raw.to_bits()),
            _ => {
                return Err(format!(
                    "信号 {} 标成浮点但宽度是 {} 位（只支持 32/64 位）",
                    signal.name, length
                ))
            }
        }
    } else {
        if !raw.is_finite() {
            return Err(format!("信号 {} 的值无法编码：{value}", signal.name));
        }
        let limit = 2f64.powi(length as i32);
        let out_of_range = if signal.is_signed {
            let half = limit / 2.0;
            raw < -half || raw >= half
        } else {
            raw < 0.0 || raw >= limit
        };
        if out_of_range {
            return Err(format!(
                "信号 {} 的原始值 {raw} 超出 {} 位{}范围",
                signal.name,
                length,
                if signal.is_signed {
                    "有符号"
                } else {
                    "无符号"
                }
            ));
        }
        if signal.is_signed {
            let mask = if length == 128 {
                u128::MAX
            } else {
                (1u128 << length) - 1
            };
            (raw as i128 as u128) & mask
        } else {
            raw as u128
        }
    };

    match signal.byte_order {
        ByteOrder::LittleEndian => {
            for offset in 0..length {
                let position = u64::from(signal.start) + u64::from(offset);
                let byte = (position / 8) as usize;
                let bit = position % 8;
                if byte >= data.len() {
                    return Err(format!("信号 {} 超出报文长度", signal.name));
                }
                if bits >> offset & 1 == 1 {
                    data[byte] |= 1 << bit;
                }
                covered[byte] |= 1 << bit;
            }
        }
        ByteOrder::BigEndian => {
            let first = signal.sequential_start_bit();
            for offset in 0..length {
                let position = first + u64::from(offset);
                let byte = (position / 8) as usize;
                let bit = 7 - position % 8;
                if byte >= data.len() {
                    return Err(format!("信号 {} 超出报文长度", signal.name));
                }
                if bits >> (length - 1 - offset) & 1 == 1 {
                    data[byte] |= 1 << bit;
                }
                covered[byte] |= 1 << bit;
            }
        }
    }

    Ok(())
}

/// 宽信号的原始值，按 64 位肢体存放，低位在前。
fn read_limbs(data: &[u8], signal: &CodecSignal) -> Vec<u64> {
    let length = signal.length as usize;
    let mut limbs = vec![0u64; length.div_ceil(64)];
    match signal.byte_order {
        ByteOrder::LittleEndian => {
            for offset in 0..length {
                let position = u64::from(signal.start) + offset as u64;
                if data[(position / 8) as usize] >> (position % 8) & 1 == 1 {
                    limbs[offset / 64] |= 1u64 << (offset % 64);
                }
            }
        }
        ByteOrder::BigEndian => {
            let first = signal.sequential_start_bit();
            for offset in 0..length {
                let position = first + offset as u64;
                if data[(position / 8) as usize] >> (7 - position % 8) & 1 == 1 {
                    let index = length - 1 - offset;
                    limbs[index / 64] |= 1u64 << (index % 64);
                }
            }
        }
    }
    limbs
}

fn limb_bit(limbs: &[u64], index: usize) -> bool {
    limbs[index / 64] >> (index % 64) & 1 == 1
}

/// 无符号宽整数 → f64，就近舍入（偶数优先），与 Python `int` 转 `float` 一致；
/// 超出 f64 范围时报错，对应 Python 侧的 OverflowError。
fn limbs_to_f64(limbs: &[u64]) -> Result<f64, String> {
    let Some(top) = limbs.iter().rposition(|limb| *limb != 0) else {
        return Ok(0.0);
    };
    let highest = top * 64 + (63 - limbs[top].leading_zeros() as usize);
    if highest < 53 {
        return Ok(limbs[0] as f64);
    }

    let mut mantissa = 0u64;
    for index in 0..53 {
        if limb_bit(limbs, highest - 52 + index) {
            mantissa |= 1u64 << index;
        }
    }
    let exponent = (highest - 52) as i32;
    if exponent > 1023 {
        return Err("数值超出 f64 范围".to_string());
    }
    let unit = 2f64.powi(exponent);
    let half = limb_bit(limbs, highest - 53);
    let sticky = (0..(highest - 53)).any(|index| limb_bit(limbs, index));
    let mut value = mantissa as f64 * unit;
    if half && (sticky || mantissa & 1 == 1) {
        value += unit;
    }
    if !value.is_finite() {
        return Err("数值超出 f64 范围".to_string());
    }
    Ok(value)
}

/// 按 `length` 位做补码取反。
fn negate_limbs(limbs: &mut [u64], length: u32) {
    for limb in limbs.iter_mut() {
        *limb = !*limb;
    }
    let mut carry = 1u64;
    for limb in limbs.iter_mut() {
        let (sum, overflow) = limb.overflowing_add(carry);
        *limb = sum;
        carry = u64::from(overflow);
        if carry == 0 {
            break;
        }
    }
    let used = length % 64;
    if used != 0 {
        if let Some(last) = limbs.last_mut() {
            *last &= (1u64 << used) - 1;
        }
    }
}

/// 把非负整数值的 f64 精确摊到位上（调用方保证已经是整数）。
fn magnitude_to_limbs(magnitude: f64, limbs: &mut [u64]) {
    if magnitude == 0.0 {
        return;
    }
    let bits = magnitude.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64 - 1075;
    let fraction = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    let dropped = (-exponent).max(0) as usize;
    for index in dropped..53 {
        if fraction >> index & 1 == 1 {
            let position = (index as i64 + exponent) as usize;
            limbs[position / 64] |= 1u64 << (position % 64);
        }
    }
}

fn extract_wide(data: &[u8], signal: &CodecSignal) -> Result<f64, String> {
    if signal.is_float {
        return Err(format!(
            "信号 {} 标成浮点但宽度是 {} 位（只支持 32/64 位）",
            signal.name, signal.length
        ));
    }
    let mut limbs = read_limbs(data, signal);
    let negative = signal.is_signed && limb_bit(&limbs, signal.length as usize - 1);
    if negative {
        negate_limbs(&mut limbs, signal.length);
    }
    let magnitude =
        limbs_to_f64(&limbs).map_err(|error| format!("信号 {}：{error}", signal.name))?;
    Ok(if negative { -magnitude } else { magnitude })
}

fn place_wide(
    signal: &CodecSignal,
    value: f64,
    data: &mut [u8],
    covered: &mut [u8],
) -> Result<(), String> {
    let length = signal.length;
    if signal.is_float {
        return Err(format!(
            "信号 {} 标成浮点但宽度是 {} 位（只支持 32/64 位）",
            signal.name, length
        ));
    }
    if signal.end_bit() > data.len() as u64 * 8 {
        return Err(format!("信号 {} 超出报文长度", signal.name));
    }

    let raw = scaled_to_raw(value, signal);
    if !raw.is_finite() {
        return Err(format!("信号 {} 的值无法编码：{value}", signal.name));
    }
    let limit = 2f64.powi(i32::try_from(length).unwrap_or(i32::MAX));
    let out_of_range = if signal.is_signed {
        let half = limit / 2.0;
        raw < -half || raw >= half
    } else {
        raw < 0.0 || raw >= limit
    };
    if out_of_range {
        return Err(format!(
            "信号 {} 的原始值 {raw} 超出 {} 位{}范围",
            signal.name,
            length,
            if signal.is_signed {
                "有符号"
            } else {
                "无符号"
            }
        ));
    }

    let bits = length as usize;
    let mut limbs = vec![0u64; bits.div_ceil(64)];
    magnitude_to_limbs(raw.abs(), &mut limbs);
    if raw < 0.0 {
        negate_limbs(&mut limbs, length);
    }

    match signal.byte_order {
        ByteOrder::LittleEndian => {
            for offset in 0..bits {
                let position = u64::from(signal.start) + offset as u64;
                let byte = (position / 8) as usize;
                let bit = (position % 8) as u32;
                if limb_bit(&limbs, offset) {
                    data[byte] |= 1 << bit;
                }
                covered[byte] |= 1 << bit;
            }
        }
        ByteOrder::BigEndian => {
            let first = signal.sequential_start_bit();
            for offset in 0..bits {
                let position = first + offset as u64;
                let byte = (position / 8) as usize;
                let bit = 7 - (position % 8) as u32;
                if limb_bit(&limbs, bits - 1 - offset) {
                    data[byte] |= 1 << bit;
                }
                covered[byte] |= 1 << bit;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbc;

    fn codec(text: &str, name: &str) -> (dbc::DbcMessage, MessageCodec) {
        let parsed = dbc::parse(text);
        let message = parsed
            .messages
            .into_iter()
            .find(|message| message.name == name)
            .unwrap_or_else(|| panic!("找不到报文 {name}"));
        let codec = MessageCodec::new(&message);
        (message, codec)
    }

    const LAYOUT: &str = r#"
BU_: ECU

BO_ 1 Layout: 8 ECU
 SG_ Le16 : 0|16@1+ (0.01,-100) [0|655.35] "km/h" ECU
 SG_ Be8 : 7|8@0+ (1,0) [0|255] "" ECU
 SG_ Signed : 16|8@1- (1,0) [-128|127] "" ECU
 SG_ Flag : 24|1@1+ (1,0) [0|1] "" ECU
 SG_ Wide : 32|32@1+ (1,0) [0|0] "" ECU
"#;

    #[test]
    fn decodes_little_and_big_endian_signals() {
        let (_, codec) = codec(LAYOUT, "Layout");
        let values = codec.decode(&[0x34, 0x12, 0xAB, 0x01, 0, 0, 0, 0]).unwrap();
        // Le16 = 0x1234 = 4660 → 4660*0.01-100 = -53.4
        assert_eq!(values.get("Le16"), Some(-53.4));
        // Be8 起始位 7 覆盖第 0 字节 → 0x34
        assert_eq!(values.get("Be8"), Some(0x34 as f64));
        // Signed = 0xAB → -85
        assert_eq!(values.get("Signed"), Some(-85.0));
        assert_eq!(values.get("Flag"), Some(1.0));
        assert_eq!(values.get("Wide"), Some(0.0));
    }

    #[test]
    fn set_overrides_existing_and_appends_unknown() {
        let (_, codec) = codec(LAYOUT, "Layout");
        let mut values = codec.decode(&[0x34, 0x12, 0xAB, 0x01, 0, 0, 0, 0]).unwrap();
        let before = values.len();
        values.set("Le16", 1.0);
        values.set("Injected", 2.0);
        assert_eq!(values.get("Le16"), Some(1.0));
        assert_eq!(values.get("Injected"), Some(2.0));
        assert_eq!(values.len(), before + 1);
    }

    #[test]
    fn decode_pads_short_frames_and_drops_missing_signals() {
        let (_, codec) = codec(LAYOUT, "Layout");
        // 只有 2 字节：Signed/Flag/Wide 落在补齐区，必须丢弃而不是读 0xFF
        let values = codec.decode(&[0x00, 0x00]).unwrap();
        assert!(values.contains("Le16"));
        assert!(values.contains("Be8"));
        assert!(!values.contains("Signed"));
        assert!(!values.contains("Flag"));
        assert!(!values.contains("Wide"));
        assert_eq!(values.len(), 2);
    }

    #[test]
    fn decode_trims_excess_payload() {
        let (_, codec) = codec(LAYOUT, "Layout");
        let values = codec.decode(&[0u8; 16]).unwrap();
        assert_eq!(values.len(), 5);
    }

    #[test]
    fn encode_ors_signals_and_pads_unused_bits() {
        let (_, codec) = codec(LAYOUT, "Layout");
        let mut values = HashMap::new();
        values.insert("Le16".to_string(), -100.0 + 0.01 * 4660.0);
        values.insert("Be8".to_string(), 0x34 as f64);
        values.insert("Signed".to_string(), -1.0);
        values.insert("Flag".to_string(), 1.0);
        values.insert("Wide".to_string(), 0.0);

        let data = codec.encode(&values).unwrap();
        // 第 3 字节只有 Flag 占 1 位，其余 7 位按 unused_bit_pattern 填 0xFF
        assert_eq!(data, vec![0x34, 0x12, 0xFF, 0xFF, 0, 0, 0, 0]);
    }

    #[test]
    fn encode_pads_uncovered_bits_with_unused_pattern() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Sparse: 4 ECU
 SG_ A : 0|4@1+ (1,0) [0|15] "" ECU
"#,
            "Sparse",
        );
        let mut values = HashMap::new();
        values.insert("A".to_string(), 0x0A as f64);
        assert_eq!(codec.encode(&values).unwrap(), vec![0xFA, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn encode_rejects_missing_and_out_of_range_signals() {
        let (_, codec) = codec(LAYOUT, "Layout");
        let mut values = HashMap::new();
        values.insert("Le16".to_string(), 0.0);
        assert!(codec.encode(&values).is_err());

        let mut values = HashMap::new();
        for name in ["Le16", "Be8", "Signed", "Flag", "Wide"] {
            values.insert(name.to_string(), 0.0);
        }
        values.insert("Signed".to_string(), 200.0);
        assert!(codec.encode(&values).is_err());
    }

    #[test]
    fn encode_uses_bankers_rounding() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Rounded: 1 ECU
 SG_ A : 0|8@1+ (1,0) [0|255] "" ECU
"#,
            "Rounded",
        );
        let mut values = HashMap::new();
        values.insert("A".to_string(), 2.5);
        assert_eq!(codec.encode(&values).unwrap()[0], 2);
        values.insert("A".to_string(), 3.5);
        assert_eq!(codec.encode(&values).unwrap()[0], 4);
    }

    #[test]
    fn multiplexed_signals_follow_the_selector() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Muxed: 8 ECU
 SG_ Selector M : 0|8@1+ (1,0) [0|255] "" ECU
 SG_ Left m0 : 8|8@1+ (1,0) [0|255] "" ECU
 SG_ Right m1 : 8|8@1+ (1,0) [0|255] "" ECU
"#,
            "Muxed",
        );

        let values = codec.decode(&[1, 0x55, 0x66, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(values.get("Selector"), Some(1.0));
        assert_eq!(values.get("Right"), Some(0x55 as f64));
        assert!(!values.contains("Left"));

        let values = codec.decode(&[0, 0x55, 0x66, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(values.get("Left"), Some(0x55 as f64));
        assert!(!values.contains("Right"));

        assert!(codec.decode(&[9, 0, 0, 0, 0, 0, 0, 0]).is_err());

        let mut encode_values = HashMap::new();
        encode_values.insert("Selector".to_string(), 1.0);
        encode_values.insert("Right".to_string(), 0x55 as f64);
        let data = codec.encode(&encode_values).unwrap();
        assert_eq!(data[0], 1);
        assert_eq!(data[1], 0x55);
        // 未选中的分支不参与，占用位仍是填充
        assert_eq!(data[2], 0xFF);
    }

    #[test]
    fn float_signals_round_trip() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Floats: 12 ECU
 SG_ F32 : 0|32@1+ (1,0) [0|0] "" ECU
 SG_ F64 : 32|64@1+ (1,0) [0|0] "" ECU

SIG_VALTYPE_ 1 F32 : 1;
SIG_VALTYPE_ 1 F64 : 2;
"#,
            "Floats",
        );
        let mut values = HashMap::new();
        values.insert("F32".to_string(), 1.5);
        values.insert("F64".to_string(), -2.25);
        let data = codec.encode(&values).unwrap();
        let decoded = codec.decode(&data).unwrap();
        assert_eq!(decoded.get("F32"), Some(1.5));
        assert_eq!(decoded.get("F64"), Some(-2.25));
    }

    #[test]
    fn overlapping_signals_are_ored_not_overwritten() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Overlap: 2 ECU
 SG_ Whole : 0|16@1+ (1,0) [0|65535] "" ECU
 SG_ High : 8|8@1+ (1,0) [0|255] "" ECU
"#,
            "Overlap",
        );
        let mut values = HashMap::new();
        values.insert("Whole".to_string(), 0x1234 as f64);
        values.insert("High".to_string(), 0xAB as f64);
        // 两层各自打包后按位 OR
        assert_eq!(codec.encode(&values).unwrap(), vec![0x34, 0xBB]);
    }

    #[test]
    fn wide_signals_beyond_the_u128_path_round_trip() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Wide: 32 ECU
 SG_ Blob : 0|200@1+ (1,0) [0|0] "" ECU
"#,
            "Wide",
        );

        // 第 24 字节的最低位是 2^192
        let mut data = vec![0u8; 32];
        data[24] = 0x01;
        assert_eq!(
            codec.decode(&data).unwrap().get("Blob"),
            Some(2f64.powi(192))
        );

        // 200 位全 1 是 2^200 - 1，就近舍入到 2^200
        assert_eq!(
            codec.decode(&[0xFF; 32]).unwrap().get("Blob"),
            Some(2f64.powi(200))
        );

        let mut values = HashMap::new();
        values.insert("Blob".to_string(), 2f64.powi(192));
        let encoded = codec.encode(&values).unwrap();
        assert_eq!(encoded[24], 0x01);
        assert!(encoded[..24].iter().all(|byte| *byte == 0));

        // 2^200 已经超出 200 位无符号范围
        values.insert("Blob".to_string(), 2f64.powi(200));
        assert!(codec.encode(&values).is_err());
    }

    #[test]
    fn message_without_signals_decodes_empty_and_encodes_pattern() {
        let (_, codec) = codec(
            r#"
BU_: ECU

BO_ 1 Empty: 3 ECU
"#,
            "Empty",
        );
        assert!(codec.decode(&[1, 2, 3]).unwrap().is_empty());
        assert_eq!(
            codec.encode(&HashMap::new()).unwrap(),
            vec![0xFF, 0xFF, 0xFF]
        );
    }
}
