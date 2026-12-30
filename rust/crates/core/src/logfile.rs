//! ASC / BLF 导入导出与离线回放。
//!
//! 导出支持 ASC 与 BLF；导入支持 ASC 与 BLF，把文件里的帧还原成 [`Frame`]，再由
//! [`ReplayPlayer`] 按原始时间间隔喂给 Trace 缓冲与帧监听。
//!
//! 回放**不创建 Device，也不打开任何串口 / UDP** —— 回放期间既不会向总线发一个
//! 字节，也收不到一个字节。分发走的是和设备监听同一套入口。

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::bstp::{len_to_dlc, Frame, DLC_TO_LEN};

/// 一次喂给 UI 的帧数上限。不限速回放时 UI 线程要靠批次间隙抢到时间片。
pub const MAX_BATCH: usize = 2000;

const CAN_MESSAGE: u32 = 1;
const LOG_CONTAINER: u32 = 10;
const CAN_ERROR_EXT: u32 = 73;
const CAN_MESSAGE2: u32 = 86;
const CAN_FD_MESSAGE: u32 = 100;
const CAN_FD_MESSAGE_64: u32 = 101;

const NO_COMPRESSION: u16 = 0;
const ZLIB_DEFLATE: u16 = 2;

const CAN_MSG_EXT: u32 = 0x8000_0000;
const CAN_ID_MASK: u32 = 0x1FFF_FFFF;
const REMOTE_FLAG: u8 = 0x80;
const EDL: u8 = 0x1;
const BRS: u8 = 0x2;
const ESI: u8 = 0x4;
const DIR: u8 = 0x1;

const TIME_TEN_MICS: u32 = 1;
const TIME_ONE_NANS: u32 = 2;

const FILE_HEADER_SIZE: usize = 144;
const FILE_HEADER_STRUCT_SIZE: usize = 72;
const OBJ_HEADER_BASE_SIZE: usize = 16;
const OBJ_HEADER_V1_SIZE: usize = 16;
const OBJ_HEADER_V2_SIZE: usize = 24;
const LOG_CONTAINER_HEADER_SIZE: usize = 16;
const CAN_MSG_SIZE: usize = 16;
const CAN_FD_MSG_SIZE: usize = 84;
const CAN_FD_MSG_64_SIZE: usize = 40;
const CAN_ERROR_EXT_SIZE: usize = 32;
const MAX_CONTAINER_SIZE: usize = 128 * 1024;

/// 导入 / 导出失败。消息直接给用户看。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFileError(pub String);

impl LogFileError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for LogFileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for LogFileError {}

impl From<std::io::Error> for LogFileError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

/// 一个已读进内存的日志文件。
#[derive(Debug)]
pub struct LogFile {
    pub path: PathBuf,
    pub frames: Vec<Frame>,
    /// 与 frames 等长：每帧在文件里的通道号（从 1 起）。
    pub channels: Vec<u32>,
}

impl LogFile {
    pub fn duration_s(&self) -> f64 {
        match (self.frames.first(), self.frames.last()) {
            (Some(first), Some(last)) => (last.ts_us as f64 - first.ts_us as f64) / 1e6,
            _ => 0.0,
        }
    }

    pub fn channel_counts(&self) -> BTreeMap<u32, usize> {
        let mut counts = BTreeMap::new();
        for number in &self.channels {
            *counts.entry(*number).or_insert(0) += 1;
        }
        counts
    }

    /// 把文件通道号换成硬件端点 ID；没给映射的通道按「通道号 - 1」兜底。
    pub fn remap(&mut self, mapping: &HashMap<u32, u32>) {
        for (frame, number) in self.frames.iter_mut().zip(self.channels.iter()) {
            let endpoint = mapping
                .get(number)
                .copied()
                .unwrap_or_else(|| number.saturating_sub(1));
            frame.chn = endpoint.min(u32::from(u8::MAX)) as u8;
        }
    }
}

/// 文件里的一条原始报文，通道号保持文件里的写法（从 1 起）。
struct RawMessage {
    timestamp: f64,
    can_id: u32,
    data: Vec<u8>,
    file_channel: u32,
    is_extended: bool,
    is_remote: bool,
    is_error: bool,
    is_rx: bool,
    is_fd: bool,
    brs: bool,
    esi: bool,
}

impl RawMessage {
    fn into_frame(self, ts_us: u64, number: u32) -> Frame {
        // python-can 的 Message 对远程帧一律清空数据，导入时同样不带数据。
        let data = if self.is_remote {
            Vec::new()
        } else {
            self.data
        };
        Frame {
            can_id: self.can_id,
            data,
            chn: number.saturating_sub(1).min(u32::from(u8::MAX)) as u8,
            ts_us,
            fd: self.is_fd,
            brs: self.brs,
            esi: self.esi,
            tx: !self.is_rx,
            // ASC 不带 x 后缀时认不出扩展帧；ID 超过 11 位必然是扩展帧。
            ide: self.is_extended || self.can_id > 0x7FF,
            rtr: self.is_remote,
            err: self.is_error,
        }
    }
}

/// 读 ASC / BLF。时间戳归一成相对文件起点的微秒数，并按时间排好序。
pub fn read_log(path: &Path) -> Result<LogFile, LogFileError> {
    let suffix = path
        .extension()
        .map(|suffix| suffix.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let raw = match suffix.as_str() {
        "blf" => read_blf(path)?,
        "asc" => read_asc(path)?,
        _ => {
            let name = if suffix.is_empty() {
                path.display().to_string()
            } else {
                suffix
            };
            return Err(LogFileError::new(format!("不支持的文件类型：{name}")));
        }
    };
    if raw.is_empty() {
        return Err(LogFileError::new("文件里没有 CAN 帧"));
    }

    let t0 = raw
        .iter()
        .map(|message| message.timestamp)
        .fold(f64::INFINITY, f64::min);
    let mut items: Vec<(u64, RawMessage)> = raw
        .into_iter()
        .map(|message| {
            // +1 微秒：波形页会跳过 ts_us <= 0 的帧，文件首帧正好落在 0 上。
            let offset = ((message.timestamp - t0) * 1e6).round_ties_even();
            let ts_us = (offset as i64 + 1).max(1) as u64;
            (ts_us, message)
        })
        .collect();
    // 文件里偶有乱序，回放必须按时间走。
    items.sort_by_key(|(ts_us, _)| *ts_us);

    let mut frames = Vec::with_capacity(items.len());
    let mut channels = Vec::with_capacity(items.len());
    for (ts_us, message) in items {
        let number = message.file_channel;
        frames.push(message.into_frame(ts_us, number));
        channels.push(number);
    }

    Ok(LogFile {
        path: path.to_path_buf(),
        frames,
        channels,
    })
}

// ---------- 导出 ----------

/// 把帧写成 ASC，返回写出的帧数。
pub fn export_asc(frames: &[Frame], path: &Path) -> Result<usize, LogFileError> {
    let mut writer = BufWriter::new(File::create(path)?);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let date = asc_date(now);
    writeln!(writer, "date {date}")?;
    writeln!(writer, "base hex  timestamps absolute")?;
    writeln!(writer, "// version 11.0.0")?;
    writeln!(writer, "internal events logged")?;
    writeln!(writer, "Begin Triggerblock {date}")?;
    writeln!(writer, "   0.000000 Start of measurement")?;

    let start_us = frames.first().map(|frame| frame.ts_us).unwrap_or(0);
    for frame in frames {
        let elapsed_us = frame.ts_us.saturating_sub(start_us);
        let timestamp = format!("{}.{:06}", elapsed_us / 1_000_000, elapsed_us % 1_000_000);
        let channel = u32::from(frame.chn) + 1;
        let direction = if frame.tx { "Tx" } else { "Rx" };
        let id = if frame.ide {
            format!("{:X}x", frame.can_id)
        } else {
            format!("{:X}", frame.can_id)
        };

        if frame.err {
            writeln!(writer, "{timestamp} {channel} ErrorFrame")?;
            continue;
        }
        if frame.fd {
            let length = frame.data.len().min(64);
            let dlc = len_to_dlc(length).unwrap_or(15);
            let brs = u8::from(frame.brs);
            let esi = u8::from(frame.esi);
            if frame.rtr {
                writeln!(
                    writer,
                    "{timestamp} CANFD {channel} {direction} {id} {brs} {esi} {dlc} 0"
                )?;
            } else {
                let data = asc_data(&frame.data[..length]);
                writeln!(
                    writer,
                    "{timestamp} CANFD {channel} {direction} {id} {brs} {esi} {dlc} {length} {data}",
                )?;
            }
        } else {
            let length = frame.data.len().min(8);
            let dlc = len_to_dlc(length).unwrap_or(8);
            if frame.rtr {
                writeln!(writer, "{timestamp} {channel} {id} {direction} r {dlc}")?;
            } else {
                let data = asc_data(&frame.data[..length]);
                writeln!(
                    writer,
                    "{timestamp} {channel} {id} {direction} d {dlc} {data}",
                )?;
            }
        }
    }
    writeln!(writer, "End TriggerBlock")?;
    writer.flush()?;
    Ok(frames.len())
}

fn asc_data(data: &[u8]) -> String {
    data.iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn asc_date(seconds: i64) -> String {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let weekday = WEEKDAYS[(days + 4).rem_euclid(7) as usize];
    let month = MONTHS[(month - 1) as usize];
    format!(
        "{weekday} {month} {day:02} {:02}:{:02}:{:02} {year:04}",
        seconds_of_day / 3600,
        seconds_of_day / 60 % 60,
        seconds_of_day % 60,
    )
}

/// 把帧写成 BLF，返回写出的帧数。
pub fn export_blf(frames: &[Frame], path: &Path) -> Result<usize, LogFileError> {
    let mut writer = BufWriter::new(File::create(path)?);
    writer.write_all(&[0u8; FILE_HEADER_SIZE])?;

    let mut buffer: Vec<u8> = Vec::new();
    let mut object_count: u32 = 0;
    let mut uncompressed_size = FILE_HEADER_SIZE as u64;
    let base_us = frames.first().map(|frame| frame.ts_us).unwrap_or(0);
    let mut stop_us: u64 = base_us;

    for frame in frames {
        // 与 ASC 导出一致：对象时间从首帧起算，文件头仍记录首帧的绝对时刻。
        stop_us = frame.ts_us;
        let object = encode_object(frame, frame.ts_us.saturating_sub(base_us) * 1000);
        if !buffer.is_empty() && buffer.len() + object.len() > MAX_CONTAINER_SIZE {
            uncompressed_size += flush_container(&mut writer, &mut buffer)?
                + (OBJ_HEADER_BASE_SIZE + LOG_CONTAINER_HEADER_SIZE) as u64;
        }
        buffer.extend_from_slice(&object);
        object_count += 1;
    }
    if !buffer.is_empty() {
        uncompressed_size += flush_container(&mut writer, &mut buffer)?
            + (OBJ_HEADER_BASE_SIZE + LOG_CONTAINER_HEADER_SIZE) as u64;
    }

    writer.flush()?;
    let file_size = writer.stream_position()?;
    writer.seek(SeekFrom::Start(0))?;
    writer.write_all(&file_header(
        file_size,
        uncompressed_size,
        object_count,
        Some(base_us),
        stop_us,
    ))?;
    writer.flush()?;
    Ok(frames.len())
}

fn encode_object(frame: &Frame, timestamp_ns: u64) -> Vec<u8> {
    // BLF / ASC 的通道号按 Vector 习惯从 1 开始，端点 0 写成通道 1。
    let channel = u32::from(frame.chn) + 1;
    let arb_id = if frame.ide {
        frame.can_id | CAN_MSG_EXT
    } else {
        frame.can_id
    };
    let mut flags = 0u8;
    if frame.rtr {
        flags |= REMOTE_FLAG;
    }
    if frame.tx {
        flags |= DIR;
    }
    // python-can 的 Message 对远程帧一律清空数据，导出时同样不带数据。
    let data: &[u8] = if frame.rtr { &[] } else { &frame.data };

    let (object_type, payload) = if frame.err {
        (CAN_ERROR_EXT, error_ext_payload(channel, arb_id, data))
    } else if frame.fd {
        let mut fd_flags = EDL;
        if frame.brs {
            fd_flags |= BRS;
        }
        if frame.esi {
            fd_flags |= ESI;
        }
        (
            CAN_FD_MESSAGE,
            fd_payload(channel, flags, arb_id, fd_flags, data),
        )
    } else {
        (CAN_MESSAGE, classic_payload(channel, flags, arb_id, data))
    };

    let header_size = OBJ_HEADER_BASE_SIZE + OBJ_HEADER_V1_SIZE;
    let object_size = (header_size + payload.len()) as u32;
    let mut out = Vec::with_capacity(object_size as usize + 3);
    out.extend_from_slice(b"LOBJ");
    out.extend_from_slice(&(header_size as u16).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&object_size.to_le_bytes());
    out.extend_from_slice(&object_type.to_le_bytes());
    out.extend_from_slice(&TIME_ONE_NANS.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&timestamp_ns.to_le_bytes());
    out.extend_from_slice(&payload);
    out.resize(out.len() + payload.len() % 4, 0);
    out
}

fn classic_payload(channel: u32, flags: u8, arb_id: u32, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(CAN_MSG_SIZE);
    payload.extend_from_slice(&(channel as u16).to_le_bytes());
    payload.push(flags);
    payload.push(data.len().min(255) as u8);
    payload.extend_from_slice(&arb_id.to_le_bytes());
    payload.extend_from_slice(&padded(data, 8));
    payload
}

fn fd_payload(channel: u32, flags: u8, arb_id: u32, fd_flags: u8, data: &[u8]) -> Vec<u8> {
    let length = data.len().min(64);
    let mut payload = Vec::with_capacity(CAN_FD_MSG_SIZE);
    payload.extend_from_slice(&(channel as u16).to_le_bytes());
    payload.push(flags);
    payload.push(len_to_dlc(length).unwrap_or(15));
    payload.extend_from_slice(&arb_id.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.push(0);
    payload.push(fd_flags);
    payload.push(length as u8);
    payload.extend_from_slice(&[0u8; 5]);
    payload.extend_from_slice(&padded(&data[..length], 64));
    payload
}

fn error_ext_payload(channel: u32, arb_id: u32, data: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(CAN_ERROR_EXT_SIZE);
    payload.extend_from_slice(&(channel as u16).to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.push(0);
    payload.push(0);
    payload.push(len_to_dlc(data.len().min(64)).unwrap_or(15));
    payload.push(0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&arb_id.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    payload.extend_from_slice(&[0u8; 2]);
    payload.extend_from_slice(&padded(data, 8));
    payload
}

fn padded(data: &[u8], size: usize) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(size, 0);
    out
}

fn flush_container(
    writer: &mut BufWriter<File>,
    buffer: &mut Vec<u8>,
) -> Result<u64, LogFileError> {
    let uncompressed_len = buffer.len() as u32;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(buffer)?;
    let compressed = encoder.finish()?;

    let object_size = (OBJ_HEADER_BASE_SIZE + LOG_CONTAINER_HEADER_SIZE + compressed.len()) as u32;
    writer.write_all(b"LOBJ")?;
    writer.write_all(&(OBJ_HEADER_BASE_SIZE as u16).to_le_bytes())?;
    writer.write_all(&1u16.to_le_bytes())?;
    writer.write_all(&object_size.to_le_bytes())?;
    writer.write_all(&LOG_CONTAINER.to_le_bytes())?;
    writer.write_all(&ZLIB_DEFLATE.to_le_bytes())?;
    writer.write_all(&[0u8; 6])?;
    writer.write_all(&uncompressed_len.to_le_bytes())?;
    writer.write_all(&[0u8; 4])?;
    writer.write_all(&compressed)?;
    writer.write_all(&vec![0u8; object_size as usize % 4])?;
    buffer.clear();
    Ok(u64::from(uncompressed_len))
}

fn file_header(
    file_size: u64,
    uncompressed_size: u64,
    object_count: u32,
    start_us: Option<u64>,
    stop_us: u64,
) -> Vec<u8> {
    let mut header = Vec::with_capacity(FILE_HEADER_SIZE);
    header.extend_from_slice(b"LOGG");
    header.extend_from_slice(&(FILE_HEADER_SIZE as u32).to_le_bytes());
    header.push(5);
    header.extend_from_slice(&[0, 0, 0]);
    header.extend_from_slice(&[2, 6, 8, 1]);
    header.extend_from_slice(&file_size.to_le_bytes());
    header.extend_from_slice(&uncompressed_size.to_le_bytes());
    header.extend_from_slice(&object_count.to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&system_time(start_us));
    header.extend_from_slice(&system_time(Some(stop_us)));
    header.resize(FILE_HEADER_SIZE, 0);
    header
}

fn system_time(ts_us: Option<u64>) -> [u8; 16] {
    let Some(ts_us) = ts_us else {
        return [0u8; 16];
    };
    let seconds = ts_us as f64 / 1e6;
    if seconds < 631_152_000.0 {
        // 不是 Unix 时间戳，文件头的时间字段留零。
        return [0u8; 16];
    }
    let total_ms = (seconds * 1000.0).round() as i64;
    let days = total_ms.div_euclid(86_400_000);
    let ms_of_day = total_ms.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    // python-can 写的是 isoweekday() % 7：周日 0，周一 1。
    let weekday = (days + 3).rem_euclid(7) + 1;
    let fields = [
        year as u16,
        month as u16,
        weekday as u16,
        day as u16,
        (ms_of_day / 3_600_000) as u16,
        (ms_of_day / 60_000 % 60) as u16,
        (ms_of_day / 1000 % 60) as u16,
        (ms_of_day % 1000) as u16,
    ];
    let mut bytes = [0u8; 16];
    for (index, field) in fields.iter().enumerate() {
        bytes[index * 2..index * 2 + 2].copy_from_slice(&field.to_le_bytes());
    }
    bytes
}

fn systemtime_to_timestamp(time: [u16; 8]) -> f64 {
    let [year, month, _weekday, day, hour, minute, second, millisecond] = time;
    if year == 0 || month == 0 || month > 12 || day == 0 || day > 31 {
        return 0.0;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return 0.0;
    }
    let days = days_from_civil(i64::from(year), u32::from(month), u32::from(day));
    days as f64 * 86_400.0
        + f64::from(hour) * 3600.0
        + f64::from(minute) * 60.0
        + f64::from(second)
        + f64::from(millisecond) / 1000.0
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

// ---------- BLF 导入 ----------

fn read_blf(path: &Path) -> Result<Vec<RawMessage>, LogFileError> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut header = [0u8; FILE_HEADER_STRUCT_SIZE];
    reader.read_exact(&mut header)?;
    if &header[0..4] != b"LOGG" {
        return Err(LogFileError::new("不是 BLF 文件（文件头不是 LOGG）"));
    }
    let header_size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let mut start_systemtime = [0u16; 8];
    for (index, field) in start_systemtime.iter_mut().enumerate() {
        let offset = 40 + index * 2;
        *field = u16::from_le_bytes(header[offset..offset + 2].try_into().unwrap());
    }
    let start_timestamp = systemtime_to_timestamp(start_systemtime);
    if header_size > FILE_HEADER_STRUCT_SIZE {
        let mut rest = vec![0u8; header_size - FILE_HEADER_STRUCT_SIZE];
        reader.read_exact(&mut rest)?;
    }

    let mut out = Vec::new();
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let mut base = [0u8; OBJ_HEADER_BASE_SIZE];
        match reader.read_exact(&mut base) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error.into()),
        }
        if &base[0..4] != b"LOBJ" {
            return Err(LogFileError::new("BLF 对象头损坏"));
        }
        let object_size = u32::from_le_bytes(base[8..12].try_into().unwrap()) as usize;
        let object_type = u32::from_le_bytes(base[12..16].try_into().unwrap());
        if object_size < OBJ_HEADER_BASE_SIZE {
            return Err(LogFileError::new("BLF 对象长度非法"));
        }
        let mut object_data = vec![0u8; object_size - OBJ_HEADER_BASE_SIZE];
        reader.read_exact(&mut object_data)?;
        let padding = object_size % 4;
        if padding > 0 {
            let mut skip = vec![0u8; padding];
            reader.read_exact(&mut skip)?;
        }

        if object_type != LOG_CONTAINER {
            continue;
        }
        if object_data.len() < LOG_CONTAINER_HEADER_SIZE {
            return Err(LogFileError::new("BLF 容器头损坏"));
        }
        let method = u16::from_le_bytes(object_data[0..2].try_into().unwrap());
        let container = &object_data[LOG_CONTAINER_HEADER_SIZE..];
        let data = match method {
            NO_COMPRESSION => container.to_vec(),
            ZLIB_DEFLATE => {
                let mut inflated = Vec::new();
                ZlibDecoder::new(container).read_to_end(&mut inflated)?;
                inflated
            }
            // 未知压缩方式，跳过这个容器。
            _ => continue,
        };
        tail.extend_from_slice(&data);
        parse_container(&mut tail, start_timestamp, &mut out)?;
    }

    Ok(out)
}

/// 解析一个容器里的对象；跨容器没解析完的部分留在 `buffer` 里等下一段。
fn parse_container(
    buffer: &mut Vec<u8>,
    start_timestamp: f64,
    out: &mut Vec<RawMessage>,
) -> Result<(), LogFileError> {
    let mut pos = 0usize;
    loop {
        let search_start = pos;
        let limit = (pos + 8).min(buffer.len());
        match find_signature(&buffer[pos..limit]) {
            Some(offset) => pos += offset,
            None => {
                if pos + 8 > buffer.len() {
                    break;
                }
                return Err(LogFileError::new("BLF 容器里找不到下一个对象"));
            }
        }
        if pos + OBJ_HEADER_BASE_SIZE > buffer.len() {
            pos = search_start;
            break;
        }
        let header_size = u16::from_le_bytes(buffer[pos + 4..pos + 6].try_into().unwrap()) as usize;
        let header_version = u16::from_le_bytes(buffer[pos + 6..pos + 8].try_into().unwrap());
        let object_size =
            u32::from_le_bytes(buffer[pos + 8..pos + 12].try_into().unwrap()) as usize;
        let object_type = u32::from_le_bytes(buffer[pos + 12..pos + 16].try_into().unwrap());
        let next_pos = pos + object_size;
        if object_size < OBJ_HEADER_BASE_SIZE || next_pos > buffer.len() {
            // 这个对象延续到下一个容器。
            pos = search_start;
            break;
        }

        let mut cursor = pos + OBJ_HEADER_BASE_SIZE;
        let (flags, timestamp) = match header_version {
            1 => {
                if cursor + OBJ_HEADER_V1_SIZE > buffer.len() {
                    pos = search_start;
                    break;
                }
                let flags = u32::from_le_bytes(buffer[cursor..cursor + 4].try_into().unwrap());
                let timestamp =
                    u64::from_le_bytes(buffer[cursor + 8..cursor + 16].try_into().unwrap());
                cursor += OBJ_HEADER_V1_SIZE;
                (flags, timestamp)
            }
            2 => {
                if cursor + OBJ_HEADER_V2_SIZE > buffer.len() {
                    pos = search_start;
                    break;
                }
                let flags = u32::from_le_bytes(buffer[cursor..cursor + 4].try_into().unwrap());
                let timestamp =
                    u64::from_le_bytes(buffer[cursor + 8..cursor + 16].try_into().unwrap());
                cursor += OBJ_HEADER_V2_SIZE;
                (flags, timestamp)
            }
            // 未知对象头版本，整条跳过。
            _ => {
                pos = next_pos;
                continue;
            }
        };

        let factor = if flags == TIME_TEN_MICS { 1e-5 } else { 1e-9 };
        let timestamp = timestamp as f64 * factor + start_timestamp;
        let payload = &buffer[cursor..next_pos];
        if let Some(message) =
            parse_object(object_type, payload, object_size, header_size, timestamp)
        {
            out.push(message);
        }
        pos = next_pos;
    }

    buffer.drain(..pos);
    Ok(())
}

fn find_signature(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|window| window == b"LOBJ")
}

fn parse_object(
    object_type: u32,
    payload: &[u8],
    object_size: usize,
    header_size: usize,
    timestamp: f64,
) -> Option<RawMessage> {
    match object_type {
        CAN_MESSAGE | CAN_MESSAGE2 => {
            if payload.len() < CAN_MSG_SIZE {
                return None;
            }
            let channel = u16::from_le_bytes(payload[0..2].try_into().unwrap());
            let flags = payload[2];
            let dlc = payload[3] as usize;
            let can_id = u32::from_le_bytes(payload[4..8].try_into().unwrap());
            let data = payload[8..8 + dlc.min(8)].to_vec();
            Some(RawMessage {
                timestamp,
                can_id: can_id & CAN_ID_MASK,
                data,
                file_channel: u32::from(channel),
                is_extended: can_id & CAN_MSG_EXT != 0,
                is_remote: flags & REMOTE_FLAG != 0,
                is_error: false,
                is_rx: flags & DIR == 0,
                is_fd: false,
                brs: false,
                esi: false,
            })
        }
        CAN_ERROR_EXT => {
            if payload.len() < CAN_ERROR_EXT_SIZE {
                return None;
            }
            let channel = u16::from_le_bytes(payload[0..2].try_into().unwrap());
            let dlc = payload[10] as usize;
            let can_id = u32::from_le_bytes(payload[16..20].try_into().unwrap());
            let data = payload[24..24 + dlc.min(8)].to_vec();
            Some(RawMessage {
                timestamp,
                can_id: can_id & CAN_ID_MASK,
                data,
                file_channel: u32::from(channel),
                is_extended: can_id & CAN_MSG_EXT != 0,
                is_remote: false,
                is_error: true,
                is_rx: true,
                is_fd: false,
                brs: false,
                esi: false,
            })
        }
        CAN_FD_MESSAGE => {
            if payload.len() < CAN_FD_MSG_SIZE {
                return None;
            }
            let channel = u16::from_le_bytes(payload[0..2].try_into().unwrap());
            let flags = payload[2];
            let can_id = u32::from_le_bytes(payload[4..8].try_into().unwrap());
            let fd_flags = payload[13];
            let valid_bytes = payload[14] as usize;
            let data = payload[20..20 + valid_bytes.min(64)].to_vec();
            Some(RawMessage {
                timestamp,
                can_id: can_id & CAN_ID_MASK,
                data,
                file_channel: u32::from(channel),
                is_extended: can_id & CAN_MSG_EXT != 0,
                is_remote: flags & REMOTE_FLAG != 0,
                is_error: false,
                is_rx: flags & DIR == 0,
                is_fd: fd_flags & EDL != 0,
                brs: fd_flags & BRS != 0,
                esi: fd_flags & ESI != 0,
            })
        }
        CAN_FD_MESSAGE_64 => {
            if payload.len() < CAN_FD_MSG_64_SIZE {
                return None;
            }
            let channel = payload[0];
            let valid_bytes = payload[2] as usize;
            let can_id = u32::from_le_bytes(payload[4..8].try_into().unwrap());
            let fd_flags = u32::from_le_bytes(payload[12..16].try_into().unwrap());
            let direction = payload[34];
            let ext_data_offset = payload[35] as usize;
            // 有效数据可能比实际带着的字节多，按 CANoe 的做法补零。
            let available = (if ext_data_offset != 0 {
                ext_data_offset
            } else {
                object_size
            })
            .saturating_sub(header_size + CAN_FD_MSG_64_SIZE);
            let data_length = valid_bytes.min(available);
            let mut data = payload[CAN_FD_MSG_64_SIZE
                ..CAN_FD_MSG_64_SIZE + data_length.min(payload.len() - CAN_FD_MSG_64_SIZE)]
                .to_vec();
            data.resize(valid_bytes, 0);
            Some(RawMessage {
                timestamp,
                can_id: can_id & CAN_ID_MASK,
                data,
                file_channel: u32::from(channel),
                is_extended: can_id & CAN_MSG_EXT != 0,
                is_remote: fd_flags & 0x0010 != 0,
                is_error: false,
                is_rx: direction == 0,
                is_fd: fd_flags & 0x1000 != 0,
                brs: fd_flags & 0x2000 != 0,
                esi: fd_flags & 0x4000 != 0,
            })
        }
        _ => None,
    }
}

// ---------- ASC 导入 ----------

fn read_asc(path: &Path) -> Result<Vec<RawMessage>, LogFileError> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut out = Vec::new();
    let mut base = 16u32;
    let mut in_header = true;
    let mut line: Vec<u8> = Vec::new();

    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let line = text.trim();

        if in_header {
            if let Some(rest) = strip_keyword(line, "date") {
                let _ = rest;
                continue;
            }
            if let Some(rest) = strip_keyword(line, "base") {
                if let Some((kind, _)) = take_token(rest) {
                    if kind.eq_ignore_ascii_case("dec") {
                        base = 10;
                    } else if kind.eq_ignore_ascii_case("hex") {
                        base = 16;
                    }
                }
                continue;
            }
            if line.starts_with("//") {
                continue;
            }
            in_header = false;
            if is_internal_events(line) {
                continue;
            }
        }

        parse_asc_line(line, base, &mut out);
    }

    Ok(out)
}

fn strip_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    if line.len() < keyword.len() || !line[..keyword.len()].eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &line[keyword.len()..];
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(rest.trim_start())
}

fn is_internal_events(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("no")
        .map(str::trim_start)
        .unwrap_or(&lower);
    let words: Vec<&str> = rest.split_whitespace().collect();
    words == ["internal", "events", "logged"]
}

fn parse_asc_line(line: &str, base: u32, out: &mut Vec<RawMessage>) {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() >= 2
        && tokens[0].eq_ignore_ascii_case("begin")
        && tokens[1].eq_ignore_ascii_case("triggerblock")
    {
        return;
    }

    // 先确认整行是报文行，再按 python-can 的规则拆字段。
    if !matches_message_line(line) {
        return;
    }
    let Some(timestamp) = tokens.first().and_then(|token| token.parse::<f64>().ok()) else {
        return;
    };
    let Some(rest) = line.find(char::is_whitespace).map(|end| &line[end..]) else {
        return;
    };
    let Some((channel, rest)) = take_token(rest) else {
        return;
    };
    let rest = rest.trim_start();
    if rest.starts_with("Start of measurement") {
        return;
    }

    if channel == "CANFD" {
        parse_asc_fd(rest, base, timestamp, out);
    } else if channel.chars().all(|value| value.is_ascii_digit()) && !channel.is_empty() {
        let Ok(file_channel) = channel.parse::<u32>() else {
            return;
        };
        parse_asc_classic(rest, base, file_channel, timestamp, out);
    }
}

fn parse_asc_classic(
    rest: &str,
    base: u32,
    file_channel: u32,
    timestamp: f64,
    out: &mut Vec<RawMessage>,
) {
    if starts_with_ignore_case(rest, "errorframe") {
        out.push(RawMessage {
            timestamp,
            can_id: 0,
            data: Vec::new(),
            file_channel,
            // 错误帧不带 ID，python-can 的 Message 默认 is_extended_id=True。
            is_extended: true,
            is_remote: false,
            is_error: true,
            is_rx: true,
            is_fd: false,
            brs: false,
            esi: false,
        });
        return;
    }

    let Some((id_text, rest)) = take_token(rest) else {
        return;
    };
    let Some((direction, rest)) = take_token(rest) else {
        return;
    };
    let Some((can_id, is_extended)) = parse_can_id(id_text, base) else {
        return;
    };
    let is_rx = direction == "Rx";

    let rest = rest.trim_start();
    if rest.starts_with('r') || rest.starts_with('R') {
        // 远程帧只有 DLC，没有数据。
        out.push(RawMessage {
            timestamp,
            can_id,
            data: Vec::new(),
            file_channel,
            is_extended,
            is_remote: true,
            is_error: false,
            is_rx,
            is_fd: false,
            brs: false,
            esi: false,
        });
        return;
    }

    let Some((_kind, rest)) = take_token(rest) else {
        return;
    };
    let Some((dlc_text, rest)) = take_token(rest) else {
        return;
    };
    let Some(dlc_code) = parse_int(dlc_text, base) else {
        return;
    };
    let dlc = dlc_to_len(dlc_code);
    let Some(data) = parse_data(rest, dlc.min(8), base) else {
        return;
    };
    out.push(RawMessage {
        timestamp,
        can_id,
        data,
        file_channel,
        is_extended,
        is_remote: false,
        is_error: false,
        is_rx,
        is_fd: false,
        brs: false,
        esi: false,
    });
}

fn parse_asc_fd(rest: &str, base: u32, timestamp: f64, out: &mut Vec<RawMessage>) {
    let Some((channel, rest)) = take_token(rest) else {
        return;
    };
    let Ok(file_channel) = channel.parse::<u32>() else {
        return;
    };
    let Some((direction, rest)) = take_token(rest) else {
        return;
    };
    let is_rx = direction == "Rx";

    if starts_with_ignore_case(rest, "errorframe") {
        out.push(RawMessage {
            timestamp,
            can_id: 0,
            data: Vec::new(),
            file_channel,
            // 错误帧不带 ID，python-can 的 Message 默认 is_extended_id=True。
            is_extended: true,
            is_remote: false,
            is_error: true,
            is_rx,
            is_fd: true,
            brs: false,
            esi: false,
        });
        return;
    }

    let Some((id_text, rest)) = take_token(rest) else {
        return;
    };
    let Some((name_or_brs, rest)) = take_token(rest) else {
        return;
    };
    let (brs_text, esi_text, dlc_text, length_text, data_text) =
        if !name_or_brs.is_empty() && name_or_brs.chars().all(|value| value.is_ascii_digit()) {
            let Some((esi, rest)) = take_token(rest) else {
                return;
            };
            let Some((dlc, rest)) = take_token(rest) else {
                return;
            };
            let Some((length, rest)) = take_token(rest) else {
                return;
            };
            (name_or_brs, esi, dlc, length, rest)
        } else {
            let Some((brs, rest)) = take_token(rest) else {
                return;
            };
            let Some((esi, rest)) = take_token(rest) else {
                return;
            };
            let Some((dlc, rest)) = take_token(rest) else {
                return;
            };
            let Some((length, rest)) = take_token(rest) else {
                return;
            };
            (brs, esi, dlc, length, rest)
        };

    let Some((can_id, is_extended)) = parse_can_id(id_text, base) else {
        return;
    };
    if parse_int(dlc_text, base).is_none() {
        return;
    }
    // 数据长度字段固定按十进制读。
    let Ok(data_length) = length_text.parse::<usize>() else {
        return;
    };

    if data_length == 0 {
        out.push(RawMessage {
            timestamp,
            can_id,
            data: Vec::new(),
            file_channel,
            is_extended,
            is_remote: true,
            is_error: false,
            is_rx,
            is_fd: true,
            brs: brs_text == "1",
            esi: esi_text == "1",
        });
        return;
    }

    let Some(data) = parse_data(data_text, data_length, base) else {
        return;
    };
    out.push(RawMessage {
        timestamp,
        can_id,
        data,
        file_channel,
        is_extended,
        is_remote: false,
        is_error: false,
        is_rx,
        is_fd: true,
        brs: brs_text == "1",
        esi: esi_text == "1",
    });
}

/// 与 python-can 的 `ASC_MESSAGE_REGEX` 等价：
/// `^\d+\.\d+\s+(\d+\s+(\w+\s+(Tx|Rx)|ErrorFrame)|CANFD)`。
fn matches_message_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut index = 0;
    let digits = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == digits || index >= bytes.len() || bytes[index] != b'.' {
        return false;
    }
    index += 1;
    let fraction = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == fraction {
        return false;
    }
    let whitespace = index;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index == whitespace {
        return false;
    }

    let rest = &line[index..];
    if starts_with_ignore_case(rest, "CANFD") {
        return true;
    }

    let rest_bytes = rest.as_bytes();
    let mut cursor = 0;
    let channel = cursor;
    while cursor < rest_bytes.len() && rest_bytes[cursor].is_ascii_digit() {
        cursor += 1;
    }
    if cursor == channel {
        return false;
    }
    let whitespace = cursor;
    while cursor < rest_bytes.len() && rest_bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if cursor == whitespace {
        return false;
    }

    let tail = &rest[cursor..];
    if starts_with_ignore_case(tail, "ErrorFrame") {
        return true;
    }

    let tail_bytes = tail.as_bytes();
    let mut cursor = 0;
    while cursor < tail_bytes.len()
        && (tail_bytes[cursor].is_ascii_alphanumeric() || tail_bytes[cursor] == b'_')
    {
        cursor += 1;
    }
    if cursor == 0 {
        return false;
    }
    let whitespace = cursor;
    while cursor < tail_bytes.len() && tail_bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if cursor == whitespace {
        return false;
    }

    let direction = &tail[cursor..];
    starts_with_ignore_case(direction, "Tx") || starts_with_ignore_case(direction, "Rx")
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn take_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    match text.find(char::is_whitespace) {
        Some(end) => Some((&text[..end], &text[end..])),
        None => Some((text, "")),
    }
}

fn parse_can_id(text: &str, base: u32) -> Option<(u32, bool)> {
    let lower = text.to_ascii_lowercase();
    let (digits, is_extended) = match lower.strip_suffix('x') {
        Some(digits) => (digits, true),
        None => (text, false),
    };
    Some((parse_int(digits, base)?, is_extended))
}

fn parse_int(text: &str, base: u32) -> Option<u32> {
    let text = text.trim();
    let text = if base == 16 {
        text.strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text)
    } else {
        text
    };
    u32::from_str_radix(text, base).ok()
}

fn parse_data(text: &str, count: usize, base: u32) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(count);
    for token in text.split_whitespace().take(count) {
        data.push(u8::try_from(parse_int(token, base)?).ok()?);
    }
    Some(data)
}

fn dlc_to_len(dlc: u32) -> usize {
    usize::from(DLC_TO_LEN[dlc.min(15) as usize])
}

// ---------- 回放 ----------

type Sink = Arc<dyn Fn(&[Frame]) + Send + Sync>;
type Callback = Arc<dyn Fn() + Send + Sync>;

struct State {
    index: usize,
    playing: bool,
    stopped: bool,
    looped: bool,
    /// 0 表示不限速。
    speed: f64,
    anchor_index: usize,
    anchor_wall: Instant,
}

struct Shared {
    state: Mutex<State>,
    cond: Condvar,
    frames: Vec<Frame>,
    sink: Sink,
    on_reset: Option<Callback>,
    on_finish: Option<Callback>,
}

/// 回放进度快照。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayState {
    pub index: usize,
    pub total: usize,
    pub playing: bool,
    pub time_s: f64,
    pub duration_s: f64,
}

/// 按原始间隔把帧喂给 sink。
///
/// sink 在回放线程里被调用，签名与设备监听一致（收一批帧）。分发时持有锁，
/// 这样 seek 与回放不会交错；批次有上限，UI 线程不会被长时间挡住。
pub struct ReplayPlayer {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ReplayPlayer {
    pub fn new(
        frames: Vec<Frame>,
        sink: Sink,
        on_reset: Option<Callback>,
        on_finish: Option<Callback>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    index: 0,
                    playing: false,
                    stopped: false,
                    looped: false,
                    speed: 1.0,
                    anchor_index: 0,
                    anchor_wall: Instant::now(),
                }),
                cond: Condvar::new(),
                frames,
                sink,
                on_reset,
                on_finish,
            }),
            thread: Mutex::new(None),
        }
    }

    pub fn total(&self) -> usize {
        self.shared.frames.len()
    }

    pub fn state(&self) -> ReplayState {
        let (index, playing) = {
            let state = self.shared.state.lock().unwrap();
            (state.index, state.playing)
        };
        let frames = &self.shared.frames;
        let time_s = if index > 0 {
            (frames[index - 1].ts_us as f64 - frames[0].ts_us as f64) / 1e6
        } else {
            0.0
        };
        let duration_s = match (frames.first(), frames.last()) {
            (Some(first), Some(last)) => (last.ts_us as f64 - first.ts_us as f64) / 1e6,
            _ => 0.0,
        };
        ReplayState {
            index,
            total: frames.len(),
            playing,
            time_s,
            duration_s,
        }
    }

    pub fn start(&self) {
        let mut handle = self.thread.lock().unwrap();
        let alive = handle
            .as_ref()
            .map(|thread| !thread.is_finished())
            .unwrap_or(false);
        if !alive {
            self.shared.state.lock().unwrap().stopped = false;
            let shared = Arc::clone(&self.shared);
            *handle = Some(
                thread::Builder::new()
                    .name("replay".to_string())
                    .spawn(move || shared.run())
                    .expect("启动回放线程失败"),
            );
        }
        drop(handle);
        self.play();
    }

    pub fn play(&self) {
        let mut state = self.shared.state.lock().unwrap();
        if state.index >= self.shared.frames.len() {
            state.index = 0;
        }
        state.playing = true;
        reanchor(&mut state);
        self.shared.cond.notify_all();
    }

    pub fn pause(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.playing = false;
        self.shared.cond.notify_all();
    }

    pub fn stop(&self) {
        {
            let mut state = self.shared.state.lock().unwrap();
            state.stopped = true;
            state.playing = false;
            self.shared.cond.notify_all();
        }
        let handle = self.thread.lock().unwrap().take();
        if let Some(handle) = handle {
            // 最多等一秒，和 Python 版的 join(timeout=1.0) 一致。
            let (sender, receiver) = std::sync::mpsc::channel();
            thread::spawn(move || {
                let _ = handle.join();
                let _ = sender.send(());
            });
            let _ = receiver.recv_timeout(Duration::from_secs(1));
        }
    }

    pub fn set_speed(&self, speed: f64) {
        let mut state = self.shared.state.lock().unwrap();
        state.speed = speed.max(0.0);
        reanchor(&mut state);
        self.shared.cond.notify_all();
    }

    pub fn set_loop(&self, looped: bool) {
        self.shared.state.lock().unwrap().looped = looped;
    }

    /// 跳到第 index 帧。向前跳只补发差量；向后跳先清空再从头重放。
    pub fn seek(&self, index: usize) {
        let frames = &self.shared.frames;
        let index = index.min(frames.len());
        let mut state = self.shared.state.lock().unwrap();
        let current = state.index;
        if index == current {
            return;
        }
        state.index = index;
        reanchor(&mut state);
        if index < current {
            if let Some(on_reset) = &self.shared.on_reset {
                on_reset();
            }
            dispatch(&self.shared, &frames[..index]);
        } else {
            dispatch(&self.shared, &frames[current..index]);
        }
        self.shared.cond.notify_all();
    }

    /// 前进 / 后退一帧。后退按跳转处理（清空后重放到目标位置）。
    pub fn step(&self, delta: i64) {
        let target = {
            let state = self.shared.state.lock().unwrap();
            state.index as i64 + delta
        };
        self.seek(target.max(0) as usize);
    }
}

fn reanchor(state: &mut State) {
    state.anchor_index = state.index;
    state.anchor_wall = Instant::now();
}

fn dispatch(shared: &Shared, frames: &[Frame]) {
    for chunk in frames.chunks(MAX_BATCH) {
        (shared.sink)(chunk);
    }
}

impl Shared {
    fn run(&self) {
        loop {
            let mut finished = false;
            {
                let mut state = self.state.lock().unwrap();
                while !state.stopped && !state.playing {
                    let (guard, _) = self
                        .cond
                        .wait_timeout(state, Duration::from_millis(200))
                        .unwrap();
                    state = guard;
                }
                if state.stopped {
                    return;
                }

                let total = self.frames.len();
                if state.index >= total {
                    if state.looped {
                        // 循环不清空历史：波形上能直接看出第二遍与第一遍的差别。
                        state.index = 0;
                        reanchor(&mut state);
                        continue;
                    }
                    state.playing = false;
                    finished = true;
                } else {
                    let batch_start = state.index;
                    let now = Instant::now();
                    while state.index < total && state.index - batch_start < MAX_BATCH {
                        if state.speed > 0.0 {
                            let delta_s = (self.frames[state.index].ts_us as f64
                                - self.frames[state.anchor_index].ts_us as f64)
                                / 1e6;
                            let due = delta_s / state.speed;
                            let elapsed = now
                                .saturating_duration_since(state.anchor_wall)
                                .as_secs_f64();
                            if due > elapsed {
                                let wait = Duration::from_secs_f64((due - elapsed).min(0.2));
                                let (guard, _) = self.cond.wait_timeout(state, wait).unwrap();
                                state = guard;
                                break;
                            }
                        }
                        state.index += 1;
                    }
                    let batch_end = state.index;
                    if batch_end > batch_start {
                        (self.sink)(&self.frames[batch_start..batch_end]);
                    }
                }
            }
            if finished {
                if let Some(on_finish) = &self.on_finish {
                    on_finish();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(can_id: u32, chn: u8, ts_us: u64, data: &[u8]) -> Frame {
        Frame {
            can_id,
            data: data.to_vec(),
            chn,
            ts_us,
            ..Frame::default()
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("busspy-logfile-tests");
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir.join(name)
    }

    const ASC: &str = r#"date Tue Dec 12 10:00:00 2024
base hex  timestamps absolute
// version 11.0.0
internal events logged
Begin Triggerblock Tue Dec 12 10:00:00 2024
   0.000000 Start of measurement
   0.010000 1  123              Rx   d 8 01 02 03 04 05 06 07 08
   0.020000 2  1F334455x        Tx   d 3 AA BB CC
   0.030000 1  ErrorFrame
   0.040000 1  200              Rx   r 8
   0.050000 CANFD   2 Rx        321  FrameName  1  0  9  12 01 02 03 04 05 06 07 08 09 0A 0B 0C
   0.060000 statistic
"#;

    #[test]
    fn asc_imports_classic_fd_error_and_remote_frames() {
        let path = temp_path("import.asc");
        std::fs::write(&path, ASC).unwrap();

        let log = read_log(&path).unwrap();
        assert_eq!(log.frames.len(), 5);
        assert_eq!(log.channels, vec![1, 2, 1, 1, 2]);
        assert_eq!(log.channel_counts().get(&1), Some(&3));
        assert_eq!(log.channel_counts().get(&2), Some(&2));

        // 时间戳归一到相对起点，且整体后移 1 微秒。
        let stamps: Vec<u64> = log.frames.iter().map(|frame| frame.ts_us).collect();
        assert_eq!(stamps, vec![1, 10_001, 20_001, 30_001, 40_001]);
        assert!((log.duration_s() - 0.04).abs() < 1e-9);

        let first = &log.frames[0];
        assert_eq!(first.can_id, 0x123);
        assert_eq!(first.chn, 0);
        assert!(!first.ide);
        assert!(!first.tx);
        assert_eq!(first.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);

        let extended = &log.frames[1];
        assert_eq!(extended.can_id, 0x1F33_4455);
        assert!(extended.ide);
        assert!(extended.tx);
        assert_eq!(extended.chn, 1);
        assert_eq!(extended.data, vec![0xAA, 0xBB, 0xCC]);

        assert!(log.frames[2].err);
        // 错误帧不带 ID，python-can 的 Message 默认 is_extended_id=True。
        assert!(log.frames[2].ide);
        assert!(log.frames[3].rtr);
        assert!(log.frames[3].data.is_empty());

        let fd = &log.frames[4];
        assert!(fd.fd);
        assert!(fd.brs);
        assert!(!fd.esi);
        assert_eq!(fd.data.len(), 12);
        assert_eq!(fd.chn, 1);

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn blf_round_trips_frames() {
        let path = temp_path("roundtrip.blf");
        let frames = vec![
            frame(0x123, 0, 1_000, &[1, 2, 3, 4, 5, 6, 7, 8]),
            Frame {
                can_id: 0x1F33_4455,
                data: vec![0xAA; 12],
                chn: 1,
                ts_us: 2_500,
                fd: true,
                brs: true,
                esi: true,
                tx: true,
                ide: true,
                rtr: false,
                err: false,
            },
            Frame {
                can_id: 0x200,
                data: Vec::new(),
                chn: 0,
                ts_us: 4_000,
                rtr: true,
                ..Frame::default()
            },
            Frame {
                can_id: 0x300,
                data: vec![0x55; 3],
                chn: 0,
                ts_us: 5_000,
                err: true,
                ..Frame::default()
            },
        ];

        assert_eq!(export_blf(&frames, &path).unwrap(), frames.len());
        let log = read_log(&path).unwrap();
        assert_eq!(log.frames.len(), frames.len());
        assert_eq!(log.channels, vec![1, 2, 1, 1]);

        for (written, read) in frames.iter().zip(log.frames.iter()) {
            assert_eq!(read.can_id, written.can_id);
            assert_eq!(read.data, written.data);
            assert_eq!(read.chn, written.chn);
            assert_eq!(read.fd, written.fd);
            assert_eq!(read.brs, written.brs);
            assert_eq!(read.esi, written.esi);
            assert_eq!(read.tx, written.tx);
            assert_eq!(read.ide, written.ide);
            assert_eq!(read.rtr, written.rtr);
            assert_eq!(read.err, written.err);
        }
        // 相对间隔保持不变。
        for (written, read) in frames.iter().zip(log.frames.iter()) {
            assert_eq!(
                read.ts_us - log.frames[0].ts_us,
                written.ts_us - frames[0].ts_us
            );
        }

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn exports_start_at_zero_regardless_of_first_frame_offset() {
        let frames = vec![
            frame(0x123, 0, 1, &[1, 2]),
            frame(0x124, 0, 1_501, &[3]),
            frame(0x125, 1, 12_345, &[4, 5]),
        ];

        let blf = temp_path("rebase.blf");
        export_blf(&frames, &blf).unwrap();
        let raw = read_blf(&blf).unwrap();
        assert!(
            raw[0].timestamp.abs() < 1e-9,
            "BLF 首帧应落在 0，实际 {}",
            raw[0].timestamp
        );
        assert!((raw[1].timestamp - 0.0015).abs() < 1e-9);
        assert!((raw[2].timestamp - 0.012_344).abs() < 1e-9);

        let asc = temp_path("rebase.asc");
        export_asc(&frames, &asc).unwrap();
        let text = std::fs::read_to_string(&asc).unwrap();
        assert!(text.contains("\n0.000000 1 123 "));
        assert!(text.contains("\n0.001500 1 124 "));
        assert!(text.contains("\n0.012344 2 125 "));

        std::fs::remove_file(&blf).unwrap();
        std::fs::remove_file(&asc).unwrap();
    }

    #[test]
    fn asc_round_trips_frames() {
        let path = temp_path("roundtrip.asc");
        let frames = vec![
            frame(0x123, 0, 1_000, &[1, 2, 3, 4, 5, 6, 7, 8]),
            Frame {
                can_id: 0x1F33_4455,
                data: vec![0xAA; 12],
                chn: 1,
                ts_us: 2_500,
                fd: true,
                brs: true,
                esi: true,
                tx: true,
                ide: true,
                ..Frame::default()
            },
            Frame {
                can_id: 0x200,
                data: Vec::new(),
                chn: 0,
                ts_us: 4_000,
                rtr: true,
                ..Frame::default()
            },
            Frame {
                can_id: 0x300,
                data: vec![0x55; 3],
                chn: 0,
                ts_us: 5_000,
                err: true,
                ..Frame::default()
            },
        ];

        assert_eq!(export_asc(&frames, &path).unwrap(), frames.len());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("CANFD"));
        assert!(text.contains("ErrorFrame"));
        assert!(text.contains("1F334455x"));

        let log = read_log(&path).unwrap();
        assert_eq!(log.frames.len(), frames.len());
        assert_eq!(log.channels, vec![1, 2, 1, 1]);
        for (written, read) in frames.iter().zip(log.frames.iter()) {
            if !written.err {
                assert_eq!(read.can_id, written.can_id);
                assert_eq!(read.data, written.data);
                assert_eq!(read.ide, written.ide);
            }
            assert_eq!(read.chn, written.chn);
            assert_eq!(read.fd, written.fd);
            assert_eq!(read.brs, written.brs);
            assert_eq!(read.esi, written.esi);
            assert_eq!(read.tx, written.tx);
            assert_eq!(read.rtr, written.rtr);
            assert_eq!(read.err, written.err);
        }
        for (written, read) in frames.iter().zip(log.frames.iter()) {
            assert_eq!(
                read.ts_us - log.frames[0].ts_us,
                written.ts_us - frames[0].ts_us
            );
        }

        std::fs::remove_file(&path).unwrap();
    }

    /// 通道号约定：文件里从 1 起，文件通道 = 端点 + 1；导入按「文件通道 - 1」还原端点。
    #[test]
    fn file_channels_are_endpoint_plus_one() {
        let path = temp_path("endpoints.blf");
        let frames = vec![
            frame(0x123, 0, 1_000, &[1, 2, 3]),
            frame(0x456, 3, 2_000, &[4, 5, 6]),
        ];
        export_blf(&frames, &path).unwrap();
        let log = read_log(&path).unwrap();
        assert_eq!(log.channels, vec![1, 4]);
        assert_eq!(
            log.frames.iter().map(|frame| frame.chn).collect::<Vec<_>>(),
            vec![0, 3]
        );
        std::fs::remove_file(&path).unwrap();

        // 文件通道写成 1、2 的第三方文件：端点 0、1。
        let third = temp_path("third_party.blf");
        let frames = vec![frame(0x123, 0, 1_000, &[1]), frame(0x456, 1, 2_000, &[2])];
        export_blf(&frames, &third).unwrap();
        let log = read_log(&third).unwrap();
        assert_eq!(log.channels, vec![1, 2]);
        assert_eq!(
            log.frames.iter().map(|frame| frame.chn).collect::<Vec<_>>(),
            vec![0, 1]
        );
        std::fs::remove_file(&third).unwrap();
    }

    #[test]
    fn remote_frames_carry_no_payload() {
        let path = temp_path("remote.blf");
        let frames = vec![Frame {
            can_id: 0x200,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
            chn: 0,
            ts_us: 1_000,
            rtr: true,
            ..Frame::default()
        }];

        export_blf(&frames, &path).unwrap();
        let log = read_log(&path).unwrap();
        assert!(log.frames[0].rtr);
        assert!(log.frames[0].data.is_empty());

        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn unknown_suffix_and_empty_files_report_errors() {
        let path = temp_path("unknown.txt");
        std::fs::write(&path, "nothing").unwrap();
        let error = read_log(&path).unwrap_err();
        assert!(error.0.contains("不支持的文件类型"));

        let empty = temp_path("empty.asc");
        std::fs::write(
            &empty,
            "date Tue Dec 12 10:00:00 2024\ninternal events logged\n",
        )
        .unwrap();
        assert_eq!(read_log(&empty).unwrap_err().0, "文件里没有 CAN 帧");

        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&empty).unwrap();
    }

    #[test]
    fn remap_falls_back_to_channel_minus_one() {
        let mut log = LogFile {
            path: PathBuf::from("mem.asc"),
            frames: vec![frame(1, 9, 1, &[]), frame(2, 9, 2, &[])],
            channels: vec![1, 3],
        };
        let mut mapping = HashMap::new();
        mapping.insert(3u32, 5u32);
        log.remap(&mapping);
        assert_eq!(log.frames[0].chn, 0);
        assert_eq!(log.frames[1].chn, 5);
    }

    #[test]
    fn replay_dispatches_everything_at_unlimited_speed() {
        let frames: Vec<Frame> = (0..5u32)
            .map(|index| frame(index, 0, u64::from(index) * 1000, &[index as u8]))
            .collect();
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink_received = Arc::clone(&received);
        let (sender, receiver) = std::sync::mpsc::channel();
        let player = ReplayPlayer::new(
            frames.clone(),
            Arc::new(move |batch: &[Frame]| {
                sink_received.lock().unwrap().extend_from_slice(batch);
            }),
            None,
            Some(Arc::new(move || {
                let _ = sender.send(());
            })),
        );
        player.set_speed(0.0);
        player.start();

        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("回放应结束");
        assert_eq!(*received.lock().unwrap(), frames);
        assert_eq!(player.state().index, 5);
        assert!(!player.state().playing);
        player.stop();
    }

    #[test]
    fn seek_forward_feeds_the_gap_and_backward_resets() {
        let frames: Vec<Frame> = (0..4u32)
            .map(|index| frame(index, 0, u64::from(index) * 1000, &[index as u8]))
            .collect();
        let received = Arc::new(Mutex::new(Vec::new()));
        let sink_received = Arc::clone(&received);
        let reset_received = Arc::clone(&received);
        let resets = Arc::new(Mutex::new(0usize));
        let reset_counter = Arc::clone(&resets);
        let player = ReplayPlayer::new(
            frames.clone(),
            Arc::new(move |batch: &[Frame]| {
                sink_received.lock().unwrap().extend_from_slice(batch);
            }),
            // 向后跳时由调用方清空缓冲，和界面上的做法一致。
            Some(Arc::new(move || {
                *reset_counter.lock().unwrap() += 1;
                reset_received.lock().unwrap().clear();
            })),
            None,
        );

        player.seek(2);
        assert_eq!(*received.lock().unwrap(), frames[..2]);
        assert_eq!(*resets.lock().unwrap(), 0);

        player.seek(3);
        assert_eq!(*received.lock().unwrap(), frames[..3]);

        player.seek(1);
        assert_eq!(*resets.lock().unwrap(), 1);
        assert_eq!(*received.lock().unwrap(), frames[..1]);
        assert_eq!(player.state().index, 1);

        player.step(-1);
        assert_eq!(player.state().index, 0);
        assert!(received.lock().unwrap().is_empty());

        player.step(2);
        assert_eq!(player.state().index, 2);
        assert_eq!(*received.lock().unwrap(), frames[..2]);
    }
}
