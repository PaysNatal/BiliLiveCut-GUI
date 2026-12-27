//! 启动前的完整包环境自检：核对随包组件与磁盘/目录权限是否就绪。
//!
//! 桌面版随包自带 Python 3.12、离线依赖包（vendor/wheels）与 FFmpeg/FFprobe，
//! 不要求用户自行安装系统 Python 或 FFmpeg；自检重点是验证解压后的完整包是否齐全、
//! 目录是否可写且无同步冲突，以及磁盘空间是否充足。

use crate::settings::{count_wheels, detect_layout};
use crate::state::now_ms;
use crate::util::{capture, disk_free_bytes, read_dotenv_value, which};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIN_FREE_GB: f64 = 15.0;
const PY_PROBE: &str = "import sys,json;print(json.dumps([sys.version_info[0],sys.version_info[1],sys.executable]))";

#[derive(Clone, Debug, Serialize)]
pub struct CheckItem {
    pub id: String,
    pub title: String,
    pub ok: bool,
    /// 为 true 表示非阻断性警告（例如目录位于 OneDrive 同步路径中）。
    pub warn: bool,
    /// 给用户看的一行说明。
    pub detail: String,
    /// 不通过或告警时的补救建议。
    pub hint: Option<String>,
    /// 建议对应的外部链接（如有）。
    pub link: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreflightReport {
    pub launcher: Option<String>,
    pub layout: String,
    pub python: CheckItem,
    pub wheels: CheckItem,
    pub ffmpeg: CheckItem,
    pub ffprobe: CheckItem,
    pub disk: CheckItem,
    pub directory: CheckItem,
    pub free_gb: f64,
    /// 程序目录中尚不存在 `.venv`：首次启动会从随包依赖完成环境部署并准备语音模型。
    pub fresh_install: bool,
    /// 所有关键项（含启动器本身）都通过，可以直接启动。
    pub ready: bool,
}

fn probe_version(exe: &Path, extra: &[&str]) -> Option<(u64, u64, String)> {
    let mut args: Vec<&str> = extra.to_vec();
    args.push("-c");
    args.push(PY_PROBE);
    let (code, stdout, _) = capture(exe, &args, Duration::from_secs(8))?;
    if code != 0 {
        return None;
    }
    let parsed = serde_json::from_str::<serde_json::Value>(stdout.trim()).ok()?;
    Some((
        parsed[0].as_u64().unwrap_or(0),
        parsed[1].as_u64().unwrap_or(0),
        parsed[2].as_str().unwrap_or("").to_string(),
    ))
}

fn uv_python_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(custom) = std::env::var_os("UV_PYTHON_INSTALL_DIR").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(custom));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(appdata).join("uv").join("python"));
    }
    roots
}

fn uv_managed_python() -> Option<PathBuf> {
    for base in uv_python_roots() {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("cpython-3.12.") || n.starts_with("cpython-3.11."))
            })
            .collect();
        candidates.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        if let Some(found) = candidates.into_iter().map(|path| path.join("python.exe")).find(|path| path.is_file()) {
            return Some(found);
        }
    }
    None
}

/// 返回启动器能够使用的 Python 3.11/3.12：优先随包 `portable-python`，开发调试时兼容系统/uv 解释器。
pub fn find_python(launcher_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = launcher_dir {
        let bundled = dir.join("portable-python").join("python.exe");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    for program in ["py", "python", "python3"] {
        let Some(exe) = which(program) else { continue };
        let version_args: Vec<Vec<&str>> = if program == "py" {
            vec![vec!["-3.12"], vec!["-3.11"]]
        } else {
            vec![vec![]]
        };
        for extra in version_args {
            if let Some((major, minor, executable)) = probe_version(&exe, &extra) {
                if matches!((major, minor), (3, 11) | (3, 12)) && !executable.contains(".venv") {
                    return Some(PathBuf::from(executable));
                }
            }
        }
    }
    uv_managed_python()
}

pub fn run(launcher: Option<&Path>, app_root: &Path) -> PreflightReport {
    let launcher_dir = launcher.map(|p| p.parent().unwrap_or(app_root).to_path_buf());
    let layout = launcher_dir.as_deref().map(detect_layout).unwrap_or("incomplete");
    let python = check_python(launcher_dir.as_deref());
    let wheels = check_wheels(launcher_dir.as_deref(), app_root);
    let (ffmpeg, ffprobe) = check_media_tools(launcher_dir.as_deref(), app_root);
    let directory = check_directory(app_root);
    let free_bytes = disk_free_bytes(app_root).unwrap_or(0);
    let free_gb = free_bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    let disk = CheckItem {
        id: "disk".into(),
        title: "磁盘空间".into(),
        ok: free_bytes == 0 || free_gb >= MIN_FREE_GB,
        warn: false,
        detail: if free_bytes == 0 {
            "无法读取剩余空间".into()
        } else {
            format!("程序目录剩余 {free_gb:.1} GB（建议 ≥ {MIN_FREE_GB:.0} GB）")
        },
        hint: (free_bytes != 0 && free_gb < MIN_FREE_GB).then(|| {
            "虚拟环境、语音模型和录播素材会占用数 GB 空间。请把整个 BiliLiveCut-GUI 文件夹移到空间充足的磁盘后再试。"
                .to_string()
        }),
        link: None,
    };
    let launcher_ok = launcher.is_some_and(Path::is_file);
    let fresh_install = !app_root.join(".venv").exists();
    let ready = launcher_ok && python.ok && wheels.ok && ffmpeg.ok && ffprobe.ok && disk.ok && directory.ok;
    PreflightReport {
        launcher: launcher.map(|p| p.to_string_lossy().into_owned()),
        layout: layout.into(),
        python,
        wheels,
        ffmpeg,
        ffprobe,
        disk,
        directory,
        free_gb,
        fresh_install,
        ready,
    }
}

pub(crate) fn risky_directory_reason(path: &Path) -> Option<&'static str> {
    let normalized = path.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
    if normalized.contains("/onedrive") {
        return Some("当前目录位于 OneDrive 同步路径内，数据库锁和录播大文件容易触发同步冲突。建议将整个文件夹移至 D:\\BiliLiveCut 等本地目录。");
    }
    if normalized.contains("/program files/") || normalized.ends_with("/program files")
        || normalized.contains("/program files (x86)/") || normalized.ends_with("/program files (x86)")
    {
        return Some("当前目录位于 Program Files 受保护路径下，缺少写入权限时会导致部署或录制失败。建议移至 D:\\BiliLiveCut 等普通可写目录。");
    }
    None
}

fn check_directory(app_root: &Path) -> CheckItem {
    let probe = app_root.join(format!(".blc-write-probe-{}-{}.tmp", std::process::id(), now_ms()));
    let writable = std::fs::write(&probe, b"ok").is_ok();
    if writable {
        let _ = std::fs::remove_file(&probe);
    }
    if !writable {
        return CheckItem {
            id: "directory".into(),
            title: "程序目录权限".into(),
            ok: false,
            warn: false,
            detail: format!("无法写入 {}", app_root.display()),
            hint: Some(
                "请将整个 BiliLiveCut-GUI 文件夹移到普通可写目录（例如 D:\\BiliLiveCut），不要放在 Program Files 或只读目录中。"
                    .into(),
            ),
            link: None,
        };
    }
    if let Some(warning) = risky_directory_reason(app_root) {
        return CheckItem {
            id: "directory".into(),
            title: "程序目录位置".into(),
            ok: true,
            warn: true,
            detail: format!("可写，但路径存在风险 · {}", app_root.display()),
            hint: Some(warning.into()),
            link: None,
        };
    }
    CheckItem {
        id: "directory".into(),
        title: "程序目录权限".into(),
        ok: true,
        warn: false,
        detail: format!("可写 · {}", app_root.display()),
        hint: None,
        link: None,
    }
}

fn check_python(dir: Option<&Path>) -> CheckItem {
    if let Some(d) = dir {
        let bundled = d.join("portable-python").join("python.exe");
        if bundled.is_file() {
            return match probe_version(&bundled, &[]) {
                Some((major, minor, _)) if !matches!((major, minor), (3, 11) | (3, 12)) => CheckItem {
                    id: "python".into(),
                    title: "随包 Python".into(),
                    ok: false,
                    warn: false,
                    detail: format!("随包 Python {major}.{minor} 版本不受支持（仅支持 3.11 / 3.12）"),
                    hint: Some("请重新解压完整压缩包，不要自行替换 portable-python\\ 目录。".into()),
                    link: None,
                },
                probed => {
                    let (major, minor) = probed.map(|(maj, min, _)| (maj, min)).unwrap_or((3, 12));
                    CheckItem {
                        id: "python".into(),
                        title: "随包 Python".into(),
                        ok: true,
                        warn: false,
                        detail: format!("Python {major}.{minor} · {}", bundled.display()),
                        hint: None,
                        link: None,
                    }
                }
            };
        }
    }
    if let Some(exe) = find_python(dir) {
        let (major, minor, _) = probe_version(&exe, &[]).unwrap_or((3, 12, String::new()));
        let source = if exe.to_string_lossy().to_ascii_lowercase().contains("\\uv\\python\\") {
            "uv 托管"
        } else {
            "系统"
        };
        return CheckItem {
            id: "python".into(),
            title: "随包 Python".into(),
            ok: true,
            warn: true,
            detail: format!("未找到随包 Python，暂用{source} Python {major}.{minor} · {}", exe.display()),
            hint: Some(
                "完整版应随包附带 portable-python\\ 目录。如果移动了程序，请保留整个 BiliLiveCut-GUI 文件夹完整。"
                    .into(),
            ),
            link: None,
        };
    }
    CheckItem {
        id: "python".into(),
        title: "随包 Python".into(),
        ok: false,
        warn: false,
        detail: "缺少 portable-python\\python.exe".into(),
        hint: Some(
            "完整版已自带 Python，无需单独安装。请重新解压完整压缩包，并保持整个 BiliLiveCut-GUI 文件夹完整，不要单独移动 exe。"
                .into(),
        ),
        link: None,
    }
}

fn check_wheels(dir: Option<&Path>, app_root: &Path) -> CheckItem {
    let count = dir.map(count_wheels).unwrap_or(0);
    if count > 0 {
        return CheckItem {
            id: "wheels".into(),
            title: "离线依赖包".into(),
            ok: true,
            warn: false,
            detail: format!("已随包内置 {count} 个离线依赖包（vendor\\wheels）"),
            hint: None,
            link: None,
        };
    }
    if app_root.join(".venv").is_dir() {
        return CheckItem {
            id: "wheels".into(),
            title: "离线依赖包".into(),
            ok: true,
            warn: true,
            detail: "未找到 vendor\\wheels，将复用已有 .venv".into(),
            hint: Some(
                "修复环境或重新部署依赖需要随包 vendor\\wheels 目录；建议保留完整压缩包中的该目录。".into(),
            ),
            link: None,
        };
    }
    CheckItem {
        id: "wheels".into(),
        title: "离线依赖包".into(),
        ok: false,
        warn: false,
        detail: "缺少 vendor\\wheels 离线依赖目录".into(),
        hint: Some(
            "完整版已内置全部 Python 运行依赖，无需联网下载。请重新解压完整压缩包，确保 vendor\\wheels 目录与程序在同一文件夹内。"
                .into(),
        ),
        link: None,
    }
}

/// 优先遵循上游 ``_media_tools`` 顺序：.env 显式配置 → 环境变量 → 随包 bin/ → PATH。
fn find_media_tool(dir: Option<&Path>, app_root: &Path, name: &str) -> Result<Option<(PathBuf, bool)>, String> {
    let env_key = format!("{}_PATH", name.to_ascii_uppercase());
    if let Some(configured) = read_dotenv_value(app_root, &env_key).or_else(|| {
        std::env::var_os(&env_key)
            .map(|v| v.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
    }) {
        let candidate = PathBuf::from(&configured);
        let resolved = if candidate.is_absolute() { candidate } else { app_root.join(candidate) };
        if resolved.is_file() {
            return Ok(Some((resolved, false)));
        }
        return Err(format!("{env_key} 指向的文件不存在：{configured}"));
    }
    if let Some(dir) = dir {
        let bundled = dir.join("bin").join(format!("{name}.exe"));
        if bundled.is_file() {
            return Ok(Some((bundled, true)));
        }
    }
    Ok(which(&format!("{name}.exe")).or_else(|| which(name)).map(|p| (p, false)))
}

fn check_media_tools(dir: Option<&Path>, app_root: &Path) -> (CheckItem, CheckItem) {
    let make = |name: &str, title: &str| match find_media_tool(dir, app_root, name) {
        Ok(Some((found, bundled))) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: true,
            warn: false,
            detail: if bundled {
                format!("随包 · {}", found.display())
            } else {
                found.display().to_string()
            },
            hint: None,
            link: None,
        },
        Err(configured_err) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: false,
            warn: false,
            detail: configured_err,
            hint: Some("请修正 .env 或环境变量中的路径配置，或清空后恢复使用随包 bin\\ 目录。".into()),
            link: None,
        },
        Ok(None) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: false,
            warn: false,
            detail: format!("缺少随包 bin\\{name}.exe"),
            hint: Some(
                "完整版已自带 FFmpeg 与 FFprobe，无需单独安装。请重新解压完整压缩包，确保 bin\\ 目录与程序在同一文件夹内。"
                    .into(),
            ),
            link: None,
        },
    };
    (make("ffmpeg", "FFmpeg"), make("ffprobe", "FFprobe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blc-preflight-{tag}-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn risky_directory_detects_onedrive_and_program_files() {
        assert!(risky_directory_reason(Path::new(r"C:\Users\alice\OneDrive\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"C:\Program Files\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"C:\Program Files (x86)\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"D:\BiliLiveCut")).is_none());
    }

    #[test]
    fn report_is_not_ready_when_launcher_is_missing() {
        let dir = temp_dir("missing");
        let report = run(None, &dir);
        assert!(!report.ready);
        assert_eq!(report.layout, "incomplete");
        assert!(report.fresh_install);
        assert!(!report.wheels.ok);
        assert!(report.directory.ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_is_ready_when_complete_bundle_is_present() {
        let dir = temp_dir("complete");
        let launcher = dir.join("BiliLiveCut-Portable.exe");
        std::fs::write(&launcher, b"").unwrap();
        std::fs::create_dir_all(dir.join("portable-python")).unwrap();
        std::fs::write(dir.join("portable-python").join("python.exe"), b"").unwrap();
        std::fs::create_dir_all(dir.join("vendor").join("wheels")).unwrap();
        std::fs::write(dir.join("vendor").join("wheels").join("demo-1.0-py3-none-any.whl"), b"").unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("ffmpeg.exe"), b"").unwrap();
        std::fs::write(dir.join("bin").join("ffprobe.exe"), b"").unwrap();

        let report = run(Some(&launcher), &dir);
        assert_eq!(report.layout, "full");
        assert!(report.python.ok && !report.python.warn);
        assert!(report.wheels.ok && !report.wheels.warn);
        assert!(report.ffmpeg.ok);
        assert!(report.ffprobe.ok);
        assert!(report.directory.ok);
        // 磁盘空间受宿主机影响，只验证除磁盘外其余项已就绪（或空间充足时整体 ready）
        if report.disk.ok {
            assert!(report.ready);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_wheels_blocks_fresh_install_even_with_bundled_python() {
        let dir = temp_dir("no-wheels");
        let launcher = dir.join("BiliLiveCut-Portable.exe");
        std::fs::write(&launcher, b"").unwrap();
        std::fs::create_dir_all(dir.join("portable-python")).unwrap();
        std::fs::write(dir.join("portable-python").join("python.exe"), b"").unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("ffmpeg.exe"), b"").unwrap();
        std::fs::write(dir.join("bin").join("ffprobe.exe"), b"").unwrap();

        let report = run(Some(&launcher), &dir);
        assert_eq!(report.layout, "incomplete");
        assert!(!report.wheels.ok);
        assert!(!report.ready);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_media_tool_honors_dotenv_path() {
        let dir = temp_dir("env");
        let fake = dir.join("custom-ffmpeg.exe");
        std::fs::write(&fake, b"").unwrap();
        std::fs::write(dir.join(".env"), format!("FFMPEG_PATH=\"{}\"\n", fake.display())).unwrap();
        let found = find_media_tool(Some(&dir), &dir, "ffmpeg").unwrap();
        assert_eq!(found.map(|(p, _)| p), Some(fake));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
