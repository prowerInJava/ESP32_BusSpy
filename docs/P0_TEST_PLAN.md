# P0 单路 CAN-FD 测试计划

> 范围：ESP32-S3 + MCP2518FD 的 **单路 CAN-FD 控制器与总线层**。
> 不包含周期引擎（P2）与 E2E（P4）。
> 测试分三级：A 无对端内部回环、B ZQWL 对端总线、C 5/8 Mbps 总线。
> 已执行的产品化测试用例与结果见 [`TEST_REPORT.md`](TEST_REPORT.md)。

## 1. 设备与拓扑

| 角色 | 设备 | 说明 |
|---|---|---|
| A 节点 | ESP32-S3 N16R8 + MCP2518FD | SPI2：SCK 12 / MOSI 11 / MISO 13 / CS 10 / INT 9；模块必须 40 MHz 晶振 |
| B 节点（可选） | ZQWL USBCANFD | 工作站 `/dev/ttyACM*`，用 `tools/zqwl_peer.py` 控制 |
| 终端 | 120 Ω ×2 | 总线两端各一个；不要只在单端接 |
| 测量 | 示波器 / 逻辑分析仪 | 测位速率、采样点、TDC、时间戳 |

接线：A 的 CANH/CANL ↔ B 的 CANH/CANL；两端 120 Ω；共地；CANH/CANL 用双绞线，短线优先。
DB9 接线：USBCANFD 本机 CAN0 **7=CAN_H、2=CAN_L**；MCP 侧 **8=CH、4=CL**；3/6/外壳=GND。两端针脚是交叉的（7↔8、2↔4），不要按 7↔7、2↔2 盲接。
MCP 模块 STBY→GND、NS→3V3，确保正常收发模式。
完整接线图见 [`HARDWARE_PINOUT.md`](HARDWARE_PINOUT.md) 与 [`images/CAN-DB9-接线图.svg`](images/CAN-DB9-接线图.svg)。

> 收发器最高速率必须覆盖目标数据段速率。TJA1051 一类通常到 5 Mbps；
> 8 Mbps 需要 MCP2562FD / TJA146x 等 CAN-FD 收发器。

## 2. A 级：内部回环（不需要对端）

MCP2518FD 设为 **Internal Loopback**：控制器内部发送并在内部接收，
不需要 ACK、不需要总线、不需要第二台设备。

测试步骤：

1. 进入 Configuration，写位时序、FIFO、过滤器；
2. 请求 Internal Loopback；
3. 向 TX FIFO 写入带图案的帧；
4. 等待 RX 中断，读回帧；
5. 比对 ID、DLC、数据、FD/BRS/ESI 标志；记录时间戳。

覆盖：

| 速率 | 帧数 | 判据 |
|---|---:|---|
| 500 kbps 经典 | 1,000 | 零丢、数据逐字节一致 |
| 1 Mbps 经典 | 1,000 | 同上 |
| 500k / 2M FD，64 B | 1,000 | 同上，BRS/ESI 正确 |
| 500k / 5M FD，64 B | 1,000 | 同上 |
| 500k / 8M FD，64 B | 1,000 | 同上；TDC 配置正确 |

附加：

- TX/RX 计数、FIFO 溢出计数为 0；
- 过滤器放行/拦截用例；
- TBC 连续 1 h 单调，32 位回绕后 64 位不跳变；
- 断电重启后配置从 NVS 恢复。

**内部回环不能验证**：收发器、CANH/CANL 电气、总线仲裁、ACK、错误帧、
Bus-off、TDC 自动测量。这些进入 B 级。

## 3. B 级：ZQWL 对端总线（500k 经典 / 500k-2M FD）

### 3.1 先确认 ZQWL 当前速率

```bash
# 被动监听，先不上总线发送
python tools/zqwl_peer.py --mode listen --start --duration 5 --print
```

- 若能看到 A 节点发出的帧，说明 ZQWL 当前速率与 A 一致；
- 若只有心跳、没有数据帧，先检查 A 是否在发、终端电阻、接线；
- 仍不一致时，用 `--arb-code` / `--data-code` 调整 ZQWL 速率码。
  这两个码的厂商码表未随仓库提供；默认值 `0x22 / 0x00` 是现有台架在用的组合。

### 3.2 A → B：ESP32 发送，ZQWL 统计

```bash
python tools/zqwl_peer.py --mode listen --start --duration 30 \
    --id 0x123 --verify-seq --print
```

判据：帧数、序号连续、无 payload 错误；与 ESP32 侧 TX 计数一致。

### 3.3 B → A：ZQWL 发送，ESP32 接收

```bash
# 经典 CAN，500 kbps，8 字节
python tools/zqwl_peer.py --mode send --start --id 0x123 --count 10000

# CAN-FD，500k / 2M，64 字节
python tools/zqwl_peer.py --mode send --start --id 0x123 --fd --brs \
    --dlc 64 --count 10000
```

判据：ESP32 侧 RX 计数 = 10,000，零丢；数据/标志正确；ZQWL 无发送错误。

### 3.4 双向与异常

| 用例 | 做法 | 判据 |
|---|---|---|
| 双向混合 | 两边同时发不同 ID | 各自计数完整，无串扰 |
| 过滤器 | ZQWL 发多个 ID，ESP32 只放行一个 | 只有目标 ID 进入 RX FIFO |
| Bus-off 恢复 | 拔掉 CANH 或短路 | ESP32 报 Bus-off，恢复接线后自动/手动恢复 |
| 错误计数 | 故意错波特率对端 | TEC/REC 增长，错误状态正确 |
| 终端电阻 | 拔掉一端 120 Ω | 现象可观测，不误判为固件问题 |

### 3.5 时间戳

- ZQWL 的时间戳是 **主机接收时刻**，不能用于验证 ESP32 TBC 精度；
- 用示波器测量 SOF/帧间隔，对比 ESP32 上报的 `ts_us`；
- 判据：相对误差 ≤2 µs，1 h 无跳变。

## 4. C 级：5 Mbps / 8 Mbps 总线（有条件）

前置条件：

1. ZQWL 硬件与协议码表确认支持 5M/8M；
2. 两端收发器均支持目标数据段速率；
3. 线束与终端适合高速率（短线、双绞、正确终端）。

满足后再把 B 级用例扩展到 5M/8M。**在此之前，5M/8M 只以 A 级内部回环
作为控制器能力证据，不宣称总线能力已对齐同星。**

## 5. 性能测试（B 级通过后）

| 指标 | 方法 | 记录 |
|---|---|---|
| 最大无丢帧率 | ZQWL 连续发 10,000 帧；ESP32 计数 | 帧/s、丢失数 |
| 双向吞吐 | 两边同时发 | 各自帧率、错误数 |
| 延迟 | 示波器触发 + ESP32 时间戳 | TX→总线、RX→主机 |
| 总线负载 | ESP32 STAT / 参考工具 | 负载百分比误差 |
| 长稳 | 目标负载 1 h | 丢帧、Bus-off、内存 |

参考上限：经典 500k 约 4,000 fps；FD 2M/64B 约 2,800 fps；
5M 约 6,000 fps；8M 约 8,000 fps（受 USB FS 与收发器限制）。

## 6. 结果记录模板

```text
日期：
固件版本 / commit：
模块晶振：40 MHz / 其他
收发器型号：
测试阶段：A / B / C
速率：仲裁 ____ kbps，数据 ____ Mbps
帧数：发送 ____，接收 ____，丢失 ____
错误：TEC ____，REC ____，Bus-off ____
时间戳：起始 ____，结束 ____，跳变 ____
结论：PASS / FAIL
备注（示波器截图、接线、异常）：
```

## 7. 实测记录

### 2026-12-02：500 kbps 经典 CAN 双向

| 项目 | 结果 |
|---|---|
| 固件 | `firmware/`，MCP2518FD 最小驱动 + 测试循环 |
| 晶振 | 40 MHz |
| 收发器 | ATA6560（MCP2518FD Pro） |
| 速率 | 仲裁 500 kbps，经典 CAN |
| A 级内部回环 | **PASS**，经典 `0x123` 8 字节 + CAN-FD `0x124` 64 字节/BRS 均一致 |
| ESP32 → USBCANFD | 经典 `0x123` 每 500 ms + FD `0x124` 64B/BRS=0 每 1000 ms，USBCANFD CAN0 连续收到 |
| USBCANFD → ESP32 | `0x321` 发 100 帧，ESP32 收到 **100/100** |
| ESP32 TX 错误 | 经典 **0** |
| FD BRS 总线 | **PASS**：500k 仲裁 / 2M 数据，USBCANFD 收到 `0x124` 64B FD+BRS；USBCANFD 发 `0x322` 64B FD+BRS，ESP32 收到 20/20 |
| 接线 | USBCANFD CAN0 DB9 **7=CAN_H、2=CAN_L**，MCP DB9 **8=CH、4=CL**（7↔8、2↔4 交叉）；共地，两端 120 Ω |
| 结论 | **PASS** |

> 本机 USBCANFD CAN0 的 DB9 不是标准 7/2 定义；接 7/2 时 0 帧，改 4/8 后立即双向通过。后续换适配器仍需先通断确认。
>
> FD BRS 2 Mbps：USBCANFD 常用码 `0x22` = 500k 仲裁 / 2M 数据。MCP2518FD 数据段采样点设为 80%，**TDC 关闭**后总线通过；自动 TDC 在短台架线上会导致 FD 发送超时。长线/产品板需重新标定 TDC。
