#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""BusSpyTool 命令行测试：把 cli.py 的子命令逐个真跑一遍，保留命令与终端输出。

每一步都是独立子进程（和手敲命令一样），记录完整命令行、退出码、耗时和
终端输出，写 <out>/cli_results.json 与 <out>/cli_transcript.md。

CAN 总线要有第二个节点才能 ACK，所以收发类步骤需要 --peer-backend 起的对端；
没有对端时单帧发送（--sync）、监听、等待都会失败，这是台架条件不是程序缺陷。

安全约束：永远不执行 `wifi --on`（开射频会干扰 CAN 验收）和 `download`
（会把设备重启进 ROM 下载模式）。
"""
from __future__ import annotations

import argparse
import json
import platform
import re
import shlex
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LAUNCHER = ROOT / "tools" / "busspy_cli.py"
STEPS: list[dict] = []


def _text(value) -> str:
    if isinstance(value, bytes):
        return value.decode("utf-8", "replace")
    return value or ""


def run_step(name: str, args: list[str], expect=(), expect_exit: int = 0,
             timeout: float = 60.0) -> tuple[bool, str]:
    """跑一条命令并记一条结果；返回 (是否通过, 合并后的终端输出)。"""
    cmd = [sys.executable, str(LAUNCHER), *args]
    started = time.perf_counter()
    try:
        proc = subprocess.run(cmd, cwd=str(ROOT), capture_output=True,
                              text=True, encoding="utf-8", errors="replace",
                              timeout=timeout)
        code, out, err = proc.returncode, proc.stdout, proc.stderr
    except subprocess.TimeoutExpired as error:
        code = -1
        out = _text(error.stdout)
        err = _text(error.stderr) + f"\n[超时：{timeout:.0f} s 未结束]"
    elapsed = time.perf_counter() - started
    combined = out + err
    missing = [text for text in expect if text not in combined]
    ok = code == expect_exit and not missing
    STEPS.append({
        "name": name,
        "command": " ".join(shlex.quote(part) for part in cmd),
        "exit": code,
        "expect_exit": expect_exit,
        "expect": list(expect),
        "missing": missing,
        "seconds": round(elapsed, 2),
        "ok": ok,
        "stdout": out,
        "stderr": err,
    })
    print(("[ok]   " if ok else "[FAIL] ") + name +
          f"  exit={code} {elapsed:.1f}s" +
          (f"  缺少 {missing}" if missing else ""), flush=True)
    return ok, combined


def _spawn(cmd: list[str], log_path: Path, channels: list[int]) -> dict:
    handle = log_path.open("w", encoding="utf-8")
    proc = subprocess.Popen(cmd, cwd=str(ROOT), stdout=handle,
                            stderr=subprocess.STDOUT)
    print(f"[info] 对端通道 {channels} 已启动：{' '.join(cmd)}", flush=True)
    return {"channels": channels, "cmd": cmd, "proc": proc,
            "handle": handle, "log": log_path}


def start_peers(args, count: int, outdir: Path) -> list[dict]:
    """按总线起对端，每条总线一个通道，ID 依次为 peer_id、peer_id+1……

    TOSUN 一台设备只能被一个进程连接（第二个进程 tsapp_connect 直接失败），
    所以多通道必须放进同一个进程；ZQWL 是串口适配器，一个进程一个通道。
    """
    outdir.mkdir(parents=True, exist_ok=True)
    if args.peer_backend == "tosun":
        cmd = [sys.executable, str(ROOT / "tools" / "tosun_peer.py"),
               "--mode", "send",
               "--channels", ",".join(str(index) for index in range(count)),
               "--id", f"0x{args.peer_id:X}", "--count", "2000000",
               "--interval-ms", str(args.peer_period_ms),
               "--fd", "--brs", "--dlc", "8"]
        return [_spawn(cmd, outdir / "peer.log", list(range(count)))]

    jobs = []
    for index in range(count):
        cmd = [sys.executable, str(ROOT / "tools" / "zqwl_peer.py"),
               "--port", args.peer, "--channel", str(index),
               "--mode", "send", "--start",
               "--id", f"0x{args.peer_id + index:X}", "--count", "2000000",
               "--period-ms", str(args.peer_period_ms),
               "--fd", "--brs", "--dlc", "8"]
        jobs.append(_spawn(cmd, outdir / f"peer_ch{index}.log", [index]))
    return jobs


def stop_peers(peers: list[dict]) -> None:
    for job in peers:
        if job["proc"].poll() is None:
            job["proc"].terminate()
            try:
                job["proc"].wait(timeout=10)
            except subprocess.TimeoutExpired:
                job["proc"].kill()
        job["handle"].close()
        print(f"[info] 对端通道 {job['channels']} 已停止", flush=True)


def write_outputs(outdir: Path, meta: dict) -> None:
    passed = sum(1 for step in STEPS if step["ok"])
    result = dict(meta)
    result["steps"] = STEPS
    result["passed"] = passed
    result["total"] = len(STEPS)
    result["all_ok"] = passed == len(STEPS)
    (outdir / "cli_results.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")

    lines = [
        "# BusSpyTool 命令行测试记录",
        "",
        f"- 时间：{meta['started']}",
        f"- 平台：{meta['platform']} / Python {meta['python']}",
        f"- 设备端口：{meta['port']}",
        f"- 检出端点：{meta['channels']}",
        f"- 对端：{meta['peer']}",
        f"- 结果：{passed}/{len(STEPS)}",
        "",
    ]
    for step in STEPS:
        lines += [
            f"## {'PASS' if step['ok'] else 'FAIL'} · {step['name']}",
            "",
            f"- 退出码：{step['exit']}（期望 {step['expect_exit']}）",
            f"- 耗时：{step['seconds']} s",
            f"- 期望输出包含：{step['expect'] or '（无）'}",
            "",
            "命令：",
            "",
            "```bash",
            step["command"],
            "```",
            "",
            "终端输出：",
            "",
            "```text",
            (step["stdout"] + step["stderr"]).rstrip() or "（空）",
            "```",
            "",
        ]
    (outdir / "cli_transcript.md").write_text("\n".join(lines) + "\n",
                                              encoding="utf-8")


def main(argv=None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--usb", required=True, help="设备串口，如 /dev/ttyACM1")
    parser.add_argument("--out", required=True)
    parser.add_argument("--peer-backend", default="none",
                        choices=("none", "zqwl", "tosun"),
                        help="收发类步骤需要的对端；none 表示台架上没有对端")
    parser.add_argument("--peer", default="/dev/ttyACM0", help="zqwl 对端串口")
    parser.add_argument("--peer-id", type=lambda v: int(v, 0), default=0x321)
    parser.add_argument("--peer-period-ms", type=float, default=20.0)
    parser.add_argument("--skip-selftest", action="store_true",
                        help="跳过 core 层自测（它不需要硬件，但耗时最长）")
    args = parser.parse_args(argv)

    outdir = Path(args.out)
    outdir.mkdir(parents=True, exist_ok=True)
    usb = ["--usb", args.usb]
    started = datetime.now().isoformat(timespec="seconds")
    peers: list[dict] = []

    try:
        run_step("版本", ["--version"], expect=["BusSpyTool"])
        run_step("串口枚举", ["ports"])
        _, devinfo = run_step("设备信息", ["devinfo", *usb],
                              expect=["固件版本", "端点"])
        channels = [int(value) for value in
                    re.findall(r"端点\s+(\d+)", devinfo)]
        if not channels:
            channels = [0]
        print(f"[info] 检出端点 {channels}", flush=True)

        if args.peer_backend != "none":
            peers = start_peers(args, len(channels), outdir)
            time.sleep(3.0)  # 等对端把总线带起来（ACK 节点）

        run_step("关闭 Wi-Fi 射频", ["wifi", *usb, "--off"],
                 expect=["Wi-Fi 已关闭"])

        for channel in channels:
            run_step(f"状态 · 端点 {channel}",
                     ["stat", *usb, "--channel", str(channel)],
                     expect=["物理端点", "总线负载"])
            run_step(f"配置读回 · 端点 {channel}",
                     ["cfg", *usb, "--get", "--channel", str(channel)],
                     expect=["能力", "时序"])
            run_step(f"总线开 · 端点 {channel}",
                     ["bus", *usb, "on", "--channel", str(channel)],
                     expect=["总线命令已下发"])

        first = channels[0]
        run_step(f"总线关 · 端点 {first}",
                 ["bus", *usb, "off", "--channel", str(first)],
                 expect=["总线命令已下发"])
        run_step(f"总线恢复 · 端点 {first}",
                 ["bus", *usb, "on", "--channel", str(first)],
                 expect=["总线命令已下发"])

        run_step("单帧发送 · CAN-FD 1",
                 ["send", *usb, "--chn", "canfd", "--id", "123", "--fd",
                  "--data", "00 11 22 33 44 55 66 77", "--sync"],
                 expect=["已发送"])
        if 3 in channels:
            run_step("单帧发送 · CAN-FD 2",
                     ["send", *usb, "--chn", "canfd2", "--id", "123", "--fd",
                      "--data", "00 11 22 33 44 55 66 77", "--sync"],
                     expect=["已发送"])
        run_step("扩展帧发送 · CAN-FD 1",
                 ["send", *usb, "--chn", "canfd", "--id", "1ABCDEF", "--ext",
                  "--data", "01 02 03 04", "--sync"],
                 expect=["已发送"])

        run_step("周期发送 · CAN-FD 1（3 s）",
                 ["cyc", *usb, "--chn", "canfd", "--id", "124", "--fd",
                  "--data", "00 11 22 33", "--period", "10", "--duration", "3"],
                 expect=["周期槽", "已停止"], timeout=30.0)

        run_step("监听 20 帧 · 端点 0",
                 ["monitor", *usb, "--limit", "20", "--channel", "0"],
                 expect=["共收到 20 帧"], timeout=30.0)
        if 3 in channels:
            run_step("监听 20 帧 · 端点 3",
                     ["monitor", *usb, "--limit", "20", "--channel", "3"],
                     expect=["共收到 20 帧"], timeout=30.0)
        run_step("等待任意帧", ["wait", *usb, "--timeout", "5"],
                 expect=["chn"], timeout=15.0)
        if peers:
            peer_id = f"{args.peer_id:X}"
            run_step(f"等待对端帧 0x{peer_id}",
                     ["wait", *usb, "--id", peer_id, "--timeout", "5"],
                     expect=[peer_id], timeout=15.0)

        run_step("硬件过滤下发",
                 ["filter", *usb, "--channel", str(first), "--id", "124",
                  "--mask", "1FFFFFFF"],
                 expect=["过滤表已下发"])
        run_step("硬件过滤清空",
                 ["filter", *usb, "--channel", str(first), "--clear"],
                 expect=["过滤表已下发"])

        run_step("异常路径 · 未装配端点发送",
                 ["send", *usb, "--chn", "eth", "--id", "123", "--data", "00"],
                 expect=["未装配"], expect_exit=1)
        run_step("异常路径 · 未装配端点配置",
                 ["cfg", *usb, "--get", "--channel", "9"],
                 expect=["未装配"], expect_exit=1)

        if not args.skip_selftest:
            run_step("core 层自测", ["selftest"], expect=["all checks passed"],
                     timeout=600.0)
    finally:
        stop_peers(peers)
        run_step("测试后恢复基线",
                 ["reset-baseline", *usb],
                 expect=["已恢复测试基线"])

    meta = {
        "started": started,
        "platform": platform.platform(),
        "python": platform.python_version(),
        "port": args.usb,
        "channels": channels,
        "peer": (f"{args.peer_backend} id=0x{args.peer_id:X} "
                 f"{args.peer_period_ms} ms" if args.peer_backend != "none"
                 else "无"),
    }
    write_outputs(outdir, meta)
    failed = [step["name"] for step in STEPS if not step["ok"]]
    print(f"RESULT {len(STEPS) - len(failed)}/{len(STEPS)} passed", flush=True)
    if failed:
        print("FAILED: " + ", ".join(failed), flush=True)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
