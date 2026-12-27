"""GUI 宿主集成协议测试 — 结构化事件、stdin 停止命令与非托管模式的零副作用。"""

from __future__ import annotations

import io
import json
import os
import sys
import threading
import time
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

if TYPE_CHECKING:
    from _pytest.capture import CaptureFixture
    from _pytest.monkeypatch import MonkeyPatch

# 添加 portable 模块到路径 (与 test_launcher_entrypoint.py 一致)
_src_dir = Path(__file__).resolve().parent.parent / "src"
if str(_src_dir) not in sys.path:
    sys.path.insert(0, str(_src_dir))

from blc_portable.launcher import host_link  # noqa: E402


@pytest.fixture(autouse=True)
def _clean_host_state(monkeypatch: MonkeyPatch):
    """每个测试前后都清掉停止请求，避免跨测试泄漏。"""
    monkeypatch.delenv(host_link.HOST_MODE_ENV, raising=False)
    host_link.reset()
    yield
    host_link.reset()


def _events(output: str) -> list[dict[str, Any]]:
    return [json.loads(line.removeprefix(host_link.EVENT_PREFIX)) for line in output.splitlines() if line.startswith(host_link.EVENT_PREFIX)]


def test_host_mode_reads_opt_in_env(monkeypatch: MonkeyPatch) -> None:
    assert host_link.host_mode_enabled({}) is False
    assert host_link.host_mode_enabled({host_link.HOST_MODE_ENV: "1"}) is True
    assert host_link.host_mode_enabled({host_link.HOST_MODE_ENV: "true"}) is False
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    assert host_link.host_mode_enabled() is True


def test_emit_is_silent_outside_host_mode(capsys: CaptureFixture[str]) -> None:
    host_link.emit({"type": "ready"})
    host_link.emit_step(1, 6, "start", "释放程序文件")
    assert capsys.readouterr().out == ""


def test_emit_writes_one_compact_json_line_per_event(capsys: CaptureFixture[str], monkeypatch: MonkeyPatch) -> None:
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    host_link.emit_step(2, 6, "done", "准备 Python 环境")
    host_link.emit({"type": "ready", "url": "http://127.0.0.1:8000"})

    lines = capsys.readouterr().out.splitlines()
    assert lines == [
        'BLC_EVENT={"type":"step","index":2,"total":6,"state":"done","label":"准备 Python 环境"}',
        'BLC_EVENT={"type":"ready","url":"http://127.0.0.1:8000"}',
    ]


def test_stop_watcher_requests_stop_on_command_and_on_eof(monkeypatch: MonkeyPatch) -> None:
    class Handle:
        requested = False

    monkeypatch.setattr(sys, "stdin", io.StringIO("  stop \nignored\n"))
    assert host_link.start_stop_watcher() is True
    assert host_link._EXTERNAL_STOP.wait(timeout=5)

    handle = Handle()
    with host_link.active_service(handle):  # type: ignore[arg-type]
        host_link.request_stop()
        assert handle.requested is True, "停止请求必须触达已登记的服务句柄"

    # 进入服务阶段之前就已经请求停止时，句柄必须立即带上停止标记。
    late = Handle()
    with host_link.active_service(late):  # type: ignore[arg-type]
        pass
    assert late.requested is True

    host_link.reset()
    monkeypatch.setattr(sys, "stdin", io.StringIO(""))
    assert host_link.start_stop_watcher() is True
    assert host_link._EXTERNAL_STOP.wait(timeout=5), "stdin EOF 必须视为宿主已离开"


def test_stop_watcher_skips_tty_and_closed_stdin(monkeypatch: MonkeyPatch) -> None:
    class Tty(io.StringIO):
        def isatty(self) -> bool:
            return True

    monkeypatch.setattr(sys, "stdin", Tty())
    assert host_link.start_stop_watcher() is False
    monkeypatch.setattr(sys, "stdin", None)
    assert host_link.start_stop_watcher() is False
    time.sleep(0.2)
    assert not host_link.external_stop_requested()


def test_setup_aborts_promptly_on_external_stop_and_reaps_child(tmp_path: Path, monkeypatch: MonkeyPatch) -> None:
    from blc_portable.launcher.main import _run_setup

    # 用心跳而不是 pid_exists 判断子进程是否被回收：全量测试时系统进程创建频繁，PID 可能被复用。
    heartbeat = tmp_path / "heartbeat"
    code = (
        "import os,time,pathlib\n"
        "beat = pathlib.Path(os.environ['PID_MARKER'])\n"
        "while True:\n"
        "    beat.write_text(repr(time.monotonic()))\n"
        "    time.sleep(0.1)\n"
    )
    threading.Timer(1.0, host_link.request_stop).start()
    started = time.monotonic()
    with pytest.raises(KeyboardInterrupt):
        _run_setup([sys.executable, "-c", code], env={**os.environ, "PID_MARKER": str(heartbeat)}, timeout=60, stage="安装依赖")
    assert time.monotonic() - started < 10, "宿主停止后必须在轮询间隔内中止，而不是等子进程自然结束"

    def beat() -> float:
        return float(heartbeat.read_text())

    first = beat()
    time.sleep(0.4)
    assert beat() == first, "宿主停止后子进程必须已被回收，心跳不能再前进"


def test_provisioner_stops_when_callback_requests_it(monkeypatch: MonkeyPatch) -> None:
    from blc_portable.launcher import progress

    monkeypatch.setattr(progress, "STOP_CALLBACK", lambda: True)
    with pytest.raises(KeyboardInterrupt):
        progress.run_provisioner([sys.executable, "-c", "import time;time.sleep(30)"], cwd=os.getcwd(), env=dict(os.environ))


def test_provisioner_stops_promptly_during_active_progress_stream(monkeypatch: MonkeyPatch) -> None:
    """活跃下载持续输出进度事件时，STOP_CALLBACK 也必须在循环顶部立即生效，而非等 queue.Empty。"""
    from blc_portable.launcher import progress

    stop_flag = threading.Event()
    monkeypatch.setattr(progress, "STOP_CALLBACK", stop_flag.is_set)
    # 每 0.05 秒吐一次进度事件，绝不触发 events.get(timeout=1) 的 Empty。
    script = (
        "import json,sys,time\n"
        "for i in range(400):\n"
        "    print('BLC_MODEL_PROGRESS=' + json.dumps({'phase':'download','label':'model.bin','completed':i*1024,'total':409600,'unit':'B'}), flush=True)\n"
        "    time.sleep(0.05)\n"
    )
    threading.Timer(0.3, stop_flag.set).start()
    started = time.monotonic()
    with pytest.raises(KeyboardInterrupt):
        progress.run_provisioner([sys.executable, "-c", script], cwd=os.getcwd(), env=dict(os.environ))
    assert time.monotonic() - started < 3.0, "活跃进度流中停止请求必须在短时间内中断，不能拖到超时"


def test_progress_display_emits_structured_progress_callback(monkeypatch: MonkeyPatch) -> None:
    from blc_portable.launcher import progress

    received: list[dict[str, Any]] = []
    monkeypatch.setattr(progress, "PROGRESS_CALLBACK", received.append)
    stream = io.StringIO()
    display = progress.ProgressDisplay(stream=stream)
    display.update({"phase": "download", "label": "model.onnx", "completed": 50 * 1024**2, "total": 100 * 1024**2, "unit": "B"})
    display.render(force=True)

    assert len(received) >= 1
    latest = received[-1]
    assert latest["phase"] == "download"
    assert latest["label"] == "model.onnx"
    assert latest["percent"] == 50.0
    assert latest["unit"] == "B"


def test_emit_starts_new_line_after_partial_stdout_write(capsys: CaptureFixture[str], monkeypatch: MonkeyPatch) -> None:
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    host_link.reset()
    host_link.write_stdout("partial log without newline")
    host_link.emit({"type": "ready", "url": "http://127.0.0.1:8000"})

    lines = capsys.readouterr().out.splitlines()
    assert lines == [
        "partial log without newline",
        'BLC_EVENT={"type":"ready","url":"http://127.0.0.1:8000"}',
    ]


def test_concurrent_write_stdout_and_emit_never_interleave_protocol_lines(monkeypatch: MonkeyPatch) -> None:
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    host_link.reset()
    buf = io.StringIO()
    monkeypatch.setattr(sys, "stdout", buf)

    def writer() -> None:
        for i in range(100):
            host_link.write_stdout(f"service log line {i}\n")

    def emitter() -> None:
        for i in range(100):
            host_link.emit({"type": "trace", "message": f"trace {i}"})

    t1 = threading.Thread(target=writer)
    t2 = threading.Thread(target=emitter)
    t1.start()
    t2.start()
    t1.join()
    t2.join()

    lines = buf.getvalue().splitlines()
    events = [json.loads(line.removeprefix(host_link.EVENT_PREFIX)) for line in lines if line.startswith(host_link.EVENT_PREFIX)]
    assert len(events) == 100
    assert not any(host_link.EVENT_PREFIX in line and not line.startswith(host_link.EVENT_PREFIX) for line in lines)


def test_run_launcher_emits_step_lifecycle_in_host_mode(
    tmp_path: Path, monkeypatch: MonkeyPatch, capsys: CaptureFixture[str]
) -> None:
    from blc_portable.launcher import main as launcher_module

    from config.launcher_settings import LauncherConfig

    source_dir = tmp_path / "runtime" / "releases" / "x"
    source_dir.mkdir(parents=True)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    monkeypatch.setattr(launcher_module, "get_app_root", lambda: tmp_path)
    monkeypatch.setattr(launcher_module, "get_current_release_dir", lambda: None)
    monkeypatch.setattr(launcher_module, "install_source_from_payload", lambda _root: source_dir)
    monkeypatch.setattr(launcher_module, "ensure_env", lambda *_args: None)
    monkeypatch.setattr(launcher_module, "prepare_venv", lambda _root: tmp_path / ".venv" / "python.exe")
    monkeypatch.setattr(launcher_module, "install_dependencies", lambda *_args, **_kwargs: None)
    monkeypatch.setattr(launcher_module, "prepare_models", lambda *_args, **_kwargs: {"source": "already_installed", "network_requests": 0})
    monkeypatch.setattr(launcher_module, "_run_service", lambda *_args, **_kwargs: 0)
    monkeypatch.setattr(launcher_module, "_ensure_web_port_available", lambda _port: None)
    monkeypatch.setattr(launcher_module, "_media_tools", lambda *_args: {})
    monkeypatch.setattr(launcher_module, "load_launcher_config", lambda *_args, **_kwargs: LauncherConfig(web_port=8000))
    monkeypatch.setattr(host_link, "start_stop_watcher", lambda: False)

    args = launcher_module.build_parser().parse_args([])
    assert launcher_module.run_launcher(args) == 0

    events = _events(capsys.readouterr().out)
    steps = [(event["index"], event["state"]) for event in events if event["type"] == "step"]
    assert steps == [(index, state) for index in range(1, 7) for state in ("start", "done")]
    assert all(event["label"] for event in events if event["type"] == "step")
    assert events[-1] == {"type": "exited", "code": 0}
    assert launcher_module._HOST_STEPS[0] == "释放程序文件"


def test_run_launcher_reports_error_event_with_log_path_in_host_mode(
    tmp_path: Path, monkeypatch: MonkeyPatch, capsys: CaptureFixture[str]
) -> None:
    from blc_portable.launcher import main as launcher_module

    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    monkeypatch.setattr(launcher_module, "get_app_root", lambda: tmp_path)
    monkeypatch.setattr(launcher_module, "get_current_release_dir", lambda: None)
    monkeypatch.setattr(host_link, "start_stop_watcher", lambda: False)

    def _explode(_root: Path) -> Path:
        raise RuntimeError("Compatible Python 3.11/3.12 not found.")

    monkeypatch.setattr(launcher_module, "install_source_from_payload", _explode)

    args = launcher_module.build_parser().parse_args([])
    assert launcher_module.run_launcher(args) == 1

    events = _events(capsys.readouterr().out)
    failed = [event for event in events if event["type"] == "step" and event["state"] == "failed"]
    assert [event["index"] for event in failed] == [1]
    error = next(event for event in events if event["type"] == "error")
    assert "Python 3.11/3.12 not found" in error["message"]
    assert Path(error["log"]) == tmp_path / "logs" / "launcher-error.log"
    assert Path(error["log"]).is_file()
    assert events[-1] == {"type": "exited", "code": 1}


def test_host_step_reports_cancellation_distinctly(capsys: CaptureFixture[str], monkeypatch: MonkeyPatch) -> None:
    from blc_portable.launcher import main as launcher_module

    monkeypatch.setenv(host_link.HOST_MODE_ENV, "1")
    with pytest.raises(KeyboardInterrupt):
        with launcher_module._host_step(4):
            raise KeyboardInterrupt
    assert _events(capsys.readouterr().out)[-1]["state"] == "cancelled"


def test_launcher_children_never_inherit_stdin() -> None:
    """宿主模式下有线程阻塞读取启动器的 stdin；继承它的子进程会在启动时挂住。

    静态检查启动器里每一个 spawn 调用都显式设置 ``stdin``，避免同步上游时悄悄回归。
    """
    import ast

    launcher_dir = _src_dir / "blc_portable" / "launcher"
    offenders: list[str] = []
    for name in ("main.py", "progress.py"):
        tree = ast.parse((launcher_dir / name).read_text(encoding="utf-8"))
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call):
                continue
            func = node.func
            called = func.id if isinstance(func, ast.Name) else func.attr if isinstance(func, ast.Attribute) else ""
            if called not in {"run", "Popen", "spawn_owned"}:
                continue
            if not any(keyword.arg == "stdin" for keyword in node.keywords):
                offenders.append(f"{name}:{node.lineno} {called}")
    assert offenders == [], "这些子进程调用没有显式设置 stdin：\n" + "\n".join(offenders)
