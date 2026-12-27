//! 外壳的共享状态：阶段、六步进度、模型下载进度、日志环与持久化设置。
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

/// 第 5 步模型准备阶段的结构化下载/校验进度。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ProgressInfo {
    pub phase: String,
    pub label: String,
    pub completed: Option<f64>,
    pub total: Option<f64>,
    pub unit: String,
    pub percent: Option<f64>,
    pub rate_bps: Option<f64>,
    pub eta_s: Option<u64>,
    pub elapsed_s: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub phase: Phase,
    pub steps: Vec<StepState>,
    pub current: Option<usize>,
    pub progress: Option<ProgressInfo>,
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
            progress: None,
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
    pub id: u64,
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
    /// 优雅停止超时后是否已调用过强杀，避免在 supervise 轮询里重复拉起 taskkill。
    pub force_killed: bool,
}

/// 工具箱中正在执行的一次性维护子进程（诊断、校验、Torch 运行时安装）。
pub struct RunningTool {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub pid: u32,
    pub tool: String,
    pub stop_at: Option<u64>,
    pub force_killed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    /// 显式指定的启动器路径；为空时在 GUI 同目录自动查找。
    pub launcher_path: Option<String>,
    /// 打开 GUI 后自动启动服务（仅非首次部署且环境检查通过时触发）。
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
    /// Hugging Face 模型下载镜像（注入为启动器环境变量 ``HF_ENDPOINT``），为空表示默认官方源。
    pub hf_endpoint: Option<String>,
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
            hf_endpoint: None,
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

    /// 返回规范化后的 Hugging Face 镜像地址（仅允许 http/https，去除末尾斜杠）。
    pub fn normalized_hf_endpoint(&self) -> Option<String> {
        let raw = self.hf_endpoint.as_deref()?.trim().trim_end_matches('/');
        if raw.starts_with("https://") || raw.starts_with("http://") {
            Some(raw.to_string())
        } else {
            None
        }
    }
}

pub struct Inner {
    pub snapshot: Snapshot,
    pub logs: VecDeque<LogLine>,
    pub next_log_id: u64,
    pub process: Option<RunningProcess>,
    pub tool_process: Option<RunningTool>,
    pub settings: Settings,
    /// 启动器所在目录，也是运行时数据（.venv/models/storage）的根目录。
    pub app_root: PathBuf,
    pub settings_path: PathBuf,
    /// 外壳抽屉（设置 / 工具箱）是否打开；打开期间不得自动把内嵌控制台盖到最上层。
    pub panel_open: bool,
    /// 关闭窗口后等待服务或维护工具收尾再退出。
    pub pending_exit: bool,
    /// 停止完成后自动以 `--repair` 重新启动。
    pub pending_restart_repair: bool,
}

impl Inner {
    pub fn has_active_work(&self) -> bool {
        self.snapshot.is_busy() || self.tool_process.is_some()
    }

    pub fn push_log(&mut self, stream: &str, text: &str) -> LogLine {
        let id = self.next_log_id;
        self.next_log_id = self.next_log_id.wrapping_add(1).max(1);
        let line = LogLine {
            id,
            ts: now_ms(),
            stream: stream.into(),
            text: text.into(),
        };
        if self.logs.len() >= LOG_RING_CAPACITY {
            self.logs.pop_front();
        }
        self.logs.push_back(line.clone());
        line
    }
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
                next_log_id: 1,
                process: None,
                tool_process: None,
                settings,
                app_root,
                settings_path,
                panel_open: false,
                pending_exit: false,
                pending_restart_repair: false,
            }),
        }
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
