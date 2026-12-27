// 工具箱：把 --doctor / --verify-* / --torch-runtime 这些命令行工具变成按钮，支持实时输出与中途取消。

import { useEffect, useRef, type ReactNode } from "react";
import { Bug, Cpu, Download, FileCode, FolderOpen, Package, RotateCw, ScrollText, ShieldCheck, Square, Terminal } from "lucide-react";

import { api } from "../lib/ipc";
import { useStore } from "../lib/store";
import type { ToolId } from "../types";
import { Button, cn } from "./ui";
import { Sheet } from "./SettingsSheet";

const TOOLS: { id: ToolId; label: string; hint: string; icon: ReactNode }[] = [
  { id: "doctor", label: "系统诊断", hint: "检查运行时、Python、模型、FFmpeg，相当于 --doctor", icon: <Bug className="size-4" /> },
  { id: "verify_models", label: "校验模型完整性", hint: "逐文件重新计算 SHA-256，相当于 --verify-models", icon: <ShieldCheck className="size-4" /> },
  { id: "verify_runtime", label: "校验运行时文件", hint: "检查已安装的业务源码是否完整，相当于 --verify-runtime", icon: <Package className="size-4" /> },
  { id: "torch_cpu", label: "GPU 运行时：CPU", hint: "恢复使用 CPU 版 PyTorch（默认）", icon: <Cpu className="size-4" /> },
  { id: "torch_cu126", label: "GPU 运行时：CUDA 12.6", hint: "NVIDIA 显卡加速转写；下载体积较大", icon: <Download className="size-4" /> },
  { id: "torch_cu130", label: "GPU 运行时：CUDA 13.0", hint: "较新的 NVIDIA 驱动可用；下载体积较大", icon: <Download className="size-4" /> },
];

const FOLDERS = [
  { id: "app_root", label: "程序目录" },
  { id: "data", label: "数据（storage）" },
  { id: "clips", label: "成品切片" },
  { id: "raw", label: "原始录制" },
  { id: "plugins", label: "插件目录" },
  { id: "logs", label: "服务日志" },
  { id: "launcher_logs", label: "启动器日志" },
  { id: "models", label: "语音模型" },
  { id: "config", label: "配置文件" },
];

export function ToolboxSheet({ onClose, onRepair }: { onClose: () => void; onRepair: () => void }) {
  const toolRunning = useStore((s) => s.toolRunning);
  const toolCancelling = useStore((s) => s.toolCancelling);
  const toolOutput = useStore((s) => s.toolOutput);
  const runTool = useStore((s) => s.runTool);
  const cancelTool = useStore((s) => s.cancelTool);
  const phase = useStore((s) => s.snapshot.phase);
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = bodyRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [toolOutput]);

  const busy = phase === "installing" || phase === "running" || phase === "stopping";
  const repairDisabled = toolRunning !== null || phase === "stopping";

  return (
    <Sheet title="工具箱" onClose={onClose} wide>
      <h3 className="mb-2 text-[11px] font-semibold tracking-[0.14em] text-faint">维护</h3>
      <div className="grid grid-cols-2 gap-2">
        {TOOLS.map((tool) => (
          <button
            key={tool.id}
            type="button"
            disabled={toolRunning !== null || busy}
            onClick={() => void runTool(tool.id)}
            title={tool.hint}
            className={cn(
              "flex cursor-pointer flex-col items-start gap-1 rounded-xl border border-line bg-surface-2 p-3 text-left transition-colors hover:border-line-strong hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-45",
              toolRunning === tool.id && "border-accent",
            )}
          >
            <span className="flex items-center gap-2 text-sm text-fg">
              {tool.icon}
              {tool.label}
            </span>
            <span className="text-xs leading-snug text-dim">{tool.hint}</span>
          </button>
        ))}
        <button
          type="button"
          disabled={repairDisabled}
          onClick={onRepair}
          className="flex cursor-pointer flex-col items-start gap-1 rounded-xl border border-line bg-surface-2 p-3 text-left transition-colors hover:border-line-strong hover:bg-surface-3 disabled:cursor-not-allowed disabled:opacity-45"
        >
          <span className="flex items-center gap-2 text-sm text-fg">
            <RotateCw className="size-4" />
            修复并重启
          </span>
          <span className="text-xs leading-snug text-dim">重新释放运行时并校验模型后启动（--repair）；运行中会先优雅停止当前服务。</span>
        </button>
      </div>
      {busy && <p className="mt-2 text-xs text-warn">服务运行中不能执行诊断或 Torch 切换，请先停止服务；“修复并重启”会自动先停止。</p>}

      <h3 className="mt-6 mb-2 text-[11px] font-semibold tracking-[0.14em] text-faint">打开目录与高级入口</h3>
      <div className="flex flex-wrap gap-2">
        {FOLDERS.map((folder) => (
          <Button key={folder.id} size="sm" onClick={() => void api.openPath(folder.id)}>
            <FolderOpen className="size-3.5" />
            {folder.label}
          </Button>
        ))}
        <Button
          size="sm"
          variant="secondary"
          title="用系统编辑器打开 .env（可配置 STORAGE_ROOT、BILIUP_UPLOAD_CMD、代理等启动项）"
          onClick={() =>
            void api.openEnvFile().catch((error) =>
              useStore.setState((s) => ({
                toolOutput: [...s.toolOutput, { tool: "env", line: String(error), stream: "stderr", done: false, code: null }],
              })),
            )
          }
        >
          <FileCode className="size-3.5" />
          编辑 .env
        </Button>
        <Button
          size="sm"
          variant="secondary"
          title="打开已注入 .venv 与当前 Runtime 环境的终端，用于执行全部 blc CLI 命令或安装插件依赖"
          onClick={() =>
            void api.openManagedShell().catch((error) =>
              useStore.setState((s) => ({
                toolOutput: [...s.toolOutput, { tool: "shell", line: String(error), stream: "stderr", done: false, code: null }],
              })),
            )
          }
        >
          <Terminal className="size-3.5" />
          受管终端
        </Button>
      </div>

      <div className="mt-6 mb-2 flex items-center justify-between gap-2">
        <h3 className="flex items-center gap-2 text-[11px] font-semibold tracking-[0.14em] text-faint">
          <ScrollText className="size-3.5" />
          输出
        </h3>
        {toolRunning !== null && (
          <Button size="sm" variant="danger" className="h-7 px-2.5 text-xs" loading={toolCancelling} onClick={() => void cancelTool()}>
            <Square className="size-3" />
            {toolCancelling ? "正在取消…" : "取消当前操作"}
          </Button>
        )}
      </div>
      <div ref={bodyRef} className="h-64 overflow-y-auto rounded-xl border border-line bg-[#0c0c10] p-3 font-mono text-[12px] leading-relaxed select-text">
        {toolOutput.length === 0 && <span className="text-faint">选择上方任意工具后，输出会显示在这里。</span>}
        {toolOutput.map((line, i) =>
          line.done ? (
            <div key={`done-${i}`} className={cn("mt-1 font-sans font-medium", line.code === 0 ? "text-ok" : "text-danger")}>
              ── 完成，退出码 {line.code}
            </div>
          ) : (
            <div
              key={`${i}-${line.stream}`}
              className={cn("whitespace-pre-wrap break-all", line.stream === "stderr" && "text-warn", line.stream === "host" && "text-accent")}
            >
              {line.line}
            </div>
          ),
        )}
      </div>
    </Sheet>
  );
}
