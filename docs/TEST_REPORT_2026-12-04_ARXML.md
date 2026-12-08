# BusSpyTool ARXML 测试报告

- 日期：2026-12-04
- 平台：Linux `DISPLAY=:1` 可见窗口
- ARXML：`/tmp/busspy_test.arxml`
- 逻辑通道：`ZCU_CANFD1`
- 模拟节点：`BCM`
- 真实硬件：ESP32 USB CDC `/dev/ttyACM1` + USBCANFD `/dev/ttyACM0`
- USBCANFD 对端：20 条 ARXML 报文循环发送

## 1. UI 测试

```bash
python3 -m BusSpyTool.tools.ui_arxml_test \
  --arxml /tmp/busspy_test.arxml \
  --channel ZCU_CANFD1 --node BCM \
  --usb /dev/ttyACM1 \
  --out docs/images/test-2026-12-04-arxml-real --keep
```

结果：

| 用例 | 结果 |
|---|---|
| ARXML 加载 | PASS |
| 通道绑定 `ZCU_CANFD1` | PASS |
| 模拟节点 `BCM` | PASS |
| E2E 自动解析 | PASS，33 条报文 |
| 当前通道报文 | PASS，81 条 |
| Trace 收到真实帧 | PASS，18 个聚合 |
| 信号页自动加载全部报文 | PASS，3400 个信号 |
| E2E TX 报文 | PASS，`BcmZCUCANFD1Fr18` |
| E2E 标签 | PASS，10 组 |
| ARXML 编码 | PASS，64 bytes |
| E2E Protect | PASS |

截图：

![ARXML Trace](images/test-2026-12-04-arxml-real/01_trace.png)

![ARXML 信号页](images/test-2026-12-04-arxml-real/02_signals.png)

![ARXML E2E TX](images/test-2026-12-04-arxml-real/03_e2e_tx.png)

![ARXML 信号编辑](images/test-2026-12-04-arxml-real/04_signal_editor.png)

![ARXML 节点与报文](images/test-2026-12-04-arxml-real/05_arxml_tree.png)

## 2. 命令行测试

ARXML 原生路由元数据与 Python 扫描对比：

```bash
python3 -m BusSpyTool.tools.arxml_meta_diff /tmp/busspy_test.arxml
```

```text
native: 581 frames, 8 channels, 20 nodes in 0.698s
python: 581 frames, 8 channels, 20 nodes in 7.749s
field mismatches: 0
```

## 3. 说明

- ARXML 的逻辑通道都绑定到当前单路物理 CAN-FD 1；
- 信号页现在自动加载当前通道全部报文，不区分 RX-only；
- 方向列来自 ARXML 的 `FramePort_Out/In` 和当前模拟节点；
- E2E 配置从 ARXML 自动解析，不需要 `.py` 生成类；
- DBC 测试报告见 `docs/TEST_REPORT_2026-12-04_DBC.md`。

## 4. 重测（2026-12-08）

使用 0.2.4 固件和 `adcu11.arxml`（517 帧 / 8 通道 / 20 节点）重测：
UI 11/11 passed，native/Python 元数据差分 0 mismatch。
详见 [`TEST_REPORT_2026-12-08.md`](TEST_REPORT_2026-12-08.md)。
