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
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/demo/fireware}"

: "${IDF_PATH:=$HOME/esp/esp-idf}"
export IDF_PATH

if [ ! -f "$IDF_PATH/export.sh" ]; then
    echo "ESP-IDF not found at $IDF_PATH (set IDF_PATH)" >&2
    exit 1
fi
# shellcheck disable=SC1091
. "$IDF_PATH/export.sh" >/dev/null

cd "$FW"
if [ ! -f sdkconfig ]; then
    idf.py set-target "${IDF_TARGET:-esp32s3}"
fi
idf.py build "$@"
