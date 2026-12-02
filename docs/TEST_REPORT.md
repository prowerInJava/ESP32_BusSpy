# BusSpy 产品化测试报告（汇总）

- 日期：2026-12-02
- 固件：`firmware/`（MCP2518FD + BSTP over UART0 + 原生 USB CDC + 周期引擎）
- 上位机：`BusSpyTool`（GUI/CLI）
- 硬件：ESP32-S3-N16R8 + MCP2518FD Pro（ATA6560）+ USBCANFD CAN0
- 总线：500 kbit/s 仲裁，2 Mbit/s 数据，ISO CAN-FD，两端 120 Ω
- 接线：USBCANFD CAN0 DB9 **4=CAN_H、8=CAN_L**；MCP 7=CH、2=CL；共地
- 默认策略：**TDC Off**

> 手工逐条执行见 [`MANUAL_TEST_CASES.md`](MANUAL_TEST_CASES.md) 和
> [`manual_test_cases.html`](manual_test_cases.html)。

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
| 应用图标（CAN FD 波形） | ✅ |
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
4. 周期引擎目前是 1ms 轮询 + `esp_timer`，尚未做 p99 抖动统计和 long-run。
5. 原生 USB 已通过；烧录仍需 CH343P，不能通过应用 CDC 进入 ROM 下载模式。

## 6. 结论

P0 产品化功能完成：经典 CAN、CAN-FD 64B/BRS、BSTP、TDC 配置/扫参、
周期发送、扩展帧、OLED 状态和上位机配置界面均已验证。下一阶段是原生
USB 枚举验证、5/8 Mbps 标定、E2E 与批量收发。
