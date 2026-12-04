# ESP32-S3 N16R8 GPIO diagnostics

This is a separate, temporary ESP-IDF firmware package. It does not modify or
replace the OLED/Wi-Fi/BLE demo in `demo/fireware`.

It does two things:

1. checks that Octal PSRAM initialized and reports its size (expected 8 MB);
2. maps header pins to GPIO numbers without a multimeter.

The probe configures safe header GPIOs as inputs with internal pull-ups. Touch
a header pin to GND with a jumper wire; the serial log prints which GPIO went
low. This is the only way to identify an unknown third-party board's header
layout from software.

## Build and flash

From the repo root on the Linux workstation:

```bash
BUSSPY_FIRMWARE_DIR=~/projects/ESP32_BusSpy/demo/gpio_scan_firmware \
    bash tools/build_firmware.sh
BUSSPY_FIRMWARE_DIR=~/projects/ESP32_BusSpy/demo/gpio_scan_firmware \
    bash tools/flash_firmware.sh
```

The flash script auto-selects the native USB port (VID 303a) or the CH343P
UART port (VID 1a86). The monitor is attached automatically.

## Mapping a pin

1. Wait for `HEADER PIN PROBE` and the initial levels in the log.
2. Hold one end of a jumper wire on **GND**; touch the other end to the header
   pin you want to identify.
3. The log prints `GPIOxx -> LOW (touched to GND)`. That is the GPIO number of
   that header pin.
4. Release; it prints `GPIOxx -> HIGH (released)`.
5. Repeat for GPIO9, 10, 11, 12 and 13 (CAN-FD 1), then wire the MCP2518FD.

## Safety

- Only touch pins that the board labels as GPIO. Never touch 3V3 or 5V: a
  jumper from a power pin to GND is a short.
- Do not touch TX/RX (GPIO43/44), BOOT/RST or the RGB pin (GPIO48). They are
  not in the scan list and may disturb the USB-UART bridge or boot.
- Disconnect the OLED and MCP2518FD before probing; the probe only reads.
- A 10 kΩ resistor in series with the jumper is safer if you are unsure of a
  pin's function.

## Deliberately excluded pins

GPIO0/3/45/46 (strapping), GPIO19/20 (native USB), GPIO26-37 (flash/Octal
PSRAM), GPIO39-42 (JTAG), GPIO43/44 (UART0) and GPIO48 (RGB LED).

## Restoring the main firmware

After mapping, rebuild/flash the normal firmware:

```bash
bash tools/flash_firmware.sh
```

This project uses the same 16 MB partition layout as the main firmware, so NVS
and the partition table are preserved.
