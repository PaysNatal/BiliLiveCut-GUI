//! 内嵌控制台：在同一窗口里放第二个 webview，加载启动器提供的本地 Web 控制台。
//!
//! 布局固定为“顶部 52px 外壳状态栏 + 下方整块控制台”。子 webview 不会自动跟随窗口，
//! 所以窗口尺寸变化时由 `sync` 重新计算边界。`add_child` 在 Windows 上必须从非主线程调用，
//! 否则会死锁；所有入口都从后台线程或 async 命令进入。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Position, Rect, Size, Webview, WebviewBuilder, WebviewUrl, Window,
};
use tauri_plugin_opener::OpenerExt;

pub const LABEL: &str = "console";
pub const BAR_HEIGHT: f64 = 52.0;

pub const EVENT_READY: &str = "blc://ready";
pub const EVENT_DOWN: &str = "blc://console-down";

static VISIBLE: AtomicBool = AtomicBool::new(false);

fn bounds_for(window: &Window) -> Option<Rect> {
    let size = window.inner_size().unwrap_or_default();
    if size.width == 0 || size.height == 0 {
        return None;
    }
    let scale = window.scale_factor().unwrap_or(1.0).max(0.1);
    let width = (size.width as f64 / scale).max(1.0);
    let height = (size.height as f64 / scale - BAR_HEIGHT).max(1.0);
    Some(Rect {
        position: Position::Logical(LogicalPosition::new(0.0, BAR_HEIGHT)),
        size: Size::Logical(LogicalSize::new(width, height)),
    })
}

fn fallback_bounds() -> Rect {
    Rect {
        position: Position::Logical(LogicalPosition::new(0.0, BAR_HEIGHT)),
        size: Size::Logical(LogicalSize::new(1180.0, 760.0 - BAR_HEIGHT)),
    }
}

/// 生成不覆盖同名文件的下载目标路径（例如 `project.zip` → `project (1).zip`）。
pub(crate) fn unique_download_path(dir: &Path, filename: &Path) -> PathBuf {
    let name = filename
        .file_name()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| std::ffi::OsStr::new("download"));
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = Path::new(name).extension().and_then(|s| s.to_str());
    for index in 1..=9999 {
        let candidate_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({index}).{e}"),
            _ => format!("{stem} ({index})"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    first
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
    let bounds = bounds_for(&window).unwrap_or_else(fallback_bounds);
    let open_app = app.clone();
    let dl_app = app.clone();
    let builder = WebviewBuilder::new(LABEL, WebviewUrl::External(parsed))
        .on_new_window(move |target_url, _features| {
            // 外链（target="_blank" / window.open）转交系统默认浏览器，不弹出裸 WebView2 窗口。
            if matches!(target_url.scheme(), "http" | "https") {
                let _ = open_app.opener().open_url(target_url.as_str(), None::<&str>);
            }
            NewWindowResponse::Deny
        })
        .on_download(move |_webview, event| {
            match event {
                DownloadEvent::Requested { destination, .. } => {
                    if let Ok(download_dir) = dl_app.path().download_dir() {
                        let _ = std::fs::create_dir_all(&download_dir);
                        *destination = unique_download_path(&download_dir, destination);
                    }
                    true
                }
                DownloadEvent::Finished { path, success, .. } => {
                    if success {
                        if let Some(saved) = path {
                            crate::launcher::log(&dl_app, "host", &format!("文件已下载：{}", saved.display()));
                        }
                    } else {
                        crate::launcher::log(&dl_app, "stderr", "内嵌控制台文件下载失败");
                    }
                    true
                }
                _ => true,
            }
        });
    let created = window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| format!("无法创建内嵌控制台：{e}"))?;
    VISIBLE.store(true, Ordering::Release);
    Ok(created)
}

/// 如果内嵌控制台已经存在但当前处于隐藏状态，仅在后台更新 URL 不改变可见性。
pub fn navigate_if_exists(app: &AppHandle, url: &str) {
    let Ok(parsed) = url.parse::<tauri::Url>() else {
        return;
    };
    if let Some(existing) = app.get_webview(LABEL) {
        if existing.url().map(|u| u != parsed).unwrap_or(true) {
            let _ = existing.navigate(parsed);
        }
    }
}

pub fn show(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        sync(app);
        let _ = webview.show();
        VISIBLE.store(true, Ordering::Release);
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.hide();
    }
    VISIBLE.store(false, Ordering::Release);
}

pub fn close(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.close();
    }
    VISIBLE.store(false, Ordering::Release);
}

pub fn reload(app: &AppHandle) {
    if let Some(webview) = app.get_webview(LABEL) {
        let _ = webview.eval("location.reload()");
    }
}

pub fn is_visible(app: &AppHandle) -> bool {
    app.get_webview(LABEL).is_some() && VISIBLE.load(Ordering::Acquire)
}

/// 窗口尺寸或缩放变化后让控制台重新填满状态栏以下的区域；最小化（0×0）时跳过避免布局抖动。
pub fn sync(app: &AppHandle) {
    if let (Some(window), Some(webview)) = (app.get_window("main"), app.get_webview(LABEL)) {
        if let Some(bounds) = bounds_for(&window) {
            let _ = webview.set_bounds(bounds);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::now_ms;

    #[test]
    fn unique_download_path_avoids_overwriting_existing_file() {
        let dir = std::env::temp_dir().join(format!("blc-dl-test-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = unique_download_path(&dir, Path::new("shotcut.zip"));
        assert_eq!(first, dir.join("shotcut.zip"));
        std::fs::write(&first, b"a").unwrap();
        let second = unique_download_path(&dir, Path::new("shotcut.zip"));
        assert_eq!(second, dir.join("shotcut (1).zip"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
