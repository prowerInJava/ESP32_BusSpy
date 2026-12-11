# BusSpy 0.4.0 固件 / 1.1.0.0 上位机双通道适配

## 概述

本 PR 交付固件 **0.4.0**、硬件标识 **BSP-HW-0.2.0** 和上位机 **1.1.0.0**，完成 ESP32-S3 + 双 MCP2518FD 的固件、BSTP、时钟、GUI、CLI、模拟设备和测试适配。

CAN-FD1 固定为端点 0，CAN-FD2 固定为端点 3；单通道旧固件继续使用端点 0 legacy 模式。

## 固件与协议

- 双 MCP2518FD 独立 SPI、锁、在线状态、配置、过滤器、计数器、复位、E2E 和周期槽；
- `DEVICE_INFO` 静态上报端点 `[0,3]`，缺失控制器不影响另一路启动；
- STAT 保持旧 75 字节布局，追加通道与时钟有效标志，总长 77 字节；旧报文按端点 0 解码；
- CTRL、CFG、E2E 和 FILTER 按物理端点路由，未知端点不再回退到 CAN-FD1；
- CAN2 时间戳映射到 CAN1 TBC 主时基；映射过期、失效或复位代次不匹配时返回 0；
- 周期发送使用 CAN1 主时基，时钟未确认时暂停；
- 固件版本升级为 0.4.0，硬件版本升级为 BSP-HW-0.2.0。

## 上位机

- `DeviceCapabilities` 支持双端点与 legacy 单端点；
- 配置、统计、控制、复位、过滤、周期发送、E2E 和 CLI 均按通道隔离；
- Trace 同时显示两路，固定模式按 `(通道, ID)` 聚合；
- 发送页每条发送项绑定独立物理通道；
- 统计页增加独立通道选择，单通道设备自动置灰；
- 移除顶部控制通道选择；Trace 通道右键提供开启、关闭、复位和 CAN-FD/TDC 配置；
- 底部状态栏同时显示每个 CAN 通道的状态、负载和收发计数；
- 修复 GraphPage 在接收线程读取 Tk 变量导致同步发送等待 TX_ACK 超时的死锁；
- Wi-Fi 设置保留在「设备 → Wi-Fi 设置…」和状态栏。

## 文档与产物

- 更新双通道接线、时钟同步、硬件版本和固件发布文档；
- 新增 `docs/TEST_REPORT_0.4.0.md` 与 `docs/evidence/0.4.0/ui/live/`；
- 生成 Windows / Linux 上位机 1.1.0.0 发布包；
- 生成 `release/firmware/busspy-0.4.0.zip`。

## 测试与验证

- `selftest`：all checks passed；
- Ubuntu 实机验收：**10 PASS / 0 FAIL**；
- 固件 0.4.0 已烧录并确认 `firmware=0.4.0`、`hardware=BSP-HW-0.2.0`、`endpoints=[0,3]`；
- 通道 0 内部回环同步发送 24/24；
- TOSUN CH0/CH1 外部收发均进入正确物理通道；
- 双路 STAT、统计页独立选择、Trace 右键菜单、通道 3 开关均通过。

详细结果见 [`docs/TEST_REPORT_0.4.0.md`](docs/TEST_REPORT_0.4.0.md)。

## 已知限制

- 外部总线长时稳定性尚未完成；
- Wi-Fi 开启时的 CAN 射频干扰仍需硬件整改；
- GraphPage 的监视键尚未包含物理通道，同 ID 跨通道曲线仍可能混淆。
