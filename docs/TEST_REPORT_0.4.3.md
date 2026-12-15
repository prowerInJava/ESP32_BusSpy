# BusSpy 固件 0.4.3 实机测试报告

- 测试日期：2026-12-14
- 固件：0.4.3，四个发布变体
- 上位机：1.2.0.0（新增电源策略显示）
- 测试设备：ESP32-S3-N16R8 开发板，当前装配两颗 MCP2518FD
- 对端：同星 USB-CANFD，序列号 `7035383B263B11BF`
- 烧录方式：CH343P USB-UART `/dev/ttyACM2`，应用原生 USB CDC `/dev/ttyACM0`
- 证据目录：`docs/evidence/0.4.3/`

> 单路固件按用户确认的兼容方法烧录到当前双路硬件上测试，只使用物理端点 0；双路固件使用端点 0 和 3。没有把单路固件在双路板上的结果表述为原生单路板验收结果。

## 1. 总体结果

| 变体 | 固件身份 | 端点 0 硬件验收 | 真实上位机 | 电源策略 | 结论 |
|---|---|---|---|---|---|
| `single-sleep` | 0.4.3 / BSP-HW-0.1.0 / `[0]` | 24 PASS / 0 FAIL / 4 BLOCKED | Trace 20 帧 FD/BRS | 140 秒内捕获进入深睡日志 | 自动化通过，附已知限制 |
| `single-no-sleep` | 0.4.3 / BSP-HW-0.1.0 / `[0]` | 24 PASS / 0 FAIL / 4 BLOCKED | Trace 20 帧 FD/BRS | 140 秒未睡眠，USB 重连成功 | 自动化通过，附已知限制 |
| `dual-sleep` | 0.4.3 / BSP-HW-0.2.0 / `[0,3]` | 24 PASS / 0 FAIL / 4 BLOCKED | Trace 两路均有流量 | 监控中串口断开、USB 消失；待复测 | 部分通过 |
| `dual-no-sleep` | 0.4.3 / BSP-HW-0.2.0 / `[0,3]` | 24 PASS / 0 FAIL / 4 BLOCKED | Trace 两路均有流量 | 140 秒未睡眠，USB 重连成功，策略为 `no-sleep` | 基础验收通过；通宵 GUI 保活通过，整夜满载压测无效 |

四个 ZIP 已构建、打包并核对 SHA256；四个变体的端点 0 硬件验收均已完成，但实机验收仍有未执行项和已知硬件过滤清除问题，不能表述为“全部通过”。

## 2. 测试方法

1. 每个变体从对应 `firmware/build-idf-<variant>` 烧录，不擦除 NVS。
2. 通过 `DEVICE_INFO` 核对固件版本、硬件 profile、present 端点和电源策略，不按固件版本猜端点。
3. 运行既有 `tools/hw_acceptance_031.py`，使用 `--expect-version 0.4.3 --quick`；该脚本自动覆盖端点 0。
4. 双路变体额外用同星通道 1 验证 BusSpy 端点 3 的外部总线收发。
5. 打开真实 Ubuntu GNOME 上位机，通过 GUI 连接并发送 Loopback FD/BRS 流量，截取 Trace、统计和逐通道统计页面。
6. 通过 CH343P 串口监控自动深睡日志；no-sleep 变体在监控结束后重新连接应用 USB，确认设备仍存活。
7. 所有结论以 JSON、串口日志和截图为证据；脚本失败或未执行的项目不标为通过。

## 3. 端点 0 硬件验收

已完成变体的共同结果：

| 项目 | 结果 |
|---|---|
| 固件版本、能力来源、DEVICE_INFO | PASS |
| 硬件 profile 与 present 端点 | PASS |
| 电源策略 TLV 与显示文本 | PASS |
| 未装配端点配置/发送拒绝 | PASS |
| 配置类型/模式/raw 回读 | PASS |
| 正常总线同步发送、离线同步发送 | PASS |
| Classic 对端到设备 | 20/20 |
| Classic 设备到对端 | 20/20 |
| FD 12/16/32/64 + BRS/no-BRS | PASS |
| CAN ID 边界与非法 ID 拒绝 | PASS |
| 软件过滤器 | `delivered=0 filtered=10` |
| 硬件过滤器 | `blocked=0 passed=10` |
| E2E pre-TX | PASS |
| E2E 正常帧 / CRC 错误拒绝 | PASS |
| 10 ms 周期发送 | 约 500 帧，`miss=0` |
| 100 ms 周期发送 | 约 50 帧，`miss=0` |
| 周期暂停/恢复/删除 | PASS |
| 上位机断开/重连 | PASS |
| OLED 人工用例、串口/OLED 同步、Wi-Fi 客户端/LED、1h 长稳 | BLOCKED |

证据：

- `evidence/0.4.3/single-sleep/hw_acceptance_031.json`
- `evidence/0.4.3/single-no-sleep/hw_acceptance_031.json`
- `evidence/0.4.3/dual-sleep/hw_acceptance_031.json`
- `evidence/0.4.3/dual-no-sleep/hw_acceptance_031.json`

### HW-11 软件过滤失败定位与残留问题

首轮脚本按“硬件过滤 → 清除硬件过滤 → 软件过滤”的顺序执行，软件过滤阶段出现 `delivered=0 filtered=0`。进一步隔离测试得到：

| 测试顺序 | filtered | delivered_blocked | delivered_after_clear | 结果 |
|---|---:|---:|---:|---|
| 仅软件过滤，无前置硬件过滤 | 10 | 0 | 1 | PASS |
| 硬件过滤添加并清除后再测软件过滤 | 0 | 0 | 0 | FAIL |
| 上述失败后再执行 BUS_OFF/BUS_ON | 0 | 0 | 0 | FAIL |

结论：主机侧软件过滤逻辑本身正确；当前固件在清除硬件过滤并重新应用控制器配置后，外部总线接收可能停止，直到 MCU 复位。该残留问题未在 0.4.3 中修复。验收脚本已将两个独立过滤用例改为先软件、后硬件，避免状态污染，但这不代表“硬件过滤清除后继续接收”已经通过。

证据：

- `evidence/0.4.3/single-no-sleep/software-filter-isolated.json`
- `evidence/0.4.3/single-no-sleep/software-filter-probe.json`
- `evidence/0.4.3/single-no-sleep/software-filter-probe-recovered.json`

## 4. 双路端点 3 外部总线专项

`dual-sleep` 端点 3 连接同星通道 1，500 kbit/s 仲裁段、2 Mbit/s 数据段、ISO CAN-FD。

| 方向 | 测试帧 | 结果 |
|---|---|---|
| 同星 → BusSpy | Classic 8 字节 | PASS |
| 同星 → BusSpy | FD 12/16/32/64，BRS | PASS |
| 同星 → BusSpy | FD 12，no-BRS | PASS |
| BusSpy → 同星 | Classic 8 字节 | PASS |
| BusSpy → 同星 | FD 12/64，BRS | PASS |
| BusSpy → 同星 | FD 12，no-BRS | PASS |

证据：`evidence/0.4.3/dual-sleep/dual-sleep-endpoint3.json`、`evidence/0.4.3/dual-no-sleep/dual-no-sleep-endpoint3.json`。

## 5. 真实上位机与截图

### single-sleep

设备能力为 `BSP-HW-0.1.0`、端点 `[0]`、`power_policy=auto-sleep`；Trace 显示 20 帧 CAN-FD/BRS，底部状态显示“自动深睡”。

![single-sleep Trace](evidence/0.4.3/single-sleep/single-sleep-trace.png)

![single-sleep 统计](evidence/0.4.3/single-sleep/single-sleep-statistics.png)

### single-no-sleep

设备能力为 `BSP-HW-0.1.0`、端点 `[0]`、`power_policy=no-sleep`；Trace 显示 20 帧 CAN-FD/BRS，底部状态显示“免深睡”。

![single-no-sleep Trace](evidence/0.4.3/single-no-sleep/single-no-sleep-trace.png)

![single-no-sleep 统计](evidence/0.4.3/single-no-sleep/single-no-sleep-statistics.png)

### dual-sleep

设备能力为 `BSP-HW-0.2.0`、端点 `[0,3]`、`power_policy=auto-sleep`；Trace 中 CAN-FD 1 和 CAN-FD 2 均有流量，底部状态显示“自动深睡”。

![dual-sleep Trace](evidence/0.4.3/dual-sleep/dual-sleep-trace.png)

![dual-sleep 统计](evidence/0.4.3/dual-sleep/dual-sleep-statistics.png)

![dual-sleep 端点 0 统计](evidence/0.4.3/dual-sleep/dual-sleep-statistics-0.png)

![dual-sleep 端点 3 统计](evidence/0.4.3/dual-sleep/dual-sleep-statistics-3.png)

统计页与 Trace 的展示口径不同：统计页的“上位机侧”按所选通道计数，Trace 固定聚合模式会合并同 ID 的 Tx/Rx 记录；本次截图不把统计页的 Loopback 接收计数作为外部总线验收依据，外部收发以第 3、4 节的对端结果为准。

### dual-no-sleep

设备能力为 `BSP-HW-0.2.0`、端点 `[0,3]`、`power_policy=no-sleep`；Trace 中 CAN-FD 1 和 CAN-FD 2 均有流量，底部状态显示“免深睡”。

![dual-no-sleep Trace](evidence/0.4.3/dual-no-sleep/dual-no-sleep-trace.png)

![dual-no-sleep 统计](evidence/0.4.3/dual-no-sleep/dual-no-sleep-statistics.png)

![dual-no-sleep 端点 0 统计](evidence/0.4.3/dual-no-sleep/dual-no-sleep-statistics-0.png)

![dual-no-sleep 端点 3 统计](evidence/0.4.3/dual-no-sleep/dual-no-sleep-statistics-3.png)

统计页与 Trace 的展示口径不同：统计页的“上位机侧”按所选通道计数，Trace 固定聚合模式会合并同 ID 的 Tx/Rx 记录；本次截图不把统计页的 Loopback 接收计数作为外部总线验收依据，外部收发以第 3、4 节的对端结果为准。

## 6. 深睡与 no-sleep 保活

| 变体 | 监控时长 | 结果 | 证据 |
|---|---:|---|---|
| `single-sleep` | 140 s | 捕获 `Entering deep sleep` | `single-sleep-sleep-result.json` |
| `single-no-sleep` | 140 s | 未进入深睡，USB 重连成功，策略为 `no-sleep` | `single-no-sleep-sleep-result.json` |
| `dual-sleep` | 180 s | 串口读取异常断开，随后 USB 设备消失；脚本未形成标准结果，待复测 | 监控任务输出与串口日志 |
| `dual-no-sleep` | 140 s | 未进入深睡，USB 重连成功，策略为 `no-sleep` | `dual-no-sleep-sleep-result.json` |

## 7. 上位机 1.2.0.0 发布包

| ZIP | SHA256 |
|---|---|
| `BusSpyTool-1.2.0.0-win-x86_64.zip` | `46d475bbd23b2c07f716f11574b67fcce2660457ede5d27449fe175d65357308` |
| `BusSpyTool-1.2.0.0-linux-x86_64.zip` | `c11ce8e82be2fae896484f7ba9a18cc36f5cf742b75bdf4062f9ef7d0e36d93f` |

两个包内 `HOST_VERSION` 均已核对为 `1.2.0.0`。

## 8. 固件发布包 SHA256

| ZIP | SHA256 |
|---|---|
| `busspy-0.4.3-single-sleep.zip` | `0877f6310dd50b452671804505470d2ca7a76ce4b0159fdd16095eb200278d10` |
| `busspy-0.4.3-single-no-sleep.zip` | `a819cbe7acd33bca9f275f88a0f2b6e63c9a541f03b99123c3bee59a14585dd7` |
| `busspy-0.4.3-dual-sleep.zip` | `09e63022239010dc04196a2029a6c5e1ee50010fcab7fb1ecebf3b906b77e917` |
| `busspy-0.4.3-dual-no-sleep.zip` | `1f2cbfc82d76005a7189d03288ddb74426bd7521f3593a8e3d121c0d4aef4ba6` |

## 9. 未执行与限制

- 清除硬件过滤后外部接收停止的残留问题未修复。
- MCP 5V 缺失且热点闲置的深睡路径未做硬件故障注入。
- 1 小时长稳未执行。
- Wi-Fi 客户端、LED 现场状态和 OLED 人工用例未执行。
- 单路变体在双路板上验证，不等同于原生单路 PCB 验收。
- `dual-sleep` 深睡监控复测尚未形成标准结果。
- `dual-no-sleep` 通宵 GUI 与双路帧负载压力测试已执行；GUI 保活通过，但外部双向负载在约 22 分钟后因压测脚本序号溢出停止，不能作为整夜满载通过证据。
- `pr.md` 与 `docs/SESSION_HISTORY.md` 仅保留本地，不纳入 Git。

## 10. 双路免深睡通宵 GUI 压力测试

- 开始时间：2026-12-14 18:30:53（Ubuntu 本地时间）；
- 结束时间：2026-12-15 09:00:04；
- 固件：`dual-no-sleep` / `0.4.3` / `BSP-HW-0.2.0` / 端点 0、3；
- 上位机：Linux GNOME 真实 GUI，版本 `1.2.0.0`；
- 对端：同星 USB-CANFD 两通道，500 kbit/s 仲裁段、2 Mbit/s 数据段、ISO CAN-FD；
- 负载：两路双向周期帧、每 10 分钟一轮 60 秒突发帧、Classic/FD 8/12/16/32/64、BRS/no-BRS；
- 交互：自动切换 Trace、发送、统计、日志页，切换统计通道，Trace 固定/滚动模式切换，暂停/恢复采集；
- 监控：每 10 秒记录 GUI 心跳、Trace 计数、缓冲、USB 连接、固件统计、内存、线程和报文序号；
- 证据目录：`docs/evidence/0.4.3/overnight-gui-stress/`。

### 10.1 结论

| 项目 | 结果 | 说明 |
|---|---|---|
| GUI 整夜保活 | PASS | 实际运行 52,151.4 秒（14 小时 29 分），5,210 次心跳全部保持 USB 连接；UI tick 最大间隔 103.2 ms，P99 100.0 ms |
| 整夜双向满载 | FAIL | 外部双向负载在 2026-12-14 18:52:56、约 22 分 03 秒后停止；原因是压测脚本把递增 `index` 直接打包进 16 位字段，达到 65,536 后抛出 `struct.error` |
| USB / BSTP 链路 | PASS | 初始配置后无 USB 断连；两路主机侧 `bad_packets=0`、BSTP `seq_gaps=0` |
| 固件状态 | PASS，附负载问题 | 两路全程 `ACTIVE`；突发阶段 `cyc_miss` 最大分别为 582 / 580，09:00 停止周期发送后的汇总为 0，停止前监控末值仍为 582 / 580 |
| Trace 完整采集 | PARTIAL | 共收 215,472 帧，100,000 帧缓存丢弃 115,472 帧（53.59%）；待处理队列最大 40,203 帧，`pending_dropped=0` |
| 内存稳定性 | PASS | 当前 RSS 从 210,528 KiB 增至最高 250,308 KiB，结束 250,308 KiB；进程峰值 `ru_maxrss=284,348 KiB`，线程数 3–4 |

这次结果证明上位机在真实 GNOME 桌面下连续运行超过 14 小时没有崩溃、USB 断连或界面线程停摆；但**不能表述为整夜满载压测通过**。外部负载只持续了约 22 分钟，之后 GUI 交互和连接监控继续运行到 09:00。

### 10.2 实际负载与报文完整性

外部负载停止前，两路合计同星发送成功 131,072 帧、上位机发送成功 131,072 帧。分通道接收与序号统计如下：

| 方向 | 通道 0 | 通道 3 |
|---|---:|---:|
| 同星 → BusSpy 有效接收 | 65,536 | 65,535 |
| BusSpy → 同星有效接收 | 35,512 | 33,843 |
| 同星接收方向序号缺口 | 30,023 帧 / 4,420 次 | 31,692 帧 / 4,030 次 |
| BusSpy 接收方向序号缺口 | 0 | 1 帧 |

同星接收方向缺口明显，说明当前突发负载下不能宣称双向无损；BusSpy 接收方向基本连续。主机侧 BSTP 包错误和序号断裂均为 0，缺口更可能来自同星 SDK 接收队列、轮询节奏或总线负载，而非上位机 BSTP 解析。

### 10.3 GUI 交互与资源

- 5210 次心跳中，Trace、发送、统计、日志页分别约 1,304 / 1,302 / 1,302 / 1,302 次；
- 固定 Trace 4,430 次采样，滚动 Trace 780 次采样；
- 暂停采集状态出现 261 次采样，之后均恢复；
- UI tick 平均间隔 49.6 ms，P95 96.1 ms，P99 100.0 ms，最大 103.2 ms；
- 外部负载停止后约 14 小时 6 分内，RSS 稳定在 249,612–250,308 KiB，未见持续增长；
- 控制台除初始配置时的一次断开/重连外，没有夜间断连记录。

### 10.4 证据与限制

- 汇总：`evidence/0.4.3/overnight-gui-stress/overnight-gui-summary.json`；
- 分析：`evidence/0.4.3/overnight-gui-stress/overnight-gui-analysis.json`；
- 心跳：`evidence/0.4.3/overnight-gui-stress/overnight-gui-monitor.jsonl`；
- 最终 Trace：`evidence/0.4.3/overnight-gui-stress/overnight-final-trace.png`；
- 最终统计：`evidence/0.4.3/overnight-gui-stress/overnight-final-statistics-0.png`、`overnight-final-statistics-3.png`。

限制：

1. 19:01 之后的周期性 X11 截图多为空白，只有启动和最终截图可用于目视确认；GUI 心跳和计数器仍完整。
2. `overnight-final-statistics-3.png` 因异步 STAT 刷新未完成，画面仍显示 CAN-FD 1；通道 3 数据以 JSON 心跳和汇总为准。
3. 压测脚本已修正为 `index & 0xFFFF`，并增加负载线程死亡后立即结束测试的 watchdog；该脚本位于忽略的 `build/` 目录，不属于发布代码。
4. 本次使用合成 ADCU 风格 ID 和负载，没有加载 E40 ARXML 数据集。

### 10.5 后续建议

- 使用修正后的脚本重跑整夜双向负载，才能形成完整的满载验收结论；
- 调整 Trace 缓存/聚合策略或降低突发帧率，避免 100,000 帧缓存丢弃超过一半；
- 单独分析同星接收方向序号缺口，区分 SDK 队列丢帧、轮询丢帧和总线拥塞；
- 复核突发阶段固件 `cyc_miss=582/580` 的来源，确认是否与 USB 高负载或周期发送调度有关。
