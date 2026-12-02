# BusSpy product firmware

Product firmware for the ESP32-S3-N16R8 CAN-FD bus tool. This tree is
separate from the bring-up demos in [`demo/`](../demo/):

| Tree | Purpose |
|---|---|
| `demo/fireware` | OLED / Wi-Fi portal / BLE demo |
| `demo/gpio_scan_firmware` | Header pin probe |
| `firmware` (this tree) | BusSpy product firmware |

## Current state

Bring-up test firmware:

- initializes NVS (vendor-compatible NVS offset, never erase the full flash)
- initializes the 128x64 I2C OLED and **overwrites the whole panel** before
  drawing, so no frame from a previous firmware survives a reset
- initializes SPI2 + MCP2518FD, reads `DEVID`/`OSC`, runs an internal
  loopback frame test, then moves to Normal mode at 500 kbit/s
- sends `0x123` every 500 ms and prints every received frame
- 1 kHz FreeRTOS tick and Octal PSRAM enabled for the coming CAN-FD engine

The minimal MCP2518FD driver is in `main/mcp2518fd.c`. BSTP/USB transport,
web portal, cyclic engine, CAN-FD data phase, and E2E layers are not
implemented yet. P0 scope is tracked in
[`docs/P0_TEST_PLAN.md`](../docs/P0_TEST_PLAN.md).

## MCP2518FD bus test (current firmware)

The current image is a bring-up test, not the product application:

1. initializes SPI2 and the MCP2518FD at **500 kbit/s classic CAN**;
2. reads `DEVID` and `OSC` and prints them;
3. runs an **internal loopback** classic frame test;
4. runs a **CAN-FD internal loopback** (64 bytes, BRS, 2 Mbit/s data phase);
5. switches to **Normal** mode, sends classic `0x123` every 500 ms and FD
   `0x124` (64 bytes, no BRS) every 1000 ms, and prints every received frame.

Expected boot log:

```text
MCP2518FD configured for 500 kbit/s classic CAN
DEVID=...
Loopback PASS: id=0x123 dlc=8 data=00 11 22 33 44 55 66 77
FD loopback PASS: id=0x124 dlc=64 fd=1 brs=1
Normal mode at 500 kbit/s; classic 0x123 every 500 ms, FD 0x124 64B every 1000 ms
```

If loopback fails, stop and check SPI wiring, 3.3 V, 40 MHz clock selection,
and `STBY` (should be 0 V) / `NS` (should be 3.3 V). The MCP transceiver also
needs its own 5 V: on this board the 5 V header is input-only until the
`IN-OUT` solder bridge is closed, or power the module from a separate 5 V
supply with a common ground. Without transceiver power, SPI reads work but
the MCP2518FD stays in Configuration mode. Do not debug the bus until
loopback passes.

On the Linux workstation, flash and monitor:

```bash
tools/flash_firmware.sh
```

With the USBCANFD connected, listen for the ESP32 frames:

```bash
python tools/zqwl_peer.py --mode listen --start --print
```

Send frames from the USBCANFD to the ESP32:

```bash
python tools/zqwl_peer.py --mode send --start --id 0x321 --count 100
```

The ESP32 log should show `RX id=0x321` for each frame. If TX reports errors,
check that both ends use 500 kbit/s, the bus measures about 60 Ω, and GND is
connected.

### Verified 2026-12-02

- Internal loopback: PASS (`0x123`, 8 bytes).
- ESP32 `0x123` -> USBCANFD CAN0: continuous.
- USBCANFD CAN0 `0x321` -> ESP32: 100/100 received, 0 TX errors.
- This bench's USBCANFD CAN0 DB9 is **4=CAN_H, 8=CAN_L**, not 7/2; the
  MCP2518FD Pro side used 7=CH, 2=CL. Verify the adapter pinout before wiring.

## Layout

```text
firmware/
  CMakeLists.txt
  partitions.csv       16 MB layout; NVS at 0x9000/0x5000 is preserved
  sdkconfig.defaults
  main/
    board.h            single source of truth for pin assignments
    oled.c / oled.h    SSD1306/SSD1315 driver, full-screen flush
    mcp2518fd.c/.h     minimal SPI driver + 500 kbit/s loopback/bus test
    main.c             boot sequence and test loop
```

## Build and flash (Linux workstation)

Sync the worktree first (the workstation has no shared folder):

```bash
python tools/sync_linux.py
```

On the workstation, `tools/build_firmware.sh` and `tools/flash_firmware.sh`
now default to this directory. To build a demo instead, override it:

```bash
BUSSPY_FIRMWARE_DIR="$PWD/demo/fireware" tools/build_firmware.sh
```

Full workstation setup is in
[`docs/ESP_IDF_SETUP.md`](../docs/ESP_IDF_SETUP.md) and
[`docs/LINUX_WORKSTATION.md`](../docs/LINUX_WORKSTATION.md).

## Pin map (P0 prototype)

From the measured header audit in [`docs/BOARD_PINOUT.md`](../docs/BOARD_PINOUT.md):

| Function | GPIO | Header |
|---|---:|---:|
| OLED SDA | 7 | J1.7 |
| OLED SCL | 8 | J1.12 |
| CAN-FD 1 INT | 9 | J1.15 |
| CAN-FD 1 CS | 10 | J1.16 |
| CAN-FD 1 MOSI | 11 | J1.17 |
| CAN-FD 1 SCK | 12 | J1.18 |
| CAN-FD 1 MISO | 13 | J1.19 |

Do not use GPIO19/20 (native USB), GPIO35–37 (Octal PSRAM), GPIO39–42 (JTAG),
GPIO43/44 (console UART), or the boot straps GPIO0/3/45/46.
