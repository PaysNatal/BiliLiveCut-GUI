// 与 src-tauri/src/state.rs 等模块的 serde 结构一一对应。

export type Phase = "idle" | "installing" | "running" | "stopping" | "failed";
export type StepStatus = "pending" | "active" | "done" | "failed" | "cancelled";
export type PipIndex = "aliyun" | "tuna" | "official";
export type CloseBehavior = "stop" | "tray";
export type Layout = "lite" | "full";

export interface StepState {
  index: number;
  status: StepStatus;
  label: string;
}

export interface ErrorInfo {
  message: string;
  log_path: string | null;
}

export interface ProgressInfo {
  phase: string;
  label: string;
  completed: number | null;
  total: number | null;
  unit: string;
  percent: number | null;
  rate_bps: number | null;
  eta_s: number | null;
  elapsed_s: number | null;
}

export interface Snapshot {
  phase: Phase;
  steps: StepState[];
  current: number | null;
  progress: ProgressInfo | null;
  console_url: string | null;
  console_ready: boolean;
  error: ErrorInfo | null;
  pid: number | null;
  started_at: number | null;
  last_exit: number | null;
  note: string | null;
  launcher: string | null;
  app_root: string | null;
  layout: Layout;
  /** 本次启动前 .venv 不存在：首次部署需要大量下载。 */
  fresh_install: boolean;
}

export interface LogLine {
  id: number;
  ts: number;
  stream: string;
  text: string;
}

export interface Settings {
  launcher_path: string | null;
  auto_start: boolean;
  with_models: string[];
  offline: boolean;
  fallback_online: boolean;
  engine_pack: string | null;
  pip_index: PipIndex;
  hf_endpoint: string | null;
  close_behavior: CloseBehavior;
}

export interface CheckItem {
  id: string;
  title: string;
  ok: boolean;
  warn: boolean;
  detail: string;
  hint: string | null;
  link: string | null;
}

export interface PreflightReport {
  launcher: string | null;
  layout: Layout;
  python: CheckItem;
  ffmpeg: CheckItem;
  ffprobe: CheckItem;
  disk: CheckItem;
  directory: CheckItem;
  free_gb: number;
  fresh_install: boolean;
  ready: boolean;
}

export interface ToolOutput {
  tool: string;
  line: string;
  stream: string;
  done: boolean;
  code: number | null;
}

export type ToolId =
  | "doctor"
  | "verify_models"
  | "verify_runtime"
  | "torch_cpu"
  | "torch_cu126"
  | "torch_cu130";
