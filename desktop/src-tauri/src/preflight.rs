//! 启动前的环境预检：用几秒钟回答“这台电脑能不能直接跑”。
//!
//! 检查项与启动器自身的判定保持一致（Python 3.11/3.12、FFmpeg/FFprobe、磁盘空间），
//! 但以面向新手的方式呈现结果与补救建议，而不是让用户对着黑窗口里的异常退出码发呆。
//! 额外识别 uv 托管的解释器：``py -3.12`` 不一定能启动它，但它确实是完整可用的 CPython。

use crate::settings::detect_layout;
use crate::util::{capture, disk_free_bytes, which};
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
    /// 给用户看的一行说明，例如 ``Python 3.12.14 · C:\Python312\python.exe``。
    pub detail: String,
    /// 不通过时的补救建议。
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
    pub free_gb: f64,
    /// 所有关键项都通过，可以直接启动。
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

fn uv_managed_python() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?).join("uv").join("python");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(&base)
        .ok()?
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
    candidates
        .into_iter()
        .map(|path| path.join("python.exe"))
        .find(|path| path.is_file())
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
    let python = check_python(launcher_dir.as_deref());
    let (ffmpeg, ffprobe) = check_media_tools(launcher_dir.as_deref());
    let free_bytes = disk_free_bytes(app_root).unwrap_or(0);
    let free_gb = free_bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    let disk = CheckItem {
        id: "disk".into(),
        title: "磁盘空间".into(),
        ok: free_bytes == 0 || free_gb >= MIN_FREE_GB,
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
    let ready = python.ok && ffmpeg.ok && ffprobe.ok && disk.ok;
    PreflightReport {
        launcher: launcher.map(|p| p.to_string_lossy().into_owned()),
        layout: layout.into(),
        python,
        ffmpeg,
        ffprobe,
        disk,
        free_gb,
        ready,
    }
}

fn check_python(dir: Option<&Path>) -> CheckItem {
    let mut item = CheckItem {
        id: "python".into(),
        title: "Python 3.11 / 3.12".into(),
        ok: false,
        detail: String::new(),
        hint: None,
        link: None,
    };
    if let Some(exe) = find_python(dir) {
        let (major, minor, _) = probe_version(&exe, &[]).unwrap_or((3, 12, String::new()));
        let source = if dir.is_some_and(|d| d.join("portable-python").join("python.exe") == exe) {
            "随包 Python"
        } else if exe.to_string_lossy().contains("\\uv\\python\\") {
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
    item.hint = Some(
        "Lite 版需要电脑已安装 Python 3.11 或 3.12（安装时勾选 “Add python.exe to PATH”）。\
         如果不想装 Python，请改用 Full 完整包（自带 Python 与 FFmpeg）。"
            .into(),
    );
    item.link = Some("https://www.python.org/downloads/windows/".into());
    item
}

fn find_media_tool(dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    if let Some(dir) = dir {
        let bundled = dir.join("bin").join(format!("{name}.exe"));
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    which(&format!("{name}.exe")).or_else(|| which(name))
}

fn check_media_tools(dir: Option<&Path>) -> (CheckItem, CheckItem) {
    let make = |name: &str, title: &str| {
        let found = find_media_tool(dir, name);
        CheckItem {
            id: name.into(),
            title: title.into(),
            ok: found.is_some(),
            detail: found
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "未找到".into()),
            hint: found.is_none().then(|| {
                "Lite 版需要 FFmpeg。下载 Windows 构建后，把 ffmpeg.exe 和 ffprobe.exe 放进本程序目录的 bin\\ 文件夹，\
                 或加入系统 PATH；也可以直接改用 Full 完整包。"
                    .into()
            }),
            link: found.is_none().then(|| "https://www.gyan.dev/ffmpeg/builds/".into()),
        }
    };
    (make("ffmpeg", "FFmpeg"), make("ffprobe", "FFprobe"))
}
