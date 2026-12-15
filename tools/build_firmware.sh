#!/usr/bin/env bash
# Build one BusSpy hardware/power-policy variant.
#
# Usage:
#   tools/build_firmware.sh [--variant single-sleep|single-no-sleep|dual-sleep|dual-no-sleep] [extra idf.py args]
#
# Environment:
#   IDF_PATH      ESP-IDF checkout (platform-specific default; see docs)
#   IDF_TARGET    default: esp32s3
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"
VARIANT="dual-sleep"
if [ "${1:-}" = "--variant" ]; then
    if [ "$#" -lt 2 ]; then
        echo "Missing value for --variant" >&2
        exit 1
    fi
    VARIANT="$2"
    shift 2
fi
case "$VARIANT" in
    single-sleep|single-no-sleep|dual-sleep|dual-no-sleep) ;;
    *)
        echo "Unknown variant: $VARIANT" >&2
        exit 1
        ;;
esac

BUILD_DIR="${BUSSPY_BUILD_DIR:-$FW/build-idf-$VARIANT}"
SDKCONFIG_FILE="$FW/sdkconfig.$VARIANT"
SDKCONFIG_DEFAULTS="$FW/sdkconfig.defaults"
case "$VARIANT" in
    single-*) SDKCONFIG_DEFAULTS="$SDKCONFIG_DEFAULTS;$FW/sdkconfig.defaults.single" ;;
esac
case "$VARIANT" in
    *-no-sleep) SDKCONFIG_DEFAULTS="$SDKCONFIG_DEFAULTS;$FW/sdkconfig.defaults.no-sleep" ;;
esac
export SDKCONFIG="$SDKCONFIG_FILE"
export SDKCONFIG_DEFAULTS

. "$ROOT/tools/idf_env.sh"

if [[ -d "$BUILD_DIR" ]] &&
   [[ ! -f "$BUILD_DIR/CMakeCache.txt" ]] &&
   [[ -n "$(find "$BUILD_DIR" -mindepth 1 -maxdepth 1 -print -quit)" ]]; then
    echo "Build path $BUILD_DIR exists but is not an IDF CMake build directory." >&2
    echo "Choose an empty directory or an existing IDF build directory." >&2
    exit 1
fi

cd "$FW"
if [ ! -f "$SDKCONFIG_FILE" ]; then
    idf.py -B "$BUILD_DIR" -D "SDKCONFIG=$SDKCONFIG_FILE" \
        set-target "${IDF_TARGET:-esp32s3}"
fi
# A stale sdkconfig can keep the old 100 Hz tick even after
# sdkconfig.defaults changes. At 100 Hz pdMS_TO_TICKS(1/2) becomes zero and
# the CAN/cyclic tasks busy-spin, starving IDLE0 and tripping the task WDT.
hz="$(sed -n 's/^CONFIG_FREERTOS_HZ=//p' "$SDKCONFIG_FILE" 2>/dev/null | head -n1)"
if [ -n "$hz" ] && [ "$hz" -lt 1000 ]; then
    echo "ERROR: CONFIG_FREERTOS_HZ=$hz in $SDKCONFIG_FILE is too low." >&2
    echo "Run: rm $SDKCONFIG_FILE && tools/build_firmware.sh --variant $VARIANT" >&2
    exit 1
fi
idf.py -B "$BUILD_DIR" -D "SDKCONFIG=$SDKCONFIG_FILE" build "$@"
