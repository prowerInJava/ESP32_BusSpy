//! BSTP 传输层：USB CDC（字节流）与 UDP（数据报）两条路。
//!
//! USB CDC 是字节流、没有包边界，靠 BSTP 头自带的 magic + payload_len 做流式重同步，
//! 不需要 SLIP/COBS 转义。UDP 天然有包边界，一个数据报就是一个 BSTP 包。

use std::io::{Read, Write};
use std::net::UdpSocket;
use std::time::Duration;

use crate::bstp::{BstpError, Packet, HDR_SIZE, MAGIC};

pub const MAX_PAYLOAD: usize = 2048;
/// 等待伪造 / 超长长度时的硬上限，防止缓冲区无限增长。
pub const MAX_STREAM_BUFFER: usize = 64 * 1024;

const MAGIC_LE: [u8; 4] = MAGIC.to_le_bytes();

/// 传输通道只管收发整包，不懂 BSTP 语义。
pub trait Transport: Send {
    fn open(&mut self) -> Result<(), String>;
    fn close(&mut self);
    fn send(&mut self, packet: &Packet) -> bool;
    /// 取出当前可读的所有完整包。超时返回空列表，不抛异常。
    fn recv(&mut self, timeout: Duration) -> Vec<Packet>;
    fn description(&self) -> String;
    fn bad_packets(&self) -> u64;
    fn version_error(&self) -> Option<u8>;
}

// ---------- UDP ----------

pub struct UdpTransport {
    host: String,
    port: u16,
    local_port: u16,
    socket: Option<UdpSocket>,
    bad_packets: u64,
    version_error: Option<u8>,
}

impl UdpTransport {
    pub fn new(host: &str, port: u16, local_port: Option<u16>) -> Self {
        Self {
            host: host.to_string(),
            port,
            // 沿用「设备收 port、上位机收 port+1」的约定
            local_port: local_port.unwrap_or(port + 1),
            socket: None,
            bad_packets: 0,
            version_error: None,
        }
    }
}

impl Transport for UdpTransport {
    fn open(&mut self) -> Result<(), String> {
        let socket = UdpSocket::bind(("0.0.0.0", self.local_port))
            .map_err(|e| format!("UDP 绑定本地端口 {} 失败: {e}", self.local_port))?;
        socket
            .set_read_timeout(Some(Duration::from_millis(200)))
            .map_err(|e| e.to_string())?;
        self.socket = Some(socket);
        Ok(())
    }

    fn close(&mut self) {
        self.socket = None;
    }

    fn send(&mut self, packet: &Packet) -> bool {
        let Some(socket) = self.socket.as_ref() else {
            return false;
        };
        socket
            .send_to(&packet.encode(), (self.host.as_str(), self.port))
            .is_ok()
    }

    fn recv(&mut self, timeout: Duration) -> Vec<Packet> {
        let Some(socket) = self.socket.as_ref() else {
            return Vec::new();
        };
        let _ = socket.set_read_timeout(Some(timeout));
        let mut out = Vec::new();
        let mut raw = [0u8; MAX_PAYLOAD];
        loop {
            match socket.recv_from(&mut raw) {
                Ok((len, _addr)) => match Packet::decode(&raw[..len]) {
                    Ok(packet) => out.push(packet),
                    Err(BstpError::UnsupportedVersion(version)) => {
                        self.version_error = Some(version);
                        self.bad_packets += 1;
                    }
                    // 整包丢弃并计数，不做部分解析
                    Err(_) => self.bad_packets += 1,
                },
                Err(_) => break,
            }
            if out.len() >= 64 {
                // 一轮别收太多，让界面有机会刷新
                break;
            }
        }
        out
    }

    fn description(&self) -> String {
        format!("UDP {}:{}", self.host, self.port)
    }

    fn bad_packets(&self) -> u64 {
        self.bad_packets
    }

    fn version_error(&self) -> Option<u8> {
        self.version_error
    }
}

// ---------- USB CDC ----------

pub struct SerialTransport {
    port_name: String,
    baudrate: u32,
    port: Option<Box<dyn serialport::SerialPort>>,
    buf: Vec<u8>,
    start: usize,
    bad_packets: u64,
    pub resync_bytes: u64,
    version_error: Option<u8>,
}

impl SerialTransport {
    pub fn new(port_name: &str, baudrate: u32) -> Self {
        Self {
            port_name: port_name.to_string(),
            baudrate,
            port: None,
            buf: Vec::new(),
            start: 0,
            bad_packets: 0,
            resync_bytes: 0,
            version_error: None,
        }
    }

    fn pending(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    fn consume(&mut self, n: usize) {
        self.start += n;
        if self.start >= self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start > 4096 && self.start * 2 >= self.buf.len() {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    /// 从字节流里切出完整的 BSTP 包：找 magic -> 读 payload_len -> 够长就取包。
    /// magic 之前的垃圾字节丢弃并计入 resync_bytes（上电噪声、固件 printf 混进 CDC）。
    fn extract(&mut self) -> Vec<Packet> {
        let mut out = Vec::new();
        if self.pending().len() > MAX_STREAM_BUFFER {
            let drop = self.pending().len() - MAX_STREAM_BUFFER;
            self.resync_bytes += drop as u64;
            self.bad_packets += 1;
            self.consume(drop);
        }
        loop {
            let pending = self.pending();
            let Some(index) = find_magic(pending) else {
                // 没找到 magic：保留末尾 3 字节，可能是被切断的 magic
                if pending.len() > 3 {
                    let drop = pending.len() - 3;
                    self.resync_bytes += drop as u64;
                    self.consume(drop);
                }
                break;
            };
            if index > 0 {
                self.resync_bytes += index as u64;
                self.consume(index);
                continue;
            }
            if self.pending().len() < HDR_SIZE {
                break;
            }
            let plen =
                u16::from_le_bytes([self.buf[self.start + 8], self.buf[self.start + 9]]) as usize;
            if plen > MAX_PAYLOAD {
                // 明显不合理的长度：这个 magic 是假的，跳过 4 字节继续找
                self.bad_packets += 1;
                self.consume(4);
                continue;
            }
            let total = HDR_SIZE + plen;
            if self.pending().len() < total {
                break;
            }
            let raw = self.buf[self.start..self.start + total].to_vec();
            self.consume(total);
            match Packet::decode(&raw) {
                Ok(packet) => out.push(packet),
                Err(BstpError::UnsupportedVersion(version)) => {
                    self.version_error = Some(version);
                    self.bad_packets += 1;
                }
                Err(_) => self.bad_packets += 1,
            }
        }
        out
    }
}

fn find_magic(buf: &[u8]) -> Option<usize> {
    if buf.len() < MAGIC_LE.len() {
        return None;
    }
    buf.windows(MAGIC_LE.len())
        .position(|window| window == MAGIC_LE)
}

/// 打开串口失败的提示。与 Python 版按 errno 分类一致：
/// Linux/macOS 下 serialport 把 EBUSY（端口已被别的进程打开，含抢不到 flock）映射成
/// `NoDevice`、把 EACCES 映射成 `PermissionDenied`；Windows 的 CreateFile 两者都
/// 报 ERROR_ACCESS_DENIED（serialport 同样归到 `NoDevice`），跟 Python 版一样只给通用提示。
fn open_error(port_name: &str, error: &serialport::Error) -> String {
    let reason = match error.kind {
        #[cfg(unix)]
        serialport::ErrorKind::NoDevice => {
            "被其他程序占用：请关闭另一个 BusSpy 窗口/测试脚本后重试"
        }
        #[cfg(unix)]
        serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) => {
            "权限不足：把用户加入 dialout 组或检查udev 规则"
        }
        _ => "",
    };
    if reason.is_empty() {
        format!("打开串口 {port_name} 失败: {error}")
    } else {
        format!("串口 {port_name} {reason}（{error}）")
    }
}

impl Transport for SerialTransport {
    fn open(&mut self) -> Result<(), String> {
        let mut port = serialport::new(&self.port_name, self.baudrate)
            .timeout(Duration::from_millis(50))
            .open()
            .map_err(|error| open_error(&self.port_name, &error))?;
        port.write_data_terminal_ready(true)
            .map_err(|error| format!("设置串口 {} DTR 失败: {error}", self.port_name))?;
        self.port = Some(port);
        self.buf.clear();
        self.start = 0;
        Ok(())
    }

    fn close(&mut self) {
        self.port = None;
    }

    fn send(&mut self, packet: &Packet) -> bool {
        let Some(port) = self.port.as_mut() else {
            return false;
        };
        // 写超时跟读超时共用同一个 COMMTIMEOUTS（见 recv 里的 set_timeout），不会永久阻塞
        port.write_all(&packet.encode()).is_ok()
    }

    fn recv(&mut self, timeout: Duration) -> Vec<Packet> {
        let Some(port) = self.port.as_mut() else {
            return Vec::new();
        };
        if port.set_timeout(timeout).is_err() {
            return Vec::new();
        }
        let mut chunk = [0u8; 4096];
        match port.read(&mut chunk) {
            Ok(0) => {}
            Ok(len) => self.buf.extend_from_slice(&chunk[..len]),
            // 超时与拔线都是预期内的「这一轮没数据」
            Err(_) => return Vec::new(),
        }
        self.extract()
    }

    fn description(&self) -> String {
        format!("USB {}", self.port_name)
    }

    fn bad_packets(&self) -> u64 {
        self.bad_packets
    }

    fn version_error(&self) -> Option<u8> {
        self.version_error
    }
}

/// 列出可能是 ESP32-S3 的串口，返回 `(设备, 显示名)`。
///
/// 只列 ESP32 板常用的 USB-UART 桥；主板串口与 USBCANFD（VID 3562）不显示。
/// BusSpy 原生 CDC1 是日志控制台，不是 BSTP 数据口。
pub fn list_candidates() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        windows_ports::list_candidates()
    }
    #[cfg(not(windows))]
    {
        unix_ports::list_candidates()
    }
}

/// Windows 下从注册表枚举 USB 串口：设备键名自带 VID/PID 与 MI_xx 接口号。
#[cfg(windows)]
mod windows_ports {
    use std::collections::HashSet;

    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    const USB_ENUM: &str = r"SYSTEM\CurrentControlSet\Enum\USB";
    const USB_VIDS: [u16; 4] = [0x303A, 0x1A86, 0x10C4, 0x0403];

    struct UsbPort {
        vid: u16,
        pid: u16,
        interface: Option<u32>,
        port_name: String,
        description: String,
    }

    fn parse_device_key(name: &str) -> Option<(u16, u16, Option<u32>)> {
        let upper = name.to_uppercase();
        let vid = upper.split("VID_").nth(1)?.get(..4)?.to_string();
        let pid = upper.split("PID_").nth(1)?.get(..4)?.to_string();
        let vid = u16::from_str_radix(&vid, 16).ok()?;
        let pid = u16::from_str_radix(&pid, 16).ok()?;
        let interface = upper
            .split("MI_")
            .nth(1)
            .and_then(|rest| rest.get(..2))
            .and_then(|text| u32::from_str_radix(text, 16).ok());
        Some((vid, pid, interface))
    }

    fn collect() -> Vec<UsbPort> {
        let mut out = Vec::new();
        let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(USB_ENUM) else {
            return out;
        };
        for device_key in root.enum_keys().flatten() {
            let Some((vid, pid, interface)) = parse_device_key(&device_key) else {
                continue;
            };
            if !USB_VIDS.contains(&vid) {
                continue;
            }
            let Ok(device) = root.open_subkey(&device_key) else {
                continue;
            };
            for instance in device.enum_keys().flatten() {
                let Ok(instance_key) = device.open_subkey(&instance) else {
                    continue;
                };
                let Ok(params) = instance_key.open_subkey("Device Parameters") else {
                    continue;
                };
                let Ok(port_name) = params.get_value::<String, _>("PortName") else {
                    continue;
                };
                let description = instance_key
                    .get_value::<String, _>("FriendlyName")
                    .unwrap_or_else(|_| port_name.clone());
                out.push(UsbPort {
                    vid,
                    pid,
                    interface,
                    port_name,
                    description,
                });
            }
        }
        out
    }

    fn short_port_name(port_name: &str) -> String {
        port_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(port_name)
            .to_uppercase()
    }

    fn native_busspy_keeps_port(vid: u16, pid: u16, interface: Option<u32>) -> bool {
        vid != 0x303A || !matches!(pid, 0x4001 | 0x4002) || interface == Some(0)
    }

    fn present_ports() -> HashSet<String> {
        serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            .map(|port| short_port_name(&port.port_name))
            .collect()
    }

    pub fn list_candidates() -> Vec<(String, String)> {
        let present = present_ports();
        let mut espressif = Vec::new();
        let mut others = Vec::new();
        let mut seen = HashSet::new();
        for port in collect() {
            if !present.contains(&short_port_name(&port.port_name))
                || !native_busspy_keeps_port(port.vid, port.pid, port.interface)
                || !seen.insert(short_port_name(&port.port_name))
            {
                continue;
            }
            let short = port
                .port_name
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(&port.port_name)
                .to_string();
            let display = if port.vid == 0x303A {
                let suffix = if port.interface == Some(0) {
                    " CDC0"
                } else {
                    ""
                };
                format!("BusSpy USB{suffix} ({short})")
            } else if port.vid == 0x1A86 && port.pid == 0x55D3 {
                format!("BusSpy UART ({short})")
            } else {
                format!("{} ({short})", port.description.trim())
            };
            if port.vid == 0x303A {
                espressif.push((port.port_name.clone(), display));
            } else {
                others.push((port.port_name.clone(), display));
            }
        }
        espressif.extend(others);
        espressif
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn native_busspy_only_keeps_cdc0() {
            assert!(native_busspy_keeps_port(0x303A, 0x4001, Some(0)));
            assert!(native_busspy_keeps_port(0x303A, 0x4002, Some(0)));
            assert!(!native_busspy_keeps_port(0x303A, 0x4001, Some(2)));
            assert!(!native_busspy_keeps_port(0x303A, 0x4002, None));
            assert!(native_busspy_keeps_port(0x303A, 0x1001, Some(2)));
        }

        #[test]
        fn stale_and_duplicate_registry_ports_are_removed() {
            let present = HashSet::from(["COM8".to_string()]);
            let names = ["COM6", "COM7", "COM8", "COM8"];
            let kept: Vec<_> = names
                .into_iter()
                .filter(|name| present.contains(&short_port_name(name)))
                .collect();
            assert_eq!(kept, vec!["COM8", "COM8"]);
            let unique: HashSet<_> = kept.into_iter().map(short_port_name).collect();
            assert_eq!(unique, HashSet::from(["COM8".to_string()]));
        }
    }
}

/// Linux 下从 sysfs 枚举 USB 串口。
#[cfg(not(windows))]
mod unix_ports {
    use std::fs;
    use std::path::Path;

    const USB_VIDS: [u16; 4] = [0x303A, 0x1A86, 0x10C4, 0x0403];

    fn read_text(path: &Path) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.trim().to_string())
    }

    fn hex16(text: &str) -> Option<u16> {
        u16::from_str_radix(text, 16).ok()
    }

    /// 与 pyserial 的 `ListPortInfo.usb_description()` 对齐：接口串存在时是
    /// 「产品名 - 接口串」，否则退到产品名，都没有才退到端口名。
    fn usb_description(device: &Path, name: &str) -> String {
        let product = read_text(&device.join("..").join("product"));
        // 接口串跟 bInterfaceNumber 一样在 USB 接口目录里：ttyACM 在 device 本身，
        // ttyUSB 在 device/..。
        let interface = read_text(&device.join("interface"))
            .or_else(|| read_text(&device.join("..").join("interface")));
        match (product, interface) {
            (Some(product), Some(interface)) => format!("{product} - {interface}"),
            (Some(product), None) => product,
            (None, Some(interface)) => interface,
            (None, None) => name.to_string(),
        }
    }

    pub fn list_candidates() -> Vec<(String, String)> {
        let mut espressif = Vec::new();
        let mut others = Vec::new();
        let Ok(entries) = fs::read_dir("/sys/class/tty") else {
            return Vec::new();
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("ttyACM") && !name.starts_with("ttyUSB") {
                continue;
            }
            let device = entry.path().join("device");
            let Some(vendor) = read_text(&device.join("..").join("idVendor")) else {
                continue;
            };
            let Some(product) = read_text(&device.join("..").join("idProduct")) else {
                continue;
            };
            let (Some(vid), Some(pid)) = (hex16(&vendor), hex16(&product)) else {
                continue;
            };
            if !USB_VIDS.contains(&vid) {
                continue;
            }
            // bInterfaceNumber 属于 USB 接口目录（device 本身），不是设备目录（device/..）。
            let interface = read_text(&device.join("bInterfaceNumber"))
                .or_else(|| read_text(&device.join("..").join("bInterfaceNumber")))
                .and_then(|text| u32::from_str_radix(&text, 16).ok());
            let port = format!("/dev/{name}");
            let display = if vid == 0x303A {
                // 接口号已知且非 0 的是日志口；接口号未知时保留，跟 Python 版一致
                if matches!(pid, 0x4001 | 0x4002) && !matches!(interface, None | Some(0)) {
                    continue;
                }
                let suffix = if interface == Some(0) { " CDC0" } else { "" };
                format!("BusSpy USB{suffix} ({name})")
            } else if vid == 0x1A86 && pid == 0x55D3 {
                format!("BusSpy UART ({name})")
            } else {
                format!("{} ({name})", usb_description(&device, &name))
            };
            if vid == 0x303A {
                espressif.push((port, display));
            } else {
                others.push((port, display));
            }
        }
        espressif.extend(others);
        espressif
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bstp::{msg_type, Packet};

    fn packet(seq: u16, payload: &[u8]) -> Packet {
        Packet::new(msg_type::HELLO, seq, 0, payload.to_vec())
    }

    #[test]
    fn stream_resync_skips_garbage() {
        let mut transport = SerialTransport::new("COM_TEST", 115200);
        let mut stream = vec![0xAA, 0xBB, 0xCC];
        stream.extend_from_slice(&packet(1, &[1, 2, 3]).encode());
        stream.extend_from_slice(&[0x00, 0x11]);
        stream.extend_from_slice(&packet(2, &[]).encode());
        transport.buf = stream;
        let packets = transport.extract();
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].seq, 1);
        assert_eq!(packets[1].seq, 2);
        assert_eq!(transport.resync_bytes, 5);
    }

    #[test]
    fn stream_keeps_partial_packet() {
        let mut transport = SerialTransport::new("COM_TEST", 115200);
        let full = packet(9, &[7; 20]).encode();
        transport.buf = full[..full.len() - 3].to_vec();
        assert!(transport.extract().is_empty());
        transport.buf.extend_from_slice(&full[full.len() - 3..]);
        let packets = transport.extract();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].seq, 9);
    }

    #[test]
    fn fake_magic_with_absurd_length_is_skipped() {
        let mut transport = SerialTransport::new("COM_TEST", 115200);
        let mut stream = MAGIC_LE.to_vec();
        stream.extend_from_slice(&[0xFF, 0xFF]); // payload_len 远大于上限
        stream.extend_from_slice(&packet(3, &[]).encode());
        transport.buf = stream;
        let packets = transport.extract();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].seq, 3);
        assert!(transport.bad_packets >= 1);
    }

    #[test]
    fn split_magic_is_not_lost() {
        let mut transport = SerialTransport::new("COM_TEST", 115200);
        let full = packet(4, &[1]).encode();
        transport.buf = full[..2].to_vec();
        assert!(transport.extract().is_empty());
        transport.buf.extend_from_slice(&full[2..]);
        assert_eq!(transport.extract().len(), 1);
    }
}
