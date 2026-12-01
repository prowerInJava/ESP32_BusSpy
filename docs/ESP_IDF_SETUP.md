# Linux 上配置 ESP-IDF（从零到可编译）

本文给出一台新的 Ubuntu 机器从零安装 **ESP-IDF v6.1.1** 的步骤，以及本工程
需要的串口权限、构建和烧录命令。当前工作站的实际情况见
[`LINUX_WORKSTATION.md`](LINUX_WORKSTATION.md)。

> **版本固定为 v6.1.1**。本工程已按 IDF 6.x 修复过 API（`esp_ip4addr_ntoa`、
> `led_strip` 3.x 等），不要用 5.x 的用法去套。

## 1. 系统依赖（Ubuntu 22.04）

```bash
sudo apt-get update
sudo apt-get install -y \
    git wget flex bison gperf \
    build-essential cmake ninja-build ccache \
    python3 python3-pip python3-venv \
    libffi-dev libssl-dev dfu-util libusb-1.0-0
```

- `python3` 需要 3.10 或更高；Ubuntu 22.04 自带 3.10。
- 安装目录约需 4–6 GB 磁盘空间；先确认：

```bash
df -h "$HOME"
```

## 2. 克隆 ESP-IDF v6.1.1

```bash
mkdir -p "$HOME/esp"
cd "$HOME/esp"

git clone -b v6.1.1 --recursive https://github.com/espressif/esp-idf.git
cd esp-idf
```

如果克隆时子模块没拉全：

```bash
git submodule update --init --recursive
```

## 3. 安装工具链（只装 esp32s3）

```bash
cd "$HOME/esp/esp-idf"
./install.sh esp32s3
```

它会下载 Xtensa 工具链、OpenOCD、Python 环境等，默认放在
`~/.espressif/`，不需要 sudo。首次安装需要网络，时间取决于网速。

安装完成后应存在：

```text
~/.espressif/tools/xtensa-esp-elf/...
~/.espressif/python_env/idf6.1_py3.10_env/
```

## 4. 加载环境

每个新终端都要执行一次：

```bash
. "$HOME/esp/esp-idf/export.sh"
```

验证：

```bash
idf.py --version
# 期望：ESP-IDF v6.1.1
```

方便起见可以在 `~/.bashrc` 加一个别名（可选）：

```bash
alias get_idf='. "$HOME/esp/esp-idf/export.sh"'
```

> 非交互脚本不会自动加载 `export.sh`；脚本里要显式 source，
> 本工程的 `tools/build_firmware.sh` / `tools/flash_firmware.sh` 已经处理。

### 4.1 每个终端都要 source 吗？

**是，新开的终端、SSH 会话、tmux 窗口都要重新 source 一次。**
`export.sh` 只修改**当前 shell 进程**的环境变量（`IDF_PATH`、工具链 `PATH`、
`IDF_PYTHON_ENV_PATH` 等），不会写进系统。它的子进程会继承，但新 shell 不会。

注意要 **source**，不是直接执行：

```bash
. "$HOME/esp/esp-idf/export.sh"     # 正确：影响当前 shell
"$HOME/esp/esp-idf/export.sh"       # 错误：在子进程里执行，退出后环境丢失
```

减少重复 source 的办法：

| 方式 | 做法 | 说明 |
|---|---|---|
| 用工程脚本（推荐） | `bash tools/build_firmware.sh` / `bash tools/flash_firmware.sh` | 脚本内部已经 source，不需要手动 |
| 别名 | `alias get_idf='. "$HOME/esp/esp-idf/export.sh"'` | 每个终端执行一次 `get_idf` |
| 自动加载 | 在 `~/.bashrc` 末尾 source | 每个终端启动都加载，慢一点；同时用多个 IDF 版本时容易串环境 |
| 包装命令 | 在 `~/.local/bin/idf` 里 source 后 `exec idf.py "$@"` | 任意目录都能用 `idf build`，每次调用多几百毫秒 |
| VS Code | 用 ESP-IDF 扩展的终端 | 扩展会注入环境 |

> 不建议 `sudo idf.py ...`：sudo 会丢弃当前环境；烧录只需要 `dialout` 组权限，
> 不需要 root。

### 4.2 pyenv/conda 切换了 python3，报 `idf..._py3.13_env not found`

`export.sh` 会根据当前 `python3` 的版本去找 `idf<版本>_py<主>.<次>_env`。
如果登录 shell 被 pyenv/conda 切到别的 Python（例如 3.13），而 ESP-IDF
是用 3.10 安装的，就会报：

```text
ERROR: ESP-IDF Python virtual environment ".../idf6.1_py3.13_env/bin/python" not found
```

不需要重装 IDF；显式指定已安装的 venv 即可：

```bash
export IDF_PYTHON_ENV_PATH="$HOME/.espressif/python_env/idf6.1_py3.10_env"
. "$HOME/esp/esp-idf/export.sh"
idf.py --version
```

确认当前 Python 和 IDF 版本：

```bash
python -V          # 期望 3.10.x（被 IDF venv 接管）
idf.py --version   # 期望 ESP-IDF v6.1.1
```

本工程的 `tools/build_firmware.sh` / `tools/flash_firmware.sh` 已经会自动
选择 `~/.espressif/python_env/idf*_py*_env`，所以即使当前 shell 是 pyenv
3.13，直接用工程脚本也不会触发这个错误。

## 5. 串口权限

把当前用户加入 `dialout` 组：

```bash
sudo usermod -aG dialout "$USER"
```

然后**重新登录**（或重启）使组权限生效。检查：

```bash
id
# 输出里应有 dialout
```

本板的两个 USB 口：

| 口 | 芯片 | Linux 设备 | VID |
|---|---|---|---|
| `COM` | CH343P USB-UART | `/dev/ttyUSB*` 或 `/dev/ttyACM*`（`cdc_acm` 时） | `1a86` |
| `USB` | ESP32-S3 原生 USB | `/dev/ttyACM*` | `303a` |

用以下命令确认，不要按“左/右”猜：

```bash
lsusb | grep -E "1a86|303a|10c4"
ls -l /dev/ttyACM* /dev/ttyUSB* 2>/dev/null
ls -l /dev/serial/by-id/
```

> 如果 CH343P 被 ModemManager 反复探测导致断连，可临时停掉：
> `sudo systemctl stop ModemManager`。这是工作站级改动，按需使用。

## 6. 构建与烧录

以诊断固件为例：

```bash
cd ~/projects/ESP32_BusSpy/demo/gpio_scan_firmware

# 首次或没有 sdkconfig 时执行
[ -f sdkconfig ] || idf.py set-target esp32s3

idf.py build
idf.py -p /dev/ttyACM1 -b 460800 flash monitor
```

OLED demo：

```bash
cd ~/projects/ESP32_BusSpy/demo/fireware
[ -f sdkconfig ] || idf.py set-target esp32s3
idf.py build
idf.py -p /dev/ttyACM1 -b 460800 flash monitor
```

也可以使用工程脚本：

```bash
bash tools/build_firmware.sh
bash tools/flash_firmware.sh
```

`flash_firmware.sh` 会按 USB VID 自动选口：

- `303a` 原生 USB：不额外设置波特率；
- `1a86` CH343P：默认 460800，可用 `BUSSPY_FLASH_BAUD=115200` 降速。

## 7. 烧录规则

- **不要执行 `idf.py erase-flash`**：NVS 保存 Wi-Fi/设备配置。
- `idf.py flash` 会写 bootloader、分区表、OTA 初始数据和 app；
  本工程 `partitions.csv` 与原厂布局一致，NVS 不会被清。
- 只有明确要恢复原厂整片镜像时，才用：

```bash
python -m esptool --chip esp32s3 -p /dev/ttyACM1 -b 460800 \
    write-flash 0x0 \
    demo/backup/ESP32-S3-original-flash-<date>.bin
```

整片写入 `0x0` 会覆盖 app、分区表、NVS 和 OTA 数据；这不是日常升级方式。

## 8. 常见问题

| 现象 | 处理 |
|---|---|
| `idf.py: command not found` | 没 source `export.sh`；执行 `. ~/esp/esp-idf/export.sh` |
| `cmake`/`ninja` 版本报错 | 按第 1 节安装 `cmake ninja-build`，不要用 pip 装 cmake |
| 安装工具链失败 | 检查网络/代理；可重跑 `./install.sh esp32s3` |
| `Permission denied: /dev/ttyACM*` | 加入 `dialout` 并重新登录 |
| 烧录时串口断开 | 换数据线/短 USB 线；必要时 `BUSSPY_FLASH_BAUD=115200` |
| `set-target` 后配置全变 | `set-target` 会重建 `sdkconfig`，切换目标时注意 |
| 构建需要下载组件 | 首次 `idf.py build` 会拉 `espressif/led_strip`，需网络 |

## 9. 当前工作站实际状态

| 项 | 值 |
|---|---|
| ESP-IDF | `~/esp/esp-idf`，v6.1.1（`git describe` = `v6.1.1`） |
| 工具链 | `~/.espressif/tools/`（xtensa-esp-elf、openocd 等） |
| Python 环境 | `~/.espressif/python_env/idf6.1_py3.10_env` |
| 目标 | `esp32s3` |
| 板子 | ESP32-S3 N16R8，16 MB Flash + 8 MB PSRAM，40 MHz 晶振 |
| 串口 | CH343P 实测为 `/dev/ttyACM1`（VID `1a86:55d3`，`cdc_acm`） |
