# 上位机 App 构建、打包与部署

本文覆盖 Rust 版上位机（`busspy-app`）的构建、打包与部署。
Python 原版（PyInstaller onedir）的打包步骤已作废，不再使用 `tools/build_exe.py`。

## 版本号

上位机版本有两个必须同步的来源：

- 仓库根目录 `HOST_VERSION`
- `rust/crates/core/src/meta.rs` 的 `HOST_VERSION` 常量

`busspy-core` 的单测 `meta::tests::host_version_matches_repo_file` 会比对两处，只改一处会让核心单测失败。递增版本后跑：

```bash
cargo test -p busspy-core --lib
```

固件版本不属于这两个来源：它由设备在 `HELLO_ACK` 里上报，上位机不写死。

## 构建

### Windows

cargo 不在默认 PATH，用完整路径调用：

```powershell
& "$HOME\.cargo\bin\cargo.exe" build --release -p busspy-app
```

产物：`rust\target\release\busspy-app.exe`。

### Linux

Linux 工作站需要 sysroot 里的库（X11 / 字体等）：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export PKG_CONFIG_PATH="$HOME/busspy_sysroot/lib/pkgconfig"
export LIBRARY_PATH="$HOME/busspy_sysroot/lib"
cargo build --release -p busspy-app
```

产物：`rust/target/release/busspy-app`。

基线要求 `cargo build -p busspy-app` 零警告。

## 打包

包结构固定为顶层 `BusSpyTool/`，只放三个文件：

```text
BusSpyTool/
├── busspy-app        # Linux 可执行文件（Windows 为 busspy-app.exe）
├── HOST_VERSION
└── CHANGELOG.md
```

在仓库根目录执行：

```bash
VER=$(cat HOST_VERSION)
PLATFORM=linux-x86_64          # Windows 用 win-x86_64，二进制取 busspy-app.exe
BIN=rust/target/release/busspy-app

rm -rf release/host/stage
mkdir -p release/host/stage/BusSpyTool
cp "$BIN" HOST_VERSION CHANGELOG.md release/host/stage/BusSpyTool/
(cd release/host/stage && zip -r "../BusSpyTool-$VER-$PLATFORM.zip" BusSpyTool)
```

包名固定为 `release/host/BusSpyTool-<version>-<platform>.zip`。

上位机安装包只保留本地、不入库；固件包才入库（见 [`FIRMWARE_RELEASE.md`](FIRMWARE_RELEASE.md)）。

## 部署

### Linux 桌面

```bash
unzip -o release/host/BusSpyTool-<version>-linux-x86_64.zip -d ~/Desktop/
```

解压后 `~/Desktop/BusSpyTool/busspy-app` 即可运行。

旧版是 Python 打包版（`BusSpyTool` + `_internal/`）。整目录覆盖即可，`_internal/` 不再需要，可以直接删掉。

图形界面需要 X 会话环境，远端工作站的会话是 `:1`：

```bash
export DISPLAY=:1
export XAUTHORITY=/run/user/1000/gdm/Xauthority
export XDG_RUNTIME_DIR=/run/user/1000
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
~/Desktop/BusSpyTool/busspy-app
```

### Windows

解压到桌面后运行 `busspy-app.exe`。

## 与 Python 原版的差异

- 包体不含 Python 运行时，部署目录不再有 `_internal/`；
- 工程文件改为目录形态 + `dbcache/db*.json` 快照（version 3），Python 原版打开会告警，两版工程文件不能互操作；
- `settings.json` 字段与 Python 原版不互通：两版写同一个文件时互相读不懂对方字段，替换部署后建议删除旧 `settings.json` 让新版重建。
