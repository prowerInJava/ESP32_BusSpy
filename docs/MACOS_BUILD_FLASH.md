# macOS 构建与烧录

工程脚本按操作系统选择 IDF 环境：

- macOS 默认使用 `/Users/<user>/Applications/.espressif/v6.1.1/esp-idf`。
- 如果安装器生成 `~/.espressif/tools/activate_idf_v6.1.1.sh`，脚本会优先 source
  该 Espressif Installation Manager 激活器，以使用正确的工具目录和 Python venv。
- Linux 仍默认使用 `~/esp/esp-idf` 和标准 `export.sh`。
- 两个系统均可用 `IDF_PATH=/path/to/esp-idf` 覆盖默认路径。

你也可以在终端显式 source EIM 环境：

```bash
. "$HOME/.espressif/tools/activate_idf_v6.1.1.sh"
idf.py --version
```

预期版本为 `ESP-IDF v6.1.1`。项目脚本会自行激活环境，无需手动 source。

## 构建

在仓库根目录执行：

```bash
tools/build_firmware.sh
```

默认构建 `firmware/` 产品固件。指定其他 IDF 路径：

```bash
IDF_PATH="$HOME/path/to/esp-idf" tools/build_firmware.sh
```

脚本默认使用 `firmware/build-idf/`，以保留 `firmware/build/` 中的预置固件文件。
构建和烧录会共用此目录。也可通过 `BUSSPY_BUILD_DIR=/path/to/build` 指定构建目录。

## 烧录

macOS 串口设备名称通常是 `/dev/cu.*`。先列出设备：

```bash
ls /dev/cu.*
```

选择开发板对应的端口，通常原生 USB 为 `cu.usbmodem*`，USB-UART 桥接器
可能是 `cu.wchusbserial*` 或 `cu.usbserial*`，然后显式传给脚本：

```bash
tools/flash_firmware.sh /dev/cu.usbmodemXXXX
```

脚本使用 IDF Python 环境中的 pyserial 校验 USB VID：只接受 Espressif
`303a` 或 CH343P `1a86`。如果确认端口无 USB VID 信息且确为开发板，可显式
设置 `BUSSPY_ALLOW_PORT=1` 覆盖保护。传 `BUSSPY_NO_MONITOR=1` 可在烧录后退出，
否则脚本会接着打开串口 monitor。

**不要执行 `idf.py erase-flash`。** 常规 `flash` 保留 NVS 配置。

烧录失败时可降低 CH343P 波特率：

```bash
BUSSPY_FLASH_BAUD=115200 tools/flash_firmware.sh /dev/cu.wchusbserialXXXX
```

原生 USB 不设置波特率。
