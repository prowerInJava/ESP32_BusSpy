# BusSpyTool DBC 测试报告

- 日期：2026-12-04
- 平台：Linux `DISPLAY=:1` 可见窗口
- DBC：`/tmp/zcu_canfd1.dbc`
- 规模：159 条报文 / 4,150 个信号
- 后端：native C++

## 1. UI 测试

脚本：

```bash
python3 -m BusSpyTool.tools.ui_dbc_test \
  --dbc /tmp/zcu_canfd1.dbc \
  --out docs/images/test-2026-12-04-dbc \
  --signals 40 --keep
```

| # | 用例 | 结果 |
|---|---|---|
| 1 | DBC 加载 | PASS |
| 2 | 报文数量 = 159 | PASS |
| 3 | 信号数量 = 4,150 | PASS |
| 4 | native 后端 | PASS |
| 5 | Trace 有聚合报文 | PASS，18 个聚合 |
| 6 | 信号页添加 40 个信号 | PASS |
| 7 | 选择 TX 报文 | PASS，`AdcuZCUCANFD1Fr02` |
| 8 | 原生编码 | PASS，64 字节 |
| 9 | 原生解码 | PASS，81 个信号 |

结果：

```text
RESULT 9/9 passed
```

### 截图

![Trace](images/test-2026-12-04-dbc-real/01_trace.png)

![信号页](images/test-2026-12-04-dbc-real/02_signals.png)

![发送页](images/test-2026-12-04-dbc-real/03_send.png)

![信号编辑](images/test-2026-12-04-dbc-real/04_signal_editor.png)

![DBC 节点与报文](images/test-2026-12-04-dbc-real/05_dbc_tree.png)

## 2. CLI 测试

### 端口枚举

```text
BusSpy USB (ttyACM1)
BusSpy UART (ttyACM2)
```

### stat

```text
运行时长      673.2 s
总线负载      0.0 %
错误状态      ACTIVE  TEC 0  REC 0
设备收/发     0 / 0
周期槽/miss   0 / 0
周期抖动 p99  0 us
```

### DBC 差分

```bash
BUSSPY_DB_BACKEND=native python3 BusSpyTool/tools/dbtest_diff.py \
  --dbc /tmp/zcu_canfd1.dbc
```

```text
messages 159 signals 4150
decode tests 2760 encode tests 2760
metadata mismatches 0
codec mismatches 0
```

### monitor

USBCANFD 发送 `0x322` FD/BRS 64B，20 ms：

```text
chn0 Rx 322 [64] ... A5 ...
共收到 8 帧
```

### CLI 周期发送

```bash
python3 -m BusSpyTool.cli cyc \
  --usb /dev/ttyACM1 --id 124 --data "00 11 22 33" \
  --period 20 --duration 1
```

对端 USBCANFD 收到 52 帧。

## 3. 结论

- 159 报文 / 4,150 信号的 DBC 可在 UI 中加载、显示和编辑；
- native DBC 元数据、编码、解码与 cantools 差分 0 mismatch；
- UI Trace、信号页、发送页和信号编辑窗口均可用；
- CLI `ports`、`stat`、`monitor`、`send`、`cyc`、DBC 差分均可运行；
- 本次 DBC 测试使用真实 ESP32 + USBCANFD；界面截图来自真实总线；
- ARXML 测试作为下一步单独执行。

## 4. 说明

`zcu_canfd1.dbc` 是 DBC 文件名，不是 ARXML 的逻辑通道；DBC 本身没有
`ZCU_CANFD1` 通道概念。ARXML 测试会单独验证通道/节点绑定。

## 5. 重测（2026-12-08）

使用 0.2.4 固件和更新版 ZCU_CANFD1 DBC（190 报文 / 7,086 信号）重测：
UI 9/9 passed，native/cantools 差分 0 mismatch，monitor/cyc 双向收发正常。
详见 [`TEST_REPORT_2026-12-08.md`](TEST_REPORT_2026-12-08.md)。
