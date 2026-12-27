"""GUI 宿主集成协议 — 结构化进度事件与 stdin 停止命令。

桌面外壳以 ``BLC_PROGRESS=1`` 启动 Launcher 时：

- stdout 在每个阶段边界追加一行 ``BLC_EVENT=<json>``，普通文本日志保持不变；
- stdin 收到一行 ``stop`` 或读到 EOF 时，等同于用户按下 Ctrl+C；
- 子服务输出转发到 stdout，宿主没有控制台也能显示服务日志。

未设置该环境变量时，Launcher 的控制台行为与此前完全一致。
"""

from __future__ import annotations

import json
import os
import sys
import threading
from collections.abc import Iterator
from contextlib import contextmanager
from typing import TYPE_CHECKING, Any

from blc_portable.console import HOST_MODE_ENV

if TYPE_CHECKING:
    from blc_portable.launcher.service_stop import ServiceStop

EVENT_PREFIX = "BLC_EVENT="
STOP_COMMAND = "stop"

_EXTERNAL_STOP = threading.Event()
_ACTIVE_STOP_LOCK = threading.Lock()
_ACTIVE_STOP: ServiceStop | None = None


def host_mode_enabled(environ: dict[str, str] | None = None) -> bool:
    """返回当前进程是否由 GUI 宿主托管。

    :param environ: 可选的环境变量映射，默认读取当前进程。
    :returns: ``BLC_PROGRESS=1`` 时为 True。
    """
    env = os.environ if environ is None else environ
    return env.get(HOST_MODE_ENV, "") == "1"


def reset() -> None:
    """开始一次新的宿主托管启动前清除上一次的停止请求。"""
    _EXTERNAL_STOP.clear()


def emit(event: dict[str, Any]) -> None:
    """向宿主输出一行结构化事件；非托管模式和写入失败都静默忽略。

    :param event: 可 JSON 序列化的事件对象。
    """
    if not host_mode_enabled():
        return
    stream = sys.stdout
    if stream is None:
        return
    try:
        stream.write(EVENT_PREFIX + json.dumps(event, ensure_ascii=False, separators=(",", ":")) + "\n")
        stream.flush()
    except (OSError, ValueError):
        pass


def emit_step(index: int, total: int, state: str, label: str = "") -> None:
    """输出阶段事件。

    :param index: 阶段序号，从 1 开始。
    :param total: 阶段总数。
    :param state: ``start``、``done`` 或 ``failed``。
    :param label: 面向用户的中文阶段名。
    """
    event: dict[str, Any] = {"type": "step", "index": index, "total": total, "state": state}
    if label:
        event["label"] = label
    emit(event)


def external_stop_requested() -> bool:
    """返回宿主是否已请求停止。"""
    return _EXTERNAL_STOP.is_set()


def request_stop() -> None:
    """请求有界收尾：与 Ctrl+C 相同，运行中的服务由主线程统一回收。"""
    _EXTERNAL_STOP.set()
    with _ACTIVE_STOP_LOCK:
        active = _ACTIVE_STOP
    if active is not None:
        active.requested = True


@contextmanager
def active_service(stop: ServiceStop) -> Iterator[None]:
    """登记运行中服务的停止句柄，让宿主的停止命令能触达监管循环。

    :param stop: 当前服务代次的停止句柄。
    """
    global _ACTIVE_STOP
    with _ACTIVE_STOP_LOCK:
        _ACTIVE_STOP = stop
    if _EXTERNAL_STOP.is_set():
        stop.requested = True
    try:
        yield
    finally:
        with _ACTIVE_STOP_LOCK:
            _ACTIVE_STOP = None


def start_stop_watcher() -> bool:
    """启动守护线程读取宿主 stdin；``stop`` 行或 EOF 都视为停止请求。

    :returns: 是否成功启动监听。stdin 不是可读管道时不启动。
    """
    stream = sys.stdin
    if stream is None or stream.closed or stream.isatty():
        return False

    def _read() -> None:
        try:
            for line in stream:
                if line.strip() == STOP_COMMAND:
                    return
        except (OSError, ValueError):
            pass
        finally:
            # 宿主关闭管道（包括异常退出）后不再留下无人管理的服务。
            request_stop()

    threading.Thread(target=_read, name="blc-host-stop", daemon=True).start()
    return True
