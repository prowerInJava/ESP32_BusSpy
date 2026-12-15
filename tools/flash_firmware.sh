#!/usr/bin/env bash
# Flash and monitor the BusSpy firmware.
#
# Usage:
#   tools/flash_firmware.sh [port] [extra idf.py args]
#
# With no port on Linux it auto-selects, in order:
#   1. the ESP32-S3 native USB Serial/JTAG port  (VID 303A, /dev/ttyACM*)
#   2. the CH343P USB-UART bridge on the board   (VID 1A86, ttyUSB* or ttyACM*)
# On macOS, pass a /dev/cu.* port explicitly; USB VID is checked via pyserial.
# Any other USB vendor is refused unless BUSSPY_ALLOW_PORT=1 is set.
#
# The board has two Type-C ports: the native USB&OTG port (GPIO19/20) and the
# CH343P USB-UART port (U0TXD/U0RXD = GPIO43/44). When the application takes
# over the native USB as CDC, use the CH343P port for flashing and logs.
#
# IMPORTANT: never erase the full flash. NVS holds the Wi-Fi/device
# configuration; `idf.py flash` preserves it. Do not add erase-flash.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"
VARIANT="${BUSSPY_VARIANT:-dual-sleep}"
BUILD_DIR="${BUSSPY_BUILD_DIR:-$FW/build-idf-$VARIANT}"
PORT="${1:-}"
if [ -n "$PORT" ]; then shift; fi

. "$ROOT/tools/idf_env.sh"

if [[ -d "$BUILD_DIR" ]] &&
   [[ ! -f "$BUILD_DIR/CMakeCache.txt" ]] &&
   [[ -n "$(find "$BUILD_DIR" -mindepth 1 -maxdepth 1 -print -quit)" ]]; then
    echo "Build path $BUILD_DIR exists but is not an IDF CMake build directory." >&2
    echo "Choose an empty directory or an existing IDF build directory." >&2
    exit 1
fi

ESP_VID="303a"
CH343_VID="1a86"

usb_vendor() {
    if command -v udevadm >/dev/null 2>&1; then
        udevadm info -q property -n "$1" 2>/dev/null | sed -n 's/^ID_VENDOR_ID=//p'
    else
        python -c 'from serial.tools import list_ports; import sys
for port in list_ports.comports():
    if port.device == sys.argv[1] and port.vid is not None:
        print(f"{port.vid:04x}")
        break' "$1" 2>/dev/null
    fi
}

usb_model() {
    if command -v udevadm >/dev/null 2>&1; then
        udevadm info -q property -n "$1" 2>/dev/null | sed -n 's/^ID_MODEL=//p'
    else
        python -c 'from serial.tools import list_ports; import sys
for port in list_ports.comports():
    if port.device == sys.argv[1]:
        print(port.description or port.name)
        break' "$1" 2>/dev/null
    fi
}

ports_with_vid() {
    local want="$1" p vid
    port_globs=(/dev/ttyACM* /dev/ttyUSB*)
    if [[ "$OSTYPE" == darwin* ]]; then
        port_globs=(/dev/cu.*)
    fi
    for p in "${port_globs[@]}"; do
        [ -e "$p" ] || continue
        vid="$(usb_vendor "$p")"
        if [ "$vid" = "$want" ]; then
            printf '%s\n' "$p"
        fi
    done
}

pick_one() {
    local label="$1" list=() p
    while IFS= read -r p; do
        [ -n "$p" ] && list+=("$p")
    done < <(ports_with_vid "$2")
    if [ "${#list[@]}" -eq 1 ]; then
        printf '%s\n' "${list[0]}"
        return 0
    fi
    if [ "${#list[@]}" -gt 1 ]; then
        echo "Multiple $label ports found: ${list[*]}" >&2
        echo "Pass the intended port explicitly." >&2
        return 1
    fi
    return 1
}

if [ -z "$PORT" ]; then
    if PORT="$(pick_one "Espressif (VID 303a)" "$ESP_VID")"; then
        :
    elif PORT="$(pick_one "CH343P UART (VID 1a86)" "$CH343_VID")"; then
        echo "Using CH343P USB-UART port $PORT (native USB not found)." >&2
    else
        echo "No ESP32-S3 serial port found (VID 303a or CH343P 1a86)." >&2
        echo "Connected TTY devices:" >&2
        port_globs=(/dev/ttyACM* /dev/ttyUSB*)
        if [[ "$OSTYPE" == darwin* ]]; then
            port_globs=(/dev/cu.*)
        fi
        for p in "${port_globs[@]}"; do
            [ -e "$p" ] || continue
            echo "  $p  vendor=$(usb_vendor "$p" || true)  model=$(usb_model "$p" || true)" >&2
        done
        echo "Connect the board or pass the port explicitly." >&2
        exit 1
    fi
fi

VID="$(usb_vendor "$PORT" || true)"
case "$VID" in
    "$ESP_VID"|"$CH343_VID") ;;
    *)
        if [ "${BUSSPY_ALLOW_PORT:-0}" != "1" ]; then
            echo "Refusing to flash $PORT: USB vendor ${VID:-unknown} ($(usb_model "$PORT" || true))" >&2
            echo "is neither Espressif ($ESP_VID) nor CH343P ($CH343_VID)." >&2
            echo "Set BUSSPY_ALLOW_PORT=1 only if you are sure this is the ESP32." >&2
            exit 1
        fi
        ;;
esac
echo "Flashing $PORT (vendor ${VID:-unknown})"

cd "$FW"
BAUD_ARGS=()
if [ "$VID" = "$CH343_VID" ]; then
    # CH343P can enumerate as /dev/ttyUSB* or /dev/ttyACM* (cdc_acm), so
    # decide by USB vendor, not by the port name. 460800 has been used
    # successfully; if the link reports data errors, retry with
    # BUSSPY_FLASH_BAUD=115200.
    BAUD_ARGS=(-b "${BUSSPY_FLASH_BAUD:-460800}")
fi
idf.py -B "$BUILD_DIR" -p "$PORT" "${BAUD_ARGS[@]}" flash "$@"
if [ "${BUSSPY_NO_MONITOR:-0}" != "1" ]; then
    # The application console is 115200; do not reuse the flashing baud here.
    idf.py -B "$BUILD_DIR" -p "$PORT" monitor
fi
