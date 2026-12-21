# TOSUN CAN-FD 能力基线与 ESP32 对齐清单

> 本文是 **能力基线（capability parity baseline）**，不是 TOSUN 使用说明。
> 结论来自对同星 SDK 参考目录（下称 `<tosun-sdk>`）的静态分析，重点是 `IniMap`
> 与 `libTSCANApiOnLinux.so` 的导出面；每条关键结论附 REA/Ghidra 证据。
> 目的：把「ESP32 要达到同星 CAN-FD 设备的全部能力」拆成可验收的条目。

## 0. 分析对象与证据

| 对象 | 位置 | 证据 |
|---|---|---|
| TOSUN Python 绑定 | `<tosun-sdk>/driver/tosun/libTSCANAPI/TSCAN.py`（88 个高层函数） | 源码 |
| TOSUN 原生库 | `<tosun-sdk>/.../libTSCANApiOnLinux.so`（183 个 `ts*` 导出） | `objdump -T` |
| 结构体/枚举 | `TSStructure.py`、`TSEnumdefine.py` | 源码 |
| **IniMap（实际启动）** | `<tosun-sdk>/config/IniMap` 2026.10.30 E2E | REA 反编译 + `nm` 符号 |
| **IniMap（旧副本）** | `<tosun-sdk>/driver/tosun/libTSCANAPI/linux/IniMap` 2024.10.31 | REA `analyze`（460 个过程 / 532 个字符串） |

> `TosunBus.tosun_inimap_start()` 的工作目录是 `<tosun-sdk>/config`，
> 执行的是 **`config/IniMap`**。`libTSCANAPI/linux/IniMap` 是另一份较旧副本，
> **缺少 E2E Profile 1/2/4/5/6/7/11/22**；只看旧副本会得出错误结论。

静态分析产物放在本地临时目录（`<analysis-dir>/decomp/`、`decomp_new/`），不随仓库分发。

术语：

- **observed**：由反编译/导出表直接看到；
- **inferred**：由用法与数据结构推断，需实测确认；
- **gap**：当前 ESP32/BSTP 未实现。

---

## 1. 结论速览

1. TOSUN 设备的 CAN-FD 能力面由三层组成：**设备层**（多设备、按序列号连接、通道枚举）、
   **控制器层**（位时序、ISO/non-ISO、Normal/ACK-off/Restricted、120 Ω 终端、
   收发 FIFO、硬件过滤、Bus Load/TEC/REC）、**工具层**（周期发送、pre-TX 改写、
   E2E、ASC 日志、DBC 编解码、UDS/ISO-TP）。
2. **IniMap 在控制器配置层面是受限实现**：它把 CAN-FD 参数写死为
   **500 kbps 仲裁 / 2 Mbps 数据 / ISO CAN-FD / Normal / 120 Ω 使能**，
   既不能配置也不能读回；周期发送走 TOSUN 的
   `tscan_add_cyclic_msg_canfd_wo_compensation`（无补偿周期）。
   这正是 `docs/DESIGN.md` 记录的旧版缺陷，ESP32 方案必须由 `CFG_SET` 修掉。
3. **IniMap 的 E2E 不是只有 `PROFILE_G`。** 实际启动的 `config/IniMap`
   （版本串 `IniMap 2026.10.30 E2E`）静态链接了
   `E2E_P01/02/04/05/06/07/11/22` 的 `Protect/Check/Init/MapStatusToSM`，
   支持标准 Profile 配置（`E2EGroupCount` + `E2E<i>.*`）、旧式 `PROFILE_G` 行、
   TX 每次发送前重算、RX `Check`，以及 `Fault = none|crc|counter` 故障注入。
   先前「IniMap 没有标准 Profile」的结论来自
   `libTSCANAPI/linux/IniMap` 2024.10.31 旧副本（`nm` 无任何 E2E 符号），
   该副本不是运行时实际使用的版本。详见 3.5 节。
4. IniMap 的接收过滤是**上位机软件过滤**（`PassMsg` 映射表），
   不是硬件过滤；硬件过滤 API 存在（`tsfifo_add_can_canfd_pass_filter`）但未被 IniMap 使用。
5. ESP32 侧已有 BSTP 在协议健壮性上超过 IniMap（magic/版本/批处理/实际长度/序列号/STAT），
   但**能力条目**仍缺：位时序原始寄存器、控制器模式、终端控制、发送序列、
   同步等待、按类型的总线统计、硬件过滤、配置读回、E2E 多 Profile、UDS/ISO-TP。

---

## 2. TOSUN CAN-FD 能力清单与 ESP32 对齐状态

状态：✅ 已有；🟡 部分；❌ 缺；⛔ 非 CAN-FD 目标（不做或另立阶段）。

### A. 设备与通道管理

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| A1 | 扫描设备、厂商/产品/序列号 | `tscan_scan_devices`、`tscan_get_device_info` | 🟡 `DEVICE_INFO` 上报型号/硬件版本/profile/序列号；扫描未实现 | `DEVICE_INFO` + CLI `ports` |
| A2 | 按序列号连接指定设备 | `tscan_connect(serial)` | ❌ 仅按串口 | USB 多设备枚举 + `--serial` |
| A3 | 设备明细/类型 | `tscan_get_device_info_detail`、`tscan_get_device_type` | ✅ `DEVICE_INFO` 型号/硬件 profile/端点清单 | 已实现 |
| A4 | CAN/LIN/FlexRay 通道计数 | `tscan_get_can_channel_count` 等 | 🟡 固定 6 端点 | 端点能力表（CAN 5 + ETH 1） |
| A5 | 连接/断开事件回调 | `tscan_register_event_connected/disconnected` | 🟡 transport 检测 | 设备会话状态事件 |
| A6 | 通道映射（应用通道→硬件通道） | `tsapp_set_mapping_verbose`（枚举注释） | ⛔ | 固定 endpoint ID 已够用 |

### B. CAN/CAN-FD 配置

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| B1 | 按波特率配置 CAN | `tscan_config_can_by_baudrate` | 🟡 `CFG_SET` 已接受 10–1000k 仲裁/50–8000k 数据并写入 NVS；经典 CAN 通道仍待接 | P2 |
| B2 | **按原始寄存器配置 CAN** | `tscan_config_can_by_raw_parameters` | ✅ `CFG_SET timing_mode=1` 直接写 NBTCFG/DBTCFG | P2 |
| B3 | 按波特率配置 CAN-FD | `tscan_config_canfd_by_baudrate` | ✅ 已支持仲裁/数据速率、采样点和 NVS 持久化；8 Mbps 组合已做 ACK 验证 | P2 |
| B4 | **CAN-FD 原始寄存器配置** | `tscan_configure_canfd_regs` | ✅ `CFG_SET` 原始 NBTCFG/DBTCFG，TDC 独立 | P2 |
| B5 | 控制器类型：Classic / ISO FD / non-ISO FD | `TLIBCANFDControllerType` | ✅ `CFG_SET.ctrl_type`，读写回 `CFG_INFO` | P2 |
| B6 | 控制器模式：Normal / ACK-off / Restricted | `TLIBCANFDControllerMode` | ✅ Normal / Listen-Only(ACK off) / Loopback | P2 |
| B7 | 120 Ω 终端使能/禁用 | `A120` 枚举；IniMap 调用固定传 1 | 🟡 无硬件控制，`CFG_INFO` 不宣称该能力 | 产品端预留继电器 |
| B8 | 位时序表运行时可切换并持久化 | 无（IniMap 写死） | ✅ 速率/采样点/raw 寄存器 + NVS | P2 |
| B9 | 总线统计自动计算开关 | `tscan_set_auto_calc_bus_statistics` | ✅ `CFG_SET.opt_flags` bit1 | P2 |

### C. 发送

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| C1 | 异步单帧发送 | `tscan_transmit_canfd_async` | ✅ `TX_FRAME` | P1 |
| C2 | 同步单帧发送（等待完成/超时） | `tscan_transmit_canfd_sync` | ✅ `TX_FRAME` ACK_REQ + `TX_ACK` | P1 |
| C3 | 序列/突发发送 | `tscan_transmit_canfd_sequence` | ✅ 批量 `TX_FRAME` + 单包 `TX_ACK` 汇总 | P1 |
| C4 | 周期发送（带补偿） | `tscan_add_cyclic_msg_canfd` | 🟡 `CYC_SET` 绝对时间 | P3 |
| C5 | 周期发送（无补偿） | `..._wo_compensation`（IniMap 使用） | ✅ `CYC_SET` mode_flags bit0 | P3 |
| C6 | 精确周期消息 | `tscan_add_precise_cyclic_message` | ✅ `precise` 生效，10 ms 实测 p99 < 100 µs（经典帧） | P3 |
| C7 | 删除/暂停周期消息 | `tscan_delete_cyclic_msg_canfd`；IniMap `CyclicTime=-1` | ✅ `CYC_SET` op = SET/DELETE/PAUSE/RESUME，恢复按原相位推进 | P3 |
| C8 | 就地改数据不重置相位 | IniMap 通过重新 add 实现（相位会重置） | ✅ `CYC_SET` 原地改 | 保持并测试 |
| C9 | **pre-TX 回调改写帧** | `tscan_register_pretx_event_canfd`；IniMap 2026.10.30 用 `transmit_can_e2e_impl` 在发送前做 E2E | 🟡 `E2E_SET` + 周期槽 `e2e_idx`，固件 pre-TX 支持 P01/P11；G 由主机 | P4 |

### D. 接收与过滤

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| D1 | FIFO 批量接收、按通道过滤 | `tsfifo_receive_canfd_msgs` | ✅ `RX_FRAME` 批量 | P1 |
| D2 | 是否包含本机 TX | `READ_TX_RX_DEF`；IniMap 固定 `TX_RX_MESSAGES` | ✅ `CFG_SET.opt_flags` bit0，默认开 | P1 |
| D3 | 接收缓冲计数/清空 | `tsfifo_read_*_buffer_frame_count`、`clear_*` | 🟡 STAT 有 rx_drop / rx_pending；完整计数未开放 | P1 |
| D4 | **硬件/软件通过过滤器** | `tsfifo_add_can_canfd_pass_filter`；IniMap `TPASSMSGINFO` 软件过滤 | ✅ MCP 8 组硬件 filter + 主机软件过滤 | P1 |
| D5 | 过滤语义：整条总线（ID=0）/ 单 ID / 按通道 | IniMap key = `(busType<<40) \| (chn<<32) \| id` | ✅ ID=0 全网关、mask、扩展位；单通道 | P1 |
| D6 | 阻塞等待指定报文 | `tscan_wait_canfd_message_sync` | ✅ 主机侧 `wait_for_frame()` / CLI `wait` | P1 |
| D7 | RX 事件回调 | `tscan_register_event_canfd` | ✅ 轮询下发 | 保持 |

### E. 时间戳与日志

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| E1 | 硬件时间戳 µs | `FTimeUs`；TBC | ✅ 设计 TBC + 64 位扩展 | P0/P1 验收 |
| E2 | 绝对时间对齐 | IniMap: `FTimeUs + StartTime*1e6` | 🟡 上位机侧可换算 | 文档化时钟基准 |
| E3 | ASC 日志开始/停止 | IniMap `tslog_write_start/end`，`FLogFile` 命令 | 🟡 已决策上位机写 ASC；实时录制尚未实现，当前仅可导出内存 Trace CSV | 工具层后续实现 |
| E4 | ASC 记录 CAN-FD / FlexRay | `tslog_write_can`、`tslog_write_flexray` | ❌ ASC 录制未实现；FlexRay 不做 | CAN/CAN-FD ASC 实现并验证；FR 不做 |
| E5 | BLF 读取 | `tslog_blf_read_object` | ❌ 尚未决策/实现 | 先明确 BLF 读写范围，再评估依赖 |

### F. 统计与诊断

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| F1 | Bus Load / Peak Load | `tscan_get_bus_status(IDX_CAN_STAT_BUSLOAD/PEAKLOAD)` | ✅ STAT 扩展 `peak_load_permille` | P1 |
| F2 | 标准/扩展/远程/错误帧速率与累计 | `TSTATISTICTYPE` 0–11 | ✅ STAT 扩展 std/ext/remote/FD/classic；错误帧未启用 TEF | P1 |
| F3 | TEC/REC/错误状态 | `tscan_get_bus_status` + MCP 寄存器 | ✅ STAT 已有 | P1 |
| F4 | FPS 计数 | `tscan_get_fps` | ✅ 上位机按 STAT 差分显示 rx/tx fps | P1 |
| F5 | UDS/ISO-TP（CAN-FD 支持） | `tsdiag_can_create` / `tstp_can_*` | ❌ | P6（工具层） |
| F6 | 硬件 IO 电平 | `tsio_set/get_level(s)` | ⛔ | 非总线能力，可选 |

### G. E2E 与信号

| # | TOSUN 能力 | 证据 | ESP32/BSTP 现状 | 目标 |
|---|---|---|---|---|
| G1 | 旧式 PROFILE_G（CRC 字节起点 + RC 模 15 递增 + DataID） | IniMap `transmit_can_e2e_impl`、`applySignalGroupE2E`、`write_signal_bits` | ✅ 上位机 TX Protect / RX Check，算法未改 | P4，与 IniMap 位级一致 |
| G2 | 标准 Profile 1/2/4/5/6/7/11/22 | `config/IniMap` 符号 `E2E_P01…E2E_P22Protect/Check`；`loadE2EGroups`/`applyStandardE2E` | ✅ 上位机全部实现并经参考向量验证；固件 pre-TX 支持 P01/P11 | P4 |
| G3 | E2E 故障注入（`Fault=crc/counter`、旧式 CRC=0xFF、RC=0x0F） | `loadE2EGroups` 的 `Fault` 键；`protectWithCounter(15)`；CRC 区写 0xFF；`updateStandardFaultRequests` | ✅ 上位机 `E2EConfig.fault = crc/counter`，旧式哨兵一致 | P4 |
| G4 | 每 30 组 / 每组 64 信号上限（旧式 G） | `get_ini_config.py`、`E2EGroupCount must be 0..30` | — | 文档化；固件按 32/64 规划 |
| G5 | pre-TX 每次发送重算 CRC/RC | `transmit_can_e2e_impl` 在 `tscan_transmit_canfd_async` 前调用 `applyStandardE2E` | 🟡 固件周期槽 pre-TX P01/P11；G/P02/P22 仍由主机 | P4 |
| G6 | DBC 信号编解码、RBS | `TSDB`、`TMasterDevice` | ✅ 上位机 cantools | 已对齐 |
| G7 | E2E 接收校验（Check） | `xbus::E2EProfileProcessor::check` 两个调用点；错误串 `E2E Check failed: ` | ✅ 主机 CRC + counter 连续性（`check_continuity`） | P4 |

### H. 明确不做（非 CAN-FD 目标）

| 能力 | TOSUN 证据 | 决策 |
|---|---|---|
| FlexRay 控制器/调度/触发 | `tsflexray_*`、IniMap `_TSFlexRayCyc` | ⛔ ESP32 无 FR 控制器；产品范围明确不含 |
| LIN 主/从/调度表 | `tslin_*` | ⛔ 本期不做 |
| CCP 标定 | `tsccp_*` | ⛔ |
| 硬件同步 IO/触发线 | `tsio_*` | ⛔ 可选以后用 GPIO |
| 多厂商设备（Vector/PEAK/Kvaser）映射 | `TLIBBusToolDeviceType` | ⛔ 仅自有设备 |

---

## 3. IniMap 行为反编译结论（对 ESP32 的直接约束）

### 3.1 启动与参数（observed）

```text
IniMap <ini_path> <asc_path> <cycle_send_status?>
```

- `argc == 3`（给了第三个参数）→ 启动后立即按 ini 发送周期帧；
  `argc == 2` → 只打开总线，等待 UDP 指令。
- 进程全程 root 运行，UDP 端口来自 `[config] FlexRaySRCPORT/DSTPORT`（默认 8002/8001）。
- 日志：`SaveLog=1` 时 `tslog_write_start(asc)`；`FLogFile` 字段可运行时开关。

### 3.2 通道配置写死（observed）

`open_can_channel` 的完整反编译只有一行：

```c
void open_can_channel(size_t Handle, s32 chnidx) {
    tscan_config_canfd_by_baudrate(500.0, 2000.0, Handle, chnidx, 1, 0, 1);
}
```

即：**500 kbps 仲裁、2 Mbps 数据、ISO CAN-FD（1）、Normal（0）、120 Ω 使能（1）**。
`tscan_config_canfd_by_baudrate` 签名（`TSCommon.py:202`）：

```python
[handle, chn, arb_kbps(double), data_kbps(double), controller_type, controller_mode, a120(bool)]
```

→ **ESP32 必须让这 7 项全部可配置、可读回、可持久化**；同时提供原始寄存器模式
（BRP/TSEG/SJW/TDC），否则达不到「同星全部 CAN-FD 能力」。

### 3.3 周期发送语义（observed）

`init_can_send`（按向量逐条处理，每条之间 `usleep(500)`）：

```text
for each CyclcTime entry:
    cycle == 0      -> tscan_transmit_canfd_async(handle, msg)        // 单帧
    cycle > 0       -> tscan_add_cyclic_msg_canfd_wo_compensation(...) // 周期
    每条之后 usleep(500)
```

UDP 92 字节发送命令（`main`）对 `CyclicTime` 的处理：

| 值 | 动作 |
|---|---|
| `-2` | 重新按 500k/2M 配置该通道 |
| `-1` | `tscan_delete_cyclic_msg_canfd`（停止该帧周期） |
| `0` | `tscan_transmit_canfd_async`（单帧） |
| `>0` | `add_cyclic_msg_canfd_wo_compensation(cycle*1000 ms)`（周期） |

注意 **`wo_compensation`**：不做发送时刻补偿，因此周期抖动由 TOSUN 驱动决定；
ESP32 方案用绝对时间 `next_due += period` 的补偿式调度，能力上应同时提供
「补偿 / 无补偿」两种模式以对齐。

### 3.4 接收路径（observed）

`save_msg` 线程：

```c
tsfifo_receive_canfd_msgs(handle, msg, &count, 0xff, 1);   // 所有通道，含 TX
if (count == 0) { usleep(1000); continue; }
if (ISRecord) tslog_write_can(ASCHandle, msg);             // ASC
// 软件过滤：key = (busType<<40)|(chn<<32)|id；id=0 表示整条总线
if (!pass(chn, id)) continue;
msg.FTimeUs += StartTime * 1000000;                        // 设备时基 + 进程启动绝对时间
sendto(client, &hw_msg, 92);                               // 一帧一包
```

约束：**一帧一包、1 ms 轮询、上位机软件过滤**。BSTP 的批量帧 +
固件硬件过滤是对这些限制的直接改进，不要求逐字节兼容。

### 3.5 E2E：标准 Profile 全支持（`config/IniMap` 2026.10.30，observed）

版本串为 `IniMap 2026.10.30 E2E`。`nm` 可直接看到 **AUTOSAR E2E 全套符号**：

```text
E2E_P01/02/04/05/06/07/11/22 的
Protect / ProtectInit / Check / CheckInit / MapStatusToSM
```

配置由 `loadE2EGroups(ini, section, msg_id)` 解析，按报文 section 生效：

```ini
[0110]
E2EGroupCount = 1              ; 0..30，超过报 "E2EGroupCount must be 0..30"
E2E0.Profile = 11              ; 1/2/4/5/6/7/11/22；其他值报 "Unsupported E2E profile"
E2E0.ByteOffset = 0
E2E0.DataLengthBits = 64
; Profile 1 / 11：
E2E0.DataID = 10503
E2E0.DataIDMode = 3            ; 0..3；P11 仅 0 或 3
E2E0.CRCOffsetBits = 0
E2E0.CounterOffsetBits = 8
E2E0.DataIDNibbleOffsetBits = 12   ; DataIDMode=3 时必需
; Profile 2 / 22：
E2E0.HeaderOffsetBits = 0
E2E0.DataIDList = 1,2,...      ; 必须正好 16 字节
; Profile 4/5/6/7：
E2E0.HeaderOffsetBits = 0
E2E0.DataID = 123
; 可选：
E2E0.MinDataLengthBits / MaxDataLengthBits / MaxDeltaCounter
E2E0.MaxNoNewOrRepeatedData / SyncCounterInit
E2E0.Fault = none|crc|counter
```

旧式 `PROFILE_G` 仍可用：`E2E_PROFILE = PROFILE_G` + `ij = start,len,intel,dataid,value,is_cntr`
行。若同时存在标准组与旧式组，`validateE2ELegacyOverlap` 会拒绝重叠区域
（`standard E2E region overlaps legacy G signal`）。

**发送路径**（`transmit_can_e2e_impl`）：

```text
复制帧数据
→ applyStandardE2E(groups, data, DLC长度)
     → E2EProfileProcessor::protect()
     → 或 protectWithCounter(15)          // Fault=counter
     → 按 Profile 宽度把 CRC 区写 0xFF   // Fault=crc
→ 旧式 G 信号组：write_signal_bits + crc8_table + counter=(counter+1)%15
→ tscan_transmit_canfd_async()
```

**接收路径**：`xbus::E2EProfileProcessor::check` 有两个调用点，失败会输出
`E2E Check failed: `（只看到日志证据，未确认是否丢帧）。

反编译的 `E2E_P11Protect` 与 `E2E_P01Protect/CalculateCRC8` 与 AUTOSAR 语义一致：
P11 用 `Crc_CalculateCRC8`，计数器 `(counter+1)%15`，CRC8 取反写入；
P01 支持 DataIDMode 0–3（含 nibble 模式）。P02/P22 为 16 位计数器，
P04 为 CRC32，P05 为 CRC16，P06/P07 为 24/40 位头部。

> **版本差异**：旧副本 `libTSCANAPI/linux/IniMap`（2024.10.31）的
> `nm` 没有任何 `E2E_` 符号，也没有 `E2E_PROFILE`/`E2EGroupCount` 字符串，
> `onprecan` 只处理旧式 G。它不是运行时版本，不能用来判断 IniMap 的 E2E 能力。

### 3.6 结论：IniMap 的 E2E 与旧结论修正

- **E2E 方面**：实际运行的 `config/IniMap` 2026.10.30 **不弱于**仓库内的 USB-CAN 后端，
  覆盖 P01/P02/P04/P05/P06/P07/P11/P22 + 旧式 G + 故障注入 + RX Check。
- **控制器配置方面**：两个 IniMap 版本都把通道写死为
  **500 kbps / 2 Mbps / ISO / Normal / 120 Ω**，不能配置或读回。
- **接收方面**：仍是 1 ms 轮询、一帧一包、上位机软件过滤。

所以「达到同星 CAN-FD 全部能力」的验收面仍应对齐
`libTSCANApiOnLinux.so` 的 CAN/CAN-FD 导出（第 2 节 A–G）；
IniMap 给出的是工具层行为证据（E2E 位布局、命令语义、过滤粒度、日志开关），
其中 E2E 部分可以直接作为回归基准。

---

## 4. ESP32 侧能力差距与实施映射

### 4.1 BSTP 需要新增/扩展的消息

| 需求 | BSTP 变更 | 兼容性 |
|---|---|---|
| 配置读回 / 控制器状态 | 新增 `CFG_GET 0x03` → `CFG_INFO 0x83`（baud、raw timing、type、mode、120Ω、filter 数、capabilities） | 只追加类型 |
| 控制器类型/模式/终端 | `CFG_SET` 增加 flags + 枚举字段 | 追加字段，旧固件按未知位忽略 |
| 原始位时序 | `CFG_SET` 增加 `arb_timing` / `data_timing`（brp/tseg1/tseg2/sjw/tdc） | 追加 |
| 周期暂停/恢复 | `CYC_SET` 中 `period_us` 保持，新增 `state`（RUN/PAUSE），不再用 0 表示删除 | 语义扩展，需上位机/固件同版 |
| 无补偿周期 | `CYC_SET.flags` 增加 `NO_COMPENSATION` | 追加 |
| 发送序列/突发 | `TX_FRAME` 本身可批量；补 `TX_SEQ 0x15` 仅当需要原子性 | 可选 |
| 同步等待报文 | 宿主机侧等待 `RX_FRAME` 即可；固件 `WAIT_FRAME` 可选 | 可选 |
| 按类型统计 | `STAT` 扩展：std/ext/remote/error 帧率与累计、peak load、filter 命中、TX echo 计数 | 追加字段，按 payload_len 兼容 |
| TX 回显 | `CFG_SET.flags` 增加 `ECHO_TX` | 追加 |
| 硬件过滤 | `FILTER_SET` 增加硬件/软件标志；MCP 32 filter 映射 | 追加 |
| E2E 配置 | `CFG_SET` 增加 E2E 表（profile/offset/len/dataid/datamode/counter 位置/fault） | 追加 |

> 兼容原则沿用 `docs/DESIGN.md`：所有新增都只追加 type/字段，
> 不改 ID 0–2 的含义，`payload_len` 决定解析长度。

### 4.2 分阶段验收（在现有 P0–P6 上细化）

| 阶段 | 内容 | 新增验收判据 |
|---|---|---|
| **P0** | SPI + MCP2518FD 回环 | 500k/2M/5M/8M 回环 1000 帧零丢；TBC 64 位连续 1 h 无跳变；TDC 在 ≥1 Mbps 开启 |
| **P1** | BSTP over USB CDC | `monitor` 收到 `ts_us`；批量拆包；TX 回显可选；STAT 1 Hz |
| **P2** | 配置能力对齐 TOSUN | 7 项配置（arb/data/type/mode/120Ω/raw timing/auto-stats）可设、可读回、NVS 持久化；非法组合拒绝并报错 |
| **P3** | 周期引擎对齐 | 补偿/无补偿两种模式；pause/resume 不重置相位；改数据不扰动相位；10 ms × 1 h：p99 < 500 µs，`cyc_miss=0` |
| **P4** | E2E 对齐 | 旧式 G 与 IniMap 位级一致（同输入同输出）；Profile 1/2/4/5/6/7/11/22 向量通过；TX Protect 与 RX Check 均可用；`Fault=crc/counter` 及旧式哨兵（CRC=0xFF/RC=0x0F）可复现 |
| **P5** | 5 路 CAN + W5500 | 双 FD/双经典/W5500/USB 并发压测；丢帧与延迟有数据 |
| **P6** | 工具层 | ASC/BLF、DBC 编解码、UDS/ISO-TP、面板/工程文件 |

### 4.3 与 TOSUN 的**不可对齐**项（必须写清）

| 项 | TOSUN | ESP32 | 处理 |
|---|---|---|---|
| USB 速率 | USB 2.0 High-Speed（480 Mbps 物理） | S3 原生 USB FS 12 Mbps | 批量+背压；必要时高速 UART/以太网 |
| 通道数 | 最多 32 逻辑通道 | 5 CAN + 1 ETH | 产品定义即 5 路 |
| FlexRay/LIN | 支持 | 不支持 | 明确非目标 |
| 终端电阻 | 设备内部可控 | 需外部继电器/扩展器 | 能力位 + 硬件预留 |
| 硬件过滤 | 设备内过滤 | MCP 32 组 filter/mask | 软件补充 |
| 8 Mbps 数据段 | 硬件支持 | MCP2518FD 40 MHz + TDC 可支持 | P0 实测 |

---

## 5. 下一步（按依赖顺序）

1. **固件 P0**：`mcp2518fd.c/h`（SPI、复位、位时序、FIFO、TBC 扩展、TDC），
   回环自测程序 + 串口打印。先覆盖 500k/2M，再验证 5M/8M。
2. **P1**：`bstp.c/h` 编解码 + USB CDC 传输 + 批量聚合；上位机现有
   `core/transport.py` 直接联调。
3. **P2**：`CFG_SET/CFG_GET` 全字段 + NVS；上位机 `send_page` 暴露
   arb/data/type/mode/terminal/raw timing。
4. **P3/P4**：`cyc_engine.c` + `e2e.c`；用本文件第 3.3/3.4 节的 IniMap 语义做回归。
5. 每阶段同步更新 `docs/DESIGN.md` 的状态表与本文的「现状」列。

> 说明：本文只定义「达到什么」。具体寄存器值、引脚与时序表在
> `docs/HARDWARE_PINOUT.md` 与后续 `firmware/` 代码中落地。

---

## 6. 用 TC1034 做 CAN-FD 对端（Linux）

Linux 下 TOSUN SDK 直接访问 `/dev/bus/usb/...`。默认节点是
`root:root 0664`，普通用户调用 `tsapp_connect` 会返回 `2`（Connect failed）。
安装仓库内的 udev 规则即可，不需要每次 `sudo`：

```bash
sudo install -m 0644 tools/udev/99-tosun.rules /etc/udev/rules.d/99-tosun.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=usb
# 规则只对重新枚举的设备生效：拔插一次；或临时放宽当前节点
sudo chmod 666 /dev/bus/usb/001/117   # bus/device 号以 lsusb 为准
```

验证与对端操作：

```bash
python tools/tosun_peer.py --list                 # 打印序列号
python tools/tosun_peer.py --mode listen --print --seconds 10
python tools/tosun_peer.py --mode send --id 0x123 --count 100
python tools/tosun_peer.py --mode send --id 0x322 --fd --brs --dlc 64
```

硬件验收脚本可直接把 TOSUN 当对端（替代 ZQWL，避免其偶发不 ACK）：

```bash
python -m BusSpyTool.tools.hw_acceptance_031 \
  --usb /dev/ttyACM0 --peer tosun \
  --tosun-serial 7035383B263B11BF \
  --arb-kbps 500 --data-kbps 2000 \
  --out docs/evidence/hw
```

`--out` 指向的 evidence 目录仅本地保留，不入库（截图可能含真实信号名与信号定义）。

`--peer tosun` 使用 `tools/tosun_peer.py` 的 `TosunPeer`（ctypes 直连 SDK，
FIFO 接收，过滤错误帧），默认通道 0、500 kbps / 2 Mbps、ISO CAN-FD、
内部 120 Ω 使能；`--no-iso`/`--no-120` 可关闭。`--mode listen` 只收不发，
适合先确认总线物理层。
