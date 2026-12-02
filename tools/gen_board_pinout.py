#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the measured pinout for the third-party ESP32-S3-N16R8 board.

The board is a DevKitC-1-compatible USB-C clone (CH343P). The header order was
read from the back silkscreen and verified with demo/gpio_scan_firmware by
shorting GPIO pins to GND (2026-12-01).

Outputs:
  docs/images/ESP32-S3-DevKitC-clone-pinout.svg
  docs/BOARD_PINOUT.md

Run from the repo root:
  python tools/gen_board_pinout.py
"""

from __future__ import annotations

import html
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SVG_PATH = ROOT / "docs/images/ESP32-S3-DevKitC-clone-pinout.svg"
MD_PATH = ROOT / "docs/BOARD_PINOUT.md"

# GPIOs actually touched to GND during the 2026-12-01 probe.
VERIFIED = {1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 21, 38, 47}


@dataclass(frozen=True)
class Pin:
    header: str
    number: int
    signal: str
    gpio: str
    category: str
    use: str
    note: str = ""

    @property
    def verified(self) -> bool:
        return self.gpio in {f"GPIO{g}" for g in VERIFIED}

    @property
    def short(self) -> str:
        if self.signal in ("3V3", "5V", "GND", "EN/RST"):
            return self.signal
        if self.gpio:
            return f"{self.gpio}  {self.use}" if self.use else self.gpio
        return self.signal

    @property
    def status(self) -> str:
        if self.gpio in ("", None):
            return "丝印"
        return "实测" if self.verified else "丝印"


J1 = [
    Pin("J1", 1, "3V3", "", "power", "3.3 V"),
    Pin("J1", 2, "3V3", "", "power", "3.3 V"),
    Pin("J1", 3, "EN/RST", "", "strap", "复位"),
    Pin("J1", 4, "GPIO4", "GPIO4", "classic", "CAN2.0B3 CS（P5）"),
    Pin("J1", 5, "GPIO5", "GPIO5", "classic", "CAN-FD2 INT（P5）"),
    Pin("J1", 6, "GPIO6", "GPIO6", "classic", "CAN-FD2 CS（P5）"),
    Pin("J1", 7, "GPIO7", "GPIO7", "i2c", "OLED SDA"),
    Pin("J1", 8, "GPIO15", "GPIO15", "classic", "CAN2.0B2 CS（P3）"),
    Pin("J1", 9, "GPIO16", "GPIO16", "spi3", "SPI3 MISO"),
    Pin("J1", 10, "GPIO17", "GPIO17", "spi3", "SPI3 MOSI"),
    Pin("J1", 11, "GPIO18", "GPIO18", "spi3", "SPI3 SCK"),
    Pin("J1", 12, "GPIO8", "GPIO8", "i2c", "OLED SCL"),
    Pin("J1", 13, "GPIO3", "GPIO3", "strap", "绑带/JTAG"),
    Pin("J1", 14, "GPIO46", "GPIO46", "strap", "绑带"),
    Pin("J1", 15, "GPIO9", "GPIO9", "canfd1", "CAN-FD1 INT"),
    Pin("J1", 16, "GPIO10", "GPIO10", "canfd1", "CAN-FD1 CS"),
    Pin("J1", 17, "GPIO11", "GPIO11", "canfd1", "CAN-FD1 MOSI"),
    Pin("J1", 18, "GPIO12", "GPIO12", "canfd1", "CAN-FD1 SCK"),
    Pin("J1", 19, "GPIO13", "GPIO13", "canfd1", "CAN-FD1 MISO"),
    Pin("J1", 20, "GPIO14", "GPIO14", "classic", "CAN2.0B2 INT（P3）"),
    Pin("J1", 21, "5V", "", "power", "5 V"),
    Pin("J1", 22, "GND", "", "gnd", "公共地"),
]

J2 = [
    Pin("J2", 1, "GND", "", "gnd", "公共地"),
    Pin("J2", 2, "TX", "GPIO43", "uart", "UART0 TX / CH343P"),
    Pin("J2", 3, "RX", "GPIO44", "uart", "UART0 RX / CH343P"),
    Pin("J2", 4, "GPIO1", "GPIO1", "twai", "TWAI TX"),
    Pin("J2", 5, "GPIO2", "GPIO2", "twai", "TWAI RX"),
    Pin("J2", 6, "GPIO42", "GPIO42", "reserved", "JTAG MTMS"),
    Pin("J2", 7, "GPIO41", "GPIO41", "reserved", "JTAG MTDI"),
    Pin("J2", 8, "GPIO40", "GPIO40", "reserved", "JTAG MTDO"),
    Pin("J2", 9, "GPIO39", "GPIO39", "reserved", "JTAG MTCK"),
    Pin("J2", 10, "GPIO38", "GPIO38", "w5500", "W5500 INT"),
    Pin("J2", 11, "GPIO37", "GPIO37", "reserved", "Octal PSRAM，禁用"),
    Pin("J2", 12, "GPIO36", "GPIO36", "reserved", "Octal PSRAM，禁用"),
    Pin("J2", 13, "GPIO35", "GPIO35", "reserved", "Octal PSRAM，禁用"),
    Pin("J2", 14, "GPIO0", "GPIO0", "strap", "BOOT 按键"),
    Pin("J2", 15, "GPIO45", "GPIO45", "strap", "绑带"),
    Pin("J2", 16, "GPIO48", "GPIO48", "reserved", "板载 RGB"),
    Pin("J2", 17, "GPIO47", "GPIO47", "w5500", "W5500 CS"),
    Pin("J2", 18, "GPIO21", "GPIO21", "classic", "CAN2.0B3 INT（P5）"),
    Pin("J2", 19, "GPIO20", "GPIO20", "usb", "原生 USB D+"),
    Pin("J2", 20, "GPIO19", "GPIO19", "usb", "原生 USB D−"),
    Pin("J2", 21, "GND", "", "gnd", "公共地"),
    Pin("J2", 22, "GND", "", "gnd", "公共地"),
]

LEGEND = [
    ("power", "电源 3V3 / 5V"),
    ("gnd", "GND"),
    ("canfd1", "CAN-FD 1（P0）"),
    ("i2c", "OLED / I2C"),
    ("spi3", "SPI3（P3/P5）"),
    ("twai", "TWAI（P3）"),
    ("classic", "经典 CAN（P3/P5）"),
    ("w5500", "W5500（P4）"),
    ("uart", "UART0 / CH343P"),
    ("usb", "原生 USB"),
    ("reserved", "PSRAM/JTAG/RGB，禁用"),
    ("strap", "绑带/复位"),
]

COLORS = {
    "power": "#b03a2e",
    "gnd": "#2c3e50",
    "canfd1": "#1f618d",
    "i2c": "#1e8449",
    "spi3": "#6c3483",
    "twai": "#b9770e",
    "classic": "#7e5109",
    "w5500": "#117a65",
    "uart": "#7d6608",
    "usb": "#7d6608",
    "reserved": "#616a6b",
    "strap": "#566573",
}


def esc(text: str) -> str:
    return html.escape(str(text), quote=True)


def svg_text(x: float, y: float, text: str, size: int = 16, color: str = "#000",
             anchor: str = "start", weight: str = "normal") -> str:
    return (f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{color}" '
            f'text-anchor="{anchor}" font-weight="{weight}">{esc(text)}</text>')


def make_svg() -> str:
    width, height = 1800, 2140
    board_x, board_w = 560, 680
    top = 150
    row0 = 240
    step = 70
    header_left_x = board_x - 30
    header_right_x = board_x + board_w
    label_left_x1, label_left_x2 = board_x + 30, board_x + 330
    label_right_x1, label_right_x2 = board_x + 350, board_x + board_w - 30

    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" font-family="DejaVu Sans, Arial, sans-serif">',
        '<rect width="100%" height="100%" fill="#f7f9fb"/>',
        svg_text(width / 2, 48, "ESP32-S3 N16R8 DevKitC 兼容板 · 实测引脚图",
                 30, "#17202a", "middle", "bold"),
        svg_text(width / 2, 82, "GPIO1,2,4–18,21,38,47 已用 GND 短接实测；其余按背面丝印。2026-12-01",
                 16, "#5d6d7e", "middle"),
        svg_text(width / 2, 110, "USB 朝上；J2 在左（TX/RX），J1 在右（3V3/5V）",
                 16, "#5d6d7e", "middle"),
        # board outline
        f'<rect x="{board_x}" y="{top}" width="{board_w}" height="1820" rx="28" '
        f'fill="#11181d" stroke="#34495e" stroke-width="3"/>',
        # USB-C ports
        f'<rect x="{board_x+90}" y="{top-38}" width="170" height="38" rx="16" '
        f'fill="#95a5a6" stroke="#2c3e50" stroke-width="2"/>',
        f'<rect x="{board_x+420}" y="{top-38}" width="170" height="38" rx="16" '
        f'fill="#95a5a6" stroke="#2c3e50" stroke-width="2"/>',
        svg_text(board_x + 175, top - 14, "COM / CH343P", 14, "#1b2631", "middle", "bold"),
        svg_text(board_x + 505, top - 14, "USB / 原生", 14, "#1b2631", "middle", "bold"),
        svg_text(board_x + 60, top + 42, "J2（左，TX/RX）", 18, "#f7dc6f", "start", "bold"),
        svg_text(board_x + board_w - 60, top + 42, "J1（右，3V3/5V）", 18, "#f7dc6f", "end", "bold"),
    ]

    for pins, x_header, x1, x2, anchor, dot_x in (
        (J2, header_left_x, label_left_x1, label_left_x2, "end", label_left_x1 + 10),
        (J1, header_right_x, label_right_x1, label_right_x2, "start", label_right_x2 - 10),
    ):
        for pin in pins:
            y = row0 + (pin.number - 1) * step
            fill = COLORS[pin.category]
            # header pin pad
            parts.append(
                f'<rect x="{x_header-10}" y="{y-14}" width="20" height="28" rx="3" '
                f'fill="#f4d03f" stroke="#9a7d0a" stroke-width="1.5"/>'
            )
            parts.append(
                f'<rect x="{x1}" y="{y-22}" width="{x2-x1}" height="44" rx="7" '
                f'fill="{fill}" opacity="0.96"/>'
            )
            label = pin.short
            parts.append(svg_text(x2 - 10 if anchor == "end" else x1 + 10, y + 6,
                                  label, 16, "#ffffff", anchor, "bold"))
            if pin.verified:
                parts.append(f'<circle cx="{dot_x}" cy="{y-13}" r="5" fill="#2ecc71"/>')
            # pin number outside the board
            number_x = x_header - 24 if x_header < board_x else x_header + 24
            number_anchor = "end" if x_header < board_x else "start"
            parts.append(svg_text(number_x, y + 6, str(pin.number), 16, "#f4d03f",
                                  number_anchor, "bold"))

    # module at the bottom
    parts.append(
        f'<rect x="{board_x+110}" y="{top+1655}" width="460" height="120" rx="8" '
        f'fill="#bdc3c7" stroke="#7f8c8d" stroke-width="2"/>'
    )
    parts.append(svg_text(board_x + board_w / 2, top + 1705,
                          "ESP32-S3-N16R8", 22, "#1b2631", "middle", "bold"))
    parts.append(svg_text(board_x + board_w / 2, top + 1735,
                          "16 MB Flash + 8 MB Octal PSRAM", 15, "#2c3e50", "middle"))

    # legend
    lx, ly = 60, 230
    parts.append(svg_text(lx, ly - 22, "图例", 20, "#17202a", "start", "bold"))
    for i, (cat, label) in enumerate(LEGEND):
        y = ly + i * 38
        parts.append(f'<rect x="{lx}" y="{y-18}" width="30" height="22" rx="3" fill="{COLORS[cat]}"/>')
        parts.append(svg_text(lx + 42, y, label, 15, "#17202a"))

    # notes
    nx = 1290
    notes = [
        ("P0 接线（MCP2518FD）", "#17202a", 20, "bold"),
        ("INT   = GPIO9  = J1.15", "#1f618d", 16, "normal"),
        ("CS    = GPIO10 = J1.16", "#1f618d", 16, "normal"),
        ("MOSI  = GPIO11 = J1.17", "#1f618d", 16, "normal"),
        ("SCK   = GPIO12 = J1.18", "#1f618d", 16, "normal"),
        ("MISO  = GPIO13 = J1.19", "#1f618d", 16, "normal"),
        ("3V3   = J1.1 / J1.2", "#b03a2e", 16, "normal"),
        ("5V    = J1.21", "#b03a2e", 16, "normal"),
        ("GND   = J1.22", "#2c3e50", 16, "normal"),
        ("", "#000", 12, "normal"),
        ("OLED（3.3 V）", "#17202a", 18, "bold"),
        ("SCL = GPIO8  = J1.12", "#1e8449", 16, "normal"),
        ("SDA = GPIO7  = J1.7", "#1e8449", 16, "normal"),
        ("VCC = 3V3（J1.1/2）", "#1e8449", 16, "normal"),
        ("GND = J1.22", "#1e8449", 16, "normal"),
        ("", "#000", 12, "normal"),
        ("禁用/保留", "#17202a", 18, "bold"),
        ("GPIO35–37  Octal PSRAM", "#616a6b", 15, "normal"),
        ("GPIO19/20  原生 USB", "#7d6608", 15, "normal"),
        ("GPIO43/44  UART0", "#7d6608", 15, "normal"),
        ("GPIO39–42  JTAG", "#616a6b", 15, "normal"),
        ("GPIO0/3/45/46 绑带", "#566573", 15, "normal"),
        ("GPIO48      板载 RGB", "#616a6b", 15, "normal"),
    ]
    for i, (text, color, size, weight) in enumerate(notes):
        parts.append(svg_text(nx, 250 + i * 30, text, size, color, "start", weight))

    parts.append(svg_text(width / 2, height - 24,
                          "绿色圆点 = 已用杜邦线短接 GND 实测；无圆点 = 按背面丝印。",
                          15, "#5d6d7e", "middle"))
    parts.append("</svg>")
    return "\n".join(parts)


def md_table(pins: list[Pin]) -> str:
    lines = [
        "| 脚 | 丝印 | GPIO | 实测 | 本工程用途 | 备注 |",
        "|---:|---|---|---|---|---|",
    ]
    for pin in pins:
        gpio = pin.gpio or "—"
        lines.append(
            f"| {pin.number} | {pin.signal} | {gpio} | {pin.status} | {pin.use or '—'} | {pin.note or '—'} |"
        )
    return "\n".join(lines)


def make_markdown() -> str:
    return f"""# 本板实测引脚图（ESP32-S3-N16R8 DevKitC 兼容板）

![本板引脚图](images/ESP32-S3-DevKitC-clone-pinout.svg)

- 板型：第三方 DevKitC-1 兼容板，双 Type-C，CH343P（VID `1a86:55d3`）
- 模块：ESP32-S3-N16R8，16 MB Flash + 8 MB Octal PSRAM，40 MHz 晶振
- 方向：USB 朝上；**J2 在左（TX/RX 侧），J1 在右（3V3/5V 侧）**
- 实测：2026-12-01 用 `demo/gpio_scan_firmware` 把所有安全 GPIO 上拉，
  用杜邦线短接 GND；**GPIO1、2、4–18、21、38、47 全部与丝印一致**
- 其余电源/禁用脚按背面丝印记录，未做电气测量

## J1（右侧，3V3/5V 侧）

{md_table(J1)}

## J2（左侧，TX/RX 侧）

{md_table(J2)}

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

STBY 接 GND、NS 接 3V3 为正常收发；接反会进待机/静默。
CAN 总线端（DB9）见 [`CAN-DB9-接线图.svg`](images/CAN-DB9-接线图.svg)。
本机 USBCANFD CAN0：4=CAN_H、8=CAN_L；MCP 侧 7=CH、2=CL，以通断为准。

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
| CAN2.0B 2 | CS / INT | GPIO15 / GPIO14 | J1.8 / J1.20 |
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
"""


def main() -> int:
    SVG_PATH.parent.mkdir(parents=True, exist_ok=True)
    SVG_PATH.write_text(make_svg(), encoding="utf-8", newline="\n")
    MD_PATH.write_text(make_markdown(), encoding="utf-8", newline="\n")
    print(f"wrote {SVG_PATH.relative_to(ROOT)}")
    print(f"wrote {MD_PATH.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
