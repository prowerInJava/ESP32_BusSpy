#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Unattended BusSpy overnight test.

Runs a host-side BSTP session against the ESP32 and a USBCANFD peer:

- ESP32: cyclic classic 0x123 @10 ms, FD/BRS 0x124 64B @20 ms,
  extended 0x125 @50 ms;
- USBCANFD: sends classic 0x321 @10 fps and ACKs the ESP32 frames;
- samples device STAT and host counters at 1 Hz;
- writes samples.csv, host.log, peer.log and SUMMARY.md/json.

Usage:
    python tools/overnight_test.py --until 09:30 --esp /dev/ttyACM0 \
        --peer /dev/ttyACM0
"""
from __future__ import annotations

import argparse
import csv
import json
import logging
import os
import signal
import subprocess
import sys
import time
from datetime import datetime, timedelta
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).resolve().parent.parent
# The repository directory is ESP32_BusSpy, while imports use BusSpyTool.
pkg = ModuleType("BusSpyTool")
pkg.__path__ = [str(ROOT)]
sys.modules["BusSpyTool"] = pkg

from BusSpyTool.core.bstp import CanFdConfig, Frame, TdcMode  # noqa: E402
from BusSpyTool.core.device import Device  # noqa: E402

log = logging.getLogger("overnight")


class Stop:
    requested = False


def on_signal(_signum, _frame):
    Stop.requested = True


def parse_deadline(args) -> datetime:
    now = datetime.now()
    if args.hours:
        return now + timedelta(hours=args.hours)
    hour, minute = (int(x) for x in args.until.split(":"))
    target = now.replace(hour=hour, minute=minute, second=0, microsecond=0)
    if target <= now:
        target += timedelta(days=1)
    return target


def start_peer(args, peer_log: Path) -> subprocess.Popen:
    if args.peer_backend == "tosun":
        # TOSUN 走 SDK 直连 USB，不是串口协议；它也不支持自定义载荷（固定递增）。
        cmd = [
            sys.executable, str(ROOT / "tools" / "tosun_peer.py"),
            "--mode", "send", "--channel", "0", "--id", args.peer_id,
            "--count", "2000000", "--interval-ms", str(args.peer_period_ms),
        ]
        if args.peer_fd:
            cmd.append("--fd")
        if args.peer_brs:
            cmd.append("--brs")
        if args.peer_extended:
            cmd.append("--extended")
        cmd += ["--dlc", str(args.peer_dlc)]
    else:
        cmd = [
            sys.executable, str(ROOT / "tools" / "zqwl_peer.py"),
            "--port", args.peer, "--channel", "0", "--mode", "send", "--start",
            "--id", args.peer_id, "--count", "2000000",
            "--period-ms", str(args.peer_period_ms),
        ]
        if args.peer_fd:
            cmd.append("--fd")
        if args.peer_brs:
            cmd.append("--brs")
        if args.peer_extended:
            cmd.append("--extended")
        cmd += ["--dlc", str(args.peer_dlc)]
        if args.peer_data:
            cmd += ["--data", args.peer_data]
    log.info("peer: %s", " ".join(cmd))
    handle = peer_log.open("w", encoding="utf-8")
    return subprocess.Popen(cmd, stdout=handle, stderr=subprocess.STDOUT,
                            cwd=str(ROOT)), handle


def load_arxml(path: str, frame_id: str):
    """Return (message, encoded_bytes) for one ARXML message."""
    import cantools
    db = cantools.database.load_file(path, strict=False)
    msg = db.get_message_by_frame_id(int(frame_id, 0))
    values = {sig.name: (sig.initial if sig.initial is not None else 0)
              for sig in msg.signals}
    data = msg.encode(values, strict=False, padding=True)
    return msg, data


def write_summary(out: Path, started: datetime, ended: datetime,
                  samples: list[dict], host_rx: int, host_tx: int,
                  final_stat, max_tec: int, max_rec: int, max_tx_fail: int,
                  max_cyc_miss: int, seq_gaps: int, bad_packets: int,
                  link_lost: bool, peer_restarts: int,
                  peer_period_ms: float, peer_id: str,
                  peer_name: str, baseline_ok: bool) -> dict:
    seconds = max((ended - started).total_seconds(), 1)
    expected_rx = int(seconds * 1000.0 / max(peer_period_ms, 1.0) * 0.98)
    checks = {
        "duration_ok": seconds >= 60,
        "no_link_loss": not link_lost,
        "no_tx_fail": max_tx_fail == 0,
        "cyc_miss_ok": max_cyc_miss <= 5,
        "tec_rec_ok": max_tec <= 96 and max_rec <= 96,
        "host_link_clean": seq_gaps == 0 and bad_packets == 0,
        "rx_progress_ok": host_rx >= expected_rx,
        "baseline_restored": baseline_ok,
    }
    passed = all(checks.values())
    summary = {
        "started": started.isoformat(timespec="seconds"),
        "ended": ended.isoformat(timespec="seconds"),
        "duration_hours": round(seconds / 3600, 3),
        "samples": len(samples),
        "host_rx_frames": host_rx,
        "tx_frames": host_tx,
        "expected_rx_frames_98pct": expected_rx,
        "peer_id": peer_id,
        "peer_name": peer_name,
        "peer_period_ms": peer_period_ms,
        "device": None if final_stat is None else {
            "uptime_us": final_stat.uptime_us,
            "rx_frames": final_stat.rx_frames,
            "tx_frames": final_stat.tx_frames,
            "tx_fail": final_stat.tx_fail,
            "cyc_slots_active": final_stat.cyc_slots_active,
            "cyc_miss": final_stat.cyc_miss,
            "jitter_p99_us": final_stat.jitter_p99_us,
            "err_state": final_stat.err_name,
            "tec": final_stat.tec,
            "rec": final_stat.rec,
            "link_up": final_stat.link_up,
        },
        "max_tec": max_tec,
        "max_rec": max_rec,
        "max_tx_fail": max_tx_fail,
        "max_cyc_miss": max_cyc_miss,
        "seq_gaps": seq_gaps,
        "bad_packets": bad_packets,
        "link_lost": link_lost,
        "peer_restarts": peer_restarts,
        "baseline_ok": baseline_ok,
        "checks": checks,
        "passed": passed,
    }
    (out / "SUMMARY.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")

    def mark(key: str) -> str:
        return "PASS" if checks[key] else "FAIL"

    lines = [
        "# BusSpy 夜间长测结论",
        "",
        f"- 开始：{summary['started']}",
        f"- 结束：{summary['ended']}",
        f"- 时长：{summary['duration_hours']} h",
        f"- 采样：{summary['samples']} 条（1 Hz）",
        f"- **结论：{'PASS' if passed else 'FAIL'}**",
        "",
        "## 计数",
        "",
        f"- 上位机 RX：{host_rx:,} 帧",
        f"- 设备 TX（周期+手动）：{host_tx:,} 帧",
        f"- 设备 RX/TX：{summary['device']['rx_frames'] if final_stat else '-'}"
        f" / {summary['device']['tx_frames'] if final_stat else '-'}",
        f"- 设备 tx_fail：{max_tx_fail}",
        f"- 设备 cyc_miss：{max_cyc_miss}",
        f"- 最大 TEC/REC：{max_tec} / {max_rec}",
        f"- 主机 seq_gaps / bad：{seq_gaps} / {bad_packets}",
        f"- 对端进程重启：{peer_restarts}",
        "",
        "## 判据",
        "",
        f"- 时长：{mark('duration_ok')}",
        f"- 链路未断：{mark('no_link_loss')}",
        f"- TX 无失败：{mark('no_tx_fail')}",
        f"- 周期 miss ≤5：{mark('cyc_miss_ok')}",
        f"- TEC/REC ≤96：{mark('tec_rec_ok')}",
        f"- 主机 seq/坏包为 0：{mark('host_link_clean')}",
        f"- RX 进度 ≥98%：{mark('rx_progress_ok')}",
        f"- 测试后基线已恢复：{mark('baseline_restored')}",
        "",
        "日志：`samples.csv`（1 Hz）、`host.log`、`peer.log`。",
    ]
    (out / "SUMMARY.md").write_text("\n".join(lines) + "\n",
                                    encoding="utf-8")
    return summary


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--esp", default="/dev/ttyACM0")
    parser.add_argument("--peer", default="/dev/ttyACM0")
    parser.add_argument("--peer-backend", default="zqwl",
                        choices=("zqwl", "tosun"),
                        help="对端适配器类型；tosun 走 SDK，不占用串口")
    parser.add_argument("--until", default="09:30",
                        help="local HH:MM; rolls to tomorrow if passed")
    parser.add_argument("--hours", type=float, default=0)
    parser.add_argument("--output", default="")
    parser.add_argument("--arxml", default="",
                        help="ARXML used to pick the peer message")
    parser.add_argument("--arxml-id", default="0x1C2",
                        help="frame ID inside the ARXML")
    parser.add_argument("--peer-id", default="0x321")
    parser.add_argument("--peer-fd", action="store_true")
    parser.add_argument("--peer-brs", action="store_true")
    parser.add_argument("--peer-extended", action="store_true")
    parser.add_argument("--peer-dlc", type=int, default=8)
    parser.add_argument("--peer-data", default="")
    parser.add_argument("--peer-period-ms", type=float, default=100)
    args = parser.parse_args()

    peer_name = ""
    if args.arxml:
        msg, data = load_arxml(args.arxml, args.arxml_id)
        peer_name = msg.name
        args.peer_id = f"0x{msg.frame_id:X}"
        args.peer_dlc = msg.length
        args.peer_fd = bool(getattr(msg, "is_fd", False) or msg.length > 8)
        args.peer_brs = args.peer_fd
        args.peer_extended = bool(msg.is_extended_frame)
        args.peer_period_ms = float(msg.cycle_time or 50)
        args.peer_data = " ".join(f"{b:02X}" for b in data)
        print(f"ARXML peer: {peer_name} id={args.peer_id} "
              f"dlc={args.peer_dlc} period={args.peer_period_ms} ms")

    started = datetime.now()
    deadline = parse_deadline(args)
    stamp = started.strftime("%Y%m%d_%H%M")
    out = Path(args.output) if args.output else (
        Path.home() / "busspy_overnight" / stamp)
    out.mkdir(parents=True, exist_ok=True)

    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s %(levelname)s %(message)s",
        handlers=[
            logging.FileHandler(out / "host.log", encoding="utf-8"),
            logging.StreamHandler(sys.stdout),
        ])
    log.info("output=%s", out)
    log.info("deadline=%s", deadline.isoformat(timespec="seconds"))

    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)

    peer = None
    peer_handle = None
    peer_restarts = 0
    device = None
    samples: list[dict] = []
    host_rx = 0
    host_tx = 0
    max_tec = max_rec = max_tx_fail = max_cyc_miss = 0
    seq_gaps = bad_packets = 0
    link_lost = False
    baseline_ok = False
    final_stat = None

    try:
        peer, peer_handle = start_peer(args, out / "peer.log")
        time.sleep(1.0)

        device = Device.over_usb(args.esp, 115200)
        if not device.connect():
            raise RuntimeError("BSTP connect failed")
        if not device.reset_to_baseline():
            raise RuntimeError("initial baseline reset failed")
        baseline_ok = True

        rx_count = [0]

        def on_frames(frames):
            rx_count[0] += len(frames)

        device.add_listener(on_frames)
        device.set_canfd_config(CanFdConfig(tdc_mode=TdcMode.OFF), timeout=3.0)

        # 10 ms classic, 20 ms FD/BRS 64B, 50 ms extended classic.
        device.add_cyc(Frame(can_id=0x123, data=bytes(range(8)),
                             fd=False, tx=True), 10_000)
        device.add_cyc(Frame(can_id=0x124, data=bytes(range(64)),
                             fd=True, brs=True, tx=True), 20_000)
        device.add_cyc(Frame(can_id=0x125, data=bytes(range(8)),
                             ide=True, tx=True), 50_000)
        log.info("cyclic slots started")

        csv_path = out / "samples.csv"
        last_uptime = 0
        stale_since = None
        next_progress = time.monotonic() + 60

        with csv_path.open("w", newline="", encoding="utf-8") as csv_file:
            writer = csv.writer(csv_file)
            writer.writerow([
                "ts", "elapsed_s", "uptime_us", "device_rx", "device_tx",
                "tx_fail", "cyc_active", "cyc_miss", "jitter_p99_us",
                "tec", "rec", "err", "host_rx", "host_tx", "seq_gaps",
                "bad_packets",
            ])
            while not Stop.requested and datetime.now() < deadline:
                time.sleep(1.0)
                stat = device.stat
                final_stat = stat
                host_rx = rx_count[0]
                host_tx = stat.tx_frames
                seq_gaps = device.counters.seq_gaps
                bad_packets = device.counters.bad_packets
                max_tec = max(max_tec, stat.tec)
                max_rec = max(max_rec, stat.rec)
                max_tx_fail = max(max_tx_fail, stat.tx_fail)
                max_cyc_miss = max(max_cyc_miss, stat.cyc_miss)
                elapsed = (datetime.now() - started).total_seconds()
                samples.append({"elapsed_s": round(elapsed, 1),
                                "uptime_us": stat.uptime_us})
                writer.writerow([
                    datetime.now().isoformat(timespec="seconds"),
                    round(elapsed, 1), stat.uptime_us, stat.rx_frames,
                    stat.tx_frames, stat.tx_fail, stat.cyc_slots_active,
                    stat.cyc_miss, stat.jitter_p99_us, stat.tec, stat.rec,
                    stat.err_name, host_rx, host_tx, seq_gaps, bad_packets,
                ])
                csv_file.flush()

                if stat.uptime_us == last_uptime:
                    stale_since = stale_since or time.monotonic()
                    if time.monotonic() - stale_since > 10:
                        link_lost = True
                        log.error("device STAT stopped advancing")
                        break
                else:
                    stale_since = None
                    last_uptime = stat.uptime_us

                if peer.poll() is not None:
                    log.warning("peer exited rc=%s; restarting", peer.returncode)
                    peer_handle.close()
                    peer, peer_handle = start_peer(args, out / "peer.log")
                    peer_restarts += 1

                if time.monotonic() >= next_progress:
                    log.info("t=%.0fs rx=%d tx=%d tx_fail=%d cyc_miss=%d "
                             "tec=%d rec=%d", elapsed, host_rx, host_tx,
                             max_tx_fail, max_cyc_miss, stat.tec, stat.rec)
                    next_progress += 60

    except Exception as error:
        log.exception("test aborted: %s", error)
        link_lost = True
    finally:
        if peer is not None:
            peer.terminate()
            try:
                peer.wait(timeout=5)
            except subprocess.TimeoutExpired:
                peer.kill()
        if peer_handle is not None:
            peer_handle.close()
        if device is not None:
            try:
                baseline_ok = device.reset_to_baseline()
                if not baseline_ok:
                    log.error("final baseline reset failed")
            except Exception:
                baseline_ok = False
                log.exception("cleanup baseline reset failed")
            finally:
                device.disconnect()

        ended = datetime.now()
        summary = write_summary(
            out, started, ended, samples, host_rx, host_tx, final_stat,
            max_tec, max_rec, max_tx_fail, max_cyc_miss, seq_gaps,
            bad_packets, link_lost, peer_restarts,
            args.peer_period_ms, args.peer_id, peer_name, baseline_ok)
        log.info("summary=%s passed=%s", out / "SUMMARY.md",
                 summary["passed"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
