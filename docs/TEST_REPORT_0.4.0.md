# BusSpy 0.4.0 双通道 Ubuntu 实测报告

- 日期：2026-12-11
- 主机：Ubuntu 22.04 / Python 3.10 / DISPLAY=:1
- 上位机：BusSpyTool 1.1.0.0
- 固件：0.4.0
- 硬件：BSP-HW-0.2.0
- 设备序列号：C49E7E38477C
- BusSpy 端点：0、3
- 对端：TOSUN TC1034，序列号 7035383B263B11BF
- 接线：MFD1↔TFD1（TOSUN CH0），MFD2↔TFD2（TOSUN CH1）

## 结论

实机验收 **10 PASS / 0 FAIL**。双端点清单、固件/硬件身份、两路 STAT、Trace 双通道显示、统计页独立通道选择、Trace 右键菜单、通道开关和同步发送均通过。

## 验收结果

| 用例 | 结果 | 实测 detail |
|---|---|---|
| LIVE-01 USB connect | PASS | firmware=0.4.0 |
| LIVE-02 dual endpoint manifest | PASS | [0, 3] |
| LIVE-03 latest firmware and hardware identity | PASS | BusSpy CAN-FD / BSP-HW-0.2.0 / 0.4.0 |
| LIVE-04A channel 0 internal loopback TX | PASS | 24/24 |
| LIVE-04B Trace displays both physical channels | PASS | rows=9，CAN-FD 1 / CAN-FD 2 |
| LIVE-05 both STAT channels received | PASS | [0, 3] |
| LIVE-09 status bar shows every CAN channel independently | PASS | 两个通道分别显示 PASSIVE / WARN、负载和收发计数 |
| LIVE-06 statistics selector is independent | PASS | stat=3，control=0 |
| LIVE-07 channel context target found | PASS | CAN-FD 2 行可右键 |
| LIVE-08 channel 3 bus off/on control | PASS | loopback_on_tx=True，offline_tx=False |

机器可读结果：[`live_acceptance.json`](evidence/0.4.0/ui/live/live_acceptance.json)。

## 截图

- [`01_trace_dual_channel.png`](evidence/0.4.0/ui/live/01_trace_dual_channel.png)
- [`02_statistics_channel3.png`](evidence/0.4.0/ui/live/02_statistics_channel3.png)
- [`03_trace_channel_context_menu.png`](evidence/0.4.0/ui/live/03_trace_channel_context_menu.png)
- [`04_trace_after_channel_control.png`](evidence/0.4.0/ui/live/04_trace_after_channel_control.png)

## 修复说明

初轮实测中同步发送 `sync=True` 超时，但 Trace 已显示 Tx/Rx。定位根因为 GraphPage 在接收线程调用 Tk `BooleanVar.get()`；主线程等待 TX_ACK、接收线程等待 Tk 主线程，形成死锁。现将暂停状态改为 UI 线程更新、接收线程只读普通标志，复测双通道同步发送均恢复正常。

底部状态栏改为逐通道显示真实 STAT 状态、估算负载和收发计数，不再跟随隐藏控制通道，避免另一通道有数据时仍显示旧通道的 NO ACK。

## 其他验证

- `python3 -m BusSpyTool.tools.selftest`：all checks passed。
- 固件 0.4.0 已重新构建并烧录，设备上报 `firmware=0.4.0`、`hardware=BSP-HW-0.2.0`、`endpoints=[0,3]`。
- 外部总线长时稳定性与 Wi-Fi 开启场景仍未在本次验收范围内。
