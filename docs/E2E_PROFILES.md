# E2E Profile 实现与验证

本文记录 BusSpyTool 的 AUTOSAR E2E 实现范围、位布局、CRC 参数和验证向量。
代码在 `core/e2e.py`，向量在 `tools/e2e_vectors.py`。

## 1. 支持范围

| Profile | CRC | 计数器 | 头部布局 | DataID | 状态 |
|---|---|---|---|---|---|
| 旧式 `PROFILE_G` | CRC8 | 4 bit，模 15，先加后写 | 由 DBC/ARXML 信号定位 | 16 bit，参与 CRC | 上位机 |
| 1 | CRC8/SAE-J1850-ZERO（poly 0x1D, init 0, xor 0） | 4 bit，0..14，先写后加 | CRC 字节 + 计数器/DataID 字节 | BOTH / ALT / LOW / NIBBLE；**默认 LOW(2)** | 上位机 + 固件 pre-TX* |
| 2 | CRC8/AUTOSAR（poly 0x2F, init 0xFF, xor 0xFF） | 4 bit，0..15 | CRC(1) + 计数器低半字节 | DataIDList[16]，按计数器索引 | 上位机 |
| 4 | CRC32/AUTOSAR（poly 0xF4ACFB13，反射） | 16 bit | Length(2 BE) + Counter(2 BE) + DataID(4 BE) + CRC(4 BE) | 显式 32 bit | 上位机 |
| 5 | CRC16/CCITT（poly 0x1021, init 0xFFFF） | 8 bit | CRC(2 LE) + Counter(1) | 16 bit，追加到 CRC 输入 | 上位机 |
| 6 | CRC16/CCITT | 8 bit | CRC(2 BE) + Length(2 BE) + Counter(1) | 16 bit，CRC 输入尾部（BE） | 上位机 |
| 7 | CRC64/XZ（poly 0x42F0E1EBA9EA3693） | 32 bit | CRC(8 BE) + Length(4 BE) + Counter(4 BE) + DataID(4 BE) | 显式 32 bit | 上位机 |
| 11 | CRC8/SAE-J1850-ZERO | 4 bit，0..14 | CRC 字节 + 计数器低半字节 | BOTH / NIBBLE | 上位机 + 固件 pre-TX |
| 22 | CRC8/AUTOSAR | 4 bit，0..15 | CRC(1) + 计数器低半字节 | DataIDList[16] | 上位机 |

\* 固件 pre-TX 仅实现 Profile 1/11 的字节布局；旧式 G 依赖 DBC 信号表，
仍在主机侧计算（`E2EConfig.apply()`）。

## 2. CRC 参数

| 名称 | poly | init | xorout | 参考值（"123456789"） |
|---|---|---|---|---|
| CRC8/SAE-J1850 | 0x1D | 0xFF | 0xFF | 0x4B |
| CRC8/SAE-J1850-ZERO | 0x1D | 0x00 | 0x00 | — |
| CRC8/AUTOSAR | 0x2F | 0xFF | 0xFF | 0xDF |
| CRC16/CCITT | 0x1021 | 0xFFFF | 0x0000 | 0x29B1 |
| CRC32/AUTOSAR | 0xF4ACFB13（反射） | 0xFFFFFFFF | 0xFFFFFFFF | 0x1697D06A |
| CRC64/XZ | 0x42F0E1EBA9EA3693 | 全 1 | 全 1 | 0x995DC9BBDF1939FA |

## 3. 计数器与默认 DataID 模式

- Profile 1 未显式配置 `data_id_mode` 时默认 **2（DATAID_LOW）**；显式 0 仍表示 BOTH。
- Profile 11 默认 **0（BOTH）**；0/3 为有效模式。

### 计数器语义

- **旧式 G**：沿用 IniMap/E40 语义，先 `(counter+1)%15` 再写入，首帧为 1。
- **标准 Profile**：AUTOSAR 语义，先写当前 counter 再自增，首帧为 0；P01/P11
  的 0x0F 为保留无效值，P02/P22 为 0..15。

RX Check 的连续性检查由 `E2EConfig.check_continuity()` 提供：首帧建立基准，
后续 `(rx - last) % mod` 必须为 0（重复）或 ≤ `max_delta`（默认 1），否则
`counter_ok=False`。

## 4. 验证向量

`python -m BusSpyTool.tools.e2e_vectors` 覆盖：

- 6 组 CRC 参考值；
- P01 BOTH/ALT/LOW/NIBBLE、P11 BOTH/NIBBLE 的逐字节输出；
- P02 DataIDList 索引、P22 计数器序列；
- P04/P05/P06/P07 头部与 CRC 逐字节输出；
- `Fault=crc` / `Fault=counter` 故障注入；
- RX 连续性检查（重复、递增、跳变）。

向量来源：`zariiii9003/autosar-e2e`（MIT）与 `handohun/autosar-e2e`（MIT），
经 `canvouch` 的参考测试整理；仅使用公开的测试数据。

## 5. 固件 pre-TX

`E2E_SET (0x17)` 下发最多 16 组配置，周期槽的 `e2e_cfg_idx` 选择组号：

```c
typedef struct __attribute__((packed)) {
    uint8_t  profile;            // 1 / 11
    uint8_t  counter_mod;        // 15（默认）
    uint8_t  byte_offset;        // 保护区起始字节，通常 0
    uint8_t  data_length_bytes;  // 0 = 使用帧长度
    uint16_t data_id;
    uint16_t counter_offset_bits; // 绝对位偏移，P11 NIBBLE 通常 8
    uint8_t  crc_offset_bits;     // 绝对位偏移，通常 0
    uint8_t  data_id_mode;        // 0=BOTH, 3=NIBBLE（P01 也支持 1/2）
    uint8_t  counter_bits;        // 4
    uint8_t  reserved;
    uint32_t counter_init;
} bstp_e2e_entry_t;
```

固件在**每次硬件发送前**回填 counter 与 CRC，因此周期帧的 E2E 字段始终随帧更新，
不受主机线程调度影响。固件只实现 CRC8 的 P01/P11 布局；P02/P22 需要 16 字节
DataIDList，当前由上位机计算。

## 6. 已知限制

- P06 使用 CRC16/CCITT 的参考实现（AUTOSAR 规范中 P06 也常被实现为 CRC24；
  本项目按已验证的参考向量对齐）。
- P02/P22 的 DataIDList 默认全 0；真实项目应从 DBC 注释或 E2E 生成类导入。
- 旧式 G 的 CRC 输入依赖信号顺序与位布局，只能由上位机按数据库计算。
- 固件 pre-TX 只作用于周期槽；一次性 `TX_FRAME` 的 E2E 仍由上位机在发送前计算。
