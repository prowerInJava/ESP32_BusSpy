# Linux 工作站：同步、构建、烧录、REA

本工程在 Windows 上编辑，**固件构建与烧录在 Linux 工作站完成**。
本文记录环境要求与日常命令；具体主机、账号与密码只保存在本地配置中，
不写入仓库。从零安装 ESP-IDF 的完整步骤见 [`ESP_IDF_SETUP.md`](ESP_IDF_SETUP.md)。

## 1. 工作站信息

| 项 | 值 |
|---|---|
| 主机 | `<user>@<workstation-host>`（见本地 `~/.busspy_sync.json`） |
| 系统 | Ubuntu 22.04 LTS，x86_64 |
| 工作目录 | `~/projects/ESP32_BusSpy`（由本仓库同步） |
| ESP-IDF | `~/esp/esp-idf`，**v6.1.1**，目标 `esp32s3` |
| Python | 3.10（ESP-IDF 自带 venv） |
| 串口 | 原生 USB：`/dev/ttyACM*`（VID `303a`）；板载 CH343P：VID `1a86`，可能枚举为 `ttyUSB*` 或 `ttyACM*`（本机实测为 `ttyACM1`，`cdc_acm` 驱动） |
| REA | `rea` 6.8.0（Node 24，经 nvm 加载） |
| Ghidra | `~/tools/ghidra_12.1.x` + JDK 21（路径按本机实际安装调整） |

> 注意：DESIGN.md 原写 ESP-IDF v5.3，实际工作站为 **v6.1.1**。
> 固件代码按 IDF 6.x 编写，不要再假设 5.x API。

## 2. 代码同步（Windows → Linux）

首次（需先配置 SSH 公钥免密）：

```bash
ssh <user>@<host> 'mkdir -p ~/projects/ESP32_BusSpy'
python tools/sync_linux.py --init
```

日常增量同步（比对大小 + mtime，保留远端 mtime）：

```bash
python tools/sync_linux.py            # 上传变更
python tools/sync_linux.py --dry-run  # 预览
python tools/sync_linux.py --delete   # 镜像，删除远端已不存在的文件
```

配置在 **`~/.busspy_sync.json`（不进仓库）**：

```json
{
  "host": "<host>",
  "username": "<user>",
  "key_filename": "~/.ssh/id_ed25519",
  "password": "<仅当免密失败时的回退>",
  "remote_root": "projects/ESP32_BusSpy"
}
```

排除项：`.git`、`__pycache__`、`.idea`、`build`、`log`、
`demo/backup/`（原始 flash 备份）、`*.pyc/*.asc`。
需要同步 `.git` 时，这是明确的设计取舍（减少 SFTP 小文件），
远端不保留提交历史；版本管理仍在 Windows 侧。

## 3. 构建与烧录

在工作站上：

```bash
cd ~/projects/ESP32_BusSpy
bash tools/build_firmware.sh              # 默认 firmware/ → build-idf/
bash tools/flash_firmware.sh              # 自动选原生 303a，其次 CH343P 1a86
bash tools/flash_firmware.sh /dev/ttyACM1 # 显式指定 CH343P 端口
```

构建和烧录默认共用 `firmware/build-idf/`，避免覆盖 `firmware/build/` 中的预置固件文件。
可通过 `BUSSPY_BUILD_DIR` 显式指定其他 IDF 构建目录。

构建 demo（而非产品固件）时显式指定目录：

```bash
BUSSPY_FIRMWARE_DIR="$PWD/demo/fireware" bash tools/build_firmware.sh
```

脚本会 `source ~/esp/esp-idf/export.sh`，并默认 `set-target esp32s3`。
烧录前会检查 USB vendor：只接受 **原生 USB（303a）** 和 **CH343P（1a86）**，
其他端口直接拒绝，避免把 USB-CAN 适配器等设备当成开发板。
CH343P 默认使用 460800；若出现串口数据错误，用 `BUSSPY_FLASH_BAUD=115200` 重试。
原生 USB 不受波特率影响。只有确认无误时才用 `BUSSPY_ALLOW_PORT=1` 覆盖。

**烧录铁律（来自 DESIGN.md）**：禁止 `idf.py erase-flash`。
Wi-Fi/设备配置在 NVS，升级必须保留 NVS 与分区布局。

一键「同步 + 构建」：

```bash
python tools/sync_linux.py && ssh <user>@<host> \
    'cd ~/projects/ESP32_BusSpy && bash tools/build_firmware.sh'
```

## 4. REA（二进制分析）环境

REA 需要 Node + Ghidra。非交互 shell 不会自动加载 nvm，REA 前先设置：

```bash
export NVM_DIR="$HOME/.nvm"; . "$NVM_DIR/nvm.sh"
export GHIDRA_INSTALL_DIR="$HOME/tools/ghidra_12.1.x"
export JAVA_HOME="$HOME/tools/jdk-21"
export PATH="$JAVA_HOME/bin:$PATH"

rea doctor                      # 期望 ghidra: healthy
rea analyze <binary> --format json
rea decompile <binary> --procedure <name> --format md
rea search <binary> --pattern <text> --format md
rea function <binary> --procedure <name> --format md
```

二进制分析产物放在本地临时目录（如 `<analysis-dir>/decomp/`），
不随仓库分发；结论已整理到 `docs/TOSUN_PARITY.md`。

若 `rea` 报 `env: node: No such file`，就是没加载 nvm。

## 5. 常见问题

| 现象 | 原因 / 处理 |
|---|---|
| `Permission denied` 打开串口 | `sudo usermod -aG dialout $USER` 后重新登录 |
| 烧录脚本报非 303a/1a86 vendor | 该端口是其他 USB 串口/CAN 适配器，不是 ESP32；让脚本自动选原生 303a 或 CH343P 1a86，或显式指定正确端口 |
| SFTP 绝对路径 `ENOENT` | 该账号 SFTP 根目录是家目录，使用相对路径（同步工具已处理） |
| `idf.py` 找不到 | 未 source `export.sh`；用构建脚本 |
| 构建需要下载组件 | 首次 `idf.py build` 会拉 `espressif/led_strip`，需网络；离线时放到 `managed_components/` |
| REA `missing_analysis_engine` | 未设 `GHIDRA_INSTALL_DIR` / `JAVA_HOME` |
| `idf6.1_py3.13_env not found` | 交互式 shell 被 pyenv/conda 切了 Python；设置 `IDF_PYTHON_ENV_PATH` 指向已装 venv，或直接用工程脚本 |
