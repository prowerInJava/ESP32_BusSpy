# 上电自检与 Bootloader 说明

## 结论

**不需要为了 OLED 自检写自定义 bootloader。**

ESP32-S3 已经有两级启动链：

```text
ROM bootloader
  → ESP-IDF second-stage bootloader
    → BusSpy application
```

OLED、I2C、SPI、MCP2518FD 和 FreeRTOS 驱动都在应用层。把这些驱动塞进
bootloader 会让启动链复杂、占用 bootloader 空间，也不便于回滚。

因此自检放在 `app_main()` 启动阶段，bootloader 只负责加载应用。

## 什么时候才需要动 bootloader

只有以下需求才需要额外设计：

- OTA 升级；
- A/B 分区和失败回滚；
- factory 恢复分区；
- Secure Boot / Flash Encryption；
- 启动时选择不同应用。

这些应使用 ESP-IDF 的 OTA partition、`esp_ota_ops` 和 rollback，不是写一个
自定义 OLED bootloader。

当前分区表只有一个 app 分区：

```text
nvs / phy_init / factory(app)
```

如果后续要 OTA，再增加 `otadata` 和两个 OTA app 分区。

## 当前应用层自检

上电后 OLED（若已连接）依次显示；每个自检状态同时写入 UART0 串口日志：

```text
BusSpy
SELF TEST
NVS       OK
OLED      OK
MCP2518   WAIT / OK / NOT READY
CLOCK     OK / WARN
BUS       OK / WARN
USB       OK / WARN
RESULT    PASS
```

行为：

- `NVS`：NVS 初始化；
- `OLED`：I2C OLED 初始化；
- `MCP2518`：SPI/控制器/Normal 模式；5V 未到时重试；
- `CLOCK`：采样 MCP TBC 与 ESP timer，建立同步；
- `BUS`：读取 TEC/REC 错误状态，不发帧；
- `USB`：原生 USB CDC 启动状态，失败仍可用 UART0；
- `RESULT`：自检完成。

自检约 1 秒，不发送 CAN 帧，不影响总线。

## 自检失败策略

- MCP 5V 晚到：继续重试；
- 持续无 5V 且配网热点闲置：上电 2 分钟后，若配网热点没有客户端连接、且
  最后一个客户端已断开 30 秒，OLED 低亮度显示 `SLEEP / RESET/BOOT` 并进入
  deep sleep；有客户端连接时设备保持运行；
- USB CDC 不可用：UART0 BSTP 仍工作，记录 WARN；
- CLOCK/BUS WARN：继续启动，方便现场诊断；
- OLED 未连接或初始化失败：继续运行 headless，状态仍输出到 UART0 日志。

### 串口与 RGB 状态

产品固件不依赖 OLED 启动。串口会输出启动、自检和周期状态（MCP/CAN、
TDC、RX/TX/ERR、HOST）；UART0 与 BSTP 共用时会插入日志文本，主机端沿用
BSTP magic 重同步。

板载 GPIO48 WS2812 默认绿色表示 MCP2518FD 就绪、红色表示 MCP/总线故障，
洋红色表示探测帧连续无 ACK（单节点或对端未启动）；接收为蓝色，发送为
琥珀色，同时收发交替显示。`http://192.168.4.1/`
启动时先轮流显示红/绿/蓝/琥珀四种颜色一次。配置页面可设置路由器 Wi-Fi、指示灯
启用状态、亮度和活动灯间隔，设置保存于 NVS；关闭后重启仍保持关闭。
页面由开放的 `BusSpy-S3-<STA MAC 后 6 位>` 热点提供（无需热点密码）。
若 MCP/5V 未检测到，热点会保持可搜索两分钟；有客户端连接时设备保持运行，
最后一个客户端断开 30 秒后才进入深睡。按 RESET 或 BOOT 可再次唤醒。
进入深睡前会熄灭 RGB 指示灯（WS2812 会锁存最后颜色，休眠后不会自行熄灭）。

## 与 bootloader 的边界

| 功能 | 位置 |
|---|---|
| 上电 Logo / 自检 | application |
| CAN/MCP 测试 | application |
| 正常应用加载 | ESP-IDF bootloader |
| OTA / 回滚 | ESP-IDF bootloader + OTA partition |
| Secure Boot | bootloader/efuse |

## 串口文本命令

UART0 / CH343P 上除 BSTP 二进制协议外，还支持三个基础文本命令：

```text
help
stat
reset
```

示例：

```text
help
BusSpy serial console
  help  - this help
  stat  - device status
  reset - reboot the ESP32

stat
BusSpy 0.1.0
state=READY  host=DOWN
uptime=7978265 us
rx=0 tx=0 fail=0
cyc_slots=0 cyc_miss=0 p99=0 us
TEC=0 REC=0
clock_valid=1 offset=-186052 us drift=31 ppm clko=3994655 Hz

reset
resetting...
```

注意：

- 这些命令走 UART0 文本行；
- BSTP 二进制包仍使用同一个 UART，不会被文本命令替代；
- `reset` 会重启 ESP32，monitor 可能断开再重连；
- TDC 不在这三个基础命令里，`tdc off` 不是串口命令，TDC 通过上位机
  `CFG_SET`/GUI 配置。
- TDC 是 Transmitter Delay Compensation（发送延迟补偿），用于高数据
  速率下补偿收发器环路延迟；Off 表示不补偿，Auto/Manual 由上位机配置。
