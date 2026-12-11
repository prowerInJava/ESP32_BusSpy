# MCP2518FD 时钟参考接线

## 当前固件

**时钟同步不需要 CLKO 接线。** ESP32 与 MCP2518FD 的时钟同步通过 SPI 读取
MCP TBC，在 `clock_sync.c` 中估计 offset/drift；周期发送使用同步后的时基。
但当前固件会配置 CLKO 输出约 4 MHz，并在 GPIO14 上用 PCNT 监测，因此开发板
建议保留 `CLKO→GPIO14`；不接时同步仍可工作，但 `clko` 监测不可用。

## 晶振与时钟源边界

当前整板有 **3 个物理 40 MHz 时钟源**：ESP32 模块晶振、CAN-FD1 MCP 模块
板载晶振、CAN-FD2 MCP 模块板载晶振。三者独立运行，不需要共享一颗晶振，
也不需要把 MCP 的 CLKO 接回 ESP32 当作系统时钟。

固件只使用 **1 个逻辑主时基**：CAN1 TBC。ESP32 与 CAN2 的本地时间通过
TBC 采样和软件映射统一到 CAN1；这不减少物理时钟源数量。
CLKO 是 MCP 本地时钟的分频输出，不是晶振输入，也不参与主时基映射。

## 可选 CLKO 接线（开发板临时）

仅用于测量 MCP 时钟或后续外部时钟参考：

| MCP2518FD Pro | ESP32-S3 | 本板排针 |
|---|---|---|
| CLKO | GPIO14 | J1.20 |
| GND | GND | J1.22 / J2.22 |

要求：

- CLKO 是 3.3 V 逻辑（模块 P3 必须为 3V3，不要切 5V 逻辑）；
- 使用短线，和 ESP32 共地；
- 可在 MCP CLKO 源端串 **100 Ω** 电阻，减小振铃；
- 不要把 CLKO 接到 5V，也不要把它当 CAN_H/CAN_L。

## 重要冲突

GPIO14 在完整产品规划中仍保留为：

```text
CAN2.0B 2 INT
```

因此：

- 这是**开发板临时接法**，不是最终 PCB 分配；
- 正式产品要为 CLKO 单独预留 GPIO/测试点，或者把 CAN2.0B2 INT 改到其它脚；
- 不要在没有更新产品引脚表前直接锁定 PCB。

## 当前固件状态

固件目前会配置 MCP CLKO 为约 **4 MHz**，并在 GPIO14 上用 PCNT 监测
频率；`clock_sync` 仍然用 SPI TBC 做 ESP↔MCP 映射。CLKO 是硬件参考/
验证信号，不是 ESP32 的系统时钟输入；ESP32-S3 不能直接把 GPIO 时钟当作
`esp_timer` 时钟源。

实测日志示例：

```text
clock_sync: samples=20 mcp=9736343 esp=9919255 offset=-182912 us
            drift=38 ppm clko=3994451 Hz
```

PCNT 频率受任务采样和计数窗口影响，不能直接当作 ppm 级绝对精度；
它用于确认 CLKO 有输出和观察 MCP 时钟趋势。

## 双路规划

CAN2 增加后，采用 **CAN1 主时钟、CAN2 软件跟随**，不要让 CAN2 单独成为
另一个时间域。完整设计见 [`CLOCK_SYNC_DUAL_CAN.md`](CLOCK_SYNC_DUAL_CAN.md)。

## 相关图

- `docs/images/ESP32-S3-MCP2518FD-OLED-接线图.svg`
- `docs/images/ESP32-S3-DevKitC-clone-pinout.svg`
- `docs/images/ESP32-S3-5-CAN-GPIO-接线预留图.svg`
- `docs/BOARD_PINOUT.md`
- `docs/HARDWARE_PINOUT.md`
