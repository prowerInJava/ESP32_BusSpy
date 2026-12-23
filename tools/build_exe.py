#!/usr/bin/env python
# -*- coding: utf-8 -*-
"""Build the BusSpyTool host executable with PyInstaller (onedir)."""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def make_link(parent: str) -> str:
    link = os.path.join(parent, "BusSpyTool")
    if os.path.isdir(link) or os.path.islink(link):
        return link
    if sys.platform == "win32":
        subprocess.run(["cmd", "/c", "mklink", "/J", link, ROOT],
                       check=True, capture_output=True)
    else:
        os.symlink(ROOT, link)
    return link


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dist", default=None)
    parser.add_argument("--windowed", action="store_true", default=True)
    parser.add_argument("--debug", action="store_true",
                        help="带控制台的调试包，输出到 build/debug/")
    args = parser.parse_args()

    platform = "win-x86_64" if sys.platform == "win32" else (
        "linux-x86_64" if sys.platform.startswith("linux") else "macos")
    dist_root = args.dist or (os.path.join(ROOT, "build", "debug")
                             if args.debug
                             else os.path.join(ROOT, "release", "host"))
    dist = os.path.join(dist_root, platform)
    work = os.path.join(ROOT, "build", "host-" + platform)
    os.makedirs(dist, exist_ok=True)

    staging = tempfile.mkdtemp(prefix="busspy-build-")
    link = make_link(staging)
    sep = ";" if sys.platform == "win32" else ":"
    command = [
        sys.executable, "-m", "PyInstaller",
        "--noconfirm", "--clean", "--windowed",
        "--name", "BusSpyTool",
        "--distpath", dist,
        "--workpath", work,
        "--specpath", work,
        "--paths", staging,
        "--collect-submodules", "BusSpyTool",
        "--collect-data", "ttkbootstrap",
        "--collect-submodules", "can",
        "--hidden-import", "ttkbootstrap",
        "--hidden-import", "cantools",
        "--hidden-import", "serial",
        "--hidden-import", "PIL",
        "--hidden-import", "PIL._tkinter_finder",
        "--add-data", os.path.join(ROOT, "data") + sep + "BusSpyTool/data",
        "--add-data", os.path.join(ROOT, "CHANGELOG.md") + sep +
        "BusSpyTool/data",
        "--add-data", os.path.join(ROOT, "HOST_VERSION") + sep +
        "BusSpyTool/data",
        os.path.join(link, "app.py"),
    ]
    if args.debug:
        command.remove("--windowed")
    if sys.platform == "win32":
        command[-1:-1] = ["--icon", os.path.join(ROOT, "data", "app.ico")]
    print(" ".join(command))
    result = subprocess.run(command)
    return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
