# ESP32-BusSpyTool

ESP32-S3 + CAN 控制器构建的多总线分析与仿真工具，**仿 CANoe / TSMaster**。

**最终产品目标**：3 路独立 CAN2.0B + 2 路独立 CAN-FD + W5500 以太网；两路 CAN-FD 目标数据段速率最高 8 Mbps（典型负载，待定义验收负载）。**双路 CAN-FD 软件适配已完成**，端点 0/3 分别对应两路 MCP2518FD；另外 3 路 CAN2.0B 与 W5500 的软件通道和 GPIO/SPI 资源已按完整产品预留，见 `docs/HARDWARE_PINOUT.md`。固件、上位机、BSTP 与时钟映射已完成构建和本机回归；外部总线长时验收仍待完成。

> **当前是独立工具**，不依赖任何专用测试框架。

详细设计见 [`docs/DESIGN.md`](docs/DESIGN.md)。

代码导读（中文）：

- 固件：[`docs/FIRMWARE_CODE_GUIDE_CN.md`](docs/FIRMWARE_CODE_GUIDE_CN.md)
- 上位机：[`docs/HOST_CODE_GUIDE_CN.md`](docs/HOST_CODE_GUIDE_CN.md)
- 测试报告与 evidence 截图：**仅本地保留，不入库**（含真实信号名与信号定义截图）；
  历次版本变更见 [`CHANGELOG.md`](CHANGELOG.md)
- 0.3.1 完整测试计划（历史归档）：[`docs/TEST_PLAN_0.3.1.md`](docs/TEST_PLAN_0.3.1.md)
- MCP 时钟参考接线：[`docs/CLOCK_SYNC_WIRING.md`](docs/CLOCK_SYNC_WIRING.md)
- 双路 CAN-FD 时钟同步设计：[`docs/CLOCK_SYNC_DUAL_CAN.md`](docs/CLOCK_SYNC_DUAL_CAN.md)
- 上电自检与 Bootloader 说明：[`docs/BOOT_SELFTEST.md`](docs/BOOT_SELFTEST.md)
- 固件版本与 Release：[`docs/FIRMWARE_RELEASE.md`](docs/FIRMWARE_RELEASE.md)
- 手工用例表：[`docs/MANUAL_TEST_CASES.md`](docs/MANUAL_TEST_CASES.md)

## 当前状态

| 部分 | 状态 |
|---|---|
| 上位机（GUI + CLI） | ✅ 可用，Windows / Linux 双平台实测通过 |
| BSTP 协议 / 传输层 / 数据库 | ✅ 已实现；以目标 commit 的回归结果为准 |
| 模拟设备 | ✅ 可用，**无硬件也能完整演示** |
| 信号收发 / E2E | ✅ 发送页支持按 DBC/ARXML 报文编辑信号、编码为原始帧；E2E 从 ARXML `END-TO-END-PROTECTION-SET` 自动解析，旧式 G 与标准 Profile 1/2/4/5/6/7/11/22 的 TX Protect/RX Check 已接入，含 `Fault=crc/counter` 注入、counter 连续性检查与参考向量；固件周期槽支持 P01/P11 pre-TX。详见 [`docs/E2E_PROFILES.md`](docs/E2E_PROFILES.md) |
| ESP32 固件 | 🧪 双 MCP2518FD 软件适配完成，固件 `0.7.0` 提供 single/dual × sleep/no-sleep 四个构建变体；双路内部 Loopback、端点 0/3、独立状态和 `clock_valid=True` 已验证。0.7.0 内部回环实测（硬件过滤挡掉自收帧，各 20 s）：单槽 1 ms ep0 / ep3 miss 0（p99 667 / 523 µs），1 ms + 4×100 ms 丢帧 0.056% / 0.009%（判据 ≤ 0.1%），单槽 500 µs 交付率 0.67 只记录。外部总线最近一次实测为 0.6.0（同星 TC1034 对端，500 kbps 仲裁 / 2 Mbps 数据）：单槽 1 ms、2 ms 零丢帧，1 ms + 4×100 ms 掉槽 20 / 20800；0.7.0 尚未在外部总线重测，长时验收仍待完成 |
| 多路 CAN / W5500 | ⏳ 双路 CAN-FD 的固件、上位机和协议适配完成，同星基础收发通过；另外 3 路 CAN2.0B、W5500 固件、并发负载与双路硬件长时验收仍未完成 |
| ASC/BLF 录制 | ⏳ Trace 可导出 CSV / BLF，外部 ASC / BLF 可导入回放；实时 ASC 录制尚未实现 |
| 构建/烧录环境 | Linux 工作站见 [`docs/LINUX_WORKSTATION.md`](docs/LINUX_WORKSTATION.md)；macOS 使用 [`docs/MACOS_BUILD_FLASH.md`](docs/MACOS_BUILD_FLASH.md)，支持 ESP-IDF v6.1.1 |
| 能力基线（对齐同星 CAN-FD） | 📋 [`docs/TOSUN_PARITY.md`](docs/TOSUN_PARITY.md)，含 IniMap 反编译结论与分阶段验收 |
| P0 测试计划（单路 CAN-FD） | 📋 [`docs/P0_TEST_PLAN.md`](docs/P0_TEST_PLAN.md)，内部回环 / ZQWL 对端 / 5–8 Mbps 分级；对端工具 `tools/zqwl_peer.py` |

上位机与固件版本分开管理；固件版本由 `firmware/VERSION` 定义（当前 `0.7.0`），上位机版本由
根目录 `HOST_VERSION` 定义（当前 `1.3.0.5`，变更见 [`CHANGELOG.md`](CHANGELOG.md)）；
当前开发原型硬件支持 `BSP-HW-0.1.0`（单路，端点 0）和 `BSP-HW-0.2.0`（双路，端点 0/3），由设备在 `DEVICE_INFO` 中上报。

## Wi-Fi 射频（默认关闭）

设备 Wi-Fi 默认关闭。需要网页配置时打开「设备 → Wi-Fi 设置…」，里面有射频
开关和 2–20 dBm 功率滑动条；开关关闭时滑动条不可用。也可以走 CLI：

```bash
python -m BusSpyTool.cli wifi --usb /dev/ttyACM0 --on      # 开启
python -m BusSpyTool.cli wifi --usb /dev/ttyACM0 --off     # 关闭（默认）
python -m BusSpyTool.cli wifi --usb /dev/ttyACM0 --power 8 # 最大 8 dBm
```

软件请求进入 ROM 下载模式（原生 USB 会断开，但本板不会枚举成 `303a:1001`）：

```bash
python -m BusSpyTool.cli download --usb /dev/ttyACM0
```

本板应通过 **CH343P USB-UART 口** 烧录；`--after=watchdog-reset` 会在烧完后自动回到应用：

```bash
esptool --chip esp32s3 --port <CH343P串口> --before no-reset \
  --after watchdog-reset write-flash @firmware/build/flash_args
```

开启前界面会弹出 CAN 干扰警告：实测本板 Wi-Fi 打开时 2.4 GHz 射频会完全压制
CAN 总线（设备 NO ACK、对端 0 帧），关闭后立即恢复。做总线测试或正式验收前
必须关闭 Wi-Fi；功率可在 2–20 dBm 之间调整，默认 2 dBm。

OLED 右上角显示 Wi-Fi 图标：关闭时为扇形 + 斜杠；开启后按当前发射功率显示
1–4 格（2–7 dBm 1 格、8–13 2 格、14–19 3 格、20 4 格）。最小 2 dBm 是
ESP-IDF `esp_wifi_set_max_tx_power()` 的硬件下限（单位 0.25 dBm，范围 8–84
即 2–20 dBm），1 dBm 会被拒绝。

## 启动、工程与界面状态

- 启动默认进入 **raw 模式**，不自动加载上次工程；上次工程路径保留在
  `工程 → 打开上次工程`，点击后才加载 ARXML/DBC。
- 保存工程时会询问“下次启动时自动打开此工程？”，默认否；选择是才在
  下次启动自动加载。
- 左侧“节点”列表按角色着色：绿色模拟、黄色监视、无色忽略；双击节点在三者间
  循环切换，双击数据库根节点重新打开「通道映射 / 模拟节点」。
- 主窗口底部有常驻日志框，通道切换、节点切换、连接和加载都会直接显示，
  不需要切到“日志”页。
- 加载 ARXML 后，逻辑通道名和模拟节点显示在数据库根节点前面；长文件名
  自动截断，鼠标悬停显示完整名称。

## 信号收发 / E2E 快速流程

1. 加载 ARXML/DBC，在「通道映射 / 模拟节点」对话框把 ARXML 通道映射到硬件端点，并勾选要模拟的节点；
2. `信号` 页默认不铺开数据库信号；用“添加信号…”精确选择，或从当前 ARXML 通道的 RX 报文选择需要监视的信号；
3. `发送` 页选择 `ARXML 通道`，再选择物理端点 **CAN-FD 1（0）** 或 **CAN-FD 2（3）**；已有报文和发送项保留各自绑定的物理通道；
4. 点 `从数据库选…` 选择报文，再点 `信号编辑…` 修改信号物理值；
5. ARXML 的 `END-TO-END-PROTECTION-SET` 会自动解析为 E2E 组；
   旧 `*.py` 生成类仅作为兼容数据源保留；
6. E2E 帧周期发送时由上位机按帧更新 counter/CRC；非 E2E 帧仍由固件
   `CYC_SET` 调度。

注意：双路 CAN-FD 适配使用物理端点 0 和 3；ARXML 的 ZCU/Chassis/Safety 等逻辑通道必须经「数据库 → 通道映射…」显式绑定到某个物理端点，一个端点只能映射一个通道，未映射的通道不解码、报文仍可在发送页手动发送。逻辑 channel 与物理 endpoint 是两种身份，不可互相替代。

## 快速开始（不需要任何硬件）

在可导入 `BusSpyTool` 包的目录下：

```bash
# pip install ttkbootstrap cantools pyserial
python3 -m venv .venv
source .venv/bin/activate
python -m pip install -r requirements.txt

python -m BusSpyTool.tools.selftest          # core 自测
python -m BusSpyTool.tools.uitest --seconds 8 # UI 冒烟，自动连模拟设备
python -m BusSpyTool.app                      # 开界面，连接方式选「模拟设备」
```

加载你有权限使用的 DBC 看完整效果：

```bash
python -m BusSpyTool.tools.uitest --seconds 10 --tab 1 --autograph 6 \
    --dbc "/path/to/your/sanitized-test.dbc"
```

`--autograph` 会自动往波形页加曲线，`--shot out.png` 可截图。

## 上位机可执行文件

Rust 版上位机 `busspy-app`，构建、打包与部署步骤见 [`docs/HOST_RELEASE.md`](docs/HOST_RELEASE.md)。

```bash
cargo build --release -p busspy-app
```

产物 `rust/target/release/busspy-app`（Windows 为 `busspy-app.exe`），
包名 `release/host/BusSpyTool-<version>-<platform>.zip`，版本来自 `HOST_VERSION`。
Python 原版（PyInstaller onedir）的打包步骤已作废。

## 界面

| 页签 | 内容 |
|---|---|
| **Trace** | 实时帧流。固定模式按物理通道/ID/IDE 聚合，滚动模式看时序细节；显示 CAN/CAN-FD、BRS/ESI 和方向。行可展开看信号解码 |
| **波形** | 信号曲线，Canvas 自绘。阶梯渲染、各自缩放 / 共用 Y 轴、游标、时间窗口 1s–5min |
| **发送** | 单帧与周期发送。**周期发送下发到固件本地调度**，不是 PC 定时器 |
| **信号** | 只显示主动选择的信号，按被监视报文解码 |
| **统计** | 设备侧（固件 STAT）与上位机侧计数**分开显示** —— 两边对不上就是链路丢包 |
| **以太网** | 裸 UDP / SOME/IP（界面先行，待固件） |
| **日志** | 程序日志 |

DBC 解析/编解码已有可选 C++ 原生后端（`native/`，C ABI + ctypes）；Windows
需要 VS Build Tools，Linux 用 `tools/build_native.sh`，macOS 用
`tools/build_native_macos.sh`（构建当前机器架构）。没有原生库时自动回退
cantools。ARXML 的通道/节点/路由元数据已走原生 C++（Phase 2a），信号解析
和编解码仍用 cantools；Phase 2b 再原生化信号树。

ARXML 额外支持通道映射与模拟节点选择：加载后在「通道映射 / 模拟节点」对话框把
`ZCU_CANFD1` / `ChassisCANFD1` / `SafetyCANFD13` 等通道映射到硬件端点，再勾选要模拟的
ECU；一个端点只能映射一个通道，未映射的通道不解码但仍可手动发送。发送面板只列当前
模拟节点的 TX 报文；Trace 解码匹配已映射通道的报文，信号页和波形页只处理用户主动
加入的监视项。加载大 ARXML 时显示进度条；解析结果按数据库内容缓存到本机
`<可写目录>/dbcache/`，缓存键含上位机版本与解析结构版本，结构变化后自动失效。

## 命令行（无界面，可在无 X 的机器上跑）

```bash
python -m BusSpyTool.cli ports                       # 列出串口
python -m BusSpyTool.cli monitor --usb COM5           # 实时帧流（默认全部端点）
python -m BusSpyTool.cli monitor --usb COM5 --channel 3 # 只看 CAN-FD 2
python -m BusSpyTool.cli send --usb COM5 --chn 0 --id 123 --fd --data "00 11 22"
python -m BusSpyTool.cli cyc  --usb COM5 --chn 3 --id 123 --period 10
python -m BusSpyTool.cli stat --usb COM5 --channel 0
python -m BusSpyTool.cli bus --usb COM5 off --channel 3
```

`cli.py` 只 import `core`，**不 import `ui`** —— 无 X 的机器上 import tkinter 会失败。

## 目录

```
BusSpyTool/
├── app.py            GUI 入口（无参开界面，带参转 cli）
├── cli.py            命令行入口
├── paths.py          路径解析唯一出口（含 PyInstaller _MEIPASS）
├── config/           元信息
├── core/             业务核心，不碰界面
│   ├── bstp.py       BSTP v1 协议编解码
│   ├── transport.py  USB CDC / UDP 传输层
│   ├── device.py     设备会话
│   ├── mock.py       模拟设备
│   ├── database.py   DBC / ARXML 运行时加载（cantools）
│   └── tracebuf.py   环形缓冲 + 按 ID 聚合
├── ui/               界面层，只调 core
├── utils/            日志
├── tools/            selftest / uitest
└── docs/DESIGN.md    设计方案
```

依赖方向单向：`ui -> core -> config/utils`。

## 硬件产品架构与当前器件边界

产品系统架构按 3 路独立 CAN2.0B、2 路独立 CAN-FD 和 W5500 规划。当前双路 CAN-FD 已按端点 0/3 完成固件、上位机和协议适配，同星基础收发通过；外部总线长时验收仍待完成。产品 GPIO/SPI 预留方案已列出，并保持当前 CAN-FD 1 引脚不变；PCB 定版前仍须核对 2025-V1.4 板级资料并完成接口/供电及并发吞吐验证。

| 件 | 型号 | 备注 |
|---|---|---|
| 主控 | ESP32-S3 N16R8（当前评估对象） | **Octal PSRAM 在芯片层面占用 GPIO 33–37**（模块仅引出 35–37）；仅 1 个 TWAI 和 2 个通用 SPI 主机，五路全负载能力待验证 |
| CAN-FD | 最终目标 2 路；双路适配完成 | 两路均为 MCP2518FD，端点 0/3；同星基础收发通过，长时验收待验证 |
| CAN 2.0B | 最终目标 3 路 | 1 路计划用内置 TWAI，另外 2 路需外部控制器；通道 ID 已预留，驱动未实现 |
| 以太网 | W5500 | **专用于被测网络**（接被测 ECU），不接上位机 |
| 显示 | 0.96 英寸 I2C OLED | I2C 预留 GPIO 8/7；可与模式控制 GPIO 扩展器共总线；控制器版本以实物核对 |
| 供电/隔离 | USB-C 5 V；非隔离 | CAN 总线与设备地共地；每路保护、终端和电源预算需产品级设计 |

各通道固定 ID、固件接口与未决硬件风险见 [`docs/HARDWARE_PINOUT.md`](docs/HARDWARE_PINOUT.md)。当前两路 CAN-FD 使用 BSTP v1 端点 ID 0 和 3；ID 1/2 仍保留给 CAN2.0B，ID 4/5 预留。上位机连接计划走 **USB CDC**，ESP32-S3 原生 USB OTG 为 Full-Speed（12 Mbps），五路总线的无损实时上传能力尚未验证。

## 依赖

```
ttkbootstrap>=1.10.1    界面
cantools>=45.0          DBC / ARXML 解析
pyserial>=3.5           USB CDC
Pillow                  图标（ttkbootstrap 依赖）
```

缺 `cantools` 时退化为纯 raw 模式（Trace 只显示 hex），缺 `pyserial` 时只能走 UDP。
