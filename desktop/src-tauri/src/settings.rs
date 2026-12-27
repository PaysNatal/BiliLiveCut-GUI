//! 设置持久化、Web 端口读写与启动器定位。
//!
//! 与 Python 启动器共享同一套目录约定：
//! - ``<启动器目录>/config/gui-settings.json`` 只属于 GUI（上游 launcher.json 的 schema 是封闭的）；
//! - ``<启动器目录>/config/launcher.json`` 是上游契约 ``{"schema":1,"web_port":N}``，GUI 以相同格式读写。

use crate::state::Settings;
use serde_json::json;
use std::path::{Path, PathBuf};

pub const DEFAULT_WEB_PORT: u16 = 8000;

pub fn read_settings(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
        .unwrap_or_default()
}

pub fn write_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let temp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&temp, body).map_err(|e| format!("无法写入设置：{e}"))?;
    std::fs::rename(&temp, path).map_err(|e| format!("无法保存设置：{e}"))
}

pub fn read_web_port(app_root: &Path) -> u16 {
    let path = app_root.join("config").join("launcher.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return DEFAULT_WEB_PORT;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return DEFAULT_WEB_PORT;
    };
    value
        .get("web_port")
        .and_then(|v| v.as_u64())
        .filter(|p| (1..=65535).contains(p))
        .map(|p| p as u16)
        .unwrap_or(DEFAULT_WEB_PORT)
}

/// 与上游 ``config/launcher_settings.py`` 的保存格式完全一致。
pub fn write_web_port(app_root: &Path, port: u16) -> Result<(), String> {
    if !(1..=65535).contains(&port) {
        return Err("端口必须是 1 到 65535 之间的整数".into());
    }
    let path = app_root.join("config").join("launcher.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    // 上游拒绝覆盖损坏的 launcher.json；这里保持同样克制，交给用户处理。
    if let Ok(existing) = std::fs::read_to_string(&path) {
        if serde_json::from_str::<serde_json::Value>(&existing).is_err() {
            return Err("现有 launcher.json 已损坏，为避免数据丢失未保存；请先修复或删除该文件".into());
        }
    }
    let body = format!("{}\n", json!({"schema": 1, "web_port": port}));
    std::fs::write(&path, body).map_err(|e| format!("无法保存端口：{e}"))
}

/// 判断启动器所在目录是 Full（自带 Python / 依赖 / FFmpeg）还是 Lite 布局。
pub fn detect_layout(launcher_dir: &Path) -> &'static str {
    let full = launcher_dir.join("portable-python").join("python.exe").is_file()
        || launcher_dir.join("vendor").join("wheels").is_dir();
    if full {
        "full"
    } else {
        "lite"
    }
}

/// 按优先级定位上游启动器：显式设置 → 环境变量 → GUI 同目录的 ``BiliLiveCut-Portable*.exe``。
pub fn locate_launcher(settings_launcher: Option<&str>, gui_dir: &Path) -> Option<PathBuf> {
    if let Some(configured) = settings_launcher.filter(|s| !s.trim().is_empty()) {
        let path = PathBuf::from(configured);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(env) = std::env::var_os("BLC_LAUNCHER_EXE") {
        let path = PathBuf::from(env);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(gui_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("BiliLiveCut-Portable") && n.to_ascii_lowercase().ends_with(".exe"))
        })
        .collect();
    candidates.sort_by_key(|path| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        let rank = if name == "bililivecut-portable.exe" {
            0
        } else if name.contains("lite") {
            1
        } else {
            2
        };
        (rank, name)
    });
    candidates.into_iter().next()
}
