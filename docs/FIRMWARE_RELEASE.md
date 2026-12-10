# 固件版本与 GitHub Release

## 版本号

固件版本源文件：

```text
firmware/VERSION
```

当前：

```text
0.3.1
```

`firmware/CMakeLists.txt` 会把它写入 ESP-IDF 的 `PROJECT_VER`，因此：

- 启动日志显示 `App version: 0.3.1`；
- `HELLO_ACK` 携带版本字符串；
- 上位机显示的固件版本来自设备上报，不从上位机配置里猜。

固件版本与硬件版本独立递增。BusSpy 产品硬件版本格式为
`BSP-HW-MAJOR.MINOR.PATCH`，当前开发原型按文档标识为 `BSP-HW-0.1.0`；
首版产品 PCB 规划从 `BSP-HW-1.0.0` 开始，详见
[`DESIGN.md`](DESIGN.md)。

后续每个固件 Release 必须注明目标硬件 profile/版本及其 endpoint 清单。
硬件能力发现协议实现后，设备应上报实际 profile 和已装配端点；在此之前，
发布说明按构建配置声明支持的 profile，不能把预留 endpoint 描述为已支持。
上位机功能检测应使用协议版本/能力位/设备清单，不用固件语义版本号猜测端点；
当前 `HELLO_ACK` 尚未携带硬件端点清单，多路能力适配未生效。

## 构建与打包

```bash
tools/build_firmware.sh
tools/package_firmware.sh
```

输出：

```text
firmware/build/busspy.bin
firmware/build/busspy.elf
firmware/build/bootloader/bootloader.bin
firmware/build/partition_table/partition-table.bin
firmware/build/ota_data_initial.bin

firmware/build/release/busspy-0.3.1/
firmware/build/busspy-0.3.1.zip
```

`firmware/build/` 不提交到源码仓库；`tools/package_firmware.sh` 生成 zip 后，
在 GitHub Release 里作为 **Release Asset** 上传。

## GitHub Release 步骤

1. 修改 `firmware/VERSION`；
2. 在 Linux 上执行：

   ```bash
   tools/package_firmware.sh
   ```

3. 在 GitHub 创建 tag，例如 `firmware-v0.3.1`；
4. 新建 Release，上传：

   ```text
   firmware/build/busspy-0.3.1.zip
   ```

5. Release notes 至少写明：
   - 版本号；
   - 目标硬件版本/profile 与已实现的 endpoint（已实现能力发现后同时核对设备上报）；
   - 支持的波特率/模式；
   - 已知限制；
   - 烧录偏移和校验和。

## 不要做的事

- 不要把 `firmware/build/` 整体提交到 git；
- 不要把 `.elf` 当 Release 的唯一资产；
- 不要用应用 USB CDC 烧录（必须用 CH343P）。
