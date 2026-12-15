# 固件版本与 GitHub Release

## 版本号

固件版本源文件：

```text
firmware/VERSION
```

当前：

```text
0.4.4
```

`firmware/CMakeLists.txt` 会把它写入 ESP-IDF 的 `PROJECT_VER`，因此：

- 启动日志显示 `App version: 0.4.4`；
- `HELLO_ACK` 携带版本字符串；
- 上位机显示的固件版本来自设备上报，不从上位机配置里猜。

固件版本与硬件版本独立递增。BusSpy 产品硬件版本格式为
`BSP-HW-MAJOR.MINOR.PATCH`，当前双路开发原型由固件上报为 `BSP-HW-0.2.0`；
首版产品 PCB 规划从 `BSP-HW-1.0.0` 开始，详见
[`DESIGN.md`](DESIGN.md)。

后续每个固件 Release 必须注明目标硬件 profile/版本及其 endpoint 清单。
当前 `GET_DEVICE_INFO`/`DEVICE_INFO` 已上报硬件版本、profile、固件版本、电源策略和逐端点
能力；双路 profile 的已装配端点为 0 和 3，单路 profile 仅端点 0。电源策略使用独立
TLV（tag 7）：`auto-sleep` 表示启用自动深睡，`no-sleep` 表示禁用自动深睡，硬件版本号
不因此改变。上位机使用协议版本、能力位和设备清单，不用固件语义版本号猜测端点或电源策略。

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

## 软件请求下载模式（0.3.1 起）

固件支持 `CTRL_DOWNLOAD(12)`：收到命令后回 ACK，清理 TinyUSB，置
`RTC_CNTL_FORCE_DOWNLOAD_BOOT` 并 `esp_restart()`，芯片进入 ROM 下载状态。
本板原生 USB 已用作双 CDC 应用口，软件重启后不会枚举成 `303a:1001`，因此不要
等待原生 USB 重新出现；应使用 **CH343P USB-UART 口** 烧录：

```bash
python -m BusSpyTool.cli download --usb /dev/ttyACM0
python -m esptool --chip esp32s3 -p <CH343P串口> -b 460800 \
  --before=no-reset --after=watchdog-reset write-flash @flash_args
```

`--after=watchdog-reset` 会通过 stub 触发真正的看门狗复位，烧完后自动回到应用。
`hard-reset` 依赖 RTS；本板 CH343P 可驱动自动下载，原生 USB-JTAG 的 RTS 不驱动
EN，不能依赖它恢复应用。

GUI 对应「设备 → 进入下载模式…」菜单。点击后原生 USB 会断开，改用 CH343P
烧录即可。首次烧录仍可手动按住 BOOT、点 RESET 进入下载模式。

## 固件变体

每个固件版本固定发布四个包，硬件 profile 与电源策略正交组合：

| 变体 | 硬件 | 端点 | 自动深睡 |
|---|---|---|---|
| `single-sleep` | `BSP-HW-0.1.0`，单 MCP2518FD | 0 | 开启 |
| `single-no-sleep` | `BSP-HW-0.1.0`，单 MCP2518FD | 0 | 关闭 |
| `dual-sleep` | `BSP-HW-0.2.0`，双 MCP2518FD | 0/3 | 开启 |
| `dual-no-sleep` | `BSP-HW-0.2.0`，双 MCP2518FD | 0/3 | 关闭 |

`no-sleep` 同时关闭“MCP 5V 缺失且热点闲置”和“全部通道 NO ACK 120 秒”
两条自动深睡路径，适合需要长期无人值守留在唤醒态的台架。它不会改变
NO ACK、OFFLINE、总线探针或控制器自动复位逻辑。

## 构建与打包

```bash
# 一次构建并打包全部四个变体
tools/package_firmware.sh

# 只构建一个变体
tools/build_firmware.sh --variant single-no-sleep

# 已有四个构建目录时，仅重新打包
tools/package_firmware.sh --no-build
```

输出：

```text
firmware/sdkconfig.<variant>
firmware/build/release/busspy-0.4.4-<variant>/
firmware/build/busspy-0.4.4-single-sleep.zip
firmware/build/busspy-0.4.4-single-no-sleep.zip
firmware/build/busspy-0.4.4-dual-sleep.zip
firmware/build/busspy-0.4.4-dual-no-sleep.zip
```

烧录时通过 `BUSSPY_VARIANT` 选择对应构建目录，例如：

```bash
BUSSPY_VARIANT=single-no-sleep tools/flash_firmware.sh /dev/ttyACM1
```

`firmware/build-idf-*`、独立 `sdkconfig.<variant>` 和解包目录均不提交；
只有 `firmware/build/busspy-*.zip` 允许进入版本库和 GitHub Release。

## 构建分支边界

- `developRD` 是唯一持续合入 `main` 的主线；
- `build/single-mcp` 与 `build/dual-mcp` 是长期固件构建分支，只承载对应
  硬件 profile 的构建/发布产物，**不得合入 `main`**；
- 构建分支从已验收的 `developRD` 提交创建，后续通过 rebase 或 cherry-pick
  同步主线源码，不反向合并构建分支。

构建分支可用 `BUSSPY_VARIANTS` 只生成本硬件 profile 的两个包：

```bash
# build/single-mcp
BUSSPY_VARIANTS="single-sleep single-no-sleep" tools/package_firmware.sh

# build/dual-mcp
BUSSPY_VARIANTS="dual-sleep dual-no-sleep" tools/package_firmware.sh
```

## GitHub Release 步骤

1. 修改 `firmware/VERSION`；
2. 在 Linux 上执行：

   ```bash
   tools/package_firmware.sh
   ```

3. 在 GitHub 创建 tag，例如 `firmware-v0.4.4`；
4. 新建 Release，上传：

   ```text
   firmware/build/busspy-0.4.4-single-sleep.zip
   firmware/build/busspy-0.4.4-single-no-sleep.zip
   firmware/build/busspy-0.4.4-dual-sleep.zip
   firmware/build/busspy-0.4.4-dual-no-sleep.zip
   ```

5. Release notes 至少写明：
   - 版本号与固件变体（single/dual、sleep/no-sleep）；
   - 目标硬件版本/profile 与已实现的 endpoint（已实现能力发现后同时核对设备上报）；
   - 支持的波特率/模式；
   - 已知限制；
   - 烧录偏移和校验和。

## 不要做的事

- 不要把 `firmware/build/` 整体提交到 git；
- 不要把 `.elf` 当 Release 的唯一资产；
- 不要用应用 USB CDC 烧录（必须用 CH343P）。
