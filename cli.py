#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :cli.py
@Description  :命令行模式 —— 无界面收发

**只 import core，绝不 import ui**：无 X 的机器上 import tkinter 就会失败，
而台架机 / SSH 环境正是这个模式的主要用途。

子命令：
    ports     列出可能的 ESP32 串口
    monitor   实时打印帧流
    send      发单帧
    cyc       周期发送（下发到固件本地调度）
    stat      读一次设备状态
    wifi      开/关设备 Wi-Fi 射频
    download  让设备重启到 ROM 下载模式（免按 BOOT）
    selftest  跑 core 层自测（等价 python -m BusSpyTool.tools.selftest）
"""
import argparse
import sys
import threading
import time
from typing import List, Optional

from BusSpyTool.config import app_meta
from BusSpyTool.core.bstp import Chn, Frame
from BusSpyTool.core.device import Device
from BusSpyTool.core.transport import SerialTransport

CHN_ALIASES = {
    "canfd": Chn.CANFD_1,
    "canfd1": Chn.CANFD_1,
    "canfd2": Chn.CANFD_2,
    "can": Chn.CAN_CLASSIC_1,
    "can1": Chn.CAN_CLASSIC_1,
    "twai": Chn.CAN_CLASSIC_1,
    "can2": Chn.CAN_CLASSIC_2,
    "can3": Chn.CAN_CLASSIC_3,
    "eth": Chn.ETH,
}


def _parse_data(text: str) -> bytes:
    text = (text or "").replace(",", " ").strip()
    if not text:
        return b""
    parts = text.split()
    if len(parts) == 1 and len(parts[0]) > 2:
        return bytes.fromhex(parts[0])
    return bytes(int(p, 16) for p in parts)


def _build_device(args) -> Optional[Device]:
    if args.usb:
        return Device.over_usb(args.usb)
    if args.host:
        return Device.over_udp(args.host, args.port)
    ports = SerialTransport.list_candidates()
    if not ports:
        print("没有找到串口设备，用 --usb <BusSpy CDC0 串口> 或 --host <设备 IP> 指定", file=sys.stderr)
        return None
    print(f"自动选用 {ports[0][1]}")
    return Device.over_usb(ports[0][0])


def cmd_ports(_args) -> int:
    ports = SerialTransport.list_candidates()
    if not ports:
        print("没有检测到串口设备")
        return 1
    for device, text in ports:
        print(f"  {text}")
    return 0


def cmd_monitor(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    count = [0]
    count_lock = threading.Lock()
    stopped = False

    def on_frames(frames: List[Frame]):
        for frame in frames:
            if args.channel is not None and frame.chn != args.channel:
                continue
            # Accept, print and count atomically, including concurrent batches.
            with count_lock:
                if stopped or (args.limit and count[0] >= args.limit):
                    return
                print(f"{frame.ts_us / 1e6:12.4f}  chn{frame.chn}  "
                      f"{frame.direction}  {frame.id_text():>8}  "
                      f"[{len(frame.data):2d}]  {frame.data_text()}")
                count[0] += 1

    device.add_listener(on_frames)
    if not device.connect():
        return 1
    if args.channel is not None and not device.capabilities.is_can(args.channel):
        device.disconnect()
        print(f"endpoint {args.channel} 未装配或能力未知", file=sys.stderr)
        return 1
    print("监听中，Ctrl+C 退出")
    try:
        while True:
            with count_lock:
                if args.limit and count[0] >= args.limit:
                    break
            time.sleep(0.2)
    except KeyboardInterrupt:
        pass
    finally:
        # Freeze the summary before disconnect's bounded thread joins.
        with count_lock:
            stopped = True
            total = count[0]
        device.disconnect()
    print(f"共收到 {total} 帧")
    return 0


def cmd_send(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    frame = Frame(can_id=int(args.id, 16), data=_parse_data(args.data),
                  chn=CHN_ALIASES.get(args.chn, Chn.CANFD),
                  fd=args.fd, brs=args.fd and not args.no_brs,
                  ide=args.ext, tx=True)
    if not device.capabilities.can_tx(frame.chn):
        device.disconnect()
        print(f"endpoint {frame.chn} 未装配或不可发送（能力清单："
              f"{device.capabilities.available_channels}）", file=sys.stderr)
        return 1
    ok = device.send_frame(frame, sync=args.sync,
                           timeout=max(1.0, args.timeout))
    device.disconnect()
    print("已发送" if ok else "发送失败")
    return 0 if ok else 1


def cmd_cyc(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    frame = Frame(can_id=int(args.id, 16), data=_parse_data(args.data),
                  chn=CHN_ALIASES.get(args.chn, Chn.CANFD),
                  fd=args.fd, brs=args.fd and not args.no_brs,
                  ide=args.ext, tx=True)
    if not device.capabilities.can_tx(frame.chn):
        device.disconnect()
        print(f"endpoint {frame.chn} 未装配或不可发送（能力清单："
              f"{device.capabilities.available_channels}）", file=sys.stderr)
        return 1
    slot = device.add_cyc(frame, int(args.period * 1000))
    print(f"周期槽 {slot} 已下发，周期 {args.period} ms（固件本地调度）")
    try:
        if args.duration:
            time.sleep(args.duration)
        else:
            print("Ctrl+C 停止")
            while True:
                time.sleep(0.5)
    except KeyboardInterrupt:
        pass
    finally:
        device.remove_cyc(slot)
        device.disconnect()
    print("已停止")
    return 0


def cmd_devinfo(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    try:
        caps = device.capabilities
        info = device.device_info or caps.info
        print(f"固件版本    {(info.firmware if info else None) or device.firmware_version or '-'}")
        print(f"能力来源    {caps.source}（{caps.source_text}）")
        if info:
            print(f"型号        {info.model or '-'}")
            print(f"硬件版本    {info.hw_version or '-'}")
            print(f"硬件 profile {info.hw_profile or '-'}")
            print(f"电源策略    {caps.power_policy_text}")
            print(f"序列号      {info.serial or '-'}")
            for endpoint in info.present_endpoints:
                print(f"  端点 {endpoint.endpoint_id}  {endpoint.label}  "
                      f"{endpoint.bus_name}  {endpoint.mode_text}  "
                      f"{endpoint.max_arb_kbps}k/{endpoint.max_data_kbps}k  "
                      f"[{endpoint.feature_text}]")
        else:
            print("设备未返回 DEVICE_INFO")
        return 0
    finally:
        device.disconnect()


def cmd_cfg(args) -> int:
    from BusSpyTool.core import bstp
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    try:
        if not device.capabilities.can_configure(args.channel):
            print(f"endpoint {args.channel} 未装配或不可配置（能力清单："
                  f"{device.capabilities.available_channels}）", file=sys.stderr)
            return 1
        if args.get:
            info = device.get_config(args.channel, timeout=2.0)
            if info is None:
                print("设备未返回 CFG_INFO")
                return 1
            print(f"能力        0x{info.capabilities:04X}")
            print(f"类型/模式   {info.type_name} / {info.mode_name}")
            print(f"时序        {info.arb_kbps}k / {info.data_kbps}k  采样点 {info.sample_point}%")
            print(f"原始寄存器  NBTCFG=0x{info.arb_nbcfg:08X}  "
                  f"DBTCFG=0x{info.data_nbcfg:08X}  模式={info.timing_mode}")
            print(f"TDC         {bstp.TdcMode.name(info.tdc_mode)} "
                  f"offset={info.tdc_offset}  过滤器={info.filter_count}")
            print(f"选项        echo={bool(info.opt_flags & 1)} "
                  f"stats={bool(info.opt_flags & 2)}")
            return 0
        config = bstp.CanFdConfig(
            channel=args.channel,
            arb_kbps=args.arb, data_kbps=args.data,
            sample_point=args.sample,
            tdc_mode=[bstp.TdcMode.OFF, bstp.TdcMode.AUTO,
                      bstp.TdcMode.MANUAL][args.tdc],
            tdc_offset=args.tdco,
            ctrl_type=[bstp.CtrlType.CLASSIC, bstp.CtrlType.ISO_FD,
                       bstp.CtrlType.NON_ISO_FD][args.type],
            ctrl_mode=[bstp.CtrlMode.NORMAL, bstp.CtrlMode.LISTEN_ONLY,
                       bstp.CtrlMode.LOOPBACK][args.mode],
            timing_mode=1 if args.raw else 0,
            opt_flags=(0 if args.no_echo else 1) |
                      (0 if args.no_stats else 2),
            arb_nbcfg=args.raw_arb, data_nbcfg=args.raw_data)
        ack = device.set_canfd_config(config, timeout=3.0)
        if ack is None:
            print("CFG_SET 超时")
            return 1
        if not ack.ok:
            print(f"设备拒绝配置 status={ack.status}")
            return 1
        print(f"已应用 {ack.arb_kbps}k/{ack.data_kbps}k  "
              f"{ack.type_name} / {ack.mode_name}  "
              f"TDC={ack.tdc_name} TDCO={ack.tdc_offset}  "
              f"NBTCFG=0x{ack.arb_nbcfg:08X} DBTCFG=0x{ack.data_nbcfg:08X}")
        return 0
    finally:
        device.disconnect()


def cmd_filter(args) -> int:
    from BusSpyTool.core import bstp
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    try:
        target = (bstp.FilterTarget.SOFTWARE if args.software
                  else bstp.FilterTarget.HARDWARE)
        if args.clear:
            ok = device.set_filters([], target, bstp.FilterAction.CLEAR,
                                    channel=args.channel)
        else:
            entry = bstp.FilterEntry(can_id=int(args.id, 16),
                                     mask=int(args.mask, 16),
                                     extended=args.ext)
            ok = device.set_filters([entry], target, bstp.FilterAction.ADD,
                                    channel=args.channel)
        print("过滤表已下发" if ok else "过滤表下发失败")
        return 0 if ok else 1
    finally:
        device.disconnect()


def cmd_wait(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    try:
        if args.channel is not None and not device.capabilities.is_can(args.channel):
            print(f"endpoint {args.channel} 未装配或能力未知", file=sys.stderr)
            return 1
        frame = device.wait_for_frame(int(args.id, 16) if args.id else None,
                                      timeout=args.timeout, channel=args.channel)
        if frame is None:
            print("等待超时")
            return 1
        print(f"{frame.ts_us / 1e6:12.4f}  chn{frame.chn}  {frame.id_text()}  "
              f"[{len(frame.data):2d}]  {frame.data_text()}")
        return 0
    finally:
        device.disconnect()


def cmd_wifi(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    ok = True
    if args.power is not None:
        ok = device.set_wifi_power(int(args.power)) and ok
    if args.off:
        ok = device.set_wifi_enabled(False) and ok
    elif args.on:
        ok = device.set_wifi_enabled(True) and ok
    time.sleep(0.5)
    device.disconnect()
    if not ok:
        print("发送失败", file=sys.stderr)
        return 1
    print("Wi-Fi 已关闭" if args.off else
          ("Wi-Fi 已开启" if args.on else "Wi-Fi 设置已下发"))
    return 0


def cmd_download(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    ok = device.enter_download_mode()
    time.sleep(1.0)
    try:
        device.disconnect()
    except Exception:
        pass
    if not ok:
        print("发送失败", file=sys.stderr)
        return 1
    print("设备已重启到 ROM 下载模式；USB 重新枚举后可直接烧录")
    return 0


def cmd_stat(args) -> int:
    device = _build_device(args)
    if device is None:
        return 1
    if not device.connect():
        return 1
    ready = threading.Event()
    received = []

    def on_stat(stat):
        if stat.channel == args.channel:
            received.append(stat)
            ready.set()

    device.add_stat_listener(on_stat)
    try:
        if not device.request_stat(args.channel):
            print(f"endpoint {args.channel} 未装配或能力未知", file=sys.stderr)
            return 1
        if not ready.wait(2.0):
            print("设备未返回 STAT", file=sys.stderr)
            return 1
        stat = received[-1]
        rx_fps, tx_fps = device.rates_by_channel.get(args.channel, (0.0, 0.0))
    finally:
        device.disconnect()
    print(f"物理端点      {stat.channel}  clock_valid={stat.clock_valid}")
    print(f"运行时长      {stat.uptime_us / 1e6:,.1f} s")
    print(f"总线负载      {stat.bus_load_percent:.1f} %  "
          f"峰值 {stat.peak_load_percent:.1f} %")
    print(f"错误状态      {stat.err_name}  TEC {stat.tec}  REC {stat.rec}")
    print(f"设备收/发     {stat.rx_frames:,} / {stat.tx_frames:,}  "
          f"({rx_fps:.0f}/{tx_fps:.0f} fps)")
    print(f"帧类型        标准 {stat.rx_standard:,}  扩展 {stat.rx_extended:,}  "
          f"远程 {stat.rx_remote:,}  FD {stat.rx_fd:,}  经典 {stat.rx_classic:,}")
    print(f"丢弃/过滤     RX丢弃下界 {stat.rx_drop:,}  "
          f"软件过滤 {device.filtered_frames:,}")
    if stat.tx_echo_drop is None:
        print(f"TX回显入队    {stat.tx_echo:,}（丢弃与队列诊断：固件未上报）")
    else:
        print(f"硬件RX溢出    {stat.rx_overflow:,} 次（非精确丢帧数）")
        print(f"主机队列丢帧  {stat.rx_queue_drop:,}")
        print(f"TX回显入/丢   {stat.tx_echo:,} / {stat.tx_echo_drop:,}")
        print(f"RX/回显积压   {stat.rx_queue_depth:,} / {stat.tx_echo_queue_depth:,}")
    print(f"周期槽/miss   {stat.cyc_slots_active} / {stat.cyc_miss}")
    print(f"周期抖动 p99  {stat.jitter_p99_us} us")
    return 0


def cmd_bus(args) -> int:
    device = _build_device(args)
    if device is None or not device.connect():
        return 1
    try:
        operation = {"on": device.bus_on, "off": device.bus_off,
                     "reset": device.reset}[args.action]
        ok = operation(channel=args.channel)
        print("总线命令已下发" if ok else "总线命令下发失败")
        return 0 if ok else 1
    finally:
        device.disconnect()


def cmd_reset_baseline(args) -> int:
    device = _build_device(args)
    if device is None or not device.connect():
        return 1
    try:
        ok = device.reset_to_baseline()
        print("已恢复测试基线：Normal、Wi-Fi 关闭、周期槽/队列/过滤清零"
              if ok else "恢复测试基线失败，请查看日志")
        return 0 if ok else 1
    finally:
        device.disconnect()


def cmd_selftest(_args) -> int:
    from BusSpyTool.tools.selftest import main as selftest_main
    return selftest_main()


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="busspy",
        description=f"{app_meta.DEVICE_NAME} 命令行（无界面）")
    parser.add_argument("--version", action="version",
                        version=f"{app_meta.APP_NAME} "
                                f"{app_meta.host_version_text()}  "
                                f"(协议 {app_meta.PROTOCOL_NAME} "
                                f"v{app_meta.PROTOCOL_VERSION})")
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--usb", help="BusSpy CDC0 串口，如 COM5 或 /dev/ttyACM0")
    common.add_argument("--host", help="设备 IP（走 UDP 时用）")
    common.add_argument("--port", type=int, default=8000, help="UDP 端口，默认 8000")

    frame_args = argparse.ArgumentParser(add_help=False)
    frame_args.add_argument("--id", required=True, help="CAN ID，十六进制")
    frame_args.add_argument("--data", default="", help="数据，十六进制，如 '00 11 22'")
    frame_args.add_argument("--chn", default="canfd",
                            choices=sorted(CHN_ALIASES), help="通道")
    frame_args.add_argument("--fd", action="store_true", help="CAN-FD 帧")
    frame_args.add_argument("--no-brs", action="store_true", help="FD 但不加速")
    frame_args.add_argument("--ext", action="store_true", help="扩展帧")

    subs = parser.add_subparsers(dest="command", required=True)
    subs.add_parser("ports", help="列出串口").set_defaults(func=cmd_ports)

    monitor = subs.add_parser("monitor", parents=[common], help="实时打印帧流")
    monitor.add_argument("--limit", type=int, default=0, help="收满多少帧后退出")
    monitor.add_argument("--channel", type=int, default=None,
                         help="只监听此物理端点 ID，默认全部")
    monitor.set_defaults(func=cmd_monitor)

    send = subs.add_parser("send", parents=[common, frame_args], help="发单帧")
    send.add_argument("--sync", action="store_true",
                      help="等待固件 TX_ACK（同步发送）")
    send.add_argument("--timeout", type=float, default=1.0,
                      help="同步发送超时秒数")
    send.set_defaults(func=cmd_send)

    cyc = subs.add_parser("cyc", parents=[common, frame_args], help="周期发送")
    cyc.add_argument("--period", type=float, required=True, help="周期，毫秒")
    cyc.add_argument("--duration", type=float, default=0, help="持续秒数，0 为一直")
    cyc.set_defaults(func=cmd_cyc)

    cfg = subs.add_parser("cfg", parents=[common], help="CAN-FD 控制器配置/读回")
    cfg.add_argument("--get", action="store_true", help="只读回 CFG_INFO")
    cfg.add_argument("--channel", type=int, default=0, help="物理端点 ID")
    cfg.add_argument("--arb", type=int, default=500, help="仲裁 kbit/s")
    cfg.add_argument("--data", type=int, default=2000, help="数据 kbit/s")
    cfg.add_argument("--sample", type=int, default=80, help="采样点 %%")
    cfg.add_argument("--tdc", type=int, default=0, choices=[0, 1, 2],
                     help="TDC 0=Off 1=Auto 2=Manual")
    cfg.add_argument("--tdco", type=int, default=0, help="TDCO -64..63")
    cfg.add_argument("--type", type=int, default=1, choices=[0, 1, 2],
                     help="0=Classic 1=ISO FD 2=non-ISO FD")
    cfg.add_argument("--mode", type=int, default=0, choices=[0, 1, 2],
                     help="0=Normal 1=Listen-only 2=Loopback")
    cfg.add_argument("--raw", action="store_true", help="使用原始位时序寄存器")
    cfg.add_argument("--raw-arb", type=lambda x: int(x, 0), default=0,
                     help="NBTCFG 原始值")
    cfg.add_argument("--raw-data", type=lambda x: int(x, 0), default=0,
                     help="DBTCFG 原始值")
    cfg.add_argument("--no-echo", action="store_true", help="关闭 TX 回显")
    cfg.add_argument("--no-stats", action="store_true", help="关闭自动统计")
    cfg.set_defaults(func=cmd_cfg)

    filt = subs.add_parser("filter", parents=[common], help="硬件/软件过滤")
    filt.add_argument("--id", default="0", help="CAN ID（十六进制）")
    filt.add_argument("--mask", default="1FFFFFFF", help="掩码（十六进制）")
    filt.add_argument("--ext", action="store_true", help="扩展帧")
    filt.add_argument("--channel", type=int, default=0, help="物理端点 ID")
    filt.add_argument("--software", action="store_true", help="上位机软件过滤")
    filt.add_argument("--clear", action="store_true", help="清空过滤表")
    filt.set_defaults(func=cmd_filter)

    devinfo = subs.add_parser("devinfo", parents=[common],
                              help="读取设备型号/硬件 profile/端点清单")
    devinfo.set_defaults(func=cmd_devinfo)

    wait = subs.add_parser("wait", parents=[common], help="等待指定报文")
    wait.add_argument("--id", default="", help="CAN ID（十六进制），空为任意帧")
    wait.add_argument("--timeout", type=float, default=5.0, help="超时秒数")
    wait.add_argument("--channel", type=int, default=None,
                      help="只等待此物理端点 ID，默认全部")
    wait.set_defaults(func=cmd_wait)

    stat = subs.add_parser("stat", parents=[common], help="读设备状态")
    stat.add_argument("--channel", type=int, default=0, help="物理端点 ID，默认 0")
    stat.set_defaults(func=cmd_stat)

    bus = subs.add_parser("bus", parents=[common], help="控制单路 CAN 总线")
    bus.add_argument("action", choices=["on", "off", "reset"])
    bus.add_argument("--channel", type=int, default=0, help="物理端点 ID，默认 0")
    bus.set_defaults(func=cmd_bus)

    reset_baseline = subs.add_parser(
        "reset-baseline", parents=[common],
        help="恢复测试基线（Normal、Wi-Fi 关闭、清空周期槽/队列/过滤）")
    reset_baseline.set_defaults(func=cmd_reset_baseline)

    wifi = subs.add_parser("wifi", parents=[common], help="开/关设备 Wi-Fi 射频")
    wifi.add_argument("--off", action="store_true", help="关闭 Wi-Fi（默认）")
    wifi.add_argument("--on", action="store_true", help="开启 Wi-Fi")
    wifi.add_argument("--power", type=int, default=None,
                      help="最大发射功率 2–20 dBm")
    wifi.set_defaults(func=cmd_wifi)

    download = subs.add_parser("download", parents=[common],
                               help="让设备重启到 ROM 下载模式")
    download.set_defaults(func=cmd_download)

    subs.add_parser("selftest", help="跑 core 层自测").set_defaults(func=cmd_selftest)
    return parser


def main(argv: Optional[List[str]] = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv if argv is not None else sys.argv[1:])
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
