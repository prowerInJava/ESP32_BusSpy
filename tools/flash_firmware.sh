#!/usr/bin/env bash
# Flash and monitor the BusSpy firmware from the Linux workstation.
#
# Usage:
#   tools/flash_firmware.sh [port] [extra idf.py args]
#
# With no port it auto-selects, in order:
#   1. the ESP32-S3 native USB Serial/JTAG port  (VID 303A, /dev/ttyACM*)
#   2. the CH343P USB-UART bridge on the board   (VID 1A86, ttyUSB* or ttyACM*)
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
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/demo/fireware}"
PORT="${1:-}"
if [ -n "$PORT" ]; then shift; fi

ESP_VID="303a"
CH343_VID="1a86"

usb_vendor() {
    udevadm info -q property -n "$1" 2>/dev/null | sed -n 's/^ID_VENDOR_ID=//p'
}

usb_model() {
    udevadm info -q property -n "$1" 2>/dev/null | sed -n 's/^ID_MODEL=//p'
}

ports_with_vid() {
    local want="$1" p vid
    for p in /dev/ttyACM* /dev/ttyUSB*; do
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
        for p in /dev/ttyACM* /dev/ttyUSB*; do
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

: "${IDF_PATH:=$HOME/esp/esp-idf}"
export IDF_PATH
# shellcheck disable=SC1091
# ESP-IDF's export.sh selects the Python venv from the active python3. If
# pyenv/conda provides a different Python than the one used by install.sh,
# export fails looking for a missing idf*_py<ver>_env. Prefer the single
# installed venv for this IDF version; if several exist, leave the choice to
# the caller (IDF_PYTHON_ENV_PATH) and export.sh.
if [ -z "${IDF_PYTHON_ENV_PATH:-}" ]; then
    idf_ver=$(git -C "$IDF_PATH" describe --tags --always 2>/dev/null \
        | sed -n 's/^v\([0-9][0-9]*\.[0-9][0-9]*\).*/\1/p' | head -n1)
    candidates=()
    if [ -n "$idf_ver" ]; then
        for env in "$HOME/.espressif/python_env"/idf${idf_ver}_py*_env; do
            [ -x "$env/bin/python" ] && candidates+=("$env")
        done
    else
        for env in "$HOME/.espressif/python_env"/idf*_py*_env; do
            [ -x "$env/bin/python" ] && candidates+=("$env")
        done
    fi
    if [ "${#candidates[@]}" -eq 1 ]; then
        export IDF_PYTHON_ENV_PATH="${candidates[0]}"
    fi
fi

. "$IDF_PATH/export.sh" >/dev/null

cd "$FW"
BAUD_ARGS=()
if [ "$VID" = "$CH343_VID" ]; then
    # CH343P can enumerate as /dev/ttyUSB* or /dev/ttyACM* (cdc_acm), so
    # decide by USB vendor, not by the port name. 460800 has been used
    # successfully; if the link reports data errors, retry with
    # BUSSPY_FLASH_BAUD=115200.
    BAUD_ARGS=(-b "${BUSSPY_FLASH_BAUD:-460800}")
fi
idf.py -p "$PORT" "${BAUD_ARGS[@]}" flash "$@"
if [ "${BUSSPY_NO_MONITOR:-0}" != "1" ]; then
    # The application console is 115200; do not reuse the flashing baud here.
    idf.py -p "$PORT" monitor
fi
