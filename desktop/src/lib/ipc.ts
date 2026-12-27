// 对 Tauri 命令与事件的薄封装，组件不直接接触 @tauri-apps/api。

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { LogLine, PreflightReport, Settings, Snapshot, ToolId, ToolOutput } from "../types";

export const api = {
  getSnapshot: () => invoke<Snapshot>("get_snapshot"),
  getLogs: () => invoke<LogLine[]>("get_logs"),
  clearLogs: () => invoke<void>("clear_logs"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  getWebPort: () => invoke<number>("get_web_port"),
  setWebPort: (port: number) => invoke<void>("set_web_port", { port }),
  preflight: () => invoke<PreflightReport>("preflight"),
  pickLauncher: () => invoke<Settings | null>("pick_launcher"),
  pickEnginePack: () => invoke<string | null>("pick_engine_pack"),
  start: (repair = false) => invoke<void>("start", { options: { repair } }),
  repairAndStart: () => invoke<void>("repair_and_start"),
  stop: () => invoke<void>("stop"),
  runTool: (tool: ToolId) => invoke<void>("run_tool", { tool }),
  cancelTool: () => invoke<void>("cancel_tool"),
  setPanelOpen: (open: boolean) => invoke<void>("set_panel_open", { open }),
  openConsoleInBrowser: () => invoke<void>("open_console_in_browser"),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  openPath: (target: string) => invoke<void>("open_path", { target }),
  openEnvFile: () => invoke<void>("open_env_file"),
  openManagedShell: () => invoke<void>("open_managed_shell"),
  showConsole: () => invoke<void>("show_console"),
  hideConsole: () => invoke<void>("hide_console"),
  reloadConsole: () => invoke<void>("reload_console"),
  consoleVisible: () => invoke<boolean>("console_visible"),
  windowReady: () => invoke<void>("window_ready"),
  quit: () => invoke<void>("quit"),
};

export const events = {
  onLog: (fn: (line: LogLine) => void) => listen<LogLine>("blc://log", (e) => fn(e.payload)),
  onState: (fn: (snapshot: Snapshot) => void) => listen<Snapshot>("blc://state", (e) => fn(e.payload)),
  onReady: (fn: (url: string) => void) => listen<string>("blc://ready", (e) => fn(e.payload)),
  onDown: (fn: () => void) => listen<null>("blc://console-down", () => fn()),
  onExited: (fn: (payload: { code: number; clean: boolean }) => void) =>
    listen<{ code: number; clean: boolean }>("blc://exited", (e) => fn(e.payload)),
  onError: (fn: (message: string) => void) => listen<string>("blc://error", (e) => fn(e.payload)),
  onTool: (fn: (output: ToolOutput) => void) => listen<ToolOutput>("blc://tool", (e) => fn(e.payload)),
};
