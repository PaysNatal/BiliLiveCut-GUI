//! 前端可调用的命令。会触碰 webview 或等待子进程的命令一律是 async，
//! 这样它们运行在线程池而不是主线程上——``add_child`` 等调用在主线程会死锁。
//!
//! Tauri 要求带借用参数（``State<'_, _>``）的 async 命令必须返回 ``Result``，
//! 所以只读命令也统一返回 ``Result<T, String>``；前端 ``invoke`` 会自动解包。

use crate::state::{AppState, LogLine, Settings, Snapshot};
use crate::{console, launcher, preflight, settings, tray};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn get_snapshot(state: State<'_, AppState>) -> Result<Snapshot, String> {
    Ok(state.lock().snapshot.clone())
}

#[tauri::command]
pub async fn get_logs(state: State<'_, AppState>) -> Result<Vec<LogLine>, String> {
    Ok(state.lock().logs.iter().cloned().collect())
}

#[tauri::command]
pub async fn clear_logs(state: State<'_, AppState>) -> Result<(), String> {
    state.lock().logs.clear();
    Ok(())
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    Ok(state.lock().settings.clone())
}

#[tauri::command]
pub async fn save_settings(state: State<'_, AppState>, mut settings: Settings) -> Result<Settings, String> {
    settings.with_models.retain(|m| matches!(m.as_str(), "qwen3_asr" | "sensevoice"));
    if !matches!(settings.pip_index.as_str(), "aliyun" | "tuna" | "official") {
        settings.pip_index = "aliyun".into();
    }
    if !matches!(settings.close_behavior.as_str(), "stop" | "tray") {
        settings.close_behavior = "stop".into();
    }
    if let Some(raw) = settings.hf_endpoint.as_deref().map(str::trim) {
        if raw.is_empty() {
            settings.hf_endpoint = None;
        } else if !(raw.starts_with("https://") || raw.starts_with("http://")) {
            return Err("模型镜像地址必须以 http:// 或 https:// 开头".into());
        } else {
            settings.hf_endpoint = Some(raw.trim_end_matches('/').to_string());
        }
    }
    let path = state.lock().settings_path.clone();
    settings::write_settings(&path, &settings)?;
    state.lock().settings = settings.clone();
    Ok(settings)
}

#[tauri::command]
pub async fn get_web_port(state: State<'_, AppState>) -> Result<u16, String> {
    let root = state.lock().app_root.clone();
    Ok(settings::read_web_port(&root))
}

#[tauri::command]
pub async fn set_web_port(state: State<'_, AppState>, port: u16) -> Result<(), String> {
    let root = state.lock().app_root.clone();
    settings::write_web_port(&root, port)
}

#[tauri::command]
pub async fn preflight(app: AppHandle) -> Result<preflight::PreflightReport, String> {
    let state = app.state::<AppState>();
    let (launcher, root) = {
        let inner = state.lock();
        (inner.snapshot.launcher.clone().map(PathBuf::from), inner.app_root.clone())
    };
    let report = preflight::run(launcher.as_deref(), &root);
    {
        let mut inner = state.lock();
        inner.snapshot.launcher = report.launcher.clone();
        inner.snapshot.layout = report.layout.clone();
        inner.snapshot.fresh_install = report.fresh_install;
    }
    launcher::emit_state(&app);
    Ok(report)
}

/// 让用户手动指认启动器；随后把运行根目录切换到它所在的目录。
#[tauri::command]
pub async fn pick_launcher(app: AppHandle, state: State<'_, AppState>) -> Result<Option<Settings>, String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("BiliLiveCut 启动器", &["exe"])
        .set_title("选择 BiliLiveCut-Portable-Lite-*.exe")
        .blocking_pick_file();
    let Some(file) = picked else {
        return Ok(None);
    };
    let path = file.into_path().map_err(|e| e.to_string())?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| Path::new(".").to_path_buf());
    let layout = settings::detect_layout(&dir);
    let settings_path = state.lock().settings_path.clone();
    let mut updated = state.lock().settings.clone();
    updated.launcher_path = Some(path.to_string_lossy().into_owned());
    settings::write_settings(&settings_path, &updated)?;
    {
        let mut inner = state.lock();
        inner.app_root = dir.clone();
        inner.settings = updated.clone();
        inner.snapshot.launcher = Some(path.to_string_lossy().into_owned());
        inner.snapshot.app_root = Some(dir.to_string_lossy().into_owned());
        inner.snapshot.layout = layout.into();
        inner.snapshot.fresh_install = !dir.join(".venv").exists();
    }
    launcher::emit_state(&app);
    Ok(Some(updated))
}

#[tauri::command]
pub async fn pick_engine_pack(app: AppHandle) -> Result<Option<String>, String> {
    app.dialog()
        .file()
        .add_filter("Engine Pack", &["zip"])
        .set_title("选择 BiliLiveCut-EnginePack-*.zip")
        .blocking_pick_file()
        .map(|file| file.into_path().map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string()))
        .transpose()
}

#[derive(Deserialize, Default)]
pub struct StartOptions {
    #[serde(default)]
    pub repair: bool,
}

#[tauri::command]
pub async fn start(app: AppHandle, options: StartOptions) -> Result<(), String> {
    launcher::start(&app, options.repair)
}

#[tauri::command]
pub async fn repair_and_start(app: AppHandle) -> Result<(), String> {
    launcher::repair_and_start(&app)
}

#[tauri::command]
pub async fn stop(app: AppHandle) -> Result<(), String> {
    launcher::stop(&app)
}

#[tauri::command]
pub async fn run_tool(app: AppHandle, tool: String) -> Result<(), String> {
    launcher::run_tool(&app, &tool)
}

#[tauri::command]
pub async fn cancel_tool(app: AppHandle) -> Result<(), String> {
    launcher::cancel_tool(&app)
}

/// 同步外壳抽屉（设置/工具箱）开关状态，确保抽屉打开时内嵌控制台不盖在最上层。
#[tauri::command]
pub async fn set_panel_open(app: AppHandle, open: bool) -> Result<(), String> {
    let should_show = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        inner.panel_open = open;
        !open && inner.snapshot.console_ready
    };
    if open {
        console::hide(&app);
    } else if should_show {
        let url = console_url(&app)?;
        console::ensure(&app, &url)?;
        console::show(&app);
    }
    Ok(())
}

/// 当前控制台地址：优先用启动器上报的，否则按持久化端口拼接。
pub fn console_url(app: &AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>();
    let inner = state.lock();
    if let Some(url) = inner.snapshot.console_url.clone() {
        return Ok(url);
    }
    let port = settings::read_web_port(&inner.app_root);
    Ok(format!("http://127.0.0.1:{port}"))
}

pub fn open_console_in_browser_sync(app: &AppHandle) -> Result<(), String> {
    let url = console_url(app)?;
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_console_in_browser(app: AppHandle) -> Result<(), String> {
    open_console_in_browser_sync(&app)
}

/// 只放行 http(s) 链接：用于环境检查里的下载页等外部链接。
#[tauri::command]
pub async fn open_url(app: AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("只允许打开 http(s) 链接".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

fn resolve_path(root: &Path, target: &str) -> PathBuf {
    match target {
        "app_root" => root.to_path_buf(),
        "data" | "storage" => root.join("storage"),
        "clips" => root.join("storage").join("clips"),
        "raw" => root.join("storage").join("raw"),
        "logs" => root.join("storage").join("logs"),
        "launcher_logs" => root.join("logs"),
        "models" => root.join("models"),
        "config" => root.join("config"),
        _ => root.to_path_buf(),
    }
}

#[tauri::command]
pub async fn open_path(app: AppHandle, target: String) -> Result<(), String> {
    let path = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        resolve_path(&inner.app_root, &target)
    };
    std::fs::create_dir_all(&path).map_err(|e| format!("无法创建目录 {}：{e}", path.display()))?;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn show_console(app: AppHandle) -> Result<(), String> {
    let url = console_url(&app)?;
    console::ensure(&app, &url)?;
    console::show(&app);
    Ok(())
}

#[tauri::command]
pub async fn hide_console(app: AppHandle) -> Result<(), String> {
    console::hide(&app);
    Ok(())
}

#[tauri::command]
pub async fn reload_console(app: AppHandle) -> Result<(), String> {
    console::reload(&app);
    Ok(())
}

#[tauri::command]
pub async fn console_visible(app: AppHandle) -> Result<bool, String> {
    Ok(console::is_visible(&app))
}

/// 前端首帧渲染完成后调用，避免启动时白屏闪烁。
#[tauri::command]
pub async fn window_ready(app: AppHandle) -> Result<(), String> {
    tray::focus_main(&app);
    Ok(())
}

#[tauri::command]
pub async fn quit(app: AppHandle) -> Result<(), String> {
    begin_quit(&app);
    Ok(())
}

/// 优雅退出：服务或维护工具运行中则先请求停止，待退出后由监管线程结束应用。
pub fn begin_quit(app: &AppHandle) {
    let (launcher_busy, tool_busy) = {
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        let launcher_busy = inner.snapshot.is_busy();
        let tool_busy = inner.tool_process.is_some();
        if launcher_busy || tool_busy {
            inner.pending_exit = true;
            inner.pending_restart_repair = false;
        }
        (launcher_busy, tool_busy)
    };
    if launcher_busy {
        let _ = launcher::stop(app);
    }
    if tool_busy {
        let _ = launcher::cancel_tool(app);
    }
    if !launcher_busy && !tool_busy {
        app.exit(0);
    }
}
