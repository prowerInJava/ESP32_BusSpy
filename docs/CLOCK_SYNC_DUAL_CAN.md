# 双路 CAN-FD 时钟同步设计（CAN1 主时钟，CAN2 软件跟随）

> 状态：**方案 B 已完成编译、本机时钟测试和双路固件烧录；外部总线与长时精度验收仍待完成**。
> CAN1 保持主时基，CAN2 通过独立 TBC 采样映射到 CAN1；下文设计目标
> 不代表已经通过精度、掉电恢复或双路周期负载测试。

## 0. 物理时钟与逻辑时基

当前板卡有 **3 个物理 40 MHz 时钟源**：ESP32 模块晶振、CAN1 MCP 模块板载
晶振、CAN2 MCP 模块板载晶振。它们独立运行，不共享晶振。
本文只把逻辑时间戳统一到 **1 个主时基（CAN1 TBC）**，并不是让三颗芯片共用
一个物理时钟。CLKO 是 MCP 的时钟输出，仅用于监测，不参与方案 B 的映射。

## 1. 目标

两路 CAN-FD 的时间戳进入**同一个时间域**：

```text
CAN1 TBC  ── 主时钟
CAN2 TBC  ── 软件映射到 CAN1
```

最终上位机看到的 TX/RX 时间戳都以 **CAN1 TBC** 为基准。

这样不要求两片 MCP 共用晶振，也不要求 PCB 改时钟树；代价是 CAN2
存在独立的 ppm 误差和软件映射误差。

## 2. 时间域

### CAN1：主时钟

```text
master = CAN1 64-bit TBC (extended)
```

CAN1 的 TBC 是本设计的唯一逻辑主时基。

### CAN2：从时钟

```text
can2_local = CAN2 64-bit TBC
can2_master = can2_local_to_master(can2_local)
```

CAN2 的 TBC 只在本控制器内部使用；给上位机、日志、E2E 比较前，统一
映射到 CAN1 时间域。

### ESP timer 的角色

ESP timer 不再是主时钟，只负责：

- 给 CAN1 主时钟提供本地上电基准；
- 周期任务的最终睡眠/忙等；
- 映射计算时的本地参考。

## 3. 同步模型

### 3.1 CAN1 ↔ ESP

保留现有 `clock_sync` 思路：

```text
can1_master = f(esp_timer)
```

采样：

```text
esp_mid = (esp_before + esp_after) / 2
mcp1    = read_tbc(CAN1)
```

估计：

```text
can1_offset_us
can1_ppm
```

### 3.2 CAN2 ↔ CAN1

不要经过 ESP 做两次映射，直接估计 CAN2→CAN1：

```text
can2_master = can2_ref_master +
              (can2_local - can2_ref_local) * master_per_local
```

采样时尽量同时读取两片 TBC：

```text
esp_before
tbc1 = read_tbc(CAN1)
tbc2 = read_tbc(CAN2)
esp_after
```

实现分别记录两次 SPI 读取前后的 ESP 时间，以各自中点补偿顺序读取偏差，
再直接估计 CAN2→CAN1 的 `master_per_local`；比例使用 EWMA 平滑。
单次读取超过 2 ms 的样本丢弃，映射超过 3 秒没有有效采样则失效。

## 4. 当前接口

驱动按物理控制器拆分上下文；`clock_sync` 保存 ESP→CAN1 与 CAN2→CAN1
两份映射，各自包含参考点、比例、采样时间、有效状态和复位代次。

```c
void clock_sync_reset(void);
void clock_sync_invalidate(unsigned index);
bool clock_sync_sample(void);
bool clock_sync_channel_valid(unsigned index);
uint64_t clock_sync_local_to_master(unsigned index, uint64_t local_us,
                                    uint32_t timestamp_generation);
int64_t clock_sync_mcp_to_esp(uint64_t mcp_us);
int64_t clock_sync_esp_to_mcp(int64_t esp_us);
```

约定：

- `index` 是物理索引 0/1，不是 BSTP 端点 0/3；
- `index == 0` 时 `local == master`；
- `index == 1` 时使用 CAN2↔CAN1 映射；
- 驱动在同一锁内采集 TBC 与复位代次；帧与映射代次不一致时返回 `0`；
- 映射无效时返回 `0`，帧时间戳标记为无效，`STAT.clock_valid=false`；
- 不回退到 ESP 或 CAN2 本地时间，以免同一会话混入不同时间域；
- 周期发送等待主时基有效后再恢复，不在失步期间补发积压报文。

## 5. 周期发送

周期槽按 `(channel, slot_id)` 区分，截止时间统一使用 CAN1 主时基：

```c
typedef struct {
    uint8_t channel;              /* BSTP endpoint 0/3 */
    int64_t next_due_master_us;  /* 统一主时基 */
    ...
} cyc_slot_t;
```

调度流程：

```text
now_master = clock_sync_esp_to_mcp(esp_timer_get_time())

到期判断：
  now_master >= slot->next_due_master_us

最终等待：
  due_esp = clock_sync_mcp_to_esp(next_due_master_us)
  esp_timer 忙等到 due_esp

发送：
  CAN1: 读 CAN1 TBC，作为 TX timestamp
  CAN2: 读 CAN2 TBC，映射为 master timestamp 后再回显/上报
```

`CYC_SET` 更新 data 不重置 `next_due_master_us`，保持“改值不扰动相位”。

## 6. TX / RX 时间戳

### RX

```text
CAN1 RX: timestamp = CAN1 TBC
CAN2 RX: timestamp = can2_to_master(CAN2 TBC)
```

### TX

```text
CAN1 TX: timestamp = CAN1 TBC
CAN2 TX: timestamp = can2_to_master(CAN2 TBC)
```

TX 回显继续使用 `F_TX`；上位机无需区分两路的本地 TBC，收到的都是
CAN1 主时域时间戳。

可选增加 HELLO 能力位：

```text
TIME_MASTER_CAN1
```

表示本设备所有 TX/RX 时间戳已统一到 CAN1 主时基。

## 7. 故障与边界

1. **CAN1 不可用**：无法取得新的主时基样本。
   - 临时沿用最近一次有效映射，最多 3 秒；显式复位立即作废映射；
   - 超过有效期后 `STAT.clock_valid=false`，帧时间戳为 `0`；
   - 不要悄悄改用 CAN2 作为主时钟。

2. **CAN1 TBC 回绕/复位**：
   - 保留 64 位扩展；
   - 检测到主 TBC 回退时重建参考点；
   - CAN2 映射同步重建。

3. **CAN2 单独复位**：
   - 只重建 CAN2 的 `ref_local/ref_master`；
   - 不改变 CAN1 主时钟。

4. **两片 MCP 上电时间不同**：
   - CAN1 ready 后可独立建立主映射；CAN2 也 ready 后建立从映射；
   - 第一次 sample 不参与 ppm 估计。

5. **SPI 读取延迟**：
   - 双路采样时用 ESP timer 夹住两次 TBC 读取；
   - 单次 SPI 延迟不进入长期 ppm 估计。

## 8. 代码改造顺序

1. **拆分 MCP 驱动上下文**
   - `mcp2518fd_get(0/1)` 返回两个独立实例；
   - 每个实例保存 SPI device、TBC 扩展状态、互斥锁、
     ready/offline、TDC 等；
   - CAN1 使用 SPI2，CAN2 使用 SPI3，CS/INT 独立。

2. **拆分 clock_sync**
   - 保存 ESP→CAN1 与 CAN2→CAN1 两份映射；
   - `clock_sync_sample()` 采样两路，按物理索引查询有效性；
   - 复位代次防止并发采样重新发布复位前的参考点。

3. **扩展 CYC**
   - slot 增加 `channel`；
   - `next_due` 改为主时基；
   - `CYC_SET` 校验 channel 有效。

4. **统一时间戳**
   - RX/TX 上报前统一 `local_to_master()`；
   - TX echo 时间戳使用主时基；
   - STAT 增加 `channel` 与 `clock_valid`；HELLO 能力位保留为后续选项。

5. **测试**
   - 两路独立 TBC offset/drift 记录；
   - 1 小时跨两路时间戳误差统计；
   - 同一事件从 CAN1/CAN2 同时发出，比较主时域差值；
   - CAN1 复位、CAN2 复位、掉电恢复；
   - 两路同时 20 ms 周期，p99 和 `cyc_miss`。

## 9. 与硬件 CLKO 的关系

方案 B 是**软件同步**，不依赖 CLKO：

- 当前 `CLKO → GPIO14` 只是可选时钟参考；
- 若将来要硬件共享时钟，需改方案 C，给两片 MCP 提供同一 40 MHz
  时钟并同步复位 TBC；
- 方案 B 下，CLKO 可用于测量/验证，不参与映射。

## 10. 验收标准

- CAN1/CAN2 各自 TX/RX 时间戳可在同一主时域比较；
- CAN2 映射误差在目标范围内（建议先在台架上测 1 小时 ppm 和最大偏差）；
- CAN1 故障时不会静默把 CAN2 变成主时钟；
- 20 ms 双路周期 `cyc_miss=0`，p99 不显著劣化；
- 上位机看到的 TX/RX 方向、通道和 timestamp 都能对应到同一 CAN1 时基。

## 11. 当前状态

| 项 | 状态 |
|---|---|
| CAN1 单路 clock_sync | 保留并增加失效处理；本机时钟回归通过 |
| CAN1 主时基周期调度 | 双路适配已编译；双路周期台架验证待完成 |
| TX/RX MCP TBC 时间戳 | 双路统一映射已适配；实机 `clock_valid=True` |
| CAN2 驱动/通道 | 已编译并烧录；端点 3 识别与 Loopback TX/RX 通过 |
| CAN2→CAN1 跟随 | 本机测试通过；实机映射有效，长时误差未测 |
| 外部总线收发 | MFD2/端点 3 ↔ TFD2/CH1 已通过 Classic、FD/BRS 双向与四组 50 帧发送压力测试；MFD1/端点 0 ↔ TFD1/CH0 仍有发送错误，外部链路验收待完成 |
| 双路主时域验收 | 未执行 |
