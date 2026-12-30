//! 命令行模式 —— 无界面收发。
//!
//! 只依赖 core，不碰界面：台架机 / SSH 环境没有显示也能跑。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use busspy_core::bstp::{
    self, filter_action, filter_target, tdc_mode, CanFdConfig, FilterEntry, Frame, Stat,
};
use busspy_core::device::{CapabilitySource, Device};
use busspy_core::{meta, transport};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

const DEFAULT_BAUDRATE: u32 = 115_200;

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

fn version_text() -> String {
    format!(
        "{} {}  (协议 {} v{})",
        meta::APP_NAME,
        meta::host_version_text(),
        meta::PROTOCOL_NAME,
        meta::PROTOCOL_VERSION
    )
}

#[derive(Parser)]
#[command(name = "busspy", about = format!("{} 命令行（无界面）", meta::DEVICE_NAME))]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 列出串口
    Ports,
    /// 实时打印帧流
    Monitor(MonitorArgs),
    /// 发单帧
    Send(SendArgs),
    /// 周期发送
    Cyc(CycArgs),
    /// CAN-FD 控制器配置/读回
    Cfg(CfgArgs),
    /// 硬件/软件过滤
    Filter(FilterArgs),
    /// 读取设备型号/硬件 profile/端点清单
    Devinfo(Common),
    /// 等待指定报文
    Wait(WaitArgs),
    /// 读设备状态
    Stat(StatArgs),
    /// 控制单路 CAN 总线
    Bus(BusArgs),
    /// 恢复测试基线（Normal、Wi-Fi 关闭、清空周期槽/队列/过滤）
    ResetBaseline(Common),
    /// 开/关设备 Wi-Fi 射频
    Wifi(WifiArgs),
    /// 让设备重启到 ROM 下载模式
    Download(Common),
    /// 跑 core 层自测
    Selftest,
}

#[derive(Args, Clone)]
struct Common {
    /// BusSpy CDC0 串口，如 COM5 或 /dev/ttyACM0
    #[arg(long)]
    usb: Option<String>,
    /// 设备 IP（走 UDP 时用）
    #[arg(long)]
    host: Option<String>,
    /// UDP 端口，默认 8000
    #[arg(long, default_value_t = 8000)]
    port: u16,
}

#[derive(Args, Clone)]
struct FrameArgs {
    /// CAN ID，十六进制
    #[arg(long, value_parser = parse_hex_u32)]
    id: u32,
    /// 数据，十六进制，如 '00 11 22'
    #[arg(long, default_value = "")]
    data: String,
    /// 通道
    #[arg(long, value_enum, default_value_t = ChnAlias::Canfd)]
    chn: ChnAlias,
    /// CAN-FD 帧
    #[arg(long)]
    fd: bool,
    /// FD 但不加速
    #[arg(long = "no-brs")]
    no_brs: bool,
    /// 扩展帧
    #[arg(long)]
    ext: bool,
}

#[derive(Args)]
struct MonitorArgs {
    #[command(flatten)]
    common: Common,
    /// 收满多少帧后退出
    #[arg(long, default_value_t = 0)]
    limit: u64,
    /// 只监听此物理端点 ID，默认全部
    #[arg(long)]
    channel: Option<u8>,
}

#[derive(Args)]
struct SendArgs {
    #[command(flatten)]
    common: Common,
    #[command(flatten)]
    frame: FrameArgs,
    /// 等待固件 TX_ACK（同步发送）
    #[arg(long)]
    sync: bool,
    /// 同步发送超时秒数
    #[arg(long, default_value_t = 1.0)]
    timeout: f64,
}

#[derive(Args)]
struct CycArgs {
    #[command(flatten)]
    common: Common,
    #[command(flatten)]
    frame: FrameArgs,
    /// 周期，毫秒
    #[arg(long)]
    period: f64,
    /// 持续秒数，0 为一直
    #[arg(long, default_value_t = 0.0)]
    duration: f64,
}

#[derive(Args)]
struct CfgArgs {
    #[command(flatten)]
    common: Common,
    /// 只读回 CFG_INFO
    #[arg(long)]
    get: bool,
    /// 物理端点 ID
    #[arg(long, default_value_t = 0)]
    channel: u8,
    /// 仲裁 kbit/s
    #[arg(long, default_value_t = 500)]
    arb: u32,
    /// 数据 kbit/s
    #[arg(long, default_value_t = 2000)]
    data: u32,
    /// 采样点 %
    #[arg(long, default_value_t = 80)]
    sample: u8,
    /// TDC 0=Off 1=Auto 2=Manual
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=2))]
    tdc: u8,
    /// TDCO -128..127
    // Python 版的帮助写 -64..63 且不做校验；这里不收紧可接受范围（会打断既有脚本），
    // 只把帮助文本改成与实际一致。
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i16).range(-128..=127))]
    tdco: i16,
    /// 0=Classic 1=ISO FD 2=non-ISO FD
    #[arg(long = "type", default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=2))]
    ctrl_type: u8,
    /// 0=Normal 1=Listen-only 2=Loopback
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=2))]
    ctrl_mode: u8,
    /// 使用原始位时序寄存器
    #[arg(long)]
    raw: bool,
    /// NBTCFG 原始值
    #[arg(long = "raw-arb", default_value = "0", value_parser = parse_int_auto)]
    raw_arb: u32,
    /// DBTCFG 原始值
    #[arg(long = "raw-data", default_value = "0", value_parser = parse_int_auto)]
    raw_data: u32,
    /// 关闭 TX 回显
    #[arg(long = "no-echo")]
    no_echo: bool,
    /// 关闭自动统计
    #[arg(long = "no-stats")]
    no_stats: bool,
}

#[derive(Args)]
struct FilterArgs {
    #[command(flatten)]
    common: Common,
    /// CAN ID（十六进制）
    #[arg(long, default_value = "0", value_parser = parse_hex_u32)]
    id: u32,
    /// 掩码（十六进制）
    #[arg(long, default_value = "1FFFFFFF", value_parser = parse_hex_u32)]
    mask: u32,
    /// 扩展帧
    #[arg(long)]
    ext: bool,
    /// 物理端点 ID
    #[arg(long, default_value_t = 0)]
    channel: u8,
    /// 上位机软件过滤
    #[arg(long)]
    software: bool,
    /// 清空过滤表
    #[arg(long)]
    clear: bool,
}

#[derive(Args)]
struct WaitArgs {
    #[command(flatten)]
    common: Common,
    /// CAN ID（十六进制），空为任意帧
    #[arg(long, default_value = "")]
    id: String,
    /// 超时秒数
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
    /// 只等待此物理端点 ID，默认全部
    #[arg(long)]
    channel: Option<u8>,
}

#[derive(Args)]
struct StatArgs {
    #[command(flatten)]
    common: Common,
    /// 物理端点 ID，默认 0
    #[arg(long, default_value_t = 0)]
    channel: u8,
}

#[derive(Args)]
struct BusArgs {
    #[command(flatten)]
    common: Common,
    #[arg(value_enum)]
    action: BusAction,
    /// 物理端点 ID，默认 0
    #[arg(long, default_value_t = 0)]
    channel: u8,
}

#[derive(Args)]
struct WifiArgs {
    #[command(flatten)]
    common: Common,
    /// 关闭 Wi-Fi（默认）
    #[arg(long)]
    off: bool,
    /// 开启 Wi-Fi
    #[arg(long)]
    on: bool,
    /// 最大发射功率 2–20 dBm
    #[arg(long)]
    power: Option<u16>,
}

#[derive(Clone, Copy, ValueEnum)]
enum ChnAlias {
    Canfd,
    Canfd1,
    Canfd2,
    Can,
    Can1,
    Twai,
    Can2,
    Can3,
    Eth,
}

impl ChnAlias {
    fn channel(self) -> u8 {
        match self {
            ChnAlias::Canfd | ChnAlias::Canfd1 => bstp::chn::CANFD_1,
            ChnAlias::Canfd2 => bstp::chn::CANFD_2,
            ChnAlias::Can | ChnAlias::Can1 | ChnAlias::Twai => bstp::chn::CAN_CLASSIC_1,
            ChnAlias::Can2 => bstp::chn::CAN_CLASSIC_2,
            ChnAlias::Can3 => bstp::chn::CAN_CLASSIC_3,
            ChnAlias::Eth => bstp::chn::ETH,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum BusAction {
    On,
    Off,
    Reset,
}

pub fn run() -> i32 {
    // 版本号含协议版本，只能运行时拼出来；clap 只收 &'static str，进程启动时泄漏一次。
    let version: &'static str = Box::leak(version_text().into_boxed_str());
    let matches = Cli::command().version(version).get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    match cli.command {
        Command::Ports => cmd_ports(),
        Command::Monitor(args) => cmd_monitor(&args),
        Command::Send(args) => cmd_send(&args),
        Command::Cyc(args) => cmd_cyc(&args),
        Command::Cfg(args) => cmd_cfg(&args),
        Command::Filter(args) => cmd_filter(&args),
        Command::Devinfo(common) => cmd_devinfo(&common),
        Command::Wait(args) => cmd_wait(&args),
        Command::Stat(args) => cmd_stat(&args),
        Command::Bus(args) => cmd_bus(&args),
        Command::ResetBaseline(common) => cmd_reset_baseline(&common),
        Command::Wifi(args) => cmd_wifi(&args),
        Command::Download(common) => cmd_download(&common),
        Command::Selftest => super::selftest::run(),
    }
}

/// Windows 控制台默认 CP936，直接吐 UTF-8 会把中文显示成乱码。
pub fn enable_utf8_console() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{SetConsoleCP, SetConsoleOutputCP};
        unsafe {
            SetConsoleOutputCP(65001);
            SetConsoleCP(65001);
        }
    }
}

fn install_interrupt_handler() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = ctrlc::set_handler(|| INTERRUPTED.store(true, Ordering::SeqCst));
    });
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

fn wait_or_interrupt(total: Duration) {
    let deadline = Instant::now() + total;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || interrupted() {
            return;
        }
        thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}

fn parse_hex_u32(text: &str) -> Result<u32, String> {
    let trimmed = text.trim();
    let digits = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(digits, 16).map_err(|_| format!("无法解析十六进制数：{text}"))
}

fn parse_hex_u8(text: &str) -> Result<u8, String> {
    let trimmed = text.trim();
    let digits = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u8::from_str_radix(digits, 16).map_err(|_| format!("无法解析十六进制字节：{text}"))
}

fn parse_int_auto(text: &str) -> Result<u32, String> {
    let trimmed = text.trim();
    let (digits, radix) = if let Some(rest) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        (rest, 16)
    } else if let Some(rest) = trimmed
        .strip_prefix("0b")
        .or_else(|| trimmed.strip_prefix("0B"))
    {
        (rest, 2)
    } else if let Some(rest) = trimmed
        .strip_prefix("0o")
        .or_else(|| trimmed.strip_prefix("0O"))
    {
        (rest, 8)
    } else {
        (trimmed, 10)
    };
    u32::from_str_radix(digits, radix).map_err(|_| format!("无法解析整数：{text}"))
}

fn parse_data(text: &str) -> Result<Vec<u8>, String> {
    let text = text.replace(',', " ");
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() == 1 && parts[0].len() > 2 {
        let digits = parts[0];
        if digits.len() % 2 != 0 || !digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(format!("无法解析数据：{text}"));
        }
        return (0..digits.len() / 2)
            .map(|index| parse_hex_u8(&digits[index * 2..index * 2 + 2]))
            .collect();
    }
    parts.iter().map(|part| parse_hex_u8(part)).collect()
}

fn build_frame(args: &FrameArgs) -> Result<Frame, String> {
    Ok(Frame {
        can_id: args.id,
        data: parse_data(&args.data)?,
        chn: args.chn.channel(),
        fd: args.fd,
        brs: args.fd && !args.no_brs,
        ide: args.ext,
        tx: true,
        ..Frame::default()
    })
}

fn build_device(common: &Common) -> Option<Device> {
    if let Some(port) = &common.usb {
        return Some(Device::over_usb(port, DEFAULT_BAUDRATE));
    }
    if let Some(host) = &common.host {
        return Some(Device::over_udp(host, common.port));
    }
    let ports = transport::list_candidates();
    let Some((device, text)) = ports.first() else {
        eprintln!("没有找到串口设备，用 --usb COM3 或 --host 192.168.1.50 指定");
        return None;
    };
    println!("自动选用 {text}");
    Some(Device::over_usb(device, DEFAULT_BAUDRATE))
}

fn connect(device: &mut Device) -> bool {
    match device.connect() {
        Ok(()) => true,
        Err(error) => {
            eprintln!("{error}");
            false
        }
    }
}

fn reject_tx(device: &mut Device, channel: u8) -> i32 {
    let capabilities = device.capabilities();
    device.disconnect();
    eprintln!(
        "endpoint {channel} 未装配或不可发送（能力清单：{:?}）",
        capabilities.available_channels()
    );
    1
}

fn cmd_ports() -> i32 {
    let ports = transport::list_candidates();
    if ports.is_empty() {
        println!("没有检测到串口设备");
        return 1;
    }
    for (_, text) in ports {
        println!("  {text}");
    }
    0
}

struct MonitorState {
    count: u64,
    stopped: bool,
}

fn cmd_monitor(args: &MonitorArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    install_interrupt_handler();

    let state = Arc::new(Mutex::new(MonitorState {
        count: 0,
        stopped: false,
    }));
    let sink = Arc::clone(&state);
    let limit = args.limit;
    let channel = args.channel;
    device.add_frame_listener(move |frames| {
        let mut state = sink.lock().unwrap();
        for frame in frames {
            if channel.is_some_and(|wanted| frame.chn != wanted) {
                continue;
            }
            if state.stopped || (limit > 0 && state.count >= limit) {
                return;
            }
            println!(
                "{:12.4}  chn{}  {}  {:>8}  [{:2}]  {}",
                frame.ts_us as f64 / 1e6,
                frame.chn,
                frame.direction(),
                frame.id_text(),
                frame.data.len(),
                frame.data_text()
            );
            state.count += 1;
        }
    });

    if !connect(&mut device) {
        return 1;
    }
    if let Some(channel) = channel {
        if !device.capabilities().is_can(channel) {
            device.disconnect();
            eprintln!("endpoint {channel} 未装配或能力未知");
            return 1;
        }
    }
    println!("监听中，Ctrl+C 退出");
    loop {
        if interrupted() {
            break;
        }
        if limit > 0 && state.lock().unwrap().count >= limit {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }

    let total = {
        let mut state = state.lock().unwrap();
        state.stopped = true;
        state.count
    };
    device.disconnect();
    println!("共收到 {total} 帧");
    0
}

fn cmd_send(args: &SendArgs) -> i32 {
    let frame = match build_frame(&args.frame) {
        Ok(frame) => frame,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    if !device.capabilities().can_tx(frame.chn) {
        return reject_tx(&mut device, frame.chn);
    }
    let ok = device.send_frame(
        &frame,
        args.sync,
        Duration::from_secs_f64(args.timeout.max(1.0)),
    );
    device.disconnect();
    println!("{}", if ok { "已发送" } else { "发送失败" });
    if ok {
        0
    } else {
        1
    }
}

fn cmd_cyc(args: &CycArgs) -> i32 {
    let frame = match build_frame(&args.frame) {
        Ok(frame) => frame,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    if !device.capabilities().can_tx(frame.chn) {
        return reject_tx(&mut device, frame.chn);
    }

    let period_us = (args.period * 1000.0) as u32;
    let Some(slot) = device.add_cyc(frame, period_us, false, 0xFFFF, false) else {
        device.disconnect();
        eprintln!("周期槽下发失败");
        return 1;
    };
    println!(
        "周期槽 {slot} 已下发，周期 {} ms（固件本地调度）",
        format_float(args.period)
    );

    install_interrupt_handler();
    if args.duration > 0.0 {
        wait_or_interrupt(Duration::from_secs_f64(args.duration));
    } else {
        println!("Ctrl+C 停止");
        while !interrupted() {
            thread::sleep(Duration::from_millis(500));
        }
    }
    device.remove_cyc(slot);
    device.disconnect();
    println!("已停止");
    0
}

fn dash(text: &str) -> &str {
    if text.is_empty() {
        "-"
    } else {
        text
    }
}

fn source_name(source: CapabilitySource) -> &'static str {
    match source {
        CapabilitySource::Device => "device",
        CapabilitySource::Legacy => "legacy",
        CapabilitySource::Unknown => "unknown",
    }
}

fn cmd_devinfo(common: &Common) -> i32 {
    let Some(mut device) = build_device(common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let capabilities = device.capabilities();
    let info = device.device_info().or_else(|| capabilities.info.clone());

    let firmware = info
        .as_ref()
        .map(|info| info.firmware.clone())
        .filter(|text| !text.is_empty())
        .or_else(|| device.firmware_version())
        .unwrap_or_else(|| "-".to_string());
    println!("固件版本    {firmware}");
    println!(
        "能力来源    {}（{}）",
        source_name(capabilities.source),
        capabilities.source_text()
    );
    match info {
        Some(info) => {
            println!("型号        {}", dash(&info.model));
            println!("硬件版本    {}", dash(&info.hw_version));
            println!("硬件 profile {}", dash(&info.hw_profile));
            println!("电源策略    {}", capabilities.power_policy_text());
            println!("序列号      {}", dash(&info.serial));
            for endpoint in info.present_endpoints() {
                println!(
                    "  端点 {}  {}  {}  {}  {}k/{}k  [{}]",
                    endpoint.endpoint_id,
                    endpoint.label,
                    endpoint.bus_name(),
                    endpoint.mode_text(),
                    endpoint.max_arb_kbps,
                    endpoint.max_data_kbps,
                    endpoint.feature_text()
                );
            }
        }
        None => println!("设备未返回 DEVICE_INFO"),
    }
    device.disconnect();
    0
}

fn tdc_name(value: u8) -> String {
    tdc_mode::NAMES
        .get(usize::from(value))
        .map(|name| name.to_string())
        .unwrap_or_else(|| format!("?{value}"))
}

fn python_bool(value: bool) -> &'static str {
    if value {
        "True"
    } else {
        "False"
    }
}

fn cmd_cfg(args: &CfgArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let capabilities = device.capabilities();
    if !capabilities.can_configure(args.channel) {
        device.disconnect();
        eprintln!(
            "endpoint {} 未装配或不可配置（能力清单：{:?}）",
            args.channel,
            capabilities.available_channels()
        );
        return 1;
    }

    let result = if args.get {
        match device.get_config(args.channel, Duration::from_secs(2)) {
            None => {
                println!("设备未返回 CFG_INFO");
                1
            }
            Some(info) => {
                println!("能力        0x{:04X}", info.capabilities);
                println!("类型/模式   {} / {}", info.type_name(), info.mode_name());
                println!(
                    "时序        {}k / {}k  采样点 {}%",
                    info.arb_kbps, info.data_kbps, info.sample_point
                );
                println!(
                    "原始寄存器  NBTCFG=0x{:08X}  DBTCFG=0x{:08X}  模式={}",
                    info.arb_nbcfg, info.data_nbcfg, info.timing_mode
                );
                println!(
                    "TDC         {} offset={}  过滤器={}",
                    tdc_name(info.tdc_mode),
                    info.tdc_offset,
                    info.filter_count
                );
                println!(
                    "选项        echo={} stats={}",
                    python_bool(info.opt_flags & 1 != 0),
                    python_bool(info.opt_flags & 2 != 0)
                );
                0
            }
        }
    } else {
        let config = CanFdConfig {
            channel: args.channel,
            arb_kbps: args.arb,
            data_kbps: args.data,
            sample_point: args.sample,
            tdc_mode: args.tdc,
            tdc_offset: args.tdco as i8,
            ctrl_type: args.ctrl_type,
            ctrl_mode: args.ctrl_mode,
            timing_mode: if args.raw { 1 } else { 0 },
            opt_flags: (if args.no_echo { 0 } else { 1 }) | (if args.no_stats { 0 } else { 2 }),
            arb_nbcfg: args.raw_arb,
            data_nbcfg: args.raw_data,
            ..CanFdConfig::default()
        };
        match device.set_canfd_config(&config, Duration::from_secs(3)) {
            None => {
                println!("CFG_SET 超时");
                1
            }
            Some(ack) if !ack.ok() => {
                println!("设备拒绝配置 status={}", ack.status);
                1
            }
            Some(ack) => {
                println!(
                    "已应用 {}k/{}k  {} / {}  TDC={} TDCO={}  NBTCFG=0x{:08X} DBTCFG=0x{:08X}",
                    ack.arb_kbps,
                    ack.data_kbps,
                    ack.type_name(),
                    ack.mode_name(),
                    ack.tdc_name(),
                    ack.tdc_offset,
                    ack.arb_nbcfg,
                    ack.data_nbcfg
                );
                0
            }
        }
    };
    device.disconnect();
    result
}

fn cmd_filter(args: &FilterArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let target = if args.software {
        filter_target::SOFTWARE
    } else {
        filter_target::HARDWARE
    };
    let ok = if args.clear {
        device.set_filters(&[], target, filter_action::CLEAR, args.channel)
    } else {
        let entry = FilterEntry {
            can_id: args.id,
            mask: args.mask,
            extended: args.ext,
            ..FilterEntry::default()
        };
        device.set_filters(&[entry], target, filter_action::ADD, args.channel)
    };
    device.disconnect();
    println!(
        "{}",
        if ok {
            "过滤表已下发"
        } else {
            "过滤表下发失败"
        }
    );
    if ok {
        0
    } else {
        1
    }
}

fn cmd_wait(args: &WaitArgs) -> i32 {
    let can_id = if args.id.is_empty() {
        None
    } else {
        match parse_hex_u32(&args.id) {
            Ok(value) => Some(value),
            Err(error) => {
                eprintln!("{error}");
                return 1;
            }
        }
    };
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    if let Some(channel) = args.channel {
        if !device.capabilities().is_can(channel) {
            device.disconnect();
            eprintln!("endpoint {channel} 未装配或能力未知");
            return 1;
        }
    }
    let frame = device.wait_for_frame(
        can_id,
        None,
        args.channel,
        Duration::from_secs_f64(args.timeout),
    );
    device.disconnect();
    match frame {
        Some(frame) => {
            println!(
                "{:12.4}  chn{}  {}  [{:2}]  {}",
                frame.ts_us as f64 / 1e6,
                frame.chn,
                frame.id_text(),
                frame.data.len(),
                frame.data_text()
            );
            0
        }
        None => {
            println!("等待超时");
            1
        }
    }
}

fn group_digits(text: &str) -> String {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (integer, fraction) = match rest.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (rest, None),
    };
    let mut out = String::from(sign);
    for (index, ch) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(fraction) = fraction {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

fn thousands(value: u64) -> String {
    group_digits(&value.to_string())
}

fn cmd_stat(args: &StatArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }

    let channel = args.channel;
    let slot: Arc<(Mutex<Option<Stat>>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
    let sink = Arc::clone(&slot);
    device.add_stat_listener(move |stat| {
        if stat.channel == channel {
            *sink.0.lock().unwrap() = Some(stat.clone());
            sink.1.notify_all();
        }
    });

    if !device.request_stat(channel) {
        device.disconnect();
        eprintln!("endpoint {channel} 未装配或能力未知");
        return 1;
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    let received = {
        let (lock, condvar) = &*slot;
        let mut guard = lock.lock().unwrap();
        loop {
            if guard.is_some() {
                break guard.clone();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break None;
            }
            guard = condvar.wait_timeout(guard, remaining).unwrap().0;
        }
    };
    let Some(stat) = received else {
        device.disconnect();
        eprintln!("设备未返回 STAT");
        return 1;
    };
    let (rx_fps, tx_fps) = device.rates(channel);
    let filtered = device.filtered_frames();
    device.disconnect();

    println!(
        "物理端点      {}  clock_valid={}",
        stat.channel,
        python_bool(stat.clock_valid)
    );
    println!(
        "运行时长      {} s",
        group_digits(&format!("{:.1}", stat.uptime_us as f64 / 1e6))
    );
    println!(
        "总线负载      {:.1} %  峰值 {:.1} %",
        stat.bus_load_percent(),
        stat.peak_load_percent()
    );
    println!(
        "错误状态      {}  TEC {}  REC {}",
        stat.err_name(),
        stat.tec,
        stat.rec
    );
    println!(
        "设备收/发     {} / {}  ({rx_fps:.0}/{tx_fps:.0} fps)",
        thousands(u64::from(stat.rx_frames)),
        thousands(u64::from(stat.tx_frames))
    );
    println!(
        "帧类型        标准 {}  扩展 {}  远程 {}  FD {}  经典 {}",
        thousands(u64::from(stat.rx_standard)),
        thousands(u64::from(stat.rx_extended)),
        thousands(u64::from(stat.rx_remote)),
        thousands(u64::from(stat.rx_fd)),
        thousands(u64::from(stat.rx_classic))
    );
    println!(
        "丢弃/过滤     RX丢弃下界 {}  软件过滤 {}",
        thousands(u64::from(stat.rx_drop)),
        thousands(filtered)
    );
    match stat.tx_echo_drop {
        None => println!(
            "TX回显入队    {}（丢弃与队列诊断：固件未上报）",
            thousands(u64::from(stat.tx_echo))
        ),
        Some(tx_echo_drop) => {
            println!(
                "硬件RX溢出    {} 次（非精确丢帧数）",
                thousands(u64::from(stat.rx_overflow.unwrap_or(0)))
            );
            println!(
                "主机队列丢帧  {}",
                thousands(u64::from(stat.rx_queue_drop.unwrap_or(0)))
            );
            println!(
                "TX回显入/丢   {} / {}",
                thousands(u64::from(stat.tx_echo)),
                thousands(u64::from(tx_echo_drop))
            );
            println!(
                "RX/回显积压   {} / {}",
                thousands(u64::from(stat.rx_queue_depth.unwrap_or(0))),
                thousands(u64::from(stat.tx_echo_queue_depth.unwrap_or(0)))
            );
        }
    }
    println!(
        "周期槽/miss   {} / {}",
        stat.cyc_slots_active, stat.cyc_miss
    );
    println!("周期抖动 p99  {} us", stat.jitter_p99_us);
    0
}

fn cmd_bus(args: &BusArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let ok = match args.action {
        BusAction::On => device.bus_on(args.channel),
        BusAction::Off => device.bus_off(args.channel),
        BusAction::Reset => device.reset(args.channel),
    };
    device.disconnect();
    println!(
        "{}",
        if ok {
            "总线命令已下发"
        } else {
            "总线命令下发失败"
        }
    );
    if ok {
        0
    } else {
        1
    }
}

fn cmd_reset_baseline(common: &Common) -> i32 {
    let Some(mut device) = build_device(common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let ok = device.reset_to_baseline();
    device.disconnect();
    println!(
        "{}",
        if ok {
            "已恢复测试基线：Normal、Wi-Fi 关闭、周期槽/队列/过滤清零"
        } else {
            "恢复测试基线失败"
        }
    );
    if ok {
        0
    } else {
        1
    }
}

fn cmd_wifi(args: &WifiArgs) -> i32 {
    let Some(mut device) = build_device(&args.common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let mut ok = true;
    if let Some(power) = args.power {
        ok = device.set_wifi_power(power) && ok;
    }
    if args.off {
        ok = device.set_wifi_enabled(false) && ok;
    } else if args.on {
        ok = device.set_wifi_enabled(true) && ok;
    }
    thread::sleep(Duration::from_millis(500));
    device.disconnect();
    if !ok {
        eprintln!("发送失败");
        return 1;
    }
    println!(
        "{}",
        if args.off {
            "Wi-Fi 已关闭"
        } else if args.on {
            "Wi-Fi 已开启"
        } else {
            "Wi-Fi 设置已下发"
        }
    );
    0
}

fn cmd_download(common: &Common) -> i32 {
    let Some(mut device) = build_device(common) else {
        return 1;
    };
    if !connect(&mut device) {
        return 1;
    }
    let ok = device.enter_download_mode();
    thread::sleep(Duration::from_secs(1));
    device.disconnect();
    if !ok {
        eprintln!("发送失败");
        return 1;
    }
    println!("设备已重启到 ROM 下载模式；USB 重新枚举后可直接烧录");
    0
}

/// Python 的 float 文本：整数值也带一位小数（10.0 而不是 10）。
fn format_float(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}
