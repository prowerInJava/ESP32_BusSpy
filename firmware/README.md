# BusSpy product firmware

Product firmware for the ESP32-S3-N16R8 CAN-FD bus tool. This tree is
separate from the bring-up demos in [`demo/`](../demo/):

| Tree | Purpose |
|---|---|
| `demo/fireware` | OLED / Wi-Fi portal / BLE demo |
| `demo/gpio_scan_firmware` | Header pin probe |
| `firmware` (this tree) | BusSpy product firmware |

## Current state

The firmware has single- and dual-MCP build profiles. CAN-FD1 is endpoint 0 on
SPI2; the dual profile adds CAN-FD2 as endpoint 3 on SPI3. Configuration,
counters, filters, cyclic slots, E2E and reset are channel-local. The OLED
alternates between the configured controllers. Both timestamps use the CAN1 TBC
domain; invalid synchronization is reported explicitly rather than switching
clock domains. On the bench, both endpoints report `clock_valid=True` and pass
internal-loopback FD TX/RX with TX_ACK. Both channels also passed bidirectional
FD/BRS and 50-frame stress tests against the TOSUN peer. External-bus and
long-run timing acceptance remain open.

Each release contains four variants: `single-sleep`, `single-no-sleep`,
`dual-sleep`, and `dual-no-sleep`. The `no-sleep` variants disable both automatic
deep-sleep paths while keeping NO ACK detection and bus probing active. Build
one with `tools/build_firmware.sh --variant <name>` or all four with
`tools/package_firmware.sh`.

Product firmware (P0/P1 bring-up, no automatic test traffic):

- initializes NVS; OLED is optional, and its boot/self-test/status text is
  mirrored to the serial log when the panel is absent;
- runs a setup AP and web page at `http://192.168.4.1/` only when Wi-Fi is
  enabled for router credentials, RGB brightness (1-255), and activity interval
  (100-10000 ms); Wi-Fi is off by default and settings persist in NVS;
- uses the GPIO48 WS2812 as a status indicator: green for a ready MCP2518FD,
  red for MCP/controller or CAN bus faults, magenta when probe frames get no
  ACK (single node or peer not started), cyan while bus ACK is still unconfirmed,
  off when all channels are offline, blue for RX, and amber for TX;
  concurrent RX/TX activity alternates blue and amber; startup cycles through
  green/red/blue/amber once, and indicator enable/brightness/interval persist
  in NVS;
- initializes one MCP2518FD on SPI2 and one on SPI3, with independent saved
  settings; defaults are 500 kbit/s arbitration, 2 Mbit/s data, 80% sample point;
- **TDC Off by default**; host can set Off/Auto/Manual or run a TDCO sweep;
- runs **BSTP over UART0** at 115200 8N1 **and native USB CDC0**
  (TinyUSB, `303a:4002`, `BusSpy CAN-FD`); native USB **CDC1 mirrors the
  text logs** so an OTG-only connection still has a serial console:
  HELLO, TX_FRAME, RX_FRAME (including F_TX echo), STAT, CFG_SET,
  CFG_CALIBRATE, CFG_ACK,
  CTRL/CTRL_ACK;
- receives CAN frames in a FreeRTOS task, with per-object hardware RX
  timestamps extended to 64-bit microseconds;
- supports controller offline/online and a full reset from the host;
- retries MCP init/Normal mode when the 5 V rail is late; if it is still
  missing 2 minutes after boot and the setup AP has had no client for 30 s,
  shows a sleep page and deep-sleeps; when every configured channel stays
  `NO ACK` for 2 minutes without USB-host BSTP activity or a setup-AP client, it
  also deep-sleeps; reset or BOOT wakes it. Builds with `CONFIG_BUSSPY_DEEP_SLEEP=n`
  disable both automatic sleep paths;
- monitors SPI health at runtime and reinitializes the controller if it
  disappears, reporting `DEVICE MISSING` in STAT while unavailable;
- sends a zero-length standard probe frame `0x7F0` every 2 s. Three
  consecutive unacknowledged probes raise `NO ACK` (STAT err_state 5) - the
  bus has no active peer to acknowledge (or the ATA6560 5 V rail is missing
  while SPI is still alive); the OLED shows `WAIT BUS` until the first probe
  result and keeps `NO ACK` latched across automatic controller recovery until
  a probe is acknowledged;
- does **not** send periodic test frames; all traffic comes from the host.

## OLED and RGB status state machine

The SSD1306 OLED is monochrome. The color indicator is the separate GPIO48
WS2812 LED. The OLED alternates between CAN-FD1 and CAN-FD2 once per second;
the WS2812 shows one aggregate state for both controllers.

OLED states are evaluated per channel in the following priority order:

| Priority | OLED text | Condition | Meaning | WS2812 contribution |
|---:|---|---|---|---|
| 1 | `BUS FAIL` | MCP is not ready | Missing controller, SPI failure, or initialization failure | Red fault |
| 2 | `OFFLINE` | Ready, but host/controller set the channel offline | Channel intentionally disabled | Off when all channels are offline; otherwise the other channel's state |
| 3 | `LISTEN` | Ready, online, listen-only mode | Receive-only; probes are not sent | No fault/no-ACK flag |
| 4 | `BUS FAULT` | Controller error-passive/bus-off flag is set, and the condition is not classified as `NO ACK` | Controller/bus fault with RX history | Red fault |
| 5 | `NO ACK` | Probe no-ACK is latched, or a controller fault exists with no RX history | No active node acknowledged the bus probe | Magenta no-ACK |
| 6 | `WAIT BUS` | Online and transmit-capable, but no acknowledged probe yet, or only 1-2 consecutive probe failures | Peer/ACK state not confirmed | Cyan wait |
| 7 | `READY` | Online, transmit-capable, no fault/no-ACK, and the latest probe was acknowledged | Local controller ready and bus ACK confirmed | Green ready |

`OFFLINE` means the host sent `CTRL_BUS_OFF` for that endpoint. The firmware
aborts pending TX and puts the MCP2518FD in configuration mode, so the channel
is silent and does not acknowledge frames. It does not mean the remote peer is
offline. If both channels are offline, the WS2812 is off; if only one is offline,
the LED follows the other channel.

Boot-only screens (`BOOTING...`, `INIT...`, `SELF TEST`, and `STARTING`) are
transient and do not use the per-channel priority table. The `SLEEP` screen is
shown immediately before deep sleep, and the WS2812 is switched off.

Blue is not an OLED state. It is a WS2812 activity overlay: a recent RX frame
turns the LED blue, alternating with green when RX is the only activity, or
with amber when RX and TX are both active. Red faults suppress this activity
overlay; `NO ACK` and `WAIT BUS` show their colors only when no channel has
recent activity.

`NO ACK` is normally raised after three consecutive failed `0x7F0` probes. It
can also be selected earlier when a controller fault exists and the channel has
no RX history. The firmware resets a controller after eight consecutive failed
probes, but the `NO ACK` state remains latched across that automatic reset. A
successful probe clears it. `BUS_OFF`, listen-only mode, or a full channel reset
also clear the probe state; the OLED then shows `OFFLINE`, `LISTEN`, or
`WAIT BUS` as applicable. If both channels remain in `NO ACK` for 2 minutes
with no USB-host BSTP activity and no setup-AP client, the firmware shows
`NO ACK / SLEEP`, switches off the RGB indicator, and enters deep sleep.
RESET or BOOT wakes it and restarts the normal probe sequence.

WS2812 priority and activity colors:

| Priority | State | Color | Pattern |
|---:|---|---|---|
| 1 | Indicator disabled or deep sleep | Off | Solid |
| 2 | All channels `OFFLINE` | Off | Solid |
| 3 | Any channel `BUS FAIL` or `BUS FAULT` | Red | Solid |
| 4 | No red fault, RX and TX recently active on any channel | Blue / amber | Alternates every `interval_ms` |
| 5 | No red fault, only RX recently active | Blue / green | Alternates every `interval_ms` |
| 6 | No red fault, only TX recently active | Amber / green | Alternates every `interval_ms` |
| 7 | No recent activity, and any channel `NO ACK` | Magenta | Solid |
| 8 | No recent activity/fault/no-ACK, and any channel `WAIT BUS` | Cyan | Solid |
| 9 | No recent activity/fault/no-ACK/wait | Green | Solid |

`LISTEN` has no dedicated WS2812 color and follows the normal ready/activity
colors. A single `OFFLINE` channel also has no dedicated color: the LED follows
the other channel, while two offline channels turn it off. Recent activity means
an RX or TX event within `2 x interval_ms`; the default interval is 1000 ms. Red
has priority over magenta, magenta over cyan, and all three suppress RX/TX
activity colors.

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
native USB CDC0 port (`303a:4002`, `/dev/ttyACM*`). Native USB CDC0 is
preferred for data; flashing uses the CH343P port. `CTRL_DOWNLOAD` puts the
chip into the ROM download state, but the native application CDC does not
re-enumerate as a ROM USB device. With two native CDC interfaces, use
**CDC0/interface 0** in BusSpyTool for BSTP and **CDC1** (the second CDC, USB
interface 2 on Linux) in a serial terminal for logs. BusSpyTool hides CDC1
from its data-port list. Logs before USB initialization are available on
UART0 only.

Executed P0 cases and results are recorded in local-only test reports; reports and
evidence screenshots are not tracked in git.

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

## Verified 2026-12-14

- No-peer state on both endpoints: `NO ACK` remains latched across automatic
  controller resets; TEC returns to zero after reset without flashing `READY`.
- Both channels unattended in `NO ACK`: entered deep sleep after about 129 s
  with `Entering deep sleep (both channels NO ACK)`; BOOT/EXT1 wake observed.
- Dual-CDC firmware build and flash: PASS.
- OTG-only log output: PASS; the second CDC (`/dev/ttyACM1`, USB interface 2)
  continuously emitted firmware text logs while CDC0 remained the BSTP port.
- Updated firmware build and flash: PASS.
- OTG CDC0 text commands (`help`, `devinfo`, `stat`, `reset`): PASS.
- `NO ACK` deep sleep with RTC-domain BOOT pull-up: PASS; USB stayed absent
  after the sleep screen and did not re-enumerate until an external wake.
- `CTRL_DOWNLOAD` software request: PASS; the chip entered ROM download state,
  CH343P flashing with `--after=watchdog-reset` returned to the application.

## Verified 2026-12-11

- ESP-IDF v6.1.1 dual-controller build and flash: PASS.
- `DEVICE_INFO` advertises endpoints 0 and 3; both controllers initialize.
- `STAT.clock_valid=True` on both endpoints after boot and reset.
- Channel 0 and channel 3 internal-loopback FD TX, TX_ACK and RX echo: PASS.
- Wi-Fi radio disable persists across reset (`STAT.wifi_up=False`).
- External TOSUN CAN-FD link: MFD2/endpoint 3 to TFD2/CH1 passes bidirectional
  FD/BRS, Classic and four 50-frame TX cases. MFD1/endpoint 0 to TFD1/CH0 still
  has missing/error responses after the DB9-only swap, so external RX/TX
  acceptance remains open.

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

- Native USB CDC0 is the product data path; CDC1 mirrors text logs. CH343P
  remains the flashing/log console. UART0 BSTP logs still interleave and
  require host resync; USB CDC1 keeps those logs separate from BSTP.
- `Host Down` means no host BSTP packet for 3 s. Cycling slots are cleared and
  TX stops after that grace period, so a disconnected host cannot leave a
  stale transmitter running on the bus.
- CFG_SET now accepts arbitration 10–1000 kbit/s and data 50–8000 kbit/s
  with a configurable sample point; the timing is saved in NVS. Raw timing,
  controller modes and termination control are still pending.
- The firmware-local cyclic TX engine (`CYC_SET`) is implemented and has a
  bench-tested 10 ms case; p99 jitter is now measured and reported, but
  long-run timing validation is still pending. Firmware-side pre-TX E2E and
  hardware filters are implemented per channel; dual-channel concurrency and
  long-run validation remain open. RX batching is implemented.
- STAT bus load is an estimate from frame bit times, not a hardware
  measurement; the GUI labels it as estimated.
- Losing only the ATA6560 5 V rail while the MCP2518FD SPI side stays alive
  cannot be detected until a TX attempt raises TEC/REC or a bus error; there is
  no 5 V sense GPIO on the current prototype. Losing the controller/SPI supply
  is detected after three failed SPI transactions.
- `clock_ref.c` configures the MCP CLKO output to about 4 MHz and counts it
  with PCNT on GPIO14 for a hardware reference/health signal.
- `clock_sync.c` samples both MCP2518FD TBCs from the status task, nominally
  once per second. It maps ESP↔CAN1 and CAN2→CAN1 with separate SPI-read
  midpoints; samples exceeding 2 ms are rejected and mappings expire after
  3 seconds. Cyclic deadlines use the CAN1 timebase and convert to ESP time
  for the final sleep/busy-wait. Invalid timestamps are zero and exposed through
  `STAT.clock_valid`; there is no fallback to ESP or CAN2 as master. Successful
  TX is echoed with `F_TX`. Dual-channel timing accuracy remains unverified.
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
    mcp2518fd.c/.h     dual-instance MCP2518FD driver + TDC API/calibration
    bstp_link.c/.h     dual-channel BSTP protocol + UART0/USB transport
    usb_link.c/.h      TinyUSB CDC ACM transport
    clock_sync.c/.h    ESP↔CAN1 and CAN2→CAN1 clock mapping
    main.c             boot, per-controller RX tasks, OLED status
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
| CAN-FD 1 CLKO monitor | 14 | J1.20 |
| CAN-FD 2 INT | 5 | J1.5 |
| CAN-FD 2 CS | 6 | J1.6 |
| CAN-FD 2 MOSI | 17 | J1.10 |
| CAN-FD 2 SCK | 18 | J1.11 |
| CAN-FD 2 MISO | 16 | J1.9 |

CAN-FD2 CLKO is unconnected. SPI3 may share GPIO16/17/18 with W5500,
but each device must have a separate CS.

Do not use GPIO19/20 (native USB), GPIO35–37 (Octal PSRAM), GPIO39–42 (JTAG),
GPIO43/44 (console UART), or the boot straps GPIO0/3/45/46.
