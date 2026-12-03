# Native database core (DBC phase 1)

C++17 shared library used by the Python host through a C ABI (`ctypes`).

## Build

Linux:

```bash
tools/build_native.sh
```

Windows (requires Visual Studio Build Tools with Desktop C++ and CMake):

```powershell
tools\build_native.ps1
```

Artifacts are copied to `data/native/<platform>-x86_64/`. The Python host also
looks in `native/build/linux` and `native/build/win/Release`.

## Backend selection

```text
BUSSPY_DB_BACKEND=auto       # native for DBC when available, cantools fallback
BUSSPY_DB_BACKEND=native     # native for DBC, cantools fallback on load failure
BUSSPY_DB_BACKEND=cantools   # force the Python/cantools path
BUSSPY_NATIVE_LIB=/path/to/libbusspy_db.so
```

ARXML remains on the Python/cantools path in phase 1.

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
- ARXML signal parsing is phase 2; `bs_db_load_file` returns
  `BS_E_UNSUPPORTED` for `.arxml`.

## Differential test

```bash
BUSSPY_DB_BACKEND=native python tools/dbtest_diff.py --dbc path/to/file.dbc
```

Compares native metadata, decode values/types and encode bytes against
cantools 45.2.0. The sample SDB chassis DBC currently reports 0 mismatches
across 87 messages / 1082 signals / 1300 decode+encode vectors.
