# BusSpy product firmware

Product firmware for the ESP32-S3-N16R8 CAN-FD bus tool. This tree is
separate from the bring-up demos in [`demo/`](../demo/):

| Tree | Purpose |
|---|---|
| `demo/fireware` | OLED / Wi-Fi portal / BLE demo |
| `demo/gpio_scan_firmware` | Header pin probe |
| `firmware` (this tree) | BusSpy product firmware |

## Current state

Product firmware (P0/P1 bring-up, no automatic test traffic):

- initializes NVS; OLED is optional, and its boot/self-test/status text is
  mirrored to the serial log when the panel is absent;
- runs an open `BusSpy-S3-<MAC suffix>` setup AP and web page at
  `http://192.168.4.1/` for
  router credentials, RGB brightness (1-255), and activity interval
  (100-10000 ms); settings persist in NVS;
- uses the GPIO48 WS2812 as a status indicator: green for a ready MCP2518FD,
  red for MCP/controller or CAN bus faults, magenta when probe frames get no
  ACK (single node or peer not started), blue for RX, and amber for TX;
  concurrent RX/TX activity alternates blue and amber; startup cycles through
  red/green/blue/amber once, and indicator enable/brightness/interval persist
  in NVS;
- initializes SPI2 + MCP2518FD: 500 kbit/s arbitration, 2 Mbit/s data,
  80% data sample point;
- **TDC Off by default**; host can set Off/Auto/Manual or run a TDCO sweep;
- runs **BSTP over UART0** at 115200 8N1 **and native USB CDC**
  (TinyUSB, `303a:4001`, `BusSpy CAN-FD`):
  HELLO, TX_FRAME, RX_FRAME (including F_TX echo), STAT, CFG_SET,
  CFG_CALIBRATE, CFG_ACK,
  CTRL/CTRL_ACK;
- receives CAN frames in a FreeRTOS task, with per-object hardware RX
  timestamps extended to 64-bit microseconds;
- supports controller offline/online and a full reset from the host;
- retries MCP init/Normal mode when the 5 V rail is late; if it is still
  missing 2 minutes after boot and the setup AP has had no client for 30 s,
  dims the OLED if present and deep-sleeps; reset or BOOT wakes it;
- monitors SPI health at runtime and reinitializes the controller if it
  disappears, reporting `DEVICE MISSING` in STAT while unavailable;
- sends a zero-length standard probe frame `0x7F0` every 2 s. Three
  consecutive unacknowledged probes raise `NO ACK` (STAT err_state 5) - the
  bus has no active peer to acknowledge (or the ATA6560 5 V rail is missing
  while SPI is still alive);
- does **not** send periodic test frames; all traffic comes from the host.

Join the open `BusSpy-S3-<last 6 station-MAC hex digits>` setup AP (no AP
password) and open
`http://192.168.4.1/` to configure router Wi-Fi, RGB enable, brightness, and
activity interval.
If the MCP/5V is not detected, the setup AP remains discoverable for two
minutes. While a client is connected, the device stays awake; after the last
client disconnects, it waits 30 seconds before deep sleep. The RGB indicator is
switched off before deep sleep (WS2812 latches its last color otherwise).
Press RESET or BOOT to wake it again.

The host can use either the CH343P UART (`/dev/ttyACM1`, 115200) or the
native USB CDC port (`303a:4001`, `/dev/ttyACM*`). Native USB is preferred
for data; CH343P is still required for flashing because the application CDC
cannot enter the ROM download mode.

See [`docs/TEST_REPORT.md`](../docs/TEST_REPORT.md) for the executed P0
cases and results.

## Host workflow

```bash
# Linux workstation
tools/flash_firmware.sh /dev/ttyACM1

# host GUI
python -m BusSpyTool.app
# 设备 -> CAN-FD / TDC 配置…
```

CLI examples:

```bash
python -m BusSpyTool.cli monitor --usb /dev/ttyACM1
python -m BusSpyTool.cli send --usb /dev/ttyACM1 --id 123 --data "00 11 22"
```

The GUI's **CAN-FD / TDC 配置** dialog defaults to `Off` and can run
`测建议值`, which asks the firmware to sweep TDCO and return a recommendation.

## Verified 2026-12-03

- RX sequence capability, 64-bit hardware RX timestamps, `rx_drop`, estimated
  bus load, p99 jitter, BUS_OFF/BUS_ON and RESET pass with the ZQWL peer.
- 10 ms cyclic slot measured p99 jitter 14–35 µs using a 2 ms pre-deadline busy wait on top of the 1 kHz FreeRTOS tick.

## Verified 2026-12-02

- Internal loopback and FD 64B/BRS loopback: PASS.
- Host TX classic `0x123` -> USBCANFD CAN0: PASS.
- USBCANFD FD/BRS `0x322` 64B -> host RX: 20/20.
- FD BRS 2 Mbit/s bus: PASS with TDC Off.
- TDC sweep: recommendation TDCO=6 in 5.1 s on the bench.
- USBCANFD CAN0 DB9 uses **7=CAN_H, 2=CAN_L**; MCP2518FD Pro uses **8=CAN_H, 4=CAN_L** (crossed cable 7↔8, 2↔4).

## Known limitations

- Native USB CDC is the product data path; CH343P remains the flashing/log
  console. UART0 BSTP logs still interleave and require host resync.
- `Host Down` means no host BSTP packet for 3 s. Cycling slots are cleared and
  TX stops after that grace period, so a disconnected host cannot leave a
  stale transmitter running on the bus.
- CFG_SET now accepts arbitration 10–1000 kbit/s and data 50–8000 kbit/s
  with a configurable sample point; the timing is saved in NVS. Raw timing,
  controller modes and termination control are still pending.
- The firmware-local cyclic TX engine (`CYC_SET`) is implemented and has a
  bench-tested 10 ms case; p99 jitter is now measured and reported, but
  long-run timing validation is still pending. Firmware-side pre-TX E2E and
  filters are not implemented yet; host-side E2E TX Protect/RX Check is
  available for signal frames. RX batching is implemented.
- STAT bus load is an estimate from frame bit times, not a hardware
  measurement; the GUI labels it as estimated.
- Losing only the ATA6560 5 V rail while the MCP2518FD SPI side stays alive
  cannot be detected until a TX attempt raises TEC/REC or a bus error; there is
  no 5 V sense GPIO on the current prototype. Losing the controller/SPI supply
  is detected after three failed SPI transactions.
- `clock_ref.c` configures the MCP CLKO output to about 4 MHz and counts it
  with PCNT on GPIO14 for a hardware reference/health signal.
- `clock_sync.c` samples MCP2518FD TBC against `esp_timer_get_time()` every
  500 ms and exposes ESP↔MCP microsecond conversion plus offset/drift. Cyclic
  deadlines are stored in the MCP-synchronized timebase and converted to the
  ESP timer only for the final sleep/busy-wait. TX and RX frame timestamps now
  both use the MCP TBC; successful TX is echoed to the host with `F_TX`.
- `CONFIG_FREERTOS_HZ` must stay >= 1000. At 100 Hz, `pdMS_TO_TICKS(1/2)`
  becomes zero and the CAN/cyclic tasks busy-spin, tripping the task watchdog.
  `tools/build_firmware.sh` now rejects a stale low tick; critical short sleeps
  also use `vTaskDelay(1)` as a hard minimum.
- TDC auto/manual values are hardware/harness-specific; re-calibrate for
  5/8 Mbit/s or long harnesses.

## Layout

```text
firmware/
  CMakeLists.txt
  partitions.csv       16 MB layout; NVS at 0x9000/0x5000 is preserved
  sdkconfig.defaults
  main/
    board.h            single source of truth for pin assignments
    oled.c / oled.h    SSD1306/SSD1315 driver, full-screen flush
    mcp2518fd.c/.h     MCP2518FD driver + TDC API/calibration
    bstp_link.c/.h     BSTP protocol + UART0 transport
    usb_link.c/.h      TinyUSB CDC ACM transport
    main.c             boot, CAN RX task, OLED status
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
