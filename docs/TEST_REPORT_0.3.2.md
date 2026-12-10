# BusSpy 0.3.2 验收报告

- 日期：2026-12-10
- 固件版本：`0.3.2`
- 固件构建：`firmware/build-idf/busspy.bin`
  SHA256 `4ea8580c8b1c289c60121b9b59df18cf9313fd912354a186bdf5b7f16ed5fcbc`
- 板卡：ESP32-S3-N16R8 + MCP2518FD，序列号 `C49E7E38477C`，硬件 profile `BSP-HW-0.1.0`
- 对端：TOSUN TC1034（`7035383B263B11BF`，CAN-FD channel 0，500k/2M，内置 120 Ω）
- 证据目录：`docs/evidence/0.3.2/`

> 0.3.2 是 0.3.1 的增量版本，重点修复 Wi-Fi 射频对 CAN 的压制，并补齐
> 设备侧 Wi-Fi 指示和免按键烧录。0.3.1 的完整测试结论见
> [`TEST_REPORT_0.3.1.md`](TEST_REPORT_0.3.1.md)。

## 1. 0.3.2 变更

| 项 | 变更 |
|---|---|
| Wi-Fi 默认状态 | 默认关闭，开关/功率写入 NVS |
| Wi-Fi 控制 | `CTRL_WIFI_ON/OFF`、`CTRL_WIFI_POWER(11)`，STAT 上报 `wifi_up` 与功率 |
| Wi-Fi 功率 | 2–20 dBm，默认 2；2 dBm 是 ESP-IDF API 下限 |
| OLED | 右上角 Wi-Fi 图标；关闭为扇形 + 斜杠，开启按发射功率显示 1–4 格 |
| OLED 频点 | `500k-2M`、`1M-8M`，避免与图标重叠 |
| 控制器模式 | 修复 `set_tdc()` 把 Listen-Only/Loopback 写回 Normal |
| 烧录 | 新增 `CTRL_DOWNLOAD(12)`；`--after=watchdog-reset` 自动回到应用 |
| 上位机 | 「设备 → Wi-Fi 设置…」开关 + 滑动条；开启前警告；主题菜单跟随主题 |
| 工具 | 新增 `tools/tosun_peer.py`，硬件验收支持 `--peer tosun` |

## 2. Wi-Fi 干扰结论

同接线、同配置、只切换 Wi-Fi：

| 场景 | TOSUN 收到 BusSpy | BusSpy 收到 TOSUN |
|---|---|---|
| Wi-Fi 开 | 0 帧（含错误帧） | 0 有效帧，`REC≈128`，持续 NO ACK |
| Wi-Fi 关 | 每 2 s 收到 `0x7F0` 探测帧 | 20/20 帧，计数正常 |

关闭 Wi-Fi 后同步发送成功，对端收到完整数据：

```text
TOSUN 2.403 ch0 CAN 0x123 [8] 11 22 33 44 55 66 77 88
```

降速 125k、TOSUN 通道 0–3 扫描、更换 MCP 模块、检查接线/终端均无效；
唯一有效变量是 Wi-Fi 射频开关。板级射频耦合需要硬件整改。

## 3. 测试结果

### 3.1 主机回归（UT）

`python -m BusSpyTool.tools.selftest`：

```text
all checks passed
```

包含新增的 `Stat.wifi_power_dbm` 编解码往返、Wi-Fi Mock 开关/功率、
`CTRL_DOWNLOAD` 控制路径。

### 3.2 GUI（`ui_acceptance_031.py`）

```text
RESULT 17 pass, 0 fail, 6 blocked
```

| 用例 | 结果 |
|---|---|
| GUI-01/02/06/07/08/09/12/13/14 | PASS（与 0.3.1 相同） |
| GUI-15 Wi-Fi 默认关 | PASS，UI 与设备均为关 |
| GUI-15 功率可调 | PASS，8 dBm 写入并显示在状态栏 |
| GUI-15 开关状态同步 | PASS，开启后状态栏 `Wi-Fi 开 · 8 dBm` |
| GUI-15 开启警告弹窗 | BLOCKED，需人工确认 |
| GUI-03/04/05/10/11 | BLOCKED，见 0.3.1 报告 |

截图：`docs/evidence/0.3.2/ui/00_wifi_default_off.png`、`00_wifi_on.png`。

### 3.3 硬件（`hw_acceptance_031.py --peer tosun`）

```text
RESULT 24 pass, 0 fail, 4 blocked
```

证据：`docs/evidence/0.3.2/hw/hw_acceptance_031.json`
（2026-12-10T15:56:15，firmware `0.3.2`）。

| 用例 | 结果 |
|---|---|
| HW-01/18 版本与能力清单 | PASS，`0.3.2` / `device`，端点 0 present、1–5 absent |
| HW-04 Classic 双向 | PASS，20/20 + 20/20 |
| HW-05 CAN-FD | PASS，12/16/32/64 B、BRS/无 BRS |
| HW-06 ID 边界 | PASS |
| HW-07 同步发送 | PASS，BUS_OFF 时失败 |
| HW-08 10/100 ms 周期 | PASS，6001 帧 p99=28 µs、601 帧 p99=47 µs，miss=0，tx_fail=1 |
| HW-09 周期控制 | PASS |
| HW-10 配置读回 | PASS，含 Listen-Only/Loopback |
| HW-11 过滤 | PASS |
| HW-12/13 E2E | PASS |
| HW-17 断连/重连 | PASS |
| HW-02/14/15/16 | BLOCKED（人工/长稳） |

## 4. 结论与遗留

- 0.3.2 主机回归、GUI 与单路硬件验收全部通过（24 pass / 0 fail / 4 blocked）；
- Wi-Fi 默认关闭、功率 2–20 dBm、OLED 指示、免按键下载均已实测；
- 0.3.2 发布包：`firmware/build/busspy-0.3.2.zip`
  SHA256 `2d369a99e0e6f0e2403c939720412edcf51205242ea10749f3691a2049cc54f9`；
- 遗留：HW-02（OLED 拔线）、HW-14（人工比对）、HW-15（Wi-Fi/LED 现场）、
  HW-16（1 h 长稳）；板级 Wi-Fi 射频耦合需要硬件整改。
