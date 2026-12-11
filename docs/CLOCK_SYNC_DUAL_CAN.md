# 双路 CAN-FD 时钟同步设计（CAN1 主时钟，CAN2 软件跟随）

> 状态：**设计规划，尚未实现**。当前固件只有 CAN-FD 1 的
> `clock_sync.c` 单实例；本文说明增加第二路 MCP2518FD 时的目标方案，
> 按“方案 B”执行。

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
              (can2_local - can2_ref_local) * can2_per_can1
```

采样时尽量同时读取两片 TBC：

```text
esp_before
tbc1 = read_tbc(CAN1)
tbc2 = read_tbc(CAN2)
esp_after
```

用 `esp_mid` 把两次 SPI 读取的先后误差压到最小；长时间用 EWMA
估计 `can2_per_can1` 和漂移 ppm。

## 4. 建议的数据结构

把当前全局单实例改成按控制器实例：

```c
typedef struct {
    uint8_t channel;              /* 0 = CAN1 master, 1 = CAN2 follower */
    bool valid;
    uint32_t samples;
    uint64_t ref_master_us;       /* CAN1 TBC at reference */
    uint64_t ref_local_us;        /* this controller TBC at reference */
    double local_per_master;      /* CAN2 local ticks per CAN1 tick */
    int32_t drift_ppm;
} clock_sync_t;
```

建议 API：

```c
void clock_sync_init(void);
bool clock_sync_sample(uint8_t channel);
bool clock_sync_sample_all(void);

uint64_t clock_sync_master_now(void);
uint64_t clock_sync_local_to_master(uint8_t channel, uint64_t local_us);
uint64_t clock_sync_master_to_local(uint8_t channel, uint64_t master_us);
uint64_t clock_sync_master_to_esp(uint64_t master_us);
uint64_t clock_sync_esp_to_master(int64_t esp_us);
```

约定：

- `channel == 0` 时 `local == master`；
- `channel == 1` 时使用 CAN2↔CAN1 映射；
- 映射无效时返回 `0`，调用方回退到 ESP 本地时间并记录错误。

## 5. 周期发送

当前 `cyc_slot_t.next_due_mcp_us` 只有一份。双路后建议改为：

```c
typedef struct {
    uint8_t channel;              /* 0/1 */
    int64_t next_due_master_us;  /* 统一主时基 */
    ...
} cyc_slot_t;
```

调度流程：

```text
now_master = clock_sync_master_now()

到期判断：
  now_master >= slot->next_due_master_us

最终等待：
  due_esp = clock_sync_master_to_esp(next_due_master_us)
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

1. **CAN1 不可用**：CAN2 无法映射到主时基。建议：
   - 回退到 CAN1 最近一次有效映射；
   - 超过有效期后上报 `TIME_SYNC_LOST`，时间戳标记为无效；
   - 不要悄悄改用 CAN2 作为主时钟。

2. **CAN1 TBC 回绕/复位**：
   - 保留 64 位扩展；
   - 检测到主 TBC 回退时重建参考点；
   - CAN2 映射同步重建。

3. **CAN2 单独复位**：
   - 只重建 CAN2 的 `ref_local/ref_master`；
   - 不改变 CAN1 主时钟。

4. **两片 MCP 上电时间不同**：
   - 初始化后等待两边都 ready 再建立映射；
   - 第一次 sample 不参与 ppm 估计。

5. **SPI 读取延迟**：
   - 双路采样时用 ESP timer 夹住两次 TBC 读取；
   - 单次 SPI 延迟不进入长期 ppm 估计。

## 8. 代码改造顺序

1. **拆分 MCP 驱动上下文**
   - 当前 `mcp2518fd.c` 是单实例；
   - 增加 `mcp2518fd_t` 或 channel 参数，保存 SPI device、TBC 扩展状态、
     ready/offline、TDC 等；
   - CAN1 使用 SPI2，CAN2 使用 SPI3，CS/INT 独立。

2. **拆分 clock_sync**
   - 从单例改为 `clock_sync_t can1/can2`；
   - 增加 `sample_all()`；
   - 保留单路兼容 API。

3. **扩展 CYC**
   - slot 增加 `channel`；
   - `next_due` 改为主时基；
   - `CYC_SET` 校验 channel 有效。

4. **统一时间戳**
   - RX/TX 上报前统一 `local_to_master()`；
   - TX echo 时间戳使用主时基；
   - 增加 HELLO 能力位。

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
| CAN1 单路 clock_sync | ✅ 已实现 |
| CAN1 主时基周期调度 | ✅ 已实现 |
| TX/RX MCP TBC 时间戳 | ✅ 已实现 |
| CAN2 驱动/通道 | ❌ 未实现 |
| CAN2→CAN1 跟随 | ⏳ 本文设计 |
| 双路主时域验收 | ⏳ 后续 |
