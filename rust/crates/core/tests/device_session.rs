//! 会话层端到端测试：真实 Device + 模拟传输层。
//!
//! 覆盖握手与能力三态、批量发送与 TX_ACK、周期槽、配置往返、软件过滤与等待单帧。

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use busspy_core::bstp::{chn, filter_action, filter_target, CanFdConfig, FilterEntry, Frame};
use busspy_core::device::{CapabilitySource, Device};
use busspy_core::mock::{CapabilityMode, MockTransport};

fn connect(mode: CapabilityMode, frame_rate: u32) -> Device {
    let mut device = Device::new(Box::new(MockTransport::new(frame_rate, mode)));
    device.connect().expect("模拟设备应能完成 HELLO 握手");
    device
}

fn collector(device: &Device) -> Arc<Mutex<Vec<Frame>>> {
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&frames);
    device.add_frame_listener(move |batch| {
        sink.lock().unwrap().extend_from_slice(batch);
    });
    frames
}

fn wait_for<F>(frames: &Arc<Mutex<Vec<Frame>>>, timeout: Duration, predicate: F) -> bool
where
    F: Fn(&[Frame]) -> bool,
{
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if predicate(&frames.lock().unwrap()) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn handshake_confirms_dual_canfd_endpoints() {
    let device = connect(CapabilityMode::Device, 0);
    let capabilities = device.capabilities();
    assert_eq!(capabilities.source, CapabilitySource::Device);
    assert!(capabilities.confirmed);
    let channels = capabilities.available_channels();
    assert!(channels.contains(&chn::CANFD_1));
    assert!(channels.contains(&chn::CANFD_2));
    assert!(!capabilities.can_tx(chn::ETH));
    assert_eq!(device.firmware_version().as_deref(), Some("0.4.5-mock"));
    assert_eq!(
        device.device_info().map(|info| info.model),
        Some("BusSpy Mock".to_string())
    );
}

#[test]
fn legacy_mode_only_exposes_endpoint_zero() {
    let device = connect(CapabilityMode::Legacy, 0);
    let capabilities = device.capabilities();
    assert_eq!(capabilities.source, CapabilitySource::Legacy);
    assert!(!capabilities.confirmed);
    assert_eq!(capabilities.available_channels(), vec![chn::CANFD_1]);
    assert!(!capabilities.can_tx(chn::CANFD_2));
}

#[test]
fn unknown_mode_disables_send_and_config() {
    let device = connect(CapabilityMode::Unknown, 400);
    assert_eq!(device.capabilities().source, CapabilitySource::Unknown);
    let frame = Frame {
        can_id: 0x123,
        data: vec![1, 2, 3],
        chn: chn::CANFD_1,
        ..Frame::default()
    };
    assert!(!device.send_frame(&frame, true, Duration::from_secs(1)));
    assert!(device
        .set_canfd_config(&CanFdConfig::default(), Duration::from_secs(1))
        .is_none());
    // 未知硬件仍保留原始诊断 STAT 请求
    assert!(device.request_stat(chn::CANFD_1));
}

#[test]
fn frames_stream_and_counters_follow() {
    let device = connect(CapabilityMode::Device, 400);
    let frames = collector(&device);
    assert!(wait_for(&frames, Duration::from_secs(3), |batch| batch
        .len()
        > 20));
    assert!(device.counters().rx_frames > 0);
    assert!(device.counters().rx_packets > 0);
    assert_eq!(device.counters().bad_packets, 0);
    let seen = frames.lock().unwrap();
    assert!(seen.iter().all(|frame| !frame.tx));
    assert!(seen.iter().any(|frame| frame.can_id == 0x123));
}

#[test]
fn sync_send_waits_for_tx_ack_and_echo_counts_once() {
    let device = connect(CapabilityMode::Device, 0);
    let frames = collector(&device);
    let frame = Frame {
        can_id: 0x321,
        data: vec![0xAA; 8],
        chn: chn::CANFD_2,
        ..Frame::default()
    };
    assert!(device.send_frame(&frame, true, Duration::from_secs(2)));
    assert!(wait_for(&frames, Duration::from_secs(2), |batch| batch
        .iter()
        .any(|frame| frame.tx && frame.can_id == 0x321)));
    // 有 TX 回显能力时计数来自回显，不会被命令路径重复累加
    assert_eq!(device.counters().tx_frames, 1);
    let counters = device.channel_counters();
    assert_eq!(counters.get(&chn::CANFD_2).map(|c| c.tx_frames), Some(1));
}

#[test]
fn cyclic_slot_delivers_until_removed() {
    let device = connect(CapabilityMode::Device, 0);
    let frames = collector(&device);
    let frame = Frame {
        can_id: 0x555,
        data: vec![1, 2, 3, 4],
        chn: chn::CANFD_1,
        ..Frame::default()
    };
    let slot = device
        .add_cyc(frame, 10_000, true, 0xFFFF, false)
        .expect("周期槽应被接受");
    assert_eq!(device.cyc_slots().len(), 1);
    assert!(wait_for(&frames, Duration::from_secs(2), |batch| batch
        .iter()
        .any(|frame| frame.tx && frame.can_id == 0x555)));

    assert!(device.pause_cyc(slot));
    thread::sleep(Duration::from_millis(100));
    let paused_at = frames
        .lock()
        .unwrap()
        .iter()
        .filter(|frame| frame.tx && frame.can_id == 0x555)
        .count();
    thread::sleep(Duration::from_millis(150));
    let still_paused = frames
        .lock()
        .unwrap()
        .iter()
        .filter(|frame| frame.tx && frame.can_id == 0x555)
        .count();
    assert_eq!(paused_at, still_paused, "暂停后不应再出帧");

    assert!(device.remove_cyc(slot));
    assert!(device.cyc_slots().is_empty());
}

#[test]
fn cyclic_pause_releases_slot_and_resume_resends_config() {
    let device = connect(CapabilityMode::Device, 0);
    let frames = collector(&device);
    let frame = Frame {
        can_id: 0x556,
        data: vec![9, 9],
        chn: chn::CANFD_1,
        ..Frame::default()
    };
    let slot = device
        .add_cyc(frame, 10_000, true, 0xFFFF, false)
        .expect("周期槽应被接受");
    assert!(wait_for(&frames, Duration::from_secs(2), |batch| batch
        .iter()
        .any(|frame| frame.tx && frame.can_id == 0x556)));

    // 暂停后固件侧不再持有槽位，上位机仍保留配置。
    assert!(device.pause_cyc(slot));
    assert_eq!(device.cyc_slots().len(), 1);
    thread::sleep(Duration::from_millis(100));
    let paused_at = frames
        .lock()
        .unwrap()
        .iter()
        .filter(|frame| frame.tx && frame.can_id == 0x556)
        .count();
    thread::sleep(Duration::from_millis(150));
    let still_paused = frames
        .lock()
        .unwrap()
        .iter()
        .filter(|frame| frame.tx && frame.can_id == 0x556)
        .count();
    assert_eq!(paused_at, still_paused, "暂停后不应再出帧");

    // 恢复时整条配置重发，槽位已不在固件里，只能靠 SET 重新建立。
    assert!(device.resume_cyc(slot));
    assert!(wait_for(&frames, Duration::from_secs(2), |batch| batch
        .iter()
        .filter(|frame| frame.tx && frame.can_id == 0x556)
        .count()
        > paused_at));

    assert!(device.remove_cyc(slot));
    assert!(device.cyc_slots().is_empty());
}

#[test]
fn config_round_trips_per_channel() {
    let device = connect(CapabilityMode::Device, 0);
    let config = CanFdConfig {
        channel: chn::CANFD_2,
        arb_kbps: 1000,
        data_kbps: 5000,
        ..CanFdConfig::default()
    };
    let ack = device
        .set_canfd_config(&config, Duration::from_secs(2))
        .expect("CFG_ACK 应在超时内返回");
    assert!(ack.ok());
    assert_eq!(ack.channel, chn::CANFD_2);
    assert_eq!(ack.arb_kbps, 1000);

    let info = device
        .get_config(chn::CANFD_2, Duration::from_secs(2))
        .expect("CFG_INFO 应在超时内返回");
    assert_eq!(info.channel, chn::CANFD_2);
    assert_eq!(info.data_kbps, 5000);
    assert!(device.configs_by_channel().contains_key(&chn::CANFD_2));
}

#[test]
fn software_filter_hides_unlisted_ids() {
    let device = connect(CapabilityMode::Device, 400);
    let entry = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    for channel in [chn::CANFD_1, chn::CANFD_2] {
        assert!(device.set_filters(
            std::slice::from_ref(&entry),
            filter_target::SOFTWARE,
            filter_action::ADD,
            channel,
        ));
    }
    let frames = collector(&device);
    assert!(wait_for(&frames, Duration::from_secs(3), |batch| batch
        .len()
        > 10));
    let seen = frames.lock().unwrap();
    assert!(seen.iter().all(|frame| frame.can_id == 0x123));
    assert!(device.filtered_frames() > 0);
}

#[test]
fn wait_for_frame_matches_id_and_endpoint() {
    let device = connect(CapabilityMode::Device, 400);
    let frame = device
        .wait_for_frame(
            Some(0x123),
            Some(false),
            Some(chn::CANFD_1),
            Duration::from_secs(3),
        )
        .expect("应等到 0x123");
    assert_eq!(frame.can_id, 0x123);
    assert_eq!(frame.chn, chn::CANFD_1);
    assert!(!frame.ide);

    let missing = device.wait_for_frame(
        Some(0x7FF),
        None,
        Some(chn::CANFD_1),
        Duration::from_millis(200),
    );
    assert!(missing.is_none());
}

#[test]
fn bus_off_stops_traffic() {
    let device = connect(CapabilityMode::Device, 400);
    let frames = collector(&device);
    assert!(wait_for(&frames, Duration::from_secs(3), |batch| !batch.is_empty()));
    assert!(device.bus_off(chn::CANFD_1));
    assert!(device.bus_off(chn::CANFD_2));
    thread::sleep(Duration::from_millis(150));
    let frozen = frames.lock().unwrap().len();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(frozen, frames.lock().unwrap().len());
}

#[test]
fn stat_poll_updates_rates() {
    let device = connect(CapabilityMode::Device, 400);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    // 帧率需要两次 STAT 采样才有值，而 STAT 只应答请求、IO 线程每 1 s 轮询一次，
    // 所以这里只要求窗口内出现过正值。
    let mut saw_rate = false;
    while !saw_rate && std::time::Instant::now() < deadline {
        saw_rate = device.rates(chn::CANFD_1).0 > 0.0;
        thread::sleep(Duration::from_millis(20));
    }
    assert!(saw_rate);
    assert!(device.stat_age(chn::CANFD_1).is_some());
    assert!(!device.stat_is_stale(chn::CANFD_1, Duration::from_secs(3)));
}
