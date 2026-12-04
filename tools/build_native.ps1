# Build the native DBC/ARXML core on Windows and copy the DLL into
# data/native/. Requires Visual Studio Build Tools (Desktop C++). The CMake
# bundled with Visual Studio is used when CMake is not already on PATH.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Build = Join-Path $Root "native\build\win"

$cmake = (Get-Command cmake -ErrorAction SilentlyContinue).Source
if (-not $cmake) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($vs) {
            $cmakeRoot = Join-Path $vs "Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin"
            $candidate = Join-Path $cmakeRoot "cmake.exe"
            if (Test-Path $candidate) {
                $cmake = $candidate
                $env:Path = "$cmakeRoot;$env:Path"
            }
        }
    }
}
if (-not $cmake) {
    throw "CMake not found. Install Visual Studio Build Tools with the CMake component."
}

& $cmake -S (Join-Path $Root "native") -B $Build -G "Visual Studio 17 2022" -A x64
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& $cmake --build $Build --config Release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Out = Join-Path $Root "data\native\win-x86_64"
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item (Join-Path $Build "Release\busspy_db.dll") $Out -Force

$ctestRoot = Split-Path -Parent $cmake
& (Join-Path $ctestRoot "ctest.exe") --test-dir $Build -C Release --output-on-failure
exit $LASTEXITCODE
