#!/usr/bin/env bash
# Build the BusSpy firmware and create a GitHub Release asset.
#
# Usage:
#   tools/package_firmware.sh [--no-build]
#
# Output:
#   firmware/build/release/busspy-<version>/
#   firmware/build/busspy-<version>.zip
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"
BUILD_DIR="${BUSSPY_BUILD_DIR:-$FW/build-idf}"
VERSION="$(tr -d '[:space:]' < "$FW/VERSION")"
OUT="$FW/build/release/busspy-$VERSION"

if [ "${1:-}" != "--no-build" ]; then
    . "$ROOT/tools/idf_env.sh"
    (cd "$FW" && idf.py -B "$BUILD_DIR" build)
fi

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$BUILD_DIR/busspy.bin" "$OUT/"
cp "$BUILD_DIR/busspy.elf" "$OUT/"
cp "$BUILD_DIR/bootloader/bootloader.bin" "$OUT/"
cp "$BUILD_DIR/partition_table/partition-table.bin" "$OUT/"
cp "$BUILD_DIR/ota_data_initial.bin" "$OUT/"
cp "$BUILD_DIR/flash_args" "$OUT/" 2>/dev/null || true
printf '%s\n' "$VERSION" > "$OUT/VERSION"

cat > "$OUT/README.txt" <<TXT
BusSpy firmware $VERSION

App flash offset: 0x10000
Bootloader:       0x0
Partition table:  0x8000
OTA data:         0xe000

Use tools/flash_firmware.sh for a full flash, or attach this directory
as a GitHub Release asset. Do not commit build outputs to the source tree.
TXT

(cd "$OUT" && sha256sum * > SHA256SUMS)
rm -f "$FW/build/busspy-$VERSION.zip"
(cd "$FW/build/release" && zip -qr "../busspy-$VERSION.zip" "busspy-$VERSION")
printf 'Created %s\n' "$FW/build/busspy-$VERSION.zip"
