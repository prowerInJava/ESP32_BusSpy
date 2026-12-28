# BusSpyTool 上位机版本记录

上位机版本从 **1.0.0.0** 开始，与固件版本（`firmware/VERSION`）独立管理。
当前版本值记录在仓库根目录 `HOST_VERSION`；后续有服务器后再同步到网站/更新服务。

版本格式：`MAJOR.MINOR.PATCH.BUILD`

## 1.3.0.5 — 2026-12-28

- 上位机由 Python 版改为 Rust 版（`busspy-app`）并首次入库，源码在 `rust/`（workspace：`crates/core` 业务核心 + `crates/app` 界面与命令行）；
- 打包形态由 PyInstaller onedir 改为单可执行文件：包内顶层 `BusSpyTool/` 只含 `busspy-app`（Windows 为 `busspy-app.exe`）、`HOST_VERSION`、`CHANGELOG.md`，不再有 `_internal/`。构建、打包与部署步骤见 [`docs/HOST_RELEASE.md`](docs/HOST_RELEASE.md)，原 Python 打包步骤作废；
- 版本号有两个必须同步的来源：仓库根目录 `HOST_VERSION` 与 `rust/crates/core/src/meta.rs` 的 `HOST_VERSION` 常量，只改一处会让 `busspy-core` 单测 `meta::tests::host_version_matches_repo_file` 失败；
- 工程文件改为目录形态 + `dbcache/db*.json` 快照（`PROJECT_VERSION` = 3），读入更高版本会提示部分配置可能被忽略；Python 原版打开会告警，两版工程文件不能互操作；
- `settings.json` 字段与 Python 原版不互通，替换部署后建议删除旧文件让新版重建；
- BLF 时间基准改用整数纳秒（`TIME_ONE_NANS`）；
- 已知缺口（与 Python 原版相比）：`gui/dbdlg.rs` 与 `gui/msgbox.rs` 已实现但未在 `gui/mod.rs` 接线，数据库加载仍是「直接选一个文件、通道号硬编码 0」，通道映射弹窗只能选不能手填；未保存确认、保存失败、原始报文模式、导出失败与空缓冲、导入失败等提示缺失；回放停止会清空缓冲（Python 原版保留），回放期间未置灰连接入口；
- 上位机安装包只保留本地、不入库；固件包才入库。

## 固件 0.7.0 — 2026-12-25

- 周期发送改为有界流水线：最多 6 帧在途（`CYC_INFLIGHT_MAX`，小于 TXQ 深度 8，保证总线探测仍能找到空对象），下一帧的 SPI 准备与上一帧上总线重叠；只有控制器报告队列为空才结算为「已发出」，`tx_frames`、总线占用时间、抖动样本与回显都在结算时记账；队列里出现已发送失败的对象或被冲掉时整批按丢弃结算，没上总线的帧不再算进 `tx` 与回显；等待 TXQ 空槽期间释放设备锁，不挡 RX；新增 `mcp2518fd_txq_reserve_when_free`（一次突发读 `CiTXQSTA`+`CiTXQUA`，遇到死对象冲队列并返回 `ESP_ERR_INVALID_STATE`），移除 `txq_reserve` / `txq_reserve_batch` / `txq_lock` / `txq_unlock`；
- `cyc_defer` 修正为「每次到期只记一次」：同一帧在后续 pass 里继续到期不再重复累加（原来每次 pass 都加一遍，导致 800~1000/s 的虚高）；
- 新增总线无应答保护：控制器进入 error-passive / bus-off（TEC 或 REC ≥ 128，或 TREC 错误位）或总线探测失败时暂停周期发送、清空 TXQ、重新对齐截止时间，统计 `cyc_suspend_count` / `cyc_suspend_us`，恢复后继续；`cyc_miss` 等计数器改为饱和累加，不再无界增长；
- 每通道周期槽位 32 → 128（`MAX_CYC_SLOTS`）；每轮 pass 的两次全表遍历同时限制在实际使用的槽位范围内（`cyc_scan_limit`），否则 128 槽的遍历本身比发一帧还贵，单槽 1 ms 的每轮开销会多出约 230 µs；
- STAT 的 `uptime_us` 改用设备真实运行时间（原来填的是主时钟，会被上位机当运行时长与速率基准）；STAT 尾部追加 `cyc_defer` / `cyc_drop` / `txq_flush` / `txq_dropped` / `cyc_reject` / `proto_reject` / `cyc_suspend_ms` 与挂起标志位（上位机按长度容错解析，追加字段不影响旧解析）；
- 之前静默的失败改为可见：槽位表满、未知槽位、通道未就绪、周期记录被截断或超长、包版本不符或负载超过 `BSTP_MAX_PAYLOAD`（512）都计数并限频告警（`cyc_reject` / `proto_reject`），RX 循环遇到超长包按整包头跳过而不是逐字节重同步；
- 总线探测（`0x7F0`）：确认窗口 3 ms → 8 ms；排空超时按「无法判定」处理——周期帧会排在探测帧后面，超时不再误判成探测失败而挂起健康的通道；通道健康且正在发周期帧时探测让位（周期帧离队本身就是有应答的证据），一旦出现故障、挂起或探测失败计数立即恢复探测；
- 修正每通道时钟映射：映射快照补上 ESP 参考时刻（`clock_sync_map_t.esp_ref`）。第二通道原来拿控制器 TBC 当 ESP 参考做换算，到期判定整体偏移，表现为第二通道交付率只有 0.84；修正后与第一通道一致；
- OLED 脏页刷新：只写变化的页，新增 `oled_last_pages()` / `oled_last_flush_us()` 可查；台架实测状态刷新 8 页 → 4 页、约 30 ms → 15.3 ms。I2C 仍是 400 kHz：1 MHz 只需改 `OLED_I2C_FREQUENCY_HZ` 一行，但超出 SSD1306 数据手册的 400 kHz 上限，且台架上无法目视确认面板是否正常显示，所以没有改。

台架实测（内部回环，Linux 真实硬件，固件 0.7.0 终版）：

- 同通道 12 槽（8×10 ms + 2×5 ms + 2×2 ms，约 2200 帧/秒，硬件过滤挡掉自收帧）交付率中位数：0.6.0 为 ep0 0.8965 / ep3 0.9659；0.7.0 串行版（一次只排一帧）为 ep0 0.8524 / ep3 0.7122；0.7.0 流水线版（时钟映射修正前）为 ep0 0.9964 / ep3 0.8432；0.7.0 终版为 ep0 0.9966 / ep3 0.9997；
- 验收场景（硬件过滤挡掉自收帧，各 20 s）：单槽 1 ms ep0 miss 0、ep3 miss 0（p99 667 / 523 µs）；1 ms + 4×100 ms 丢帧 ep0 12/21509 = 0.056%、ep3 2/21560 = 0.009%（判据 ≤ 0.1%）；单槽 500 µs 交付率 0.67，只记录不作验收项；
- 不加硬件过滤（自收帧也经 SPI 读回）时同一批用例会变差：单槽 1 ms ep0 miss 12、ep3 miss 2（20 s），12 槽 ep0 丢帧 1.4%，且 ep3 上位机链路饱和（回显丢 4.3 万帧）。原因是同一控制器上 RX 读回与 TX 抢 SPI 和设备锁，属于已知限制；
- 冒烟：单槽 10 ms 的 miss / defer / drop 全 0；128 槽全部生效、第 129 个可见拒绝（`cyc_reject` +1）；越限与截断报文可见且会话存活；无 ACK 时挂起、`tx` 与 `miss` 冻结、计数器有界；回到回环后自动恢复。


## 固件 0.6.1 — 2026-12-24

- 周期发送路径去掉「固定 1000 µs 预算内 break」：同一相位同时到期的槽位在一轮 pass 内全部处理，只保留 4 ms 兜底（`CYC_PASS_CAP_US`），并按 `cyc_rr` 轮转起始位置，兜底触发时不再固定饿死同一批槽；
- 每轮 pass 只取一次时钟映射快照和一次控制器状态判定（新增 `clock_sync_snapshot` / `clock_sync_map_esp_to_mcp` / `clock_sync_map_mcp_to_esp` 与单锁的 `mcp2518fd_can_transmit`），不再每帧重复取自旋锁并做 double 换算；
- 计数器、极值与抖动样本改为 pass 级累加、末尾一次临界区提交，`rgb_status_note_tx()` 改为每 pass 一次；
- 新增诊断：`cyc_commit_us` / `cyc_commit_max_us`（提交截止时间与 E2E 的耗时）、`txq_spin`（等待 TXQ 空槽的额外轮询次数），`stat <ch>` 的 `cyc_prof2` / `cyc_max` 同步扩展；
- 台架实测数据待刷写后补录。

## 1.3.0.4 — 2026-12-23

- 修复波形页在大窗口下严重卡顿：Tk 画宽线走另一条光栅路径，实测同样 4000 个顶点线宽 1 只要 0.6 ms、线宽 2 要 55 ms，175% 缩放下 60 秒窗口重绘一次从约 5 ms 涨到 500 ms 以上，UI 线程被占满、接收线程抢不到 GIL 才真丢帧；曲线线宽恒为 1；
- 修复 BLF / ASC 通道号错位：python-can 的 BLFReader 与 ASCReader 都已把文件通道号减 1，旧代码只对 ASC 加回来，文件通道 2 及以上读入时错位；导出时又重复加 1，写进文件的通道号是「端点 + 2」；现在导入统一加回、导出不再重复加 1，文件通道号 = 端点 + 1；
- 兼容性提醒：旧版本导出的 BLF 文件通道号是「端点 + 2」，按新约定读入会偏 1，需要在回放通道映射对话框里手动纠正。

## 1.3.0.3 — 2026-12-22

- 新增 Trace 导出 BLF：Trace 页工具栏「导出…」可选 CSV / BLF，文件菜单同步增加「导出 Trace 为 BLF…」；
- 新增外部 ASC / BLF 导入回放：导入时把文件通道映射到数据库端点，结合已加载数据库解码，帧进 Trace、信号页和波形；回放控制条支持暂停 / 继续、倍速（0.25x ~ 4x 与最快）、单步前进 / 后退、跳到开头、进度条跳转和循环；回放期间自动断开设备并禁用「连接」，不向总线收发任何报文；
- 波形游标新增取值提示：游标处画出各曲线标记点，提示框列出时间与每条曲线的数值；
- 修复多屏下弹窗开错屏幕与底部按钮被挤压：添加监视信号、选择报文、编辑信号、回放通道映射四个弹窗改为按父窗口居中（落在父窗口所在显示器），底部按钮优先占位，窗口尺寸按当前缩放比例换算；
- 回放与 BLF 读写依赖 `python-can`，打包脚本收录 `can` 子模块，并新增 `--debug` 调试包（带控制台，输出到 `build/debug/`）。

## 1.3.0.2 — 2026-12-21

- 修复 Windows 下识别不出 CDC 接口号的问题：pyserial 的 `location` 形如 `1-7:x.2`，原解析只认 `MI_xx` 与 `:1.N`，固件日志口 CDC1 因此与协议口 CDC0 同名并列，选中日志口后设备不响应 HELLO；`SerialTransport._cdc_interface_number` 增加 `:x.N` 解析，候选列表只保留 `BusSpy USB CDC0`。

## 1.3.0.1 — 2026-12-16

- ARXML 里只有帧端口、没有信号定义的对端帧，信号改从对齐用的 DBC 取（`_signal_messages` 按 `(通道, ID, 扩展位)` 记录信号来源，`decode` / `encode` 都走解析到的报文），发送页「信号编辑…」不再出现空列表；
- 解析缓存键新增结构版本号，结构变化后旧缓存自动失效，不会再下发没有信号定义的报文；
- 发送页「信号编辑…」可直接编辑当前已选报文，不必重新「从数据库选…」；
- 信号编辑框把 E2E 的 CRC / counter 标为「E2E 自动生成」并禁止手改；
- Trace / 信号页 / 波形页新增「节点」列，并按发送方节点角色着色（绿色模拟、黄色监视，与数据库树同一套配色），节点角色变更后即时刷新；角色 tag 只设底色，不盖掉 Trace 的方向 / 错误前景色和曲线颜色；
- 信号选择弹窗的 Ctrl+A 改为全选最近一次用过的列表，焦点在搜索框时也生效（不再只选中文本）；程序化全选报文后会主动刷新信号列表；
- 编码时未使用位按 ARXML 声明的 `UNUSED-BIT-PATTERN` 填充，信号来自对齐 DBC 时不再沿用 DBC 的 0xff（改的是报文副本，不动共享的 cantools 报文）；
- `SignalInfo` 新增 `initial`（`GenSigStartValue` / `INITIAL-VALUE`），信号编辑框在没有当前值时按数据库初值预填；解析缓存结构版本号 2 → 3。

## 1.3.0.0 — 2026-12-16

- 数据库解析结果新增 pickle 缓存（`<可写目录>/dbcache/<sha1>.pkl`，键含上位机版本，解析失败与 native 后端不缓存）：ADCU 冷启动 17.0 s，缓存命中 2.5 s；
- 新增 ARXML 通道映射（`channel_map`）：一个硬件端点只能一对一映射一个 ARXML 通道，未映射通道不解码但仍可手动发送；`ChannelMapDialog` 取代原网络对话框，数据库树逐条列出映射与“未映射（不解码）”；
- Signal 页只列已映射通道的报文，提示改为引导到「数据库 -> 通道映射…」；
- Trace 固定模式改为只重绘有变化的行（`tracebuf.drain_dirty()`），刷新成本与总线负载无关；
- 弹窗未指定 parent 时默认挂在主窗口上（`_default_parent`），主窗口在副屏时弹窗不再落到主屏；新增 `center_on_parent` / `monitor_work_areas` / `fit_tree_rowheight`；
- `settings.json` 新增 `auto_open_project` / `window_geometry_scale` / `ui_scale`；
- 重建 Linux native 解析库 `libbusspy_db.so`；
- 工具：HW-08 门禁调整——500 µs 双向记为 INFO（极限工况，不计入 pass/fail），1 ms 仍按 pass/fail 判；UI 周期项判据为单槽 miss=0、同通道多槽允许 ≤0.1%；`overnight_test.py --peer-backend {zqwl,tosun}`；`tosun_peer.py --channels` 支持一次配置多通道；新增 `busspy_cli.py` / `cli_session_test.py` / `overnight_suite.py` / `ui_session_test.py`；
- `.gitignore` 忽略 `dbcache/` 与 `BusSpyTool/dbcache/`，`sync_linux.py` 跳过 `dbcache`。

## 固件 0.6.0 — 2026-12-16

- 周期发送改为先预留 TXQ 槽位再提交（`mcp2518fd_txq_reserve` / `send_queued_at` / `txq_drain_result`）：E2E 计数器与截止时间只在保证入队后才提交，入队失败记 `cyc_defer`（推迟到下一轮）或 `cyc_drop`（丢弃）；
- 周期唤醒定时器改由中断分发（`CONFIG_ESP_TIMER_SUPPORTS_ISR_DISPATCH_METHOD=y`），新增 `cyc_isr_late_max_us` 记录最坏中断延迟；miss 按相位网格累计，跳过几个周期就记几个；
- RX 任务在临近周期截止 250 µs 内不读帧（`CYC_RX_GUARD_US`），避免一次帧读取横跨截止把周期任务拖两次；
- MCP2518FD TXQ 深度 1 → 8；UINC 与 TXREQ 合并为一次写；one-shot 死帧用 FRESET 清队列并计数（`txq_flush_count`）；删除 `mcp2518fd_receive_batch`；
- 任务优先级调整：bstp 任务 9 → 7、TinyUSB 10 → 5，USB 任务不再跨周期截止占核；
- `stat <ch>` 新增 `cyc_drop` / `cyc_defer` / `cyc_prof` / `cyc_prof2` / `cyc_max`；
- 台架实测（TOSUN TC1034 对端 ACK，500 kbps 仲裁 / 2 Mbps 数据）：单槽 1 ms 零丢帧（p99 ≈ 470 µs）、单槽 2 ms 零丢帧；同通道 1 ms + 4×100 ms 多槽仍有少量掉槽（20 / 20800）；0.5 ms 做不到（单帧 send ≈ 395 µs + echo ≈ 409 µs 已吃满周期），按极限工况记录。

## 1.2.0.1 — 2026-12-15

- 数据库节点新增绿色模拟、黄色监视、无色忽略三态；黄色节点支持不发送报文的软件 Override，并被下一真实帧覆盖；
- Signal 页支持“所有通道”和显式 ARXML 通道选择，信号选择弹窗支持 Ctrl+A；
- Graph 按物理通道和数据库隔离同 ID 信号，忽略无效零时间戳；
- Trace 分离 RX/TX 周期，并在时钟无效时给出提示；
- 修复 STAT 不刷新及 Wi-Fi 开关未等待 ACK 的问题，设备命令改为等待对应 `CTRL_ACK`；
- 方向过滤菜单统一使用 ttkbootstrap；
- ARXML 帧端口路径里的 ECU 名作为权威发送方 / 接收方，端口不带 ECU 时才退回帧名前缀推断（Python 与 native 规则一致）；
- 新增 DBC 目录对齐（`core/dbc_align.py`）：按名字、再按 `(frame_id, 扩展位)` 匹配，DBC 覆盖发送方、接收方取并集、补进 ARXML 里没有的报文和附加总线，规则与自动化测试框架一致；
- 数据库加载改为四选一：仅 ARXML、仅 DBC（含 KCD / SYM）、ARXML + DBC 对齐、不加载数据库（原始报文模式）。

## 固件 0.5.0 — 2026-12-15

- 修复 RX FIFO 静默丢帧：缓存的 `CiFIFOCON1` 里残留 `FRESET`，每次接收的 UINC 写入都会复位 RX FIFO 并丢掉队列里其余帧，且不产生溢出计数；现在与 TXQ 一样清除 bit8/9/10；
- 修复 one-shot 发送死锁：TXQ 里已发送失败的报文（TxAttemptIF / TxError / TxLostArbitration / TxAborted）视为可复用槽位，不再无限等待队列排空；
- 更正 `mcp2518fd_set_offline()` 注释（写的是 `FRESET`，不是 `TXABT`）；
- 1 ms / 0.5 ms 双向高负载验收（HW-08）仍未通过，剩余 miss 来自设备周期发送侧。

## 固件 0.4.5 — 2026-12-15

- 周期任务只在槽位到期时获取 CAN/控制器锁，消除空槽扫描造成的 1 ms 发送瓶颈；
- MCP2518FD SPI 改为轮询发送，TXQ 等待由 1 ms tick 改为 20 μs 轮询；
- USB TX 回显不再触发控制/STAT 的长重试，避免周期发送被 bulk RX 队列阻塞；
- 验收新增双路 1 ms 收发，并尝试单路、双路 0.5 ms 双向并发。

## 固件 0.4.4 — 2026-12-15

- USB TX 队列满时，控制与 STAT 包短暂重试并优先于批量 RX，避免统计和控制命令退回 UART 后丢失；
- 版本号按 bugfix 规则从 0.4.3 升至 0.4.4，继续发布 single/dual × sleep/no-sleep 四个变体。

## 1.2.0.0 — 2026-12-14

- `DEVICE_INFO` 新增电源策略 TLV，区分 `auto-sleep` 与 `no-sleep`；
- 关于页、底部连接状态和工程硬件快照显示设备上报的电源策略；
- 旧固件未上报该字段时显示“电源策略未知”，不按版本推断。

## 固件 0.4.3 — 2026-12-14

- 新增 single/dual MCP2518FD 与 sleep/no-sleep 正交构建变体，每版发布四个固件包；
- 恢复 `BSP-HW-0.1.0` 单路编译配置，单路仅上报端点 0，双路上报端点 0/3；
- `no-sleep` 同时禁用 MCP 5V 缺失和全通道 NO ACK 两条自动深休眠路径，适合台架无人值守；
- 四变体使用独立 ESP-IDF 构建目录与 sdkconfig，固件包统一输出到 `firmware/build/`；
- `developRD` 保持唯一主线，`build/single-mcp` / `build/dual-mcp` 仅作长期构建分支，禁止合入 `main`。

## 固件 0.4.2 — 2026-12-14

- 修复 `CTRL_DOWNLOAD` 重启前未清理 TinyUSB/USB PHY 的问题；
- 明确本板软件下载后需使用 CH343P 烧录，原生应用 CDC 不会枚举成 ROM 设备；
- `--after=watchdog-reset` 通过 CH343P 烧录后自动回到应用。

## 1.1.0.1 — 2026-12-14

- 固件升级至 0.4.1，硬件标识保持 `BSP-HW-0.2.0`；
- 原生 USB 增加第二个 CDC：CDC0 承载 BSTP 与文本命令，CDC1 镜像文本日志，OTG-only 连接也能查看日志；
- 上位机串口发现仅选择 BusSpy CDC0/interface 0，避免把 CDC1 日志口当作 BSTP 数据口；
- 修正 OLED/WS2812 状态机：启动未确认时显示 `WAIT BUS`，`NO ACK` 在控制器自动复位后保持，直到探针确认；
- `WAIT BUS` 改为青色，全部通道 `OFFLINE` 时关闭 RGB；
- 两路长时间无主机且持续 `NO ACK` 120 秒后进入深休眠，OLED 清晰显示 `NO ACK / SLEEP`；
- 修复深休眠约 2 秒后自行唤醒的问题，BOOT 唤醒脚改用 RTC 域上拉；
- Profile 1 CRC8 helper 默认使用 `data_id_mode=2`，并补充参考向量。

## 1.1.0.0 — 2026-12-11

- 适配双 MCP2518FD：CAN-FD1/端点 0 与 CAN-FD2/端点 3 独立配置、统计、过滤、复位、周期发送和 E2E；
- BSTP 上报双端点清单，STAT 保留旧布局并追加通道与时钟有效标志；
- CAN2 时间戳映射到 CAN1 主时基，复位代次不匹配或映射失效时返回 0；
- GUI、CLI 和模拟设备支持按物理端点选择通道，未知端点不再回退到 CAN-FD1；
- 统计页提供独立通道选择，单通道设备自动置灰；Trace 通道右键支持开启、关闭、复位和配置；
- 底部状态栏同时显示每个 CAN 通道的状态、负载与收发计数，不再跟随隐藏控制通道；
- 修复 GraphPage 在接收线程读取 Tk 变量导致同步发送等待 TX_ACK 超时的问题；
- 固件升级至 0.4.0，硬件标识升级为 `BSP-HW-0.2.0`；Ubuntu 实机双通道验收 10/10 通过，外部总线长时验收仍待完成。

## 1.0.1.0 — 2026-12-10

- Trace 与信号页支持双击信号值内联编辑，回车立即发到总线；
- 非法值或超出范围时不发送，显示保持原值；
- E2E 报文的 CRC/counter 信号只读，由 E2E 引擎自动生成；其他信号
  （包括 Update Bit）可手改；
- 读到的信号被下一条接收帧覆盖，符合实时监视语义；
- 左侧数据库树支持多选，右键可把选中报文/信号加入发送列表或信号监视；
- 信号页「添加信号…」支持多选报文，再勾选信号；
- 报文列表、发送页和信号页显示该报文自带的 E2E Profile；
- 「帮助 → 历史变更记录」显示本文件；
- 菜单栏跟随主题、界面缩放即时生效、关于页显示设备上报的硬件与端点。

## 1.0.0.0 — 2026-12-10

首个纳入版本管理的上位机版本。

- BSTP v1 上位机：USB CDC / UDP 传输、模拟设备、Trace、发送、信号、统计、以太网页；
- DBC/ARXML 数据库、E2E（旧式 G 与标准 Profile 1/2/4/5/6/7/11/22）；
- 设备能力发现（`DEVICE_INFO`）、端点 gating、工程 v2 硬件快照；
- 新增 Wi-Fi 设置对话框（射频开关 + 2–20 dBm 滑动条，开启前警告）；
- 菜单栏跟随主题切换，界面缩放即时生效；
- 「设备 → 进入下载模式…」配合固件 `CTRL_DOWNLOAD` 实现免按键烧录；
- 关于界面显示硬件型号/端点/profile，全部来自设备上报。
