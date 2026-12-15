#!/usr/bin/env bash
# Build all BusSpy firmware variants and create GitHub Release assets.
#
# Usage:
#   tools/package_firmware.sh [--no-build]
#
# Output:
#   firmware/build/release/busspy-<version>-<variant>/
#   firmware/build/busspy-<version>-<variant>.zip
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FW="${BUSSPY_FIRMWARE_DIR:-$ROOT/firmware}"
VERSION="$(tr -d '[:space:]' < "$FW/VERSION")"
read -r -a VARIANTS <<< "${BUSSPY_VARIANTS:-single-sleep single-no-sleep dual-sleep dual-no-sleep}"

package_variant() {
    local variant="$1"
    local build_dir="$FW/build-idf-$variant"
    local name="busspy-$VERSION-$variant"
    local out="$FW/build/release/$name"

    rm -rf "$out"
    mkdir -p "$out"
    cp "$build_dir/busspy.bin" "$out/"
    cp "$build_dir/busspy.elf" "$out/"
    cp "$build_dir/bootloader/bootloader.bin" "$out/"
    cp "$build_dir/partition_table/partition-table.bin" "$out/"
    cp "$build_dir/ota_data_initial.bin" "$out/"
    cp "$build_dir/flash_args" "$out/" 2>/dev/null || true
    printf '%s\n' "$VERSION" > "$out/VERSION"
    printf '%s\n' "$variant" > "$out/VARIANT"

    local hardware power
    case "$variant" in
        single-*) hardware="BSP-HW-0.1.0; endpoint 0" ;;
        dual-*) hardware="BSP-HW-0.2.0; endpoints 0/3" ;;
    esac
    case "$variant" in
        *-no-sleep) power="automatic deep sleep disabled" ;;
        *-sleep) power="automatic deep sleep enabled" ;;
    esac

    cat > "$out/README.txt" <<TXT
BusSpy firmware $VERSION
Variant: $variant
Hardware: $hardware
Power policy: $power

App flash offset: 0x10000
Bootloader:       0x0
Partition table:  0x8000
OTA data:         0xe000

Use tools/flash_firmware.sh with BUSSPY_VARIANT=$variant for a full flash.
TXT

    (cd "$out" && for file in *; do
        [ "$file" = SHA256SUMS ] || sha256sum "$file"
    done > SHA256SUMS)
    rm -f "$FW/build/$name.zip"
    (cd "$FW/build/release" && zip -qr "../$name.zip" "$name")
    printf 'Created %s\n' "$FW/build/$name.zip"
}

if [ "${1:-}" != "--no-build" ]; then
    for variant in "${VARIANTS[@]}"; do
        "$ROOT/tools/build_firmware.sh" --variant "$variant"
    done
fi

for variant in "${VARIANTS[@]}"; do
    package_variant "$variant"
done
