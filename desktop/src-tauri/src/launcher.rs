//! 启动器进程管理：以 ``BLC_PROGRESS=1`` 托管上游 Portable 启动器，解析输出并驱动状态机。
//!
//! 线程模型：
//! - 两个 pump 线程逐行读取 stdout / stderr；
//! - supervise 线程轮询子进程退出并执行停止宽限期的兜底；
//! - probe 线程对控制台做 HTTP 就绪探测。
//! 所有线程只短时持锁；需要操作 webview 的调用都在这些后台线程里完成。

use crate::console;
use crate::preflight;
use crate::state::{
    now_ms, AppState, ErrorInfo, LogLine, Phase, ProgressInfo, RunningProcess, RunningTool, Settings, Snapshot,
    StepStatus, STEP_LABELS,
};
use crate::tray;
use crate::util::{hidden_command, http_ok, kill_tree, read_dotenv_value};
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
/// 工具箱一次性维护命令的停止宽限。
const TOOL_STOP_GRACE: Duration = Duration::from_secs(6);
/// 运行阶段给录制与模型请求留出的最低收尾宽限（实际会结合 WORKER_SHUTDOWN_TIMEOUT_SECONDS 取更大值）。
const MIN_RUN_STOP_GRACE_S: u64 = 45;
const DEFAULT_WORKER_SHUTDOWN_S: u64 = 30;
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

fn network_env(settings: &Settings) -> Vec<(String, String)> {
    let mut envs = match settings.pip_index_url() {
        Some("https://mirrors.aliyun.com/pypi/simple/") => vec![
            ("PIP_INDEX_URL".into(), "https://mirrors.aliyun.com/pypi/simple/".into()),
            ("PIP_TRUSTED_HOST".into(), "mirrors.aliyun.com".into()),
        ],
        Some(url) => vec![("PIP_INDEX_URL".into(), url.into())],
        None => Vec::new(),
    };
    if let Some(hf) = settings.normalized_hf_endpoint() {
        envs.push(("HF_ENDPOINT".into(), hf));
    }
    envs
}

/// 给启动器准备命令：隐藏窗口、工作目录为启动器所在目录、带上镜像环境变量与可用的 Python。
fn launcher_command(launcher: &Path, settings: &Settings) -> std::process::Command {
    let mut command = hidden_command(launcher);
    command
        .current_dir(launcher.parent().unwrap_or(Path::new(".")))
        .envs(network_env(settings));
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
    let (launcher, args, settings, app_root) = {
        let inner = state.lock();
        if inner.has_active_work() {
            return Err("已有启动器或维护任务在运行，请先停止它".into());
        }
        let launcher = inner
            .snapshot
            .launcher
            .clone()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "找不到启动器（BiliLiveCut-Portable-Lite-*.exe）".to_string())?;
        (
            launcher,
            build_args(&inner.settings, repair),
            inner.settings.clone(),
            inner.app_root.clone(),
        )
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
        inner.pending_restart_repair = false;
        inner.process = Some(RunningProcess {
            child,
            stdin,
            pid,
            ever_ready: false,
            stop_at: None,
            force_killed: false,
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

/// 原子化“修复并启动”：空闲时直接以 `--repair` 启动；运行中先优雅停止，退出后再自动拉起。
pub fn repair_and_start(app: &AppHandle) -> Result<(), String> {
    let need_stop = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.tool_process.is_some() {
            return Err("维护工具正在执行，请先等待完成或取消".into());
        }
        if inner.snapshot.is_busy() {
            inner.pending_restart_repair = true;
            true
        } else {
            false
        }
    };
    if need_stop {
        stop(app)
    } else {
        start(app, true)
    }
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

pub(crate) fn parse_fallback_step(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix('[')?;
    let (index, tail) = rest.split_once('/')?;
    if !tail.starts_with("6]") {
        return None;
    }
    index.parse::<usize>().ok().filter(|n| (1..=STEP_LABELS.len()).contains(n))
}

/// 兼容未打补丁的官方 Lite exe：从人类可读的进度行推断阶段。
fn fallback_parse(app: &AppHandle, line: &str) {
    if let Some(index) = parse_fallback_step(line) {
        set_step(app, index, "start", None);
    }
    if let Some(url) = line.trim_start().strip_prefix("Browser will open: ") {
        remember_url(app, url.trim());
    }
}

pub(crate) fn parse_progress_event(value: &Value) -> Option<ProgressInfo> {
    let phase = value.get("phase")?.as_str()?.to_string();
    let label = value.get("label")?.as_str()?.to_string();
    Some(ProgressInfo {
        phase,
        label,
        completed: value.get("completed").and_then(Value::as_f64),
        total: value.get("total").and_then(Value::as_f64),
        unit: value.get("unit").and_then(Value::as_str).unwrap_or("B").to_string(),
        percent: value.get("percent").and_then(Value::as_f64),
        rate_bps: value.get("rate_bps").and_then(Value::as_f64),
        eta_s: value.get("eta_s").and_then(Value::as_u64),
        elapsed_s: value.get("elapsed_s").and_then(Value::as_u64),
    })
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
        "progress" => {
            if let Some(info) = parse_progress_event(&value) {
                {
                    let state = app.state::<AppState>();
                    let mut inner = state.lock();
                    if inner.snapshot.phase == Phase::Installing {
                        inner.snapshot.progress = Some(info);
                    }
                }
                emit_state(app);
            }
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
                inner.snapshot.progress = None;
                inner.snapshot.note = None;
                inner.snapshot.console_ready = false;
            }
            console::hide(app);
            let _ = app.emit(EVENT_ERROR, message);
            emit_state(app);
        }
        "stopped" => {
            {
                let state = app.state::<AppState>();
                let mut inner = state.lock();
                inner.snapshot.progress = None;
                inner.snapshot.note = Some("服务已停止".into());
            }
            emit_state(app);
        }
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
                if inner.snapshot.phase == Phase::Stopping {
                    return;
                }
                inner.snapshot.console_ready = false;
                inner.snapshot.progress = None;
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
        // 停止收尾阶段离开第 6 步时，不再覆写为已完成进度。
        if inner.snapshot.phase == Phase::Stopping && status == StepStatus::Done {
            return;
        }
        let slot = &mut inner.snapshot.steps[index - 1];
        slot.status = status;
        if let Some(known) = label.and_then(|l| STEP_LABELS.iter().find(|k| **k == l)) {
            slot.label = known;
        }
        if status == StepStatus::Active {
            inner.snapshot.current = Some(index);
            inner.snapshot.note = None;
            inner.snapshot.progress = None;
        } else if index == 5 {
            inner.snapshot.progress = None;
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

fn mark_ready(app: &AppHandle, url: &str) {
    let panel_open = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.snapshot.phase == Phase::Stopping || inner.snapshot.phase == Phase::Failed {
            return;
        }
        if inner.snapshot.console_ready && inner.snapshot.console_url.as_deref() == Some(url) {
            return;
        }
        inner.snapshot.console_url = Some(url.to_string());
        inner.snapshot.console_ready = true;
        inner.snapshot.phase = Phase::Running;
        inner.snapshot.progress = None;
        inner.snapshot.error = None;
        inner.snapshot.note = None;
        inner.snapshot.current = Some(STEP_LABELS.len());
        let last = inner.snapshot.steps.len() - 1;
        inner.snapshot.steps[last].status = StepStatus::Done;
        if let Some(process) = inner.process.as_mut() {
            process.ever_ready = true;
        }
        inner.panel_open
    };
    // 当前线程是后台线程，满足 add_child 不能在主线程调用的约束。
    // 若用户正打开设置或工具箱抽屉，先不把子 webview 盖到顶层，关闭抽屉时再显示。
    if panel_open {
        console::navigate_if_exists(app, url);
        let _ = app.emit(console::EVENT_READY, url.to_string());
    } else {
        match console::ensure(app, url) {
            Ok(_) => {
                console::show(app);
                let _ = app.emit(console::EVENT_READY, url.to_string());
            }
            Err(error) => log(app, "host", &format!("{error}；可改用“在浏览器中打开”")),
        }
    }
    emit_state(app);
}

fn mark_down(app: &AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.snapshot.phase == Phase::Stopping || !inner.snapshot.console_ready {
            return;
        }
        inner.snapshot.console_ready = false;
        inner.snapshot.note = Some("控制台暂时无法访问，等待服务恢复…".into());
    }
    // 必须隐藏原生子 webview，否则它会一直盖住底层的恢复提示与日志面板。
    console::hide(app);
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
        let ever_ready = process.ever_ready;
        let already_killed = process.force_killed;
        if let Some(code) = code {
            finalize(&app, inner, code);
            return;
        }
        if inner.snapshot.phase == Phase::Stopping
            && !already_killed
            && let Some(requested_at) = stop_at
        {
            let grace = stop_grace(ever_ready, &inner.app_root);
            if now_ms().saturating_sub(requested_at) as u128 >= grace.as_millis() {
                if let Some(p) = inner.process.as_mut().filter(|p| p.pid == pid) {
                    p.force_killed = true;
                }
                drop(inner);
                log(
                    &app,
                    "host",
                    &format!("优雅停止超过 {} 秒，强制结束启动器进程树", grace.as_secs()),
                );
                kill_tree(pid);
            }
        }
    }
}

fn worker_shutdown_timeout_s(app_root: &Path) -> u64 {
    read_dotenv_value(app_root, "WORKER_SHUTDOWN_TIMEOUT_SECONDS")
        .or_else(|| std::env::var("WORKER_SHUTDOWN_TIMEOUT_SECONDS").ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|s| s.clamp(1, 3600))
        .unwrap_or(DEFAULT_WORKER_SHUTDOWN_S)
}

/// 根据服务是否曾就绪及上游关闭配置决定宽限时间：
/// 不能依赖 `snapshot.console_ready`（Uvicorn 停机瞬间就会变 false），必须以 `ever_ready` 为准。
pub(crate) fn stop_grace(ever_ready: bool, app_root: &Path) -> Duration {
    if ever_ready {
        let configured = worker_shutdown_timeout_s(app_root);
        // 上游给 HTTP 排空 10 秒 + worker_shutdown_timeout_seconds，外壳再留 15 秒收尾缓冲。
        Duration::from_secs(configured.saturating_add(15).max(MIN_RUN_STOP_GRACE_S))
    } else {
        SETUP_STOP_GRACE
    }
}

/// 子进程已退出：收尾状态、关闭内嵌控制台，并在用户请求退出或修复重启时衔接下一步。
fn finalize(app: &AppHandle, mut inner: std::sync::MutexGuard<'_, crate::state::Inner>, code: i32) {
    let prev = inner.process.take();
    let ever_ready = prev.as_ref().is_some_and(|p| p.ever_ready);
    let force_killed = prev.as_ref().is_some_and(|p| p.force_killed);
    let was_stopping = inner.snapshot.phase == Phase::Stopping;
    let was_failed = inner.snapshot.phase == Phase::Failed;
    let pending_exit = inner.pending_exit;
    let pending_restart_repair = std::mem::take(&mut inner.pending_restart_repair);
    inner.snapshot.pid = None;
    inner.snapshot.console_ready = false;
    inner.snapshot.progress = None;
    inner.snapshot.last_exit = Some(code);

    if was_failed {
        // 包括人工停止期间上游报告收尾失败（MANUAL_STOP_FAILED_EXIT）：保留诊断，不静默退出。
        inner.pending_exit = false;
    } else if was_stopping {
        inner.snapshot.phase = Phase::Idle;
        inner.snapshot.note = Some(if force_killed { "已强制停止服务" } else { "服务已停止" }.into());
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
    let can_exit = pending_exit && !was_failed && !inner.has_active_work();
    drop(inner);

    console::close(app);
    let _ = app.emit(
        EVENT_EXITED,
        ExitedPayload {
            code,
            clean: !was_failed && (was_stopping || code == 0),
        },
    );
    emit_state(app);

    if can_exit {
        app.exit(0);
    } else if pending_restart_repair && !was_failed && !pending_exit {
        if let Err(error) = start(app, true) {
            log(app, "host", &format!("重新以修复模式启动失败：{error}"));
            let state = app.state::<AppState>();
            let mut inner = state.lock();
            inner.snapshot.phase = Phase::Failed;
            inner.snapshot.error = Some(ErrorInfo { message: error, log_path: None });
            drop(inner);
            emit_state(app);
        }
    }
}

fn probe_loop(app: AppHandle, pid: u32) {
    loop {
        std::thread::sleep(Duration::from_millis(1000));
        let state = app.state::<AppState>();
        let (alive, phase, url) = {
            let inner = state.lock();
            let alive = inner.process.as_ref().is_some_and(|p| p.pid == pid);
            (alive, inner.snapshot.phase, inner.snapshot.console_url.clone())
        };
        if !alive {
            return;
        }
        // 停止期间不再探测 HTTP，避免把正常关闭误报成断线或缩短收尾宽限。
        if matches!(phase, Phase::Stopping | Phase::Idle | Phase::Failed) {
            continue;
        }
        let Some(url) = url else { continue };
        let ok = http_ok(&url, PROBE_PATH);
        let (ready, down) = {
            let inner = state.lock();
            if matches!(inner.snapshot.phase, Phase::Stopping | Phase::Idle | Phase::Failed) {
                (false, false)
            } else {
                (ok && !inner.snapshot.console_ready, !ok && inner.snapshot.console_ready)
            }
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
    let ever_ready = {
        let mut inner = state.lock();
        let Some(process) = inner.process.as_mut() else {
            return Ok(());
        };
        // 写入失败说明管道已断（启动器恰好在退出），由 supervise 线程完成收尾即可。
        let _ = process.stdin.write_all(b"stop\n");
        let _ = process.stdin.flush();
        if process.stop_at.is_none() {
            process.stop_at = Some(now_ms());
        }
        process.ever_ready
    };
    {
        let mut inner = state.lock();
        inner.snapshot.phase = Phase::Stopping;
        inner.snapshot.progress = None;
        inner.snapshot.note = Some(
            if ever_ready {
                "正在停止服务，等待录制与后台任务收尾…"
            } else {
                "正在取消部署…"
            }
            .into(),
        );
    }
    console::hide(app);
    log(app, "host", "已发送停止命令");
    emit_state(app);
    Ok(())
}

/// 应用即将退出时的兜底：不再等待，直接结束启动器及维护工具的整棵进程树。
pub fn force_kill(app: &AppHandle) {
    let pids: Vec<u32> = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner
            .process
            .as_ref()
            .map(|p| p.pid)
            .into_iter()
            .chain(inner.tool_process.as_ref().map(|t| t.pid))
            .collect()
    };
    for pid in pids {
        kill_tree(pid);
    }
}

fn build_tool_args(tool: &str, settings: &Settings) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = match tool {
        "doctor" => vec!["--doctor".into()],
        "verify_models" => {
            let mut a = vec!["--verify-models".into()];
            for model in &settings.with_models {
                a.push("--with-model".into());
                a.push(model.clone());
            }
            a
        }
        "verify_runtime" => vec!["--verify-runtime".into()],
        "torch_cpu" => vec!["--torch-runtime".into(), "cpu".into()],
        "torch_cu126" => vec!["--torch-runtime".into(), "cu126".into()],
        "torch_cu130" => vec!["--torch-runtime".into(), "cu130".into()],
        _ => return Err(format!("未知工具：{tool}")),
    };
    if tool.starts_with("torch_") && settings.offline {
        args.push("--offline".into());
    }
    Ok(args)
}

/// 运行诊断 / 校验 / GPU 运行时安装等一次性工具，启用行缓冲输出并支持中途取消。
pub fn run_tool(app: &AppHandle, tool: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (launcher, settings, args) = {
        let inner = state.lock();
        if inner.has_active_work() {
            return Err("请先停止正在运行的服务或等待当前工具完成".into());
        }
        let launcher = inner
            .snapshot
            .launcher
            .clone()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .ok_or_else(|| "找不到启动器".to_string())?;
        let args = build_tool_args(tool, &inner.settings)?;
        (launcher, inner.settings.clone(), args)
    };
    let mut command = launcher_command(&launcher, &settings);
    command
        .args(&args)
        // 启用宿主模式以获得 stdout 行缓冲和 stdin 停止监听，避免 CUDA 安装长时间无输出。
        .env("BLC_PROGRESS", "1")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("无法启动启动器：{e}"))?;
    let stdin = child.stdin.take();
    let stdout: Box<dyn Read + Send> = child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>)
        .unwrap_or_else(|| Box::new(std::io::empty()));
    let stderr: Box<dyn Read + Send> = child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>)
        .unwrap_or_else(|| Box::new(std::io::empty()));
    let pid = child.id();

    {
        let mut inner = state.lock();
        if inner.has_active_work() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("已有任务在运行，请稍后重试".into());
        }
        inner.tool_process = Some(RunningTool {
            child,
            stdin,
            pid,
            tool: tool.to_string(),
            stop_at: None,
            force_killed: false,
        });
    }

    let handles: [AppHandle; 3] = std::array::from_fn(|_| app.clone());
    let [app_out, app_err, app_wait] = handles;
    let tool_out = tool.to_string();
    let tool_err = tool.to_string();
    let tool_done = tool.to_string();
    std::thread::Builder::new()
        .name("blc-tool-out".into())
        .spawn(move || pump_tool(app_out, stdout, "stdout", tool_out))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("blc-tool-err".into())
        .spawn(move || pump_tool(app_err, stderr, "stderr", tool_err))
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("blc-tool-wait".into())
        .spawn(move || supervise_tool(app_wait, pid, tool_done))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 取消工具箱中正在执行的维护子进程：先通过 stdin 发送 stop，超宽限期后回收进程树。
pub fn cancel_tool(app: &AppHandle) -> Result<(), String> {
    let tool_name = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let Some(tool) = inner.tool_process.as_mut() else {
            return Ok(());
        };
        if let Some(mut stdin) = tool.stdin.take() {
            let _ = stdin.write_all(b"stop\n");
            let _ = stdin.flush();
            // drop(stdin) 会关闭管道触发 EOF，确保不支持或未读 stop 的路径也会中止。
        }
        if tool.stop_at.is_none() {
            tool.stop_at = Some(now_ms());
        }
        tool.tool.clone()
    };
    let _ = app.emit(
        EVENT_TOOL,
        ToolOutput {
            tool: tool_name,
            line: "已请求取消，等待维护进程退出…".into(),
            stream: "host".into(),
            done: false,
            code: None,
        },
    );
    Ok(())
}

fn supervise_tool(app: AppHandle, pid: u32, tool_name: String) {
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let Some(tool) = inner.tool_process.as_mut().filter(|t| t.pid == pid) else {
            return;
        };
        let code = match tool.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) => None,
            Err(_) => Some(-1),
        };
        if let Some(code) = code {
            inner.tool_process = None;
            let should_exit = inner.pending_exit && !inner.has_active_work();
            drop(inner);
            let _ = app.emit(
                EVENT_TOOL,
                ToolOutput {
                    tool: tool_name,
                    line: String::new(),
                    stream: String::new(),
                    done: true,
                    code: Some(code),
                },
            );
            if should_exit {
                app.exit(0);
            }
            return;
        }
        if !tool.force_killed
            && let Some(requested_at) = tool.stop_at
            && now_ms().saturating_sub(requested_at) as u128 >= TOOL_STOP_GRACE.as_millis()
        {
            tool.force_killed = true;
            drop(inner);
            kill_tree(pid);
        }
    }
}

fn pump_tool<R: Read + Send + 'static>(app: AppHandle, reader: R, stream: &'static str, tool: String) {
    let mut reader = BufReader::new(reader);
    let mut bytes = Vec::new();
    while let Ok(n) = reader.read_until(b'\n', &mut bytes) {
        if n == 0 {
            break;
        }
        let raw = String::from_utf8_lossy(&bytes);
        let line = raw.trim_end_matches(['\r', '\n']).to_string();
        bytes.clear();
        if line.trim().is_empty() {
            continue;
        }
        if let Some(event) = line.strip_prefix(EVENT_PREFIX) {
            if let Ok(value) = serde_json::from_str::<Value>(event) {
                let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
                if matches!(kind, "error" | "trace") {
                    if let Some(msg) = value.get("message").and_then(Value::as_str) {
                        let _ = app.emit(
                            EVENT_TOOL,
                            ToolOutput {
                                tool: tool.clone(),
                                line: msg.to_string(),
                                stream: if kind == "error" { "stderr".into() } else { "host".into() },
                                done: false,
                                code: None,
                            },
                        );
                    }
                }
            }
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
        inner.push_log(stream, text)
    };
    let _ = app.emit(EVENT_LOG, line);
}

fn tooltip_for(snapshot: &Snapshot) -> String {
    match snapshot.phase {
        Phase::Running => match snapshot.console_url.as_deref() {
            Some(url) if snapshot.console_ready => format!("BiliLiveCut · 运行中 ({url})"),
            _ => "BiliLiveCut · 正在恢复".into(),
        },
        Phase::Installing => match snapshot.current {
            Some(step) => format!("BiliLiveCut · 部署中（第 {step}/{} 步）", STEP_LABELS.len()),
            None => "BiliLiveCut · 正在启动".into(),
        },
        Phase::Stopping => "BiliLiveCut · 正在停止服务…".into(),
        Phase::Failed => "BiliLiveCut · 启动出错".into(),
        Phase::Idle => "BiliLiveCut · 已就绪".into(),
    }
}

pub fn emit_state(app: &AppHandle) {
    let snapshot = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner.snapshot.clone()
    };
    tray::update_tooltip(app, &tooltip_for(&snapshot));
    let _ = app.emit(EVENT_STATE, snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_args_maps_all_settings_cleanly() {
        let settings = Settings {
            with_models: vec!["qwen3_asr".into(), "sensevoice".into()],
            offline: true,
            engine_pack: Some("D:\\packs\\ep.zip".into()),
            fallback_online: true,
            ..Settings::default()
        };
        assert_eq!(
            build_args(&settings, true),
            vec![
                "--repair",
                "--with-model",
                "qwen3_asr",
                "--with-model",
                "sensevoice",
                "--offline",
                "--engine-pack",
                "D:\\packs\\ep.zip",
                "--fallback-online",
            ]
        );
    }

    #[test]
    fn stop_grace_uses_ever_ready_and_respects_dotenv_worker_timeout() {
        let dir = std::env::temp_dir().join(format!("blc-grace-test-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(stop_grace(false, &dir), SETUP_STOP_GRACE);
        assert_eq!(stop_grace(true, &dir), Duration::from_secs(45));

        std::fs::write(dir.join(".env"), "WORKER_SHUTDOWN_TIMEOUT_SECONDS=120\n").unwrap();
        assert_eq!(stop_grace(true, &dir), Duration::from_secs(135));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_progress_and_fallback_step_work() {
        assert_eq!(parse_fallback_step("[4/6] Dependency install..."), Some(4));
        assert_eq!(parse_fallback_step("  [6/6] Starting Web console..."), Some(6));
        assert_eq!(parse_fallback_step("[7/6] Invalid"), None);

        let raw: Value = serde_json::json!({
            "type": "progress",
            "phase": "download",
            "label": "model.bin",
            "completed": 104857600.0,
            "total": 209715200.0,
            "unit": "B",
            "percent": 50.0,
            "rate_bps": 5242880.0,
            "eta_s": 20,
            "elapsed_s": 18
        });
        let parsed = parse_progress_event(&raw).unwrap();
        assert_eq!(parsed.label, "model.bin");
        assert_eq!(parsed.percent, Some(50.0));
        assert_eq!(parsed.eta_s, Some(20));
    }
}
