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
        "plugins" => root.join("storage").join("plugins"),
        "logs" => root.join("storage").join("logs"),
        "launcher_logs" => root.join("logs"),
        "models" => root.join("models"),
        "config" => root.join("config"),
        _ => root.to_path_buf(),
    }
}

/// 解析当前激活的 Portable Runtime 源码目录（与上游 `runtime/current.json` 契约一致）。
fn active_runtime_source_dir(app_root: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(app_root.join("runtime").join("current.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let release_id = value.get("release_id")?.as_str()?.trim();
    if release_id.is_empty() || release_id.contains(['/', '\\']) || release_id == "." || release_id == ".." {
        return None;
    }
    let dir = app_root.join("runtime").join("releases").join(release_id);
    dir.is_dir().then_some(dir)
}

/// 构造与上游 Portable 文档一致的受管终端环境变量（.venv + 当前 Runtime + bin）。
pub(crate) fn managed_shell_env(app_root: &Path) -> Vec<(String, String)> {
    let mut envs = vec![
        ("BLC_PORTABLE".into(), "1".into()),
        ("BLC_APP_ROOT".into(), app_root.to_string_lossy().into_owned()),
    ];
    if let Some(source_dir) = active_runtime_source_dir(app_root) {
        let s = source_dir.to_string_lossy().into_owned();
        envs.push(("BLC_SOURCE_DIR".into(), s.clone()));
        envs.push(("PYTHONPATH".into(), s));
    }
    let venv_dir = app_root.join(".venv");
    if venv_dir.is_dir() {
        envs.push(("VIRTUAL_ENV".into(), venv_dir.to_string_lossy().into_owned()));
    }
    let mut prefix: Vec<PathBuf> = Vec::new();
    let venv_scripts = venv_dir.join("Scripts");
    if venv_scripts.is_dir() {
        prefix.push(venv_scripts);
    }
    let bin_dir = app_root.join("bin");
    if bin_dir.is_dir() {
        prefix.push(bin_dir);
    }
    if !prefix.is_empty() {
        if let Some(existing) = std::env::var_os("PATH") {
            prefix.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(prefix) {
            envs.push(("PATH".into(), joined.to_string_lossy().into_owned()));
        }
    }
    envs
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

/// 打开运行根目录的 `.env` 启动配置文件；文件未生成时不自动创建空文件以免跳过上游模板拷贝。
#[tauri::command]
pub async fn open_env_file(app: AppHandle) -> Result<(), String> {
    let env_path = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner.app_root.join(".env")
    };
    if !env_path.is_file() {
        return Err("尚未生成 .env 配置文件，请先启动一次完成初始化。".into());
    }
    app.opener()
        .open_path(env_path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| format!("无法打开 .env：{e}"))
}

/// 打开已配置好受管 `.venv` 与当前 Runtime 环境的终端，用于执行全部 `blc` CLI 命令或安装插件依赖。
#[tauri::command]
pub async fn open_managed_shell(app: AppHandle) -> Result<(), String> {
    let app_root = {
        let state = app.state::<AppState>();
        let inner = state.lock();
        inner.app_root.clone()
    };
    let envs = managed_shell_env(&app_root);
    let banner = "Write-Host 'BiliLiveCut 受管终端已就绪（.venv + 当前 Runtime）' -ForegroundColor Cyan; \
                  Write-Host '示例: python -m app.cli --help  |  python -m pip install -r storage\\plugins\\<插件>\\requirements.txt'";

    let spawned = if let Some(shell) = crate::util::which("pwsh").or_else(|| crate::util::which("powershell")) {
        std::process::Command::new(shell)
            .args(["-NoExit", "-Command", banner])
            .current_dir(&app_root)
            .envs(envs)
            .spawn()
    } else if let Some(cmd) = crate::util::which("cmd") {
        std::process::Command::new(cmd)
            .args(["/K", "echo BiliLiveCut 受管终端已就绪"])
            .current_dir(&app_root)
            .envs(envs)
            .spawn()
    } else {
        return Err("未找到 PowerShell 或 cmd，无法打开受管终端".into());
    };
    spawned.map(|_| ()).map_err(|e| format!("无法启动受管终端：{e}"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::now_ms;

    #[test]
    fn managed_shell_env_resolves_runtime_and_venv() {
        let dir = std::env::temp_dir().join(format!("blc-shell-test-{}-{}", std::process::id(), now_ms()));
        let release = dir.join("runtime").join("releases").join("rel-123");
        std::fs::create_dir_all(&release).unwrap();
        std::fs::create_dir_all(dir.join(".venv").join("Scripts")).unwrap();
        std::fs::write(
            dir.join("runtime").join("current.json"),
            r#"{"release_id": "rel-123"}"#,
        )
        .unwrap();

        let env_map: std::collections::HashMap<String, String> = managed_shell_env(&dir).into_iter().collect();
        assert_eq!(env_map.get("BLC_PORTABLE").map(String::as_str), Some("1"));
        assert_eq!(env_map.get("BLC_SOURCE_DIR"), Some(&release.to_string_lossy().into_owned()));
        assert_eq!(env_map.get("PYTHONPATH"), Some(&release.to_string_lossy().into_owned()));
        assert!(env_map.contains_key("VIRTUAL_ENV"));
        assert_eq!(resolve_path(&dir, "plugins"), dir.join("storage").join("plugins"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
