//! 与 Python 实现逐字节对拍：向量由 `core/bstp.py` 导出。
//! 协议是上位机与固件的契约，任何偏差都会在真实总线上变成静默错帧。

use busspy_core::bstp::*;
use serde_json::Value;

fn load() -> Value {
    let text = include_str!("bstp_vectors.json");
    serde_json::from_str(text).expect("向量文件解析失败")
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).expect("非法十六进制"))
        .collect()
}

fn tohex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn frame_from(spec: &Value) -> Frame {
    Frame {
        can_id: spec["can_id"].as_u64().unwrap() as u32,
        data: unhex(spec["data"].as_str().unwrap()),
        chn: spec["chn"].as_u64().unwrap() as u8,
        ts_us: spec["ts_us"].as_u64().unwrap(),
        fd: spec["fd"].as_bool().unwrap(),
        brs: spec["brs"].as_bool().unwrap(),
        esi: spec["esi"].as_bool().unwrap(),
        tx: spec["tx"].as_bool().unwrap(),
        ide: spec["ide"].as_bool().unwrap(),
        rtr: spec["rtr"].as_bool().unwrap(),
        err: spec["err"].as_bool().unwrap(),
    }
}

#[test]
fn frames_encode_identically() {
    let vectors = load();
    for case in vectors["frames"].as_array().unwrap() {
        let frame = frame_from(&case["spec"]);
        let expected = case["encoded"].as_str().unwrap();
        assert_eq!(tohex(&frame.encode().unwrap()), expected);
        let blob = unhex(expected);
        let (decoded, offset) = Frame::decode(&blob, 0).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(offset, blob.len());
    }
}

#[test]
fn packed_packets_encode_identically() {
    let vectors = load();
    let frames: Vec<Frame> = vectors["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| frame_from(&case["spec"]))
        .collect();
    let expected = vectors["packets"].as_array().unwrap();
    let packets = pack_frames(&frames, msg_type::TX_FRAME, 7, 0).unwrap();
    assert_eq!(packets.len(), expected.len());
    for (packet, case) in packets.iter().zip(expected) {
        assert_eq!(tohex(&packet.encode()), case["encoded"].as_str().unwrap());
        assert_eq!(packet.seq, case["seq"].as_u64().unwrap() as u16);
        let decoded = Packet::decode(&packet.encode()).unwrap();
        assert_eq!(decoded.frames().unwrap(), frames);
    }
}

#[test]
fn stat_encodes_identically() {
    let vectors = load();
    let stat = Stat {
        uptime_us: 42,
        rx_frames: 10,
        tx_frames: 3,
        rx_drop: 1,
        tx_fail: 2,
        cyc_slots_active: 4,
        cyc_miss: 1,
        jitter_p99_us: 470,
        bus_load_permille: 123,
        err_state: 0,
        tec: 1,
        rec: 2,
        link_up: true,
        wifi_up: false,
        peak_load_permille: 200,
        rx_standard: 5,
        rx_extended: 6,
        rx_remote: 7,
        rx_fd: 8,
        rx_classic: 9,
        tx_echo: 10,
        rx_pending: true,
        txq_free: 8,
        wifi_power_dbm: 17,
        channel: 3,
        clock_valid: true,
        tx_echo_drop: Some(1),
        rx_queue_drop: Some(2),
        rx_queue_depth: Some(3),
        tx_echo_queue_depth: Some(4),
        rx_overflow: Some(5),
    };
    let expected = vectors["stat"]["full"].as_str().unwrap();
    assert_eq!(tohex(&stat.encode()), expected);

    let decoded = Stat::decode(&unhex(expected)).unwrap();
    assert_eq!(decoded, stat);

    let base = unhex(vectors["stat"]["base_only"].as_str().unwrap());
    let decoded = Stat::decode(&base).unwrap();
    assert_eq!(decoded.uptime_us, 42);
    assert_eq!(decoded.rx_frames, 10);
    assert_eq!(decoded.link_up, true);
    assert_eq!(decoded.peak_load_permille, 0);
    assert_eq!(decoded.tx_echo_drop, None);
}

#[test]
fn cfg_info_encodes_identically() {
    let vectors = load();
    let fields = &vectors["cfg_info"]["fields"];
    let info = CfgInfo {
        capabilities: fields["capabilities"].as_u64().unwrap() as u32,
        ctrl_type: fields["ctrl_type"].as_u64().unwrap() as u8,
        ctrl_mode: fields["ctrl_mode"].as_u64().unwrap() as u8,
        timing_mode: fields["timing_mode"].as_u64().unwrap() as u8,
        sample_point: fields["sample_point"].as_u64().unwrap() as u8,
        tdc_mode: fields["tdc_mode"].as_u64().unwrap() as u8,
        tdc_offset: fields["tdc_offset"].as_i64().unwrap() as i8,
        filter_count: fields["filter_count"].as_u64().unwrap() as u8,
        opt_flags: fields["opt_flags"].as_u64().unwrap() as u8,
        arb_kbps: fields["arb_kbps"].as_u64().unwrap() as u32,
        data_kbps: fields["data_kbps"].as_u64().unwrap() as u32,
        arb_nbcfg: fields["arb_nbcfg"].as_u64().unwrap() as u32,
        data_nbcfg: fields["data_nbcfg"].as_u64().unwrap() as u32,
        reserved: 0,
        channel: fields["channel"].as_u64().unwrap() as u8,
    };
    let expected = vectors["cfg_info"]["encoded"].as_str().unwrap();
    assert_eq!(tohex(&info.encode()), expected);
    let decoded = CfgInfo::decode(&unhex(expected)).unwrap();
    assert_eq!(decoded.capabilities, info.capabilities);
    assert_eq!(decoded.tdc_offset, info.tdc_offset);
    assert_eq!(decoded.arb_nbcfg, info.arb_nbcfg);
    assert_eq!(decoded.channel, info.channel);
}

#[test]
fn canfd_config_encodes_identically() {
    let vectors = load();
    let cfg = CanFdConfig {
        channel: 1,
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
    assert_eq!(
        tohex(&cfg.encode()),
        vectors["canfd_config"]["encoded"].as_str().unwrap()
    );
}

#[test]
fn device_info_encodes_identically() {
    let vectors = load();
    let mut info = DeviceInfo {
        tlv_version: 1,
        model: "ESP32-BusSpyTool".into(),
        hw_version: "1.2".into(),
        hw_profile: "dual-canfd".into(),
        serial: "SN123456".into(),
        firmware: "0.6.0".into(),
        power_policy: "always-on".into(),
        endpoints: Default::default(),
    };
    info.endpoints.insert(
        0,
        EndpointInfo {
            endpoint_id: 0,
            bus_type: endpoint_bus::CAN,
            present: true,
            mode_bits: endpoint_mode::FD | endpoint_mode::ISO,
            max_arb_kbps: 1000,
            max_data_kbps: 5000,
            feature_bits: endpoint_feature::TIMESTAMP,
            label: "CAN-FD 1".into(),
        },
    );
    info.endpoints.insert(
        3,
        EndpointInfo {
            endpoint_id: 3,
            bus_type: endpoint_bus::CAN,
            present: false,
            mode_bits: 0,
            max_arb_kbps: 0,
            max_data_kbps: 0,
            feature_bits: 0,
            label: String::new(),
        },
    );
    let expected = vectors["device_info"]["encoded"].as_str().unwrap();
    assert_eq!(tohex(&info.encode().unwrap()), expected);
    assert_eq!(DeviceInfo::decode(&unhex(expected)).unwrap(), info);
}

#[test]
fn e2e_entry_encodes_identically() {
    let vectors = load();
    let entry = E2EEntry {
        profile: 11,
        counter_mod: 15,
        byte_offset: 2,
        data_length_bytes: 8,
        data_id: 0x1234,
        counter_offset_bits: 8,
        crc_offset_bits: 0,
        data_id_mode: 1,
        counter_bits: 4,
        counter_init: 7,
    };
    assert_eq!(
        tohex(&entry.encode()),
        vectors["e2e"]["encoded"].as_str().unwrap()
    );
}

#[test]
fn filter_and_ctrl_packets_match() {
    let vectors = load();
    let entries = vec![
        FilterEntry {
            can_id: 0x132,
            mask: 0x7FF,
            extended: false,
            rtr: false,
            fd: true,
        },
        FilterEntry {
            can_id: 0,
            mask: 0,
            extended: true,
            rtr: true,
            fd: false,
        },
    ];
    let packet = filters_packet(&entries, filter_action::ADD, filter_target::HARDWARE, 3, 1);
    assert_eq!(
        tohex(&packet.payload),
        vectors["filters"]["payload"].as_str().unwrap()
    );
    assert_eq!(packet.seq, 3);

    let bus_on = ctrl_packet(ctrl::BUS_ON, 0, 5, chn::CANFD_2);
    assert_eq!(
        tohex(&bus_on.payload),
        vectors["ctrl"]["bus_on"].as_str().unwrap()
    );
    let wifi_on = ctrl_packet(ctrl::WIFI_ON, 0, 5, chn::CANFD_2);
    assert_eq!(
        tohex(&wifi_on.payload),
        vectors["ctrl"]["wifi_on"].as_str().unwrap()
    );
}

#[test]
fn tx_ack_decodes_identically() {
    let vectors = load();
    let payload = unhex(vectors["tx_ack"]["payload"].as_str().unwrap());
    let ack = TxAck::decode(&payload).unwrap();
    let fields = &vectors["tx_ack"]["fields"];
    assert_eq!(ack.count_ok, fields["count_ok"].as_u64().unwrap() as u8);
    assert_eq!(ack.count_fail, fields["count_fail"].as_u64().unwrap() as u8);
    assert_eq!(
        ack.first_error,
        fields["first_error"].as_u64().unwrap() as u32
    );
    assert_eq!(ack.status, fields["status"].as_u64().unwrap() as u32);
}
