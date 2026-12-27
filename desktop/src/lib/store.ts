// 单一状态容器：Rust 推送的快照、日志流、设置与面板开关都在这里。

import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";

import { api, events } from "./ipc";
import type { LogLine, PreflightReport, Settings, Snapshot, ToolId, ToolOutput } from "../types";

const MAX_LOGS = 2000;

export type Panel = "none" | "settings" | "toolbox";

interface Store {
  snapshot: Snapshot;
  logs: LogLine[];
  settings: Settings | null;
  preflight: PreflightReport | null;
  webPort: number;
  panel: Panel;
  logOpen: boolean;
  /** 内嵌控制台当前是否覆盖在内容区上。 */
  consoleEmbedded: boolean;
  toolOutput: ToolOutput[];
  toolRunning: ToolId | null;
  booted: boolean;
  busyAction: boolean;

  // actions
  bootstrap: () => Promise<void>;
  setPanel: (panel: Panel) => Promise<void>;
  toggleLog: () => void;
  start: (repair?: boolean) => Promise<void>;
  stop: () => Promise<void>;
  runTool: (tool: ToolId) => Promise<void>;
  saveSettings: (settings: Settings) => Promise<void>;
  refreshPreflight: () => Promise<void>;
  setBusy: (busy: boolean) => Promise<void>;
}

const idleSnapshot: Snapshot = {
  phase: "idle",
  steps: [],
  current: null,
  console_url: null,
  console_ready: false,
  error: null,
  pid: null,
  started_at: null,
  last_exit: null,
  note: null,
  launcher: null,
  app_root: null,
  layout: "lite",
  fresh_install: false,
};

let unsubs: UnlistenFn[] = [];
let booting = false;

/** 热更新或卸载时取消事件订阅。 */
export function teardown() {
  unsubs.forEach((unlisten) => unlisten());
  unsubs = [];
}

export const useStore = create<Store>((set, get) => ({
  snapshot: idleSnapshot,
  logs: [],
  settings: null,
  preflight: null,
  webPort: 8000,
  panel: "none",
  logOpen: false,
  consoleEmbedded: false,
  toolOutput: [],
  toolRunning: null,
  booted: false,
  busyAction: false,

  bootstrap: async () => {
    if (booting) return;
    booting = true;
    unsubs = await Promise.all([
      events.onLog((line) =>
        set((s) => ({ logs: [...s.logs.slice(-(MAX_LOGS - 1)), line], logOpen: s.logs.length ? s.logOpen : true })),
      ),
      events.onState((snapshot) => set({ snapshot })),
      events.onReady(() => set({ consoleEmbedded: true, logOpen: false })),
      events.onDown(() => set({ consoleEmbedded: false })),
      events.onExited(() => set({ consoleEmbedded: false })),
      events.onError(() => set({ consoleEmbedded: false })),
      events.onTool((output) =>
        set((s) =>
          output.done
            ? { toolRunning: null, toolOutput: [...s.toolOutput, output] }
            : { toolOutput: [...s.toolOutput.slice(-2000), output] },
        ),
      ),
    ]);
    const [snapshot, logs, settings, webPort] = await Promise.all([
      api.getSnapshot(),
      api.getLogs(),
      api.getSettings(),
      api.getWebPort(),
    ]);
    set({ snapshot, logs, settings, webPort, booted: true, logOpen: logs.length > 0 });
    await api.windowReady();
    await get().refreshPreflight();
    if (settings.auto_start && snapshot.phase === "idle") {
      await get().start();
    }
  },

  refreshPreflight: async () => {
    const preflight = await api.preflight();
    set({ preflight });
  },

  setPanel: async (panel) => {
    const current = get();
    const next = current.panel === panel ? "none" : panel;
    // 面板渲染在外壳 webview 里，会被内嵌控制台盖住；有面板时先藏起控制台。
    if (next !== "none" && current.consoleEmbedded) await api.hideConsole();
    if (next === "none" && current.consoleEmbedded) await api.showConsole();
    set({ panel: next });
  },

  toggleLog: () => set((s) => ({ logOpen: !s.logOpen })),

  start: async (repair = false) => {
    set({ busyAction: true });
    try {
      await api.start(repair);
      set({ logOpen: true, panel: "none" });
    } catch (error) {
      set((s) => ({
        snapshot: { ...s.snapshot, phase: "failed", error: { message: String(error), log_path: null } },
      }));
    } finally {
      set({ busyAction: false });
    }
  },

  stop: async () => {
    set({ busyAction: true });
    try {
      await api.stop();
    } finally {
      set({ busyAction: false });
    }
  },

  runTool: async (tool) => {
    set({ toolRunning: tool, toolOutput: [] });
    try {
      await api.runTool(tool);
    } catch (error) {
      set((s) => ({
        toolRunning: null,
        toolOutput: [...s.toolOutput, { tool, line: String(error), stream: "host", done: false, code: null }],
      }));
    }
  },

  saveSettings: async (settings) => {
    const saved = await api.saveSettings(settings);
    set({ settings: saved });
  },

  setBusy: async (busy) => set({ busyAction: busy }),
}));

/** 阶段的中文标签与颜色语义。 */
export function phaseMeta(snapshot: Snapshot): { label: string; tone: "ok" | "busy" | "warn" | "danger" | "idle" } {
  switch (snapshot.phase) {
    case "running":
      return snapshot.console_ready
        ? { label: "运行中", tone: "ok" }
        : { label: "恢复中", tone: "warn" };
    case "installing":
      return { label: snapshot.current ? `部署中 · 第 ${snapshot.current} 步` : "正在启动", tone: "busy" };
    case "stopping":
      return { label: "停止中", tone: "warn" };
    case "failed":
      return { label: "出错", tone: "danger" };
    default:
      return { label: "已就绪", tone: "idle" };
  }
}
