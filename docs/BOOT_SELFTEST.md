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

上电后 OLED 依次显示：

```text
BusSpy
SELF TEST
NVS       OK
OLED      OK
MCP2518   WAIT / OK / CHECK 5V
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
- 30 秒仍无 5V：OLED 低亮度 `SLEEP / RESET/BOOT`，进入 deep sleep；
- USB CDC 不可用：UART0 BSTP 仍工作，记录 WARN；
- CLOCK/BUS WARN：继续启动，方便现场诊断；
- OLED 本身失败：无法显示，只能看 UART0 日志。

## 与 bootloader 的边界

| 功能 | 位置 |
|---|---|
| 上电 Logo / 自检 | application |
| CAN/MCP 测试 | application |
| 正常应用加载 | ESP-IDF bootloader |
| OTA / 回滚 | ESP-IDF bootloader + OTA partition |
| Secure Boot | bootloader/efuse |
