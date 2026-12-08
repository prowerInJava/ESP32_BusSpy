# Native database core (DBC + ARXML routing metadata)

C++17 shared library used by the Python host through a C ABI (`ctypes`).

## Build

Linux:

```bash
tools/build_native.sh
```

macOS (builds for the current host architecture, `x86_64` or `arm64`):

```bash
bash tools/build_native_macos.sh
```

The script runs CTest and copies the library to
`data/native/macos-<architecture>/`.

Windows (requires Visual Studio Build Tools with Desktop C++ and CMake):

```powershell
tools\build_native.ps1

The script uses the CMake bundled with Visual Studio when `cmake` is not
on PATH; it also runs CTest and copies the DLL to
`data/native/win-x86_64/`.
```

Artifacts are copied to `data/native/<platform>-<architecture>/`. The Python
host loads the matching platform/architecture library and also checks the
local native build directory.

## Backend selection

```text
BUSSPY_DB_BACKEND=auto       # native for DBC when available, cantools fallback
BUSSPY_DB_BACKEND=native     # native for DBC, cantools fallback on load failure
BUSSPY_DB_BACKEND=cantools   # force the Python/cantools path
BUSSPY_NATIVE_LIB=/path/to/libbusspy_db.so
```

ARXML uses native routing metadata when the library exposes
`bs_arxml_scan`; cantools still parses the signal definitions in phase 2a.
If the native scan fails or the symbol is absent, the Python
`parse_arxml_network` fallback is used.

## Scope / known limits

- DBC: standard/extended IDs, classic/FD, Intel/Motorola, signed, float/double,
  factor/offset, choices, comments (single-line), cycle time, basic and
  extended multiplexing.
- Signals wider than 64 bits (for example 512-bit diagnostic NPdus) are kept in
  metadata but decode/encode returns them as absent; phase 2 can add a byte
  buffer value type.
- Multi-line `CM_` comments are not joined yet; the signal is still parsed.
- Encode follows cantools `strict=False`: all active signals must be supplied;
  unused/padding bits are set to 1.
- ARXML phase 2a: `bs_arxml_scan` returns ECU, channels, nodes, frame IDs,
  addressing/FD/length, direction and peer routing. It uses a small built-in
  start/end/text XML reader (`src/xml_reader.cpp`), not a DOM and not expat, so
  the same source builds on Linux and Windows without a third-party package.
- ARXML signal parse/compu is phase 2b; `bs_db_load_file` still returns
  `BS_E_UNSUPPORTED` for `.arxml`, and decode/encode remain on cantools.

## Differential test

```bash
BUSSPY_DB_BACKEND=native python tools/dbtest_diff.py --dbc path/to/file.dbc
```

Compares native metadata, decode values/types and encode bytes against
cantools 45.2.0. The sample SDB chassis DBC currently reports 0 mismatches
across 87 messages / 1082 signals / 1300 decode+encode vectors.

ARXML routing parity is checked by `tools/selftest.py` on the checked-in
`native/fixtures/mini.arxml`, and on the real 175 MB ADCU11 extract:
8 channels / 20 nodes / 581 frames, 0 metadata mismatches; native scan about
0.7 s versus about 4.0 s for the Python scanner.
