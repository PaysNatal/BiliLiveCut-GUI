//! 系统托盘：录制期间把窗口收起来，服务仍在后台运行。

use std::error::Error;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

pub fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "在浏览器中打开控制台", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "停止服务", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &open, &stop, &PredefinedMenuItem::separator(app)?, &quit])?;
    let Some(icon) = app.default_window_icon().cloned() else {
        return Err("缺少应用图标".into());
    };
    let tray = TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("BiliLiveCut")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => focus_main(app),
            "open" => {
                // 菜单回调在主线程：这里必须同步，不能调用 async 命令。
                if let Err(error) = crate::commands::open_console_in_browser_sync(app) {
                    crate::launcher::log(app, "host", &error);
                }
            }
            "stop" => {
                let _ = crate::launcher::stop(app);
            }
            "quit" => crate::commands::begin_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                focus_main(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(tray);
    Ok(())
}

pub fn update_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(text));
    }
}

pub fn focus_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}
