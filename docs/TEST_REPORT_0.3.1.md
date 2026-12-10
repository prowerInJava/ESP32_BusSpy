# BusSpy 0.3.1 验收报告（进行中）

- 日期：2026-12-10
- 上位机 commit：`5630cce3e6e5fb763d667d817cd14b2d193383cd`
- 固件版本：`0.3.1`
- 固件构建：`firmware/build-idf/busspy.bin`
  SHA256 `9a97578acb7f59717c38270c8e85e941f3358b53f20084e6168117d6aa587dbe`
- 板卡：ESP32-S3-N16R8 + MCP2518FD，序列号 `C49E7E38477C`，硬件 profile `BSP-HW-0.1.0`
- 对端：ZQWL USBCANFD（`/dev/ttyACM2`）
- 连接：USB OTG（BSTP）与 CH343P（日志）
- 证据目录：`docs/evidence/0.3.1/`

> 本报告按 `docs/TEST_PLAN_0.3.1.md` 的 PASS / FAIL / BLOCKED 记录。
> 本轮 CAN 总线未与 USBCANFD 对接，所有需要真实对端的收发/周期用例保持
> BLOCKED；不以“源码存在”或历史报告替代。

## 1. 主机回归（UT）

| 用例 | 结果 | 证据 |
|---|---|---|
| UT-01 BSTP 编解码（含 ERR/RTR/IDE/FD/BRS/ESI） | PASS | `selftest` |
| UT-02 物理端点隔离 | PASS | `selftest` |
| UT-03 重名数据库身份 | PASS | `selftest` |
| UT-04 Trace 方向（RX/TX 计数与方向） | PASS | `selftest` + GUI-06 |
| UT-06 缓冲边界 | PASS | `selftest` + GUI-13 |
| UT-07/08 数据库精确编解码 | PASS | native/cantools 差分：539 报文 / 8,331 信号，decode/encode 各 14,340 次，0 mismatch |
| UT-10 E2E | PASS | `e2e_vectors` 全部 Profile 向量 |
| UT-11 工程往返 | PASS | `selftest` |
| UT-12 工程错误输入 | PASS | 非 JSON、顶层非对象、高版本均按约定处理 |
| UT-13 UI 脚本输出 | PASS | 各脚本输出 JSON/截图，失败退出码非零 |
| UT-05/09 类型/ARXML 路由 | 部分 | GUI-08 类型 PASS；ARXML 路由见 UI 13/13 |

## 2. GUI 验收

### 2.1 自动化子集（`ui_acceptance_031.py`）

```text
RESULT 14 pass, 0 fail, 5 blocked
```

| 用例 | 结果 | 说明 |
|---|---|---|
| GUI-01 空信号页 | PASS | 0 items |
| GUI-02 已知信号值 | PASS | Counter=42，与固定 payload 一致 |
| GUI-06 固定聚合/混合方向 | PASS | RX 计数 100，方向 Tx/Rx |
| GUI-07 滚动模式 | PASS | 行数有界 |
| GUI-08 类型标记 | PASS | CAN / CAN-FD / BRS / ESI / RTR / ERR |
| GUI-09 已知/未知报文 | PASS | 已知命名，未知 ID 仍可见 |
| GUI-12 工程保存/重开 | PASS | 发送项与 hardware 快照恢复 |
| GUI-13 队列边界 | PASS | pending 有界、丢弃计数 |
| GUI-14 冷启动发送默认值 | PASS | ID/数据空、FD/BRS 关、周期 0 |
| GUI-03/04/05/10/11 | 见下 | 由 ARXML 脚本/人工覆盖 |

### 2.2 ARXML（mock 设备）

`ui_arxml_test --mock`：

```text
RESULT 13/13 passed
```

覆盖：ARXML 加载、通道/节点、E2E 自动解析（33 条）、当前通道 81 报文、
Trace 10 个聚合、信号页默认空白、当前通道 RX 选择器 76 条、只监视主动选择
的 1 个信号、E2E TX/编码/Protect。

## 3. 硬件验收（单路）

`hw_acceptance_031.py --no-peer`：

```text
RESULT 14 pass, 0 fail, 11 blocked
```

### PASS

| 用例 | 结果 |
|---|---|
| HW-01 版本/能力来源 | PASS，`0.3.1` / `device` |
| HW-18 DEVICE_INFO | PASS：型号、固件版本、`BSP-HW-0.1.0`、序列号、端点 0 present、1–5 absent、拒绝未装配端点配置/发送 |
| HW-10 配置读回 | PASS：Classic/ISO/non-ISO、Normal/Listen/Loopback、原始时序 |
| HW-07 同步发送（BUS_OFF） | PASS：离线时返回失败 |
| HW-09 周期暂停/恢复/删除 | PASS：active 1→0→1→0 |
| HW-13 E2E RX 校验 | PASS：正确帧通过、坏 CRC 拒绝 |
| HW-17 主机断连/重连 | PASS |

### BLOCKED（本轮总线未接对端）

| 用例 | 原因 |
|---|---|
| HW-04 Classic RX/TX | 设备 `NO ACK`，USBCANFD 收到 0 帧 |
| HW-05 CAN-FD 12/16/32/64 | 同上 |
| HW-06 ID 边界（对端收帧部分） | 同上；主机非法 ID 拒绝已 PASS |
| HW-07 正常总线同步发送 | 无 ACK |
| HW-08 10/100 ms 周期 | 无对端，`tx_fail` 增长 |
| HW-11 硬件/软件过滤 | 无对端发帧 |
| HW-12 E2E pre-TX | 无 ACK，无 TX 回显 |
| HW-02 OLED 缺失 | 需要断开 OLED |
| HW-14 统计/OLED 一致性 | 需人工同时采集 |
| HW-15 Wi-Fi/LED | 需 Wi-Fi 客户端/LED 现场配置 |
| HW-16 1h 长稳 | 依赖真实总线负载 |

## 4. 0.3.0 旧固件兼容

临时烧回 `busspy-0.3.0.zip` 后：

```text
fw 0.3.0  source legacy  confirmed False  channels [0]
```

主机按单路 CAN-FD 兼容配置运行，并提示“硬件能力未由设备确认”；随后已重新
烧回 0.3.1。结论：HW-18 的 legacy 分支 PASS。

## 5. 结论与待办

- 0.3.1 固件、DEVICE_INFO 能力清单、legacy 兼容、端点 gating、工程 v2 和
  E2E/数据库/GUI 回归均通过；
- 当前唯一阻塞是 **CAN 总线未接对端**：设备 NO ACK，USBCANFD 收到 0 帧；
- 接好 `USBCANFD 7/2 ↔ MCP 8/4`、共地、两端 120Ω 后，重跑
  HW-04/05/06/07/08/11/12，并补 HW-02/14/15/16；
- 全部 PASS 后生成本报告的最终版并打包 `firmware/build/busspy-0.3.1.zip`。
