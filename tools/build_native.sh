#!/usr/bin/env bash
# Build the native DBC core on Linux and copy it into data/native/.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILD="${ROOT}/native/build/linux"
cmake -S "${ROOT}/native" -B "${BUILD}" -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build "${BUILD}"
mkdir -p "${ROOT}/data/native/linux-x86_64"
cp "${BUILD}/libbusspy_db.so" "${ROOT}/data/native/linux-x86_64/"
ctest --test-dir "${BUILD}" --output-on-failure
