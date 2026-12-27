//! BiliLiveCut 桌面外壳。
//!
//! 职责边界：业务（录制、转写、切片）全部在上游 Python 运行时里；本外壳只负责
//! 把启动器作为子进程托管起来、把进度画成界面、把 Web 控制台嵌进同一个窗口。

mod commands;
mod console;
mod launcher;
mod preflight;
mod settings;
mod state;
mod tray;
mod util;

use std::path::Path;
use tauri::Manager;

use crate::state::{AppState, Phase};

pub fn run() {
    tauri::Builder::default()
        // 必须最先注册：后续实例把焦点交还给已有窗口。
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| tray::focus_main(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::get_logs,
            commands::clear_logs,
            commands::get_settings,
            commands::save_settings,
            commands::get_web_port,
            commands::set_web_port,
            commands::preflight,
            commands::pick_launcher,
            commands::pick_engine_pack,
            commands::start,
            commands::repair_and_start,
            commands::stop,
            commands::run_tool,
            commands::cancel_tool,
            commands::set_panel_open,
            commands::open_console_in_browser,
            commands::open_url,
            commands::open_path,
            commands::open_env_file,
            commands::open_managed_shell,
            commands::show_console,
            commands::hide_console,
            commands::reload_console,
            commands::console_visible,
            commands::window_ready,
            commands::quit,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let gui_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| Path::new(".").to_path_buf());
            // GUI 自己的偏好固定放在 GUI 同目录；运行数据以启动器所在目录为根。
            let settings_path = gui_dir.join("config").join("gui-settings.json");
            let settings = settings::read_settings(&settings_path);
            let launcher = settings::locate_launcher(settings.launcher_path.as_deref(), &gui_dir);
            let app_root = launcher
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| gui_dir.clone());
            let layout = settings::detect_layout(&app_root);
            app.manage(state::AppState::new(app_root, settings, launcher, layout, settings_path));
            tray::setup(&handle)?;
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                let app = window.app_handle().clone();
                let (busy, to_tray) = {
                    let state = app.state::<AppState>();
                    let inner = state.lock();
                    (
                        inner.has_active_work(),
                        inner.settings.close_behavior == "tray"
                            && inner.snapshot.phase == Phase::Running
                            && inner.tool_process.is_none(),
                    )
                };
                if !busy {
                    return;
                }
                api.prevent_close();
                if to_tray {
                    let _ = window.hide();
                    return;
                }
                // 第一次关闭 = 优雅停止并等待；停止过程中再次关闭 = 强制结束。
                let already_stopping = {
                    let state = app.state::<AppState>();
                    let mut inner = state.lock();
                    std::mem::replace(&mut inner.pending_exit, true)
                };
                if already_stopping {
                    launcher::force_kill(&app);
                } else {
                    commands::begin_quit(&app);
                }
            }
            tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. } => {
                console::sync(window.app_handle());
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                launcher::force_kill(app);
            }
        });
}
