# BusSpy 0.3.1 验收报告（进行中）

- 日期：2026-12-10
- 上位机 commit：`5630cce3e6e5fb763d667d817cd14b2d193383cd`
- 固件版本：`0.3.1`（含 Wi-Fi 开关与 Listen-Only/Loopback 模式修复）
- 固件构建：`firmware/build-idf/busspy.bin`
  SHA256 `7a2c14675fc141b7e477ba4020b3cb1936c151771d5e27e968349218ec73cdbf`
- 板卡：ESP32-S3-N16R8 + MCP2518FD，序列号 `C49E7E38477C`，硬件 profile `BSP-HW-0.1.0`
- 对端：TOSUN TC1034（`7035383B263B11BF`，CAN-FD channel 0，500k/2M，内置 120 Ω）
- 连接：USB OTG（BSTP）；CH343P 仅用于烧录
- 证据目录：`docs/evidence/0.3.1/`

> 本报告按 `docs/TEST_PLAN_0.3.1.md` 的 PASS / FAIL / BLOCKED 记录。
> **重要：测试期间必须关闭设备 Wi-Fi**（`cli wifi --off`）。实测 Wi-Fi AP
> 开启时 2.4 GHz 射频会完全压制 CAN 总线：设备 NO ACK、对端收到 0 帧；
> 关闭后同一接线、同一配置立即恢复正常。详见第 3.3 节。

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
RESULT 17 pass, 0 fail, 6 blocked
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
| GUI-15 Wi-Fi 开关默认关 | PASS | UI 与设备状态均为关 |
| GUI-15 Wi-Fi 功率可调 | PASS | 8 dBm 写入并显示在状态栏 |
| GUI-15 Wi-Fi 开关状态同步 | PASS | 开启后状态栏显示 `Wi-Fi 开 · 8 dBm` |
| GUI-03/04/05/10/11 | 见下 | 由 ARXML 脚本/人工覆盖 |
| GUI-15 开启警告弹窗 | BLOCKED | 需人工确认弹窗 |

截图：`docs/evidence/0.3.1/ui/00_wifi_default_off.png`（默认关）、
`00_wifi_on.png`（开启后）、`01`–`04` 为信号/Trace 页。

### 2.2 ARXML（mock 设备）

`ui_arxml_test --mock`：

```text
RESULT 13/13 passed
```

覆盖：ARXML 加载、通道/节点、E2E 自动解析（33 条）、当前通道 81 报文、
Trace 10 个聚合、信号页默认空白、当前通道 RX 选择器 76 条、只监视主动选择
的 1 个信号、E2E TX/编码/Protect。

## 3. 硬件验收（单路）

`hw_acceptance_031.py --peer tosun`，完整 60 s 周期：

```text
RESULT 24 pass, 0 fail, 4 blocked
```

证据：`docs/evidence/0.3.1/hw/hw_acceptance_031.json`（2026-12-10T14:54:58）。

### PASS

| 用例 | 结果 |
|---|---|
| HW-01 版本/能力来源 | PASS，`0.3.1` / `device` |
| HW-18 DEVICE_INFO | PASS：型号、固件版本、`BSP-HW-0.1.0`、序列号、端点 0 present、1–5 absent、拒绝未装配端点配置/发送 |
| HW-10 配置读回 | PASS：Classic/ISO/non-ISO、Normal/Listen/Loopback、原始时序 |
| HW-07 同步发送 | PASS：正常总线成功，BUS_OFF 时失败 |
| HW-04 Classic 双向 | PASS：对端→设备 20/20，设备→对端 20/20 |
| HW-05 CAN-FD | PASS：12/16/32/64 B，BRS 与无 BRS 均通 |
| HW-06 ID 边界 | PASS：标准/扩展边界收发正常，非法 ID 主机拒绝 |
| HW-08 周期 10/100 ms | PASS：6002 帧 p99=33 µs、599 帧 p99=54 µs，miss=0，tx_fail=2 |
| HW-09 周期控制 | PASS：暂停/恢复/删除，active 1→0→1→0 |
| HW-11 硬件/软件过滤 | PASS：硬件 filter 拦截 0/放行 10，软件过滤有效 |
| HW-12 E2E pre-TX | PASS：24 次回显 |
| HW-13 E2E RX | PASS：正确帧通过、坏 CRC 拒绝 |
| HW-17 主机断连/重连 | PASS |
| Listen-Only / Loopback | PASS：Loopback 下同步发送成功并自收；配后模式不再被 TDC 写回 Normal |

### BLOCKED

| 用例 | 原因 |
|---|---|
| HW-02 OLED 缺失 | 需要断开 OLED 的硬件操作 |
| HW-14 统计/OLED 一致性 | 需人工同时采集串口/OLED |
| HW-15 Wi-Fi/LED | 需 Wi-Fi 客户端/LED 现场配置 |
| HW-16 1 h 长稳 | 本轮未执行，见后续 soak |

### 3.3 Wi-Fi 射频干扰（本轮关键发现）

同接线、同固件、同 500k/2M 配置，只切换 Wi-Fi：

| 场景 | TOSUN 收到 BusSpy | BusSpy 收到 TOSUN |
|---|---|---|
| Wi-Fi 开 | 0 帧（连错误帧都没有） | 0 有效帧，`REC≈128`，持续 NO ACK |
| Wi-Fi 关 | 每 2 s 收到 `0x7F0` 探测帧 | 20/20 帧，标准/经典计数正常 |

关闭 Wi-Fi 后设备同步发送成功，对端收到完整数据：

```text
TOSUN 2.403 ch0 CAN 0x123 [8] 11 22 33 44 55 66 77 88
```

期间还做过：125k/500k 降速、TOSUN 通道 0–3 扫描、更换 MCP2518FD 模块、
检查 CANH/CANL 与终端电阻；均不能恢复。唯一有效变量是 Wi-Fi 射频开关。
固件原本已把 Wi-Fi 发射功率限制到 2 dBm，仍足以完全压制 CAN，说明是
板级射频耦合/屏蔽问题，需要硬件整改（天线远离 CAN、共模扼流、屏蔽/双绞）。

### 3.4 设备侧 Wi-Fi 指示与免按键烧录

- OLED 右上角新增 Wi-Fi 图标：关闭时画经典扇形 + 斜杠；开启时按当前发射
  功率画 1–4 格（2–7 dBm 1 格、8–13 2 格、14–19 3 格、20 4 格）。频点文本
  改为 `500k-2M`（2000k→2M，8000k→8M），与图标不再重叠。
- 上位机「设备 → Wi-Fi 设置…」为单个对话框：射频开关 + 2–20 dBm 滑动条，
  开关关闭时滑动条禁用；开启前弹出 CAN 干扰警告。
- 最小 2 dBm 来自 ESP-IDF API 下限（8–84 × 0.25 dBm），1 dBm 非法。
- `STAT.payload[73]` 上报 Wi-Fi 最大功率；`wifi --power 9` 后读回 9 dBm，
  再恢复 2 dBm。
- 固件 `CTRL_DOWNLOAD(12)` 已验证：`cli download` 后设备枚举为
  `303a:0009`；烧录改用 `--after=watchdog-reset`，烧完自动回到应用
  （`303a:4001`），不再需要按 BOOT 或断电。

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
- 硬件单路验收在 **关闭 Wi-Fi** 后取得 `24 pass / 0 fail / 4 blocked`，
  Classic、CAN-FD、ID 边界、周期、过滤、E2E、断连重连均有真实对端证据；
- **Wi-Fi 开启时 CAN 完全不可用**，是本轮最重要的产品级问题：需要在硬件
  上整改天线位置/屏蔽/共模，或在产品逻辑里默认关闭 Wi-Fi；
- 剩余 BLOCKED：HW-02（OLED 拔线）、HW-14（人工比对）、HW-15（Wi-Fi/LED
  现场）、HW-16（1 h 长稳）；
- 固件新增 `CTRL_WIFI_OFF/ON`、`CTRL_WIFI_POWER`（2–20 dBm，默认 2，
  NVS 持久化，Wi-Fi 默认关闭）、`CTRL_DOWNLOAD`（免按键进 ROM 下载模式）
  与 Listen-Only/Loopback 修复；上位机新增 Wi-Fi 开关/功率菜单和开启警告，
  GUI 自动化 `17 pass / 0 fail / 6 blocked`；
