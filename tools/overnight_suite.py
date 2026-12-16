#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""整夜测试编排：命令行块 + 界面块 + 长稳块，循环到截止时间。

每一轮串行跑三块（同一个串口不能被两个进程同时打开）：

1. ``tools/cli_session_test.py`` —— cli.py 子命令全量真跑，保留命令与终端输出；
2. ``tools/ui_session_test.py``  —— 界面会话（真实硬件），每步截图；
3. ``tools/overnight_test.py``   —— 一段长稳（默认 1 h），对端 zqwl_peer 发帧。

每块结束立刻刷新 <out>/suite_summary.json 与 <out>/SUITE.md，中途被杀掉也
留有已跑完部分的证据。长稳块的结论取它自己写的 SUMMARY.json 的 passed。
"""
from __future__ import annotations

import argparse
import json
import logging
import os
import subprocess
import sys
import time
from datetime import datetime, timedelta
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
from cli_session_test import start_peers, stop_peers  # noqa: E402

BLOCKS: list[dict] = []


def parse_deadline(args) -> datetime:
    now = datetime.now()
    if args.hours:
        return now + timedelta(hours=args.hours)
    hour, minute = (int(part) for part in args.until.split(":"))
    target = now.replace(hour=hour, minute=minute, second=0, microsecond=0)
    if target <= now:
        target += timedelta(days=1)
    return target


def block_env() -> dict:
    env = dict(os.environ)
    if sys.platform.startswith("linux"):
        env.setdefault("DISPLAY", ":1")
        env.setdefault("XAUTHORITY", "/run/user/1000/gdm/Xauthority")
    env.setdefault("PYTHONIOENCODING", "utf-8")
    return env


def run_block(kind: str, name: str, cmd: list[str], outdir: Path,
              timeout: float) -> dict:
    log_path = outdir / f"{kind}.log"
    outdir.mkdir(parents=True, exist_ok=True)
    logging.info("[%s] %s", name, " ".join(cmd))
    started = datetime.now()
    began = time.perf_counter()
    with log_path.open("w", encoding="utf-8") as handle:
        try:
            proc = subprocess.run(cmd, cwd=str(ROOT), env=block_env(),
                                  stdout=handle, stderr=subprocess.STDOUT,
                                  timeout=timeout)
            code = proc.returncode
        except subprocess.TimeoutExpired:
            code = -1
            handle.write(f"\n[超时：{timeout:.0f} s 未结束]\n")
    record = {
        "kind": kind,
        "name": name,
        "command": " ".join(cmd),
        "started": started.isoformat(timespec="seconds"),
        "seconds": round(time.perf_counter() - began, 1),
        "exit": code,
        "log": str(log_path),
        "dir": str(outdir),
    }
    if kind == "cli":
        record.update(read_json(outdir / "cli_results.json", "passed", "total"))
    elif kind == "ui":
        record.update(read_json(outdir / "ui_results.json", "passed", "total"))
    elif kind == "stab":
        summary = outdir / "SUMMARY.json"
        if summary.is_file():
            data = json.loads(summary.read_text(encoding="utf-8"))
            record["passed"] = bool(data.get("passed"))
            record["checks"] = data.get("checks", {})
            record["duration_hours"] = data.get("duration_hours")
        else:
            record["passed"] = False
    logging.info("[%s] exit=%s %s", name, code, record.get("passed", ""))
    BLOCKS.append(record)
    return record


def read_json(path: Path, *keys):
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return {}
    if "results" in data:  # ui_results.json 用 results 列表记每条 check
        results = data["results"]
        return {"passed": sum(1 for item in results if item["ok"]),
                "total": len(results)}
    return {key: data.get(key) for key in keys if key in data}


def write_summary(out: Path, started: datetime, deadline: datetime) -> None:
    summary = {
        "started": started.isoformat(timespec="seconds"),
        "deadline": deadline.isoformat(timespec="seconds"),
        "ended": datetime.now().isoformat(timespec="seconds"),
        "blocks": BLOCKS,
    }
    (out / "suite_summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")

    lines = [
        "# BusSpy 整夜测试汇总",
        "",
        f"- 开始：{summary['started']}",
        f"- 截止：{summary['deadline']}",
        f"- 最后刷新：{summary['ended']}",
        "",
        "| 轮次 | 块 | 退出码 | 通过 | 耗时 s | 目录 |",
        "|---|---|---|---|---|---|",
    ]
    for index, block in enumerate(BLOCKS, 1):
        passed = block.get("passed")
        if isinstance(passed, bool):
            passed = "PASS" if passed else "FAIL"
        elif isinstance(passed, int) and "total" in block:
            passed = f"{passed}/{block['total']}"
        lines.append(f"| {index} | {block['name']} | {block['exit']} | "
                     f"{passed if passed is not None else '-'} | "
                     f"{block['seconds']} | `{block['dir']}` |")
    lines += ["", "各块详细结果见对应目录下的 JSON / 截图 / 日志。", ""]
    (out / "SUITE.md").write_text("\n".join(lines), encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--esp", default="/dev/ttyACM1")
    parser.add_argument("--peer", default="/dev/ttyACM0")
    parser.add_argument("--peer-backend", default="zqwl",
                        choices=("zqwl", "tosun", "none"))
    parser.add_argument("--peer-id", type=lambda v: int(v, 0), default=0x321)
    parser.add_argument("--peer-period-ms", type=float, default=20.0)
    parser.add_argument("--db", default="", help="界面块用的 ARXML；留空则跳过数据库步骤")
    parser.add_argument("--out", required=True)
    parser.add_argument("--until", default="08:30")
    parser.add_argument("--hours", type=float, default=0)
    parser.add_argument("--segment-hours", type=float, default=1.0)
    parser.add_argument("--skip-cli", action="store_true")
    parser.add_argument("--skip-ui", action="store_true")
    parser.add_argument("--skip-stab", action="store_true")
    args = parser.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s %(levelname)s %(message)s",
        handlers=[logging.FileHandler(out / "suite.log", encoding="utf-8"),
                  logging.StreamHandler(sys.stdout)])

    started = datetime.now()
    deadline = parse_deadline(args)
    logging.info("out=%s deadline=%s", out, deadline.isoformat(timespec="seconds"))

    round_index = 0
    while datetime.now() < deadline:
        round_index += 1
        logging.info("==== 第 %d 轮 ====", round_index)

        if not args.skip_cli:
            cmd = [sys.executable, str(ROOT / "tools" / "cli_session_test.py"),
                   "--usb", args.esp, "--out", str(out / f"cli_r{round_index}"),
                   "--peer-backend", args.peer_backend, "--peer", args.peer,
                   "--peer-id", f"0x{args.peer_id:X}",
                   "--peer-period-ms", str(args.peer_period_ms)]
            run_block("cli", f"命令行 · 第 {round_index} 轮", cmd,
                      out / f"cli_r{round_index}", 1200.0)

        if not args.skip_ui:
            cmd = [sys.executable, str(ROOT / "tools" / "ui_session_test.py"),
                   "--conn", "usb", "--port", args.esp,
                   "--out", str(out / f"ui_r{round_index}")]
            if args.db:
                cmd += ["--db", args.db]
            # 界面块也要有 ACK 节点和真实 RX 流量，对端围着它起停。
            ui_peers = []
            if args.peer_backend != "none":
                ui_peers = start_peers(args, 2, out / f"ui_r{round_index}")
                time.sleep(3.0)
            try:
                run_block("ui", f"界面 · 第 {round_index} 轮", cmd,
                          out / f"ui_r{round_index}", 1200.0)
            finally:
                stop_peers(ui_peers)

        remaining = (deadline - datetime.now()).total_seconds() / 3600.0
        segment = min(args.segment_hours, remaining - 0.05)
        ran_stab = False
        if args.peer_backend == "none":
            logging.info("没有对端，跳过长稳块（总线无 ACK 节点）")
        elif not args.skip_stab and segment > 0.05:
            ran_stab = True
            run_block("stab", f"长稳 · 第 {round_index} 轮",
                      [sys.executable, str(ROOT / "tools" / "overnight_test.py"),
                       "--esp", args.esp, "--peer", args.peer,
                       "--peer-backend", args.peer_backend,
                       "--hours", f"{segment:.3f}",
                       "--output", str(out / f"stab_r{round_index}")],
                      out / f"stab_r{round_index}", segment * 3600.0 + 600.0)

        write_summary(out, started, deadline)
        if not ran_stab:
            break  # 这一轮没有长稳块，功能块跑一遍就够

    write_summary(out, started, deadline)
    failed = [block["name"] for block in BLOCKS
              if block["exit"] != 0 or block.get("passed") in (False,)]
    logging.info("结束：%d 块，失败 %d", len(BLOCKS), len(failed))
    for name in failed:
        logging.info("  失败块：%s", name)
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
