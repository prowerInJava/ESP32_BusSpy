#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :selftest.py
@Description  :core 层自测，不需要硬件

跑法（在可导入 `BusSpyTool` 包的目录下）：
    python -m BusSpyTool.tools.selftest

覆盖 BSTP 编解码、批量切包、USB 流式重同步、DLC 映射、模拟设备。
这是 P1 之前唯一能做的回归，所以刻意做成零依赖、零硬件。
"""
import json
import os
import struct
import sys
import threading
import time

from BusSpyTool.core import bstp
from BusSpyTool.core.bstp import CHANNEL_NAMES, Chn, Frame, MsgType, Packet, Stat
from BusSpyTool.core.transport import SerialTransport

_failures = []


def check(name, condition, detail=""):
    if condition:
        print(f"  [ok]   {name}")
    else:
        print(f"  [FAIL] {name}  {detail}")
        _failures.append(name)


def test_header():
    print("BSTP header")
    packet = Packet(MsgType.TX_FRAME, seq=0x1234, payload=b"\x01\x02")
    raw = packet.encode()
    check("header size is 12", bstp.HDR_SIZE == 12, f"got {bstp.HDR_SIZE}")
    check("magic is BSTP little-endian",
          raw[:4] == b"BSTP", f"got {raw[:4]!r}")
    check("magic constant matches",
          bstp.MAGIC == 0x50545342, f"got {bstp.MAGIC:#x}")
    back = Packet.decode(raw)
    check("round-trip msg_type", back.msg_type == MsgType.TX_FRAME)
    check("round-trip seq", back.seq == 0x1234)
    check("round-trip payload", back.payload == b"\x01\x02")

    try:
        Packet.decode(b"XXXX" + raw[4:])
        check("bad magic rejected", False, "no exception")
    except bstp.BstpError:
        check("bad magic rejected", True)


def test_channel_ids():
    print("stable channel IDs")
    check("legacy CAN-FD ID preserved", Chn.CANFD == 0)
    check("legacy TWAI ID preserved", Chn.TWAI == 1)
    check("legacy ETH ID preserved", Chn.ETH == 2)
    check("second CAN-FD ID remains 3", Chn.CANFD_2 == 3)
    check("reserved classic CAN IDs appended",
          (Chn.CAN_CLASSIC_2, Chn.CAN_CLASSIC_3) == (4, 5))
    ids = (Chn.CANFD_1, Chn.CAN_CLASSIC_1, Chn.ETH,
           Chn.CANFD_2, Chn.CAN_CLASSIC_2, Chn.CAN_CLASSIC_3)
    check("all endpoint IDs are unique", len(set(ids)) == Chn.ENDPOINT_COUNT)
    check("all endpoints have names", set(CHANNEL_NAMES) == set(ids))
    reserved_ids = (Chn.CAN_CLASSIC_1, Chn.ETH,
                    Chn.CAN_CLASSIC_2, Chn.CAN_CLASSIC_3)
    check("all deferred endpoints are visibly reserved",
          all("预留" in CHANNEL_NAMES[channel_id]
              for channel_id in reserved_ids))
    from BusSpyTool.cli import CHN_ALIASES
    check("CLI aliases retain physical endpoint IDs",
          CHN_ALIASES["canfd2"] == Chn.CANFD_2
          and CHN_ALIASES["can2"] == Chn.CAN_CLASSIC_2
          and CHN_ALIASES["can3"] == Chn.CAN_CLASSIC_3)


def test_dlc():
    print("DLC mapping")
    check("len 8 -> dlc 8", bstp.len_to_dlc(8) == 8)
    check("len 12 -> dlc 9", bstp.len_to_dlc(12) == 9)
    check("len 64 -> dlc 15", bstp.len_to_dlc(64) == 15)
    # CAN-FD 不允许 9 字节，必须向上取整到 12
    check("len 9 rounds up to 12", bstp.round_up_len(9) == 12)
    check("len 33 rounds up to 48", bstp.round_up_len(33) == 48)
    try:
        bstp.len_to_dlc(65)
        check("len 65 rejected", False, "no exception")
    except bstp.BstpError:
        check("len 65 rejected", True)


def test_frame():
    print("frame record")
    cases = [
        Frame(can_id=0x123, data=bytes(8), ts_us=1_000_000),
        Frame(can_id=0x1FFFFFFF, data=bytes(64), ide=True, fd=True, brs=True,
              ts_us=2_000_000, chn=Chn.CANFD),
        Frame(can_id=0x7FF, data=b"", ts_us=3),
        Frame(can_id=0x100, data=bytes(12), fd=True, tx=True, chn=Chn.TWAI),
        Frame(can_id=0x200, data=bytes(3), esi=True, rtr=True),
        Frame(can_id=0x301, data=bytes(8), fd=True, chn=Chn.CANFD_2),
        Frame(can_id=0x302, data=bytes(8), chn=Chn.CAN_CLASSIC_2),
        Frame(can_id=0x303, data=bytes(8), chn=Chn.CAN_CLASSIC_3),
        Frame(can_id=0x123, data=b"", err=True, ts_us=4_000_000),
    ]
    for index, original in enumerate(cases):
        blob = original.encode()
        check(f"case {index} wire_size matches encode",
              len(blob) == original.wire_size,
              f"{len(blob)} vs {original.wire_size}")
        check(f"case {index} 4-byte aligned", len(blob) % 4 == 0, f"{len(blob)}")
        back, offset = Frame.decode(memoryview(blob), 0)
        check(f"case {index} consumed all", offset == len(blob))
        same = (back.can_id == original.can_id and back.data == original.data
                and back.chn == original.chn and back.ts_us == original.ts_us
                and back.fd == original.fd and back.brs == original.brs
                and back.esi == original.esi and back.tx == original.tx
                and back.ide == original.ide and back.rtr == original.rtr
                and back.err == original.err)
        check(f"case {index} round-trip", same, f"{original} -> {back}")

    small = Frame(can_id=1, data=bytes(8))
    check("8-byte frame is 24 bytes on wire", small.wire_size == 24,
          f"got {small.wire_size}")


def test_batch():
    print("batch packing")
    frames = [Frame(can_id=0x100 + i, data=bytes(8), ts_us=i) for i in range(200)]
    packets = bstp.pack_frames(frames)
    check("split into multiple packets", len(packets) > 1, f"{len(packets)}")
    for packet in packets:
        check("each downlink packet fits the firmware limit",
              len(packet.payload) <= bstp.DEVICE_MAX_PAYLOAD and
              len(packet.encode()) <= bstp.MTU_PAYLOAD,
              f"{len(packet.payload)}")
    recovered = []
    for packet in packets:
        recovered.extend(packet.frames())
    check("no frame lost", len(recovered) == len(frames),
          f"{len(recovered)} vs {len(frames)}")
    check("order preserved",
          all(r.can_id == o.can_id for r, o in zip(recovered, frames)))
    check("21 small frames fit one downlink packet",
          len(bstp.pack_frames(frames[:21])) == 1,
          f"{len(bstp.pack_frames(frames[:21]))}")
    check("22 small frames split at the firmware limit",
          len(bstp.pack_frames(frames[:22])) == 2,
          f"{len(bstp.pack_frames(frames[:22]))}")
    check("60 small frames still fit one uplink packet",
          len(bstp.pack_frames(frames[:60], MsgType.RX_FRAME)) == 1,
          f"{len(bstp.pack_frames(frames[:60], MsgType.RX_FRAME))}")


def test_stat():
    print("STAT record")
    original = Stat(uptime_us=123456789, rx_frames=10234, tx_frames=512,
                    rx_drop=1, tx_fail=2, cyc_slots_active=12, cyc_miss=0,
                    jitter_p99_us=41, bus_load_permille=372,
                    err_state=bstp.ErrState.PASSIVE, tec=8, rec=3,
                    link_up=True, wifi_up=False, wifi_power_dbm=7)
    back = Stat.decode(original.encode())
    check("round-trip uptime", back.uptime_us == original.uptime_us)
    check("round-trip rx_frames", back.rx_frames == original.rx_frames)
    check("round-trip cyc_miss", back.cyc_miss == original.cyc_miss)
    check("round-trip jitter", back.jitter_p99_us == original.jitter_p99_us)
    check("bus load percent", abs(back.bus_load_percent - 37.2) < 0.01,
          f"{back.bus_load_percent}")
    check("err name", back.err_name == "PASSIVE", back.err_name)
    check("link flags", back.link_up is True and back.wifi_up is False)
    check("wifi power", back.wifi_power_dbm == 7,
          f"{back.wifi_power_dbm}")
    legacy = original.encode()
    check("legacy STAT has no queue diagnostics", back.tx_echo_drop is None)
    original.channel = Chn.CANFD_2
    original.clock_valid = True
    original.tx_echo_drop = 11
    original.rx_queue_drop = 13
    original.rx_queue_depth = 17
    original.tx_echo_queue_depth = 19
    original.rx_overflow = 23
    payload = original.encode()
    back = Stat.decode(payload)
    check("STAT queue diagnostics size", len(payload) == 97)
    check("STAT queue diagnostics round-trip",
          (back.tx_echo_drop, back.rx_queue_drop, back.rx_queue_depth,
           back.tx_echo_queue_depth, back.rx_overflow) == (11, 13, 17, 19, 23))
    check("STAT queue extension preserves endpoint and clock",
          back.channel == Chn.CANFD_2 and back.clock_valid)
    check("STAT old payload remains decodable",
          Stat.decode(legacy).rx_frames == original.rx_frames)
    check("STAT truncated optional diagnostics are not reported as zero",
          all(Stat.decode(payload[:size]).tx_echo_drop is None
              for size in range(77, 97)))
    check("STAT zero diagnostics remain distinguishable from absent",
          Stat.decode(Stat(tx_echo_drop=0).encode()).tx_echo_drop == 0)


def test_cyc():
    print("CYC slot")
    frame = Frame(can_id=0x245, data=bytes(64), fd=True, brs=True)
    slot = bstp.CycSlot(3, frame, period_us=10_000, precise=True)
    blob = slot.encode()
    check("cyc header is 12 bytes", bstp.CYC_HDR_SIZE == 12,
          f"got {bstp.CYC_HDR_SIZE}")
    check("cyc header keeps frame 4-byte aligned", bstp.CYC_HDR_SIZE % 4 == 0)
    check("cyc blob length",
          len(blob) == bstp.CYC_HDR_SIZE + frame.wire_size,
          f"{len(blob)}")
    period, slot_id, e2e, precise, _, _ = struct.unpack_from(bstp.CYC_FMT, blob, 0)
    check("period encoded", period == 10_000, str(period))
    check("slot_id encoded", slot_id == 3, str(slot_id))
    check("precise encoded", precise == 1, str(precise))
    check("e2e default is none", e2e == 0xFFFF, hex(e2e))


def test_serial_resync():
    print("USB CDC stream resync")
    transport = SerialTransport("dummy")
    frames = [Frame(can_id=0x300 + i, data=bytes(8), ts_us=i) for i in range(5)]
    packets = bstp.pack_frames(frames, MsgType.RX_FRAME)
    stream = b"".join(p.encode() for p in packets)

    # 干净流
    transport._buf.extend(stream)
    out = transport._extract()
    check("clean stream parsed", len(out) == len(packets), f"{len(out)}")

    # 前面混入垃圾（固件 printf / 上电噪声）
    transport = SerialTransport("dummy")
    transport._buf.extend(b"boot garbage \xff\x00" + stream)
    out = transport._extract()
    check("garbage prefix skipped", len(out) == len(packets), f"{len(out)}")
    check("resync counted", transport.resync_bytes > 0,
          str(transport.resync_bytes))

    # 分片到达：逐字节喂也必须能还原
    transport = SerialTransport("dummy")
    collected = []
    for byte in stream:
        transport._buf.append(byte)
        collected.extend(transport._extract())
    check("byte-by-byte reassembly", len(collected) == len(packets),
          f"{len(collected)}")

    # 假 magic（长度字段离谱）后面跟真包
    transport = SerialTransport("dummy")
    fake = b"BSTP" + b"\x01\x90\x00\x00\xff\xff\x00\x00"
    transport._buf.extend(fake + stream)
    out = transport._extract()
    check("fake magic skipped, real packets kept", len(out) == len(packets),
          f"{len(out)}")

    # 没有 magic 时只保留末尾 3 字节，缓冲不无限增长
    transport = SerialTransport("dummy")
    transport._buf.extend(b"\x00" * 10000)
    transport._extract()
    check("buffer bounded without magic", len(transport._buf) <= 3,
          str(len(transport._buf)))


def test_mock_device():
    print("mock device")
    from BusSpyTool.core.mock import MockDevice
    device = MockDevice(frame_rate=200)
    received = []
    stats = []
    device.add_listener(lambda frames: received.extend(frames))
    device.add_stat_listener(stats.append)
    check("connect", device.connect() is True)
    time.sleep(1.3)
    device.disconnect()
    check("produced frames", len(received) > 50, f"{len(received)}")
    check("frames carry timestamps", all(f.ts_us >= 0 for f in received))
    check("emitted stat", len(stats) >= 1, f"{len(stats)}")
    check("stat has bus load", stats[0].bus_load_permille > 0 if stats else False)
    check("mock traffic uses both MCP endpoints, never absent TWAI",
          {frame.chn for frame in received} == {0, 3})
    check("mock emits independently identified stats", {stat.channel for stat in stats} == {0, 3})


def test_filter_and_ctrl():
    print("filter / ctrl packets")
    packet = bstp.filter_packet(0x123, Chn.CANFD, 1)
    check("filter msg_type", packet.msg_type == MsgType.FILTER_SET)
    check("filter payload is 16 bytes", len(packet.payload) == 16,
          str(len(packet.payload)))
    action, target, count, _ = struct.unpack_from("<BBBB", packet.payload, 0)
    can_id, mask, _flags = struct.unpack_from("<IIB3x", packet.payload, 4)
    check("filter fields", can_id == 0x123 and action == 1 and count == 1 and
          target == bstp.FilterTarget.HARDWARE, (can_id, action, count))
    check("filter exact mask", mask == 0x1FFFFFFF, hex(mask))

    packet = bstp.ctrl_packet(bstp.Ctrl.BUS_ON)
    check("ctrl msg_type", packet.msg_type == MsgType.CTRL)
    command = struct.unpack_from("<BBH", packet.payload, 0)[0]
    check("ctrl command", command == bstp.Ctrl.BUS_ON)


def test_device_seq_and_ctrl():
    print("device RX sequence / control ack")
    from BusSpyTool.core.device import Device

    class DummyTransport:
        name = "dummy"
        description = "dummy"
        bad_packets = 0

    device = Device(DummyTransport())
    device._dispatch(Packet(MsgType.HELLO_ACK, payload=b"\x01\x00"))
    check("old firmware has no RX_SEQ flag", not device._rx_seq_capable)
    device._dispatch(Packet(MsgType.HELLO_ACK, payload=b"\x01\x01"))
    check("new firmware advertises RX_SEQ", device._rx_seq_capable)
    device._dispatch(Packet(MsgType.HELLO_ACK, payload=b"\x01\x05"))
    check("firmware advertises DEVICE_INFO", device._device_info_capable)

    endpoint = bstp.EndpointInfo(0, bstp.EndpointBus.CAN, True,
                                 bstp.EndpointMode.FD, 1000, 8000, 0, "CAN")
    info = bstp.DeviceInfo(model="M", endpoints={0: endpoint})
    device._dispatch(Packet(MsgType.DEVICE_INFO, payload=info.encode()))
    check("DEVICE_INFO dispatched",
          device.device_info is not None and
          device.device_info.model == "M")

    device._track_seq(0xFFFF)
    device._track_seq(0x0000)
    check("sequence wraps without gap", device.counters.seq_gaps == 0,
          str(device.counters.seq_gaps))
    device._track_seq(0x0002)
    check("sequence gap counted", device.counters.seq_gaps == 1,
          str(device.counters.seq_gaps))

    device._dispatch(Packet(MsgType.CTRL_ACK,
                            payload=bytes([bstp.Ctrl.BUS_OFF, 1])))
    check("control ack recorded",
          device.last_ctrl_ack == (bstp.Ctrl.BUS_OFF, 1))
    device._dispatch(Packet(MsgType.CTRL_ACK,
                            payload=bytes([bstp.Ctrl.RESET, 0])))
    check("unsolicited reset does not clear seq baseline", device._last_rx_seq == 2)
    device.capabilities = device._legacy_capabilities()
    seq, _pending = device._new_pending(MsgType.CTRL_ACK, 0, bstp.Ctrl.RESET)
    device._dispatch(Packet(MsgType.CTRL_ACK, seq,
                            payload=bytes([bstp.Ctrl.RESET, 0])))
    check("correlated legacy reset clears seq baseline", device._last_rx_seq is None)


def test_boundaries_and_channel_db():
    print("packet boundaries / channel database")
    packet = Packet(MsgType.TX_FRAME, 1, payload=b"abcd").encode()
    try:
        Packet.decode(packet + b"x")
        check("trailing packet bytes rejected", False)
    except bstp.BstpError as error:
        check("trailing packet bytes rejected", "trailing" in str(error))

    frame = Frame(can_id=0x123, data=b"")
    blob = bstp.Packet(MsgType.RX_FRAME, 2, payload=frame.encode()).encode()
    try:
        bstp.Packet.decode(blob[:-1]).frames()
        check("truncated frame padding rejected", False)
    except bstp.BstpError:
        check("truncated frame padding rejected", True)

    transport = SerialTransport("dummy")
    transport._buf.extend(b"x" * (transport.MAX_STREAM_BUFFER + 10)
                          if hasattr(transport, "MAX_STREAM_BUFFER")
                          else b"x" * (70 * 1024))
    transport._extract()
    check("serial stream buffer capped",
          len(transport._buf) <= 3 or len(transport._buf) <= 64 * 1024,
          str(len(transport._buf)))

    from BusSpyTool.core.database import CanDatabase, DatabaseManager, MessageInfo
    db0 = CanDatabase("a.dbc", 0)
    db0._messages[(None, 0x123, False)] = MessageInfo("A0", 0x123, 8)
    db1 = CanDatabase("b.dbc", 1)
    db1._messages[(None, 0x123, False)] = MessageInfo("B1", 0x123, 8)
    manager = DatabaseManager()
    manager._dbs = [db0, db1]
    check("channel 0 decodes A0",
          manager.lookup(0x123, False, 0).name == "A0")
    check("channel 1 decodes B1",
          manager.lookup(0x123, False, 1).name == "B1")
    check("unknown channel does not borrow",
          manager.lookup(0x123, False, 9) is None)


def test_trace_and_database_ownership():
    print("trace aggregation / database ownership")
    from BusSpyTool.core.database import (
        CanDatabase, DatabaseManager, MessageInfo,
    )
    from BusSpyTool.core.tracebuf import TraceBuffer

    frames = [
        Frame(0x100, b"\x01", ts_us=1, chn=0),
        Frame(0x100, b"\x02", ts_us=2, chn=0, tx=True),
        Frame(0x100, b"\x03", ts_us=3, chn=1),
        Frame(0x101, b"\x04", ts_us=4, chn=0),
    ]
    buffer = TraceBuffer(capacity=2)
    buffer.extend(frames)
    aggregates = {(item.chn, item.can_id): item
                  for item in buffer.aggregates()}
    mixed = aggregates[(0, 0x100)]
    check("same ID on separate endpoints has separate aggregates",
          (0, 0x100) in aggregates and (1, 0x100) in aggregates)
    check("mixed RX/TX direction retained",
          mixed.direction == "Tx/Rx"
          and mixed.rx_count == 1 and mixed.tx_count == 1)
    check("pending UI queue is capacity bounded",
          buffer.pending_count() == 2
          and [frame.ts_us for frame in buffer.drain_pending()] == [3, 4])
    check("pending overflow is counted",
          buffer.pending_dropped == 2, str(buffer.pending_dropped))
    check("ring buffer reports dropped history",
          buffer.dropped == 2 and len(buffer) == 2)

    db0 = CanDatabase("first.dbc", 0)
    db1 = CanDatabase("second.dbc", 1)
    db2 = CanDatabase("third.dbc", 1)
    message0 = MessageInfo("Duplicate", 0x222, 8, chn=0)
    message1 = MessageInfo("Duplicate", 0x222, 8, chn=1)
    message2 = MessageInfo("Duplicate", 0x222, 8, chn=1)
    db0._messages[(None, 0x222, False)] = message0
    db1._messages[(None, 0x222, False)] = message1
    db2._messages[(None, 0x222, False)] = message2
    db0.decode = lambda _info, _data: {"owner": 0}
    db1.decode = lambda _info, _data: {"owner": 1}
    db0.encode = lambda _name, _values: b"\x00"
    db1.encode = lambda _name, _values: b"\x01"
    db2.decode = lambda _info, _data: {"owner": 2}
    db2.encode = lambda _name, _values: b"\x02"
    manager = DatabaseManager()
    manager._dbs = [db0, db1, db2]
    check("message carries its physical endpoint",
          message0.chn == 0 and message1.chn == 1)
    check("duplicate names decode through owning database",
          manager.decode_message(message1, b"") == {"owner": 1})
    check("duplicate names encode through owning database",
          manager.encode_message(message1, {}) == b"\x01")
    check("saved database identity disambiguates same endpoint definitions",
          manager.messages_for_identity(
              "Duplicate", 0x222, False, 1,
              database_path=db1.path) == [message1])
    check("identity without database path remains explicitly ambiguous",
          len(manager.messages_for_identity(
              "Duplicate", 0x222, False, 1)) == 2)
    check("unowned message does not borrow a same-name definition",
          manager.decode_message(
              MessageInfo("Duplicate", 0x222, 8, chn=3), b"") is None)
    check("unowned message cannot encode by name",
          manager.encode_message(
              MessageInfo("Duplicate", 0x222, 8, chn=3), {}) is None)


def test_arxml_network():
    print("ARXML channel/ECU parser")
    import tempfile
    from BusSpyTool.core.arxml_network import (frame_is_tx_for,
                                               parse_arxml_network)

    xml = """<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0"><AR-PACKAGES>
<AR-PACKAGE><SHORT-NAME>EcuInstances</SHORT-NAME><ELEMENTS>
<ECU-INSTANCE><SHORT-NAME>ADCU</SHORT-NAME></ECU-INSTANCE>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>Communication</SHORT-NAME><ELEMENTS>
<CAN-FRAME><SHORT-NAME>BcmC1Fr01</SHORT-NAME><FRAME-LENGTH>8</FRAME-LENGTH></CAN-FRAME>
<CAN-FRAME><SHORT-NAME>AdcuC1Fr02</SHORT-NAME><FRAME-LENGTH>64</FRAME-LENGTH></CAN-FRAME>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>CommunicationClusters</SHORT-NAME><ELEMENTS>
<CAN-CLUSTER><SHORT-NAME>C1</SHORT-NAME><CAN-CLUSTER-VARIANTS>
<CAN-CLUSTER-CONDITIONAL><PHYSICAL-CHANNELS><CAN-PHYSICAL-CHANNEL>
<SHORT-NAME>C1</SHORT-NAME><FRAME-TRIGGERINGS>
<CAN-FRAME-TRIGGERING><SHORT-NAME>FrTrBcmC1Fr01</SHORT-NAME>
<FRAME-PORT-REFS><FRAME-PORT-REF>/EcuInstances/ADCU/C1_ADCU/FramePort_In</FRAME-PORT-REF></FRAME-PORT-REFS>
<FRAME-REF>/Communication/Frame/BcmC1Fr01</FRAME-REF>
<CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE><CAN-FD-FRAME-SUPPORT>false</CAN-FD-FRAME-SUPPORT>
<IDENTIFIER>291</IDENTIFIER></CAN-FRAME-TRIGGERING>
<CAN-FRAME-TRIGGERING><SHORT-NAME>FrTrAdcuC1Fr02</SHORT-NAME>
<FRAME-PORT-REFS><FRAME-PORT-REF>/EcuInstances/ADCU/C1_ADCU/FramePort_Out</FRAME-PORT-REF></FRAME-PORT-REFS>
<FRAME-REF>/Communication/Frame/AdcuC1Fr02</FRAME-REF>
<CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE><CAN-FD-FRAME-SUPPORT>true</CAN-FD-FRAME-SUPPORT>
<IDENTIFIER>292</IDENTIFIER></CAN-FRAME-TRIGGERING>
</FRAME-TRIGGERINGS></CAN-PHYSICAL-CHANNEL></PHYSICAL-CHANNELS></CAN-CLUSTER-CONDITIONAL>
</CAN-CLUSTER-VARIANTS></CAN-CLUSTER>
</ELEMENTS></AR-PACKAGE></AR-PACKAGES></AUTOSAR>"""
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "net.arxml")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(xml)
        network = parse_arxml_network(path)
    check("channel parsed", network.channels == ["C1"], str(network.channels))
    check("ECU parsed", network.ecu == "ADCU", network.ecu)
    check("peer node parsed", "BCM" in network.nodes, str(network.nodes))
    by_name = {frame.name: frame for frame in network.frames}
    check("peer frame is RX for ADCU",
          by_name["BcmC1Fr01"].direction == "rx" and
          by_name["BcmC1Fr01"].sender == "BCM")
    check("ADCU frame is TX",
          by_name["AdcuC1Fr02"].direction == "tx" and
          by_name["AdcuC1Fr02"].length == 64)

    system_xml = """<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0"><AR-PACKAGES>
<AR-PACKAGE><SHORT-NAME>EcuInstances</SHORT-NAME><ELEMENTS>
<ECU-INSTANCE><SHORT-NAME>ADCU</SHORT-NAME></ECU-INSTANCE>
<ECU-INSTANCE><SHORT-NAME>ESC</SHORT-NAME></ECU-INSTANCE>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>Communication</SHORT-NAME><ELEMENTS>
<CAN-FRAME><SHORT-NAME>EscWakeUpFr01</SHORT-NAME><FRAME-LENGTH>8</FRAME-LENGTH></CAN-FRAME>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>CommunicationClusters</SHORT-NAME><ELEMENTS>
<CAN-CLUSTER><SHORT-NAME>WakeupCANFD</SHORT-NAME><CAN-CLUSTER-VARIANTS>
<CAN-CLUSTER-CONDITIONAL><PHYSICAL-CHANNELS><CAN-PHYSICAL-CHANNEL>
<SHORT-NAME>WakeupCANFD</SHORT-NAME><FRAME-TRIGGERINGS>
<CAN-FRAME-TRIGGERING><SHORT-NAME>FrTrEscWakeUpFr01</SHORT-NAME>
<FRAME-PORT-REFS>
<FRAME-PORT-REF>/EcuInstances/ESC/WakeupCANFD_ESC/FramePort_Out</FRAME-PORT-REF>
<FRAME-PORT-REF>/EcuInstances/ADCU/WakeupCANFD_ADCU/FramePort_In</FRAME-PORT-REF>
</FRAME-PORT-REFS>
<FRAME-REF>/Communication/Frame/EscWakeUpFr01</FRAME-REF>
<CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE><CAN-FD-FRAME-SUPPORT>true</CAN-FD-FRAME-SUPPORT>
<IDENTIFIER>1320</IDENTIFIER></CAN-FRAME-TRIGGERING>
</FRAME-TRIGGERINGS></CAN-PHYSICAL-CHANNEL></PHYSICAL-CHANNELS></CAN-CLUSTER-CONDITIONAL>
</CAN-CLUSTER-VARIANTS></CAN-CLUSTER>
</ELEMENTS></AR-PACKAGE></AR-PACKAGES></AUTOSAR>"""
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "system.arxml")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(system_xml)
        system = parse_arxml_network(path)
        native = None
        try:
            from BusSpyTool.core.native_database import available, scan_arxml
            if available():
                native = scan_arxml(path)
        except Exception:
            native = None
    wakeup = {frame.name: frame for frame in system.frames}["EscWakeUpFr01"]
    check("port ECU is authoritative sender", wakeup.sender == "ESC",
          wakeup.sender)
    check("ESC node discovered", "ESC" in system.nodes, str(system.nodes))
    check("wakeup frame is RX for ADCU", wakeup.direction == "rx",
          wakeup.direction)
    check("wakeup receivers come from in-ports",
          wakeup.receivers == ["ADCU"], str(wakeup.receivers))
    check("ESC transmits the wakeup frame",
          frame_is_tx_for(wakeup, "ESC", system.ecu) and
          not frame_is_tx_for(wakeup, "ADCU", system.ecu))
    if native is not None:
        native_frame = {frame["name"]: frame
                        for frame in native.get("frames", [])}["EscWakeUpFr01"]
        check("native agrees on nodes",
              sorted(native.get("nodes", [])) == sorted(system.nodes),
              str(native.get("nodes")))
        check("native agrees on sender/direction/receivers",
              native_frame.get("sender") == wakeup.sender and
              native_frame.get("direction") == wakeup.direction and
              list(native_frame.get("receivers", [])) == wakeup.receivers,
              str(native_frame))
    else:
        print("  [skip] native ARXML parity (library not built)")


def test_dbc_alignment():
    print("ARXML + DBC directory alignment")
    import tempfile
    from BusSpyTool.core.arxml_network import (frame_is_tx_for,
                                               parse_arxml_network)
    from BusSpyTool.core.database import HAVE_CANTOOLS
    from BusSpyTool.core.dbc_align import align_network, find_bus_dbc
    if not HAVE_CANTOOLS:
        print("  [skip] cantools not installed")
        return

    arxml = """<?xml version="1.0" encoding="UTF-8"?>
<AUTOSAR xmlns="http://autosar.org/schema/r4.0"><AR-PACKAGES>
<AR-PACKAGE><SHORT-NAME>EcuInstances</SHORT-NAME><ELEMENTS>
<ECU-INSTANCE><SHORT-NAME>ADCU</SHORT-NAME></ECU-INSTANCE>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>Communication</SHORT-NAME><ELEMENTS>
<CAN-FRAME><SHORT-NAME>BcmZCUDCANFD1NMFr</SHORT-NAME><FRAME-LENGTH>8</FRAME-LENGTH></CAN-FRAME>
</ELEMENTS></AR-PACKAGE>
<AR-PACKAGE><SHORT-NAME>CommunicationClusters</SHORT-NAME><ELEMENTS>
<CAN-CLUSTER><SHORT-NAME>ZCU_CANFD1</SHORT-NAME><CAN-CLUSTER-VARIANTS>
<CAN-CLUSTER-CONDITIONAL><PHYSICAL-CHANNELS><CAN-PHYSICAL-CHANNEL>
<SHORT-NAME>ZCU_CANFD1</SHORT-NAME><FRAME-TRIGGERINGS>
<CAN-FRAME-TRIGGERING><SHORT-NAME>FrTrBcmZCUDCANFD1NMFr</SHORT-NAME>
<FRAME-PORT-REFS><FRAME-PORT-REF>/EcuInstances/ADCU/ZCU_CANFD1_ADCU/FramePort_In</FRAME-PORT-REF></FRAME-PORT-REFS>
<FRAME-REF>/Communication/Frame/BcmZCUDCANFD1NMFr</FRAME-REF>
<CAN-ADDRESSING-MODE>STANDARD</CAN-ADDRESSING-MODE><CAN-FD-FRAME-SUPPORT>false</CAN-FD-FRAME-SUPPORT>
<IDENTIFIER>1321</IDENTIFIER></CAN-FRAME-TRIGGERING>
</FRAME-TRIGGERINGS></CAN-PHYSICAL-CHANNEL></PHYSICAL-CHANNELS></CAN-CLUSTER-CONDITIONAL>
</CAN-CLUSTER-VARIANTS></CAN-CLUSTER>
</ELEMENTS></AR-PACKAGE></AR-PACKAGES></AUTOSAR>"""

    dbc_main = """VERSION ""

NS_ :

BS_:

BU_: ESC ADCU ASDM

BO_ 1321 BcmZCUDCANFD1NMFr: 8 ESC
 SG_ NM_AW_ESC : 0|1@1+ (1,0) [0|1] "" ADCU,ASDM

BO_ 100 DbcOnlyFr01: 8 ESC
 SG_ Sig1 : 0|8@1+ (1,0) [0|255] "" ADCU

BA_DEF_ BO_ "GenMsgCycleTime" INT 0 65535;
BA_DEF_DEF_ "GenMsgCycleTime" 0;
BA_ "GenMsgCycleTime" BO_ 1321 20;
"""

    dbc_extra = """VERSION ""

NS_ :

BS_:

BU_: ESC ADCU

BO_ 200 PropFr01: 8 ESC
 SG_ SigA : 0|8@1+ (1,0) [0|255] "" ADCU
"""

    with tempfile.TemporaryDirectory() as tmp:
        arxml_path = os.path.join(tmp, "adcu.arxml")
        with open(arxml_path, "w", encoding="utf-8") as handle:
            handle.write(arxml)
        dbc_dir = os.path.join(tmp, "superdbc")
        os.makedirs(dbc_dir)
        with open(os.path.join(dbc_dir, "SDB_Superset_ZCU_CANFD1_1.dbc"),
                  "w", encoding="utf-8") as handle:
            handle.write(dbc_main)
        with open(os.path.join(dbc_dir, "SDB_Superset_PropulsionCANFD_1.dbc"),
                  "w", encoding="utf-8") as handle:
            handle.write(dbc_extra)

        check("bus DBC discovery finds the superset",
              (find_bus_dbc(dbc_dir, "ZCU_CANFD1") or "").endswith(
                  "SDB_Superset_ZCU_CANFD1_1.dbc"))
        check("unknown bus has no DBC",
              find_bus_dbc(dbc_dir, "NoSuchBus") is None)

        network = parse_arxml_network(arxml_path)
        before = {frame.name: frame
                  for frame in network.frames}["BcmZCUDCANFD1NMFr"]
        check("frame name alone misattributes the NM frame",
              before.sender == "BCM", before.sender)

        buses = align_network(network, dbc_dir, ["PropulsionCANFD"])

    check("aligned buses loaded", sorted(buses) == ["PropulsionCANFD",
                                                    "ZCU_CANFD1"],
          str(sorted(buses)))
    frames = {frame.name: frame for frame in network.frames}
    nm = frames["BcmZCUDCANFD1NMFr"]
    check("DBC sender overrides the prefix guess", nm.sender == "ESC",
          nm.sender)
    check("aligned frame stays RX for ADCU", nm.direction == "rx",
          nm.direction)
    check("receivers merge ARXML ports with DBC",
          nm.receivers == ["ADCU"], str(nm.receivers))
    check("cycle comes from the DBC", nm.cycle_ms == 20.0, str(nm.cycle_ms))
    check("ESC node appears", "ESC" in network.nodes, str(network.nodes))
    check("ESC transmits the wakeup frame",
          frame_is_tx_for(nm, "ESC", network.ecu) and
          not frame_is_tx_for(nm, "ADCU", network.ecu))
    check("DBC-only frame added to the ARXML channel",
          "DbcOnlyFr01" in frames and
          frames["DbcOnlyFr01"].channel == "ZCU_CANFD1",
          str(sorted(frames)))
    check("extra bus added as a channel",
          "PropulsionCANFD" in network.channels and
          frames["PropFr01"].channel == "PropulsionCANFD",
          str(network.channels))


def test_native_dbc():
    print("native DBC backend")
    try:
        from BusSpyTool.core.native_database import available
    except Exception:
        available = lambda: False
    if not available():
        print("  [skip] native library not built")
        return
    path = os.path.join(os.path.dirname(os.path.dirname(
        os.path.abspath(__file__))), "native", "fixtures", "test.dbc")
    if not os.path.isfile(path):
        print("  [skip] fixture missing")
        return
    from BusSpyTool.core.database import CanDatabase
    old = os.environ.get("BUSSPY_DB_BACKEND")
    os.environ["BUSSPY_DB_BACKEND"] = "native"
    try:
        db = CanDatabase(path)
        check("native load", db.load(), db.load_error or "")
        check("native backend", db._backend == "native", db._backend)
        frames = db.encode("TestClassic", {
            "Counter": 5, "Temp": -30, "Big": 0x1234,
            "Mux": 0, "MuxA": 0xABC,
        })
        check("native encode", frames == bytes.fromhex(
            "05 14 12 34 c0 ab ff ff"), repr(frames))
        info = next(m for m in db.messages if m.name == "TestClassic")
        decoded = db.decode(info, frames or b"")
        check("native decode", decoded is not None and
              decoded.get("Counter") == 5 and
              decoded.get("Big") == 0x1234 and
              decoded.get("MuxB") is None, str(decoded))
        db.close()
    finally:
        if old is None:
            os.environ.pop("BUSSPY_DB_BACKEND", None)
        else:
            os.environ["BUSSPY_DB_BACKEND"] = old


def test_native_arxml():
    print("native ARXML routing metadata")
    try:
        from BusSpyTool.core.native_database import available, scan_arxml
    except Exception as error:
        print(f"  [skip] native adapter unavailable: {error}")
        return
    if not available():
        print("  [skip] native library not built")
        return
    import os
    path = os.path.join(os.path.dirname(os.path.dirname(
        os.path.abspath(__file__))), "native", "fixtures", "mini.arxml")
    data = scan_arxml(path)
    check("native ARXML ecu", data.get("ecu") == "ADCU", data.get("ecu"))
    check("native ARXML channels", data.get("channels") == ["ZCU_CANFD1"],
          data.get("channels"))
    check("native ARXML nodes contain BCM", "BCM" in data.get("nodes", []),
          data.get("nodes"))
    frames = {item["name"]: item for item in data.get("frames", [])}
    check("native ARXML frame count", len(frames) == 2, len(frames))
    tx = frames.get("AdcuZCUCANFD1Fr34", {})
    rx = frames.get("BcmZCUCANFD1Fr29", {})
    check("native ARXML TX", tx.get("direction") == "tx" and
          tx.get("frame_id") == 450 and tx.get("length") == 64, tx)
    check("native ARXML RX", rx.get("direction") == "rx" and
          rx.get("sender") == "BCM", rx)


def test_e2e():
    print("E2E G protect/check")
    from BusSpyTool.core.e2e import (E2EConfig, E2EGroup, E2ESignal,
                                     crc8, profile11_crc8)
    check("CRC8 primitive", isinstance(crc8([0, 0]), int))
    check("P11 primitive", isinstance(profile11_crc8(0x1234, [1, 2]), int))
    crc = E2ESignal("DemoChks", 7, 8, "Motorola")
    cntr = E2ESignal("DemoCntr", 15, 4, "Motorola")
    payload = E2ESignal("DemoValue", 23, 8, "Motorola")
    group = E2EGroup("Demo", "G", 0x1234, [crc, cntr, payload],
                     crc_signal=crc, counter_signal=cntr)
    config = E2EConfig("DemoMsg", [group])
    data = bytes(8)
    protected = config.apply(data)
    check("E2E counter starts at 1", config.counters[0] == 1)
    check("E2E CRC is present", protected[0] != 0 or crc.read(protected) == 0)
    check("E2E check accepts own frame", all(ok for _n, ok, _c in
                                             config.check(protected)))
    protected = bytearray(protected)
    protected[0] ^= 0x01
    check("E2E check rejects CRC corruption", not all(
        ok for _n, ok, _c in config.check(bytes(protected))))


def test_project():
    print("project file")
    import tempfile
    from BusSpyTool.core.project import Project

    with tempfile.TemporaryDirectory() as tmp:
        # 数据库放工程目录的子目录里 -> 应存成相对路径
        sub = os.path.join(tmp, "db")
        os.makedirs(sub, exist_ok=True)
        db_path = os.path.join(sub, "x.dbc")
        open(db_path, "w").close()

        project = Project(name="冒烟")
        project.path = os.path.join(tmp, "p.bsp")
        project.databases = [{"path": db_path, "channel": 0}]
        project.transmit = [{"name": "测试请求", "chn": 0, "id": "0x7E0",
                             "fd": True, "brs": True,
                             "data": "02 10 03", "period_ms": 0,
                             "database": db_path, "channel": "ZCU_CANFD1"}]
        project.watch = [{"message": "M", "signal": "S",
                          "database": db_path, "chn": 0}]
        check("save", project.save() is True)

        raw = json.load(open(project.path, encoding="utf-8"))
        stored = raw["databases"][0]["path"]
        check("db path stored relative", stored == "db/x.dbc", stored)
        check("watch database path stored relative",
              raw["watch"][0]["database"] == "db/x.dbc",
              raw["watch"][0]["database"])
        check("transmit database path stored relative",
              raw["transmit"][0]["database"] == "db/x.dbc",
              raw["transmit"][0]["database"])
        from BusSpyTool.core.project import PROJECT_VERSION
        check("version written", raw["version"] == PROJECT_VERSION,
              str(raw.get("version")))

        back = Project.load(project.path)
        check("name round-trip", back.name == "冒烟", back.name)
        check("db path restored absolute",
              os.path.normcase(back.databases[0]["path"]) ==
              os.path.normcase(db_path), back.databases[0]["path"])
        check("transmit round-trip",
              back.transmit[0]["name"] == "测试请求"
              and os.path.normcase(back.transmit[0]["database"])
              == os.path.normcase(db_path), str(back.transmit[0]))
        check("watch round-trip", back.watch == project.watch)
        check("loaded project is clean", back.dirty is False)

        # 工程目录树之外 -> 保持绝对路径（否则会写出一串 ../../..）
        outside = os.path.abspath(os.path.join(tmp, "..", "outside.dbc"))
        project.databases = [{"path": outside, "channel": 1}]
        project.save()
        raw = json.load(open(project.path, encoding="utf-8"))
        check("outside path stays absolute",
              os.path.isabs(raw["databases"][0]["path"]),
              raw["databases"][0]["path"])

    # SendEntry is UI-only; keep this core suite runnable without ttkbootstrap.
    try:
        from BusSpyTool.ui.send_page import SendEntry
    except ModuleNotFoundError as error:
        if error.name != "ttkbootstrap":
            raise
        print("  [skip] SendEntry config round-trip (ttkbootstrap unavailable)")
        return
    entry = SendEntry.from_config({"name": "唤醒", "chn": 0, "id": "0x123",
                                   "fd": True, "brs": True, "ext": False,
                                   "data": "00 11 22", "period_ms": 10})
    check("SendEntry id parsed", entry.frame.can_id == 0x123,
          hex(entry.frame.can_id))
    check("SendEntry data parsed", entry.frame.data == b"\x00\x11\x22",
          repr(entry.frame.data))
    check("SendEntry period parsed", entry.period_ms == 10)
    again = SendEntry.from_config(entry.to_config())
    check("SendEntry round-trip",
          again.frame.can_id == entry.frame.can_id
          and again.frame.data == entry.frame.data
          and again.name == entry.name)


def test_protocol_extensions():
    print("v0.3 protocol extensions")
    info = bstp.CfgInfo(
        capabilities=0x3FFF, ctrl_type=bstp.CtrlType.NON_ISO_FD,
        ctrl_mode=bstp.CtrlMode.LISTEN_ONLY, timing_mode=1,
        sample_point=75, tdc_mode=bstp.TdcMode.MANUAL, tdc_offset=-3,
        filter_count=4, opt_flags=0x01, arb_kbps=500, data_kbps=2000,
        arb_nbcfg=0x003E0F0E, data_nbcfg=0x000E0404)
    back = bstp.CfgInfo.decode(info.encode())
    check("CFG_INFO size", len(info.encode()) == 32, len(info.encode()))
    check("CFG_INFO type", back.ctrl_type == bstp.CtrlType.NON_ISO_FD)
    check("CFG_INFO mode", back.ctrl_mode == bstp.CtrlMode.LISTEN_ONLY)
    check("CFG_INFO tdc", back.tdc_offset == -3 and
          back.tdc_mode == bstp.TdcMode.MANUAL)
    check("CFG_INFO raw", back.arb_nbcfg == 0x003E0F0E and
          back.timing_mode == 1)

    config = bstp.CanFdConfig(
        ctrl_type=bstp.CtrlType.CLASSIC, ctrl_mode=bstp.CtrlMode.LOOPBACK,
        timing_mode=1, opt_flags=0, arb_nbcfg=1, data_nbcfg=2)
    check("CFG_SET extended size", len(config.encode()) == 32,
          len(config.encode()))

    ack_payload = struct.pack(bstp.CFG_ACK_FMT, 0, 2, 4, 80, 500, 2000, -1)
    ack_payload += struct.pack(bstp.CFG_ACK_EXT_FMT, 2, 1, 4, 0x01,
                               0x003E0F0E, 0x000E0404)
    ack = bstp.ConfigAck.decode(ack_payload)
    check("CFG_ACK ext type", ack.ctrl_type == 2 and ack.ctrl_mode == 1)
    check("CFG_ACK ext timing", ack.arb_nbcfg == 0x003E0F0E)

    tx_ack = bstp.TxAck.decode(struct.pack("<BBHII", 3, 1, 0, 2, 1))
    check("TX_ACK decode", tx_ack.count_ok == 3 and tx_ack.count_fail == 1)
    check("TX_ACK partial", not tx_ack.ok and tx_ack.first_error == 2)

    packet = bstp.filters_packet(
        [bstp.FilterEntry(can_id=0x123, mask=0x7FF, extended=False)],
        bstp.FilterAction.ADD, bstp.FilterTarget.HARDWARE, seq=9)
    check("FILTER packet type", packet.msg_type == MsgType.FILTER_SET)
    check("FILTER packet length", len(packet.payload) == 16,
          len(packet.payload))

    e2e_packet = bstp.e2e_packet([bstp.E2EEntry(
        profile=11, data_id=0x123, counter_offset_bits=8,
        crc_offset_bits=0, data_id_mode=3)], seq=10)
    check("E2E packet length", len(e2e_packet.payload) == 20,
          len(e2e_packet.payload))
    check("E2E packet type", e2e_packet.msg_type == MsgType.E2E_SET)

    stat = Stat(uptime_us=1, rx_frames=2, tx_frames=3, rx_drop=0, tx_fail=0,
                cyc_slots_active=0, cyc_miss=0, jitter_p99_us=0,
                bus_load_permille=10, err_state=0, tec=0, rec=0)
    stat.peak_load_permille = 250
    stat.rx_extended = 7
    stat.rx_pending = True
    stat_back = Stat.decode(stat.encode())
    check("STAT ext size", len(stat.encode()) == 43 + 32 + 2,
          len(stat.encode()))
    check("STAT peak load", stat_back.peak_load_permille == 250)
    check("STAT extended count", stat_back.rx_extended == 7)
    check("STAT pending", stat_back.rx_pending is True)
    check("STAT legacy decode", Stat.decode(stat.encode()[:43]).rx_frames == 2)

    cyc = bstp.CycSlot(1, Frame(can_id=0x10, data=b"\x00"),
                       period_us=1000,
                       mode_flags=bstp.CYC_FLAG_NO_COMPENSATION,
                       op=bstp.CycOp.PAUSE)
    period, _slot, _e2e, _precise, mode, op = struct.unpack_from(
        bstp.CYC_FMT, cyc.encode(), 0)
    check("CYC no-comp", mode == bstp.CYC_FLAG_NO_COMPENSATION)
    check("CYC pause op", op == bstp.CycOp.PAUSE)


def test_e2e_standard():
    print("E2E standard profiles")
    from BusSpyTool.core.e2e import E2EConfig, E2EGroup

    group = E2EGroup("Guard", "11", data_id=0x0123, data_id_mode=3)
    data = bytearray(8)
    counter = group.apply(data, 0)
    check("P11 first counter 0", bytes(data).hex() == "2a10000000000000",
          bytes(data).hex())
    check("P11 next counter 1", counter == 1)
    ok, rx_counter = group.check(bytes(data))
    check("P11 check", ok and rx_counter == 0)
    group.apply(data, 1)
    check("P11 second", bytes(data).hex() == "7711000000000000",
          bytes(data).hex())

    config = E2EConfig("Msg", [E2EGroup("Guard", "11", data_id=0x0123,
                                        data_id_mode=3)])
    protected = config.apply(bytes(8))
    results = config.check_continuity(protected)
    check("E2E continuity", results[0][1] and results[0][3], results)


def test_device_info():
    print("device info / endpoint capabilities")
    from BusSpyTool.core.device import DeviceCapabilities

    modes = bstp.EndpointMode.CLASSIC | bstp.EndpointMode.FD
    ep0 = bstp.EndpointInfo(0, bstp.EndpointBus.CAN, True, modes,
                            1000, 8000, 0x3F, "CAN-FD 1")
    ep1 = bstp.EndpointInfo(1, bstp.EndpointBus.CAN, False,
                            bstp.EndpointMode.CLASSIC, 1000, 0, 0,
                            "CAN 2.0B 1")
    info = bstp.DeviceInfo(model="BusSpy CAN-FD",
                           hw_version="BSP-HW-0.2.0",
                           hw_profile="ESP32-S3 + MCP2518FD",
                           serial="AABBCCDDEEFF",
                           firmware="0.3.1",
                           power_policy="no-sleep",
                           endpoints={0: ep0, 1: ep1})
    back = bstp.DeviceInfo.decode(info.encode())
    check("DEVICE_INFO model", back.model == info.model)
    check("DEVICE_INFO hw version", back.hw_version == "BSP-HW-0.2.0")
    check("DEVICE_INFO firmware", back.firmware == "0.3.1")
    check("DEVICE_INFO power policy", back.power_policy == "no-sleep")
    check("DEVICE_INFO serial", back.serial == "AABBCCDDEEFF")
    check("DEVICE_INFO endpoint count", len(back.endpoints) == 2)
    check("DEVICE_INFO present only", [ep.endpoint_id for ep in
                                       back.present_endpoints] == [0])
    check("DEVICE_INFO label", back.endpoints[0].label == "CAN-FD 1")

    # Unknown TLV types are ignored (forward compatibility).
    payload = bytearray(info.encode())
    payload[4:4] = struct.pack("<BB", 99, 2) + b"hi"
    check("DEVICE_INFO unknown TLV skipped",
          bstp.DeviceInfo.decode(bytes(payload)).serial == "AABBCCDDEEFF")

    def endpoint_tlv(endpoint):
        label = endpoint.label.encode()
        value = struct.pack(bstp.ENDPOINT_FMT, endpoint.endpoint_id,
                            endpoint.bus_type, 1 if endpoint.present else 0,
                            endpoint.mode_bits, endpoint.max_arb_kbps,
                            endpoint.max_data_kbps, endpoint.feature_bits,
                            len(label), 0) + label
        return struct.pack("<BB", 5, len(value)) + value

    duplicate = struct.pack(bstp.DEVICE_INFO_HDR_FMT, 1, 2, 0) + \
        endpoint_tlv(ep0) + endpoint_tlv(ep0)
    try:
        bstp.DeviceInfo.decode(duplicate)
        duplicate_rejected = False
    except bstp.BstpError:
        duplicate_rejected = True
    check("DEVICE_INFO duplicate endpoint rejected", duplicate_rejected)

    count_mismatch = struct.pack(bstp.DEVICE_INFO_HDR_FMT, 1, 2, 0) + \
        endpoint_tlv(ep0)
    try:
        bstp.DeviceInfo.decode(count_mismatch)
        mismatch_rejected = False
    except bstp.BstpError:
        mismatch_rejected = True
    check("DEVICE_INFO count mismatch rejected", mismatch_rejected)

    try:
        bstp.DeviceInfo.decode(struct.pack(bstp.DEVICE_INFO_HDR_FMT, 1, 1, 0) +
                               b"\x05\x10\x00")
        truncated_rejected = False
    except bstp.BstpError:
        truncated_rejected = True
    check("DEVICE_INFO truncated descriptor rejected", truncated_rejected)

    caps = DeviceCapabilities("device", True, back)
    check("caps present endpoint", caps.is_present(0) and not caps.is_present(1))
    check("caps only present channels", caps.available_channels == [0])
    check("caps can_tx present", caps.can_tx(0))
    check("caps rejects absent", not caps.can_tx(1) and
          not caps.can_configure(1))
    check("caps power policy text", caps.power_policy_text == "免深睡")
    legacy_policy = DeviceCapabilities("legacy", False,
                                       bstp.DeviceInfo()).power_policy_text
    check("caps missing power policy", legacy_policy == "电源策略未知")

    legacy = DeviceCapabilities("legacy", False, back)
    check("legacy enables CAN-FD 1", legacy.is_present(0) and legacy.can_tx(0))
    check("legacy rejects other endpoints", not legacy.is_present(1))
    unknown = DeviceCapabilities()
    check("unknown profile disables TX", not unknown.can_tx(0) and
          unknown.available_channels == [])


def test_project_errors():
    print("project error inputs / v2 migration")
    import tempfile
    from BusSpyTool.core.project import Project, PROJECT_VERSION

    with tempfile.TemporaryDirectory() as tmp:
        bad = os.path.join(tmp, "bad.bsp")
        with open(bad, "w", encoding="utf-8") as handle:
            handle.write("{not json")
        try:
            Project.load(bad)
            bad_json_rejected = False
        except ValueError:
            bad_json_rejected = True
        check("project non-JSON rejected", bad_json_rejected)

        wrong_top = os.path.join(tmp, "list.bsp")
        with open(wrong_top, "w", encoding="utf-8") as handle:
            handle.write("[]")
        try:
            Project.load(wrong_top)
            wrong_top_rejected = False
        except ValueError:
            wrong_top_rejected = True
        check("project wrong top-level rejected", wrong_top_rejected)

        older = os.path.join(tmp, "v1.bsp")
        with open(older, "w", encoding="utf-8") as handle:
            json.dump({"version": 1, "name": "旧工程"}, handle)
        project = Project.load(older)
        check("project v1 migrates", project.name == "旧工程" and
              project.hardware == {})
        project.path = os.path.join(tmp, "v2.bsp")
        project.hardware = {"profile": "BSP-HW-0.2.0",
                            "endpoints": [0]}
        check("project v2 save", project.save())
        with open(project.path, encoding="utf-8") as handle:
            saved = json.load(handle)
        check("project v2 version", saved["version"] == PROJECT_VERSION)
        reopened = Project.load(project.path)
        check("project hardware round-trip",
              reopened.hardware.get("profile") == "BSP-HW-0.2.0" and
              reopened.hardware.get("endpoints") == [0])

        future = os.path.join(tmp, "future.bsp")
        with open(future, "w", encoding="utf-8") as handle:
            json.dump({"version": PROJECT_VERSION + 1, "name": "future"},
                      handle)
        check("project higher version still opens",
              Project.load(future).name == "future")


class _RecordingTransport:
    """No I/O: tests can interleave replies independently of request order."""
    description = "selftest"

    def __init__(self):
        self.packets = []
        self.condition = threading.Condition()
        self.on_send = None
        self.send_ok = True

    def send(self, packet):
        with self.condition:
            self.packets.append(packet)
            self.condition.notify_all()
        if self.on_send is not None:
            self.on_send(packet)
        return self.send_ok

    def wait_packets(self, count):
        with self.condition:
            return self.condition.wait_for(lambda: len(self.packets) >= count, 1.0)

    def close(self):
        pass


def _dual_device():
    from BusSpyTool.core.device import Device, DeviceCapabilities
    from BusSpyTool.core.mock import MockDevice
    transport = _RecordingTransport()
    device = Device(transport)
    device.capabilities = DeviceCapabilities("device", True, MockDevice._make_device_info())
    return device, transport


def _ack_payload(channel=0, arb=500):
    payload = bytearray(struct.pack(bstp.CFG_ACK_FMT, 0, 0, 0, 80, arb, 2000, -1))
    payload[13] = channel
    return bytes(payload)


def test_downlink_payload_limits():
    print("downlink payload limits / cyclic clear batching")
    device, transport = _dual_device()
    before = len(transport.packets)
    check("send rejects payloads above the firmware limit",
          not device._send(Packet(MsgType.TX_FRAME, payload=bytes(
              bstp.DEVICE_MAX_PAYLOAD + 1))))
    check("rejected downlink packet never reaches the transport",
          len(transport.packets) == before)

    slots = [device.add_cyc(Frame(0x300 + index, data=b"\x00", chn=0), 100_000)
             for index in range(65)]
    check("65 cyclic slots accepted", all(slot >= 0 for slot in slots))
    before = len(transport.packets)
    check("clear_cyc accepts 65 slots", device.clear_cyc(channel=0))
    deletes = transport.packets[before:]
    check("65 cyclic deletes split into five packets", len(deletes) == 5,
          str(len(deletes)))
    check("all cyclic delete packets fit the firmware limit",
          all(packet.msg_type == MsgType.CYC_SET and
              0 < len(packet.payload) <= bstp.DEVICE_MAX_PAYLOAD
              for packet in deletes),
          str([len(packet.payload) for packet in deletes]))
    record_size = bstp.CYC_HDR_SIZE + Frame(0x300, data=b"\x00", chn=0).wire_size
    records = []
    for packet in deletes:
        records.extend(packet.payload[offset:offset + record_size]
                       for offset in range(0, len(packet.payload), record_size))
    decoded = [struct.unpack_from(bstp.CYC_FMT, record, 0) for record in records]
    check("cyclic delete packet preserves all slot IDs",
          sorted(fields[1] for fields in decoded) == slots)
    check("cyclic delete packet marks every slot for deletion",
          all(fields[0] == 0 and fields[5] == bstp.CycOp.DELETE
              for fields in decoded))
    check("clear_cyc removes host slots only after successful send",
          not device.cyc_slots)


def test_dual_protocol():
    print("dual MCP wire compatibility")
    stat = Stat(channel=3, clock_valid=True, rx_frames=123, rx_fd=91)
    payload = stat.encode()
    check("dual STAT is exactly 77 bytes", len(payload) == 77)
    check("STAT channel and clock appended without shifting legacy fields",
          payload[75:] == b"\x03\x01" and Stat.decode(payload).rx_fd == 91)
    check("dual STAT round-trip", Stat.decode(payload).channel == 3 and
          Stat.decode(payload).clock_valid)
    for length in (43, 75):
        old = Stat.decode(payload[:length])
        check(f"legacy {length}-byte STAT is channel 0 with unknown clock",
              old.channel == 0 and not old.clock_valid and old.rx_frames == 123)
    marker_only = Stat.decode(payload[:76])
    check("76-byte STAT marker does not imply clock validity",
          marker_only.channel == 3 and not marker_only.clock_valid)
    check("empty STAT request remains endpoint 0", bstp.stat_packet().payload == b"")
    check("second STAT request is one byte", bstp.stat_packet(3).payload == b"\x03")
    info = bstp.CfgInfo(channel=3, arb_kbps=250, reserved=0x12345600)
    encoded = info.encode()
    check("CFG_INFO channel occupies reserved byte 28",
          len(encoded) == 32 and encoded[28] == 3 and
          encoded[29:] == bytes.fromhex("56 34 12"))
    check("CFG_INFO channel round-trip", bstp.CfgInfo.decode(encoded).channel == 3)
    check("CFG_ACK channel occupies reserved byte 13",
          bstp.ConfigAck.decode(_ack_payload(3)).channel == 3)
    check("legacy CFG replies default to endpoint 0",
          bstp.ConfigAck.decode(_ack_payload()).channel == 0 and
          bstp.CfgInfo.decode(bstp.CfgInfo().encode()).channel == 0)
    for command in (bstp.Ctrl.BUS_ON, bstp.Ctrl.BUS_OFF, bstp.Ctrl.RESET):
        check(f"CTRL {command} targets endpoint 3",
              struct.unpack("<BBH", bstp.ctrl_packet(command, 7, channel=3).payload)
              == (command, 3, 7))
    for command in (bstp.Ctrl.WIFI_ON, bstp.Ctrl.WIFI_POWER, bstp.Ctrl.DOWNLOAD):
        check(f"global CTRL {command} ignores channel",
              bstp.ctrl_packet(command, channel=3).payload[1] == 0)
    entry = bstp.E2EEntry(data_id=0x123)
    check("E2E header selects table without changing records",
          bstp.e2e_packet([entry], channel=3).payload == b"\x01\x03\x00\x00" + entry.encode())


def test_dual_device_state():
    print("dual endpoint stats / counters / filters / cycles")
    device, transport = _dual_device()
    seen = []
    device.add_stat_listener(seen.append)
    device.selected_channel = 3
    for ch, uptime, rx, tx in ((0, 1_000_000, 10, 5), (3, 10_000_000, 100, 40),
                               (0, 2_000_000, 30, 11), (3, 12_000_000, 300, 80)):
        device._dispatch(Packet(MsgType.STAT, payload=Stat(
            channel=ch, uptime_us=uptime, rx_frames=rx, tx_frames=tx).encode()))
    check("stat compatibility view is always CAN-FD 1",
          device.stat.channel == 0 and device.stat.rx_frames == 30)
    check("interleaved rate baselines are independent",
          device.rates_by_channel == {0: (20.0, 6.0), 3: (100.0, 20.0)} and
          (device.rx_fps, device.tx_fps) == (20.0, 6.0))
    check("each STAT invokes listeners exactly once",
          [stat.channel for stat in seen] == [0, 3, 0, 3])
    device._poll_stats()
    check("poll includes both present CAN endpoints",
          [packet.payload for packet in transport.packets] == [b"", b"\x03"])
    device._tx_echo_capable = True
    frames = [Frame(0x123, chn=0), Frame(0x123, chn=3), Frame(0x124, chn=3, tx=True)]
    device._dispatch(Packet(MsgType.RX_FRAME, payload=b"".join(frame.encode() for frame in frames)))
    check("host counters separate channels and TX echoes",
          device.channel_counters[0].rx_frames == 1 and
          device.channel_counters[3].rx_frames == 1 and
          device.channel_counters[3].tx_frames == 1 and device.counters.rx_frames == 2)
    entries = [bstp.FilterEntry(0x123, 0x7FF)]
    device.set_filters(entries, bstp.FilterTarget.SOFTWARE, channel=0)
    device.set_filters([bstp.FilterEntry(0x456, 0x7FF)], bstp.FilterTarget.SOFTWARE, channel=3)
    check("software filters use frame endpoint",
          device._passes_filter(Frame(0x123, chn=0)) and
          not device._passes_filter(Frame(0x123, chn=3)))
    device.clear_software_filters(channel=0)
    check("software clear leaves other table intact",
          device._passes_filter(Frame(0x999, chn=0)) and
          not device._passes_filter(Frame(0x123, chn=3)))
    device.set_filters([], bstp.FilterTarget.SOFTWARE, bstp.FilterAction.CLEAR, channel=3)
    check("FILTER clear encodes target endpoint", transport.packets[-1].payload == b"\x02\x01\x00\x03")
    device._wait_frames.clear()
    device._wait_id = 0x123
    device._wait_channel = 3
    device._wait_event.clear()
    device._buffer_wait_frame(Frame(0x123, chn=0))
    check("wait ignores matching ID on wrong channel", not device._wait_event.is_set())
    device._buffer_wait_frame(Frame(0x123, chn=3))
    check("wait accepts matching ID on requested channel",
          device._wait_event.is_set() and device._wait_frames[0].chn == 3)
    slot0 = device.add_cyc(Frame(0x123, chn=0), 1000)
    slot3 = device.add_cyc(Frame(0x123, chn=3), 2000)
    sent = len(transport.packets)
    check("cyclic replacement cannot move between controllers",
          not device.update_cyc(slot0, Frame(0x123, chn=3)) and
          not device.update_cyc(slot0, Frame(0x123, chn=1)) and
          len(transport.packets) == sent and device._cyc_slots[slot0].frame.chn == 0)
    check("same-channel cyclic update succeeds",
          device.update_cyc(slot3, Frame(0x456, chn=3)))
    device.clear_cyc(channel=0)
    check("clear_cyc channel keeps other slots", list(device._cyc_slots) == [slot3])
    check("clear_cyc defaults to all", device.clear_cyc() and not device.cyc_slots)
    cycle0 = device.add_cyc(Frame(0x111, chn=0), 1000)
    cycle3 = device.add_cyc(Frame(0x222, chn=3), 1000)
    device._last_rx_seq = 50
    device.reset(channel=3)
    request = transport.packets[-1]
    device._dispatch(Packet(MsgType.CTRL_ACK, (request.seq + 1) & 0xFFFF,
                            payload=bytes((bstp.Ctrl.RESET, 0))))
    check("wrong-sequence reset ACK leaves state untouched",
          device.channel_counters[3].rx_frames == 1)
    device._dispatch(Packet(MsgType.CTRL_ACK, request.seq,
                            payload=bytes((bstp.Ctrl.BUS_OFF, 0))))
    check("wrong-command CTRL_ACK leaves reset pending", request.seq in device._pending)
    device._dispatch(Packet(MsgType.CTRL_ACK, request.seq,
                            payload=bytes((bstp.Ctrl.RESET, 0))))
    check("reset clears only requested endpoint",
          device.channel_counters[3].rx_frames == 0 and
          device.channel_counters[0].rx_frames == 1 and
          device.stats_by_channel[3].rx_frames == 0 and device.stat.rx_frames == 30 and
          device.rates_by_channel[3] == (0.0, 0.0) and device.rx_fps == 20.0)
    check("reset removes only its cyclic slots",
          cycle0 in device._cyc_slots and cycle3 not in device._cyc_slots)
    check("dual reset keeps global packet sequence baseline", device._last_rx_seq == 50)


def test_reset_to_baseline():
    print("baseline reset restores a clean test state")
    device, transport = _dual_device()
    device.connected = True
    configs = {
        0: bstp.CfgInfo(channel=0, ctrl_type=bstp.CtrlType.NON_ISO_FD,
                        ctrl_mode=bstp.CtrlMode.LISTEN_ONLY, timing_mode=1,
                        sample_point=75, arb_kbps=250, data_kbps=1000,
                        arb_nbcfg=0x1234, data_nbcfg=0x5678, filter_count=2),
        3: bstp.CfgInfo(channel=3, ctrl_type=bstp.CtrlType.ISO_FD,
                        ctrl_mode=bstp.CtrlMode.LOOPBACK, timing_mode=0,
                        sample_point=80, arb_kbps=500, data_kbps=2000,
                        filter_count=1),
    }
    queue_depth = 0
    stat_uptime = 500_000

    def reply(packet):
        nonlocal stat_uptime
        if packet.msg_type == MsgType.CTRL:
            command = packet.payload[0]
            channel = packet.payload[1]
            if command == bstp.Ctrl.RESET:
                configs[channel].filter_count = 0
            device._dispatch(Packet(
                MsgType.CTRL_ACK, packet.seq,
                payload=bytes((command, 0))))
        elif packet.msg_type == MsgType.CFG_GET:
            channel = packet.payload[0]
            device._dispatch(Packet(
                MsgType.CFG_INFO, packet.seq,
                payload=configs[channel].encode()))
        elif packet.msg_type == MsgType.CFG_SET:
            payload = packet.payload
            channel = payload[0]
            (ctrl_type, ctrl_mode, timing_mode, opt_flags,
             arb_nbcfg, data_nbcfg, _reserved) = struct.unpack_from(
                 bstp.CFG_EXT_FMT, payload, 16)
            configs[channel] = bstp.CfgInfo(
                channel=channel, ctrl_type=ctrl_type, ctrl_mode=ctrl_mode,
                timing_mode=timing_mode, sample_point=payload[3],
                tdc_mode=payload[1],
                tdc_offset=struct.unpack_from("<b", payload, 2)[0],
                filter_count=0, opt_flags=opt_flags,
                arb_kbps=struct.unpack_from("<I", payload, 4)[0],
                data_kbps=struct.unpack_from("<I", payload, 8)[0],
                arb_nbcfg=arb_nbcfg, data_nbcfg=data_nbcfg)
            device._dispatch(Packet(MsgType.CFG_ACK, packet.seq,
                                    payload=_ack_payload(channel)))
        elif packet.msg_type == MsgType.STAT:
            channel = packet.payload[0] if packet.payload else 0
            stat_uptime += 500_000
            stat = Stat(channel=channel, uptime_us=stat_uptime,
                        wifi_up=False, tx_echo_drop=0, rx_queue_drop=0,
                        rx_queue_depth=queue_depth, tx_echo_queue_depth=0,
                        rx_overflow=0)
            device._dispatch(Packet(MsgType.STAT, packet.seq,
                                    payload=stat.encode()))

    transport.on_send = reply
    device.add_cyc(Frame(0x111, chn=0), 1000)
    device.add_cyc(Frame(0x222, chn=3), 1000)
    device.set_filters([bstp.FilterEntry(0x111, 0x7FF)],
                       bstp.FilterTarget.SOFTWARE, channel=0)
    device.set_filters([bstp.FilterEntry(0x222, 0x7FF)],
                       bstp.FilterTarget.SOFTWARE, channel=3)
    device.stats_by_channel[0] = Stat(channel=0, uptime_us=100_000,
                                      rx_frames=10, cyc_slots_active=1)
    device.stats_by_channel[3] = Stat(channel=3, uptime_us=100_000,
                                      rx_frames=20, cyc_slots_active=1)

    check("baseline reset succeeds", device.reset_to_baseline(timeout=0.2))
    check("baseline reset removes all host cyclic slots", not device._cyc_slots)
    check("baseline reset clears software filters", not device._sw_filters)
    check("baseline reset preserves channel 0 timing",
          configs[0].arb_kbps == 250 and configs[0].data_kbps == 1000 and
          configs[0].sample_point == 75 and configs[0].timing_mode == 1 and
          configs[0].arb_nbcfg == 0x1234 and configs[0].data_nbcfg == 0x5678)
    check("baseline reset preserves channel 3 timing",
          configs[3].arb_kbps == 500 and configs[3].data_kbps == 2000 and
          configs[3].sample_point == 80)
    check("baseline reset forces Normal on both endpoints",
          configs[0].ctrl_mode == bstp.CtrlMode.NORMAL and
          configs[3].ctrl_mode == bstp.CtrlMode.NORMAL)
    check("baseline reset verifies empty queues",
          all(device.stats_by_channel[channel].rx_queue_depth == 0 and
              device.stats_by_channel[channel].tx_echo_queue_depth == 0
              for channel in (0, 3)))
    commands = [packet.payload[0] for packet in transport.packets
                if packet.msg_type == MsgType.CTRL]
    check("baseline reset goes offline before verification and online after",
          commands == [bstp.Ctrl.BUS_OFF, bstp.Ctrl.RESET, bstp.Ctrl.BUS_OFF,
                       bstp.Ctrl.BUS_OFF, bstp.Ctrl.RESET, bstp.Ctrl.BUS_OFF,
                       bstp.Ctrl.WIFI_OFF, bstp.Ctrl.BUS_ON, bstp.Ctrl.BUS_ON])
    filter_packets = [packet.payload for packet in transport.packets
                      if packet.msg_type == MsgType.FILTER_SET]
    check("baseline reset clears hardware filters on both endpoints",
          b"\x02\x00\x00\x00" in filter_packets and
          b"\x02\x00\x00\x03" in filter_packets)

    transport.packets.clear()
    queue_depth = 1
    check("baseline reset rejects non-empty queues",
          not device.reset_to_baseline(timeout=0.05))
    device.connected = False


def test_dual_gating():
    print("absent / unknown / legacy endpoint gates")
    from BusSpyTool.core.device import DeviceCapabilities
    device, transport = _dual_device()
    check("dual manifest has exactly endpoints 0 and 3",
          device.capabilities.available_channels == [0, 3])
    for source, channels in (("device", (1, 2, 4, 5, 99)), ("unknown", (0, 3))):
        if source == "unknown":
            device.capabilities = DeviceCapabilities()
        for channel in channels:
            before = len(transport.packets)
            config = bstp.CanFdConfig(channel=channel)
            blocked = (
                not device.send_frame(Frame(1, chn=channel)) and
                device.add_cyc(Frame(1, chn=channel), 1000) == -1 and
                device.set_config(config, timeout=0) is None and
                device.get_config(channel, timeout=0) is None and
                device.calibrate_tdc(config, timeout=0) is None and
                not device.set_filter(1, channel, bstp.FilterAction.ADD) and
                not device.clear_filters(channel) and
                not device.set_filters([], channel=channel) and
                not device.clear_software_filters(channel) and
                not device.upload_e2e([], channel=channel) and
                not device.bus_on(channel) and not device.bus_off(channel) and
                not device.reset(channel))
            check(f"{source} endpoint {channel} cannot mutate or configure",
                  blocked and len(transport.packets) == before)
    check("unknown still permits channel-0 diagnostics only",
          device.request_stat(0) and not device.request_stat(3))
    def ack_wifi(packet):
        if (packet.msg_type == MsgType.CTRL and
                packet.payload[0] == bstp.Ctrl.WIFI_OFF):
            device._dispatch(Packet(MsgType.CTRL_ACK, packet.seq,
                                    payload=bytes((bstp.Ctrl.WIFI_OFF, 0))))
    transport.on_send = ack_wifi
    check("global Wi-Fi controls do not require a CAN endpoint", device.set_wifi_enabled(False))
    transport.on_send = None
    device.capabilities = device._legacy_capabilities()
    check("legacy only transmits endpoint 0",
          device.send_frame(Frame(1, chn=0)) and not device.send_frame(Frame(1, chn=3)))
    before = len(transport.packets)
    device._poll_stats()
    check("legacy polls only original empty STAT",
          len(transport.packets) == before + 1 and transport.packets[-1].payload == b"")


def test_dual_reply_correlation():
    print("interleaved configuration reply correlation")
    device, transport = _dual_device()
    infos, acks, results = [], [], {}
    device.add_cfg_info_listener(infos.append)
    device.add_config_listener(acks.append)
    threads = [threading.Thread(target=lambda ch=channel: results.update(
        {ch: device.get_config(ch, timeout=2.0)})) for channel in (0, 3)]
    for thread in threads:
        thread.start()
    ready = transport.wait_packets(2)
    check("both config reads can be in flight", ready)
    if ready:
        requests = {packet.payload[0]: packet for packet in transport.packets}
        p0, p3 = requests[0], requests[3]
        device._dispatch(Packet(MsgType.CFG_ACK, p0.seq, payload=_ack_payload()))
        device._dispatch(Packet(MsgType.CFG_INFO, 0x8000, payload=bstp.CfgInfo().encode()))
        check("wrong kind/sequence never signal config waiters",
              not device._pending[p0.seq].event.is_set() and not infos and not acks)
        # Channel marker deliberately zero: request correlation also supports
        # older firmware that leaves the reserved byte unchanged.
        reply3 = Packet(MsgType.CFG_INFO, p3.seq,
                        payload=bstp.CfgInfo(arb_kbps=250).encode())
        device._dispatch(reply3)
        device._dispatch(reply3)
        device._dispatch(Packet(MsgType.CFG_INFO, p0.seq,
                                payload=bstp.CfgInfo(arb_kbps=500).encode()))
    for thread in threads:
        thread.join(timeout=3.0)
    check("reversed config replies retain request channel",
          results.get(0) is not None and results.get(3) is not None and
          results[0].channel == 0 and results[0].arb_kbps == 500 and
          results[3].channel == 3 and results[3].arb_kbps == 250)
    check("config listeners fire once per request, not duplicate/stale replies",
          [info.channel for info in infos] == [3, 0])
    check("config compatibility view stays endpoint 0",
          device.cfg_info is not None and device.cfg_info.channel == 0)
    transport.packets.clear()
    results.clear()
    threads = [
        threading.Thread(target=lambda: results.update(
            {0: device.set_config(bstp.CanFdConfig(channel=0), timeout=2.0)})),
        threading.Thread(target=lambda: results.update(
            {3: device.calibrate_tdc(bstp.CanFdConfig(channel=3), timeout=2.0)})),
    ]
    for thread in threads:
        thread.start()
    ready = transport.wait_packets(2)
    check("set and calibration can be pending independently", ready)
    if ready:
        requests = {packet.payload[0]: packet for packet in transport.packets}
        for channel, arb in ((3, 250), (0, 500)):
            reply = Packet(MsgType.CFG_ACK, requests[channel].seq,
                           payload=_ack_payload(0, arb))
            device._dispatch(reply)
            device._dispatch(reply)
    for thread in threads:
        thread.join(timeout=3.0)
    check("set/calibration replies do not cross channels",
          results.get(0) is not None and results.get(3) is not None and
          results[0].channel == 0 and results[3].channel == 3 and
          results[3].arb_kbps == 250)
    check("ACK listeners preserve exactly-once callback count",
          [ack.channel for ack in acks] == [3, 0])
    check("timed-out config request returns None", device.get_config(3, timeout=0) is None)
    late = transport.packets[-1]
    device._dispatch(Packet(MsgType.CFG_INFO, late.seq, payload=bstp.CfgInfo(channel=3).encode()))
    check("late reply cannot overwrite channel cache or notify listeners",
          len(infos) == 2 and device.configs_by_channel.get(3).arb_kbps == 250 and
          not device._pending and not device._reserved_seqs)


def test_reconnect_pending_isolation():
    print("disconnect / reconnect pending reply isolation")
    device, transport = _dual_device()
    device.connected = True
    infos, results = [], {}
    device.add_cfg_info_listener(infos.append)
    worker = threading.Thread(target=lambda: results.update(
        {0: device.get_config(3, timeout=2.0)}))
    worker.start()
    ready = transport.wait_packets(1)
    old_cfg_seq = transport.packets[-1].seq if ready else -1
    device.disconnect()
    worker.join(timeout=3.0)
    check("disconnect wakes pending config waiter", results.get(0) is None)
    check("disconnect retires old sequences until reply expiry",
          old_cfg_seq in device._stale_seqs and
          old_cfg_seq in device._reserved_seqs and not device._pending)

    device._connection_generation += 1
    transport.packets.clear()
    worker = threading.Thread(target=lambda: results.update(
        {1: device.get_config(3, timeout=2.0)}))
    worker.start()
    ready = transport.wait_packets(1)
    new_cfg_seq = transport.packets[-1].seq if ready else -1
    check("reconnect cannot reuse an outstanding old sequence",
          ready and new_cfg_seq != old_cfg_seq)
    device._dispatch(Packet(MsgType.CFG_INFO, old_cfg_seq,
                            payload=bstp.CfgInfo(channel=3, arb_kbps=250).encode()))
    pending = device._pending.get(new_cfg_seq)
    check("late old config reply cannot complete new session",
          pending is not None and not pending.event.is_set() and not infos)
    device._dispatch(Packet(MsgType.CFG_INFO, new_cfg_seq,
                            payload=bstp.CfgInfo(channel=3, arb_kbps=500).encode()))
    worker.join(timeout=3.0)
    check("new session accepts its own config reply",
          results.get(1) is not None and results[1].arb_kbps == 500 and
          [info.arb_kbps for info in infos] == [500])

    tx_results = {}
    before = len(transport.packets)
    worker = threading.Thread(target=lambda: tx_results.update(
        {0: device.send_frame(Frame(0x123, chn=3), sync=True, timeout=2.0)}))
    worker.start()
    ready = transport.wait_packets(before + 1)
    old_tx_seq = transport.packets[-1].seq if ready else -1
    device.disconnect()
    worker.join(timeout=3.0)
    check("disconnect wakes pending synchronous TX", tx_results.get(0) is False)

    device._connection_generation += 1
    transport.packets.clear()
    worker = threading.Thread(target=lambda: tx_results.update(
        {1: device.send_frame(Frame(0x123, chn=3), sync=True, timeout=2.0)}))
    worker.start()
    ready = transport.wait_packets(1)
    new_tx_seq = transport.packets[-1].seq if ready else -1
    check("reconnect reserves a different TX sequence",
          ready and new_tx_seq != old_tx_seq)
    ack = struct.pack("<BBHII", 1, 0, 0, 0xFFFFFFFF, 0)
    device._dispatch(Packet(MsgType.TX_ACK, old_tx_seq, payload=ack))
    pending = device._pending.get(new_tx_seq)
    check("late old TX ACK cannot complete new session",
          pending is not None and not pending.event.is_set())
    device._dispatch(Packet(MsgType.TX_ACK, new_tx_seq, payload=ack))
    worker.join(timeout=3.0)
    check("new session accepts its own TX ACK", tx_results.get(1) is True)
    device.connected = True
    device.disconnect()


def test_tx_sequence_reservations():
    print("TX batch sequence reservations")
    device, transport = _dual_device()
    device._seq = 0xFFFE
    held_seq, held = device._new_pending(MsgType.CFG_INFO, 3)
    device._seq = 0xFFFE
    interleaved = []

    def reply(packet):
        if not interleaved:
            interleaved.append(device._new_pending(MsgType.CFG_ACK, 0)[0])
        device._dispatch(Packet(MsgType.CFG_INFO, packet.seq, payload=bstp.CfgInfo().encode()))
        device._dispatch(Packet(MsgType.TX_ACK, packet.seq,
                                payload=struct.pack("<BBHII", len(packet.frames()), 0, 0, 0xFFFFFFFF, 0)))

    transport.on_send = reply
    frames = [Frame(0x123, bytes(8), chn=3) for _ in range(200)]
    check("multi-packet synchronous TX succeeds", device.send_frames(frames, sync=True))
    seqs = [packet.seq for packet in transport.packets]
    check("batch sequences wrap, remain unique and skip existing reservations",
          len(seqs) > 1 and len(seqs) == len(set(seqs)) and
          seqs[0] == 0 and held_seq not in seqs and interleaved[0] not in seqs)
    check("TX replies cannot satisfy config requests", not held.event.is_set())
    check("synchronous legacy TX accounting is per channel",
          device.counters.tx_frames == 200 and device.channel_counters[3].tx_frames == 200)
    device._release_seq(held_seq)
    device._release_seq(interleaved[0])
    check("completed batch reservations released", not device._reserved_seqs)
    transport.on_send = None
    check("timed-out TX releases reservations",
          not device.send_frame(Frame(1), sync=True, timeout=0) and not device._reserved_seqs)
    transport.send_ok = False
    check("failed send releases reservations",
          not device.send_frame(Frame(1), sync=True) and not device._reserved_seqs)


def test_dual_mock_and_cli():
    print("dual mock isolation / CLI channel arguments")
    from BusSpyTool.core.mock import MockDevice
    from BusSpyTool.cli import build_parser
    mock = MockDevice(frame_rate=0)
    infos, acks, received = [], [], []
    mock.add_cfg_info_listener(infos.append)
    mock.add_config_listener(acks.append)
    mock.add_listener(received.extend)
    mock.set_config(bstp.CanFdConfig(channel=3, arb_kbps=250, data_kbps=1000))
    check("mock configuration readbacks are independent",
          mock.get_config(0).arb_kbps == 500 and mock.get_config(3).arb_kbps == 250)
    mock.calibrate_tdc(bstp.CanFdConfig(channel=3, arb_kbps=250))
    check("mock configuration listeners carry channel exactly once",
          [ack.channel for ack in acks] == [3, 3] and [info.channel for info in infos] == [0, 3])
    frames = [Frame(0x123, chn=0), Frame(0x123, chn=3), Frame(0x123, chn=1)]
    mock._deliver_frames(frames)
    check("mock rejects data from absent classic endpoint", [frame.chn for frame in received] == [0, 3])
    mock.bus_off(3)
    received.clear()
    mock._deliver_frames(frames)
    check("bus-off affects only selected mock endpoint", [frame.chn for frame in received] == [0])
    check("bus state never changes static presence", mock.capabilities.available_channels == [0, 3])
    mock.bus_on(3)
    mock.reset(3)
    check("mock reset preserves other endpoint counters",
          mock.channel_counters[0].rx_frames == 2 and mock.channel_counters[3].rx_frames == 0)
    reset_stat = mock.stats_by_channel[3]
    check("mock reset preserves zero-valued queue diagnostics",
          (reset_stat.tx_echo_drop, reset_stat.rx_queue_drop,
           reset_stat.rx_queue_depth, reset_stat.tx_echo_queue_depth,
           reset_stat.rx_overflow) == (0, 0, 0, 0, 0))
    reset_slot0 = mock.add_cyc(Frame(0x111, chn=0), 1000)
    reset_slot3 = mock.add_cyc(Frame(0x222, chn=3), 1000)
    mock.pause_cyc(reset_slot3)
    mock.reset(3)
    check("mock reset clears only its active and paused cyclic slots",
          reset_slot0 in mock._cyc_slots and reset_slot3 not in mock._cyc_slots and
          reset_slot3 not in mock._paused and mock._fw_stats[3].cyc_slots_active == 0)
    mock.clear_cyc()
    mock.set_filters([bstp.FilterEntry(0x456, 0x7FF)], channel=3)
    received.clear()
    mock._deliver_frames(frames)
    check("mock hardware filter table is per endpoint", [frame.chn for frame in received] == [0])
    mock.clear_filters(0)
    check("clearing other hardware table does not change endpoint 3",
          mock.get_config(3).filter_count == 1)
    mock.set_filter(0x456, 3, bstp.FilterAction.DELETE)
    check("single-ID delete selects the requested mock table",
          mock.get_config(3).filter_count == 0)
    mock.clear_filters(3)
    mock.set_filters([bstp.FilterEntry(0x456, 0x7FF)], bstp.FilterTarget.SOFTWARE, channel=0)
    received.clear()
    mock._deliver_frames(frames)
    check("mock software filtering is per endpoint", [frame.chn for frame in received] == [3])
    mock.upload_e2e([bstp.E2EEntry(data_id=1)], channel=0)
    mock.upload_e2e([bstp.E2EEntry(data_id=2)], channel=3)
    mock.upload_e2e([], channel=0)
    check("mock E2E tables are isolated", mock._e2e_tables[0] == [] and
          mock._e2e_tables[3] == [bstp.E2EEntry(data_id=2).encode()])
    slot0 = mock.add_cyc(Frame(1, chn=0), 1000)
    slot3 = mock.add_cyc(Frame(1, chn=3), 1000)
    mock.pause_cyc(slot3)
    mock.clear_cyc(channel=0)
    check("mock cycles and pause state are isolated",
          slot0 not in mock._cyc_slots and slot3 in mock._cyc_slots and slot3 in mock._paused)
    check("mock cyclic update cannot reroute channel", not mock.update_cyc(slot3, Frame(1, chn=0)))
    mock.request_stat(0)
    mock.request_stat(3)
    check("mock stats retain both channel identities and clock health",
          mock.stat.channel == 0 and mock.stats_by_channel[3].channel == 3 and
          mock.stats_by_channel[3].clock_valid)
    mock._fw_stats[3].clock_valid = False
    mock._fw_stats[3].err_state = bstp.ErrState.DEVICE_MISSING
    mock.request_stat(3)
    check("missing controller health does not erase physical SKU",
          mock.capabilities.is_present(3) and not mock.stats_by_channel[3].clock_valid)
    legacy = MockDevice(capability_mode="legacy")
    check("legacy mock still exposes only endpoint 0",
          legacy.capabilities.available_channels == [0] and not legacy.send_frame(Frame(1, chn=3)))
    unknown = MockDevice(capability_mode="unknown")
    check("unknown mock exposes no public manifest and keeps mutation gates closed",
          unknown.device_info is None and unknown.capabilities.source == "unknown" and
          unknown.capabilities.available_channels == [] and
          not unknown.send_frame(Frame(1, chn=0)) and not unknown.get_config(0))
    parser = build_parser()
    for command in ("stat", "monitor", "wait"):
        check(f"CLI {command} --channel", parser.parse_args([command, "--channel", "3"]).channel == 3)
    check("CLI bus command targets endpoint", parser.parse_args(["bus", "off", "--channel", "3"]).channel == 3)
    check("CLI baseline reset command is wired",
          parser.parse_args(["reset-baseline"]).func.__name__ ==
          "cmd_reset_baseline")
    check("CLI default channels preserve compatibility",
          parser.parse_args(["stat"]).channel == 0 and
          parser.parse_args(["wait"]).channel is None and
          parser.parse_args(["monitor"]).channel is None)


def test_cli_monitor_limit():
    print("CLI monitor limit / concurrent batches")
    import io
    from contextlib import redirect_stdout
    from unittest.mock import patch
    from BusSpyTool import cli
    from BusSpyTool.core.mock import MockDevice

    class BatchDevice(MockDevice):
        def add_listener(self, callback):
            self.callback = callback

        def connect(self):
            self.callback([Frame(0x200 + i, chn=3) for i in range(12)])
            batches = [
                [Frame(0x100 + i, chn=channel) for i in range(12)]
                for channel in (0, 0, 3)]
            workers = [threading.Thread(target=self.callback, args=(batch,))
                       for batch in batches]
            for worker in workers:
                worker.start()
            for worker in workers:
                worker.join()
            return True

        def disconnect(self):
            self.callback([Frame(0x777, chn=0)])

    for channel in (None, 0):
        args = cli.build_parser().parse_args(["monitor", "--limit", "10"])
        args.channel = channel
        output = io.StringIO()
        with patch.object(cli, "_build_device", return_value=BatchDevice()), \
                redirect_stdout(output):
            result = cli.cmd_monitor(args)
        lines = output.getvalue().splitlines()
        frames = [line for line in lines if "  chn" in line]
        check(f"CLI limit caps concurrent batches (channel={channel})",
              result == 0 and len(frames) == 10 and lines[-1] == "共收到 10 帧")
        check(f"CLI late callbacks cannot change summary (channel={channel})",
              all("777" not in line for line in frames))
        if channel is not None:
            check("CLI channel filter is applied before the limit",
                  all("chn0" in line for line in frames))


def main():
    print("=" * 56)
    print("BusSpyTool core selftest")
    print("=" * 56)
    for test in (test_header, test_channel_ids, test_dlc, test_frame, test_batch, test_stat,
                 test_cyc, test_serial_resync, test_filter_and_ctrl,
                 test_device_seq_and_ctrl, test_boundaries_and_channel_db,
                 test_trace_and_database_ownership, test_arxml_network,
                 test_dbc_alignment,
                 test_native_dbc, test_native_arxml,
                 test_e2e, test_e2e_standard, test_protocol_extensions,
                 test_device_info, test_downlink_payload_limits, test_dual_protocol,
                 test_dual_device_state,
                 test_reset_to_baseline, test_dual_gating, test_dual_reply_correlation,
                 test_reconnect_pending_isolation,
                 test_tx_sequence_reservations, test_dual_mock_and_cli,
                 test_cli_monitor_limit, test_project_errors,
                 test_project, test_mock_device):
        test()
    print("=" * 56)
    if _failures:
        print(f"FAILED: {len(_failures)} check(s)")
        for name in _failures:
            print(f"  - {name}")
        return 1
    print("all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
