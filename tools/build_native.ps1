# Build the native DBC core on Windows and copy the DLL into data/native/.
# Requires Visual Studio Build Tools (Desktop C++) and CMake on PATH.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Build = Join-Path $Root "native\build\win"
cmake -S (Join-Path $Root "native") -B $Build -G "Visual Studio 17 2022" -A x64
cmake --build $Build --config Release
$Out = Join-Path $Root "data\native\win-x86_64"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item (Join-Path $Build "Release\busspy_db.dll") $Out -Force
ctest --test-dir $Build -C Release --output-on-failure
