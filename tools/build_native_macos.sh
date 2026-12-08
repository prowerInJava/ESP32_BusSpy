#!/usr/bin/env bash
# Build the native database core for the current macOS architecture.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARCH="$(uname -m)"
case "${ARCH}" in
    x86_64|arm64) ;;
    *)
        echo "Unsupported macOS architecture: ${ARCH}" >&2
        exit 1
        ;;
esac

PLATFORM="macos-${ARCH}"
BUILD="${ROOT}/native/build/${PLATFORM}"
OUTPUT="${ROOT}/data/native/${PLATFORM}"
SDK="$(xcrun --show-sdk-path)"
CLANG_BIN="$(dirname "$(xcrun --find clang++)")"
CMAKE_ARGS=(
    -DCMAKE_BUILD_TYPE=Release
    -DBUSSPY_BUILD_TESTS=ON
)

if [[ ! -f "${CLANG_BIN}/../include/c++/v1/string" ]] \
        && [[ -f "${SDK}/usr/include/c++/v1/string" ]]; then
    CMAKE_ARGS+=("-DCMAKE_CXX_FLAGS=-isystem ${SDK}/usr/include/c++/v1")
fi

cmake -S "${ROOT}/native" -B "${BUILD}" \
    "${CMAKE_ARGS[@]}"
cmake --build "${BUILD}" --parallel
if command -v ctest >/dev/null 2>&1; then
    ctest --test-dir "${BUILD}" --output-on-failure
else
    echo "ctest is unavailable; running the native self-test directly."
    "${BUILD}/busspy_native_selftest" \
        "${ROOT}/native/fixtures/test.dbc" \
        "${ROOT}/native/fixtures/mini.arxml"
fi

mkdir -p "${OUTPUT}"
cp "${BUILD}/libbusspy_db.dylib" "${OUTPUT}/"
echo "Built ${OUTPUT}/libbusspy_db.dylib"
