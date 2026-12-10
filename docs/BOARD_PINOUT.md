# 本板实测引脚图（ESP32-S3-N16R8 DevKitC 兼容板）

![本板引脚图](images/ESP32-S3-DevKitC-clone-pinout.svg)

- 板型：第三方 DevKitC-1 兼容板，双 Type-C，CH343P（VID `1a86:55d3`）
- 模块：ESP32-S3-N16R8，16 MB Flash + 8 MB Octal PSRAM，40 MHz 晶振
- 方向：USB 朝上；**J2 在左（TX/RX 侧），J1 在右（3V3/5V 侧）**
- 实测：2026-12-01 用 `demo/gpio_scan_firmware` 把所有安全 GPIO 上拉，
  用杜邦线短接 GND；**GPIO1、2、4–18、21、38、47 全部与丝印一致**
- 其余电源/禁用脚按背面丝印记录，未做电气测量

## J1（右侧，3V3/5V 侧）

| 脚 | 丝印 | GPIO | 实测 | 本工程用途 | 备注 |
|---:|---|---|---|---|---|
| 1 | 3V3 | — | 丝印 | 3.3 V | — |
| 2 | 3V3 | — | 丝印 | 3.3 V | — |
| 3 | EN/RST | — | 丝印 | 复位 | — |
| 4 | GPIO4 | GPIO4 | 实测 | CAN2.0B3 CS（P5） | — |
| 5 | GPIO5 | GPIO5 | 实测 | CAN-FD2 INT（P5） | — |
| 6 | GPIO6 | GPIO6 | 实测 | CAN-FD2 CS（P5） | — |
| 7 | GPIO7 | GPIO7 | 实测 | OLED SDA | — |
| 8 | GPIO15 | GPIO15 | 实测 | CAN2.0B2 CS（P3） | — |
| 9 | GPIO16 | GPIO16 | 实测 | SPI3 MISO | — |
| 10 | GPIO17 | GPIO17 | 实测 | SPI3 MOSI | — |
| 11 | GPIO18 | GPIO18 | 实测 | SPI3 SCK | — |
| 12 | GPIO8 | GPIO8 | 实测 | OLED SCL | — |
| 13 | GPIO3 | GPIO3 | 丝印 | 绑带/JTAG | — |
| 14 | GPIO46 | GPIO46 | 丝印 | 绑带 | — |
| 15 | GPIO9 | GPIO9 | 实测 | CAN-FD1 INT | — |
| 16 | GPIO10 | GPIO10 | 实测 | CAN-FD1 CS | — |
| 17 | GPIO11 | GPIO11 | 实测 | CAN-FD1 MOSI | — |
| 18 | GPIO12 | GPIO12 | 实测 | CAN-FD1 SCK | — |
| 19 | GPIO13 | GPIO13 | 实测 | CAN-FD1 MISO | — |
| 20 | GPIO14 | GPIO14 | 实测 | CAN2.0B2 INT（P3）；可临时接 MCP CLKO | 正式产品二选一 |
| 21 | 5V | — | 丝印 | 5 V | — |
| 22 | GND | — | 丝印 | 公共地 | — |

## J2（左侧，TX/RX 侧）

| 脚 | 丝印 | GPIO | 实测 | 本工程用途 | 备注 |
|---:|---|---|---|---|---|
| 1 | GND | — | 丝印 | 公共地 | — |
| 2 | TX | GPIO43 | 丝印 | UART0 TX / CH343P | — |
| 3 | RX | GPIO44 | 丝印 | UART0 RX / CH343P | — |
| 4 | GPIO1 | GPIO1 | 实测 | TWAI TX | — |
| 5 | GPIO2 | GPIO2 | 实测 | TWAI RX | — |
| 6 | GPIO42 | GPIO42 | 丝印 | JTAG MTMS | — |
| 7 | GPIO41 | GPIO41 | 丝印 | JTAG MTDI | — |
| 8 | GPIO40 | GPIO40 | 丝印 | JTAG MTDO | — |
| 9 | GPIO39 | GPIO39 | 丝印 | JTAG MTCK | — |
| 10 | GPIO38 | GPIO38 | 实测 | W5500 INT | — |
| 11 | GPIO37 | GPIO37 | 丝印 | Octal PSRAM，禁用 | — |
| 12 | GPIO36 | GPIO36 | 丝印 | Octal PSRAM，禁用 | — |
| 13 | GPIO35 | GPIO35 | 丝印 | Octal PSRAM，禁用 | — |
| 14 | GPIO0 | GPIO0 | 丝印 | BOOT 按键 | — |
| 15 | GPIO45 | GPIO45 | 丝印 | 绑带 | — |
| 16 | GPIO48 | GPIO48 | 丝印 | 板载 RGB | — |
| 17 | GPIO47 | GPIO47 | 实测 | W5500 CS | — |
| 18 | GPIO21 | GPIO21 | 实测 | CAN2.0B3 INT（P5） | — |
| 19 | GPIO20 | GPIO20 | 丝印 | 原生 USB D+ | — |
| 20 | GPIO19 | GPIO19 | 丝印 | 原生 USB D− | — |
| 21 | GND | — | 丝印 | 公共地 | — |
| 22 | GND | — | 丝印 | 公共地 | — |

## P0：MCP2518FD 接线速查

| MCP2518FD | ESP32-S3 | 本板排针 |
|---|---|---|
| INT | GPIO9 | J1.15 |
| CS | GPIO10 | J1.16 |
| SDI（MOSI） | GPIO11 | J1.17 |
| SCK | GPIO12 | J1.18 |
| SDO（MISO） | GPIO13 | J1.19 |
| 3V3 | 3V3 | J1.1 / J1.2 |
| 5V | 5V | J1.21 |
| GND | GND | J1.22 |
| STBY | GND | J1.22 |
| NS | 3V3 | J1.1 / J1.2 |

STBY 接 GND、NS 接 3V3 为正常收发；接反会进待机/静默。CLKO→GPIO14 只用于可选时钟参考；GPIO14 在完整产品规划中仍保留为 CAN2.0B2 INT，开发板飞线时需明确这是临时占用。
CAN 总线端（DB9）见 [`CAN-DB9-接线图.svg`](images/CAN-DB9-接线图.svg)。
本机 USBCANFD CAN0：7=CAN_H、2=CAN_L；MCP 侧 8=CH、4=CL，以通断为准。

### 5V 输出（IN-OUT 焊桥）

本板 5V 排针默认经二极管隔离，是 **5V 输入**，不向 MCP 模块输出 5V。
需要给 MCP 模块供电时二选一：

- **短接板上 `IN-OUT` 焊桥**（断电操作）：5V 排针变为 USB 5V 输出，
  MCP 模块可接到该脚。短接后不要再从 5V 排针灌入外部 5V，也不要同时
  接两个 USB 电源。
- **外部稳压 5V 只给 MCP 模块**：ESP32 继续 USB 供电，外部 5V 与
  ESP32/MCP 共地。此方案不需要改板。

## OLED 接线

| OLED | ESP32-S3 | 本板排针 |
|---|---|---|
| SCL | GPIO8 | J1.12 |
| SDA | GPIO7 | J1.7 |
| VCC | 3V3 | J1.1 / J1.2 |
| GND | GND | J1.22 |

## 未来端点（不改 P0 引脚）

| 功能 | 信号 | GPIO | 本板排针 |
|---|---|---|---|
| CAN-FD 2 | INT / CS | GPIO5 / GPIO6 | J1.5 / J1.6 |
| SPI3 | SCK / MOSI / MISO | GPIO18 / 17 / 16 | J1.11 / J1.10 / J1.9 |
| CAN2.0B 1（TWAI） | TX / RX | GPIO1 / GPIO2 | J2.4 / J2.5 |
| CAN2.0B 2 | CS / INT | GPIO15 / GPIO14 | J1.8 / J1.20；GPIO14 也可临时接 MCP CLKO |
| CAN2.0B 3 | CS / INT | GPIO4 / GPIO21 | J1.4 / J2.18 |
| W5500 | CS / INT | GPIO47 / GPIO38 | J2.17 / J2.10 |

## 禁用/保留

- GPIO35–37：N16R8 Octal PSRAM 占用（芯片级 GPIO33–37，模块仅引出 35–37）
- GPIO19/20：原生 USB
- GPIO43/44：UART0 / CH343P
- GPIO39–42：JTAG
- GPIO0/3/45/46：启动绑带
- GPIO48：板载 RGB

> 排针编号会随插拔/USB 口变化（`ttyACM1` 可能变成 `ttyACM2`）。
> 烧录用 `tools/flash_firmware.sh` 按 VID 自动选口，或使用
> `/dev/serial/by-id/usb-1a86_USB_Single_Serial_*-if00`。

## 洞洞板布局参考

双 MCP2518FD CAN-FD、OLED 和 YIXIN W5500 模块的最终洞洞板布局与接线，
见 [W5500_MCP2518FD_PERFORATED_LAYOUT_CN.md](W5500_MCP2518FD_PERFORATED_LAYOUT_CN.md)
及配套 SVG：

- [洞洞板布局图](images/W5500-MCP2518FD-dongdongban-layout.svg)
- [双 CANFD + W5500 接线图](images/W5500-MCP2518FD-dongdongban-wiring.svg)
