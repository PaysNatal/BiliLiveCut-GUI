//! 启动器进程管理：以 ``BLC_PROGRESS=1`` 托管上游 Portable 启动器，解析输出并驱动状态机。
//!
//! 线程模型：
//! - 两个 pump 线程逐行读取 stdout / stderr；
//! - supervise 线程轮询子进程退出并执行停止宽限期的兜底；
//! - probe 线程对控制台做 HTTP 就绪探测。
//! 所有线程只短时持锁；需要操作 webview 的调用都在这些后台线程里完成。

use crate::console;
use crate::preflight;
use crate::state::{push_log, ErrorInfo, LogLine, Phase, RunningProcess, Settings, Snapshot, StepStatus, AppState, STEP_LABELS, now_ms};
use crate::util::{hidden_command, http_ok, kill_tree};
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_LOG: &str = "blc://log";
pub const EVENT_STATE: &str = "blc://state";
pub const EVENT_EXITED: &str = "blc://exited";
pub const EVENT_ERROR: &str = "blc://error";
pub const EVENT_TOOL: &str = "blc://tool";
const EVENT_PREFIX: &str = "BLC_EVENT=";
/// 部署阶段可直接终止：安装是原子且可续跑的。
const SETUP_STOP_GRACE: Duration = Duration::from_secs(8);
/// 运行阶段给录制与模型请求留出收尾时间。
const RUN_STOP_GRACE: Duration = Duration::from_secs(45);
const PROBE_PATH: &str = "/auth/status";

#[derive(Clone, Debug, Serialize)]
pub struct ExitedPayload {
    pub code: i32,
    pub clean: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolOutput {
    pub tool: String,
    pub line: String,
    pub stream: String,
    pub done: bool,
    pub code: Option<i32>,
}

/// 启动参数与设置一一对应，等价于用户在命令行手敲的那些开关。
pub fn build_args(settings: &Settings, repair: bool) -> Vec<String> {
    let mut args = Vec::new();
    if repair {
        args.push("--repair".into());
    }
    for model in &settings.with_models {
        args.push("--with-model".into());
        args.push(model.clone());
    }
    if settings.offline {
        args.push("--offline".into());
    }
    if let Some(pack) = settings.engine_pack.as_deref().filter(|p| !p.trim().is_empty()) {
        args.push("--engine-pack".into());
        args.push(pack.to_string());
        if settings.fallback_online {
            args.push("--fallback-online".into());
        }
    }
    args
}

fn pip_env(settings: &Settings) -> Vec<(String, String)> {
    match settings.pip_index_url() {
        Some("https://mirrors.aliyun.com/pypi/simple/") => vec![
            ("PIP_INDEX_URL".into(), "https://mirrors.aliyun.com/pypi/simple/".into()),
            ("PIP_TRUSTED_HOST".into(), "mirrors.aliyun.com".into()),
        ],
        Some(url) => vec![("PIP_INDEX_URL".into(), url.into())],
        None => Vec::new(),
    }
}

/// 给启动器准备命令：隐藏窗口、工作目录为启动器所在目录、带上 pip 镜像与可用的 Python。
fn launcher_command(launcher: &Path, settings: &Settings) -> std::process::Command {
    let mut command = hidden_command(launcher);
    command.current_dir(launcher.parent().unwrap_or(Path::new("."))).envs(pip_env(settings));
    // 启动器只会探测 py / python / portable-python；机器上只有 uv 托管的 3.11/3.12 时
    // 把它的目录前置到 PATH，让 python 解析到受支持的版本。
    if let Some(python) = preflight::find_python(launcher.parent()) {
        let on_path = crate::util::which("python").or_else(|| crate::util::which("python3"));
        if on_path.as_deref() != Some(python.as_path()) {
            if let Some(dir) = python.parent() {
                if let Some(existing) = std::env::var_os("PATH") {
                    let mut parts = vec![dir.to_path_buf()];
                    parts.extend(std::env::split_paths(&existing));
                    command.env("PATH", std::env::join_paths(parts).unwrap_or(existing));
                }
            }
        }
    }
    command
}

pub fn start(app: &AppHandle, repair: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (launcher, args) = {
        let inner = state.lock();
        if inner.snapshot.is_busy() || inner.tool_busy {
            return Err("已有启动器进程在运行，请先停止它".into());
        }
        let launcher = inner
            .snapshot
            .launcher
            .clone()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "找不到启动器（BiliLiveCut-Portable-Lite-*.exe）".to_string())?;
        (launcher, build_args(&inner.settings, repair))
    };
    let (settings, app_root) = {
        let inner = state.lock();
        (inner.settings.clone(), inner.app_root.clone())
    };
    let fresh_install = !app_root.join(".venv").exists();

    let mut command = launcher_command(&launcher, &settings);
    command
        .args(&args)
        .env("BLC_PROGRESS", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("无法启动启动器：{e}"))?;
    let stdin = child.stdin.take().ok_or("无法连接启动器的 stdin")?;
    let stdout = child.stdout.take().ok_or("无法读取启动器的 stdout")?;
    let stderr = child.stderr.take().ok_or("无法读取启动器的 stderr")?;
    let pid = child.id();

    {
        let mut inner = state.lock();
        let mut snapshot = Snapshot::fresh();
        snapshot.launcher = Some(launcher.to_string_lossy().into_owned());
        snapshot.app_root = Some(app_root.to_string_lossy().into_owned());
        snapshot.layout = inner.snapshot.layout.clone();
        snapshot.phase = Phase::Installing;
        snapshot.pid = Some(pid);
        snapshot.started_at = Some(now_ms());
        snapshot.fresh_install = fresh_install;
        inner.snapshot = snapshot;
        inner.pending_exit = false;
        inner.process = Some(RunningProcess {
            child,
            stdin,
            pid,
            ever_ready: false,
            stop_at: None,
        });
    }
    log(app, "host", &format!("启动启动器：{} {}", launcher.display(), args.join(" ")));
    emit_state(app);

    let handles: [AppHandle; 4] = std::array::from_fn(|_| app.clone());
    let [app_stdout, app_stderr, app_wait, app_probe] = handles;
    std::thread::Builder::new()
        .name("blc-stdout".into())
        .spawn(move || pump(app_stdout, stdout, "stdout"))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("blc-stderr".into())
        .spawn(move || pump(app_stderr, stderr, "stderr"))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("blc-supervise".into())
        .spawn(move || supervise(app_wait, pid))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("blc-probe".into())
        .spawn(move || probe_loop(app_probe, pid))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn pump<R: Read + Send + 'static>(app: AppHandle, reader: R, stream: &'static str) {
    let mut reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&bytes);
                let line = line.trim_end_matches(['\r', '\n']);
                if let Some(event) = line.strip_prefix(EVENT_PREFIX) {
                    handle_event(&app, event);
                } else {
                    fallback_parse(&app, line);
                    if !line.trim().is_empty() {
                        log(&app, stream, line);
                    }
                }
            }
            Err(_) => break,
        }
    }
}

/// 兼容未打补丁的官方 Lite exe：从人类可读的进度行推断阶段。
fn fallback_parse(app: &AppHandle, line: &str) {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((index, tail)) = rest.split_once('/') {
            if tail.starts_with("6]") {
                if let Ok(index) = index.parse::<usize>() {
                    set_step(app, index, "start", None);
                }
            }
        }
    }
    if let Some(url) = trimmed.strip_prefix("Browser will open: ") {
        remember_url(app, url.trim());
    }
}

fn handle_event(app: &AppHandle, payload: &str) {
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        return;
    };
    let Some(kind) = value.get("type").and_then(Value::as_str) else {
        return;
    };
    match kind {
        "step" => {
            let index = value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let state = value.get("state").and_then(Value::as_str).unwrap_or("");
            set_step(app, index, state, value.get("label").and_then(Value::as_str));
        }
        "url" => {
            if let Some(url) = value.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                remember_url(app, url);
            }
        }
        "ready" => {
            if let Some(url) = value.get("url").and_then(Value::as_str) {
                mark_ready(app, url);
            }
        }
        "error" => {
            let message = value.get("message").and_then(Value::as_str).unwrap_or("启动失败").to_string();
            let log_path = value
                .get("log")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(String::from);
            {
                let state = app.state::<AppState>();
                let mut inner = state.lock();
                inner.snapshot.error = Some(ErrorInfo { message: message.clone(), log_path });
                inner.snapshot.phase = Phase::Failed;
                inner.snapshot.note = None;
            }
            let _ = app.emit(EVENT_ERROR, message.clone());
            emit_state(app);
        }
        "stopped" => set_note(app, Some("服务已停止".into())),
        "trace" => {
            if let Some(message) = value.get("message").and_then(Value::as_str) {
                log(app, "probe", message);
            }
        }
        "service" => {
            let attempt = value.get("attempt").and_then(Value::as_u64).unwrap_or(0);
            let delay = value.get("delay").and_then(Value::as_f64).unwrap_or(0.0);
            {
                let state = app.state::<AppState>();
                let mut inner = state.lock();
                inner.snapshot.console_ready = false;
                inner.snapshot.phase = Phase::Installing;
                inner.snapshot.note = Some(format!("服务异常退出，{delay:.0} 秒后自动恢复（第 {attempt} 次）"));
            }
            console::hide(app);
            let _ = app.emit(console::EVENT_DOWN, ());
            emit_state(app);
        }
        "exited" => {
            if let Some(code) = value.get("code").and_then(Value::as_i64) {
                log(app, "host", &format!("启动器退出，代码 {code}"));
            }
        }
        _ => {}
    }
}

fn set_step(app: &AppHandle, index: usize, state: &str, label: Option<&str>) {
    if !(1..=STEP_LABELS.len()).contains(&index) {
        return;
    }
    let status = match state {
        "start" => StepStatus::Active,
        "done" => StepStatus::Done,
        "failed" => StepStatus::Failed,
        "cancelled" => StepStatus::Cancelled,
        _ => return,
    };
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let slot = &mut inner.snapshot.steps[index - 1];
        slot.status = status;
        if let Some(known) = label.and_then(|l| STEP_LABELS.iter().find(|k| **k == l)) {
            slot.label = known;
        }
        if status == StepStatus::Active {
            inner.snapshot.current = Some(index);
            inner.snapshot.note = None;
        }
    }
    emit_state(app);
}

fn remember_url(app: &AppHandle, url: &str) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.snapshot.console_url.as_deref() == Some(url) {
            return;
        }
        inner.snapshot.console_url = Some(url.to_string());
    }
    emit_state(app);
}

fn set_note(app: &AppHandle, note: Option<String>) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        inner.snapshot.note = note;
    }
    emit_state(app);
}

fn mark_ready(app: &AppHandle, url: &str) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.snapshot.console_ready && inner.snapshot.console_url.as_deref() == Some(url) {
            return;
        }
        inner.snapshot.console_url = Some(url.to_string());
        inner.snapshot.console_ready = true;
        inner.snapshot.phase = Phase::Running;
        inner.snapshot.error = None;
        inner.snapshot.note = None;
        inner.snapshot.current = Some(STEP_LABELS.len());
        let last = inner.snapshot.steps.len() - 1;
        inner.snapshot.steps[last].status = StepStatus::Done;
        if let Some(process) = inner.process.as_mut() {
            process.ever_ready = true;
        }
    }
    // 当前线程是后台线程，满足 add_child 不能在主线程调用的约束。
    match console::ensure(app, url) {
        Ok(_) => {
            console::show(app);
            let _ = app.emit(console::EVENT_READY, url.to_string());
        }
        Err(error) => log(app, "host", &format!("{error}；可改用“在浏览器中打开”")),
    }
    emit_state(app);
}

fn mark_down(app: &AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        inner.snapshot.console_ready = false;
        inner.snapshot.note = Some("控制台暂时无法访问，等待服务恢复…".into());
    }
    let _ = app.emit(console::EVENT_DOWN, ());
    emit_state(app);
}

fn supervise(app: AppHandle, pid: u32) {
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let Some(process) = inner.process.as_mut().filter(|p| p.pid == pid) else {
            return;
        };
        let code = match process.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) => None,
            Err(_) => Some(-1),
        };
        let stop_at = process.stop_at;
        if let Some(code) = code {
            finalize(&app, inner, code);
            return;
        }
        if inner.snapshot.phase == Phase::Stopping
            && let Some(requested_at) = stop_at
            && now_ms().saturating_sub(requested_at) as u128 >= stop_grace(&inner.snapshot).as_millis()
        {
            drop(inner);
            log(&app, "host", "优雅停止超时，强制结束启动器进程树");
            kill_tree(pid);
        }
    }
}

fn stop_grace(snapshot: &Snapshot) -> Duration {
    if snapshot.console_ready || snapshot.phase == Phase::Running {
        RUN_STOP_GRACE
    } else {
        SETUP_STOP_GRACE
    }
}

/// 子进程已退出：收尾状态、关闭内嵌控制台，并在用户请求退出时结束应用。
fn finalize(app: &AppHandle, mut inner: std::sync::MutexGuard<'_, crate::state::Inner>, code: i32) {
    inner.process = None;
    let was_stopping = inner.snapshot.phase == Phase::Stopping;
    let was_failed = inner.snapshot.phase == Phase::Failed;
    let ever_ready = inner.snapshot.console_ready;
    let pending_exit = inner.pending_exit;
    inner.snapshot.pid = None;
    inner.snapshot.console_ready = false;
    inner.snapshot.last_exit = Some(code);
    if was_failed {
        // 错误事件已经写好了面向用户的信息，保留现场。
    } else if was_stopping {
        inner.snapshot.phase = Phase::Idle;
        inner.snapshot.note = Some("服务已停止".into());
    } else if code == 0 {
        inner.snapshot.phase = Phase::Idle;
        inner.snapshot.note = Some(if ever_ready { "服务已正常停止" } else { "启动器已完成并退出" }.into());
    } else {
        let log_path = inner.app_root.join("logs").join("launcher-error.log");
        inner.snapshot.phase = Phase::Failed;
        inner.snapshot.error = Some(ErrorInfo {
            message: format!("启动器以代码 {code} 退出，请查看日志了解详情"),
            log_path: log_path.is_file().then(|| log_path.to_string_lossy().into_owned()),
        });
    }
    drop(inner);
    console::close(app);
    let _ = app.emit(
        EVENT_EXITED,
        ExitedPayload {
            code,
            clean: was_stopping || code == 0,
        },
    );
    emit_state(app);
    if pending_exit {
        app.exit(0);
    }
}

fn probe_loop(app: AppHandle, pid: u32) {
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let state = app.state::<AppState>();
        let (alive, url) = {
            let inner = state.lock();
            let alive = inner.process.as_ref().is_some_and(|p| p.pid == pid);
            (alive, inner.snapshot.console_url.clone())
        };
        if !alive {
            return;
        }
        let Some(url) = url else { continue };
        let ok = http_ok(&url, PROBE_PATH);
        let (ready, down) = {
            let inner = state.lock();
            (ok && !inner.snapshot.console_ready, !ok && inner.snapshot.console_ready)
        };
        if ready {
            mark_ready(&app, &url);
        } else if down {
            mark_down(&app);
        }
    }
}

pub fn stop(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let sent = {
        let mut inner = state.lock();
        let Some(process) = inner.process.as_mut() else {
            return Ok(());
        };
        // 写入失败说明管道已断（启动器恰好在退出），由 supervise 线程完成收尾即可。
        let _ = process.stdin.write_all(b"stop\n");
        let _ = process.stdin.flush();
        process.stop_at = Some(now_ms());
        process.ever_ready
    };
    {
        let mut inner = state.lock();
        inner.snapshot.phase = Phase::Stopping;
        inner.snapshot.note = Some(if sent { "正在停止服务，等待录制与后台任务收尾…" } else { "正在取消部署…".into() }.into());
    }
    log(app, "host", "已发送停止命令");
    emit_state(app);
    Ok(())
}

/// 应用即将退出时的兜底：不再等待，直接结束整棵进程树。
pub fn force_kill(app: &AppHandle) {
    let pid = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner.process.as_ref().map(|p| p.pid)
    };
    if let Some(pid) = pid {
        kill_tree(pid);
    }
}

/// 运行诊断 / 校验 / GPU 运行时安装等一次性工具，输出逐行推送到前端。
pub fn run_tool(app: &AppHandle, tool: &str) -> Result<(), String> {
    let args: Vec<&str> = match tool {
        "doctor" => vec!["--doctor"],
        "verify_models" => vec!["--verify-models"],
        "verify_runtime" => vec!["--verify-runtime"],
        "torch_cpu" => vec!["--torch-runtime", "cpu"],
        "torch_cu126" => vec!["--torch-runtime", "cu126"],
        "torch_cu130" => vec!["--torch-runtime", "cu130"],
        _ => return Err(format!("未知工具：{tool}")),
    };
    let state = app.state::<AppState>();
    let (launcher, settings) = {
        let mut inner = state.lock();
        if inner.tool_busy || inner.snapshot.is_busy() {
            return Err("请先停止正在运行的服务再执行此操作".into());
        }
        inner.tool_busy = true;
        let launcher = inner
            .snapshot
            .launcher
            .clone()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "找不到启动器".to_string());
        match launcher {
            Ok(launcher) => (launcher, inner.settings.clone()),
            Err(error) => {
                inner.tool_busy = false;
                return Err(error);
            }
        }
    };
    let mut command = launcher_command(&launcher, &settings);
    command.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            state.lock().tool_busy = false;
            return Err(format!("无法启动启动器：{error}"));
        }
    };
    let empty = || Box::new(std::io::empty()) as Box<dyn Read + Send>;
    let stdout: Box<dyn Read + Send> = child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>).unwrap_or_else(empty);
    let stderr: Box<dyn Read + Send> = child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>).unwrap_or_else(empty);
    let handles: [AppHandle; 3] = std::array::from_fn(|_| app.clone());
    let [app_out, app_err, app_wait] = handles;
    let tool_out = tool.to_string();
    let tool_err = tool.to_string();
    std::thread::spawn(move || pump_tool(app_out, stdout, "stdout", tool_out));
    std::thread::spawn(move || pump_tool(app_err, stderr, "stderr", tool_err));
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let _ = app_wait.emit(
            EVENT_TOOL,
            ToolOutput {
                tool: String::new(),
                line: String::new(),
                stream: String::new(),
                done: true,
                code: Some(code),
            },
        );
        app_wait.state::<AppState>().lock().tool_busy = false;
    });
    Ok(())
}

fn pump_tool<R: Read + Send + 'static>(app: AppHandle, reader: R, stream: &'static str, tool: String) {
    let mut reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    while let Ok(n) = reader.read_until(b'\n', &mut bytes) {
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        bytes.clear();
        if line.trim().is_empty() {
            continue;
        }
        let _ = app.emit(
            EVENT_TOOL,
            ToolOutput {
                tool: tool.clone(),
                line,
                stream: stream.into(),
                done: false,
                code: None,
            },
        );
    }
}

pub fn log(app: &AppHandle, stream: &str, text: &str) {
    let state = app.state::<AppState>();
    let line: LogLine = {
        let mut inner = state.lock();
        push_log(&mut inner.logs, stream, text)
    };
    let _ = app.emit(EVENT_LOG, line);
}

pub fn emit_state(app: &AppHandle) {
    let snapshot = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner.snapshot.clone()
    };
    let _ = app.emit(EVENT_STATE, snapshot);
}
