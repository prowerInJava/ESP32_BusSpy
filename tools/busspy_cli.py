#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""以 BusSpyTool 包名启动 cli.py。

仓库目录叫 ESP32_BusSpy，import 用的是 BusSpyTool，`python -m BusSpyTool.cli`
要求目录名对得上。这里做进程内别名，目录叫什么都能跑。
"""
import sys
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).resolve().parent.parent
_pkg = ModuleType("BusSpyTool")
_pkg.__path__ = [str(ROOT)]
sys.modules["BusSpyTool"] = _pkg

from BusSpyTool.cli import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
