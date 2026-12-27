//! 外壳的共享状态：阶段、六步进度、日志环与持久化设置。
//!
//! 所有字段都由 `AppState::inner` 的一把互斥锁保护；锁内只做短操作，
//! 等待子进程、HTTP 探测、读管道都在各自线程里完成。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Child, ChildStdin};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const STEP_LABELS: [&str; 6] = [
    "释放程序文件",
    "生成配置文件",
    "准备 Python 环境",
    "安装运行依赖",
    "准备语音模型",
    "启动 Web 服务",
];
const LOG_RING_CAPACITY: usize = 2000;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Idle,
    Installing,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Pending,
    Active,
    Done,
    Failed,
    /// 用户在部署途中取消。
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub struct StepState {
    pub index: usize,
    pub status: StepStatus,
    pub label: &'static str,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ErrorInfo {
    pub message: String,
    pub log_path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub phase: Phase,
    pub steps: Vec<StepState>,
    pub current: Option<usize>,
    pub console_url: Option<String>,
    pub console_ready: bool,
    pub error: Option<ErrorInfo>,
    pub pid: Option<u32>,
    pub started_at: Option<u64>,
    pub last_exit: Option<i32>,
    pub note: Option<String>,
    pub launcher: Option<String>,
    pub app_root: Option<String>,
    pub layout: String,
    /// 本次启动前 .venv 不存在：首次部署需要大量下载。
    pub fresh_install: bool,
}

impl Snapshot {
    pub fn fresh() -> Self {
        Self {
            phase: Phase::Idle,
            steps: fresh_steps(),
            current: None,
            console_url: None,
            console_ready: false,
            error: None,
            pid: None,
            started_at: None,
            last_exit: None,
            note: None,
            launcher: None,
            app_root: None,
            layout: "lite".into(),
            fresh_install: false,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Installing | Phase::Running | Phase::Stopping)
    }
}

fn fresh_steps() -> Vec<StepState> {
    STEP_LABELS
        .iter()
        .enumerate()
        .map(|(index, label)| StepState {
            index: index + 1,
            status: StepStatus::Pending,
            label,
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct LogLine {
    pub ts: u64,
    pub stream: String,
    pub text: String,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 正在运行的启动器进程；`stdin` 是宿主发送停止命令的通道。
pub struct RunningProcess {
    pub child: Child,
    pub stdin: ChildStdin,
    pub pid: u32,
    pub ever_ready: bool,
    /// 发出停止命令的时刻（毫秒），用于宽限期兜底。
    pub stop_at: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    /// 显式指定的启动器路径；为空时在 GUI 同目录自动查找。
    pub launcher_path: Option<String>,
    /// 打开 GUI 后自动启动服务。
    pub auto_start: bool,
    /// 额外安装的模型：``qwen3_asr`` / ``sensevoice``。
    pub with_models: Vec<String>,
    /// 离线模式：禁止联网下载模型与依赖。
    pub offline: bool,
    /// 指定模型包校验失败时允许联网补齐。
    pub fallback_online: bool,
    /// 显式指定的 Engine Pack ZIP。
    pub engine_pack: Option<String>,
    /// 托管 venv 的 pip 镜像：``aliyun`` / ``tuna`` / ``official``。
    pub pip_index: String,
    /// 关闭窗口时的行为：``stop`` 停止服务 / ``tray`` 最小化到托盘。
    pub close_behavior: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launcher_path: None,
            auto_start: true,
            with_models: Vec::new(),
            offline: false,
            fallback_online: false,
            engine_pack: None,
            pip_index: "aliyun".into(),
            close_behavior: "stop".into(),
        }
    }
}

impl Settings {
    pub fn pip_index_url(&self) -> Option<&'static str> {
        match self.pip_index.as_str() {
            "aliyun" => Some("https://mirrors.aliyun.com/pypi/simple/"),
            "tuna" => Some("https://pypi.tuna.tsinghua.edu.cn/simple"),
            _ => None,
        }
    }
}

pub struct Inner {
    pub snapshot: Snapshot,
    pub logs: VecDeque<LogLine>,
    pub process: Option<RunningProcess>,
    pub settings: Settings,
    /// 启动器所在目录，也是运行时数据（.venv/models/storage）的根目录。
    pub app_root: PathBuf,
    pub settings_path: PathBuf,
    /// 关闭窗口后等待服务收尾再退出。
    pub pending_exit: bool,
    /// 诊断/校验类工具是否有正在运行的子进程。
    pub tool_busy: bool,
}

pub struct AppState {
    pub inner: Mutex<Inner>,
}

impl AppState {
    pub fn new(
        app_root: PathBuf,
        settings: Settings,
        launcher: Option<PathBuf>,
        layout: &str,
        settings_path: PathBuf,
    ) -> Self {
        let mut snapshot = Snapshot::fresh();
        snapshot.app_root = Some(app_root.to_string_lossy().into_owned());
        snapshot.launcher = launcher.map(|p| p.to_string_lossy().into_owned());
        snapshot.layout = layout.into();
        Self {
            inner: Mutex::new(Inner {
                snapshot,
                logs: VecDeque::with_capacity(LOG_RING_CAPACITY),
                process: None,
                settings,
                app_root,
                settings_path,
                pending_exit: false,
                tool_busy: false,
            }),
        }
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn push_log(logs: &mut VecDeque<LogLine>, stream: &str, text: &str) -> LogLine {
    let line = LogLine {
        ts: now_ms(),
        stream: stream.into(),
        text: text.into(),
    };
    if logs.len() >= LOG_RING_CAPACITY {
        logs.pop_front();
    }
    logs.push_back(line.clone());
    line
}
