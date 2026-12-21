# BusSpy 上位机代码导读（中文）

本文解释 `BusSpyTool/` 各模块的职责和数据流，配合 `core/`、`ui/` 源码阅读。
Python 源码本身已经使用中文 docstring/注释；新增代码可以继续用中文，
只要文件保存为 UTF-8。

## 1. 分层与依赖方向

```text
app.py / cli.py                 入口（GUI / 命令行）
        │
        ▼
ui/  ────────────────> core/ ────────────────> config/ utils/
（只调 core）           （业务核心，不碰界面）
```

- `core/` 不 import `ui`，所以无 X 的服务器/SSH 也能跑 CLI；
- `ui/` 只通过 `Device`、`TraceBuffer`、`DatabaseManager` 等对象拿数据；
- `paths.py` 是路径解析唯一出口，兼容 PyInstaller 的 `_MEIPASS`。

## 2. 入口

### `app.py`

```python
def main():
    _ensure_path()          # 直接 python app.py 时把仓库根加入 sys.path
    if argv:                # 带参数 -> CLI
        from BusSpyTool.cli import main as cli_main
        return cli_main(sys.argv[1:])
    # 无参数 -> GUI
    from BusSpyTool.ui.main_window import MainWindow
    window = MainWindow()
    window.open_project_on_start(project)
    window.mainloop()
```

`ui` 的 import 放在函数内部，是为了无显示器环境不因 `import tkinter` 失败。

### `cli.py`

子命令：

| 命令 | 作用 |
|---|---|
| `ports` | 列出候选串口，ESP32 原生 USB 排最前 |
| `monitor` | 连接设备并实时打印帧 |
| `send` | 发单帧 |
| `cyc` | 下发周期发送槽（固件本地调度） |
| `stat` | 读一次 1 Hz 状态 |
| `selftest` | 跑 core 自测 |

`cmd_monitor` 注册 `Device.add_listener()`，收到的是**批量帧列表**，不是单帧。
`cmd_cyc` 调 `Device.add_cyc()`，周期由固件执行，不是 PC 定时器。

## 3. BSTP 协议（core/bstp.py）

BSTP v1 是上位机与固件之间的二进制协议，全部小端。

### 3.1 包头 12 字节

```text
magic(4) = "BSTP" 小端
version(1)
msg_type(1)
seq(2)
payload_len(2)
flags(1)
reserved(1)
```

对应：

```python
HDR_FMT = "<IBBHHBB"
HDR_SIZE = 12
```

消息类型：

```python
class MsgType:
    HELLO = 0x01
    CFG_SET = 0x02
    TX_FRAME = 0x10
    CYC_SET = 0x11
    FILTER_SET = 0x12
    CTRL = 0x13
    RX_FRAME = 0x90
    STAT = 0x91
    ERROR = 0x9F
```

### 3.2 帧记录 16 字节头

```python
FRAME_FMT = "<QIBBBB"
# ts_us(8) | raw_id(4) | chn(1) | length(1) | flags(1) | reserved(1)
```

- `ts_us` 是固件侧硬件时间戳，不是上位机收包时间；
- `length` 是实际字节数，不是 DLC code；
- 数据后按 4 字节对齐补 0；
- `raw_id` 的高位携带 IDE/RTR/ERR 标志。

### 3.3 批量

`pack_frames()` 按 MTU 把多帧拼进一个包。高负载下 8 字节帧约 4000 帧/s，
逐帧一个 UDP 包会把包率打爆；批量后包率降到几十 pps。

## 4. 传输层（core/transport.py）

```text
Transport (抽象)
  ├── UdpTransport      Wi-Fi / 以太网，一个 UDP 包 = 一个 BSTP 包
  └── SerialTransport   USB CDC，字节流，需要重同步
```

### 4.1 USB CDC 的流式重同步

串口没有包边界，`SerialTransport._extract()` 做：

```python
# 1. 在缓冲区里找 magic "BSTP"
# 2. 读 payload_len
# 3. 凑够 HDR_SIZE + payload_len 就切出一个 Packet
# 4. magic 之前的噪声计入 resync_bytes
# 5. payload_len 明显过大就跳过 4 字节继续找
```

这样不需要 SLIP/COBS 转义，固件 printf 混进 CDC 也只算“重同步字节”。

### 4.2 UDP

`UdpTransport` 绑定本地端口 `port+1`，设备回包到该端口。一个 `recvfrom`
就是一个完整 BSTP 包；解析失败整包丢弃并计数。

### 4.3 候选串口识别

固件一个 OTG 口枚举成两个 CDC：CDC0 是 BSTP 协议口，CDC1 是日志镜像口。
`SerialTransport.list_candidates()` 只把 USB 接口 0 标成 `BusSpy USB CDC0`，
其余接口的 `303a:4001/4002` 串口直接过滤；接口号依次从 `hwid` 的 `MI_xx`、
`location` 的 `:1.N`（Linux）或 `:x.N`（Windows）解析，解析不到时仍会列出但
不带 `CDC0` 标记。

## 5. 设备会话（core/device.py）

`Device` 是 UI/CLI 看到的“一台设备”：

```python
device = Device.over_usb("COM5")   # 或 Device.over_udp("192.168.1.50")
device.add_listener(on_frames)     # 批量帧回调
device.add_stat_listener(on_stat)  # 1 Hz 状态回调
device.connect()
device.send_frame(frame)
device.add_cyc(frame, period_us=10_000)
device.bus_on()
```

内部线程：

- `_rx_loop()`：循环 `transport.recv()`，按 `msg_type` 分发；
- `_stat_loop()`：每秒发一个 STAT 请求。

统计分两套：

- `Device.counters`：上位机侧收/发/坏包/seq gap；
- `Device.stat`：固件侧 1 Hz 上报，包含 TEC/REC、周期 miss、抖动。

两边对不上，本身就说明链路丢包。

### 5.1 TDC 配置与校准

`core/bstp.py` 新增：

```python
CanFdConfig(channel, tdc_mode, tdc_offset,
            sample_point=80, arb_kbps=500, data_kbps=2000)
ConfigAck(status, tdc_mode, tdc_offset, ..., recommended)
```

`Device` 提供：

```python
ack = device.set_canfd_config(config, timeout=3.0)
ack = device.calibrate_tdc(config, timeout=60.0)
```

- `CFG_SET` 下发 Off/Auto/Manual；
- `CFG_CALIBRATE` 让固件扫 TDCO，返回 `recommended`；
- 默认 `TdcMode.OFF`；
- 当前固件只接受 500k/2M/80%，其他返回 `status=1`。

GUI 入口：**设备 → CAN-FD / TDC 配置…**（`ui/canfd_config.py`）。
校准在后台线程执行，结果填入建议值，用户再点「应用」。

## 6. Trace 缓冲（core/tracebuf.py）

性能关键模块。原则：

1. **固定模式按 (通道, ID, 扩展位) 聚合**，行数不随帧数增长；
2. **滚动模式只保留最近 N 行**；
3. **惰性解码**：缓冲只存原始帧，UI 只对可见行解码。

```python
class Aggregate:
    count: int
    last: Frame
    period_us: float      # EMA 平滑后的实测周期
    min_period_us: int
    max_period_us: int
```

`TraceBuffer.extend()` 在接收线程调用，只做记账；`drain_pending(limit)`
在 UI 线程调用，`limit` 防止一次刷新插入几万行导致假死。固定模式另用
`drain_dirty()` 只重绘有变化的行，刷新成本与总线负载无关。

## 7. 数据库（core/database.py）

**DBC 原生后端（Phase 1）**：`core/native_database.py` 用 ctypes 加载
`native/` 编译出的 C ABI 库，DBC 的解析、信号解码/编码默认走 C++；库不存在
或加载失败时自动回退 cantools。ARXML 目前仍在 Python/cantools 路径，Phase 2
再迁移。构建见 [`native/README.md`](../native/README.md)，可用
`BUSSPY_DB_BACKEND=cantools` 强制回退。


- 用 `cantools` 运行时加载 `.dbc/.arxml/.kcd/.sym`；加载过程有模态进度条，
  cantools/XML 解析都在后台线程，界面不会假死；
- ARXML 额外用 `core/arxml_network.py` 轻量扫描 `CAN-CLUSTER` / `CAN-FRAME-TRIGGERING`，
  得到每个报文的通道、ID、FD、长度、相对 ECU 的 TX/RX 和报文名前缀节点；
- ARXML 加载后弹出「通道映射 / 模拟节点」对话框（`ui/database_dialogs.py` 的
  `ChannelMapDialog`）：把 ARXML 通道映射到硬件端点，**一个端点只能映射一个通道**，
  未映射的通道不解码、报文仍可在发送页手动发送；同一对话框勾选模拟节点，
  勾选 ADCU 表示发送 ADCU 报文，勾选 BCM/PSCM/FLR 等表示向 ADCU 发送这些节点的报文；
  结果随工程保存，菜单「数据库 → 通道映射…」或双击数据库根节点可重新选择；
- 解析结果按数据库内容 pickle 缓存到 `<可写目录>/dbcache/<sha1>.pkl`；缓存键含上位机
  版本与解析结构版本，结构变化后旧缓存自动失效，解析失败与 native 后端不缓存；
- `CanDatabase` 的 ARXML 键是 `(channel, frame_id, is_extended)`，因此不同通道的
  相同 ID 不会互相覆盖；DBC 仍按 `(frame_id, is_extended)`；
- `decode()` 按报文名取 cantools 对象，避免同 ID 跨通道解错；
- 发送面板只列出当前模拟节点的 TX 报文；Trace/信号/波形仍可解码已映射通道的全部报文；
- 没有 `cantools` 时退化为纯 raw 模式，Trace 只显示 hex。

## 8. 模拟设备（core/mock.py）

`MockDevice` 与 `Device` 鸭子类型一致，UI 不需要知道自己连的是真设备还是模拟器：

- 按 `frame_rate` 每 50 ms 产一批帧；
- 周期槽也会产帧；
- 1 Hz 发 STAT；
- 发送的帧回显为 Tx 方向，Trace 能看到自己发的东西。

用途：无硬件调 UI、演示截图、UI 热路径回归。

## 9. UI（ui/）

| 文件 | 作用 |
|---|---|
| `main_window.py` | 菜单/工具栏/连接/工程/数据库/状态栏/定时刷新 |
| `trace_page.py` | 固定聚合 / 滚动两种 Trace 模式 |
| `graph_page.py` | Canvas 自绘信号曲线、缩放、游标 |
| `send_page.py` | 单帧/周期发送列表，周期下发固件 |
| `signal_page.py` | 只解码被监视的报文信号 |
| `stat_page.py` | 固件 STAT 与上位机计数分开显示 |
| `eth_page.py` | UDP/SOME/IP 界面（固件侧待实现） |
| `log_page.py` | 把 logging 记录接到界面 |

`MainWindow._tick()` 周期性调用各页 `refresh()`；帧数据通过 `TraceBuffer`
和 `after()` 进入 UI 线程，**不要在接收线程直接碰 Tk 控件**。

## 10. 工程文件（core/project.py）

`.bsp` 是 JSON，保存：

- 数据库列表；
- 发送列表；
- 信号监视/波形配置；
- Trace 设置；
- 窗口布局。

路径存相对工程文件的相对路径，跨盘符才退化为绝对路径。`settings.json`
只存主题/窗口几何/界面缩放/上次串口/是否自动打开上次工程，跟电脑走，不属于工程。

## 10.1 多显示器与界面缩放

Windows 多屏可能使用不同的 DPI 比例。主窗口在创建前按保存的窗口位置
检测目标显示器 DPI，并把 Tk `scaling` 和默认窗口尺寸一起换算；窗口拖到
另一块屏后会防抖检测，按新比例保持逻辑尺寸，并限制在新显示器工作区内。
`视图 -> 界面缩放` 可手动选择 100%–200%，选择后写入 `settings.json`；
手动缩放优先，不再被显示器 DPI 自动覆盖。`重新检测缩放` 会清除手动值。

窗口几何会连同 `window_geometry_scale` 一起保存；恢复时如果矩形超出
虚拟桌面或屏幕尺寸，会丢弃旧几何并在主屏用默认尺寸打开，避免“拖到副屏
后下次在主屏打开超大窗口”。

## 11. 一次数据流

```text
固件 RX FIFO
   │ BSTP RX_FRAME（批量）
   ▼
SerialTransport / UdpTransport
   │ Packet
   ▼
Device._dispatch()
   ├── TraceBuffer.extend()  ──> Trace 页 / 波形页 / 信号页
   └── Device.counters
```

发送方向：

```text
发送页/CLI
   │ Frame
   ▼
Device.send_frames() / add_cyc()
   │ BSTP TX_FRAME / CYC_SET
   ▼
Transport
   │ USB CDC / UDP
   ▼
固件 TXQ / 周期引擎
```

## 12. 新增代码的注释建议

1. 模块顶部写 3–8 行：这个文件负责什么、不负责什么；
2. 公开函数写清参数、返回值、失败条件；
3. 热路径（`TraceBuffer.extend`、`Transport.recv`、`Device._dispatch`）
   注释重点写“为什么这样设计”，不要逐行翻译；
4. 协议字段、位域、单位（us/ms/kbps）必须写清楚；
5. 长说明放 Markdown，代码里留一句指向文档的注释。
