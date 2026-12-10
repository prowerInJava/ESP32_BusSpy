#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""
@File         :app_meta.py
@Description  :程序元信息

**版本号暂不启用** —— 等成品做到一定规模再开始管理。届时上位机与固件
分开管理，互不绑定：

    HOST_VERSION       上位机（本程序）的版本，由构建脚本写入
    FIRMWARE_VERSION   ESP32 固件的版本，由设备在 HELLO_ACK 里上报，
                       **不写死在这里** —— 同一个上位机要能连不同版本的固件

在那之前，界面与 CLI 一律显示「开发版」，不编造版本号。
"""

APP_NAME = "BusSpyTool"
DEVICE_NAME = "ESP32-BusSpyTool"
COMPANY = "BusSpy"
AUTHOR = "Jacky Yin"
AUTHOR_EMAIL = "jackhuan@icloud.com"
DESCRIPTION = "多总线分析与仿真工程（通道能力由设备上报）"

# 上位机版本与固件版本独立管理。版本值记录在仓库根目录 HOST_VERSION，
# 打包后文件不存在时回退到这里的默认值。升级时两处一起改。
HOST_VERSION_FILE = "HOST_VERSION"
HOST_VERSION_FALLBACK = "1.0.1.0"
VERSION_LABEL = "开发版"


def _read_host_version() -> str:
    try:
        from pathlib import Path
        base = Path(__file__).resolve().parent.parent
        for path in (base / HOST_VERSION_FILE,
                     base / "data" / HOST_VERSION_FILE):
            try:
                value = path.read_text(encoding="utf-8").strip()
            except OSError:
                continue
            if value:
                return value
    except OSError:
        pass
    return HOST_VERSION_FALLBACK


HOST_VERSION = _read_host_version()

PROTOCOL_NAME = "BSTP"
PROTOCOL_VERSION = 1


def host_version_text() -> str:
    """上位机版本的显示文本，来源是仓库 HOST_VERSION。"""
    return HOST_VERSION or VERSION_LABEL


def firmware_version_text(device) -> str:
    """固件版本的显示文本。来源是设备上报，不是本地常量。"""
    version = getattr(device, "firmware_version", None) if device else None
    return version or "未知"
