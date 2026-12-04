#!/usr/bin/env bash
# Build the BusSpy firmware on the Linux workstation.
#
# Usage:
#   tools/build_firmware.sh [extra idf.py args]
#
# Environment:
#   IDF_PATH      ESP-IDF checkout (default: ~/esp/esp-idf)
#   IDF_TARGET    default: esp32s3
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"

: "${IDF_PATH:=$HOME/esp/esp-idf}"
export IDF_PATH

if [ ! -f "$IDF_PATH/export.sh" ]; then
    echo "ESP-IDF not found at $IDF_PATH (set IDF_PATH)" >&2
    exit 1
fi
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
if [ ! -f sdkconfig ]; then
    idf.py set-target "${IDF_TARGET:-esp32s3}"
fi
# A stale sdkconfig can keep the old 100 Hz tick even after
# sdkconfig.defaults changes. At 100 Hz pdMS_TO_TICKS(1/2) becomes zero and
# the CAN/cyclic tasks busy-spin, starving IDLE0 and tripping the task WDT.
hz="$(sed -n 's/^CONFIG_FREERTOS_HZ=//p' sdkconfig 2>/dev/null | head -n1)"
if [ -n "$hz" ] && [ "$hz" -lt 1000 ]; then
    echo "ERROR: CONFIG_FREERTOS_HZ=$hz in firmware/sdkconfig is too low." >&2
    echo "Run: rm firmware/sdkconfig && tools/build_firmware.sh" >&2
    exit 1
fi
idf.py build "$@"
