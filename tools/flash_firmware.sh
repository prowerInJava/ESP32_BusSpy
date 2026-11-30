#!/usr/bin/env bash
# Flash and monitor the BusSpy firmware from the Linux workstation.
#
# Usage:
#   tools/flash_firmware.sh [port] [extra idf.py args]
#
# With no port it auto-selects the single Espressif USB serial port
# (VID 0x303A). A device whose USB vendor is not Espressif is refused unless
# BUSSPY_ALLOW_PORT=1 is set, because /dev/ttyACM0 on the workstation is
# sometimes occupied by another USB-CAN/USB serial adapter.
#
# IMPORTANT: never erase the full flash. NVS holds the Wi-Fi/device
# configuration; `idf.py flash` preserves it. Do not add erase-flash.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/demo/fireware}"
PORT="${1:-}"
if [ -n "$PORT" ]; then shift; fi

usb_vendor() {
    udevadm info -q property -n "$1" 2>/dev/null | sed -n 's/^ID_VENDOR_ID=//p'
}

find_esp_port() {
    local p vid found=()
    for p in /dev/ttyACM* /dev/ttyUSB*; do
        [ -e "$p" ] || continue
        vid="$(usb_vendor "$p")"
        if [ "$vid" = "303a" ]; then
            found+=("$p")
        fi
    done
    if [ "${#found[@]}" -eq 1 ]; then
        printf '%s\n' "${found[0]}"
        return 0
    fi
    if [ "${#found[@]}" -gt 1 ]; then
        echo "Multiple Espressif serial ports found: ${found[*]}" >&2
        echo "Pass the intended port explicitly." >&2
        return 1
    fi
    return 1
}

if [ -z "$PORT" ]; then
    if ! PORT="$(find_esp_port)"; then
        echo "No ESP32-S3 USB serial port (VID 303a) found." >&2
        echo "Connected TTY devices:" >&2
        for p in /dev/ttyACM* /dev/ttyUSB*; do
            [ -e "$p" ] || continue
            echo "  $p  vendor=$(usb_vendor "$p" || true)  model=$(udevadm info -q property -n "$p" 2>/dev/null | sed -n 's/^ID_MODEL=//p')" >&2
        done
        echo "Connect the board or pass the port explicitly." >&2
        exit 1
    fi
fi

VID="$(usb_vendor "$PORT" || true)"
if [ "$VID" != "303a" ] && [ "${BUSSPY_ALLOW_PORT:-0}" != "1" ]; then
    MODEL="$(udevadm info -q property -n "$PORT" 2>/dev/null | sed -n 's/^ID_MODEL=//p')"
    echo "Refusing to flash $PORT: USB vendor ${VID:-unknown} (${MODEL:-unknown}) is not Espressif (303a)." >&2
    echo "Set BUSSPY_ALLOW_PORT=1 only if you are sure this is the ESP32." >&2
    exit 1
fi
echo "Flashing $PORT (vendor $VID)"

: "${IDF_PATH:=$HOME/esp/esp-idf}"
export IDF_PATH
# shellcheck disable=SC1091
. "$IDF_PATH/export.sh" >/dev/null

cd "$FW"
BAUD_ARGS=()
if [[ "$PORT" != /dev/ttyACM* ]]; then
    BAUD_ARGS=(-b "${BUSSPY_FLASH_BAUD:-460800}")
fi
idf.py -p "$PORT" "${BAUD_ARGS[@]}" flash monitor "$@"
