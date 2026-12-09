# W5500 wired peer diagnostic

Standalone ESP-IDF diagnostic firmware for the ESP32-S3 N16R8 development
board and a W5500 module. It is separate from `demo/fireware` and does not
modify the normal demo or product firmware.

This is the wired companion to the cable-free diagnostic. It verifies:

- W5500 `VERSIONR` reads as `0x04` repeatedly (SPI MISO/read path and chip ID).
- A writable common register can be written, read back, and restored (SPI SCK,
  MOSI, MISO and CS transaction path).
- GPIO4 can reset the W5500; a socket register is checked to have returned to
  its reset value.
- GPIO38 reads the inactive/high INT level after reset.
- PHY link state is polled every second.
- A UDP broadcast is sent every second and replies/peer packets are counted.

Connect this board to a router or Ethernet switch. For peer-packet verification,
connect a second board running the same firmware to the same LAN. It logs
`physical link=UP` after PHY negotiation and logs each UDP broadcast received
from the peer. A link indication alone verifies only the physical layer.

## Wiring

![W5500 diagnostic wiring](wiring.svg)

| W5500 module signal | ESP32-S3 N16R8 | Board header |
|---|---:|---|
| SCLK / SCK | GPIO18 | J1.11 |
| MOSI / SI | GPIO17 | J1.10 |
| MISO / SO | GPIO16 | J1.9 |
| CS / SCS / NSS | GPIO47 | J2.17 |
| INT / INTn | GPIO38 | J2.10 |
| RST / RSTn | GPIO4 | J1.4 |
| GND | GND | J2.1 / J2.21 / J2.22 |
| VCC | Module-specific supply; verify its silkscreen/datasheet | J1.1/2 only if it accepts 3.3 V |

Use the board's 3.3 V output only if the W5500 module explicitly accepts
3.3 V on its power input. Some breakout boards have a regulator and specify a
different VIN. The W5500 chip and ESP32 GPIO signals are 3.3 V logic: never
apply 5 V to SCLK, MOSI, MISO, CS, INT or RST. Connect grounds together.

Disconnect the MCP2518FD, OLED and other SPI peripherals for this diagnostic.
GPIO4 and GPIO47 are used here only by this temporary test firmware and must
not be taken as the final multi-channel product allocation. Keep the Ethernet
jack connected to the router, switch, or peer board during this test.

## Build and flash

From the repository root, using the configured ESP-IDF installation:

```bash
BUSSPY_FIRMWARE_DIR="$PWD/demo/w5500_diagnostic_wired" \
    bash tools/build_firmware.sh
```

Only flash after confirming the intended ESP32-S3 serial port. Do not erase the
entire flash:

```bash
BUSSPY_FIRMWARE_DIR="$PWD/demo/w5500_diagnostic_wired" \
    bash tools/flash_firmware.sh /dev/cu.usbserial-PORT
```

Replace the example port with the board's actual CH343P port. The diagnostic
partition table preserves the existing NVS offset and size; the flash command
updates the bootloader/partition table/app, not NVS contents.

Open the serial monitor at 115200 baud. Confirm `physical link=UP`; when a peer
is present, confirm `UDP received` messages from that board.
