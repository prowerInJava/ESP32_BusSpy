# BusSpy 固件代码导读（中文）

本文配合 `firmware/` 阅读，解释每个文件、关键函数和寄存器配置在做什么。
固件 C 源码使用**短英文注释**（ASCII，避免编码/工具链差异）；详细中文
说明放在本文。日志和 OLED 字符串保持 ASCII，因为当前 OLED 字库只有
5×7 英文字符。

## 1. 文件地图

```text
firmware/
  CMakeLists.txt               ESP-IDF 工程入口，project(busspy)
  partitions.csv               16 MB 分区表，保留厂商 NVS 偏移
  sdkconfig.defaults           N16R8、Octal PSRAM、1 kHz tick
  main/
    board.h                    板级引脚唯一来源
    oled.c / oled.h            SSD1306/SSD1315 驱动 + 5×7 字库
    mcp2518fd.c / .h           MCP2518FD 驱动 + TDC API/扫参
    bstp_link.c / .h           BSTP over UART0（HELLO/TX/RX/STAT/CFG）
    main.c                     启动、CAN RX 任务、OLED 状态页
```

依赖方向：

```text
main.c ──> mcp2518fd.c ──> board.h + ESP-IDF SPI
   ├────> bstp_link.c ──> UART0 + mcp2518fd.c
   └────> oled.c ───────> board.h + ESP-IDF I2C
```

## 2. 启动流程（main.c）

```c
void app_main(void)
{
    init_nvs();                 // NVS：Wi-Fi/设备配置，不能被整片擦除
    oled_init();                // 探测 0x3C/0x3D，初始化面板
    show_boot_screen();         // 先整屏覆盖，再画 BusSpy 启动页

    mcp2518fd_init();           // SPI2 + 500k/2M + FIFO + 1us TBC
    mcp2518fd_set_tdc(OFF, 0);  // 默认 TDC 关闭
    mcp2518fd_set_normal();     // 进入 Normal FD

    bstp_link_start();          // UART0 115200，BSTP 任务
    xTaskCreate(can_rx_task);   // 轮询 RX FIFO1，转发 RX_FRAME
    xTaskCreate(status_task);   // 每 500 ms 刷新 OLED

    while (true) { vTaskDelay(1000); }
}
```

固件不再周期发送测试帧；所有发送都来自上位机 `TX_FRAME`。

`show_boot_screen()` 里先调用 `oled_fill(0x00)`，这是刻意设计：OLED 的
GDDRAM 在 ESP32 复位后不会自动清空，必须先写满 8 页再画字，否则会看到
上一版固件残留的画面。

## 3. MCP2518FD 驱动（mcp2518fd.c）

### 3.1 SPI 读写格式

MCP2518FD 的 SPI 头是 **4 位命令 + 12 位地址 = 2 字节**，不是
“命令字节 + 两字节地址”的 24 位格式：

```c
/* 读：0b0011 | A<11:8>，然后 A<7:0>，再读 4 字节小端数据 */
const uint8_t tx[6] = {
    (uint8_t)((0x03 << 4) | ((address >> 8) & 0x0F)),
    (uint8_t)address, 0, 0, 0, 0,
};
/* 写：0b0010 | A<11:8>，然后 A<7:0>，再写 4 字节小端数据 */
const uint8_t tx[6] = {
    (uint8_t)((0x02 << 4) | ((address >> 8) & 0x0F)),
    (uint8_t)address,
    (uint8_t)value, (uint8_t)(value >> 8),
    (uint8_t)(value >> 16), (uint8_t)(value >> 24),
};
```

SFR 和报文 RAM 都是小端：地址 A 是最低字节，A+3 是最高字节。

### 3.2 报文 RAM 地址

`CiTXQUA` / `CiFIFOUAm` 返回的是 **2 KB 报文 RAM 内的偏移**，不是 SPI
绝对地址。SPI 上报文 RAM 从 `0x400` 开始：

```c
static uint16_t ram_address(uint32_t user_address)
{
    return (uint16_t)(0x400u + (user_address & 0x7FFu));
}
```

如果直接把 `TXQUA=0x000` 当 SPI 地址写，会写进 `C1CON` 寄存器，表现为
“发送成功但收到垃圾帧”。

### 3.3 位定时

40 MHz 晶振下：

| 速率 | BRP | TSEG1 | TSEG2 | SJW | 备注 |
|---|---:|---:|---:|---:|---|
| 500 kbit/s 仲裁 | 0 | 63 (64 TQ) | 14 (15 TQ) | 7 (8 TQ) | 采样点 81.25% |
| 2 Mbit/s 数据 | 0 | 14 (15 TQ) | 3 (4 TQ) | 3 (4 TQ) | 采样点 80%，TDC 关闭 |

寄存器值：

```c
mcp2518fd_write_reg(REG_C1NBTCFG, 0x003F0E07); // 500 kbit/s
mcp2518fd_write_reg(REG_C1DBTCFG, 0x000E0303); // 2 Mbit/s, 80%
mcp2518fd_write_reg(REG_C1TDC,    saved_tdc);  // 默认 0（关闭）
```

短台架线上，自动 TDC（`0x00020000`）会让 FD BRS 发送超时；关闭 TDC 后
500k/2M 双向通过。长线或产品板必须重新标定 TDC，不能直接沿用。
`set_normal()` 重新配置 FIFO 时会恢复最近一次 `set_tdc()` 保存的值，
但 `controller_reset()`（RESET 命令）也会把 TDC 恢复为最近一次配置。

注意：TSEG1/TSEG2/SJW 字段写的是“实际 TQ 数 - 1”。

### 3.4 模式切换

`C1CON.REQOP[2:0]` 是请求模式，`OPMOD[2:0]` 是当前模式：

| 值 | 模式 |
|---:|---|
| 000 | Normal CAN FD |
| 010 | Internal Loopback |
| 100 | Configuration |

```c
static esp_err_t request_mode(uint8_t reqop)
{
    uint32_t con;
    mcp2518fd_read_reg(REG_C1CON, &con);
    con &= ~(0x7u << 24);                 // 清 REQOP
    con |= ((uint32_t)(reqop & 7) << 24); // 写新 REQOP
    mcp2518fd_write_reg(REG_C1CON, con);
    // 轮询 OPMOD，不能假设写完后立刻生效
}
```

Normal FD 和 Internal Loopback 之间不能直接互跳，必须先回
Configuration。因此 `mcp2518fd_set_normal()` 和
`mcp2518fd_set_internal_loopback()` 都先 `request_mode(REQOP_CONFIG)`。

### 3.5 发送（TXQ）

发送对象布局：

```text
T0: 标识符（标准 ID 在 bit10:0；扩展 ID 为 EID<<11 | SID）
T1: SEQ/flags/DLC（bit7 FDF，bit6 BRS，bit4 IDE，bit3:0 DLC）
T2..: 数据，最多 64 字节
```

发送顺序必须是：

```c
ram_write(txqua + 0x400, object, object_length); // 1. 写报文对象
txqcon |= (1u << 8);                              // 2. UINC：提交
txqcon &= ~(1u << 9);
write_reg(REG_C1TXQCON, txqcon);
txqcon |= (1u << 9);                              // 3. TXREQ：请求发送
write_reg(REG_C1TXQCON, txqcon);
```

UINC 和 TXREQ 分两次写；同时写会把“下一条未初始化对象”当成待发报文，
表现为收到 ID=0、数据错位的帧。

### 3.6 接收（RX FIFO1）

```text
R0: 标识符
R1: flags/DLC（bit7 FDF，bit6 BRS，bit4 IDE，bit3:0 DLC）
R2: RXMSGTS，32 位硬件时间戳（RXTSEN=1）
R3..: 数据，最多 64 字节
```

`C1FIFOCON1.RXTSEN`（bit 5）必须在 Configuration 模式打开。开启后每个
RX 对象增加一个 32 位时间戳字，对象从 72 字节变成 76 字节，数据偏移从
8 改为 12。固件读 `C1TBC` 的 1 µs 计数并扩展到 64 位；`status_task`
每 500 ms 轮询一次，避免总线空闲超过 32 位回绕周期（约 71.6 分钟）后
无法判断回绕次数。

接收完一帧后必须写 `FIFOCON1.UINC=1` 释放对象；否则 FIFO 会一直停在
同一帧。`FIFOSTA1.RXOVIF`（bit 3）置位说明 FIFO 溢出丢帧，固件把它
计入 STAT 的 `rx_drop`。

### 3.7 在线 / 离线 / 复位

- `mcp2518fd_set_offline()`：先中止 TXQ（`TXQCON.TXABT`），再进入
  Configuration 模式。总线不发送、不应答，但寄存器仍可读写。
- `mcp2518fd_set_normal()`：重新配置 FIFO/过滤器，恢复最近一次 TDC，
  再回到 Normal FD。BUS_ON 走这条路径。
- `mcp2518fd_reset()`：控制器软复位、重配时序/FIFO/TDC、清 RX 溢出和
  时间戳状态，最后回到 Normal FD。BSTP 的 RESET 命令还会清计数和周期槽。
- 离线期间周期任务跳过发送，不把“主动离线”记成 `cyc_miss`。
- 控制命令返回 `CTRL_ACK`（`0x83`），payload 为 `command, status`。

## 4. OLED 驱动（oled.c）

- I2C0，SDA=GPIO7，SCL=GPIO8，400 kHz；
- 自动探测 0x3C / 0x3D；
- 显存按 8 页 × 128 列组织，`oled_flush()` 逐页写；
- 字库是 5×7 列优先：`glyph[column]` 的 bit0 是第 1 行，bit6 是第 7 行；
- 数字 0–9 之前用了相反位序，导致“数字上下翻转、5 看起来像 2”；
  现已改成与字母一致的位序；
- OLED 字符串只能 ASCII；中文需要另做点阵字库或图片。

## 5. 产品化数据流

```text
上位机 Device.send_frame()
   → BSTP TX_FRAME (UART0 115200)
   → bstp_link.c 解帧
   → mcp2518fd_send() → TXQ
   → CAN 总线

CAN 总线 → RX FIFO1
   → can_rx_task
   → bstp_link_send_rx() → BSTP RX_FRAME
   → 上位机 Trace/波形/信号页
```

STAT 由上位机每秒请求，固件返回 TEC/REC、收发计数、`rx_drop`、p99 抖动
和估算总线负载。`link_up`/`wifi_up` 目前都是 0，因为以太网/Wi-Fi 固件
尚未实现；不要把它们当成 USB 链路状态。`CFG_SET` 设置 TDC，
`CFG_CALIBRATE` 让固件扫 TDCO 并返回建议值。

OLED 状态页每 500 ms 刷新，两列都左对齐；BUS_OFF 后第一列显示
`OFFLINE`：

```text
BusSpy   READY
CH0      500K-2M
TDC      OFF
RX       0
TX       0
ERR      0
LINK     UP
```

2026-12-02 实测：P0 测试全部通过，详见
[`TEST_REPORT.md`](TEST_REPORT.md)。

## 6. 构建与烧录

```bash
python tools/sync_linux.py
# Linux 工作站：
tools/build_firmware.sh
tools/flash_firmware.sh /dev/ttyACM1
```

不要执行 `idf.py erase-flash`：NVS 在 `0x9000/0x5000`，保存 Wi-Fi/设备配置。

## 7. 已知硬件坑

| 现象 | 原因 |
|---|---|
| SPI 能读写，但一直停在 Config 模式 | ATA6560 没有 5V；本板 5V 排针默认是输入，需要短接 `IN-OUT` 或外部 5V |
| 总线上 0 帧、TEC 增长 | STBY 未接 GND 或 NS 未接 3V3；收发器待机/静默 |
| DB9 量不到 120 Ω | 本机 USBCANFD CAN0 的 CAN 在 4/8，不是 7/2 |
| 收到 ID=0/数据错位 | TXQ 的 UINC/TXREQ 顺序错，或 RAM 地址忘了加 0x400 |
| 数字上下颠倒 | 字库位序反了；已修正 |

## 8. 下一步

- 原生 USB CDC 已接入；UART0 仍保留为兼容链路，需持续验证日志干扰下的重同步；
- 周期引擎、p99 抖动、估算总线负载和 RX 批量打包已实现，仍需长稳验收；实现 E2E、TX 批量和硬件过滤器；
- 5/8 Mbit/s 位定时与 TDC 标定；
- 把 TDC 配置持久化到 NVS，并补齐 CFG_ACK 的读回字段。

新增代码时建议：

1. 每个函数上方用 1–3 行中文说明“输入/输出/失败条件”；
2. 寄存器写入处注明地址、位域和数据手册依据；
3. 复杂时序（UINC、模式切换、TDC）在 Markdown 里画时序/表格，不把长段落塞进代码。
