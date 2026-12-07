#!/usr/bin/env bash
# Build the BusSpy firmware.
#
# Usage:
#   tools/build_firmware.sh [extra idf.py args]
#
# Environment:
#   IDF_PATH      ESP-IDF checkout (platform-specific default; see docs)
#   IDF_TARGET    default: esp32s3
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"
BUILD_DIR="${BUSSPY_BUILD_DIR:-$FW/build-idf}"

. "$ROOT/tools/idf_env.sh"

if [[ -d "$BUILD_DIR" ]] &&
   [[ ! -f "$BUILD_DIR/CMakeCache.txt" ]] &&
   [[ -n "$(find "$BUILD_DIR" -mindepth 1 -maxdepth 1 -print -quit)" ]]; then
    echo "Build path $BUILD_DIR exists but is not an IDF CMake build directory." >&2
    echo "Choose an empty directory or an existing IDF build directory." >&2
    exit 1
fi

cd "$FW"
if [ ! -f sdkconfig ]; then
    idf.py -B "$BUILD_DIR" set-target "${IDF_TARGET:-esp32s3}"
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
idf.py -B "$BUILD_DIR" build "$@"
