# BusSpy 固件 0.4.4 / 上位机 1.2.0.1 测试报告

- 测试日期：2026-12-15
- 固件：`0.4.4`，四个发布变体
- 上位机：`1.2.0.1`
- 硬件：ESP32-S3-N16R8 + 2 × MCP2518FD，`BSP-HW-0.2.0`，物理端点 0 / 3
- 对端：同星 USB-CANFD，序列号 `7035383B263B11BF`
- 实机烧录：CH343P `/dev/ttyACM0`；BusSpy 原生 CDC0 `/dev/ttyACM1`
- 证据目录：`docs/evidence/0.4.4/`

## 1. 版本与结论

本轮同时修改了上位机和固件，因此按项目规则将上位机 bugfix 版本升至 `1.2.0.1`，固件 bugfix 版本升至 `0.4.4`；硬件版本 `BSP-HW-0.1.0` / `BSP-HW-0.2.0` 不变。

| 范围 | 结果 |
|---|---|
| 四个固件变体构建与 ZIP 校验 | PASS |
| Windows / Linux 上位机构建与包内版本核对 | PASS |
| Python 语法检查、core selftest | PASS |
| 节点三态 / Override 回归 | 25/25 PASS |
| 通道、统计、Wi-Fi、Trace、Graph 回归 | 23/23 PASS |
| 0.4.4 `dual-no-sleep` 实机快速验收 | 24 PASS / 0 FAIL / 4 BLOCKED |
| Linux 真实 GUI：双路 ADCU 联调、STAT、Wi-Fi、Trace | PASS |
| 四变体逐一无刷写回归、1h 长稳、OLED 人工用例 | 本轮未执行 |

本报告不把构建通过等同于四个变体均已实机验收。0.4.4 实机烧录和快速验收使用 `dual-no-sleep`；其余三个变体本轮完成构建、打包和包内校验。

## 2. 固件构建与发布包

ESP-IDF v6.1.1 构建四个变体全部成功。

| 变体 | 硬件 profile | 端点 | 电源策略 | App 大小 |
|---|---|---|---|---|
| `single-sleep` | BSP-HW-0.1.0 | 0 | auto-sleep | `0xfb880` |
| `single-no-sleep` | BSP-HW-0.1.0 | 0 | no-sleep | `0xf8b20` |
| `dual-sleep` | BSP-HW-0.2.0 | 0, 3 | auto-sleep | `0xfd840` |
| `dual-no-sleep` | BSP-HW-0.2.0 | 0, 3 | no-sleep | `0xfabd0` |

| ZIP | SHA256 |
|---|---|
| `busspy-0.4.4-single-sleep.zip` | `aad568e7a09ba3a4c267234c30cd9c5f2077a1ac28eba863a763c637ac63e100` |
| `busspy-0.4.4-single-no-sleep.zip` | `ff6cff72ec9a98e24d16dbe3e8c394cd5a7263d1e2607c8571e63800d3c032b6` |
| `busspy-0.4.4-dual-sleep.zip` | `130141e1517b1e32eda113bcfd4c192285297f5a6b86a06e251945abfe0da975` |
| `busspy-0.4.4-dual-no-sleep.zip` | `5032ebb881743cab81a1b8363605481da8787c00a1063b570735fa4f46da4bf1` |

四个 ZIP 内部 `SHA256SUMS` 均校验通过。

## 3. 上位机构建与回归

Windows / Linux PyInstaller onedir 构建成功，ZIP 内 `HOST_VERSION` 均为 `1.2.0.1`。

| ZIP | SHA256 |
|---|---|
| `BusSpyTool-1.2.0.1-win-x86_64.zip` | `1c9097a9ae7de5074927069a47dae556ede350872291bb6b318500dac560cc69` |
| `BusSpyTool-1.2.0.1-linux-x86_64.zip` | `05d9b6332cb8ba1f7ce6f957c79ea6cdc1ce254cd8db9aefef43d6f281b9bdc8` |

本地回归结果：

- 修改的 Python 模块全部通过 `py_compile`；
- `tools/selftest.py`：all checks passed；
- `test_node_override.py`：25/25 PASS；
- `test_channel_stats.py`：23/23 PASS；
- `git diff --check`：通过。

节点与 Override 覆盖：绿色周期模拟、黄色软件 Override、无色忽略、双击状态循环、ARXML 零模拟节点、Override 不发送 CAN 帧、下一真实帧清除 Override、Signal/Trace/Graph 显示 Override、跨数据库同 ID 隔离。

![三态节点树](evidence/0.4.4/host-fixes/tri-state-tree.png)

![黄色 Override 信号页](evidence/0.4.4/host-fixes/yellow-override-signal.png)

![Override 清除](evidence/0.4.4/host-fixes/override-cleared-signal.png)

## 4. 0.4.4 实机快速验收

烧录 `dual-no-sleep 0.4.4` 后，设备身份为：

```text
固件 0.4.4 · BSP-HW-0.2.0 · 端点 [0, 3] · 电源 no-sleep
```

执行：

```bash
PYTHONPATH=/home/qianli/projects python3 tools/hw_acceptance_031.py \
  --usb /dev/ttyACM1 --peer tosun \
  --tosun-serial 7035383B263B11BF \
  --expect-version 0.4.4 --quick \
  --out docs/evidence/0.4.4/hw
```

结果：**24 PASS / 0 FAIL / 4 BLOCKED**。

通过项包括版本与能力来源、DEVICE_INFO、端点 0/3 身份、未装配端点拒绝、配置回读、正常/离线同步发送、Classic 双向 20/20、FD 12/16/32/64 与 BRS/no-BRS、ID 边界、软件/硬件过滤、E2E、10/100 ms 周期发送、暂停恢复删除、USB 断开重连。

BLOCKED 项及原因：

- HW-02：需要断开 OLED 的人工用例；
- HW-14：需要同时采集串口与 OLED 状态；
- HW-15：需要 Wi-Fi 客户端/LED 现场配置；
- HW-16：1 小时长稳，本脚本默认不执行。

周期发送日志含 `tx_fail=45`，发生在无 ACK / 离线验证阶段；脚本按实际入队及对端结果判定，发送周期项为 `miss=0`。本报告不将该计数解释为总线无损。

证据：`evidence/0.4.4/hw/hw_acceptance_031.json`。

## 5. Linux 真实 GUI 联调

使用 Linux GNOME 真实上位机，同星模拟 ADCU11，BusSpy 模拟其余节点；加载 `adcu11.arxml` 的 `ZCU_CANFD1` 与 `ChassisCANFD1`，两路均配置 500 kbit/s 仲裁段、2 Mbit/s 数据段。

验证过程：

1. 连接后读取设备身份，确认 `0.4.4 / BSP-HW-0.2.0 / [0,3] / no-sleep`；
2. 执行 0x529 突发、6 次时间同步、0x529 保活、车辆模式和 0 km/h 车速唤醒；
3. 同星 ADCU11 两路周期帧启动，BusSpy 两路收发计数持续增长；
4. STAT 页运行时间、收发帧、总线负载和缓存持续刷新；
5. Wi-Fi 开启 ACK 返回 `True`，状态栏显示“Wi-Fi 开”；关闭 ACK 返回 `True`，状态恢复“Wi-Fi 关”；
6. Trace 固定聚合模式显示稳定周期，例如 10 ms、20 ms、100 ms；滚动模式按设计仅展示逐帧时序，周期列为空。

![STAT 持续刷新](evidence/0.4.4/host-fixes/linux-044-stat.png)

![Wi-Fi 开启](evidence/0.4.4/host-fixes/linux-044-wifi-on.png)

![Wi-Fi 关闭](evidence/0.4.4/host-fixes/linux-044-wifi-off.png)

![Trace 固定聚合周期](evidence/0.4.4/host-fixes/linux-044-trace-fixed.png)

![Linux 实机波形图](evidence/0.4.4/host-fixes/linux-044-graph.png)

## 6. 已知限制

- 本轮 0.4.4 只实机烧录并验收 `dual-no-sleep`，其余三个变体未做无刷写回归；
- 1 小时长稳、OLED 人工状态和 Wi-Fi 客户端/LED 现场验证未执行；
- 历史 0.4.3 的“清除硬件过滤后外部接收可能停止”问题未在本轮专项复测；
- 单路固件在双路硬件上的兼容性本轮未复测，不等同于原生单路 PCB 验收；
- `pr.md` 与 `docs/SESSION_HISTORY.md` 仅保留本地，不纳入 Git。
