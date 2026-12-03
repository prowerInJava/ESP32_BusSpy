# BusSpyTool UI / 信号 / E2E 测试报告

- 日期：2026-12-03
- 平台：Linux 桌面 `:1`（可见窗口，非隐藏 Xvfb）
- 应用：`BusSpyTool` 当前工作区版本
- 测试脚本：`tools/ui_e2e_test.py`
- 测试数据：`/tmp/busspy_test.arxml`
  （SDB326101_ADCU11 AR-4.2.2 175 MB）
- 工程：`/tmp/busspy_e2e_test.bsp`
  - 通道：`ChassisCANFD1`
  - 模拟节点：`BCM`
  - 连接：内置模拟设备（400 帧/秒）

## 1. 测试目标

验证以下功能在真实 Linux 桌面窗口中可用：

1. ARXML 加载、通道/节点选择；
2. 加载后逻辑通道绑定到物理 CAN-FD 1；
3. ADCU RX 信号自动加载与实时物理值显示；
4. 从 DBC/ARXML 报文编辑 TX 信号并编码；
5. ARXML 自动解析 E2E Protection Set；
6. E2E TX Protect（counter + CRC）和 RX Check；
7. 发送页/信号页/信号编辑窗口的实际布局；
8. 节点高亮、底部常驻日志和长 ARXML 名称截断。

> 本报告中的 E2E 配置来自 ARXML 的 `END-TO-END-PROTECTION-SET`，
> 不需要再手工导入 E40 的 `.py` 生成类。`.py` 导入入口保留下作为兼容旧数据。

## 2. 测试用例与结果

| # | 用例 | 预期 | 实际 | 结果 |
|---|---|---|---|---|
| 1 | 加载 ARXML 工程 | 无加载错误 | 581 帧，无错误 | PASS |
| 2 | 通道选择 | `ChassisCANFD1` | `ChassisCANFD1` | PASS |
| 3 | ARXML E2E 自动解析 | 有 E2E 组 | 17 条报文 / 36 组 | PASS |
| 4 | UI 同步 E2E 配置 | UI 可见 | 17 条 | PASS |
| 5 | 发送页通道列表 | 8 个 ARXML 通道 | 8 个 | PASS |
| 6 | 物理通道绑定 | 锁定 `CAN-FD 1` | `CAN-FD 1` | PASS |
| 7 | 信号页自动加载 RX | 有信号 | 319 个信号 | PASS |
| 8 | E2E RX Check 有效帧 | 8 帧 `OK` | 注入 8 帧，显示 `OK` | PASS |
| 9 | 切换到 `ZCU_CANFD1` | 物理仍 `CAN-FD 1` | `CAN-FD 1` | PASS |
| 10 | 选择 E2E TX 报文 | 可选 | `BcmZCUCANFD1Fr18` | PASS |
| 11 | E2E 标签 | 显示组数 | `10 组` | PASS |
| 12 | 信号编码 | 64 字节 | 64 字节 | PASS |
| 13 | E2E TX Protect | CRC/check 通过 | `0000bf100000f910` | PASS |
| 14 | 信号编辑窗口 | 正常显示 | 760×520，信号表 | PASS |

```text
RESULT 14/14 passed
```

## 3. 截图

### 3.1 发送页：ARXML 通道 + 物理 CAN-FD 1

![发送页通道](images/test-2026-12-03/01_send_channels.png)

### 3.2 信号页：ADCU RX 实时值

![信号实时值](images/test-2026-12-03/02_signal_live.png)

说明：模拟设备产生的是随机 payload，因此 E2E 报文在 RX 侧显示
`FAIL` 是预期结果，证明 RX Check 在工作；真实 ADCU 的受保护帧应显示
`OK`。

### 3.3 E2E RX Check 有效帧

![E2E RX OK](images/test-2026-12-03/02b_signal_e2e_ok.png)

注入 8 条由当前 E2E 配置生成的有效帧后，信号页 E2E 列显示 `OK`。

### 3.4 通道切换：ZCU_CANFD1 仍绑定 CAN-FD 1

![通道切换](images/test-2026-12-03/03_channel_switch.png)

### 3.5 E2E TX 报文

![E2E TX](images/test-2026-12-03/04_e2e_tx.png)

### 3.6 信号编辑窗口

![信号编辑](images/test-2026-12-03/05_signal_editor.png)

## 4. 关键实现说明

### 4.1 ARXML 自动 E2E

解析路径：

```text
END-TO-END-PROTECTION-SET
  → END-TO-END-PROTECTION
    → END-TO-END-PROFILE (PROFILE_G / DATA-ID / CRC-OFFSET / COUNTER-OFFSET)
    → TARGET-DATA-PROTOTYPE-REF
  → SYSTEM-SIGNAL-GROUP
    → SYSTEM-SIGNAL-REF
```

信号名按 `is` 前缀和 `_N` 后缀归一化后，与 DBC/ARXML 报文中的
`SignalInfo` 匹配，生成 E2E 组；E40 的 G 组可直接使用，不需要 `.py`。

### 4.2 通道绑定

- 没有 DBC/ARXML：保持 raw 模式，物理通道 `CAN-FD 1`。
- 加载 ARXML/DBC 后：发送页的物理通道锁定为 `CAN-FD 1`；
  `ARXML 通道` 下拉框只切换逻辑 cluster（ZCU/Chassis/Safety/ADRedundancy）。
- 切换逻辑通道后，信号页自动加载该通道的 RX 信号。

### 4.3 E2E 发送位置

- 非 E2E 周期帧：固件本地 `CYC_SET`，p99 已实测 11–35 µs。
- E2E 帧：上位机线程按周期更新 counter/CRC 后发送，保证每帧 CRC 不同。
- 这是当前实现的取舍；下一阶段可把 E2E 计算下放到固件周期槽。

## 5. 已知问题

1. **ARXML E2E 解析增加加载时间**：175 MB 文件完整加载约 10 s，
   其中 E2E 单独扫描约 2.7 s。
2. 模拟设备的随机 payload 不满足 E2E，因此 RX 页会出现 `FAIL`；
   这不是解析错误。
3. E2E 周期帧目前由上位机调度，p99 抖动不按固件周期引擎计算。
4. 标准 Profile 1/4/11 的算法已实现，但 E40 ARXML 目前只有 G 组；
   标准组的 DataIDMode、计数器连续性等边界行为尚未做台架对拍。
5. RX Check 当前只校验 CRC；counter 连续性/丢帧窗口尚未实现。
6. 多物理通道仍未实现，所有逻辑 ARXML 通道都绑定 CAN-FD 1。

## 6. 结论

- 信号实时监视、TX 信号编辑、ARXML 通道绑定和 E2E 自动配置在 Linux
  可见窗口中全部通过。
- E2E TX Protect 和 RX Check 均运行；随机模拟帧被正确判为 E2E 失败。
- 硬件侧周期发送 p99 和 Host Down 停止发送另行验证：
  - 10 ms 周期 p99：14–35 µs；
  - 30 s 连续运行 p99：11 µs，`cyc_miss=0`；
  - Host Down 后 3 s 宽限期结束，周期槽清零，TX 停止增长。

## 7. Windows app + ESP32 + Linux USBCANFD 双端循环长测

### 7.1 环境与拓扑

| 项 | 配置 |
|---|---|
| 发送端 | Windows App + ESP32-S3 + MCP2518FD，USB CDC `COM7` |
| 对端 | Linux USBCANFD/ZQWL，`/dev/ttyACM0` |
| CAN-FD | 500 kbit/s / 2 Mbit/s，ISO CAN-FD |
| ARXML 通道 | `ChassisCANFD1` |
| 模拟节点 | `BCM` |
| App TX 帧 | `BcmChasCANFD1Fr02`，ID `0x61`，3 个 E2E 组 |
| 对端 TX 帧 | `AsdmChassisCANFD1SecuredFrame01`，ID `0x56`，1 个 E2E 组 |
| 周期 | 20 ms |
| 时长 | Linux 对端 100 s；Windows App 60 s |

运行入口：

```bash
# Linux USBCANFD
python3 -m BusSpyTool.tools.linux_e2e_peer   --port /dev/ttyACM0 --arxml /tmp/busspy_test.arxml   --channel ChassisCANFD1 --node BCM --period-ms 20   --duration 100 --report /tmp/linux_e2e_peer.json

# Windows App + ESP32
python -m BusSpyTool.tools.windows_e2e_test   --project D:\code_hub\ESP32_BusSpy	est_windows.bsp   --port COM7 --duration 60
```

### 7.2 结果

| 指标 | Windows App/ESP32 | Linux USBCANFD |
|---|---:|---:|
| 周期发送帧数 | 1,983 | 4,990 |
| 接收帧数 | 1,013（聚合窗口检查） | 1,940 |
| E2E CRC 通过 | 1,013 | 1,940 |
| E2E CRC 失败 | 0 | 0 |
| 计数器跳变 | 956（聚合窗口采样，非逐帧） | 2 |
| 发送信号变化 | `isWhlDirRotlFrntLe_0`：1/2/3 循环 | `isAsyPinionAgReqSafe...`：0..4,990 |
| 接收解码变化 | 对端信号值 2,280 → 2,336 | App 信号值保持 0（用于判断帧有效性） |
| 错误 | 0 | 0 |

结论：

- 两端都在持续发送循环报文；
- Linux 对端逐帧校验 Windows App 发出的 1,940 帧，**CRC 全部通过**；
- Windows App 检查 Linux 对端发出的 1,013 个聚合窗口，**CRC 全部通过**；
- 循环期间修改了信号值：Windows 信号值按 1/2/3 循环，Linux 信号值递增；
- Linux 侧计数器出现 2 次跳变，CRC 仍全部正确，属于丢帧/采样窗口导致，不是 CRC 错误；
- Windows 侧的 `counter_jumps` 是 App 用聚合表“最后一帧”计算，不是逐帧计数，不能作为链路丢帧指标。

### 7.3 说明

- 本次是 60/100 秒长测，不是 1 小时长稳；1 小时仍待补。
- E2E 帧的周期发送由 Windows App 的主机线程驱动，因此 App 发送速率约 33 帧/s，不是固件 `CYC_SET` 的精确 20 ms 硬件周期；非 E2E 帧仍走固件周期引擎。
- Linux 对端帧级校验是本次 E2E 通过性的主要依据。
