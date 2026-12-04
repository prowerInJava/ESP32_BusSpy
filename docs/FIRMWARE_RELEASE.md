# 固件版本与 GitHub Release

## 版本号

固件版本源文件：

```text
firmware/VERSION
```

当前：

```text
0.1.0
```

`firmware/CMakeLists.txt` 会把它写入 ESP-IDF 的 `PROJECT_VER`，因此：

- 启动日志显示 `App version: 0.1.0`；
- `HELLO_ACK` 携带版本字符串；
- 上位机显示的固件版本来自设备上报，不从上位机配置里猜。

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

firmware/build/release/busspy-0.1.0/
firmware/build/busspy-0.1.0.zip
```

`firmware/build/` 不提交到源码仓库；`tools/package_firmware.sh` 生成 zip 后，
在 GitHub Release 里作为 **Release Asset** 上传。

## GitHub Release 步骤

1. 修改 `firmware/VERSION`；
2. 在 Linux 上执行：

   ```bash
   tools/package_firmware.sh
   ```

3. 在 GitHub 创建 tag，例如 `firmware-v0.1.0`；
4. 新建 Release，上传：

   ```text
   firmware/build/busspy-0.1.0.zip
   ```

5. Release notes 至少写明：
   - 版本号；
   - 支持的波特率/模式；
   - 已知限制；
   - 烧录偏移和校验和。

## 不要做的事

- 不要把 `firmware/build/` 整体提交到 git；
- 不要把 `.elf` 当 Release 的唯一资产；
- 不要用应用 USB CDC 烧录（必须用 CH343P）。
