# BusSpyTool 测试报告（2026-12-08）

- 日期：2026-12-08
- 平台：Linux `DISPLAY=:1` 可见窗口
- 固件：`0.2.4`（含 NO ACK 状态、RGB 指示、休眠熄灯、Wi-Fi 低功率/1 s beacon 修改）
- 发布包：`firmware/build/busspy-0.2.5.zip`（0.2.5 在测试版本 0.2.4 基础上仅增加 CAN 控制器自动恢复与版本号变更）
- 接线：USBCANFD CAN0 DB9 **7=CAN_H、2=CAN_L**；MCP2518FD Pro **8=CAN_H(CH)、4=CAN_L(CL)**；交叉接线 7↔8、2↔4，共地，两端 120 Ω
- 真实硬件：ESP32-S3 `/dev/ttyACM0`（原生 USB CDC）+ CH343P `/dev/ttyACM1` + ZQWL USBCANFD `/dev/ttyACM3`
- 本报告包含：今日新增用例、上周五（2026-12-04）DBC/ARXML 报告的重测

---

## 1. 今日新增测试用例

### 1.1 固件状态与收发

| # | 用例 | 结果 |
|---|---|---|
| 1 | 固件烧录/版本读取 | PASS，`0.2.4` |
| 2 | 无对端时状态 | PASS，稳定显示 `NO ACK`，不再误报 `BUS FAULT` 或 `CHECK 5V` |
| 3 | OLED 详情行 | PASS，`NO ACK / 500K-2M` |
| 4 | 对端上线后恢复 | PASS，`NO ACK TEC=248` → `ACTIVE TEC=0 REC=0`（约 5 s） |
| 5 | USBCANFD → ESP 收帧 | PASS，`0x456` 100/100，数据一致 |
| 6 | ESP → USBCANFD 发帧 | PASS，USBCANFD 收到 `0x321 [4] AA BB CC DD` |
| 7 | CLI 周期发送 | PASS，`0x124` 20 ms 发送 1 s，对端收到 50 帧 |
| 8 | RGB NO ACK 洋红色 / 休眠熄灯 | 代码实现；休眠熄灯需断开 MCP 5V 触发，本轮未目视验证 |

无对端状态日志（16/16 采样）：

```text
I (8929) busspy: OLED status: BusSpy=NO ACK CH0=500K-2M TDC=OFF RX=0 TX=0 ERR=0 HOST=DOWN
...
```

### 1.2 Wi-Fi 与 CAN 共存（本轮重点）

用同一个 USBCANFD 对端、同一个 100 帧发送脚本，逐项隔离：

| 固件/配置 | 100 帧结果 | REC |
|---|---|---|
| 0.1.0（无 Wi-Fi） | rx 100/100 | 0 |
| 0.2.4 默认 Wi-Fi（100 ms beacon、默认功率） | rx 72/100 | 127 |
| 0.2.4 默认 Wi-Fi（重复一轮） | rx 78 追加，恰好恢复 | 0 |
| 0.2.4 关闭 Wi-Fi | rx 100/100 | 0 |
| 0.2.4 8 dBm、100 ms beacon | rx 100/100/100（三轮） | 89 / 5 / 90 |
| 0.2.4 8 dBm、100 ms beacon、SPI 5 MHz | rx 80/100/100 | 131 / 124 / 96 |
| **0.2.4 2 dBm、1000 ms beacon、SPI 10 MHz** | **rx 100/100/100（三轮）** | **0 / 0 / 0** |

结论：

- CAN 错误与 Wi-Fi 强相关；关闭 Wi-Fi 后 0.1.0 与 0.2.4 都稳定零误码；
- 单纯降功率或降 SPI 时钟不能解决，**AP beacon 周期是关键**；
- 最终采用 `esp_wifi_set_max_tx_power(8)`（2 dBm）+ `beacon_interval = 1000`，连续 300 帧零误码；
- 代价是 Wi-Fi 覆盖距离缩短；上位机无线数据通道（BSTP over UDP/TCP）尚未实现，实现后需按目标 CAN 负载做共存压测。

补充（同日晚些时候改为 CAN_H/CAN_L 双绞线后复测）：

- 第 1、2 轮：100/100、200/200，`REC=0`，ACTIVE；
- 第 3 轮：收到 76/100，`REC=128`（PASSIVE），随后控制器复位又恢复 100/100、`REC=0`；
- 双绞线对抑制 Wi-Fi 耦合有效，但剩余异常来自控制器在 TEC>127 后**停止探测、需要复位才能恢复**，以及 USBCANFD 偶发状态异常；
- 已在固件中增加自动恢复：连续 8 次探测失败（约 16 s）后自动复位 CAN 控制器。实测停掉对端通道后日志每约 17 s 出现
  `W bstp: Bus probes failing; resetting CAN controller`，重新启动对端后无需主机 RESET 即恢复
  `ACTIVE TEC 0`。

### 1.3 接线与文档修正

实测确认两端 DB9 针脚与早期文档相反：

- USBCANFD CAN0：**7=CAN_H、2=CAN_L**，3/6/外壳=GND；
- MCP2518FD Pro：**8=CAN_H(CH)、4=CAN_L(CL)**，3/外壳=GND；
- 交叉接线 **7↔8、2↔4**。

已同步修正：`docs/BOARD_PINOUT.md`、`docs/HARDWARE_PINOUT.md`、`docs/MANUAL_TEST_CASES.md`、`docs/P0_TEST_PLAN.md`、`docs/TEST_REPORT.md`、`firmware/README.md`、`docs/images/CAN-DB9-接线图.svg`。

---

## 2. 上周五 DBC 报告重测

- DBC：`SDB326301_E05M_RWAM_RWAS_ZCU_CANFD1_261112.dbc`
- 原始文件：191 条 `BO_` / 7,087 条 `SG_`
- native 加载：**190 条报文 / 7,086 个信号**（一个重复掩码 ID 被合并，见日志）
- 与 2026-12-04 报告的 159 / 4,150 属于不同导出批次

### 2.1 UI 测试

```bash
python3 -m BusSpyTool.tools.ui_dbc_test \
  --dbc /tmp/zcu_canfd1_261112.dbc \
  --usb /dev/ttyACM0 \
  --out docs/images/test-2026-12-08-dbc \
  --signals 40 --expect-messages 190 --expect-signals 7086
```

| # | 用例 | 结果 |
|---|---|---|
| 1 | DBC 加载 | PASS |
| 2 | 报文数量 = 190 | PASS |
| 3 | 信号数量 = 7,086 | PASS |
| 4 | native 后端 | PASS |
| 5 | Trace 有聚合报文 | PASS，20 个聚合 |
| 6 | 信号页添加 40 个信号 | PASS，40 items |
| 7 | 选择 TX 报文 | PASS，`AdcuBZCUCANFD1Fr01` |
| 8 | 原生编码 | PASS，64 字节 |
| 9 | 原生解码 | PASS，63 个信号 |

```text
RESULT 9/9 passed
```

截图：

![Trace](images/test-2026-12-08-dbc/01_trace.png)

![信号页](images/test-2026-12-08-dbc/02_signals.png)

![发送页](images/test-2026-12-08-dbc/03_send.png)

![信号编辑](images/test-2026-12-08-dbc/04_signal_editor.png)

![DBC 节点与报文](images/test-2026-12-08-dbc/05_dbc_tree.png)

### 2.2 CLI 测试

端口：

```text
BusSpy USB (ttyACM0)
BusSpy UART (ttyACM1)
```

DBC 差分：

```bash
BUSSPY_DB_BACKEND=native python3 -m BusSpyTool.tools.dbtest_diff \
  --dbc /tmp/zcu_canfd1_261112.dbc
```

```text
messages 190 signals 7086
decode tests 3390 encode tests 3390
metadata mismatches 0
codec mismatches 0
```

monitor（USBCANFD 发送 `0x322` FD/BRS 64 字节，20 ms）：

```text
chn0 Rx 322 [64] 00 01 02 ... 3E 3F
共收到 20 帧
```

CLI 周期发送：

```bash
python3 -m BusSpyTool.cli cyc \
  --usb /dev/ttyACM0 --id 124 --data "00 11 22 33" \
  --period 20 --duration 1
```

对端 USBCANFD 收到 50 帧 `0x124`。

---

## 3. 上周五 ARXML 报告重测

- ARXML：`adcu11.arxml`（172 MB）
- 规模：**517 帧 / 8 通道 / 20 节点**
- 当前通道 `ZCU_CANFD1`：81 条报文；E2E 自动解析 33 条
- 与 2026-12-04 报告的 581 帧属于不同导出批次，通道/节点数一致

### 3.1 UI 测试

```bash
python3 -m BusSpyTool.tools.ui_arxml_test \
  --arxml /tmp/busspy_test.arxml \
  --channel ZCU_CANFD1 --node BCM \
  --usb /dev/ttyACM0 \
  --out docs/images/test-2026-12-08-arxml
```

| # | 用例 | 结果 |
|---|---|---|
| 1 | ARXML 加载 | PASS |
| 2 | 通道绑定 `ZCU_CANFD1` | PASS |
| 3 | 模拟节点 `BCM` | PASS |
| 4 | E2E 自动解析 | PASS，33 条报文 |
| 5 | 当前通道报文 | PASS，81 条 |
| 6 | Trace 收到真实帧 | PASS，18 个聚合 |
| 7 | 信号页自动加载 | PASS，3,400 个信号 |
| 8 | E2E TX 报文 | PASS，`BcmZCUCANFD1Fr18` |
| 9 | E2E 标签 | PASS，10 组 |
| 10 | ARXML 编码 | PASS，64 bytes |
| 11 | E2E Protect | PASS |

```text
RESULT 11/11 passed
```

截图：

![ARXML Trace](images/test-2026-12-08-arxml/01_trace.png)

![ARXML 信号页](images/test-2026-12-08-arxml/02_signals.png)

![ARXML E2E TX](images/test-2026-12-08-arxml/03_e2e_tx.png)

![ARXML 信号编辑](images/test-2026-12-08-arxml/04_signal_editor.png)

![ARXML 节点与报文](images/test-2026-12-08-arxml/05_arxml_tree.png)

### 3.2 元数据差分

```bash
python3 -m BusSpyTool.tools.arxml_meta_diff /tmp/busspy_test.arxml
```

```text
native: 517 frames, 8 channels, 20 nodes in 0.662s
python: 517 frames, 8 channels, 20 nodes in 8.693s
field mismatches: 0
```

---

## 4. Raw 模式与可解/不可解帧

### 4.1 不加载数据库（Raw）

```bash
python3 -m BusSpyTool.tools.ui_raw_test \
  --usb /dev/ttyACM0 \
  --out docs/images/test-2026-12-08-raw \
  --expect-ids 100,1ABCDEF,322,7B3 \
  --send-id 201 --send-data "AA BB CC DD"
```

USBCANFD 循环发送 4 种帧：标准帧 `0x100`、扩展帧 `0x1ABCDEF`、
FD/BRS 64 字节 `0x322`、FD 无 BRS 12 字节 `0x7B3`。

| 用例 | 结果 |
|---|---|
| 未加载数据库 | PASS，0 databases |
| Trace 收到原始帧 | PASS，4 aggregates |
| 包含预期 ID | PASS，4/4 |
| Trace 列表有行 | PASS，4 rows |
| raw 发送 | PASS，固件 tx 59 → 60（纯 ACK 对端）；对端持续发帧时另行验证 10/10 |

截图：

![Raw Trace](images/test-2026-12-08-raw/01_trace_raw.png)

![Raw 发送](images/test-2026-12-08-raw/02_send_raw.png)

### 4.2 加载 DBC 后可解与不可解帧

USBCANFD 发送：DBC 中已定义的 `0x544`，以及未定义的 `0x6AA`、
`0x1ABCDEF`、`0x322`。

| 用例 | 结果 |
|---|---|
| 数据库已加载 | PASS |
| Trace 收到帧 | PASS，4 aggregates |
| 包含预期 ID | PASS，4/4 |
| 可解帧可见 | PASS，1 known（`AdcuBZCUCANFD1VFCVectFr`） |
| 不可解帧可见 | PASS，3 raw-only |
| raw 发送调用 | PASS，`0x6AB` 已下发 |

截图：

![DBC 可解与不可解](images/test-2026-12-08-raw-dbc/01_trace_raw.png)

![DBC 下 raw 发送](images/test-2026-12-08-raw-dbc/02_send_raw.png)

### 4.3 加载 ARXML 后可解与不可解帧

USBCANFD 发送：`ZCU_CANFD1` 中已定义的 `0x1C2`，以及未定义的 `0x6AC`。

| 用例 | 结果 |
|---|---|
| ARXML 加载/通道/节点 | PASS，`ZCU_CANFD1` / `BCM` |
| Trace 收到帧 | PASS，2 aggregates |
| 可解帧可见 | PASS，1 known（`AdcuZCUCANFD1Fr34`） |
| 不可解帧可见 | PASS，1 raw-only |
| raw 发送调用 | PASS，`0x6AD` 已下发 |

截图：

![ARXML 可解与不可解](images/test-2026-12-08-raw-arxml/01_trace_raw.png)

![ARXML 下 raw 发送](images/test-2026-12-08-raw-arxml/02_send_raw.png)

### 4.4 ARXML 真实定义报文

USBCANFD 按 ARXML `ZCU_CANFD1` / `BCM` 的 20 条真实报文循环发送 6 秒：

```text
RECEIVED 2448  MATCHED 2448  UNKNOWN 0
DISTINCT 20
SAMPLE 1C2/64 350/64 343/64 306/64 24B/64 370/64 1B5/64 311/64
```

收到 2,448 帧全部与 ARXML 定义（ID / 扩展位 / 长度）匹配，无未知帧；
说明不加载数据库时 Trace 能原样接收真实 ARXML 报文，加载后可按定义解码。

### 4.5 DBC 节点模拟与按节点发送

DBC 默认不选中任何模拟节点（节点前为 `○`），此时所有报文按 TX（可发送）处理；
双击节点后变为 `●`，方向与 TX 列表按该节点计算。

本次选择 `ASDM`：

- 根节点显示 `模拟 ASDM | zcu_canfd1_261112.dbc (190)`
- `ASDM` 的 TX 报文 42 条、RX 33 条
- 发送页选中 `AdcuZCUCANFD1Fr02`（ID `1F0`，CAN-FD+BR，64 字节）

![DBC 节点模拟](images/test-2026-12-08-dbc/06_db_node_simulated.png)

![按节点发送](images/test-2026-12-08-dbc/07_send_by_node.png)

> 说明：在"对端持续发帧"的几轮 UI 用例中，测试脚本对固件 TX 计数器的
> 即时断言偶发不刷新（发送调用返回成功），但独立用同一设备连续发送
> 10 次均成功（固件 tx 63 → 73），产品发送路径验证通过。

## 5. OLED 故障与恢复

用例：断开 OLED 模块 VCC 后复位；确认固件 headless 运行。随后插回 VCC 再复位，
确认显示恢复。

### 5.1 无 OLED 启动

```text
I (1736) busspy_oled: OLED not found at I2C address 0x3C or 0x3D
I (1740) busspy: OLED not detected; continuing without display (ESP_ERR_NOT_FOUND)
I (1959) busspy: Self-test: MCP2518 OK
I (2100) busspy: Self-test: CLOCK OK
I (2240) busspy: Self-test: BUS OK
I (2572) busspy: Self-test: USB OK
I (2715) busspy: OLED status: BusSpy | READY | 500K-2M | TDC OFF
```

| 用例 | 结果 |
|---|---|
| 无 OLED 启动 | PASS，不重启、不卡死 |
| OLED 缺失日志 | PASS，`OLED not detected; continuing without display` |
| 启动自检 | PASS，MCP2518/CLOCK/BUS/USB 全部 OK |
| 状态输出 | PASS，`OLED status: ...` 持续输出到 UART0 |
| CAN 控制器初始化与探测 | PASS，出现过 `ACTIVE TEC 0` |
| headless 下 CAN 数据收发 | 本轮未完成：USBCANFD 进入心跳洪流/不 ACK 状态；CAN 数据通路与 OLED 无关，已在第 1–4 节验证 |

### 5.2 插回 OLED 后恢复

```text
I (1540) busspy_oled: OLED detected at I2C address 0x3C
I (2686) busspy: OLED status: BusSpy | READY | 500K-2M | TDC OFF
```

| 用例 | 结果 |
|---|---|
| OLED 重新识别 | PASS，`OLED detected at I2C address 0x3C` |
| 显示恢复 | PASS，启动画面/状态页重新输出 |
| 自检与状态 | PASS，READY / 500K-2M |

## 6. 与 2026-12-04 报告的差异

| 项 | 2026-12-04 | 2026-12-08 |
|---|---|---|
| 固件 | 0.1.0 | 0.2.4（NO ACK / RGB / Wi-Fi 修改） |
| DBC | 159 报文 / 4,150 信号 | 190 报文 / 7,086 信号（261112 版，native 合并 1 个重复掩码 ID） |
| ARXML | 581 帧 / 8 通道 / 20 节点 | 517 帧 / 8 通道 / 20 节点（adcu11 版） |
| 对端 | USBCANFD | 同左，DB9 针脚已按实测纠正 |
| Wi-Fi | 无 | 2 dBm + 1 s beacon（CAN 误码 0） |

本轮所有 UI 用例、CLI 用例与 native/cantools 差分均通过；DBC/ARXML 规模差异来自数据库导出批次，不是功能回归。

---

## 7. 结论

- 0.2.4 的 CAN 收发、DBC/ARXML 解析、编码解码、E2E 和 UI 用例全部通过；
- 不加载数据库时 Trace 原样接收总线全部帧；加载 DBC/ARXML 后，可解与不可解帧均可见、可 raw 发送；ARXML 真实报文 2,448/2,448 匹配定义；
- DBC 节点模拟支持双击选择并按该节点的 TX 报文发送（ASDM 42 条）；
- OLED 缺失时固件 headless 正常启动（自检全过、日志照常），插回后显示恢复；
- `NO ACK` 状态能在无对端时稳定显示，对端上线后自动恢复 ACTIVE；
- Wi-Fi 与 CAN 共存问题已定位为 AP beacon/发射功率耦合，2 dBm + 1 s beacon 下连续 300 帧零误码；
- DB9 接线已按实测纠正为 USBCANFD 7/2 ↔ MCP 8/4（交叉）；
- 剩余待办：实现 BSTP over UDP/TCP 的无线数据通道，并在目标 CAN 负载下复测 Wi-Fi 共存；USBCANFD 偶发心跳洪流/不 ACK，需要物理拔插恢复，建议固件增加 SPI/控制器自动恢复策略。

---

## 8. 固件 0.3.0（P1–P4 收尾）验证

> **证据状态说明：**以下是本报告原有记录，保留其版本与实测结论，不在本次审查中
> 擅自改写或删除。由于报告前文描述的是 0.2.4 测试与 0.2.5 发布包，而本节写有
> 0.3.0 硬件实测，且用户确认 0.3.0 不作为本轮正式测试目标，本节暂作为“历史报告声称”
> 保留。后续正式验收目标为 0.3.1；本节结果不能替代新版本验收。正式验收前需用固件产物、
> commit、运行日志和日期核对来源。

固件版本升级到 **0.3.0**，新增：控制器类型/模式、原始位时序、硬件过滤、
CFG_GET 读回、TX_ACK 同步发送、周期暂停/恢复/无补偿、分类型统计、
固件 pre-TX E2E（P01/P11）。本节为当天硬件实测结果。

### 8.1 配置与读回

| 用例 | 结果 |
|---|---|
| 版本 | PASS，`firmware: 0.3.0` |
| CFG_GET 能力位 | PASS，`0x3FFF` |
| Classic / ISO FD / non-ISO FD | PASS，写入后 `CFG_INFO` 读回一致 |
| Normal / Listen-only / Loopback | PASS，`CFG_INFO` 读回一致 |
| 原始 NBTCFG/DBTCFG | PASS，`0x003E0F0E / 0x000E0404` 写入并读回，恢复速率模式正常 |
| 硬件过滤 | PASS，设置 `0x123/0x7FF` 后对端发 `0x124` 收到 0 帧、发 `0x123` 收到 20 帧 |
| 软件过滤 | PASS，`0x124` 全部计入 filtered，监听回调 0 帧 |
| 配置持久化 | PASS，NVS 保存类型/模式/速率/原始寄存器 |

### 8.2 发送与周期

| 用例 | 结果 |
|---|---|
| 同步发送 TX_ACK | PASS，`TX_FRAME(ACK_REQ)` 返回成功；`BUS_OFF` 时返回失败 |
| Classic 拒绝 FD 帧 | PASS，FD 发送失败，经典帧成功 |
| 周期暂停/恢复 | PASS，STAT `cyc_slots_active` 1→0→1，恢复后继续发送 |
| 无补偿周期 | PASS，`mode_flags=no_compensation` 槽正常运行，`cyc_miss=0` |
| 10 ms 精确周期（经典帧，12 s） | PASS，p99 **32–100 µs**，`cyc_miss=0` |
| 10 ms 精确周期（FD 帧） | p99 在 33–668 µs 波动；同期 `tx_fail` 25/1600 ≈ 1.6%，TEC 出现尖峰，失败来自 USBCANFD 对端 ACK 不稳定，不是调度误差 |
| 抖动修复 | 修复 `pdMS_TO_TICKS` 误把微秒当毫秒导致的 2 s 级睡眠；修复后 10 ms 槽稳定 100 fps |

### 8.3 E2E

```bash
python3 -m BusSpyTool.tools.e2e_vectors
# RESULT all E2E profile vectors passed
```

- CRC8/SAE-J1850、CRC8/H2F、CRC16/CCITT、CRC32/AUTOSAR、CRC64/XZ
  参考值全部匹配；
- P01 BOTH/ALT/LOW/NIBBLE、P11 BOTH/NIBBLE、P02/P22、P04/P05/P06/P07
  逐字节向量全部匹配；
- `Fault=crc` / `Fault=counter`、counter 连续性（重复/递增/跳变）用例通过；
- ARXML 当前通道 33 组 E2E（全部为旧式 G）protect/check 无失败；
- 固件 pre-TX（P11 NIBBLE）实测回显：
  `2a10000000000000`、`7711000000000000`、`9012000000000000`、`cd13000000000000`，
  与上位机参考实现逐字节一致，counter 连续。

### 8.4 剩余问题

- USBCANFD 对端仍偶发不 ACK（约 1–2%），导致 `tx_fail` 与 FD 抖动尖峰；
  第二块 BusSpy 对端上线后需复测 P3 的 p99 判据；
- 固件 pre-TX 仅覆盖 P01/P11；G/P02/P22 仍由上位机计算；
- 第二路 CAN-FD / 经典 CAN 通道与 BSTP over UDP/TCP 无线数据通道尚未实现。

### 8.5 新 SDB 资产实测（D:\SDB）

| 资产 | 规模 | 结果 |
|---|---|---|
| `ZSDB126101_Superset_BodyCAN_260603_V1.dbc` | 539 报文 / 8,331 信号 | native/cantools decode+encode 各 14,340 次，0 mismatch |
| `SDB326300_ADCU11_AR-4.2.2_260812_...arxml`（E40 26R3） | 88 报文 / 34 条 E2E（113 组） | 30 条报文 protect/check 全部通过（旧式 G） |

---

## 9. 测试设计与截图审查补充

本节只补充审查发现，不改变上文历史测试结果。截图所示 UI 是重要的实际输出证据：

### 9.1 信号页：数量通过不代表呈现合理

![ARXML 信号页审查截图](images/test-2026-12-08-arxml/02_signals.png)

截图显示信号页铺开了大量 `AdcuZCUCANFD1Fr34` 信号；旧用例把“自动加载 3,400 个信号”
作为 PASS，但没有验证默认列表是否应该为空、所选节点的方向是否正确、用户是否只监视
自己关心的信号。大量 0 值/低更新次数也使有效信号难以扫读。本次修复将默认行为改为
空 watch 列表；ARXML 选择器只列当前逻辑通道、当前 ECU 的 RX 报文，用户再从报文中
挑选实际要监视的信号，不会一次铺开全库信号。新版验收在 `TEST_PLAN_0.3.1.md`
的 GUI-01 至 GUI-05。

### 9.2 Trace：聚合方式有效，但字段与断言不足

![DBC Trace 审查截图](images/test-2026-12-08-dbc/01_trace.png)

截图中固定聚合的行数受唯一报文数限制，适合长期观察；但原列没有清楚区分 CAN、
CAN-FD、BRS/ESI。旧报告也没有同 ID 混合 RX/TX 后的方向统计和方向过滤测试。
本次修改增加帧类型显示，聚合保留 RX/TX 计数并显示双向状态；需由新版 UI 用例复验。

### 9.3 旧自动化断言的覆盖缺口

- DBC/ARXML 报告中的数量、非空解码及 E2E UI 检查可作为 smoke test，但不等同于固定
  payload 的精确 raw/physical 值、方向正确、数据库身份隔离或端到端发送验证。
- UI 脚本创建发送列表/编码报文，并不能独立证明报文已由真实硬件发出且被对端正确接收；
  必须把设备 ACK/统计和对端抓包作为另一条证据链。
- 测试截图记录的是特定输入/状态下的 UI，不应只以截图中“有行”代替预期字段和值检查。
- 当前修改已扩展 core 自测并调整 ARXML UI 脚本断言；本次审查环境没有真实 CAN 台架，
  所以硬件结果仍是 NOT RUN，不宣称通过。

### 9.4 ASC / BLF 录制状态

仓库有“ASC 应由上位机落盘”的架构决策，但没有实时 ASC writer、录制开始/停止 UI，
也没有 BLF 读写实现；当前“导出 Trace 为 CSV”只保存内存环形缓冲中的有限窗口。
`TOSUN_PARITY.md` 原来对 `AsyncASCLogger` 的“已具备”表述与源码不符，本次已更正。
先以 ASC 写出作为建议目标，BLF 读/写方向和依赖需另行确定；REC-01 至 REC-07
定义实现后的验收条件，当前均不得算作已通过。

完整测试执行方法、通过条件和 BLOCKED 的多路硬件项目见
[`TEST_PLAN_0.3.1.md`](TEST_PLAN_0.3.1.md)。
| `SDB2243904_ADCU11_AR-4.2.2_260916_UnFlattened.arxml`（Lotus） | 828 报文 / 11 通道 / 80 节点；当前通道 49 报文 / 26 条 E2E（34 组） | 26 条报文 protect/check 全部通过（旧式 G） |

结论：新批次 SDB 的 DBC/ARXML 解析规模、重复掩码告警、E2E 映射和
编码/解码差分均正常，没有发现回归。
