# BusSpyTool 1.0.1.0 测试报告

- 日期：2026-12-10
- 上位机版本：`1.0.1.0`（`HOST_VERSION`）
- 固件版本：`0.3.2`（Wi-Fi 默认关闭）
- 板卡：ESP32-S3-N16R8 + MCP2518FD，序列号 `C49E7E38477C`
- 对端：TOSUN TC1034，CAN-FD channel 0，500k/2M，模拟 ADCU11
- 证据目录：`docs/evidence/1.0.1.0/`

## 1. 新增功能

| 功能 | 说明 |
|---|---|
| Trace 双击改信号 | 展开报文后双击信号值，回车立即发到总线 |
| 信号页双击改信号 | 双击“值”列，回车发送 |
| 非法值处理 | 非数字、越界、编码失败都不发送，显示保持原值 |
| CRC/counter 保护 | E2E 报文的 CRC/counter 信号只读，由 E2E 引擎自动生成 |
| Update Bit | 不作为 CRC/counter 处理，可以手改 |
| 接收覆盖 | 修改后下一条接收帧仍会覆盖显示值 |
| 左树多选 | 报文/信号支持 Ctrl/Shift 多选 |
| 右键添加 | “添加到发送列表”“添加到信号监视” |
| 信号选择多报文 | 「添加信号…」可多选报文，再勾选信号 |
| E2E 可见 | 报文列表显示 `[E2E G]` 等 Profile；发送页显示组数和 Profile；信号页 E2E 列显示 `G OK/FAIL` |
| 历史变更 | 「帮助 → 历史变更记录」读取 `CHANGELOG.md` |

## 2. 自动化测试

### 2.1 基线 GUI 回归

```text
RESULT 17 pass, 0 fail, 6 blocked
```

0.3.2 原有 GUI 用例未回归；BLOCKED 仍为需要人工判断的项。

### 2.2 内联编辑（模拟设备）

| 检查 | 结果 |
|---|---|
| 信号页双击值列出现编辑框 | PASS |
| 回车后发送并记录“信号注入” | PASS |
| Trace 展开行双击值列出现编辑框 | PASS |
| CRC/counter 信号被拒绝 | PASS：`CRC/counter 由 E2E 自动生成，不能手改` |
| 超出范围被拒绝 | PASS：`高于最大值 87.5` |

### 2.3 左树多选与右键

| 检查 | 结果 |
|---|---|
| 多选 2 条报文加入发送列表 | PASS：生成 2 个发送项 |
| 选中报文加入信号监视 | PASS：6 个信号进入监视 |
| 「添加信号…」多选 2 条报文 | PASS：合并显示 8 个信号，勾选 2 个成功加入 |
| 右键菜单绑定 | PASS：菜单项调用同一组方法 |

### 2.4 真实总线（TOSUN 模拟 ADCU）

拓扑：TOSUN 发送 `AdcuZCUCANFD1Fr04`（ID `0x109`，64 B，FD+BRS，Profile G，8 组）；
BusSpy 模拟 BCM 等节点，接收该报文并在信号页注入。

| 场景 | RX | 更新次数 | 注入 | E2E 校验 |
|---|---|---|---|---|
| 单节点 BCM | True | 23 | True | True |
| 多节点 BCM+ZCU+DHU | True | 23 | True | True |
| 全选除 ADCU 外所有节点 | True | 23 | True | True |
| CRC 信号手改 | - | - | 拒绝 | - |

TOSUN 收到注入帧后，`E2EConfig.check()` 对该报文 8 个组全部返回 True。

## 3. 证据

- `docs/evidence/1.0.1.0/feature_e2e.png`：报文树 `[E2E G]` 标记、发送页
  `E2E: AdcuZCUCANFD1Fr04 (8 组, Profile G)`；
- `docs/evidence/1.0.1.0/changelog.png`：「帮助 → 历史变更记录」；
- 真实总线原始输出见本轮测试日志（TOSUN 帧数据、E2E check、CRC guard）。

## 4. 已知限制

- 注入使用该报文最近一次 RX 数据，改一个信号后整帧重新编码并发送；
- 若总线另有真实发送节点，同一 ID 可能出现两帧，属于注入工具的预期行为；
- CRC/counter 只读；Update Bit 等其他信号可改；
- 接收帧到达后覆盖手改值，不提供“锁定显示”；
- 同一 USB CDC 口只能被一个进程打开，测试脚本/窗口需先断开再重连。
