# ESP32-S3 五路 CAN 产品架构与开发板联调说明

## 产品架构与设计基线

![五路 CAN 与 W5500 产品架构图](./images/ESP32-S3-5-CAN-product-architecture.svg)

| 项目 | 用户确认的目标 |
|---|---|
| CAN 物理口 | 3 路独立 CAN2.0B + 2 路独立 CAN-FD，共 5 路 |
| CAN-FD 数据段速率 | 两路目标最高 8 Mbps；典型负载，具体利用率/零丢帧验收值未定 |
| 以太网 | 保留 W5500 |
| 供电/隔离 | USB-C 5 V；非隔离，CAN 地与设备地共地 |

产品设计基线是 **3 路独立 CAN2.0B + 2 路独立 CAN-FD + W5500**。当前开发原型已实现双路 CAN-FD（端点 0/3），其余端口从架构、通道 ID 和驱动接口层面同步规划，不等硬件到手后再改软件架构。

### BusSpy 产品硬件版本

BusSpy 自有板卡版本统一写作 `BSP-HW-MAJOR.MINOR.PATCH`，语义和升级条件见
[`DESIGN.md`](DESIGN.md)。该版本不同于 ESP32 开发板厂商丝印、
固件版本、BOM 修订和生产批次。

| 标识 | 硬件边界 | 状态 |
|---|---|---|
| `BSP-HW-0.1.0` | ESP32-S3 N16R8 开发板 + 单路 MCP2518FD 联调配置；endpoint 0 可用 | 历史开发原型标识 |
| `BSP-HW-0.2.0` | ESP32-S3 N16R8 开发板 + 双路 MCP2518FD；端点 0/SPI2 与端点 3/SPI3 已实现 | 当前开发原型，不代表产品 PCB 定版 |
| `BSP-HW-1.0.0` | 首版 BusSpy 产品 PCB；目标 3 路 Classic CAN、2 路 CAN-FD、W5500，具体器件/接口/并发能力须定版验证 | 规划中，尚未发布 |

产品 PCB 定版时，应把硬件版本、原理图/PCB 文件、BOM 修订、endpoint ID 与物理连接器/控制器映射一起归档。新增兼容端点升级 MINOR；改变已有端点电气定义或映射升级 MAJOR；不影响接口能力的制造修正只升级 PATCH 或 BOM 修订。预留 endpoint ID 不代表有对应实体端口。

| BSTP 通道 ID | 端点 | 阶段 | 预期硬件路径 |
|---:|---|---|---|
| 0 | CAN-FD 1 | 当前阶段 | MCP2518FD 控制器 + CAN-FD 收发器 |
| 1 | CAN2.0B 1 | 预留 | ESP32-S3 TWAI + 经典 CAN 收发器 |
| 2 | Ethernet | 预留 | W5500；独立网络接口，不是 CAN 控制器 |
| 3 | CAN-FD 2 | 当前开发原型 | MCP2518FD 控制器 + CAN-FD 收发器；当前使用 SPI3 |
| 4 | CAN2.0B 2 | 预留 | 独立外部经典 CAN 控制器 + 收发器 |
| 5 | CAN2.0B 3 | 预留 | 独立外部经典 CAN 控制器 + 收发器 |

### 产品 GPIO / 总线分配预留

为避免以后加控制器时重接 CAN-FD 1，先按完整产品保留两组 SPI 总线。下表是当前**产品布线基线**，依据用户提供的天线版开发板引脚图（IMG_6560）及卖家对该板引脚布局的确认（IMG_6559）；不是从旧果云引脚图推导。ESP32-S3 GPIO Matrix 允许 SPI 信号映射到一般 GPIO。CAN-FD 1 的 GPIO 9–13 在本设计中固定预留；开发板 V1.4 原理图已核对（见下节），PCB 定版前仍需按产品板逐项复核。

| 功能 / 器件 | 总线信号或 GPIO | 预留用途 |
|---|---|---|
| SPI2 / CAN-FD 总线 A | SCK GPIO 12、MOSI GPIO 11、MISO GPIO 13 | CAN-FD 1、CAN-FD 2 共用信号线 |
| CAN-FD 1 | CS GPIO 10、INT GPIO 9 | **产品基线固定；与当前 MCP2518FD 联调接线一致** |
| CAN-FD 2 | CS GPIO 6、INT GPIO 5 | 独立片选和中断 |
| SPI3 / 外设总线 B | SCK GPIO 18、MOSI GPIO 17、MISO GPIO 16 | Classic CAN 2/3 控制器与 W5500 共用信号线 |
| CAN2.0B 1 | TWAI TX GPIO 1、RX GPIO 2 | 使用 ESP32-S3 内置 TWAI |
| CAN2.0B 2 | CS GPIO 15、INT GPIO 14 | 独立外部经典 CAN 控制器；GPIO14 也可临时接 MCP CLKO，正式产品需二选一 |
| CAN2.0B 3 | CS GPIO 4、INT GPIO 21 | 独立外部经典 CAN 控制器 |
| W5500 | CS GPIO 47、INT GPIO 38 | SPI3 上独立片选与中断；RSTn 由 I2C 扩展器或上电复位电路管理，不额外占用 MCU GPIO |
| OLED / I2C 扩展 | SCL GPIO 8、SDA GPIO 7 | 保留现有 OLED 接线；如需每路收发器模式控制，可在同一 I2C 总线增加 GPIO 扩展器 |
| USB CDC | GPIO 19/20 | 原生 USB 保留，不分配给 CAN/SPI |

计划上 SPI2 只承载两路 CAN-FD；SPI3 承载两路外置经典 CAN 控制器和 W5500。当前开发原型为快速联调，将第二路 CAN-FD 临时接在 SPI3（SCK 18、MOSI 17、MISO 16），产品 PCB 阶段再按最终总线架构调整。每个 SPI 器件独立 CS、独立 INT，避免后续新增设备占用 CAN-FD 1 的 GPIO。SPI 组负载仍须用双 FD、双经典 CAN、W5500 与 USB 并发测试；若测得吞吐不足，应在 PCB 定版前调整总线架构，而不是先把开发板连线误当最终产品图。

图中的“控制器 → 收发器”是每路 CAN 的功能链，不表示在现有 MCP2518FD Pro 模块外再串接一块收发器板；当前 Pro 模块已集成 CAN 收发器。产品板每个 CAN 物理口只配置一套收发器及其保护/终端网络。

**保留不用的引脚**：GPIO 0/3/45/46（启动绑带）、GPIO 19/20（USB）、GPIO 26–32（Flash/PSRAM）、GPIO 33–37（N16R8 Octal PSRAM 在芯片层面占用；模块仅引出 35–37，33/34 无引脚）、GPIO 39–42（外部 JTAG 调试）、GPIO 43/44（UART0 调试）及 GPIO 48（当前开发板 RGB 灯）。GPIO 38 和 47 已按上表分配。GPIO 35–37 即使在排针图上可见，也不能因物理引出就视为可用；33/34 在模块上没有引脚，但同样不应分配。

### 开发板 V1.4 原理图核对（N16R8，2026-11-30）

> **适用范围**：本节只适用于背面丝印为 `YD-ESP32-S3-COREBOARD V1.4`（VCC-GND）的板。
> 若实物是 `ESP32-S3-DevKitC-1` 或其 USB-C 克隆板，排针顺序不同，**不要套用本节 J1/J2 位置**；
> 按下面“如何确认手中板型”先判定，再按实际板型核对。

已核对 `YD-ESP32-S3-COREBOARD V1.4` 原理图。**上表引脚分配成立**：所有已分配 GPIO 都在 J1/J2 排针引出，未被板载外设占用，也未发现与 CAN-FD 1 的 GPIO 9–13 冲突。

| 核对项 | 原理图事实 | 结论 |
|---|---|---|
| 模块 | U4 `ESP32-S3-WROOM-1`；板支持 N8R2/N8R8/N16R8，本机为 **N16R8** | 按 N16R8 约束使用 |
| Octal PSRAM | 芯片层面 GPIO33–37 被 Octal PSRAM 占用（DQ4–DQ7/DQS）；WROOM-1 模块只引出 GPIO35–37，33/34 无引脚 | **GPIO33–37 一律不分配**；排针上实际可见的是 35–37 |
| 原生 USB | USB2 Type-C 的 D+/D− → GPIO19/20 | 保留，不分配给 CAN/SPI |
| USB-UART | USB1 Type-C → U2 `CH343P`；TXD/RXD → U0TXD/U0RXD（GPIO43/44），DTR/RTS 自动下载电路 | 可作为独立烧录/日志口 |
| RGB | U1 `XL-5050RGBC-WS2812B`，DI = GPIO48，VDD = 5 V | GPIO48 保留 |
| 电源 | 两路 USB VBUS 经 D1/D2 → 5 V；U3 `CJ6107A33GW` 5 V→3.3 V | 5 V/3.3 V 排针可用 |
| 按键 | BOOT = GPIO0，RST = CHIP_PU/EN | GPIO0 保留 |
| 板载 CAN | 无 CAN 控制器/收发器 | 全部 CAN 走外部器件 |

关键排针位置（V1.4）：

| 信号 | 排针 |
|---|---|
| GPIO9 / 10 / 11 / 12 / 13 | J1.14 / J1.15 / J1.16 / J1.17 / J1.18 |
| GPIO5 / 6 | J1.4 / J1.5 |
| GPIO16 / 17 / 18 | J1.8 / J1.9 / J1.10 |
| GPIO1 / 2 | J2.3 / J2.4 |
| GPIO4 / 14 / 15 / 21 | J1.3 / J1.19 / J1.7 / J2.17 |
| GPIO47 / 38 | J2.16 / J2.9 |
| GPIO7 / 8 | J1.6 / J1.11 |
| GPIO19 / 20 | J2.19 / J2.18 |
| GPIO48 | J2.15 |
| 3V3 / 5V / GND | J1.1 / J1.21 / J1.22、J2.22 等 |

补充：

- **SPI2 只用 1-line 模式**：GPIO9/14 是 SPI2 的默认 HD/WP 脚。CAN-FD 1 把 GPIO9 当 INT 使用，因此 `spi_bus_config_t` 必须把 `quadwp_io_num`、`quadhd_io_num` 设为 -1，不能启用 quad/dual 线。
- **SPI3 不要用默认引脚**：ESP32-S3 的 SPI3 默认脚与 N16R8 的 PSRAM 脚重叠；本方案用 GPIO Matrix 把 SPI3 映射到 GPIO18/17/16，合法且必要。
- **两个 Type-C 不要混**：原生 USB（GPIO19/20）用于 USB Serial/JTAG 或应用 CDC；CH343P（GPIO43/44）是独立 USB-UART，带 DTR/RTS 自动下载。应用一旦把原生 USB 用作 CDC，烧录/日志改走 CH343P。
- **GPIO39–42** 是 JTAG，**GPIO43/44** 是 UART0，**GPIO0/3/45/46** 是绑带脚，均保留。
- **GPIO33/34** 在该模块没有引脚；33–37 在芯片层面都不可用，保留列表按 33–37 保守处理。

> 依据：Espressif [ESP32-S3 Hardware Design Guidelines — Schematic Checklist](https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32s3/schematic-checklist.html)
> 原文为 “GPIO33 ~ GPIO37 are occupied and cannot be used for other functions”，
> 条件为 1.8 V/3.3 V、octal、in-package/off-package SPI flash/PSRAM
> （ESP32-S3R8 / S3R16V 等带 Octal PSRAM 的型号）。N16R8 属于该情况。

### 模块、官方 DevKitC 与本板不是一回事

| 名称 | 层级 | 说明 |
|---|---|---|
| `ESP32-S3-WROOM-1` / `WROOM-1U` | **模块** | 芯片 + Flash + PSRAM + 天线；WROOM-1 为 PCB 天线，WROOM-1U 为外部天线座。没有 USB 口、USB-UART 桥、按键或排针 |
| `ESP32-S3-DevKitC-1-N16R8` | **官方开发板** | 搭载 WROOM-1 N16R8 模块的官方板；带 USB 口、USB-UART 桥、稳压、BOOT/RST、RGB、排针 |
| `YD-ESP32-S3-COREBOARD V1.4` | **第三方开发板（本板）** | 同样搭载 WROOM-1 N16R8，但 USB-UART 是 CH343P、两个 Type-C、RGB/排针布局按 YD 原理图 |

- `N16R8` 是**模块规格**：16 MB Flash + 8 MB Octal PSRAM；不是某一家的板级型号。
- 因此“官方 DevKitC-1-N16R8”和本板共享**模块级约束**：GPIO33–37 被 Octal PSRAM 占用。
- 板级差异在于：USB-UART 芯片（本板 CH343P，官方 v1.1 为 single-chip USB-UART bridge，具体型号随版本/克隆板可能不同）、USB 连接器、排针顺序、稳压与指示灯。
- **不要拿官方 DevKitC 的排针图直接套本板**；本板的 J1/J2 映射以上面的 V1.4 核对表为准。

#### 如何确认手中板型

1. **背面丝印**：`YD-ESP32-S3-COREBOARD V1.4` / `VCC-GND` 才是本节的 YD 板；`ESP32-S3-DevKitC-1` 或没有板名，通常是官方板或克隆板。
2. **USB-UART 芯片丝印**：YD V1.4 是 `CH343P`；官方 DevKitC 常见 `CP2102N`/CP210x，克隆板两种都可能。
3. **Linux 枚举**：插 USB-UART 口后看 `lsusb`——
   - `1a86:xxxx` → CH343P/CH34x；
   - `10c4:ea60` → CP210x；
   - `303a:1001` → 原生 USB Serial/JTAG（不是 UART 口）。
4. **排针连续性**（断电，万用表通断档）：
   - 官方 DevKitC-1 的 J1 第 1、2 脚都是 3V3，第 3 脚是 EN/RST；
   - YD V1.4 的 J1 第 1 脚是 3V3，第 2 脚是 EN，第 3 脚是 GPIO4；
   - 官方 J2 第 1 脚是 GND，随后是 TX/RX；YD J2 的顺序不同。
   以板上方形焊盘/丝印确定第 1 脚，再按上述差异判断。

> **重要**：如果实物排针顺序与上面 V1.4 核对表不一致，说明它不是 YD V1.4，不能套用该表；请按实际板型的原理图重新核对，或先把背面丝印和 `lsusb` 结果发出来。

### DevKitC-1 兼容第三方板（CH343P，照片中的板）

当前照片板的特征：`ESP32-S3-N16R8` 模块、双 Type-C、CH343P、WS2812（GPIO48），排针顺序与 **官方 ESP32-S3-DevKitC-1** 基本一致，但不是官方板，个别克隆批次可能省略/调换引脚（照片右侧未见 GPIO7）。下表按官方 DevKitC-1 排布，**P0 只需实测 GPIO9–13 与 3V3/5V/GND**。

**J1（3V3/5V 侧）**

| 脚 | 信号 | 脚 | 信号 |
|---:|---|---:|---|
| 1 | 3V3 | 12 | GPIO8 |
| 2 | 3V3 | 13 | GPIO3 |
| 3 | EN / RST | 14 | GPIO46 |
| 4 | GPIO4 | 15 | **GPIO9（CAN-FD1 INT）** |
| 5 | GPIO5（CAN-FD2 INT） | 16 | **GPIO10（CAN-FD1 CS）** |
| 6 | GPIO6（CAN-FD2 CS） | 17 | **GPIO11（CAN-FD1 MOSI）** |
| 7 | GPIO7（OLED SDA） | 18 | **GPIO12（CAN-FD1 SCK）** |
| 8 | GPIO15（CAN2.0B2 CS） | 19 | **GPIO13（CAN-FD1 MISO）** |
| 9 | GPIO16（SPI3 MISO） | 20 | GPIO14（CAN2.0B2 INT） |
| 10 | GPIO17（SPI3 MOSI） | 21 | 5V |
| 11 | GPIO18（SPI3 SCK） | 22 | GND |

**J2（TX/RX 侧）**

| 脚 | 信号 | 脚 | 信号 |
|---:|---|---:|---|
| 1 | GND | 12 | GPIO36（N16R8 PSRAM，禁用） |
| 2 | TX / GPIO43（CH343P） | 13 | GPIO35（N16R8 PSRAM，禁用） |
| 3 | RX / GPIO44（CH343P） | 14 | GPIO0（BOOT） |
| 4 | GPIO1（TWAI TX） | 15 | GPIO45（绑带） |
| 5 | GPIO2（TWAI RX） | 16 | GPIO48（RGB） |
| 6 | GPIO42 | 17 | GPIO47（W5500 CS） |
| 7 | GPIO41 | 18 | GPIO21（CAN2.0B3 INT） |
| 8 | GPIO40 | 19 | GPIO20（USB D+） |
| 9 | GPIO39 | 20 | GPIO19（USB D-） |
| 10 | GPIO38（W5500 INT） | 21 | GND |
| 11 | GPIO37（N16R8 PSRAM，禁用） | 22 | GND |

> **ESP32 侧已实测确认**：2026-12-01 用 `demo/gpio_scan_firmware` 短接 GND，确认 GPIO1、2、4–18、21、38、47 与丝印一致，包含 MCP2518FD 使用的 GPIO9–13。ESP32 侧按 [`BOARD_PINOUT.md`](BOARD_PINOUT.md) 和 [`ESP32-S3-DevKitC-clone-pinout.svg`](images/ESP32-S3-DevKitC-clone-pinout.svg) 接线，不需要再逐脚猜。仍需确认的是 **MCP 模块 DB9/CH/CL 的针脚映射**，见下文。

> **本板实测图与完整表格**：见 [`BOARD_PINOUT.md`](BOARD_PINOUT.md)（2026-12-01 用短接 GND 实测 GPIO1、2、4–18、21、38、47）。
> **USB 口**：CH343P 口 VID `1a86`，可能枚举为 `ttyUSB*` 或 `ttyACM*`（本机实测 `ttyACM1`）；原生 USB 为 VID `303a`。烧录脚本按 VID 选择波特率，不按端口名。

**控制器模式脚**：每路收发器的 STBY/NSIL 必须有上电安全默认电平。若需要固件逐路切换模式或复位控制器/W5500，预留在 GPIO 7/8 的 I2C 扩展器上实现，避免额外占用关键 SPI/USB GPIO；扩展器型号和电气默认态需在最终器件选型后确认。即使 MCU/扩展器尚未启动，也必须由硬件电阻保证确定的安全状态。

![完整产品 GPIO 与总线接线预留图](./images/ESP32-S3-5-CAN-GPIO-接线预留图.svg)

**CAN-FD 1 引脚锁定**：GPIO 9 = INT、GPIO 10 = CS、GPIO 11 = MOSI、GPIO 12 = SCK、GPIO 13 = MISO。后续 CAN-FD 2 共用 SPI2 的 11/12/13，使用独立 CS GPIO 6 和 INT GPIO 5；其他 CAN 与 W5500 均分配到 SPI3，不占用 CAN-FD 1 的这些脚。V1.4 原理图已核对，未发现板级冲突；只有并发压力测试证明 SPI2 架构不满足目标时才调整这组分配。

**资料依据与定版边界**：引脚分配依据用户提供的天线版板卡引脚图及卖家对该板布局的回复；芯片限制核对 [ESP32-S3 Datasheet: GPIO restrictions and peripheral pin assignment](https://documentation.espressif.com/esp32-s3_datasheet_en.pdf) 与 [ESP-IDF GPIO Matrix documentation](https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-reference/peripherals/gpio.html)。本次已用 `YD-ESP32-S3-COREBOARD V1.4` 原理图核对（见下节），分配成立；PCB 出图前仍需按产品板复核，并完成并发压力测试。

ID 0–2 保留现有 BSTP v1 含义，新增端点只追加 ID，不重排或复用旧 ID。上位机定义见 `core/bstp.py:Chn`；固件的 CAN 驱动与 Ethernet 数据报接口见 `demo/fireware/main/busspy_interfaces.h`。CAN 控制器经统一 CAN 驱动接口接入；W5500 使用独立 Ethernet 接口，避免把网络包伪装成 CAN 通道。驱动配置、收发和状态接口按通道实例化，使每路配置/错误计数可以独立维护。

主控资源按完整产品规划：ESP32-S3 的 1 个 TWAI 用于 CAN2.0B 1，其余 4 个 CAN 控制器与 W5500 按上表分到两个 SPI host。两路 CAN-FD 目标数据段速率为 8 Mbps。SPI 时钟、FIFO 水位、中断优先级、USB 上传与 W5500 并发负载均需作为产品验收项验证；未验证前不承诺满载零丢帧。

**实施顺序不改变产品边界**：第一阶段实现 CAN-FD 1 的 MCP2518FD 驱动和 BSTP 数据路径；Classic CAN、第二路 CAN-FD 和 W5500 分阶段落地，但其通道模型、错误/状态接口和产品资源预算从现在开始保持一致。当前固件代码尚未包含 MCP2518FD 实际驱动。

**产品板要求**：每路 CAN 独立连接器与收发器；每路单独设计可配置的 120 Ω 终端、ESD/浪涌保护和地参考。当前用户选定非隔离，所有 CAN 端与 USB/设备地共地，必须做共模电压、地环流和故障能量评估。USB-C 5 V 供电需按 ESP32-S3、5 路收发器、W5500 的峰值电流和热耗散重新做电源预算；不能直接沿用开发板稳压器假设。

## CAN-FD 1 开发板联调连接记录

此图是现有开发板与 MCP2518FD Pro 模块、OLED 的联调接线子集，不是产品 PCB 供电、保护或连接器图。CAN-FD 1 的信号 GPIO 按上表固定为产品布线基线：SPI2 SCK/MOSI/MISO = GPIO 12/11/13、CS = GPIO 10、INT = GPIO 9；后续 CAN-FD 2 使用同一组 SPI 线及独立 GPIO 6/5。V1.4 原理图核对未发现冲突；只有并发性能验证不通过时才调整这组分配。

![ESP32-S3、MCP2518FD Pro 与 OLED 开发板联调接线图](./images/ESP32-S3-MCP2518FD-OLED-接线图.svg)

### 开发板到 MCP2518FD Pro 模块

| ESP32-S3 开发板针脚 | MCP2518FD Pro 针脚 | 用途 |
|---|---|---|
| GPIO 12 | SCK | SPI 时钟，当前联调接法 |
| GPIO 11 | SDI | SPI MOSI |
| GPIO 13 | SDO | SPI MISO |
| GPIO 10 | CS | SPI 片选，低电平有效 |
| GPIO 9 | INT | MCP 中断输出 |
| 3V3 | 3V3 | 模块逻辑 I/O 电源；P3 选择 3V3 |
| 5V | 5V | 模块 5V 输入；本板 5V 排针默认是输入，需短接板上 `IN-OUT` 焊桥，或用外部 5V 只给 MCP 模块 |
| GND | GND | 共地 |
| GND | STBY | **正常收发必须为低**；接 3V3 会进入待机，总线不能正常收发 |
| 3V3 | NS | **正常收发必须为高**（ATA6560 NSIL 高=正常）；接 GND 会进入静默/只收模式 |

SPI 信号为 3.3V 逻辑，不要把模块 P3 设为 5V 逻辑。开发板上的两个 `3V3` 针脚属于同一条 3.3V 电源轨；所有标有 `GND` 的针脚共地，但不可将 GPIO 当作 GND。

本板 5V 排针默认经二极管隔离，只作 **5V 输入**，不会把 USB 5V 输出到排针。要给 MCP 模块 5V，可断电短接板上 `IN-OUT` 焊桥（之后不要从 5V 排针灌入外部 5V，也不要同时接两个 USB 电源），或改用外部稳压 5V 只给 MCP 模块并共地。MCP 收发器没有 5V 时，SPI 仍能读写，但控制器会停留在 Configuration 模式，表现为 `REQOP` 超时。

## ESP32-S3 到 OLED

| ESP32-S3 针脚 | OLED 针脚 | 用途 |
|---|---|---|
| GPIO 8 | SCL | I2C 时钟 |
| GPIO 7 | SDA | I2C 数据 |
| 3V3 | VCC | 屏幕供电；模块规格未确认前不要接 5V |
| GND | GND | 共地 |

当前使用的是新款 OLED：针脚顺序为 `GND`、`VCC`、`SCL`、`SDA`；背面丝印给出 `0x78` / `0x7A` 两个地址选项，按常见 8 位写地址表示法对应 7 位地址 `0x3C` / `0x3D`。焊桥地址需扫描确认；控制器按新款资料优先评估 SSD1315，详见 [OLED 接线说明](./OLED接线说明.md)。

## MCP2518FD Pro 排针功能

以下名称按模块照片上的丝印记录；模块方向不同会改变它们在照片中的上下/左右位置，接线时认针脚文字，不要只按“左排/右排”判断。

| MCP 模块丝印 | 功能 | 基础接线建议 |
|---|---|---|
| STBY | 板载 CAN 收发器待机控制 | **接 GND** 为正常收发；接 3V3 会进待机。产品可用默认电阻保证上电为低，可选 MCU 控制 |
| NS | 板载收发器的 NSIL（Normal/Silent）控制；照片上芯片区域标有 `NSIL/VIO` | **接 3V3** 为正常收发（ATA6560 NSIL 高=正常）；接 GND 会进静默/只收。不是 CANH/CANL |
| CS | MCP2518FD SPI 片选，低有效 | 接 ESP GPIO 10 |
| SCK | SPI 时钟输入 | 接 ESP GPIO 12 |
| SDO | SPI 数据输出（MISO） | 接 ESP GPIO 13 |
| SDI | SPI 数据输入（MOSI） | 接 ESP GPIO 11 |
| 3V3 | 逻辑 I/O 电源 | 接 ESP 3V3；P3 选择 3V3 |
| GND（两处） | 地 | 与 ESP 共地 |
| CLKO | MCP 时钟输出 | 可选：接 ESP GPIO14（J1.20）作为时钟参考；开发板临时占用，产品规划中 GPIO14 仍预留 CAN2.0B2 INT |
| INT | MCP 主中断输出 | 推荐接 ESP GPIO 9；只有采用轮询驱动时才可不接，产品固件通常应优先使用中断 |
| INT0、INT1 | MCP 可配置辅助 GPIO/中断功能（以模块原理图和芯片配置为准） | 不用相关功能时可不接；产品 PCB 可留测试焊盘，固件勿配置成未定义的输出状态 |
| NC（两处） | 未连接/预留 | 保持不接，不要在产品 PCB 上擅自接电源或信号 |
| 5V | 模块 5V 供电输入 | 接 ESP 5V |

本模块按当前实物和 ATA6560 系列定义接线：**STBY 接 GND、NS 接 3V3**，即正常收发。若板上收发器为 ATA6561，NS 脚是 VIO，仍接 3V3；若模块跳线/焊桥已经把 STBY、NS 固定在正常档，保持跳线即可，不要重复飞线。不要把这几个脚直接接到 ESP GPIO 做动态控制，除非产品明确需要待机/静默模式。

`CLKO` 是 MCP 的时钟输出，不是正常 SPI 通信所需的时钟输入。当前固件的时钟同步通过 SPI 读取 TBC；CLKO 已可选接到 ESP GPIO14（J1.20），并由 PCNT 监测约 4 MHz 输出，短线、共地，建议源端串 100 Ω。注意 GPIO14 在完整产品规划中仍预留给 CAN2.0B2 INT，因此这是开发板临时接法；正式 PCB 应为 CLKO 单独预留测试点/GPIO，或先确认第二路经典 CAN 的 INT 改脚。`STBY` 和 `NS`/`NSIL` 仍须有确定的默认状态。

## CAN 总线端（DB9）

![USBCANFD 与 MCP2518FD Pro 的 DB9 接线图](./images/CAN-DB9-接线图.svg)

| 连接器 | DB9 针 | 信号 | 说明 |
|---|---:|---|---|
| USBCANFD 本机 CAN0 | 7 | CAN_H | 实际接入 MCP 的 `CH` |
| USBCANFD 本机 CAN0 | 2 | CAN_L | 实际接入 MCP 的 `CL` |
| USBCANFD 本机 CAN0 | 3 / 6 / 外壳 | GND | 与 ESP32/MCP 共地 |
| MCP2518FD Pro | 8 | CH / CAN_H | 接 USBCANFD pin7 |
| MCP2518FD Pro | 4 | CL / CAN_L | 接 USBCANFD pin2 |
| MCP2518FD Pro | 3 / 外壳 | GND | 接 USBCANFD GND |

- **这是交叉接线，不是直通**：USBCANFD 本机 CAN0 为标准 **7=CAN_H、2=CAN_L**，MCP2518FD Pro 模块实测为 **8=CAN_H(CH)、4=CAN_L(CL)**；接法为 **7↔8、2↔4**，不能按 7↔7、2↔2 盲接。（2026-12-08 实测纠正，早期文档把两端针脚对调了。）
- **两端各 120 Ω**：断电测 CANH–CANL 应约 **60 Ω**；测到 120 Ω 说明少一个终端，40 Ω 说明多一个。模块/适配器没有内置终端时，外接 120 Ω。参考设计也可能用 **2×60.4 Ω + 4.7 nF 分裂终端**，差分等效仍约 120 Ω，以实测为准。
- **共地**：DB9 pin 3/6 或金属外壳与 ESP32、MCP 模块 GND 连通；双绞线、短线优先。有的模块只把 DB9 金属外壳接地，不接 pin 3，必须用通断档确认。
- **针脚以通断实测为准**：ESP32 侧 GPIO9–13 已由本板实测引脚图确认；DB9 侧仍需确认。照片上可见 `CH`、`CL` 测试点，分别标示 CANH、CANL。断电后用万用表从 CH/CL 测到 DB9 针脚，确认映射；不要把常见 DB9 标准针脚号直接当成本模块已验证的映射。

## 实物参考照片

这些照片保留原始内容，用于核对板上丝印和模块版本；实际接线仍以手上板子的标记为准。

### MCP2518FD Pro

![MCP2518FD Pro 实物照片](./images/hardware-reference/MCP2518FD-Pro-module-photo.jpg)

### OLED 模块背面

![OLED 模块背面丝印](./images/hardware-reference/OLED-JMD0.96D-I-back.png)

## 接线与上电顺序

1. 拔掉 ESP32-S3 USB 电源。
2. 先接 MCP 的 SPI、INT、3V3、5V、GND，再接 OLED 的 SCL、SDA、VCC、GND。
3. 确认 MCP 模块 P3 选 3V3，OLED VCC 接 ESP 3V3，所有 GND 共地，且没有短接。
4. 再接 USB 上电；先做 I2C 扫描与 MCP SPI 识别测试，不要在未确认 CAN 收发器模式和总线接线前接入车辆/带电 CAN 网络。
