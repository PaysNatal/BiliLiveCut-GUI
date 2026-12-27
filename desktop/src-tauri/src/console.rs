//! 内嵌控制台：在同一窗口里放第二个 webview，加载启动器提供的本地 Web 控制台。
//!
//! 布局固定为“顶部 52px 外壳状态栏 + 下方整块控制台”。子 webview 不会自动跟随窗口，
//! 所以窗口尺寸变化时由 `sync` 重新计算边界。`add_child` 在 Windows 上必须从非主线程调用，
//! 否则会死锁；所有入口都从后台线程或 async 命令进入。

use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Position, Rect, Size, Webview, WebviewBuilder, WebviewUrl, Window,
};

pub const LABEL: &str = "console";
pub const BAR_HEIGHT: f64 = 52.0;

pub const EVENT_READY: &str = "blc://ready";
pub const EVENT_DOWN: &str = "blc://console-down";

fn bounds_for(window: &Window) -> Rect {
    let size = window.inner_size().unwrap_or_default();
    let scale = window.scale_factor().unwrap_or(1.0);
    let width = size.width as f64 / scale;
    let height = (size.height as f64 / scale - BAR_HEIGHT).max(1.0);
    Rect {
        position: Position::Logical(LogicalPosition::new(0.0, BAR_HEIGHT)),
        size: Size::Logical(LogicalSize::new(width, height)),
    }
}

/// 创建（或复用）控制台 webview 并导航到 ``url``。
pub fn ensure(app: &AppHandle, url: &str) -> Result<Webview, String> {
    let parsed: tauri::Url = url.parse().map_err(|e| format!("控制台地址无效：{e}"))?;
    if let Some(existing) = app.get_webview(LABEL) {
        if existing.url().map(|u| u != parsed).unwrap_or(true) {
            let _ = existing.navigate(parsed);
        }
        return Ok(existing);
    }
    let window = app
        .get_window("main")
        .ok_or_else(|| "找不到主窗口".to_string())?;
    let bounds = bounds_for(&window);
    window
        .add_child(
            WebviewBuilder::new(LABEL, WebviewUrl::External(parsed)),
            bounds.position,
            bounds.size,
        )
        .map_err(|e| format!("无法创建内嵌控制台：{e}"))
}

pub fn show(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        sync(app);
        let _ = webview.show();
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.hide();
    }
}

pub fn close(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.close();
    }
}

pub fn reload(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.eval("location.reload()");
    }
}

pub fn is_visible(app: &AppHandle) -> bool {
    app.get_webview(LABEL).is_some()
}

/// 窗口尺寸或缩放变化后让控制台重新填满状态栏以下的区域。
pub fn sync(app: &AppHandle) {
    if let (Some(window), Some(webview)) = (app.get_window("main"), app.get_webview(LABEL)) {
        let _ = webview.set_bounds(bounds_for(&window));
    }
}
