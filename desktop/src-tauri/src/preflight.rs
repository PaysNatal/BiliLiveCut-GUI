//! 启动前的环境预检：用几秒钟回答“这台电脑能不能直接跑”。
//!
//! 检查项与启动器自身的判定保持一致（启动器、Python 3.11/3.12、FFmpeg/FFprobe、磁盘空间、目录可写性），
//! 并以面向新手的方式呈现结果与补救建议，而不是让用户对着黑窗口里的异常退出码发呆。
//! 额外识别 uv 托管的解释器：``py -3.12`` 不一定能启动它，但它确实是完整可用的 CPython。

use crate::settings::detect_layout;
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
    /// 给用户看的一行说明，例如 ``Python 3.12.14 · C:\Python312\python.exe``。
    pub detail: String,
    /// 不通过或告警时的补救建议。
    pub hint: Option<String>,
    /// 建议对应的链接（下载页）。
    pub link: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreflightReport {
    pub launcher: Option<String>,
    pub layout: String,
    pub python: CheckItem,
    pub ffmpeg: CheckItem,
    pub ffprobe: CheckItem,
    pub disk: CheckItem,
    pub directory: CheckItem,
    pub free_gb: f64,
    /// 程序目录中尚不存在 `.venv`：首次启动会进行完整依赖与模型下载。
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
        // 同目录里可能同时有 3.11 与 3.12，优先 3.12。
        candidates.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        if let Some(found) = candidates.into_iter().map(|path| path.join("python.exe")).find(|path| path.is_file()) {
            return Some(found);
        }
    }
    None
}

/// 返回启动器能够使用的 Python 3.11/3.12。
///
/// 顺序与上游 ``_find_system_python`` 一致：随包 Python → ``py -3.12`` / ``py -3.11`` → ``python`` / ``python3``；
/// 之后再到 uv 的托管目录里找。``launcher_dir`` 为 ``None`` 时跳过随包 Python。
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
    let layout = launcher_dir.as_deref().map(detect_layout).unwrap_or("lite");
    let python = check_python(launcher_dir.as_deref(), layout);
    let (ffmpeg, ffprobe) = check_media_tools(launcher_dir.as_deref(), app_root, layout);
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
            "依赖与模型会占用数 GB。请把整个 BiliLiveCut 文件夹移到空间充足的磁盘，或清理空间后再试。".to_string()
        }),
        link: None,
    };
    let launcher_ok = launcher.is_some_and(Path::is_file);
    let fresh_install = !app_root.join(".venv").exists();
    let ready = launcher_ok && python.ok && ffmpeg.ok && ffprobe.ok && disk.ok && directory.ok;
    PreflightReport {
        launcher: launcher.map(|p| p.to_string_lossy().into_owned()),
        layout: layout.into(),
        python,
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
                "请将整个 BiliLiveCut 文件夹移到普通可写目录（例如 D:\\BiliLiveCut），不要放在 Program Files 或只读目录中。"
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

fn check_python(dir: Option<&Path>, layout: &str) -> CheckItem {
    let mut item = CheckItem {
        id: "python".into(),
        title: "Python 3.11 / 3.12".into(),
        ok: false,
        warn: false,
        detail: String::new(),
        hint: None,
        link: None,
    };
    if let Some(exe) = find_python(dir) {
        let (major, minor, _) = probe_version(&exe, &[]).unwrap_or((3, 12, String::new()));
        let source = if dir.is_some_and(|d| d.join("portable-python").join("python.exe") == exe) {
            "随包 Python"
        } else if exe.to_string_lossy().to_ascii_lowercase().contains("\\uv\\python\\") {
            "uv 托管"
        } else {
            "系统"
        };
        item.ok = true;
        item.detail = format!("{source} · Python {major}.{minor} · {}", exe.display());
        return item;
    }
    // 找不到受支持版本时，仍把找到的最高版本告诉用户，避免“我明明装了 Python”的困惑。
    let mut seen = String::new();
    for program in ["python", "py"] {
        if let Some(exe) = which(program) {
            if let Some((major, minor, _)) = probe_version(&exe, &[]) {
                seen = format!("找到 Python {major}.{minor}，但版本不受支持");
                break;
            }
        }
    }
    item.detail = if seen.is_empty() { "未找到可用的 Python 3.11 / 3.12".into() } else { seen };
    item.hint = Some(if layout == "full" {
        "Full 完整包缺少随包 portable-python\\python.exe，请重新解压完整发行包。".into()
    } else {
        "Lite 版需要电脑已安装 Python 3.11 或 3.12（安装时勾选 “Add python.exe to PATH”）。\
         如果不想装 Python，请改用 Full 完整包（自带 Python 与 FFmpeg）。"
            .into()
    });
    item.link = (layout != "full").then(|| "https://www.python.org/downloads/windows/".into());
    item
}

/// 优先遵循上游 ``_media_tools`` 顺序：.env 显式配置 → 环境变量 → 程序目录 bin/ → PATH。
fn find_media_tool(dir: Option<&Path>, app_root: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    let env_key = format!("{}_PATH", name.to_ascii_uppercase());
    if let Some(configured) = read_dotenv_value(app_root, &env_key).or_else(|| {
        std::env::var_os(&env_key)
            .map(|v| v.to_string_lossy().trim().to_string())
            .filter(|s| !s.is_empty())
    }) {
        let candidate = PathBuf::from(&configured);
        let resolved = if candidate.is_absolute() { candidate } else { app_root.join(candidate) };
        if resolved.is_file() {
            return Ok(Some(resolved));
        }
        return Err(format!("{env_key} 指向的文件不存在：{configured}"));
    }
    if let Some(dir) = dir {
        let bundled = dir.join("bin").join(format!("{name}.exe"));
        if bundled.is_file() {
            return Ok(Some(bundled));
        }
    }
    Ok(which(&format!("{name}.exe")).or_else(|| which(name)))
}

fn check_media_tools(dir: Option<&Path>, app_root: &Path, layout: &str) -> (CheckItem, CheckItem) {
    let make = |name: &str, title: &str| match find_media_tool(dir, app_root, name) {
        Ok(Some(found)) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: true,
            warn: false,
            detail: found.display().to_string(),
            hint: None,
            link: None,
        },
        Err(configured_err) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: false,
            warn: false,
            detail: configured_err,
            hint: Some("请修正 .env 或环境变量中的路径配置，或清空后让程序自动查找 bin\\ 目录和 PATH。".into()),
            link: None,
        },
        Ok(None) => CheckItem {
            id: name.into(),
            title: title.into(),
            ok: false,
            warn: false,
            detail: "未找到".into(),
            hint: Some(if layout == "full" {
                "Full 完整包缺少 bin\\ffmpeg.exe 或 bin\\ffprobe.exe，请重新解压发行包或手动补放进 bin\\ 文件夹。".into()
            } else {
                "Lite 版需要 FFmpeg。下载 Windows 构建后，把 ffmpeg.exe 和 ffprobe.exe 放进本程序目录的 bin\\ 文件夹，\
                 或加入系统 PATH；也可以直接改用 Full 完整包。"
                    .into()
            }),
            link: Some("https://www.gyan.dev/ffmpeg/builds/".into()),
        },
    };
    (make("ffmpeg", "FFmpeg"), make("ffprobe", "FFprobe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_directory_detects_onedrive_and_program_files() {
        assert!(risky_directory_reason(Path::new(r"C:\Users\alice\OneDrive\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"C:\Program Files\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"C:\Program Files (x86)\BiliLiveCut")).is_some());
        assert!(risky_directory_reason(Path::new(r"D:\BiliLiveCut")).is_none());
    }

    #[test]
    fn report_is_not_ready_when_launcher_is_missing() {
        let dir = std::env::temp_dir().join(format!("blc-preflight-test-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let report = run(None, &dir);
        assert!(!report.ready);
        assert!(report.fresh_install);
        assert!(report.directory.ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_media_tool_honors_dotenv_path() {
        let dir = std::env::temp_dir().join(format!("blc-preflight-env-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("custom-ffmpeg.exe");
        std::fs::write(&fake, b"").unwrap();
        std::fs::write(dir.join(".env"), format!("FFMPEG_PATH=\"{}\"\n", fake.display())).unwrap();
        let found = find_media_tool(Some(&dir), &dir, "ffmpeg").unwrap();
        assert_eq!(found.as_deref(), Some(fake.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
