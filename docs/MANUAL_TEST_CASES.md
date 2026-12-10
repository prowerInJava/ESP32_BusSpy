# BusSpy 手工测试用例表（P0 产品固件）

> 配合 [`TEST_REPORT.md`](TEST_REPORT.md) 使用。每条用例单独记录“实际结果”，
> 不要一次把所有功能混在一起测。
>
> 本文保留早期单路固件基础用例；0.3.1 分层测试、GUI/数据库、方向/通道隔离、
> 固件回归和多通道 BLOCKED 项见 [`TEST_PLAN_0.3.1.md`](TEST_PLAN_0.3.1.md)。

## 0. 测试前准备

1. ESP32-S3 + MCP2518FD Pro 上电，CH343P 接 Linux（`/dev/ttyACM1`）；
2. USBCANFD CAN0 接总线：USBCANFD **7=CAN_H、2=CAN_L**，MCP **8=CAN_H、4=CAN_L**，共地；
3. 两端 120 Ω，断电测 CANH–CANL 约 60 Ω；
4. STBY≈0 V，NS≈3.3 V；
5. 关闭占用串口的旧进程；
6. Linux 启动上位机：

```bash
cd ~/projects
PYTHONPATH=$PWD python3 -m BusSpyTool.app
```

## 1. 用例总表

| ID | 测试项 | 前置 | 操作 | 预期 | 结果 |
|---|---|---|---|---|---|
| M-01 | GUI 连接 | 固件 Ready | 连接方式 USB，目标 `/dev/ttyACM1`，刷新、连接 | 状态栏“已连接”，无异常 |  |
| M-02 | STAT 状态 | M-01 | 打开统计页，等 2 s | uptime 增长，TEC/REC=0，link_up |  |
| M-03 | TDC Off | M-01 | 设备→CAN-FD/TDC 配置，选 Off，应用 | ACK 成功，OLED `TDC OFF` |  |
| M-04 | TDC Auto | M-01 | 选 Auto，应用 | ACK 成功，OLED `TDC AUTO` |  |
| M-05 | TDC Manual | M-01 | 选 Manual，TDCO=0，应用 | ACK 成功，OLED `TDC MAN` |  |
| M-06 | TDC 校准 | M-01；USBCANFD 监听作 ACK | 点“测建议值”，等结果，记录建议 TDCO | 返回 status=0 和 recommended；可再点应用 |  |
| M-07 | 经典 CAN 发送 | M-01；USBCANFD 监听 | 发送页：FD/BRS 取消，ID=123，数据 00..07，立即发送 | USBCANFD 收到 123，8 字节 |  |
| M-08 | FD 不加速发送 | M-01；USBCANFD 监听 | FD 勾选、BRS 取消，ID=124，64 字节，立即发送 | USBCANFD 收到 124 FD，BRS=0 |  |
| M-09 | FD/BRS 发送 | M-01；USBCANFD 监听 | FD+BRS 勾选，ID=125，64 字节，立即发送 | USBCANFD 收到 125 FB |  |
| M-10 | 经典 CAN 接收 | M-01 | USBCANFD 发 321，8 字节 | Trace 出现 321，8 字节 |  |
| M-11 | FD/BRS 接收 | M-01 | USBCANFD 发 322，FD/BRS/64B | Trace 出现 322，FD/BRS/64B |  |
| M-16 | 扩展帧发送 | M-01；USBCANFD 监听 | 发送页勾“扩展帧”，ID=18FF1234，经典 8 字节 | USBCANFD 收到 `18FF1234x` |  |
| M-17 | 扩展帧接收 | M-01 | USBCANFD 发扩展帧 18FF5678 | Trace 显示 `18FF5678x` |  |
| M-12 | OLED 状态 | 有收发流量 | 看 OLED | RX/TX/ERR 更新；两列左对齐；TDC 模式正确 |  |
| M-13 | 非法配置拒绝 | M-01 | 脚本下发 arb=250 的 CanFdConfig | CFG_ACK status=1，不改变总线 |  |
| M-14 | 断开/重连 | M-01 | 点断开，再连接 | 状态恢复，STAT 继续 |  |
| M-15 | 周期发送 | M-01 | 发送页周期 ms=10，启动周期 | USBCANFD 收到稳定 10ms 帧；STAT `cyc_slots_active=1`、`cyc_miss=0` |  |

## 2. 关键用例步骤

### M-01 连接

1. 连接方式选 `USB`；
2. 点“刷新”，目标选 `/dev/ttyACM1`；
3. 点“连接”；
4. 检查底部状态和日志页。

**失败排查**：串口被占用、波特率不是 115200、固件不是产品版。

### M-03/M-04/M-05 TDC 模式

1. 菜单“设备 → CAN-FD / TDC 配置…”；
2. 模式分别选 Off/Auto/Manual；
3. Manual 时 TDCO 先填 0；
4. 点“应用”；
5. 看对话框状态、OLED 第二列 `TDC`。

**预期**：三次都 `status=0`；OLED 分别为 OFF/AUTO/MAN。

### M-06 TDC 校准

先开一个终端让 USBCANFD 作 ACK 对端：

```bash
cd ~/projects/ESP32_BusSpy
python3 tools/zqwl_peer.py --port /dev/ttyACM0 --channel 0 \
    --mode listen --start --duration 60
```

然后在 GUI 点“测建议值”。

**预期**：

- 几秒内返回建议 TDCO（本台架曾返回 6，耗时 5.1 s）；
- 没有对端 ACK 时返回失败，不应给假值；
- 默认仍保持 Off，点“应用”才切 Manual。

### M-07 经典 CAN 发送

发送页：

```text
通道：CAN-FD 1
ID：123
FD：取消勾选
BRS：取消勾选
数据：00 11 22 33 44 55 66 77
```

点“立即发送一次”。USBCANFD 监听应看到 `123 dlc=8`。

### M-08/M-09 FD 发送

- M-08：FD 勾选、BRS 取消、64 字节、ID=124；
- M-09：FD+BRS 勾选、64 字节、ID=125。

USBCANFD 监听应分别看到 `F` 和 `FB`。

### M-10/M-11 接收

用 USBCANFD 发：

```bash
# 经典
python3 tools/zqwl_peer.py --port /dev/ttyACM0 --channel 0 \
    --mode send --start --id 0x321 --count 10 --period-ms 100

# FD/BRS 64B
python3 tools/zqwl_peer.py --port /dev/ttyACM0 --channel 0 \
    --mode send --start --id 0x322 --fd --brs --dlc 64 \
    --count 20 --period-ms 50
```

GUI Trace/信号页应出现对应帧。

### M-16/M-17 扩展帧（29 位 ID）

M-16 发送：

```text
扩展帧：勾选
ID：18FF1234
FD/BRS：不勾
数据：00 11 22 33 44 55 66 77
```

USBCANFD 监听应显示 `18FF1234x`（末尾 `x` 表示扩展帧）。

M-17 接收：

```bash
python3 tools/zqwl_peer.py --port /dev/ttyACM0 --channel 0 \
    --mode send --start --id 0x18FF5678 --extended --count 10 --period-ms 100
```

GUI Trace 应显示 `18FF5678x`。

## 3. 记录模板

```text
用例：
日期：
固件版本：
TDC 模式：
实际结果：
是否通过：
备注/截图：
```
