# 固件版本与 GitHub Release

## 版本号

固件版本源文件：

```text
firmware/VERSION
```

当前：

```text
0.3.2
```

`firmware/CMakeLists.txt` 会把它写入 ESP-IDF 的 `PROJECT_VER`，因此：

- 启动日志显示 `App version: 0.3.2`；
- `HELLO_ACK` 携带版本字符串；
- 上位机显示的固件版本来自设备上报，不从上位机配置里猜。

固件版本与硬件版本独立递增。BusSpy 产品硬件版本格式为
`BSP-HW-MAJOR.MINOR.PATCH`，当前开发原型按文档标识为 `BSP-HW-0.1.0`；
首版产品 PCB 规划从 `BSP-HW-1.0.0` 开始，详见
[`DESIGN.md`](DESIGN.md)。

后续每个固件 Release 必须注明目标硬件 profile/版本及其 endpoint 清单。
硬件能力发现协议实现后，设备应上报实际 profile 和已装配端点；在此之前，
发布说明按构建配置声明支持的 profile，不能把预留 endpoint 描述为已支持。
上位机功能检测应使用协议版本/能力位/设备清单，不用固件语义版本号猜测端点；
当前 `HELLO_ACK` 尚未携带硬件端点清单，多路能力适配未生效。

## Wi-Fi 射频策略（0.3.1 起）

- Wi-Fi 射频**默认关闭**；NVS 保存开关与最大发射功率（2–20 dBm，默认 2）。
- BSTP 控制命令：`CTRL_WIFI_ON(8)`、`CTRL_WIFI_OFF(9)`、
  `CTRL_WIFI_POWER(11)`（payload `arg` 为 dBm）。
- `STAT.wifi_up` 真实反映射频状态，payload[73] 为当前最大功率（dBm）。
- 上位机「设备 → Wi-Fi 射频」提供开关和功率设置；开启前弹出 CAN 干扰警告。
- 2026-12-10 实测：Wi-Fi 开启时 2.4 GHz 射频完全压制 CAN（NO ACK、对端
  0 帧）；关闭后同接线立即恢复。做 CAN 验收前必须关闭 Wi-Fi。
- OLED 右上角显示 Wi-Fi 状态：关闭时画扇形 + 斜杠，开启时按当前发射功率
  画 1–4 格（2–7 dBm 1 格、8–13 2 格、14–19 3 格、20 4 格）。
- 2 dBm 是 ESP-IDF `esp_wifi_set_max_tx_power()` 的下限（单位 0.25 dBm，
  范围 8–84 即 2–20 dBm）；1 dBm 会返回参数错误。

## 免按键烧录（0.3.1 起）

固件支持 `CTRL_DOWNLOAD(12)`：收到命令后回 ACK，置
`RTC_CNTL_FORCE_DOWNLOAD_BOOT` 并 `esp_restart()`，芯片重启进入 ROM
USB-Serial-JTAG 下载模式。之后直接用 esptool/`idf.py flash` 烧录，不需要
按住 BOOT：

```bash
python -m BusSpyTool.cli download --usb /dev/ttyACM0
# 设备重新枚举为 303a:0009 后（端口号以 udevadm/lsusb 为准）
python -m esptool --chip esp32s3 -p /dev/ttyACM0 -b 460800 \
  --before=no-reset --after=watchdog-reset write-flash @flash_args
```

`--after=watchdog-reset` 会通过 stub 触发真正的看门狗复位；`hard-reset`
依赖 RTS，而本板 USB-JTAG 的 RTS 不驱动 EN，会停在 ROM 下载模式。

GUI 对应「设备 → 进入下载模式…」菜单。首次启用该命令仍需手动 BOOT 烧一次。

## 构建与打包

```bash
tools/build_firmware.sh
tools/package_firmware.sh
```

输出：

```text
firmware/build/busspy.bin
firmware/build/busspy.elf
firmware/build/bootloader/bootloader.bin
firmware/build/partition_table/partition-table.bin
firmware/build/ota_data_initial.bin

firmware/build/release/busspy-0.3.2/
firmware/build/busspy-0.3.2.zip
```

`firmware/build/` 不提交到源码仓库；`tools/package_firmware.sh` 生成 zip 后，
在 GitHub Release 里作为 **Release Asset** 上传。

## GitHub Release 步骤

1. 修改 `firmware/VERSION`；
2. 在 Linux 上执行：

   ```bash
   tools/package_firmware.sh
   ```

3. 在 GitHub 创建 tag，例如 `firmware-v0.3.2`；
4. 新建 Release，上传：

   ```text
   firmware/build/busspy-0.3.2.zip
   ```

5. Release notes 至少写明：
   - 版本号；
   - 目标硬件版本/profile 与已实现的 endpoint（已实现能力发现后同时核对设备上报）；
   - 支持的波特率/模式；
   - 已知限制；
   - 烧录偏移和校验和。

## 不要做的事

- 不要把 `firmware/build/` 整体提交到 git；
- 不要把 `.elf` 当 Release 的唯一资产；
- 不要用应用 USB CDC 烧录（必须用 CH343P）。
