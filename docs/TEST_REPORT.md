# BusSpy 产品化测试报告（汇总）

- 日期：2026-12-02
- 固件：`firmware/`（MCP2518FD + BSTP over UART0 + 原生 USB CDC + 周期引擎）
- 上位机：`BusSpyTool`（GUI/CLI）
- 硬件：ESP32-S3-N16R8 + MCP2518FD Pro（ATA6560）+ USBCANFD CAN0
- 总线：500 kbit/s 仲裁，2 Mbit/s 数据，ISO CAN-FD，两端 120 Ω
- 接线：USBCANFD CAN0 DB9 **7=CAN_H、2=CAN_L**；MCP **8=CH、4=CL**（7↔8、2↔4 交叉）；共地
- 默认策略：**TDC Off**

> 手工逐条执行见 [`MANUAL_TEST_CASES.md`](MANUAL_TEST_CASES.md) 和
> [`manual_test_cases.html`](manual_test_cases.html)。

## 0. 夜间长测结论（2026-12-02 18:46 – 12-03 09:30）

**结论：PASS**，14.721 小时无人值守，52,928 个 1 Hz 采样点。

| 指标 | 结果 |
|---|---|
| 时长 | 14.721 h |
| 链路断开 | 无 |
| 上位机 RX | 1,059,887 帧（约 20.02 fps） |
| 设备 RX / TX | 1,061,351 / 9,021,144 帧 |
| 设备 TX 速率 | 约 170.21 fps（3 个周期槽） |
| `tx_fail` | 0 |
| `cyc_miss` | 0 |
| 最大 TEC / REC | 0 / 0 |
| 主机 seq_gaps / bad | 0 / 0 |
| 对端进程重启 | 0 |
| 采样间隔 | 平均 1.001 s，最大 2.02 s，无 >2.5 s 停顿 |

测试配置：

- ESP32 走原生 USB CDC `/dev/ttyACM1`；
- USBCANFD `/dev/ttyACM0` 模拟 ARXML 对端；
- ARXML：`SDB326101_ADCU11...arxml`，消息 `AdcuZCUCANFD1Fr34`（`0x1C2`，FD/BRS 64B，50ms）；
- ESP32 周期槽：`0x123` 经典 10ms、`0x124` FD/BRS 64B 20ms、`0x125` 扩展帧 50ms；
- 输出目录：`~/busspy_overnight/20261202_1846/`（`samples.csv`、`host.log`、`peer.log`、`SUMMARY.md/json`）。

说明：

- 本次长测使用的是旧固件：`jitter_p99_us` / `bus_load_permille` 当时未实现，
  报告中的 0 不代表实测抖动/负载。当前固件已补 p99 抖动、`rx_drop` 和
  估算总线负载，需重新烧录后台架复测。
- 当前烧录固件的 RX_FRAME `seq` 仍为 0；源码已改为递增序列并增加 HELLO
  能力位，但这次长测未重新烧录，因此 `seq_gaps=0` 不能作为序列连续性证据。
- `peer.log` 因 Python 输出缓冲为 0 字节；对端发送量由主机 RX 和设备计数交叉验证。
- 设备 RX 是固件开机累计值，比本次主机 RX 多 1,464 帧（测试前已有流量）；不是本次测试丢帧
  （当时 `rx_drop` 尚未实现，不能据此判断 FIFO 溢出）。

## 0.1 审阅修复台架验证（2026-12-03）

针对 [`REVIEW_RECOMMENDATIONS.md`](REVIEW_RECOMMENDATIONS.md) 的 P0 项，
使用新固件和 ZQWL USBCANFD 对端执行
`tools/verify_review_fixes.py`，全部通过：

| 检查 | 结果 |
|---|---|
| HELLO 声明 RX_SEQ 能力 | PASS |
| 对端 FD/BRS 64B 20ms 帧 | 接收 104 帧，`seq_gaps=0` |
| 硬件接收时间戳 | 单调递增，相邻中位数 20.00 ms |
| `rx_drop` | 0 |
| 估算总线负载 | 1.7%（64B/20ms 对端流量） |
| 周期发送 p99 抖动 | 14–35 µs（10 ms 槽，混合 sleep + 微秒级忙等） |
| BUS_OFF / BUS_ON | CTRL_ACK (5,0)/(4,0)；离线期间 TX 被拒绝，恢复成功 |
| RESET | CTRL_ACK (3,0)；周期槽和 TX 计数清零 |
| RX 批量打包 | 1 ms 对端突发：522 帧 / 132 包，最大 6 帧/包，平均 3.95 帧/包，`seq_gaps=0`、`bad=0` |
| 边界校验 | 包尾多余字节、帧 padding 缺失/非零均被拒绝；串口流缓冲上限 64 KB |
| 通道数据库 | 通道 0/1 同 ID 分别解码；未知通道不借用其他通道定义 |

说明：ESP-IDF 的 FreeRTOS tick 上限为 1 kHz；2 kHz 配置会被 Kconfig 拒绝并回落到 100 Hz，正是这次看门狗问题的根因。周期任务改为在到期前约 2 ms 用 `vTaskDelay` 休眠，最后 2 ms 用 `esp_timer_get_time()` 忙等，10 ms 槽实测 p99 14–35 µs，已达到 <500 µs 目标；代价是高周期发送时会占用一个核的一部分 CPU。总线负载
仍是按帧位时间估算，不是控制器硬件测量。

## 0.2 ARXML 多通道 / 模拟节点（2026-12-03）

使用 180 MB 的 `SDB326101_ADCU11` ARXML 验证：

| 项目 | 结果 |
|---|---|
| CAN 通道 | 8 个：ZCU_CANFD1、ChassisCANFD1、SafetyCANFD13–17、ADRedundancyCANFD |
| 报文 | 581 帧；默认通道 ZCU_CANFD1 上 81 帧（TX 42 / RX 39） |
| 节点 | 20 个，含 ADCU11、BCM、PSCM、DHU、FLR、FSRL、SODL 等 |
| 方向 | ADCU `FramePort_Out` = TX；`FramePort_In` 的报文名前缀为对端发送方 |
| 加载 | cantools + native 路由元数据约 7.7 s；纯 Python 回退约 11.3 s；带模态进度条，界面不卡死 |
| 示例 | ZCU 上勾选 BCM：TX 5 / RX 76；Chassis 上勾选 BCM：TX 3 / RX 33 |
| 解码 | 按报文名取 cantools 对象，跨通道同 ID 不再解错 |

说明：这是解析/角色选择验证，不是总线台架测试。没有 ARXML 时仍保持
“用户填什么就发什么、总线上的帧自动接收”的 raw 模式。

### 0.3 原生 C++ ARXML 路由元数据（Phase 2a，2026-12-03）

`native/src/xml_reader.cpp` + `native/src/arxml_parser.cpp` 通过 C ABI
`bs_arxml_scan` 输出通道/节点/帧路由 JSON；信号仍由 cantools 解析。

| 项目 | 结果 |
|---|---|
| 真实 ADCU11 ARXML（175 MB） | 8 通道 / 20 节点 / 581 帧，与 Python 解析逐字段对比 0 mismatch |
| native 元数据扫描 | 约 0.7 s（Python 扫描约 3.9 s） |
| CanDatabase 完整加载 | native 元数据 + cantools 信号约 7.3 s（纯 Python 回退约 11.3 s） |
| 控制单元测试 | `mini.arxml`：ECU、8 通道、TX/RX、FD、长度全部通过 |
| 回退 | 无 native 库、缺少 `bs_arxml_scan` 符号、扫描异常时回退 `parse_arxml_network` |

说明：Phase 2a 只搬路由元数据，ARXML 信号解析/编解码仍在 cantools；
Phase 2b 再做 native signal tree/compu，并用差分测试 gate。

### 0.4 Linux / Windows native ARXML 实测

同一份 ADCU11 ARXML（581 帧 / 8 通道 / 20 节点）：

| 项目 | Linux (g++ 11.4) | Windows (MSVC 19.44) |
|---|---|---|
| CTest | 1/1 passed | 1/1 passed |
| native 元数据扫描 | 0.670 s | 1.261 s |
| Python 元数据扫描 | 4.101 s | 3.658 s |
| 字段差异 | 0 | 0 |
| CanDatabase 完整加载 | 7.27 s | 8.58 s |
| Python core selftest | all passed | all passed |

Linux 构建：`tools/build_native.sh`（Ninja）。
Windows 构建：`tools/build_native.ps1`（Visual Studio 17 2022 + 自带 CMake），
输出 `data/native/win-x86_64/busspy_db.dll`。
Windows 完整加载的 cantools 告警来自同一 ID 跨通道覆盖，属于已知的
cantools 索引行为；native 路由元数据按通道保留，不受影响。

### 0.5 信号收发、通道绑定与 E2E（2026-12-03）

- 发送页新增 **ARXML 通道** 选择；加载 ARXML/DBC 后物理通道自动绑定
  **CAN-FD 1**，没有数据库时仍保持 raw CAN-FD 1。
- 发送页新增 **信号编辑**：按报文列出全部信号，双击修改物理值，
  编码后回填原始帧；支持一次发送和周期发送。
- 信号页新增 **加载当前通道 RX 信号**，通道切换后自动加载
  ADCU 发往模拟节点的信号；显示实时物理值、更新次数和 E2E 状态。
- E2E 从 ARXML `END-TO-END-PROTECTION-SET` + `SYSTEM-SIGNAL-GROUP`
  自动解析，映射到报文信号；旧 `.py` 生成类仅作为兼容导入。
- E2E：G（E40）、Profile 1/4/11 算法；E2E 帧的周期发送由上位机线程
  按周期更新 counter/CRC（不是固件本地周期），非 E2E 帧仍走固件
  `CYC_SET`。E2E RX Check 显示 `OK/FAIL`。
- Host Down：3 秒没有主机包后，固件清除周期槽并停止 TX，避免上位机
  断开后继续向总线发周期帧。

### 0.6 动态 CAN-FD 位时序与 NVS（2026-12-04）

- `CFG_SET` 不再固定 500k/2M/80%；
- 固件按 40 MHz 计算仲裁/数据段 BRP、TSEG1/TSEG2/SJW；
- 支持仲裁 10–1000 kbit/s、数据 50–8000 kbit/s、采样点 50–95%；
- 成功配置写入 NVS，上电自动恢复；
- 主机周期任务仍统一使用 MCP 同步时基。

实测 ACK：

```text
500/2000  -> status=0
250/500   -> status=0
1000/2000 -> status=0
1000/5000 -> status=0
1000/8000 -> status=0
```

测试后恢复：

```text
500/2000  -> status=0
p99 jitter = 42 µs, cyc_miss=0
```

说明：以上是控制面/ACK 验证；不同速率下的总线误码率和 5/8 Mbps
长稳仍需台架对端按对应速率实测。raw timing、Listen-Only/Restricted、
终端电阻控制尚未实现。

### 0.7 UART0 文本命令（2026-12-04）

- `help`：列出基础命令；
- `stat`：输出版本、状态、计数器、周期槽、TEC/REC、时钟同步和 CLKO；
- `reset`：重启 ESP32。

实测输出：

```text
BusSpy 0.1.0
state=READY host=DOWN
rx=0 tx=0 fail=0
cyc_slots=0 cyc_miss=0 p99=0 us
TEC=0 REC=0
clock_valid=1 offset=-186052 us drift=31 ppm clko=3994655 Hz
```

BSTP 二进制协议与文本命令共用 UART0；二进制帧仍按 `BSTP` magic 解析。
TDC 仍由 GUI/`CFG_SET` 配置，`tdc off` 不是串口命令。

## 1. 本轮完成的功能

| 功能 | 状态 |
|---|---|
| MCP2518FD 500k/2M FD 驱动 | ✅ |
| 内部回环、FD 64B/BRS 回环 | ✅ |
| BSTP over UART0（HELLO/TX/RX/STAT/CFG） | ✅ |
| TDC Off/Auto/Manual + TDCO 扫参 | ✅ |
| 周期发送引擎（CYC_SET，10ms 级） | ✅ |
| 串口过滤 + 设备友好名 | ✅ |
| HELLO 握手，错误端口不再假连接 | ✅ |
| OLED `HOST UP/DOWN` | ✅ |
| 应用图标（BusSpy 板卡） | ✅ |
| 原生 USB CDC（TinyUSB） | ✅ 枚举 + BSTP 收发通过 |

![BusSpy 应用图标](images/test-report/app-icon.png)

## 2. 测试结果汇总

| ID | 测试项 | 结果 | 备注 |
|---|---|---|---|
| M-01 | GUI 连接 | ✅ | `/dev/ttyACM1`，115200 |
| M-02 | STAT | ✅ | uptime 增长，TEC/REC=0 |
| M-03 | TDC Off | ✅ | CFG_ACK status=0 |
| M-04 | TDC Auto | ✅ | CFG_ACK status=0 |
| M-05 | TDC Manual | ✅ | CFG_ACK status=0 |
| M-06 | TDC 校准 | ✅ | 建议 TDCO=6，约 5.1s |
| M-07 | 经典发送 | ✅ | USBCANFD 收到 `0x123` |
| M-08 | FD 不加速 | ✅ | 64B，FD |
| M-09 | FD/BRS | ✅ | 64B，FB |
| M-10 | 经典接收 | ✅ | Trace 显示 `0x321` |
| M-11 | FD/BRS 接收 | ✅ | Trace 显示 `0x322`，20/20 |
| M-12 | OLED 状态 | ✅ | 数字/两列左对齐 |
| M-13 | 非法配置 | ✅ | 250k 返回 `status=1`，配置不变 |
| M-14 | 断开/重连 | ✅ | STAT 继续 |
| M-15 | 周期发送 | ✅ | 10ms 实测 119 帧，平均 9.999ms，miss=0 |
| M-16 | 扩展帧发送 | ✅ | `0x18FF1234x` |
| M-17 | 扩展帧接收 | ✅ | `0x18FF5678x` |

## 3. 自测记录

### 3.1 HELLO / 串口过滤

```text
candidates: [('/dev/ttyACM1', 'BusSpy ESP32-S3 (/dev/ttyACM1)')]
connect: True
```

- 下拉框只显示 ESP32 设备，`/dev/ttyS*` 和 USBCANFD 被过滤；
- 连接必须收到 `HELLO_ACK`，否则失败。

### 3.2 发送 / 周期引擎

```text
tx classic True
tx fd True
tx fd/brs True
tx ext True
stat cycle: tx_fail=0, cyc_slots_active=1, cyc_miss=0
stat stop:  cyc_slots_active=0
peer: frames=133, avg_interval=9970.7 us, min=1212.6 us, max=31583.8 us
```

### 3.3 接收

```text
0x321 经典 8B   -> 10/10
0x322 FD/BRS 64B -> 10/10
0x18FF5678 扩展 8B -> 10/10
```

### 3.4 TDC 校准

```text
calibrate ConfigAck(status=0, tdc_mode=2, tdc_offset=6,
                    sample_point=80, arb_kbps=500, data_kbps=2000,
                    recommended=6)
elapsed 5.1s
```

- 默认 Off；
- 扫参只返回建议值，用户点“应用并下发”才生效；
- 自动 TDC 在短台架 2M 双向并发时偶发超时，当前默认 Off。

## 4. 原生 USB CDC

TinyUSB 已接入并**实测通过**：

```text
lsusb: 303a:4001 BusSpy BusSpy CAN-FD
by-id: usb-BusSpy_BusSpy_CAN-FD_C49E7E38477C-if00 -> /dev/ttyACM1
```

原生 USB 口测试结果：

```text
connect True
tx classic True
周期 10ms: peer frames=120, avg_interval=10016.9 us
RX 0x321 经典 5/5
RX 0x322 FD/BRS 64B 5/5
RX 0x18FF5678 扩展 5/5
```

注意：原生 USB 是应用 CDC，不能用于 ROM 烧录。烧录仍要接回 CH343P
（VID `1a86`），或显式传 CH343P 端口；`tools/flash_firmware.sh` 会自动
优先选 `303a`，烧录前要确认。

## 5. 已知问题

1. UART0 同时承载日志和 BSTP，日志会插在二进制包之间；主机靠 magic 重同步。
2. TDC 自动模式不是所有线束都稳定；默认 Off，5/8Mbps 需重新扫参。
3. CFG_SET 当前只接受 500k/2M/80%，其他速率返回 status=1。
4. 周期引擎已完成 10 ms 短测（p99 14–35 µs）和 30 s 连续测试
   （p99 11 µs、`cyc_miss=0`）；1 h 长稳仍未复测。总线负载是位时间
   估算值，不是硬件测量。
5. 原生 USB 已通过；烧录仍需 CH343P，不能通过应用 CDC 进入 ROM 下载模式。
6. MCP 运行中掉电：SPI 连续 3 次失败后 STAT 报 `DEVICE MISSING` 并自动重试；
   只断 ATA6560 的 5V 而控制器 SPI 仍正常时，固件每 2 s 发一个零长度
   `0x7F0` 探测帧，连续 3 次无 ACK 后 STAT 报 `BUS FAULT`（err_state=5），
   5V 恢复后探测成功后自动清除。总线上没有其他节点时也会报该状态，
   因为单节点总线本来就没有 ACK。

## 6. 结论

P0/P1 产品化功能完成：经典 CAN、CAN-FD 64B/BRS、BSTP、TDC 配置/扫参、
周期发送、扩展帧、OLED 状态、原生 USB CDC 和上位机信号编辑/E2E 已验证。
下一阶段是 1 h 长稳、固件侧 pre-TX E2E、多物理通道和 5/8 Mbps 标定。
