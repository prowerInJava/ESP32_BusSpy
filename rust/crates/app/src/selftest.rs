//! core 层自测，不需要硬件。
//!
//! 覆盖协议编解码、DLC 映射、批量切包、周期槽、控制与过滤包、模拟设备会话、
//! 端点能力三态、日志文件往返、数据库编解码与工程文件；以及 v0.3 协议扩展字段、
//! 双端点线上兼容 / 状态 / 门控 / 应答关联、重连 pending 隔离与 TX 序号预留、
//! E2E 保护、ARXML + DBC 对齐、工程错误输入、包边界与多通道数据库隔离、
//! trace 聚合归属。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use busspy_core::arxml;
use busspy_core::bstp::{
    self, chn, ctrl, ctrl_mode, ctrl_type, cyc_op, endpoint_bus, endpoint_feature, endpoint_mode,
    filter_action, filter_target, hello_flags, msg_type, tdc_mode, CanFdConfig, CfgInfo, ConfigAck,
    CycSlot, DeviceInfo, E2EEntry, EndpointInfo, FilterEntry, Frame, Packet, Stat, TxAck,
};
use busspy_core::database::{CanDatabase, DatabaseManager};
use busspy_core::dbc_align;
use busspy_core::device::{CapabilitySource, Device, DeviceCapabilities, TdcCalibration};
use busspy_core::e2e::{E2EConfig, E2EGroup, E2ESignal};
use busspy_core::logfile::{export_asc, export_blf, read_log};
use busspy_core::mock::{CapabilityMode, MockTransport};
use busspy_core::project::{Project, PROJECT_VERSION};
use busspy_core::tracebuf::{Aggregate, TraceBuffer};
use busspy_core::transport::Transport;
use serde_json::json;

const ASC_SAMPLE: &str = r#"date Tue Dec 12 10:00:00 2024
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
End TriggerBlock
"#;

const DBC_SAMPLE: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB

BO_ 256 FrameOut: 8 EcuA
 SG_ Speed : 0|16@1+ (0.01,0) [0|655.35] "km/h" EcuB
 SG_ Flag : 16|1@1+ (1,0) [0|1] "" EcuB
"#;

/// 端点 0 的数据库：`FrameOut` 与一条重名报文 `Duplicate`（缩放 1）。
const DBC_ENDPOINT_A: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB

BO_ 291 FrameOut: 8 EcuA
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" EcuB

BO_ 546 Duplicate: 8 EcuA
 SG_ SigOwner : 0|8@1+ (1,0) [0|255] "" EcuB
"#;

/// 端点 1 的数据库：同 ID 不同名，外加一条同名的 `Duplicate`（缩放 2）。
const DBC_ENDPOINT_B: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB

BO_ 291 FrameOut2: 8 EcuB
 SG_ SigB : 0|8@1+ (1,0) [0|255] "" EcuA

BO_ 546 Duplicate: 8 EcuB
 SG_ SigOwner : 0|8@1+ (2,0) [0|510] "" EcuA
"#;

/// 端点 1 的第二个变体：同名同 ID 的 `Duplicate`，缩放不同，用来验证归属。
const DBC_ENDPOINT_B_VARIANT: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB

BO_ 546 Duplicate: 8 EcuB
 SG_ SigOwner : 0|8@1+ (4,0) [0|1020] "" EcuA
"#;

/// ChanA 总线的 superset DBC：发送方与 ARXML 端口相反，另带一条 DBC 独有帧。
const DBC_BUS_CHANA: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB EcuC

BO_ 291 FrameOut: 8 EcuB
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" EcuA

BO_ 2048 DbcOnly: 16 EcuC
 SG_ SigC : 0|8@1+ (1,0) [0|255] "" EcuB

BO_ 4096 VectFrSkip: 8 EcuC
 SG_ SigD : 0|8@1+ (1,0) [0|255] "" EcuB

BA_DEF_ BO_ "GenMsgCycleTime" INT 0 65535;
BA_DEF_DEF_ "GenMsgCycleTime" 0;
BA_ "GenMsgCycleTime" BO_ 291 20;
"#;

/// ChanB 总线：ARXML 里完全没有，需要靠 `extra_buses` 整条补进来。
const DBC_BUS_CHANB: &str = r#"VERSION ""
NS_ :
BS_:
BU_: EcuA EcuB

BO_ 512 FrameBusB: 8 EcuB
 SG_ SigB : 0|8@1+ (1,0) [0|255] "" EcuA
"#;

/// 中性 ARXML：只有一个通道 `ChanA`，`FrameOut` 由本 ECU 发出、`FrameIn` 由对端发来。
const ARXML_NETWORK: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0">
  <AR-PACKAGES>
    <AR-PACKAGE>
      <SHORT-NAME>Communication</SHORT-NAME>
      <AR-PACKAGES>
        <AR-PACKAGE>
          <SHORT-NAME>Clusters</SHORT-NAME>
          <ELEMENTS>
            <CAN-CLUSTER>
              <SHORT-NAME>ClusterA</SHORT-NAME>
              <CAN-CLUSTER-VARIANTS>
                <CAN-CLUSTER-CONDITIONAL>
                  <PHYSICAL-CHANNELS>
                    <CAN-PHYSICAL-CHANNEL>
                      <SHORT-NAME>ChanA</SHORT-NAME>
                      <FRAME-TRIGGERINGS>
                        <CAN-FRAME-TRIGGERING>
                          <SHORT-NAME>TrigOut</SHORT-NAME>
                          <FRAME-PORT-REFS>
                            <FRAME-PORT-REF DEST="FRAME-PORT">/EcuInstances/EcuA/ChanA/FramePort_Out</FRAME-PORT-REF>
                          </FRAME-PORT-REFS>
                          <FRAME-REF DEST="CAN-FRAME">/Communication/Frame/FrameOut</FRAME-REF>
                          <CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE>
                          <CAN-FD-FRAME-SUPPORT>true</CAN-FD-FRAME-SUPPORT>
                          <CAN-FRAME-TX-BEHAVIOR>CAN-FD</CAN-FRAME-TX-BEHAVIOR>
                          <IDENTIFIER>291</IDENTIFIER>
                        </CAN-FRAME-TRIGGERING>
                        <CAN-FRAME-TRIGGERING>
                          <SHORT-NAME>TrigIn</SHORT-NAME>
                          <FRAME-PORT-REFS>
                            <FRAME-PORT-REF DEST="FRAME-PORT">/EcuInstances/EcuA/ChanA/FramePort_In</FRAME-PORT-REF>
                          </FRAME-PORT-REFS>
                          <FRAME-REF DEST="CAN-FRAME">/Communication/Frame/FrameIn</FRAME-REF>
                          <CAN-ADDRESSING-MODE>EXTENDED</CAN-ADDRESSING-MODE>
                          <CAN-FD-FRAME-SUPPORT>false</CAN-FD-FRAME-SUPPORT>
                          <IDENTIFIER>1024</IDENTIFIER>
                        </CAN-FRAME-TRIGGERING>
                      </FRAME-TRIGGERINGS>
                    </CAN-PHYSICAL-CHANNEL>
                  </PHYSICAL-CHANNELS>
                </CAN-CLUSTER-CONDITIONAL>
              </CAN-CLUSTER-VARIANTS>
            </CAN-CLUSTER>
          </ELEMENTS>
        </AR-PACKAGE>
        <AR-PACKAGE>
          <SHORT-NAME>Frame</SHORT-NAME>
          <ELEMENTS>
            <CAN-FRAME>
              <SHORT-NAME>FrameOut</SHORT-NAME>
              <FRAME-LENGTH>8</FRAME-LENGTH>
            </CAN-FRAME>
            <CAN-FRAME>
              <SHORT-NAME>FrameIn</SHORT-NAME>
              <FRAME-LENGTH>4</FRAME-LENGTH>
            </CAN-FRAME>
          </ELEMENTS>
        </AR-PACKAGE>
      </AR-PACKAGES>
    </AR-PACKAGE>
    <AR-PACKAGE>
      <SHORT-NAME>EcuInstances</SHORT-NAME>
      <ELEMENTS>
        <ECU-INSTANCE>
          <SHORT-NAME>EcuA</SHORT-NAME>
        </ECU-INSTANCE>
        <ECU-INSTANCE>
          <SHORT-NAME>EcuB</SHORT-NAME>
        </ECU-INSTANCE>
      </ELEMENTS>
    </AR-PACKAGE>
  </AR-PACKAGES>
</AUTOSAR>
"#;

#[derive(Default)]
struct Report {
    failures: Vec<String>,
}

impl Report {
    fn section(&self, title: &str) {
        println!("{title}");
    }

    fn check(&mut self, name: &str, ok: bool, detail: &str) {
        if ok {
            println!("  [ok]   {name}");
        } else {
            println!("  [FAIL] {name}  {detail}");
            self.failures.push(name.to_string());
        }
    }
}

pub fn run() -> i32 {
    println!("{}", "=".repeat(56));
    println!("BusSpyTool core selftest");
    println!("{}", "=".repeat(56));

    let dir = temp_dir();
    let mut report = Report::default();
    header(&mut report);
    channel_ids(&mut report);
    dlc(&mut report);
    frame_record(&mut report);
    batch_packing(&mut report);
    stat_record(&mut report);
    cyc_slot(&mut report);
    filter_and_ctrl(&mut report);
    protocol_extensions(&mut report);
    dual_wire_compat(&mut report);
    device_info_manifest(&mut report);
    packet_boundaries(&mut report);
    mock_device(&mut report);
    frame_stream(&mut report);
    endpoint_gates(&mut report);
    endpoint_scope_gates(&mut report);
    dual_endpoint_state(&mut report);
    dual_endpoint_isolation(&mut report);
    reply_correlation(&mut report);
    pending_isolation(&mut report);
    tx_sequence_reservations(&mut report);
    e2e_protection(&mut report);
    logfile_round_trip(&mut report, &dir);
    database_round_trip(&mut report, &dir);
    channel_databases(&mut report, &dir);
    trace_ownership(&mut report);
    arxml_network(&mut report);
    dbc_alignment(&mut report, &dir);
    project_round_trip(&mut report, &dir);
    project_errors(&mut report, &dir);
    let _ = std::fs::remove_dir_all(&dir);

    println!("{}", "=".repeat(56));
    if report.failures.is_empty() {
        println!("all checks passed");
        return 0;
    }
    println!("FAILED: {} check(s)", report.failures.len());
    for name in &report.failures {
        println!("  - {name}");
    }
    1
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("busspy-selftest");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建临时目录");
    dir
}

fn header(report: &mut Report) {
    report.section("BSTP header");
    let packet = Packet::new(msg_type::TX_FRAME, 0x1234, 0, vec![0x01, 0x02]);
    let raw = packet.encode();
    report.check(
        "header size is 12",
        bstp::HDR_SIZE == 12,
        &format!("got {}", bstp::HDR_SIZE),
    );
    report.check(
        "magic is BSTP little-endian",
        raw.starts_with(b"BSTP"),
        &format!("got {:?}", &raw[..4]),
    );
    report.check(
        "magic constant matches",
        bstp::MAGIC == 0x5054_5342,
        &format!("got {:#x}", bstp::MAGIC),
    );
    match Packet::decode(&raw) {
        Ok(back) => {
            report.check(
                "round-trip msg_type",
                back.msg_type == msg_type::TX_FRAME,
                &format!("got {:#x}", back.msg_type),
            );
            report.check(
                "round-trip seq",
                back.seq == 0x1234,
                &format!("got {:#x}", back.seq),
            );
            report.check(
                "round-trip payload",
                back.payload == vec![0x01, 0x02],
                &format!("got {:?}", back.payload),
            );
        }
        Err(error) => report.check("packet decodes", false, &error.to_string()),
    }
    let mut bad = raw.clone();
    bad[0] = b'X';
    report.check(
        "bad magic rejected",
        Packet::decode(&bad).is_err(),
        "no error",
    );
}

fn channel_ids(report: &mut Report) {
    report.section("stable channel IDs");
    report.check(
        "legacy CAN-FD ID preserved",
        chn::CANFD_1 == 0,
        &format!("got {}", chn::CANFD_1),
    );
    report.check(
        "legacy TWAI ID preserved",
        chn::CAN_CLASSIC_1 == 1,
        &format!("got {}", chn::CAN_CLASSIC_1),
    );
    report.check(
        "legacy ETH ID preserved",
        chn::ETH == 2,
        &format!("got {}", chn::ETH),
    );
    report.check(
        "second CAN-FD endpoint keeps ID 3",
        chn::CANFD_2 == 3,
        &format!("got {}", chn::CANFD_2),
    );
}

fn dlc(report: &mut Report) {
    report.section("DLC mapping");
    report.check(
        "DLC table matches CAN-FD",
        bstp::DLC_TO_LEN == [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64],
        &format!("got {:?}", bstp::DLC_TO_LEN),
    );
    report.check(
        "8 bytes -> DLC 8",
        matches!(bstp::len_to_dlc(8), Ok(8)),
        "mismatch",
    );
    report.check(
        "9 bytes round up to DLC 9",
        matches!(bstp::len_to_dlc(9), Ok(9)),
        "mismatch",
    );
    report.check(
        "12 bytes -> DLC 9",
        matches!(bstp::len_to_dlc(12), Ok(9)),
        "mismatch",
    );
    report.check(
        "64 bytes -> DLC 15",
        matches!(bstp::len_to_dlc(64), Ok(15)),
        "mismatch",
    );
    report.check(
        "65 bytes rejected",
        bstp::len_to_dlc(65).is_err(),
        "no error",
    );
    report.check(
        "round up length",
        matches!(bstp::round_up_len(9), Ok(12)),
        "mismatch",
    );
}

fn frame_record(report: &mut Report) {
    report.section("frame record");
    let frame = Frame {
        can_id: 0x1F33_4455,
        data: vec![0xAA, 0xBB, 0xCC],
        chn: chn::CANFD_2,
        ts_us: 123_456,
        fd: true,
        brs: true,
        esi: false,
        tx: true,
        ide: true,
        rtr: false,
        err: false,
    };
    let blob = match frame.encode() {
        Ok(blob) => blob,
        Err(error) => {
            report.check("frame encodes", false, &error.to_string());
            return;
        }
    };
    match Frame::decode(&blob, 0) {
        Ok((back, next)) => {
            report.check("frame round-trips", back == frame, &format!("got {back:?}"));
            report.check(
                "decode consumes the whole record",
                next == blob.len(),
                &format!("got {next}"),
            );
        }
        Err(error) => report.check("frame decodes", false, &error.to_string()),
    }
    report.check(
        "id text marks extended frames",
        frame.id_text() == "1F334455x",
        &frame.id_text(),
    );
    report.check(
        "data text is upper-case hex",
        frame.data_text() == "AA BB CC",
        &frame.data_text(),
    );
    report.check(
        "direction follows the tx flag",
        frame.direction() == "Tx",
        frame.direction(),
    );
}

fn batch_packing(report: &mut Report) {
    report.section("batch packing");
    let frames: Vec<Frame> = (0..200u32)
        .map(|index| Frame {
            can_id: 0x100 + index,
            data: vec![0xAA; 64],
            ..Frame::default()
        })
        .collect();
    let packets = match bstp::pack_frames(&frames, msg_type::TX_FRAME, 1, 0) {
        Ok(packets) => packets,
        Err(error) => {
            report.check("frames pack", false, &error.to_string());
            return;
        }
    };
    report.check(
        "every packet fits the MTU",
        packets
            .iter()
            .all(|packet| packet.payload.len() <= bstp::MAX_BATCH_PAYLOAD),
        "oversized packet",
    );
    report.check(
        "sequence numbers advance",
        packets
            .windows(2)
            .all(|pair| pair[1].seq == pair[0].seq.wrapping_add(1)),
        "seq not consecutive",
    );
    let mut decoded = Vec::new();
    for packet in &packets {
        match packet.frames() {
            Ok(batch) => decoded.extend(batch),
            Err(error) => {
                report.check("packed payload decodes", false, &error.to_string());
                return;
            }
        }
    }
    report.check(
        "all frames survive packing",
        decoded == frames,
        &format!("got {} frames", decoded.len()),
    );
}

fn stat_record(report: &mut Report) {
    report.section("STAT record");
    let stat = Stat {
        uptime_us: 123_456_789,
        rx_frames: 42,
        tx_frames: 7,
        rx_drop: 1,
        cyc_slots_active: 2,
        cyc_miss: 3,
        jitter_p99_us: 470,
        bus_load_permille: 125,
        tec: 1,
        rec: 2,
        link_up: true,
        wifi_power_dbm: 8,
        channel: chn::CANFD_2,
        clock_valid: true,
        ..Stat::default()
    };
    match Stat::decode(&stat.encode()) {
        Ok(back) => report.check("STAT round-trips", back == stat, &format!("got {back:?}")),
        Err(error) => report.check("STAT decodes", false, &error.to_string()),
    }
    report.check(
        "bus load is permille based",
        (stat.bus_load_percent() - 12.5).abs() < 1e-9,
        &format!("got {}", stat.bus_load_percent()),
    );
    report.check(
        "error state has a name",
        !stat.err_name().is_empty(),
        "empty name",
    );
}

fn cyc_slot(report: &mut Report) {
    report.section("CYC slot");
    let slot = CycSlot {
        slot_id: 7,
        frame: Frame {
            can_id: 0x555,
            data: vec![1, 2, 3, 4],
            ..Frame::default()
        },
        period_us: 10_000,
        e2e_cfg_idx: 0xFFFF,
        precise: true,
        mode_flags: 0,
        op: cyc_op::SET,
    };
    match slot.encode() {
        Ok(blob) => {
            report.check(
                "period leads the header",
                u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) == 10_000,
                &format!("got {:?}", &blob[..4]),
            );
            report.check(
                "slot id follows the period",
                u16::from_le_bytes([blob[4], blob[5]]) == 7,
                &format!("got {:?}", &blob[4..6]),
            );
            report.check(
                "frame follows the header",
                blob.len() == bstp::CYC_HDR_SIZE + slot.frame.wire_size(),
                &format!("got {} bytes", blob.len()),
            );
        }
        Err(error) => report.check("slot encodes", false, &error.to_string()),
    }
}

fn filter_and_ctrl(report: &mut Report) {
    report.section("filter / ctrl packets");
    let bus = bstp::ctrl_packet(ctrl::BUS_ON, 0, 5, chn::CANFD_2);
    report.check(
        "bus control carries the endpoint",
        bus.msg_type == msg_type::CTRL && bus.payload[1] == chn::CANFD_2,
        &format!("got {:?}", bus.payload),
    );
    let radio = bstp::ctrl_packet(ctrl::WIFI_OFF, 0, 6, chn::CANFD_2);
    report.check(
        "radio control stays global",
        radio.payload[1] == 0,
        &format!("got {:?}", radio.payload),
    );
    let entry = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    let filters = bstp::filters_packet(
        &[entry],
        filter_action::ADD,
        filter_target::SOFTWARE,
        9,
        chn::CANFD_1,
    );
    report.check(
        "filter table header names action / target / count / endpoint",
        filters.msg_type == msg_type::FILTER_SET
            && filters.payload[0] == filter_action::ADD
            && filters.payload[1] == filter_target::SOFTWARE
            && filters.payload[2] == 1
            && filters.payload[3] == chn::CANFD_1,
        &format!("got {:?}", filters.payload),
    );
    report.check(
        "stat request keeps endpoint 0 on the legacy wire form",
        bstp::stat_packet(chn::CANFD_1, 1).payload.is_empty(),
        "payload not empty",
    );
    report.check(
        "stat request names other endpoints",
        bstp::stat_packet(chn::CANFD_2, 1).payload == vec![chn::CANFD_2],
        "mismatch",
    );
}

fn connect(report: &mut Report, frame_rate: u32, mode: CapabilityMode) -> Option<Device> {
    let mut device = Device::new(Box::new(MockTransport::new(frame_rate, mode)));
    match device.connect() {
        Ok(()) => Some(device),
        Err(error) => {
            report.check("HELLO handshake", false, &error);
            None
        }
    }
}

fn mock_device(report: &mut Report) {
    report.section("mock device");
    let Some(mut device) = connect(report, 0, CapabilityMode::Device) else {
        return;
    };
    report.check("HELLO handshake", true, "");

    let capabilities = device.capabilities();
    report.check(
        "capabilities come from the device",
        capabilities.source == CapabilitySource::Device && capabilities.confirmed,
        &format!("got {:?}", capabilities.source),
    );
    report.check(
        "both CAN-FD endpoints are present",
        capabilities.available_channels().contains(&chn::CANFD_1)
            && capabilities.available_channels().contains(&chn::CANFD_2),
        &format!("got {:?}", capabilities.available_channels()),
    );
    report.check(
        "absent endpoint cannot transmit",
        !capabilities.can_tx(chn::ETH),
        "eth allowed",
    );
    report.check(
        "firmware version is reported",
        device.firmware_version().as_deref() == Some("0.4.5-mock"),
        &format!("got {:?}", device.firmware_version()),
    );

    let frame = Frame {
        can_id: 0x321,
        data: vec![0xAA; 8],
        chn: chn::CANFD_2,
        ..Frame::default()
    };
    report.check(
        "sync send waits for TX_ACK",
        device.send_frame(&frame, true, Duration::from_secs(2)),
        "send failed",
    );

    let slot = device.add_cyc(frame, 10_000, true, 0xFFFF, false);
    report.check("cyclic slot is accepted", slot.is_some(), "rejected");
    report.check(
        "slot shows up in the table",
        device.cyc_slots().len() == 1,
        &format!("got {} slots", device.cyc_slots().len()),
    );
    if let Some(slot) = slot {
        report.check(
            "slot can be removed",
            device.remove_cyc(slot) && device.cyc_slots().is_empty(),
            "remove failed",
        );
    }

    let config = CanFdConfig {
        channel: chn::CANFD_2,
        arb_kbps: 1000,
        data_kbps: 5000,
        ..CanFdConfig::default()
    };
    match device.set_canfd_config(&config, Duration::from_secs(2)) {
        Some(ack) => report.check(
            "configuration is acknowledged",
            ack.ok() && ack.arb_kbps == 1000,
            &format!("status {}", ack.status),
        ),
        None => report.check("configuration is acknowledged", false, "no CFG_ACK"),
    }
    match device.get_config(chn::CANFD_2, Duration::from_secs(2)) {
        Some(info) => report.check(
            "configuration reads back",
            info.channel == chn::CANFD_2 && info.data_kbps == 5000,
            &format!("got {}k", info.data_kbps),
        ),
        None => report.check("configuration reads back", false, "no CFG_INFO"),
    }

    let received: Arc<(Mutex<Option<Stat>>, Condvar)> =
        Arc::new((Mutex::new(None), Condvar::new()));
    let sink = Arc::clone(&received);
    device.add_stat_listener(move |stat| {
        *sink.0.lock().unwrap() = Some(stat.clone());
        sink.1.notify_all();
    });
    report.check(
        "stat request is accepted",
        device.request_stat(chn::CANFD_1),
        "rejected",
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    let got = {
        let (lock, condvar) = &*received;
        let mut guard = lock.lock().unwrap();
        loop {
            if guard.is_some() {
                break true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break false;
            }
            guard = condvar.wait_timeout(guard, remaining).unwrap().0;
        }
    };
    report.check("STAT arrives", got, "no STAT");
    device.disconnect();
}

fn wait_for<F>(frames: &Arc<Mutex<Vec<Frame>>>, timeout: Duration, predicate: F) -> bool
where
    F: Fn(&[Frame]) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        if predicate(&frames.lock().unwrap()) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn frame_stream(report: &mut Report) {
    report.section("frame stream / software filter");
    let Some(mut device) = connect(report, 400, CapabilityMode::Device) else {
        return;
    };
    let entry = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    let accepted = [chn::CANFD_1, chn::CANFD_2].iter().all(|channel| {
        device.set_filters(
            std::slice::from_ref(&entry),
            filter_target::SOFTWARE,
            filter_action::ADD,
            *channel,
        )
    });
    report.check("software filter is accepted", accepted, "rejected");

    let frames = Arc::new(Mutex::new(Vec::<Frame>::new()));
    let sink = Arc::clone(&frames);
    device.add_frame_listener(move |batch| sink.lock().unwrap().extend_from_slice(batch));
    report.check(
        "frames stream in",
        wait_for(&frames, Duration::from_secs(3), |batch| batch.len() > 10),
        "no frames",
    );
    report.check(
        "software filter hides other ids",
        frames
            .lock()
            .unwrap()
            .iter()
            .all(|frame| frame.can_id == 0x123),
        "unlisted id leaked",
    );
    report.check(
        "filtered frames are counted",
        device.filtered_frames() > 0,
        "counter stays 0",
    );

    let frame = device.wait_for_frame(
        Some(0x123),
        Some(false),
        Some(chn::CANFD_1),
        Duration::from_secs(3),
    );
    report.check(
        "wait_for_frame matches id and endpoint",
        frame.is_some_and(|frame| frame.can_id == 0x123 && frame.chn == chn::CANFD_1),
        "no matching frame",
    );
    report.check(
        "wait_for_frame times out on a missing id",
        device
            .wait_for_frame(
                Some(0x7FF),
                None,
                Some(chn::CANFD_1),
                Duration::from_millis(200),
            )
            .is_none(),
        "unexpected frame",
    );
    device.disconnect();
}

fn endpoint_gates(report: &mut Report) {
    report.section("absent / unknown / legacy endpoint gates");
    if let Some(legacy) = connect(report, 0, CapabilityMode::Legacy) {
        let capabilities = legacy.capabilities();
        report.check(
            "legacy mode only exposes endpoint 0",
            capabilities.source == CapabilitySource::Legacy
                && capabilities.available_channels() == vec![chn::CANFD_1],
            &format!("got {:?}", capabilities.available_channels()),
        );
        report.check(
            "legacy mode blocks the second endpoint",
            !capabilities.can_tx(chn::CANFD_2),
            "allowed",
        );
    }
    if let Some(unknown) = connect(report, 0, CapabilityMode::Unknown) {
        let frame = Frame {
            can_id: 0x123,
            data: vec![1, 2, 3],
            chn: chn::CANFD_1,
            ..Frame::default()
        };
        report.check(
            "unknown profile disables send",
            !unknown.send_frame(&frame, true, Duration::from_secs(1)),
            "send succeeded",
        );
        report.check(
            "unknown profile disables configuration",
            unknown
                .set_canfd_config(&CanFdConfig::default(), Duration::from_secs(1))
                .is_none(),
            "config accepted",
        );
        report.check(
            "unknown profile still answers stat",
            unknown.request_stat(chn::CANFD_1),
            "rejected",
        );
    }
}

fn logfile_round_trip(report: &mut Report, dir: &Path) {
    report.section("log file import / export");
    let asc = dir.join("selftest.asc");
    std::fs::write(&asc, ASC_SAMPLE).expect("写样本");
    let log = match read_log(&asc) {
        Ok(log) => log,
        Err(error) => {
            report.check("ASC import", false, &error.0);
            return;
        }
    };
    report.check(
        "ASC frames are imported",
        log.frames.len() == 5,
        &format!("got {}", log.frames.len()),
    );
    report.check(
        "remote frames carry no payload",
        log.frames
            .iter()
            .all(|frame| !frame.rtr || frame.data.is_empty()),
        "remote frame has data",
    );

    let blf = dir.join("selftest.blf");
    match export_blf(&log.frames, &blf) {
        Ok(count) => report.check(
            "BLF export writes every frame",
            count == log.frames.len(),
            &format!("got {count}"),
        ),
        Err(error) => {
            report.check("BLF export", false, &error.0);
            return;
        }
    }
    match read_log(&blf) {
        Ok(back) => {
            report.check(
                "BLF round-trips frame content",
                back.frames.len() == log.frames.len()
                    && back.frames.iter().zip(&log.frames).all(|(a, b)| {
                        a.can_id == b.can_id
                            && a.data == b.data
                            && a.chn == b.chn
                            && a.fd == b.fd
                            && a.brs == b.brs
                            && a.esi == b.esi
                            && a.tx == b.tx
                            && a.ide == b.ide
                            && a.rtr == b.rtr
                            && a.err == b.err
                    }),
                "frames differ",
            );
            report.check(
                "BLF round-trips channels",
                back.channels == log.channels,
                &format!("got {:?}", back.channels),
            );
            report.check(
                "BLF keeps the relative timing",
                back.frames
                    .iter()
                    .zip(&log.frames)
                    .all(|(a, b)| a.ts_us - back.frames[0].ts_us == b.ts_us - log.frames[0].ts_us),
                "intervals differ",
            );
        }
        Err(error) => report.check("BLF import", false, &error.0),
    }

    let exported_asc = dir.join("selftest-export.asc");
    match export_asc(&log.frames, &exported_asc) {
        Ok(count) => report.check(
            "ASC export writes every frame",
            count == log.frames.len(),
            &format!("got {count}"),
        ),
        Err(error) => {
            report.check("ASC export", false, &error.0);
            return;
        }
    }
    match read_log(&exported_asc) {
        Ok(back) => {
            report.check(
                "ASC round-trips frame content",
                back.frames.len() == log.frames.len()
                    && back.frames.iter().zip(&log.frames).all(|(a, b)| {
                        a.can_id == b.can_id
                            && a.data == b.data
                            && a.chn == b.chn
                            && a.fd == b.fd
                            && a.brs == b.brs
                            && a.esi == b.esi
                            && a.tx == b.tx
                            && a.ide == b.ide
                            && a.rtr == b.rtr
                            && a.err == b.err
                    }),
                "frames differ",
            );
            report.check(
                "ASC round-trips channels",
                back.channels == log.channels,
                &format!("got {:?}", back.channels),
            );
            report.check(
                "ASC keeps the relative timing",
                back.frames
                    .iter()
                    .zip(&log.frames)
                    .all(|(a, b)| a.ts_us - back.frames[0].ts_us == b.ts_us - log.frames[0].ts_us),
                "intervals differ",
            );
        }
        Err(error) => report.check("ASC export import", false, &error.0),
    }

    let unknown = dir.join("selftest.txt");
    std::fs::write(&unknown, "nothing").expect("写样本");
    report.check(
        "unknown suffix is rejected",
        read_log(&unknown).is_err(),
        "accepted",
    );
}

fn database_round_trip(report: &mut Report, dir: &Path) {
    report.section("database decode / encode");
    let path = dir.join("selftest.dbc");
    std::fs::write(&path, DBC_SAMPLE).expect("写样本");
    let mut database = CanDatabase::new(path.to_string_lossy().to_string(), 0);
    report.check("DBC loads", database.load(|_| {}), "load failed");
    let Some(info) = database.message_by_name("FrameOut") else {
        report.check("message is indexed by name", false, "missing");
        return;
    };
    report.check(
        "message keeps its frame id",
        info.frame_id == 256,
        &format!("got {}", info.frame_id),
    );

    let data = [0x10, 0x27, 0x01, 0, 0, 0, 0, 0];
    match database.decode(info, &data) {
        Some(values) => {
            report.check(
                "scaled signal decodes",
                values.get("Speed") == Some(100.0),
                &format!("got {:?}", values.get("Speed")),
            );
            report.check(
                "single bit signal decodes",
                values.get("Flag") == Some(1.0),
                &format!("got {:?}", values.get("Flag")),
            );
        }
        None => report.check("frame decodes", false, "decode failed"),
    }

    let values = HashMap::from([("Speed".to_string(), 100.0), ("Flag".to_string(), 1.0)]);
    // 未被信号覆盖的位按 0xFF 填充，所以只比对信号占用的位。
    match database.encode("FrameOut", &values) {
        Some(encoded) => report.check(
            "signals encode back to the same bits",
            encoded.len() == 8
                && encoded[0] == data[0]
                && encoded[1] == data[1]
                && encoded[2] & 0x01 == 0x01,
            &format!("got {encoded:?}"),
        ),
        None => report.check("signals encode back", false, "encode failed"),
    }
}

fn project_round_trip(report: &mut Report, dir: &Path) {
    report.section("project file");
    let path = dir.join("selftest");
    let mut project = Project::new("selftest");
    project.mark_dirty();
    match project.save(Some(&path), None) {
        Ok(()) => match Project::load(&path) {
            Ok(loaded) => {
                report.check(
                    "project name survives a save",
                    loaded.name == "selftest",
                    &loaded.name,
                );
                report.check("saved project is clean", !loaded.dirty, "still dirty");
            }
            Err(error) => report.check("project loads back", false, &error),
        },
        Err(error) => report.check("project saves", false, &error),
    }
    report.check(
        "missing project reports an error",
        Project::load(&dir.join("missing.bsp")).is_err(),
        "no error",
    );
}

// ---------- 通用小工具 ----------

fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if predicate() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn poll_ack(handle: &TdcCalibration, timeout: Duration) -> Option<ConfigAck> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(result) = handle.poll() {
            return result;
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

// ---------- 1) 协议扩展字段 ----------

fn protocol_extensions(report: &mut Report) {
    report.section("v0.3 protocol extensions");

    let info = CfgInfo {
        capabilities: 0x3FFF,
        ctrl_type: ctrl_type::NON_ISO_FD,
        ctrl_mode: ctrl_mode::LISTEN_ONLY,
        timing_mode: 1,
        sample_point: 75,
        tdc_mode: tdc_mode::MANUAL,
        tdc_offset: -3,
        filter_count: 4,
        opt_flags: 0x01,
        arb_kbps: 500,
        data_kbps: 2000,
        arb_nbcfg: 0x003E_0F0E,
        data_nbcfg: 0x000E_0404,
        reserved: 0,
        channel: chn::CANFD_1,
    };
    let blob = info.encode();
    report.check(
        "CFG_INFO is 32 bytes",
        blob.len() == 32,
        &format!("got {}", blob.len()),
    );
    match CfgInfo::decode(&blob) {
        Ok(back) => {
            report.check(
                "CFG_INFO controller type / mode round-trip",
                back.ctrl_type == ctrl_type::NON_ISO_FD && back.ctrl_mode == ctrl_mode::LISTEN_ONLY,
                &format!("got {} / {}", back.ctrl_type, back.ctrl_mode),
            );
            report.check(
                "CFG_INFO raw timing registers round-trip",
                back.arb_nbcfg == 0x003E_0F0E && back.data_nbcfg == 0x000E_0404,
                &format!("got {:#x} / {:#x}", back.arb_nbcfg, back.data_nbcfg),
            );
            report.check(
                "CFG_INFO TDC and timing mode round-trip",
                back.tdc_mode == tdc_mode::MANUAL && back.tdc_offset == -3 && back.timing_mode == 1,
                &format!(
                    "got {} / {} / {}",
                    back.tdc_mode, back.tdc_offset, back.timing_mode
                ),
            );
        }
        Err(error) => report.check("CFG_INFO decodes", false, &error.to_string()),
    }

    let config = CanFdConfig {
        ctrl_type: ctrl_type::CLASSIC,
        ctrl_mode: ctrl_mode::LOOPBACK,
        timing_mode: 1,
        opt_flags: 0x01,
        arb_nbcfg: 0x003E_0F0E,
        data_nbcfg: 0x000E_0404,
        ..CanFdConfig::default()
    };
    let blob = config.encode();
    report.check(
        "CFG_SET carries the extension block",
        blob.len() == 32,
        &format!("got {}", blob.len()),
    );
    match CanFdConfig::decode(&blob) {
        Ok(back) => report.check(
            "CFG_SET extension round-trips",
            back.ctrl_type == ctrl_type::CLASSIC
                && back.ctrl_mode == ctrl_mode::LOOPBACK
                && back.timing_mode == 1
                && back.arb_nbcfg == 0x003E_0F0E
                && back.data_nbcfg == 0x000E_0404,
            &format!("got {back:?}"),
        ),
        Err(error) => report.check("CFG_SET decodes", false, &error.to_string()),
    }

    let ack = ConfigAck {
        ctrl_type: ctrl_type::NON_ISO_FD,
        ctrl_mode: ctrl_mode::LISTEN_ONLY,
        filter_count: 4,
        opt_flags: 0x01,
        arb_nbcfg: 0x003E_0F0E,
        data_nbcfg: 0x000E_0404,
        ..ConfigAck::default()
    };
    let blob = ack.encode();
    report.check(
        "CFG_ACK carries the extension block",
        blob.len() == 32,
        &format!("got {}", blob.len()),
    );
    match ConfigAck::decode(&blob) {
        Ok(back) => {
            report.check(
                "CFG_ACK extension decodes",
                back.ctrl_type == ctrl_type::NON_ISO_FD
                    && back.ctrl_mode == ctrl_mode::LISTEN_ONLY
                    && back.filter_count == 4
                    && back.opt_flags == 0x01,
                &format!("got {back:?}"),
            );
            report.check(
                "CFG_ACK raw timing decodes",
                back.arb_nbcfg == 0x003E_0F0E && back.data_nbcfg == 0x000E_0404,
                &format!("got {:#x} / {:#x}", back.arb_nbcfg, back.data_nbcfg),
            );
        }
        Err(error) => report.check("CFG_ACK decodes", false, &error.to_string()),
    }
    report.check(
        "legacy CFG_ACK decodes without the extension",
        ConfigAck::decode(&blob[..16]).is_ok_and(|ack| ack.arb_nbcfg == 0 && ack.filter_count == 0),
        "extension leaked into the legacy form",
    );

    let tx_ack = TxAck {
        count_ok: 3,
        count_fail: 1,
        first_error: 2,
        status: 1,
    };
    match TxAck::decode(&tx_ack.encode()) {
        Ok(back) => report.check(
            "TX_ACK round-trips",
            back == tx_ack && !back.ok() && back.first_error == 2,
            &format!("got {back:?}"),
        ),
        Err(error) => report.check("TX_ACK decodes", false, &error.to_string()),
    }

    let entry = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    let filters = bstp::filters_packet(
        std::slice::from_ref(&entry),
        filter_action::ADD,
        filter_target::HARDWARE,
        9,
        chn::CANFD_1,
    );
    report.check(
        "FILTER packet is a 4-byte header plus one 12-byte record",
        filters.msg_type == msg_type::FILTER_SET && filters.payload.len() == 16,
        &format!("got {}", filters.payload.len()),
    );
    report.check(
        "FILTER record keeps id, mask and flags",
        u32::from_le_bytes([
            filters.payload[4],
            filters.payload[5],
            filters.payload[6],
            filters.payload[7],
        ]) == 0x123
            && u32::from_le_bytes([
                filters.payload[8],
                filters.payload[9],
                filters.payload[10],
                filters.payload[11],
            ]) == 0x7FF
            && filters.payload[12] == 0,
        &format!("got {:?}", &filters.payload[4..16]),
    );

    let e2e_entry = E2EEntry {
        profile: 11,
        counter_mod: 15,
        byte_offset: 0,
        data_length_bytes: 8,
        data_id: 0x123,
        counter_offset_bits: 8,
        crc_offset_bits: 0,
        data_id_mode: 3,
        counter_bits: 4,
        counter_init: 0,
    };
    let e2e = bstp::e2e_packet(std::slice::from_ref(&e2e_entry), 10, chn::CANFD_2);
    report.check(
        "E2E packet is a 4-byte header plus one 16-byte record",
        e2e.msg_type == msg_type::E2E_SET && e2e.payload.len() == 20,
        &format!("got {}", e2e.payload.len()),
    );
    report.check(
        "E2E record keeps the profile fields",
        e2e.payload[4] == 11
            && e2e.payload[5] == 15
            && e2e.payload[8] == 0x23
            && e2e.payload[9] == 0x01
            && e2e.payload[13] == 3
            && e2e.payload[14] == 4,
        &format!("got {:?}", &e2e.payload[4..20]),
    );

    let stat = Stat {
        rx_frames: 2,
        peak_load_permille: 250,
        rx_extended: 7,
        rx_pending: true,
        wifi_power_dbm: 8,
        ..Stat::default()
    };
    let blob = stat.encode();
    report.check(
        "STAT extension block adds 32 bytes plus endpoint and clock",
        blob.len() == 43 + 32 + 2,
        &format!("got {}", blob.len()),
    );
    match Stat::decode(&blob) {
        Ok(back) => {
            report.check(
                "STAT extension fields round-trip",
                back.peak_load_permille == 250 && back.rx_extended == 7 && back.rx_pending,
                &format!("got {back:?}"),
            );
            report.check(
                "legacy STAT ignores the extension block",
                Stat::decode(&blob[..43]).is_ok_and(|legacy| {
                    legacy.rx_frames == 2 && legacy.peak_load_permille == 0 && !legacy.rx_pending
                }),
                "extension leaked into the legacy form",
            );
        }
        Err(error) => report.check("STAT decodes", false, &error.to_string()),
    }

    let slot = CycSlot {
        slot_id: 1,
        frame: Frame {
            can_id: 0x10,
            data: vec![0xAA],
            ..Frame::default()
        },
        period_us: 1000,
        e2e_cfg_idx: 0xFFFF,
        precise: false,
        mode_flags: bstp::CYC_FLAG_NO_COMPENSATION,
        op: cyc_op::PAUSE,
    };
    match slot.encode() {
        Ok(blob) => {
            report.check(
                "CYC slot carries the no-compensation flag",
                blob[9] == bstp::CYC_FLAG_NO_COMPENSATION,
                &format!("got {:#x}", blob[9]),
            );
            report.check(
                "CYC slot carries the pause opcode",
                u16::from_le_bytes([blob[10], blob[11]]) == u16::from(cyc_op::PAUSE),
                &format!("got {:?}", &blob[10..12]),
            );
        }
        Err(error) => report.check("CYC slot encodes", false, &error.to_string()),
    }
}

// ---------- 2a) 双端点线上兼容 ----------

fn dual_wire_compat(report: &mut Report) {
    report.section("dual-endpoint wire compatibility");

    let stat = Stat {
        rx_frames: 123,
        rx_fd: 91,
        channel: chn::CANFD_2,
        clock_valid: true,
        wifi_power_dbm: 8,
        ..Stat::default()
    };
    let payload = stat.encode();
    report.check(
        "dual STAT is exactly 77 bytes",
        payload.len() == 77,
        &format!("got {}", payload.len()),
    );
    report.check(
        "endpoint and clock are appended after the extension block",
        payload[75] == chn::CANFD_2 && payload[76] == 1,
        &format!("got {:?}", &payload[75..]),
    );
    match Stat::decode(&payload) {
        Ok(back) => report.check(
            "dual STAT decodes with its own endpoint",
            back.channel == chn::CANFD_2 && back.clock_valid && back.rx_fd == 91,
            &format!("got {back:?}"),
        ),
        Err(error) => report.check("dual STAT decodes", false, &error.to_string()),
    }
    let legacy: Vec<bool> = [43usize, 75]
        .iter()
        .map(|length| {
            Stat::decode(&payload[..*length])
                .is_ok_and(|legacy| legacy.channel == chn::CANFD_1 && !legacy.clock_valid)
        })
        .collect();
    report.check(
        "legacy 43 / 75 byte STAT stays on endpoint 0",
        legacy.iter().all(|ok| *ok),
        "legacy decode reported another endpoint",
    );
    report.check(
        "76-byte marker names the endpoint without a valid clock",
        Stat::decode(&payload[..76])
            .is_ok_and(|partial| partial.channel == chn::CANFD_2 && !partial.clock_valid),
        "clock validity leaked",
    );
    let queued = Stat {
        tx_echo_drop: Some(0),
        rx_queue_drop: Some(0),
        rx_queue_depth: Some(0),
        tx_echo_queue_depth: Some(0),
        rx_overflow: Some(0),
        ..stat.clone()
    };
    let full = queued.encode();
    report.check(
        "zero queue diagnostics stay distinguishable from absent",
        full.len() == 97 && Stat::decode(&full).is_ok_and(|back| back.tx_echo_drop == Some(0)),
        "zero diagnostics collapsed",
    );
    report.check(
        "truncated queue diagnostics stay absent",
        (77..97).all(|length| {
            Stat::decode(&full[..length]).is_ok_and(|stat| stat.tx_echo_drop.is_none())
        }),
        "absent diagnostics reported as zero",
    );

    report.check(
        "empty STAT request stays on the legacy wire form",
        bstp::stat_packet(chn::CANFD_1, 1).payload.is_empty(),
        "payload not empty",
    );
    report.check(
        "second endpoint STAT request is one byte",
        bstp::stat_packet(chn::CANFD_2, 1).payload == vec![chn::CANFD_2],
        "mismatch",
    );

    let info = CfgInfo {
        arb_kbps: 250,
        reserved: 0x1234_5600,
        channel: chn::CANFD_2,
        ..CfgInfo::default()
    };
    let encoded = info.encode();
    report.check(
        "CFG_INFO endpoint borrows the reserved byte 28",
        encoded.len() == 32 && encoded[28] == chn::CANFD_2 && encoded[29..] == [0x56, 0x34, 0x12],
        &format!("got {:?}", &encoded[28..]),
    );
    report.check(
        "CFG_INFO endpoint round-trips",
        CfgInfo::decode(&encoded).is_ok_and(|back| back.channel == chn::CANFD_2),
        "endpoint lost",
    );
    report.check(
        "legacy CFG_INFO defaults to endpoint 0",
        CfgInfo::decode(&CfgInfo::default().encode())
            .is_ok_and(|back| back.channel == chn::CANFD_1),
        "endpoint changed",
    );

    let ack = ConfigAck {
        arb_kbps: 250,
        channel: chn::CANFD_2,
        ..ConfigAck::default()
    };
    report.check(
        "CFG_ACK endpoint borrows the reserved byte 13",
        ConfigAck::decode(&ack.encode()).is_ok_and(|back| back.channel == chn::CANFD_2),
        "endpoint lost",
    );
    report.check(
        "legacy CFG_ACK defaults to endpoint 0",
        ConfigAck::decode(&ConfigAck::default().encode())
            .is_ok_and(|back| back.channel == chn::CANFD_1),
        "endpoint changed",
    );

    let scoped: Vec<bool> = [ctrl::BUS_ON, ctrl::BUS_OFF, ctrl::RESET]
        .iter()
        .map(|command| {
            bstp::ctrl_packet(*command, 7, 3, chn::CANFD_2).payload
                == vec![*command, chn::CANFD_2, 7, 0]
        })
        .collect();
    report.check(
        "bus control stays endpoint scoped",
        scoped.iter().all(|ok| *ok),
        "endpoint lost",
    );
    let global: Vec<bool> = [ctrl::WIFI_ON, ctrl::WIFI_POWER, ctrl::DOWNLOAD]
        .iter()
        .map(|command| bstp::ctrl_packet(*command, 0, 3, chn::CANFD_2).payload[1] == 0)
        .collect();
    report.check(
        "radio and download control stay global",
        global.iter().all(|ok| *ok),
        "endpoint leaked into a global command",
    );

    let entry = E2EEntry {
        data_id: 0x123,
        ..E2EEntry::default()
    };
    let mut expected = vec![1u8, chn::CANFD_2, 0, 0];
    expected.extend_from_slice(&entry.encode());
    report.check(
        "E2E header selects the table without touching the records",
        bstp::e2e_packet(std::slice::from_ref(&entry), 1, chn::CANFD_2).payload == expected,
        "header / record mismatch",
    );
}

// ---------- 8) DEVICE_INFO 清单与端点能力 ----------

fn device_info_manifest(report: &mut Report) {
    report.section("DEVICE_INFO manifest / endpoint capabilities");

    let mut endpoints = BTreeMap::new();
    endpoints.insert(
        chn::CANFD_1,
        EndpointInfo {
            endpoint_id: chn::CANFD_1,
            bus_type: endpoint_bus::CAN,
            present: true,
            mode_bits: endpoint_mode::CLASSIC | endpoint_mode::FD | endpoint_mode::BRS,
            max_arb_kbps: 1000,
            max_data_kbps: 8000,
            feature_bits: endpoint_feature::HW_FILTER | endpoint_feature::TIMESTAMP,
            label: "CAN-FD 1".to_string(),
        },
    );
    endpoints.insert(
        chn::CAN_CLASSIC_1,
        EndpointInfo {
            endpoint_id: chn::CAN_CLASSIC_1,
            bus_type: endpoint_bus::CAN,
            present: false,
            mode_bits: endpoint_mode::CLASSIC,
            max_arb_kbps: 1000,
            max_data_kbps: 0,
            feature_bits: 0,
            label: "CAN 2.0B 1".to_string(),
        },
    );
    let manifest = DeviceInfo {
        tlv_version: 1,
        model: "BusSpy Script".to_string(),
        hw_version: "SCRIPT-HW-0.1.0".to_string(),
        hw_profile: "script profile".to_string(),
        serial: "SCRIPT0000001".to_string(),
        firmware: "0.0.0-script".to_string(),
        power_policy: "no-sleep".to_string(),
        endpoints,
    };
    let blob = match manifest.encode() {
        Ok(blob) => blob,
        Err(error) => {
            report.check("DEVICE_INFO encodes", false, &error.to_string());
            return;
        }
    };
    let decoded = match DeviceInfo::decode(&blob) {
        Ok(decoded) => decoded,
        Err(error) => {
            report.check("DEVICE_INFO decodes", false, &error.to_string());
            return;
        }
    };
    report.check(
        "identity TLVs round-trip",
        decoded.model == manifest.model
            && decoded.hw_version == manifest.hw_version
            && decoded.hw_profile == manifest.hw_profile
            && decoded.serial == manifest.serial
            && decoded.firmware == manifest.firmware
            && decoded.power_policy == manifest.power_policy,
        "identity mismatch",
    );
    report.check(
        "endpoint descriptors round-trip",
        decoded.endpoints.len() == 2
            && decoded
                .endpoint(chn::CANFD_1)
                .is_some_and(|endpoint| endpoint.present && endpoint.max_data_kbps == 8000)
            && decoded
                .endpoint(chn::CAN_CLASSIC_1)
                .is_some_and(|endpoint| !endpoint.present),
        &format!("got {} endpoints", decoded.endpoints.len()),
    );
    report.check(
        "only assembled endpoints are listed as present",
        decoded
            .present_endpoints()
            .iter()
            .map(|endpoint| endpoint.endpoint_id)
            .collect::<Vec<u8>>()
            == vec![chn::CANFD_1],
        "unexpected present endpoint",
    );

    let mut with_unknown = blob.clone();
    with_unknown.splice(4..4, [99u8, 2, b'h', b'i']);
    report.check(
        "unknown TLVs are skipped",
        DeviceInfo::decode(&with_unknown).is_ok_and(|info| info.serial == manifest.serial),
        "unknown TLV broke the parse",
    );

    let descriptor = |endpoint: &EndpointInfo| -> Vec<u8> {
        let label = endpoint.label.as_bytes();
        let mut value = vec![
            endpoint.endpoint_id,
            endpoint.bus_type,
            u8::from(endpoint.present),
            endpoint.mode_bits,
        ];
        value.extend_from_slice(&endpoint.max_arb_kbps.to_le_bytes());
        value.extend_from_slice(&endpoint.max_data_kbps.to_le_bytes());
        value.extend_from_slice(&endpoint.feature_bits.to_le_bytes());
        value.push(label.len() as u8);
        value.push(0);
        value.extend_from_slice(label);
        let mut out = vec![5u8, value.len() as u8];
        out.extend_from_slice(&value);
        out
    };
    let first = decoded.endpoint(chn::CANFD_1).expect("端点 0");
    let mut duplicate = vec![1u8, 2, 0, 0];
    duplicate.extend_from_slice(&descriptor(first));
    duplicate.extend_from_slice(&descriptor(first));
    report.check(
        "duplicate endpoint descriptors are rejected",
        matches!(
            DeviceInfo::decode(&duplicate),
            Err(bstp::BstpError::DuplicateEndpoint(_))
        ),
        "accepted",
    );
    let mut mismatch = vec![1u8, 2, 0, 0];
    mismatch.extend_from_slice(&descriptor(first));
    report.check(
        "declared endpoint count must match",
        matches!(
            DeviceInfo::decode(&mismatch),
            Err(bstp::BstpError::EndpointCountMismatch { .. })
        ),
        "accepted",
    );
    report.check(
        "truncated endpoint descriptor is rejected",
        DeviceInfo::decode(&[1u8, 1, 0, 0, 5, 0x10, 0x00]).is_err(),
        "accepted",
    );

    let capabilities = DeviceCapabilities {
        source: CapabilitySource::Device,
        confirmed: true,
        info: Some(decoded.clone()),
    };
    report.check(
        "device source exposes only assembled endpoints",
        capabilities.available_channels() == vec![chn::CANFD_1]
            && capabilities.is_present(chn::CANFD_1)
            && !capabilities.is_present(chn::CAN_CLASSIC_1),
        &format!("got {:?}", capabilities.available_channels()),
    );
    report.check(
        "device source gates transmit and configuration",
        capabilities.can_tx(chn::CANFD_1)
            && capabilities.can_configure(chn::CANFD_1)
            && !capabilities.can_tx(chn::CAN_CLASSIC_1)
            && !capabilities.can_configure(chn::CAN_CLASSIC_1),
        "absent endpoint allowed",
    );
    report.check(
        "power policy is reported verbatim",
        capabilities.power_policy_text() == "免深睡",
        capabilities.power_policy_text(),
    );
    let legacy = DeviceCapabilities {
        source: CapabilitySource::Legacy,
        confirmed: false,
        info: Some(decoded),
    };
    report.check(
        "legacy source only exposes endpoint 0",
        legacy.available_channels() == vec![chn::CANFD_1]
            && legacy.can_tx(chn::CANFD_1)
            && !legacy.is_present(chn::CANFD_2),
        &format!("got {:?}", legacy.available_channels()),
    );
    let unknown = DeviceCapabilities::default();
    report.check(
        "unknown source exposes nothing",
        unknown.available_channels().is_empty()
            && !unknown.can_tx(chn::CANFD_1)
            && unknown.power_policy_text() == "电源策略未知",
        "unknown profile allowed a write",
    );
}

// ---------- 7) 包边界 ----------

fn packet_boundaries(report: &mut Report) {
    report.section("packet boundaries");

    let frames: Vec<Frame> = (0..3u32)
        .map(|index| Frame {
            can_id: 0x100 + index,
            data: vec![0xAA; 5],
            chn: chn::CANFD_1,
            ..Frame::default()
        })
        .collect();
    let packets = match bstp::pack_frames(&frames, msg_type::RX_FRAME, 7, 0) {
        Ok(packets) => packets,
        Err(error) => {
            report.check("frames pack", false, &error.to_string());
            return;
        }
    };
    let blob = packets[0].encode();
    report.check(
        "packed packet decodes",
        Packet::decode(&blob).is_ok_and(|packet| packet.frames() == Ok(frames.clone())),
        "round-trip failed",
    );

    let mut trailing = blob.clone();
    trailing.push(0x00);
    report.check(
        "trailing bytes are rejected",
        matches!(
            Packet::decode(&trailing),
            Err(bstp::BstpError::TrailingBytes { .. })
        ),
        "accepted",
    );
    report.check(
        "truncated packet is rejected",
        Packet::decode(&blob[..blob.len() - 1]).is_err(),
        "accepted",
    );

    let mut dirty = blob.clone();
    let last = dirty.len() - 1;
    dirty[last] = 0xFF;
    report.check(
        "non-zero frame padding is rejected",
        Packet::decode(&dirty).is_ok_and(|packet| packet.frames().is_err()),
        "accepted",
    );

    let oversized = Packet::new(
        msg_type::RX_FRAME,
        1,
        0,
        vec![0u8; bstp::MAX_BATCH_PAYLOAD + 1],
    );
    report.check(
        "batch payload above the MTU cannot be sent",
        oversized.encode().len() > bstp::MTU_PAYLOAD,
        "MTU not enforced",
    );
}

// ---------- 2c) 端点作用域门控 ----------

/// 一个端点上所有会改设备状态的入口都必须被同一个门控挡住。
fn endpoint_writes_blocked(device: &Device, channel: u8) -> bool {
    let frame = Frame {
        can_id: 0x123,
        data: vec![1, 2, 3],
        chn: channel,
        ..Frame::default()
    };
    let config = CanFdConfig {
        channel,
        ..CanFdConfig::default()
    };
    !device.send_frame(&frame, false, Duration::ZERO)
        && device.add_cyc(frame, 1000, false, 0xFFFF, false).is_none()
        && device.set_canfd_config(&config, Duration::ZERO).is_none()
        && device.get_config(channel, Duration::ZERO).is_none()
        && device.calibrate_tdc(&config, Duration::ZERO).is_none()
        && !device.set_filter(0x123, channel, filter_action::ADD)
        && !device.clear_filters(channel)
        && !device.set_filters(&[], filter_target::HARDWARE, filter_action::CLEAR, channel)
        && !device.clear_software_filters(channel)
        && !device.upload_e2e(&[], channel)
        && !device.bus_on(channel)
        && !device.bus_off(channel)
        && !device.reset(channel)
}

fn endpoint_scope_gates(report: &mut Report) {
    report.section("endpoint scope gates");

    if let Some(device) = connect(report, 0, CapabilityMode::Device) {
        let reserved = [
            chn::CAN_CLASSIC_1,
            chn::ETH,
            chn::CAN_CLASSIC_2,
            chn::CAN_CLASSIC_3,
            99,
        ];
        let leak = reserved
            .iter()
            .find(|channel| !endpoint_writes_blocked(&device, **channel));
        report.check(
            "absent / reserved endpoints reject every write",
            leak.is_none(),
            &format!("endpoint {leak:?} accepted a write"),
        );
        report.check(
            "assembled endpoints still accept bus control",
            device.bus_off(chn::CANFD_2) && device.bus_on(chn::CANFD_2),
            "rejected",
        );
        report.check(
            "absent endpoints are not offered diagnostics",
            !device.request_stat(chn::ETH),
            "accepted",
        );
        report.check(
            "global radio control is not endpoint scoped",
            device.set_wifi_enabled(false),
            "rejected",
        );
    }

    if let Some(unknown) = connect(report, 0, CapabilityMode::Unknown) {
        let leak = [chn::CANFD_1, chn::CANFD_2]
            .iter()
            .find(|channel| !endpoint_writes_blocked(&unknown, **channel));
        report.check(
            "unknown profile rejects every write",
            leak.is_none(),
            &format!("endpoint {leak:?} accepted a write"),
        );
        report.check(
            "unknown profile still answers raw diagnostics on endpoint 0",
            unknown.request_stat(chn::CANFD_1) && !unknown.request_stat(chn::CANFD_2),
            "diagnostics gating changed",
        );
        report.check(
            "unknown profile still accepts global control",
            unknown.set_wifi_enabled(false),
            "rejected",
        );
    }

    if let Some(legacy) = connect(report, 0, CapabilityMode::Legacy) {
        let frame0 = Frame {
            can_id: 0x123,
            data: vec![1, 2, 3],
            chn: chn::CANFD_1,
            ..Frame::default()
        };
        let frame3 = Frame {
            can_id: 0x123,
            data: vec![1, 2, 3],
            chn: chn::CANFD_2,
            ..Frame::default()
        };
        report.check(
            "legacy profile only writes endpoint 0",
            legacy.send_frame(&frame0, true, Duration::from_secs(2))
                && !legacy.send_frame(&frame3, false, Duration::ZERO),
            "endpoint scope changed",
        );
    }
}

// ---------- 2b) 双端点设备状态 ----------

fn dual_endpoint_state(report: &mut Report) {
    report.section("dual-endpoint device state");
    let Some(device) = connect(report, 400, CapabilityMode::Device) else {
        return;
    };

    let stats = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = Arc::clone(&stats);
    device.add_stat_listener(move |stat| sink.lock().unwrap().push(stat.channel));
    device.request_stat(chn::CANFD_1);
    device.request_stat(chn::CANFD_2);
    let both = wait_until(
        || {
            let state = device.stats_by_channel();
            state.contains_key(&chn::CANFD_1) && state.contains_key(&chn::CANFD_2)
        },
        Duration::from_secs(3),
    );
    report.check(
        "each endpoint answers its own STAT",
        both,
        "no STAT for both",
    );
    report.check(
        "per-endpoint stats keep their own channel",
        device
            .stats_by_channel()
            .get(&chn::CANFD_2)
            .is_some_and(|stat| stat.channel == chn::CANFD_2),
        "channel mismatch",
    );
    report.check(
        "compatibility stat view stays on endpoint 0",
        device.stat().channel == chn::CANFD_1,
        &format!("got {}", device.stat().channel),
    );
    report.check(
        "stat listeners see both endpoints",
        wait_until(
            || {
                let seen = stats.lock().unwrap();
                seen.contains(&chn::CANFD_1) && seen.contains(&chn::CANFD_2)
            },
            Duration::from_secs(3),
        ),
        "listener missed an endpoint",
    );

    let frames = Arc::new(Mutex::new(Vec::<Frame>::new()));
    let sink = Arc::clone(&frames);
    device.add_frame_listener(move |batch| sink.lock().unwrap().extend_from_slice(batch));
    report.check(
        "frames stream in on both endpoints",
        wait_until(
            || {
                let seen = frames.lock().unwrap();
                seen.iter().any(|frame| frame.chn == chn::CANFD_1)
                    && seen.iter().any(|frame| frame.chn == chn::CANFD_2)
            },
            Duration::from_secs(3),
        ),
        "no frames",
    );
    report.check(
        "frames only come from assembled endpoints",
        frames
            .lock()
            .unwrap()
            .iter()
            .all(|frame| frame.chn == chn::CANFD_1 || frame.chn == chn::CANFD_2),
        "frame from an absent endpoint",
    );

    // 两次快照之间可能又收进新帧：全局计数先累加，因此只要求全局不落后于分端点之和。
    let per_channel = device.channel_counters();
    let global = device.counters();
    let channel_rx: u64 = per_channel
        .values()
        .map(|counters| counters.rx_frames)
        .sum();
    report.check(
        "host counters are split per endpoint",
        per_channel
            .get(&chn::CANFD_1)
            .is_some_and(|counters| counters.rx_frames > 0)
            && per_channel
                .get(&chn::CANFD_2)
                .is_some_and(|counters| counters.rx_frames > 0)
            && global.rx_frames >= channel_rx,
        &format!(
            "per-endpoint {:?}, global {}",
            per_channel
                .iter()
                .map(|(channel, counters)| (*channel, counters.rx_frames))
                .collect::<Vec<_>>(),
            global.rx_frames
        ),
    );

    let echo = Frame {
        can_id: 0x321,
        data: vec![0xAA; 8],
        chn: chn::CANFD_2,
        ..Frame::default()
    };
    report.check(
        "synchronous send on the second endpoint succeeds",
        device.send_frame(&echo, true, Duration::from_secs(2)),
        "send failed",
    );
    report.check(
        "TX echo is accounted on the sending endpoint only",
        wait_until(
            || {
                device
                    .channel_counters()
                    .get(&chn::CANFD_2)
                    .is_some_and(|counters| counters.tx_frames >= 1)
            },
            Duration::from_secs(3),
        ) && device
            .channel_counters()
            .get(&chn::CANFD_1)
            .is_some_and(|counters| counters.tx_frames == 0),
        "echo counted on the wrong endpoint",
    );

    let entry_a = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    // mock 按 index % 通道数轮流发帧：0x123 只落端点 0，0x1A0 只落端点 3。
    let entry_b = FilterEntry {
        can_id: 0x1A0,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    report.check(
        "per-endpoint software filters are accepted",
        device.set_filters(
            std::slice::from_ref(&entry_a),
            filter_target::SOFTWARE,
            filter_action::ADD,
            chn::CANFD_1,
        ) && device.set_filters(
            std::slice::from_ref(&entry_b),
            filter_target::SOFTWARE,
            filter_action::ADD,
            chn::CANFD_2,
        ),
        "rejected",
    );
    frames.lock().unwrap().clear();
    let both_filtered = wait_for(&frames, Duration::from_secs(3), |batch| {
        batch
            .iter()
            .any(|frame| !frame.tx && frame.chn == chn::CANFD_1 && frame.can_id == 0x123)
            && batch
                .iter()
                .any(|frame| !frame.tx && frame.chn == chn::CANFD_2 && frame.can_id == 0x1A0)
    });
    // 软件过滤只作用于接收帧，TX 回显一律放行。
    let leaked: Vec<(u8, u32)> = frames
        .lock()
        .unwrap()
        .iter()
        .filter(|frame| {
            !frame.tx
                && !((frame.chn == chn::CANFD_1 && frame.can_id == 0x123)
                    || (frame.chn == chn::CANFD_2 && frame.can_id == 0x1A0))
        })
        .map(|frame| (frame.chn, frame.can_id))
        .collect();
    report.check(
        "each endpoint applies its own software filter",
        both_filtered && leaked.is_empty(),
        &format!("leaked {leaked:?}"),
    );
    report.check(
        "wait_for_frame does not borrow frames from another endpoint",
        device
            .wait_for_frame(
                Some(0x123),
                None,
                Some(chn::CANFD_2),
                Duration::from_millis(300),
            )
            .is_none()
            && device
                .wait_for_frame(
                    Some(0x123),
                    None,
                    Some(chn::CANFD_1),
                    Duration::from_secs(3),
                )
                .is_some_and(|frame| frame.chn == chn::CANFD_1),
        "endpoint scoping lost",
    );
    report.check(
        "clearing one software table leaves the other",
        device.clear_software_filters(chn::CANFD_1)
            && wait_for(&frames, Duration::from_secs(3), |batch| {
                batch
                    .iter()
                    .any(|frame| !frame.tx && frame.chn == chn::CANFD_1 && frame.can_id != 0x123)
            })
            && frames
                .lock()
                .unwrap()
                .iter()
                .filter(|frame| !frame.tx && frame.chn == chn::CANFD_2)
                .all(|frame| frame.can_id == 0x1A0),
        "clear touched the wrong table",
    );

    let slot = device.add_cyc(
        Frame {
            can_id: 0x400,
            data: vec![1, 2, 3, 4],
            chn: chn::CANFD_1,
            ..Frame::default()
        },
        1_000_000,
        true,
        0xFFFF,
        false,
    );
    let Some(slot) = slot else {
        report.check("cyclic slot is accepted", false, "rejected");
        return;
    };
    report.check(
        "cyclic slot cannot be moved to another endpoint",
        !device.update_cyc(
            slot,
            Some(Frame {
                can_id: 0x400,
                data: vec![1, 2, 3, 4],
                chn: chn::CANFD_2,
                ..Frame::default()
            }),
            None,
        ) && device
            .cyc_slots()
            .iter()
            .all(|entry| entry.frame.chn == chn::CANFD_1),
        "slot changed endpoint",
    );
    report.check(
        "cyclic slot can be updated in place",
        device.update_cyc(slot, None, Some(2_000_000))
            && device
                .cyc_slots()
                .iter()
                .any(|entry| entry.slot_id == slot && entry.period_us == 2_000_000),
        "update rejected",
    );
    report.check(
        "endpoint scoped clear keeps the other endpoint's slots",
        device.clear_cyc(Some(chn::CANFD_1)) && device.cyc_slots().is_empty(),
        "slots survived",
    );
}

// ---------- 2b/8) mock 双端点隔离 ----------

fn dual_endpoint_isolation(report: &mut Report) {
    report.section("mock dual-endpoint isolation");
    let Some(device) = connect(report, 0, CapabilityMode::Device) else {
        return;
    };

    let config = CanFdConfig {
        channel: chn::CANFD_2,
        arb_kbps: 250,
        data_kbps: 1000,
        ..CanFdConfig::default()
    };
    report.check(
        "second endpoint accepts its own configuration",
        device.set_config(&config, Duration::from_secs(2)).is_some(),
        "no CFG_ACK",
    );
    let first = device.get_config(chn::CANFD_1, Duration::from_secs(2));
    let second = device.get_config(chn::CANFD_2, Duration::from_secs(2));
    report.check(
        "each endpoint reads back its own configuration",
        first.is_some_and(|info| {
            info.channel == chn::CANFD_1 && info.arb_kbps == CanFdConfig::default().arb_kbps
        }) && second.is_some_and(|info| info.channel == chn::CANFD_2 && info.arb_kbps == 250),
        "configuration leaked across endpoints",
    );

    let entry = FilterEntry {
        can_id: 0x123,
        mask: 0x7FF,
        ..FilterEntry::default()
    };
    report.check(
        "hardware filter table is accepted",
        device.set_filters(
            std::slice::from_ref(&entry),
            filter_target::HARDWARE,
            filter_action::ADD,
            chn::CANFD_2,
        ),
        "rejected",
    );
    report.check(
        "hardware filter count is reported per endpoint",
        device
            .get_config(chn::CANFD_2, Duration::from_secs(2))
            .is_some_and(|info| info.filter_count == 1)
            && device
                .get_config(chn::CANFD_1, Duration::from_secs(2))
                .is_some_and(|info| info.filter_count == 0),
        "filter table shared",
    );
    report.check(
        "clearing one hardware table leaves the other",
        device.clear_filters(chn::CANFD_1)
            && device
                .get_config(chn::CANFD_2, Duration::from_secs(2))
                .is_some_and(|info| info.filter_count == 1),
        "clear touched the wrong table",
    );
    report.check(
        "deleting a single id only touches its own table",
        device.set_filter(0x123, chn::CANFD_2, filter_action::DELETE)
            && device
                .get_config(chn::CANFD_2, Duration::from_secs(2))
                .is_some_and(|info| info.filter_count == 0),
        "delete failed",
    );

    let frame_a = Frame {
        can_id: 0x111,
        data: vec![1, 2, 3],
        chn: chn::CANFD_1,
        ..Frame::default()
    };
    let frame_b = Frame {
        can_id: 0x222,
        data: vec![4, 5, 6],
        chn: chn::CANFD_2,
        ..Frame::default()
    };
    report.check(
        "both endpoints accept a synchronous send",
        device.send_frame(&frame_a, true, Duration::from_secs(2))
            && device.send_frame(&frame_b, true, Duration::from_secs(2)),
        "send failed",
    );
    report.check(
        "TX echoes land on their own endpoint",
        wait_until(
            || {
                let counters = device.channel_counters();
                counters
                    .get(&chn::CANFD_1)
                    .is_some_and(|entry| entry.tx_frames == 1)
                    && counters
                        .get(&chn::CANFD_2)
                        .is_some_and(|entry| entry.tx_frames == 1)
            },
            Duration::from_secs(3),
        ),
        "echo counters differ",
    );

    let slot_a = device.add_cyc(frame_a.clone(), 10_000_000, false, 0xFFFF, false);
    let slot_b = device.add_cyc(frame_b.clone(), 10_000_000, false, 0xFFFF, false);
    report.check(
        "both endpoints accept a cyclic slot",
        slot_a.is_some() && slot_b.is_some(),
        "rejected",
    );

    report.check("reset is accepted", device.reset(chn::CANFD_2), "rejected");
    report.check(
        "reset is acknowledged",
        wait_until(
            || device.last_ctrl_ack() == Some((ctrl::RESET, 0)),
            Duration::from_secs(3),
        ),
        "no CTRL_ACK",
    );
    let counters = device.channel_counters();
    report.check(
        "reset clears only the requested endpoint",
        counters
            .get(&chn::CANFD_2)
            .is_some_and(|entry| entry.tx_frames == 0)
            && counters
                .get(&chn::CANFD_1)
                .is_some_and(|entry| entry.tx_frames == 1)
            && device.counters().tx_frames == 1,
        &format!("got {:?}", counters),
    );
    report.check(
        "reset keeps the other endpoint's cyclic slots",
        device.cyc_slots().len() == 1
            && device
                .cyc_slots()
                .iter()
                .all(|slot| slot.frame.chn == chn::CANFD_1),
        "slots were dropped",
    );
    report.check(
        "reset keeps zero-valued queue diagnostics",
        device
            .stats_by_channel()
            .get(&chn::CANFD_2)
            .is_some_and(|stat| stat.tx_echo_drop == Some(0) && stat.rx_overflow == Some(0)),
        "diagnostics lost",
    );
    report.check(
        "endpoint availability is unaffected by a reset",
        device.capabilities().available_channels() == vec![chn::CANFD_1, chn::CANFD_2],
        &format!("got {:?}", device.capabilities().available_channels()),
    );

    let listen = CanFdConfig {
        channel: chn::CANFD_1,
        ctrl_mode: ctrl_mode::LISTEN_ONLY,
        ..CanFdConfig::default()
    };
    device.set_config(&listen, Duration::from_secs(2));
    device.set_filters(
        &[FilterEntry {
            can_id: 0x111,
            mask: 0x7FF,
            ..FilterEntry::default()
        }],
        filter_target::SOFTWARE,
        filter_action::ADD,
        chn::CANFD_1,
    );
    if let Some(slot) = slot_a {
        device.pause_cyc(slot);
    }
    report.check(
        "baseline reset succeeds on both endpoints",
        device.reset_to_baseline(),
        "reset failed",
    );
    report.check(
        "baseline reset removes active and paused cyclic slots",
        device.cyc_slots().is_empty(),
        "cyclic slots remain",
    );
    report.check(
        "baseline reset restores Normal without changing timing",
        [chn::CANFD_1, chn::CANFD_2].into_iter().all(|channel| {
            device
                .get_config(channel, Duration::from_secs(2))
                .is_some_and(|info| info.ctrl_mode == ctrl_mode::NORMAL && info.filter_count == 0)
        }),
        "configuration was not restored",
    );
    report.check(
        "baseline reset preserves second endpoint timing",
        device
            .get_config(chn::CANFD_2, Duration::from_secs(2))
            .is_some_and(|info| info.arb_kbps == 250 && info.data_kbps == 1000),
        "timing changed",
    );
}

// ---------- 可编排的传输层：应答关联 / pending 隔离 / 序号预留 ----------

#[derive(Default)]
struct ScriptState {
    sent: Vec<Packet>,
    inbox: VecDeque<Packet>,
    auto_cfg: bool,
    auto_tx_ack: bool,
}

#[derive(Clone, Default)]
struct ScriptLink(Arc<Mutex<ScriptState>>);

impl ScriptLink {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(ScriptState {
            auto_cfg: true,
            auto_tx_ack: false,
            ..ScriptState::default()
        })))
    }

    fn sent_of(&self, kind: u8) -> Vec<Packet> {
        self.0
            .lock()
            .unwrap()
            .sent
            .iter()
            .filter(|packet| packet.msg_type == kind)
            .cloned()
            .collect()
    }

    fn push(&self, packet: Packet) {
        self.0.lock().unwrap().inbox.push_back(packet);
    }

    fn set_auto_cfg(&self, enabled: bool) {
        self.0.lock().unwrap().auto_cfg = enabled;
    }

    fn set_auto_tx_ack(&self, enabled: bool) {
        self.0.lock().unwrap().auto_tx_ack = enabled;
    }

    fn wait_sent(&self, kind: u8, count: usize, timeout: Duration) -> bool {
        wait_until(|| self.sent_of(kind).len() >= count, timeout)
    }
}

fn scripted_manifest() -> DeviceInfo {
    let mut endpoints = BTreeMap::new();
    for channel in [chn::CANFD_1, chn::CANFD_2] {
        endpoints.insert(
            channel,
            EndpointInfo {
                endpoint_id: channel,
                bus_type: endpoint_bus::CAN,
                present: true,
                mode_bits: endpoint_mode::CLASSIC | endpoint_mode::FD | endpoint_mode::BRS,
                max_arb_kbps: 1000,
                max_data_kbps: 8000,
                feature_bits: endpoint_feature::HW_FILTER | endpoint_feature::TIMESTAMP,
                label: bstp::channel_name(channel).to_string(),
            },
        );
    }
    DeviceInfo {
        tlv_version: 1,
        model: "BusSpy Script".to_string(),
        hw_version: "SCRIPT-HW-0.1.0".to_string(),
        hw_profile: "script dual CAN-FD".to_string(),
        serial: "SCRIPT0000001".to_string(),
        firmware: "0.0.0-script".to_string(),
        power_policy: "no-sleep".to_string(),
        endpoints,
    }
}

fn ack_blob(channel: u8, arb_kbps: u32) -> Vec<u8> {
    ConfigAck {
        arb_kbps,
        channel,
        ..ConfigAck::default()
    }
    .encode()
}

struct ScriptTransport {
    link: ScriptLink,
}

impl Transport for ScriptTransport {
    fn open(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn close(&mut self) {}

    fn send(&mut self, packet: &Packet) -> bool {
        let mut state = self.link.0.lock().unwrap();
        state.sent.push(packet.clone());
        match packet.msg_type {
            msg_type::HELLO => {
                // 故意不回 TX_ECHO：发送计数由主机本地累加，便于核对每端点记账。
                let mut payload = vec![
                    bstp::VERSION,
                    hello_flags::RX_SEQ | hello_flags::DEVICE_INFO,
                    0,
                    0,
                ];
                payload.extend_from_slice(b"0.0.0-script\0");
                state
                    .inbox
                    .push_back(Packet::new(msg_type::HELLO_ACK, packet.seq, 0, payload));
            }
            msg_type::GET_DEVICE_INFO => {
                if let Ok(blob) = scripted_manifest().encode() {
                    state
                        .inbox
                        .push_back(Packet::new(msg_type::DEVICE_INFO, packet.seq, 0, blob));
                }
            }
            msg_type::CFG_GET if state.auto_cfg => {
                let channel = packet.payload.first().copied().unwrap_or(chn::CANFD_1);
                let info = CfgInfo {
                    arb_kbps: if channel == chn::CANFD_2 { 250 } else { 500 },
                    channel,
                    ..CfgInfo::default()
                };
                state.inbox.push_back(Packet::new(
                    msg_type::CFG_INFO,
                    packet.seq,
                    0,
                    info.encode(),
                ));
            }
            msg_type::TX_FRAME
                if state.auto_tx_ack && packet.flags & bstp::HDR_FLAG_ACK_REQ != 0 =>
            {
                let count = packet
                    .frames()
                    .map(|frames| frames.len() as u8)
                    .unwrap_or(0);
                let ack = TxAck {
                    count_ok: count,
                    count_fail: 0,
                    first_error: 0xFFFF_FFFF,
                    status: 0,
                };
                state
                    .inbox
                    .push_back(Packet::new(msg_type::TX_ACK, packet.seq, 0, ack.encode()));
            }
            _ => {}
        }
        true
    }

    fn recv(&mut self, timeout: Duration) -> Vec<Packet> {
        let mut state = self.link.0.lock().unwrap();
        if state.inbox.is_empty() {
            drop(state);
            thread::sleep(timeout.min(Duration::from_millis(10)));
            state = self.link.0.lock().unwrap();
        }
        state.inbox.drain(..).collect()
    }

    fn description(&self) -> String {
        "scripted link".to_string()
    }

    fn bad_packets(&self) -> u64 {
        0
    }

    fn version_error(&self) -> Option<u8> {
        None
    }
}

fn scripted_device(report: &mut Report, link: &ScriptLink) -> Option<Device> {
    let mut device = Device::new(Box::new(ScriptTransport { link: link.clone() }));
    match device.connect() {
        Ok(()) => Some(device),
        Err(error) => {
            report.check("scripted handshake", false, &error);
            None
        }
    }
}

// ---------- 2d) 应答关联 ----------

fn reply_correlation(report: &mut Report) {
    report.section("interleaved reply correlation");
    let link = ScriptLink::new();
    let Some(device) = scripted_device(report, &link) else {
        return;
    };
    report.check("scripted handshake", true, "");
    report.check(
        "scripted manifest declares both endpoints",
        device.capabilities().available_channels() == vec![chn::CANFD_1, chn::CANFD_2],
        &format!("got {:?}", device.capabilities().available_channels()),
    );

    let acks = Arc::new(Mutex::new(Vec::<u8>::new()));
    let infos = Arc::new(Mutex::new(Vec::<u8>::new()));
    let ack_sink = Arc::clone(&acks);
    device.add_config_listener(move |ack| ack_sink.lock().unwrap().push(ack.channel));
    let info_sink = Arc::clone(&infos);
    device.add_cfg_info_listener(move |info| info_sink.lock().unwrap().push(info.channel));

    let config_a = CanFdConfig {
        channel: chn::CANFD_1,
        arb_kbps: 500,
        data_kbps: 2000,
        ..CanFdConfig::default()
    };
    let config_b = CanFdConfig {
        channel: chn::CANFD_2,
        arb_kbps: 250,
        data_kbps: 1000,
        ..CanFdConfig::default()
    };
    let held_a = device.start_calibrate_tdc(&config_a, Duration::from_secs(30));
    let held_b = device.start_calibrate_tdc(&config_b, Duration::from_secs(30));
    let (Some(held_a), Some(held_b)) = (held_a, held_b) else {
        report.check(
            "both calibration requests can be in flight",
            false,
            "rejected",
        );
        return;
    };
    if !link.wait_sent(msg_type::CFG_CALIBRATE, 2, Duration::from_secs(3)) {
        report.check(
            "both calibration requests can be in flight",
            false,
            "requests did not reach the wire",
        );
        return;
    }
    report.check("both calibration requests can be in flight", true, "");

    let requests = link.sent_of(msg_type::CFG_CALIBRATE);
    let seq_of = |channel: u8| {
        requests
            .iter()
            .find(|packet| packet.payload.first() == Some(&channel))
            .map(|packet| packet.seq)
    };
    let (Some(seq_a), Some(seq_b)) = (seq_of(chn::CANFD_1), seq_of(chn::CANFD_2)) else {
        report.check(
            "each endpoint gets its own sequence",
            false,
            "missing request",
        );
        return;
    };
    report.check(
        "each endpoint gets its own sequence",
        seq_a != seq_b,
        &format!("both used {seq_a}"),
    );

    link.push(Packet::new(
        msg_type::CFG_INFO,
        seq_a,
        0,
        CfgInfo {
            channel: chn::CANFD_2,
            ..CfgInfo::default()
        }
        .encode(),
    ));
    thread::sleep(Duration::from_millis(150));
    report.check(
        "a reply of the wrong kind is ignored",
        held_a.poll().is_none() && held_b.poll().is_none(),
        "a waiter was woken",
    );

    link.push(Packet::new(
        msg_type::CFG_ACK,
        seq_a.wrapping_add(0x4000),
        0,
        ack_blob(chn::CANFD_1, 500),
    ));
    thread::sleep(Duration::from_millis(150));
    report.check(
        "a reply with an unknown sequence is ignored",
        held_a.poll().is_none() && held_b.poll().is_none(),
        "a waiter was woken",
    );

    // 先回后发的那一条：应答里的通道字段是错的，必须以请求为准。
    link.push(Packet::new(
        msg_type::CFG_ACK,
        seq_b,
        0,
        ack_blob(chn::CANFD_1, 250),
    ));
    let got_b = poll_ack(&held_b, Duration::from_secs(3));
    report.check(
        "out-of-order reply wakes the requesting waiter",
        got_b.as_ref().is_some_and(|ack| ack.arb_kbps == 250) && held_a.poll().is_none(),
        &format!("got {got_b:?}"),
    );
    let cached_b = wait_until(
        || device.config_acks_by_channel().contains_key(&chn::CANFD_2),
        Duration::from_secs(2),
    )
    .then(|| device.config_acks_by_channel().get(&chn::CANFD_2).cloned())
    .flatten();
    report.check(
        "cached ack is normalised to the requesting endpoint",
        cached_b
            .as_ref()
            .is_some_and(|ack| ack.channel == chn::CANFD_2 && ack.arb_kbps == 250)
            && !device.config_acks_by_channel().contains_key(&chn::CANFD_1),
        &format!("got {cached_b:?}"),
    );

    link.push(Packet::new(
        msg_type::CFG_ACK,
        seq_a,
        0,
        ack_blob(chn::CANFD_2, 500),
    ));
    let got_a = poll_ack(&held_a, Duration::from_secs(3));
    report.check(
        "second reply is routed by sequence, not by payload",
        got_a.as_ref().is_some_and(|ack| ack.arb_kbps == 500),
        &format!("got {got_a:?}"),
    );

    let seen_acks = wait_until(|| acks.lock().unwrap().len() >= 2, Duration::from_secs(3))
        .then(|| acks.lock().unwrap().clone())
        .unwrap_or_default();
    report.check(
        "config listeners fire once per accepted reply",
        seen_acks == vec![chn::CANFD_2, chn::CANFD_1],
        &format!("got {seen_acks:?}"),
    );

    drop(held_a);
    drop(held_b);
    link.push(Packet::new(
        msg_type::CFG_ACK,
        seq_a,
        0,
        ack_blob(chn::CANFD_1, 999),
    ));
    link.push(Packet::new(
        msg_type::CFG_ACK,
        seq_b,
        0,
        ack_blob(chn::CANFD_2, 999),
    ));
    thread::sleep(Duration::from_millis(200));
    let after_dupes = acks.lock().unwrap().clone();
    report.check(
        "duplicated replies are dropped once the waiter is gone",
        after_dupes.len() == 2,
        &format!("got {after_dupes:?}"),
    );

    let info_count_before = infos.lock().unwrap().len();
    report.check(
        "configuration request reads back through the link",
        device
            .get_config(chn::CANFD_2, Duration::from_secs(2))
            .is_some_and(|info| info.channel == chn::CANFD_2 && info.arb_kbps == 250),
        "no CFG_INFO",
    );
    let info_count = wait_until(
        || infos.lock().unwrap().len() > info_count_before,
        Duration::from_secs(2),
    )
    .then(|| infos.lock().unwrap().len())
    .unwrap_or(info_count_before);
    report.check(
        "configuration reads notify listeners",
        info_count > info_count_before,
        "listener was not called",
    );

    link.set_auto_cfg(false);
    let timed_out = device.get_config(chn::CANFD_2, Duration::ZERO);
    report.check(
        "expired configuration request reports failure",
        timed_out.is_none(),
        "unexpected reply",
    );
    let stale_seq = link
        .sent_of(msg_type::CFG_GET)
        .last()
        .map(|packet| packet.seq)
        .unwrap_or_default();
    link.push(Packet::new(
        msg_type::CFG_INFO,
        stale_seq,
        0,
        CfgInfo {
            arb_kbps: 999,
            channel: chn::CANFD_2,
            ..CfgInfo::default()
        }
        .encode(),
    ));
    thread::sleep(Duration::from_millis(200));
    report.check(
        "late reply cannot overwrite cached configuration",
        device
            .configs_by_channel()
            .get(&chn::CANFD_2)
            .is_some_and(|info| info.arb_kbps == 250)
            && infos.lock().unwrap().len() == info_count,
        "stale reply was applied",
    );
}

// ---------- 3) 重连 / pending 隔离 ----------

fn pending_isolation(report: &mut Report) {
    report.section("disconnect / pending isolation");
    let link = ScriptLink::new();
    let Some(mut device) = scripted_device(report, &link) else {
        return;
    };
    let config = CanFdConfig {
        channel: chn::CANFD_2,
        ..CanFdConfig::default()
    };
    let Some(held) = device.start_calibrate_tdc(&config, Duration::from_secs(30)) else {
        report.check("calibration request is in flight", false, "rejected");
        return;
    };
    report.check(
        "disconnect wakes the pending waiter",
        {
            device.disconnect();
            matches!(held.poll(), Some(None))
        },
        "waiter still waiting",
    );
    report.check(
        "device reports the link as closed",
        !device.is_connected(),
        "still connected",
    );
    report.check(
        "late reply cannot update device state",
        device.config_acks_by_channel().is_empty(),
        "state was updated",
    );
    report.check(
        "a consumed custom transport cannot be reconnected",
        device.connect().is_err(),
        "reconnect succeeded",
    );
}

// ---------- 3) TX 序号预留 ----------

fn tx_sequence_reservations(report: &mut Report) {
    report.section("TX batch sequence reservations");
    let link = ScriptLink::new();
    let Some(device) = scripted_device(report, &link) else {
        return;
    };

    let config = CanFdConfig {
        channel: chn::CANFD_2,
        ..CanFdConfig::default()
    };
    let Some(held) = device.start_calibrate_tdc(&config, Duration::from_secs(30)) else {
        report.check("hold a sequence open", false, "rejected");
        return;
    };
    if !link.wait_sent(msg_type::CFG_CALIBRATE, 1, Duration::from_secs(3)) {
        report.check("hold a sequence open", false, "request not sent");
        return;
    }
    report.check("hold a sequence open", true, "");
    let held_seq = link.sent_of(msg_type::CFG_CALIBRATE)[0].seq;

    link.set_auto_tx_ack(true);
    let frames: Vec<Frame> = (0..200u32)
        .map(|index| Frame {
            can_id: 0x200 + (index % 16),
            data: vec![0x5A; 8],
            chn: chn::CANFD_2,
            ..Frame::default()
        })
        .collect();
    report.check(
        "multi-packet synchronous send completes",
        device.send_frames(&frames, true, Duration::from_secs(5)),
        "send failed",
    );

    let seqs: Vec<u16> = link
        .sent_of(msg_type::TX_FRAME)
        .iter()
        .map(|packet| packet.seq)
        .collect();
    let unique: HashSet<u16> = seqs.iter().copied().collect();
    report.check(
        "every batch reserves its own sequence",
        seqs.len() > 1 && unique.len() == seqs.len(),
        &format!("got {seqs:?}"),
    );
    report.check(
        "batches skip the sequence held by the config request",
        !seqs.contains(&held_seq),
        &format!("held {held_seq}, batches {seqs:?}"),
    );
    report.check(
        "TX replies cannot satisfy a config request",
        held.poll().is_none(),
        "config waiter was woken",
    );
    report.check(
        "host TX accounting is per endpoint",
        device.counters().tx_frames == 200
            && device
                .channel_counters()
                .get(&chn::CANFD_2)
                .is_some_and(|counters| counters.tx_frames == 200),
        &format!("got {:?}", device.counters()),
    );
    drop(held);
}

// ---------- 4) E2E 保护 ----------

fn e2e_protection(report: &mut Report) {
    report.section("E2E protection");

    let crc = E2ESignal::new("DemoChks", 7, 8, "Motorola");
    let counter = E2ESignal::new("DemoCntr", 15, 4, "Motorola");
    let payload = E2ESignal::new("DemoValue", 23, 8, "Motorola");
    let mut group = E2EGroup::new("DemoGroup", "G", 0x1234);
    group.signals = vec![crc.clone(), counter.clone(), payload];
    group.crc_signal = Some(crc);
    group.counter_signal = Some(counter);
    let mut config = E2EConfig::new("FrameOut", vec![group]);
    let protected = config.apply(&[0u8; 8]);
    report.check(
        "legacy profile starts its counter at 1",
        config.counters[0] == 1,
        &format!("got {}", config.counters[0]),
    );
    report.check(
        "legacy profile writes a checksum",
        protected != [0u8; 8],
        &format!("got {protected:?}"),
    );
    report.check(
        "legacy self-check accepts the protected frame",
        config.check(&protected).iter().all(|(_, ok, _)| *ok),
        "self-check failed",
    );
    let mut broken = protected.clone();
    broken[0] ^= 0x01;
    report.check(
        "corrupted checksum is rejected",
        !config.check(&broken).iter().all(|(_, ok, _)| *ok),
        "corruption went unnoticed",
    );

    let protect = |profile: &str, counter: u64| -> (Vec<u8>, E2EGroup) {
        let mut group = E2EGroup::new("REF", profile, 0x0123);
        group.set_data_id_mode(3);
        let mut data = [0u8; 8];
        group.apply(&mut data, counter);
        (data.to_vec(), group)
    };
    for profile in ["1", "11"] {
        let (first, group) = protect(profile, 0);
        let (second, _) = protect(profile, 1);
        report.check(
            &format!("profile {profile} nibble vector #1"),
            hex(&first) == "2a10000000000000",
            &format!("got {}", hex(&first)),
        );
        report.check(
            &format!("profile {profile} nibble vector #2"),
            hex(&second) == "7711000000000000",
            &format!("got {}", hex(&second)),
        );
        report.check(
            &format!("profile {profile} self-check accepts"),
            group.check(&first, None) == (true, Some(0)),
            "self-check failed",
        );
    }

    let mut group = E2EGroup::new("REF", "11", 0x0123);
    group.set_data_id_mode(3);
    let mut config = E2EConfig::new("FrameOut", vec![group]);
    let protected = config.apply(&[0u8; 8]);
    let results = config.check_continuity(&protected);
    report.check(
        "standard profile reports CRC and continuity",
        results.len() == 1 && results[0].1 && results[0].3,
        &format!("got {results:?}"),
    );
}

// ---------- 7) 多通道数据库隔离 ----------

fn channel_databases(report: &mut Report, dir: &Path) {
    report.section("multi-channel database isolation");

    let path_a = dir.join("endpoint_a.dbc");
    let path_b = dir.join("endpoint_b.dbc");
    let path_variant = dir.join("endpoint_b_variant.dbc");
    std::fs::write(&path_a, DBC_ENDPOINT_A).expect("写样本");
    std::fs::write(&path_b, DBC_ENDPOINT_B).expect("写样本");
    std::fs::write(&path_variant, DBC_ENDPOINT_B_VARIANT).expect("写样本");

    let mut manager = DatabaseManager::new();
    manager.add(path_a.to_string_lossy().to_string(), 0, |_| {}, None, None);
    manager.add(path_b.to_string_lossy().to_string(), 1, |_| {}, None, None);
    manager.add(
        path_variant.to_string_lossy().to_string(),
        1,
        |_| {},
        None,
        None,
    );
    report.check(
        "all three databases load",
        manager.len() == 3 && manager.message_count() == 5,
        &format!("got {} / {}", manager.len(), manager.message_count()),
    );
    report.check(
        "same id resolves per endpoint",
        manager
            .lookup(291, false, Some(0))
            .is_some_and(|info| info.name == "FrameOut")
            && manager
                .lookup(291, false, Some(1))
                .is_some_and(|info| info.name == "FrameOut2")
            && manager.lookup(291, false, Some(9)).is_none(),
        "channel isolation broken",
    );

    let path_b_text = path_b.to_string_lossy().to_string();
    let owned =
        manager.messages_for_identity("Duplicate", 546, false, Some(1), None, Some(&path_b_text));
    let ambiguous = manager.messages_for_identity("Duplicate", 546, false, Some(1), None, None);
    report.check(
        "database path disambiguates duplicate identities",
        owned.len() == 1 && ambiguous.len() == 2,
        &format!("got {} / {}", owned.len(), ambiguous.len()),
    );

    let variant_text = path_variant.to_string_lossy().to_string();
    let variant =
        manager.messages_for_identity("Duplicate", 546, false, Some(1), None, Some(&variant_text));
    let data = [0x05u8];
    report.check(
        "decoding goes through the owning database",
        owned.len() == 1
            && variant.len() == 1
            && manager
                .decode_message(owned[0], &data)
                .is_some_and(|values| values.get("SigOwner") == Some(10.0))
            && manager
                .decode_message(variant[0], &data)
                .is_some_and(|values| values.get("SigOwner") == Some(20.0)),
        "definition borrowed from another database",
    );
    report.check(
        "encoding goes through the owning database",
        owned.len() == 1
            && manager
                .encode_message(owned[0], &HashMap::from([("SigOwner".to_string(), 10.0)]))
                .is_some_and(|encoded| encoded.len() == 8 && encoded[0] == 0x05),
        "definition borrowed from another database",
    );
}

// ---------- 7) trace 聚合归属 ----------

fn trace_ownership(report: &mut Report) {
    report.section("trace buffer / aggregate ownership");

    let frames = vec![
        Frame {
            can_id: 0x100,
            data: vec![1],
            ts_us: 1,
            chn: chn::CANFD_1,
            ..Frame::default()
        },
        Frame {
            can_id: 0x100,
            data: vec![2],
            ts_us: 2,
            chn: chn::CANFD_1,
            tx: true,
            ..Frame::default()
        },
        Frame {
            can_id: 0x100,
            data: vec![3],
            ts_us: 3,
            chn: chn::CANFD_2,
            ..Frame::default()
        },
        Frame {
            can_id: 0x101,
            data: vec![4],
            ts_us: 4,
            chn: chn::CANFD_1,
            ..Frame::default()
        },
    ];
    let buffer = TraceBuffer::new(2);
    buffer.extend(&frames);

    let aggregates: HashMap<(u8, u32), Aggregate> = buffer
        .aggregates()
        .into_iter()
        .map(|aggregate| ((aggregate.chn, aggregate.can_id), aggregate))
        .collect();
    report.check(
        "aggregates are keyed by endpoint and id",
        aggregates.len() == 3
            && aggregates.contains_key(&(chn::CANFD_1, 0x100))
            && aggregates.contains_key(&(chn::CANFD_2, 0x100))
            && aggregates.contains_key(&(chn::CANFD_1, 0x101)),
        &format!("got {} aggregates", aggregates.len()),
    );
    report.check(
        "same id on another endpoint keeps its own aggregate",
        aggregates
            .get(&(chn::CANFD_2, 0x100))
            .is_some_and(|aggregate| aggregate.count == 1 && aggregate.rx_count == 1),
        "aggregate merged across endpoints",
    );
    report.check(
        "mixed direction keeps both counters",
        aggregates
            .get(&(chn::CANFD_1, 0x100))
            .is_some_and(|aggregate| {
                aggregate.rx_count == 1
                    && aggregate.tx_count == 1
                    && aggregate.direction() == "Tx/Rx"
            }),
        "direction collapsed",
    );

    report.check(
        "pending queue is capped by the ring capacity",
        buffer.pending_count() == 2,
        &format!("got {}", buffer.pending_count()),
    );
    let drained = buffer.drain_pending(10);
    report.check(
        "drain returns the newest frames in order",
        drained.len() == 2 && drained[0].ts_us == 3 && drained[1].ts_us == 4,
        &format!("got {} frames", drained.len()),
    );
    report.check(
        "overflow is accounted separately",
        buffer.pending_dropped() == 2 && buffer.dropped() == 2 && buffer.len() == 2,
        &format!(
            "pending {} dropped {} len {}",
            buffer.pending_dropped(),
            buffer.dropped(),
            buffer.len()
        ),
    );
}

// ---------- 5) ARXML 通道 / ECU 解析 ----------

fn arxml_network(report: &mut Report) {
    report.section("ARXML channel / ECU parsing");

    let parsed = match arxml::parse(Cursor::new(ARXML_NETWORK.as_bytes())) {
        Ok(parsed) => parsed,
        Err(error) => {
            report.check("ARXML parses", false, &error);
            return;
        }
    };
    let network = &parsed.network;
    report.check(
        "channel and ECU are parsed",
        network.ecu == "EcuA" && network.channels == vec!["ChanA".to_string()],
        &format!("got {} / {:?}", network.ecu, network.channels),
    );
    report.check(
        "both frames are routed to the channel",
        network.frames.len() == 2 && network.frames.iter().all(|frame| frame.channel == "ChanA"),
        &format!("got {} frames", network.frames.len()),
    );
    let outgoing = network.frames.iter().find(|frame| frame.name == "FrameOut");
    report.check(
        "out-port frame is authored by this ECU",
        outgoing.is_some_and(|frame| {
            frame.direction == "tx"
                && frame.sender == "EcuA"
                && frame.receivers.is_empty()
                && frame.frame_id == 291
                && !frame.is_extended
                && frame.is_fd
                && frame.length == 8
        }),
        "out-port routing wrong",
    );
    let incoming = network.frames.iter().find(|frame| frame.name == "FrameIn");
    report.check(
        "in-port frame is received from the peer",
        incoming.is_some_and(|frame| {
            frame.direction == "rx"
                && frame.sender == "FRAMEIN"
                && frame.receivers == vec!["EcuA".to_string()]
                && frame.frame_id == 1024
                && frame.is_extended
                && !frame.is_fd
        }),
        "in-port routing wrong",
    );

    // 同一个触发器既有对端的 out-port 又有本 ECU 的 in-port：发送方以端口为准。
    let peer = ARXML_NETWORK.replace(
        "<FRAME-PORT-REF DEST=\"FRAME-PORT\">/EcuInstances/EcuA/ChanA/FramePort_Out</FRAME-PORT-REF>",
        "<FRAME-PORT-REF DEST=\"FRAME-PORT\">/EcuInstances/EcuB/ChanA/FramePort_Out</FRAME-PORT-REF>\n                            <FRAME-PORT-REF DEST=\"FRAME-PORT\">/EcuInstances/EcuA/ChanA/FramePort_In</FRAME-PORT-REF>",
    );
    let peer_network = match arxml::parse(Cursor::new(peer.as_bytes())) {
        Ok(parsed) => parsed.network,
        Err(error) => {
            report.check("peer ARXML parses", false, &error);
            return;
        }
    };
    let peer_frame = peer_network
        .frames
        .iter()
        .find(|frame| frame.name == "FrameOut");
    report.check(
        "peer out-port overrides the frame-name guess",
        peer_frame.is_some_and(|frame| {
            frame.sender == "EcuB"
                && frame.direction == "rx"
                && frame.receivers == vec!["EcuA".to_string()]
        }),
        "sender guess won over the port",
    );
    report.check(
        "peer ECU shows up in the node list",
        peer_network.nodes.contains(&"EcuB".to_string()),
        &format!("got {:?}", peer_network.nodes),
    );
}

// ---------- 5) DBC 对齐 ----------

fn dbc_alignment(report: &mut Report, dir: &Path) {
    report.section("DBC alignment over ARXML");

    let dbc_dir = dir.join("dbc");
    std::fs::create_dir_all(&dbc_dir).expect("建 DBC 目录");
    std::fs::write(dbc_dir.join("SDB_Superset_ChanA_1.dbc"), DBC_BUS_CHANA).expect("写样本");
    std::fs::write(dbc_dir.join("SDB_Superset_ChanB_1.dbc"), DBC_BUS_CHANB).expect("写样本");
    std::fs::write(dbc_dir.join("ChanA_ignored.ini"), "ignored").expect("写样本");

    let found = dbc_align::find_bus_dbc(&dbc_dir, "ChanA");
    report.check(
        "bus DBC is picked by the bus token",
        found
            .as_deref()
            .is_some_and(|path| path.ends_with("SDB_Superset_ChanA_1.dbc")),
        &format!("got {found:?}"),
    );
    report.check(
        "unknown bus has no DBC",
        dbc_align::find_bus_dbc(&dbc_dir, "ChanZ").is_none(),
        "unexpected match",
    );

    let mut network = match arxml::parse(Cursor::new(ARXML_NETWORK.as_bytes())) {
        Ok(parsed) => parsed.network,
        Err(error) => {
            report.check("ARXML parses", false, &error);
            return;
        }
    };
    let aligned = dbc_align::align_network(&mut network, &dbc_dir, &["ChanB".to_string()], |_| {});
    report.check(
        "both buses are aligned",
        aligned.buses.contains_key("ChanA") && aligned.buses.contains_key("ChanB"),
        &format!("got {:?}", aligned.buses.keys().collect::<Vec<_>>()),
    );
    let out = network.frames.iter().find(|frame| frame.name == "FrameOut");
    report.check(
        "DBC sender overrides the ARXML port guess",
        out.is_some_and(|frame| frame.sender == "EcuB" && frame.direction == "rx"),
        "ARXML guess won",
    );
    report.check(
        "DBC receivers merge with the ARXML ports",
        out.is_some_and(|frame| frame.receivers == vec!["EcuA".to_string()]),
        "receivers not merged",
    );
    report.check(
        "cycle time comes from the DBC attribute",
        out.is_some_and(|frame| frame.cycle_ms == Some(20.0)),
        "cycle time missing",
    );
    report.check(
        "DBC-only frames are appended to their bus",
        network
            .frames
            .iter()
            .any(|frame| frame.name == "DbcOnly" && frame.channel == "ChanA"),
        "missing DBC-only frame",
    );
    report.check(
        "vector frames are skipped",
        !network
            .frames
            .iter()
            .any(|frame| frame.name.contains("VectFr")),
        "vector frame leaked in",
    );
    report.check(
        "extra bus becomes a channel with its own frames",
        network.channels.contains(&"ChanB".to_string())
            && network
                .frames
                .iter()
                .any(|frame| frame.name == "FrameBusB" && frame.channel == "ChanB"),
        "extra bus missing",
    );
    report.check(
        "aligned node list contains every sender and receiver",
        network.nodes.contains(&"EcuA".to_string())
            && network.nodes.contains(&"EcuB".to_string())
            && network.nodes.contains(&"EcuC".to_string()),
        &format!("got {:?}", network.nodes),
    );
}

// ---------- 6) 工程错误输入 / v1 → v2 ----------

fn project_errors(report: &mut Report, dir: &Path) {
    report.section("project file errors / v1 migration");

    let broken = dir.join("broken.bsp");
    std::fs::write(&broken, "{ not json").expect("写样本");
    report.check(
        "non-JSON project is rejected",
        Project::load(&broken).is_err(),
        "accepted",
    );

    let list = dir.join("list.bsp");
    std::fs::write(&list, "[1, 2, 3]").expect("写样本");
    report.check(
        "non-object project is rejected",
        Project::load(&list).is_err(),
        "accepted",
    );

    let legacy = dir.join("legacy.bsp");
    std::fs::write(&legacy, r#"{"version": 1, "name": "LegacyProject"}"#).expect("写样本");
    let mut upgraded = match Project::load(&legacy) {
        Ok(project) => {
            report.check(
                "v1 project opens with empty sections",
                project.name == "LegacyProject"
                    && project.hardware.is_empty()
                    && project.databases.is_empty(),
                &project.name,
            );
            project
        }
        Err(error) => {
            report.check("v1 project opens", false, &error);
            return;
        }
    };

    upgraded
        .hardware
        .insert("profile".to_string(), json!("HW-0.2.0"));
    upgraded
        .hardware
        .insert("endpoints".to_string(), json!([chn::CANFD_1]));
    let target = dir.join("upgraded");
    match upgraded.save(Some(&target), None) {
        Ok(()) => {
            let file = upgraded.path.clone().unwrap_or_default();
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let value: serde_json::Value =
                serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            report.check(
                "saving writes the current project version",
                value.get("version").and_then(serde_json::Value::as_u64) == Some(PROJECT_VERSION),
                &format!("got {:?}", value.get("version")),
            );
            match Project::load(&target) {
                Ok(back) => report.check(
                    "hardware section survives the round-trip",
                    back.hardware
                        .get("profile")
                        .and_then(serde_json::Value::as_str)
                        == Some("HW-0.2.0")
                        && back
                            .hardware
                            .get("endpoints")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|items| items.len() == 1),
                    &format!("got {:?}", back.hardware),
                ),
                Err(error) => report.check("upgraded project loads", false, &error),
            }
        }
        Err(error) => report.check("upgraded project saves", false, &error),
    }

    let future = dir.join("future.bsp");
    std::fs::write(
        &future,
        format!(
            r#"{{"version": {}, "name": "FutureProject"}}"#,
            PROJECT_VERSION + 1
        ),
    )
    .expect("写样本");
    report.check(
        "newer project version still opens",
        Project::load(&future).is_ok_and(|project| project.name == "FutureProject"),
        "rejected",
    );
}
