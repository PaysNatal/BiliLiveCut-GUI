//! 零依赖的小工具：本地 HTTP 就绪探测、隐藏窗口的子进程、.env 读取与路径查找。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 对 ``http://127.0.0.1:PORT/auth/status`` 做一次极轻量的 GET，只看状态码。
pub fn http_ok(url: &str, path: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    let Ok(mut addrs) = authority.to_socket_addrs() else {
        return false;
    };
    let Some(addr) = addrs.next() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
    let request = format!("GET {path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut buffer = [0u8; 32];
    let Ok(n) = stream.read(&mut buffer) else {
        return false;
    };
    let head = String::from_utf8_lossy(&buffer[..n]);
    head.starts_with("HTTP/1.") && head.contains(" 200")
}

/// 从 ``<app_root>/.env`` 读取单个配置项（兼容 UTF-8 BOM、注释与成对引号）。
pub fn read_dotenv_value(app_root: &Path, key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(app_root.join(".env")).ok()?;
    parse_dotenv_value(&raw, key)
}

pub(crate) fn parse_dotenv_value(raw: &str, key: &str) -> Option<String> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut found = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").map(str::trim_start).unwrap_or(trimmed);
        let Some((k, v)) = body.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case(key) {
            continue;
        }
        let val = v.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val.split(" #").next().unwrap_or(val).trim()
        };
        found = Some(unquoted.to_string());
    }
    found.filter(|s| !s.is_empty())
}

/// 启动一个不弹控制台窗口的子进程（父进程本身没有控制台时，子孙进程也会继承这个不可见控制台）。
pub fn hidden_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// 运行一个短命令并返回 (exit_code, stdout, stderr)，超时或失败返回 None。
pub fn capture(program: &Path, args: &[&str], timeout: Duration) -> Option<(i32, String, String)> {
    let mut child = hidden_command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let out_thread = std::thread::spawn(move || read_all(stdout));
    let err_thread = std::thread::spawn(move || read_all(stderr));
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = out_thread.join().unwrap_or_default();
                let err = err_thread.join().unwrap_or_default();
                return Some((status.code().unwrap_or(-1), out, err));
            }
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn read_all<R: Read>(mut reader: R) -> String {
    let mut bytes = Vec::new();
    let _ = reader.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// 在 PATH 中查找可执行文件（含 PATHTXT 的常见后缀）。
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let candidates: Vec<String> = if name.to_ascii_lowercase().ends_with(".exe") {
        vec![name.to_string()]
    } else {
        vec![format!("{name}.exe"), name.to_string()]
    };
    std::env::split_paths(&path).find_map(|dir| {
        candidates.iter().find_map(|candidate| {
            let full = dir.join(candidate);
            full.is_file().then_some(full)
        })
    })
}

/// 结束整棵进程树；用于优雅停止超时后的兜底。
pub fn kill_tree(pid: u32) {
    if let Some(taskkill) = which("taskkill") {
        let _ = hidden_command(&taskkill)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(windows)]
pub fn disk_free_bytes(dir: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let mut free: u64 = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), &mut free) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn disk_free_bytes(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dotenv_handles_bom_quotes_and_comments() {
        let raw = "\u{feff}# comment\nFFMPEG_PATH=\"C:\\Tools\\ffmpeg.exe\"\nWORKER_SHUTDOWN_TIMEOUT_SECONDS=90 # sec\nEMPTY=\n";
        assert_eq!(parse_dotenv_value(raw, "FFMPEG_PATH").as_deref(), Some("C:\\Tools\\ffmpeg.exe"));
        assert_eq!(parse_dotenv_value(raw, "worker_shutdown_timeout_seconds").as_deref(), Some("90"));
        assert_eq!(parse_dotenv_value(raw, "EMPTY"), None);
    }
}
