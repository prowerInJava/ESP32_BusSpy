# ESP32-S3 与 0.96 英寸 OLED 接线

ESP32-S3、MCP2518FD 与 OLED 三块板的完整合接图和 MCP 针脚功能见
[硬件针脚说明](./HARDWARE_PINOUT.md)。

GPIO 8/7 已纳入完整产品引脚预留表，当前 OLED 联调沿用同一组线；请同时参考[五路 CAN 产品 GPIO 接线预留图](./images/ESP32-S3-5-CAN-GPIO-接线预留图.svg)。产品 PCB 定版前仍须按 ESP32-S3 2025-V1.4 板级资料复核。

## 模块识别与规格

- 模块背面丝印：`JMD0.96D-I`。
- 当前实物为**新款**，不是商品资料中展示的老款；接线顺序和控制器判断按新款资料记录。
- 商品资料标注：0.96 英寸、128×64、白色、I2C、3.3–5 V 直流供电、约 27×27×4.1 mm；OLED 自发光，无需背光。接入 ESP32 时仍建议用 3.3 V，避免任何 I2C 上拉到 5 V。
- 新款实物正面排针从屏幕朝上且排针在上时，从左到右为：`GND`、`VCC`、`SCL`、`SDA`。商品资料展示的老款顺序是 `VCC`、`GND`、`SCL`、`SDA`，不可套用到这块新款屏。
- 背面有 `0x78` / `0x7A` 地址选项。它们是常见的 8 位写地址表示法，对应 I2C 7 位地址 `0x3C` / `0x3D`。照片不能确定当前焊桥选中了哪一个。
- 商品参数表标 `SSD1306`，但新款说明标 `SSD1315`。由于当前实物芯片型号无法从外观确认，驱动按新款资料优先以 `SSD1315` 评估，并通过初始化和显示测试验证；不能仅凭 I2C 地址或外观断定控制器。

实物背面参考：[OLED-JMD0.96D-I-back.png](./images/hardware-reference/OLED-JMD0.96D-I-back.png)。

## 接线定义

| OLED 针脚 | ESP32-S3 | 用途 |
|---|---|---|
| GND | GND | 共地 |
| VCC | 3V3 | 屏幕供电；虽然商品规格标注 3.3–5 V，接 ESP32 时仍建议用 3.3 V |
| SCL | GPIO 8 | I2C 时钟 |
| SDA | GPIO 7 | I2C 数据 |

![ESP32-S3 到 OLED 的接线示意图](./images/ESP32-S3-OLED接线图.svg)

GPIO 7/8 是 OLED I2C 引脚，并按完整产品分配继续保留；MCP2518FD 使用 GPIO 9–13 的 SPI/CS/INT 组合也已纳入产品预留。ESP32-S3 的 I2C 信号可通过 GPIO 矩阵映射。

## 首次上电检查

1. 拔掉 ESP32-S3 的 USB 电源后再接线，确认 OLED 排针方向和丝印。
2. 连接后检查没有把 VCC 与 GND 接反，再接 USB。
3. `demo/fireware` 与产品固件 `firmware/` 都以 GPIO 8/7 初始化 I2C，并自动探测 `0x3C`、`0x3D`；探测不到时会在串口日志报告错误。
4. 固件使用 SSD1306/SSD1315 兼容初始化序列；产品固件上电先整屏覆盖，再显示 BusSpy 启动页；demo 先显示 `LOADING...` / `PLEASE WAIT`，3 秒后显示 HelloWorld 和 Wi-Fi、BLE 状态。若显示异常，再核对控制器型号与地址。不要把 `0x78` 直接当作常见 I2C API 所需的 7 位地址。
