"""Portable 命令行入口的控制台兼容性工具。"""

from __future__ import annotations

import os
import sys

# GUI 宿主以该环境变量声明托管模式；定义在此处是因为该模块同时随模型准备子进程分发。
HOST_MODE_ENV = "BLC_PROGRESS"


def configure_console_encoding() -> None:
    """将当前进程输出切换为 UTF-8，避免旧版 Windows 代码页无法输出中文。

    宿主托管模式下 stdout 是管道，同时切换为行缓冲，保证宿主能实时读到每条日志。
    """
    line_buffered = os.environ.get(HOST_MODE_ENV, "") == "1"
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if not callable(reconfigure):
            continue
        try:
            reconfigure(encoding="utf-8", errors="backslashreplace", line_buffering=line_buffered)
        except (OSError, TypeError, ValueError):
            # 测试捕获器或嵌入式宿主可能不允许修改流配置；此时保留宿主设置。
            continue
