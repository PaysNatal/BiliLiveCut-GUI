//! 设置持久化、Web 端口读写与启动器定位。
//!
//! 与 Python 启动器共享同一套目录约定：
//! - ``<GUI 目录>/config/gui-settings.json`` 只属于 GUI（上游 launcher.json 的 schema 是封闭的）；
//! - ``<启动器目录>/config/launcher.json`` 是上游契约 ``{"schema":1,"web_port":N}``，GUI 以相同格式读写。

use crate::state::{now_ms, Settings};
use serde_json::json;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_WEB_PORT: u16 = 8000;
const REPLACE_ATTEMPTS: usize = 6;

/// 原子写入并在 Windows 共享冲突（杀毒/索引器短时占用）时有限重试。
fn write_file_atomic(path: &Path, body: &str, label: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("config.json");
    let temp = path.with_file_name(format!(".{file_name}.{}.{}.tmp", std::process::id(), now_ms()));
    if let Err(e) = std::fs::write(&temp, body) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("无法写入{label}：{e}"));
    }
    for attempt in 0..REPLACE_ATTEMPTS {
        match std::fs::rename(&temp, path) {
            Ok(()) => return Ok(()),
            Err(err) if should_retry_replace(&err) && attempt + 1 < REPLACE_ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(40 * (attempt as u64 + 1)));
            }
            Err(err) => {
                let _ = std::fs::remove_file(&temp);
                return Err(format!("无法保存{label}：{err}"));
            }
        }
    }
    let _ = std::fs::remove_file(&temp);
    Err(format!("无法保存{label}：文件持续被占用"))
}

fn should_retry_replace(err: &std::io::Error) -> bool {
    if err.kind() == ErrorKind::PermissionDenied {
        return true;
    }
    // Windows ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
    matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

pub fn read_settings(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
        .unwrap_or_default()
}

pub fn write_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    let body = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    write_file_atomic(path, &(body + "\n"), "设置")
}

/// 严格校验上游 ``config/launcher.json`` schema：只允许 ``{"schema": 1, "web_port": 1..=65535}``。
fn parse_launcher_json_port(raw: &str) -> Result<u16, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "现有 launcher.json 不是合法 JSON".to_string())?;
    let Some(map) = value.as_object() else {
        return Err("现有 launcher.json 根节点必须是 JSON 对象".into());
    };
    if map.len() != 2 || !map.contains_key("schema") || !map.contains_key("web_port") {
        return Err("现有 launcher.json 包含未知或缺失字段（仅支持 schema 与 web_port）".into());
    }
    let Some(schema) = map.get("schema").and_then(|v| v.as_u64()) else {
        return Err("现有 launcher.json 的 schema 字段无效".into());
    };
    if schema != 1 {
        return Err(format!("不支持的 launcher.json schema 版本：{schema}"));
    }
    let Some(port) = map.get("web_port").and_then(|v| v.as_u64()) else {
        return Err("现有 launcher.json 的 web_port 字段无效".into());
    };
    if !(1..=65535).contains(&port) {
        return Err("现有 launcher.json 的 web_port 超出合法范围".into());
    }
    Ok(port as u16)
}

pub fn read_web_port(app_root: &Path) -> u16 {
    let path = app_root.join("config").join("launcher.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return DEFAULT_WEB_PORT;
    };
    parse_launcher_json_port(&raw).unwrap_or(DEFAULT_WEB_PORT)
}

/// 与上游 ``config/launcher_settings.py`` 的保存格式、损坏保护与原子替换完全一致。
pub fn write_web_port(app_root: &Path, port: u16) -> Result<(), String> {
    if !(1..=65535).contains(&port) {
        return Err("端口必须是 1 到 65535 之间的整数".into());
    }
    let path = app_root.join("config").join("launcher.json");
    // 上游拒绝覆盖损坏或新 schema 的 launcher.json；这里保持同样克制，避免数据丢失。
    if path.exists() {
        let existing = std::fs::read_to_string(&path).map_err(|e| format!("无法读取现有 launcher.json：{e}"))?;
        if let Err(reason) = parse_launcher_json_port(&existing) {
            return Err(format!("{reason}，为避免覆盖重要配置未保存；请先检查或删除该文件"));
        }
    }
    let body = serde_json::to_string_pretty(&json!({"schema": 1, "web_port": port}))
        .map_err(|e| e.to_string())?
        + "\n";
    write_file_atomic(&path, &body, "端口配置")
}

/// 统计启动器目录 `vendor/wheels/` 内的离线 `.whl` 依赖包数量。
pub fn count_wheels(dir: &Path) -> usize {
    let wheels_dir = dir.join("vendor").join("wheels");
    let Ok(entries) = std::fs::read_dir(wheels_dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("whl"))
        })
        .count()
}

/// 判断启动器所在目录是否包含完整版所需的全部随包组件（Python、离线依赖包、FFmpeg/FFprobe）。
pub fn detect_layout(launcher_dir: &Path) -> &'static str {
    let has_python = launcher_dir.join("portable-python").join("python.exe").is_file();
    let has_wheels = count_wheels(launcher_dir) > 0;
    let has_ffmpeg = launcher_dir.join("bin").join("ffmpeg.exe").is_file();
    let has_ffprobe = launcher_dir.join("bin").join("ffprobe.exe").is_file();
    if has_python && has_wheels && has_ffmpeg && has_ffprobe {
        "full"
    } else {
        "incomplete"
    }
}

/// 按优先级定位上游启动器：显式设置 → 环境变量 → GUI 同目录的 ``BiliLiveCut-Portable.exe``（兼容其它 Portable 命名）。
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
        let rank = if name == "bililivecut-portable.exe" { 0 } else { 1 };
        (rank, name)
    });
    candidates.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blc-gui-settings-{tag}-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_roundtrip_preserves_hf_endpoint_and_defaults() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("config").join("gui-settings.json");
        let mut s = Settings::default();
        s.hf_endpoint = Some("https://hf-mirror.com/".into());
        s.with_models = vec!["sensevoice".into()];
        write_settings(&path, &s).unwrap();
        let loaded = read_settings(&path);
        assert_eq!(loaded, s);
        assert_eq!(loaded.normalized_hf_endpoint().as_deref(), Some("https://hf-mirror.com"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_web_port_rejects_unknown_schema_and_extra_fields() {
        let dir = temp_dir("launcher-json");
        let cfg = dir.join("config").join("launcher.json");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();

        // 正常写入与读取
        write_web_port(&dir, 8123).unwrap();
        assert_eq!(read_web_port(&dir), 8123);

        // 未知 schema 必须拒绝覆盖
        std::fs::write(&cfg, r#"{"schema": 2, "web_port": 9000}"#).unwrap();
        assert!(write_web_port(&dir, 8200).is_err());
        assert_eq!(read_web_port(&dir), DEFAULT_WEB_PORT);

        // 额外未知字段必须拒绝覆盖
        std::fs::write(&cfg, r#"{"schema": 1, "web_port": 9000, "extra": true}"#).unwrap();
        assert!(write_web_port(&dir, 8200).is_err());

        // 非法端口拒绝
        assert!(write_web_port(&dir, 0).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_ignores_legacy_pip_index_field() {
        let dir = temp_dir("legacy");
        let path = dir.join("config").join("gui-settings.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"auto_start": false, "pip_index": "aliyun"}"#).unwrap();
        let loaded = read_settings(&path);
        assert!(!loaded.auto_start);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_layout_requires_complete_bundle_components() {
        let dir = temp_dir("layout");
        assert_eq!(detect_layout(&dir), "incomplete");
        std::fs::create_dir_all(dir.join("vendor").join("wheels")).unwrap();
        assert_eq!(detect_layout(&dir), "incomplete");
        std::fs::write(dir.join("vendor").join("wheels").join("demo-1.0-py3-none-any.whl"), b"").unwrap();
        std::fs::create_dir_all(dir.join("portable-python")).unwrap();
        std::fs::write(dir.join("portable-python").join("python.exe"), b"").unwrap();
        assert_eq!(detect_layout(&dir), "incomplete");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("ffmpeg.exe"), b"").unwrap();
        std::fs::write(dir.join("bin").join("ffprobe.exe"), b"").unwrap();
        assert_eq!(detect_layout(&dir), "full");
        assert_eq!(count_wheels(&dir), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
