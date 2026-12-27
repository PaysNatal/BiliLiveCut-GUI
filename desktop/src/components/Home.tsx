// 外壳主页面：状态主视觉 + 部署时间线 + 真下载进度 + 环境检查 + 日志。

import { useEffect, useState } from "react";
import { CircleAlert, ExternalLink, FolderOpen, Play, RefreshCw, RotateCw, ScrollText, TriangleAlert } from "lucide-react";

import { api } from "../lib/ipc";
import { phaseMeta, useStore } from "../lib/store";
import type { ProgressInfo, Snapshot } from "../types";
import { LogConsole } from "./LogConsole";
import { PreflightPanel } from "./PreflightPanel";
import { StepTimeline } from "./StepTimeline";
import { Button, cn } from "./ui";

function formatDuration(seconds: number) {
  const s = Math.max(0, Math.floor(seconds));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return m ? `${m} 分 ${r} 秒` : `${r} 秒`;
}

function Elapsed({ startedAt }: { startedAt: number | null }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!startedAt) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [startedAt]);
  if (!startedAt) return null;
  return <span className="font-mono text-xs text-dim">已用 {formatDuration((now - startedAt) / 1000)}</span>;
}

const PROGRESS_PHASE_NAMES: Record<string, string> = {
  prepare: "准备",
  download: "下载",
  verify: "校验",
  install: "安装",
  complete: "完成",
};

function DownloadProgress({ progress, startedAt }: { progress: ProgressInfo | null; startedAt: number | null }) {
  if (!progress) {
    return (
      <div className="mt-5 flex items-center gap-3">
        <div className="progress-indeterminate h-1.5 w-72 rounded-full bg-surface-3" />
        <Elapsed startedAt={startedAt} />
      </div>
    );
  }

  const phaseText = PROGRESS_PHASE_NAMES[progress.phase] ?? progress.phase;
  const pct = progress.percent !== null ? Math.min(100, Math.max(0, progress.percent)) : null;
  const amount =
    progress.completed !== null && progress.unit === "B"
      ? progress.total !== null && progress.total > 0
        ? `${(progress.completed / 1024 / 1024).toFixed(1)} / ${(progress.total / 1024 / 1024).toFixed(1)} MiB`
        : `${(progress.completed / 1024 / 1024).toFixed(1)} MiB`
      : progress.completed !== null
        ? progress.total !== null
          ? `${progress.completed}/${progress.total} ${progress.unit}`
          : `${progress.completed} ${progress.unit}`
        : null;
  const speed = progress.rate_bps && progress.rate_bps > 0 ? `${(progress.rate_bps / 1024 / 1024).toFixed(2)} MiB/s` : null;
  const eta = progress.eta_s !== null && progress.eta_s > 0 ? `剩余约 ${formatDuration(progress.eta_s)}` : null;

  return (
    <div className="mt-5 max-w-xl rounded-xl border border-line bg-surface-2/70 p-3.5">
      <div className="flex items-center justify-between gap-3 text-xs">
        <span className="min-w-0 truncate text-fg">
          <span className="mr-1.5 rounded bg-accent/15 px-1.5 py-0.5 font-medium text-accent">{phaseText}</span>
          {progress.label}
        </span>
        <span className="shrink-0 font-mono text-dim">{pct !== null ? `${pct.toFixed(1)}%` : "进度统计中"}</span>
      </div>
      <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-surface-3">
        {pct !== null ? (
          <div className="h-full rounded-full bg-accent transition-[width] duration-300" style={{ width: `${pct}%` }} />
        ) : (
          <div className="progress-indeterminate h-full w-full" />
        )}
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 font-mono text-[11px] text-dim">
        {amount && <span>{amount}</span>}
        {speed && <span>{speed}</span>}
        {eta && <span>{eta}</span>}
        <Elapsed startedAt={startedAt} />
      </div>
    </div>
  );
}

/** 把启动器的技术性报错翻译成新手能照做的提示。 */
function hintsFor(message: string): { title: string; advice: string[] } {
  const m = message.toLowerCase();
  if (/python 3\.11|python 3\.12|not found.*python|compatible python|portable-python/.test(m) || message.includes("Python 3.11/3.12")) {
    return {
      title: "随包 Python 缺失或损坏",
      advice: [
        "完整版已自带 Python 3.12（portable-python\\），无需自行安装系统 Python。",
        "请重新解压完整压缩包，并保持整个 BiliLiveCut-GUI 文件夹完整，不要单独移动 exe。",
      ],
    };
  }
  if (/ffmpeg|ffprobe|媒体工具/.test(m) || message.includes("媒体工具")) {
    return {
      title: "随包 FFmpeg 缺失",
      advice: [
        "完整版已自带 FFmpeg 与 FFprobe（bin\\），无需单独安装。",
        "请重新解压完整压缩包，确保 bin\\ 目录与程序在同一文件夹内。",
      ],
    };
  }
  if (/已有 launcher|already running/.test(m)) {
    return { title: "已有实例在运行", advice: ["另一个 BiliLiveCut 启动器正在运行。先在托盘菜单里停止它，再重试。"] };
  }
  if (/端口|port/.test(m)) {
    return { title: "端口被占用", advice: ["在“设置”里换一个 Web 端口后重试，或关掉占用该端口的程序。"] };
  }
  if (/huggingface|hf_endpoint|modelscope|timeout|connection|ssl|proxy|network/.test(m)) {
    return {
      title: "语音模型下载网络异常",
      advice: [
        "大陆网络下载可选 Hugging Face 模型（如 Qwen3-ASR）卡顿时，可在“设置 → 语音模型与网络”中开启 HF-Mirror 国内镜像。",
        "也可以准备好本地 Engine Pack 模型包，在“设置”里开启离线模式免联网部署。",
      ],
    };
  }
  if (/hash|sha|wheelhouse|lock|bootstrap/.test(m)) {
    return {
      title: "离线依赖文件校验失败",
      advice: ["完整包的 vendor\\wheels 离线依赖可能缺失或被改动，请重新解压完整压缩包后重试。"],
    };
  }
  if (/disk|磁盘|space|no space/.test(m)) {
    return { title: "磁盘空间不足", advice: ["依赖与模型需要数 GB 空间。清理磁盘或把整个程序目录移到空间更大的盘。"] };
  }
  return {
    title: "启动器未能完成部署",
    advice: ["先点“重试”。如果反复失败，查看日志中的 [Error] 行，或打开启动器日志目录查看 launcher-error.log。"],
  };
}

function Hero({ snapshot, onStart, onStop, onRepair }: { snapshot: Snapshot; onStart: () => void; onStop: () => void; onRepair: () => void }) {
  const busyAction = useStore((s) => s.busyAction);
  const preflight = useStore((s) => s.preflight);
  const refreshPreflight = useStore((s) => s.refreshPreflight);
  const pickLauncher = useStore((s) => s.pickLauncher);

  if (snapshot.phase === "failed") {
    const message = snapshot.error?.message ?? "未知错误";
    const hint = hintsFor(message);
    return (
      <div className="animate-rise">
        <div className="flex items-center gap-3">
          <span className="flex size-11 items-center justify-center rounded-2xl bg-danger/15 text-danger">
            <CircleAlert className="size-6" />
          </span>
          <div>
            <h1 className="text-2xl font-semibold tracking-tight">{hint.title}</h1>
            <p className="mt-0.5 text-sm text-dim">{snapshot.note ?? "部署没有完成，可以按下面的提示处理后重试。"}</p>
          </div>
        </div>
        <div className="mt-5 rounded-xl border border-danger/25 bg-danger/5 p-4">
          <p className="font-mono text-[12px] leading-relaxed break-all whitespace-pre-wrap text-danger/90 select-text">{message}</p>
          {snapshot.error?.log_path && (
            <button type="button" onClick={() => void api.openPath("launcher_logs")} className="mt-2 inline-flex cursor-pointer items-center gap-1 text-xs text-dim hover:text-fg">
              <FolderOpen className="size-3.5" />
              {snapshot.error.log_path}
            </button>
          )}
        </div>
        <ul className="mt-4 space-y-1.5">
          {hint.advice.map((line) => (
            <li key={line} className="flex gap-2 text-sm text-dim">
              <span className="mt-[9px] size-1.5 shrink-0 rounded-full bg-accent" />
              {line}
            </li>
          ))}
        </ul>
        <div className="mt-6 flex flex-wrap gap-2.5">
          <Button variant="primary" size="lg" onClick={onStart} loading={busyAction}>
            <RefreshCw className="size-4" />
            重试
          </Button>
          <Button size="lg" onClick={() => useStore.setState({ logOpen: true })}>
            <ScrollText className="size-4" />
            查看日志
          </Button>
          <Button size="lg" onClick={() => void refreshPreflight()}>
            重新检查环境
          </Button>
        </div>
      </div>
    );
  }

  if (snapshot.phase === "installing" || snapshot.phase === "stopping") {
    const current = snapshot.current ? snapshot.steps[snapshot.current - 1] : null;
    const stopping = snapshot.phase === "stopping";
    return (
      <div className="animate-rise">
        <p className="text-xs font-medium tracking-[0.18em] text-accent">{stopping ? "STOPPING" : "SETTING UP"}</p>
        <h1 className="mt-1 text-2xl font-semibold tracking-tight">
          {stopping ? "正在停止…" : current ? `正在${current.label}` : "正在启动"}
        </h1>
        <p className="mt-1 text-sm text-dim">
          {snapshot.note ??
            (snapshot.fresh_install
              ? "首次部署将从随包离线依赖创建运行环境，并准备默认语音模型（Fun-ASR-Nano）。放着不管就好，完成后会自动打开控制台。"
              : "正在核对已安装的组件，通常不到一分钟。")}
        </p>
        {stopping ? (
          <div className="mt-5 flex items-center gap-3">
            <div className="progress-indeterminate h-1.5 w-64 rounded-full bg-surface-3" />
          </div>
        ) : (
          <DownloadProgress progress={snapshot.progress} startedAt={snapshot.started_at} />
        )}
        <div className="mt-6">
          <Button variant="danger" size="lg" onClick={onStop} loading={stopping || busyAction}>
            {stopping ? "等待退出…" : "取消"}
          </Button>
        </div>
      </div>
    );
  }

  // idle 或 running（running 且未开抽屉时此区域被内嵌控制台覆盖）
  const meta = phaseMeta(snapshot);
  const stoppedBefore = snapshot.last_exit !== null;
  const missingLauncher = !snapshot.launcher;
  const preflightBlocked = preflight && !preflight.ready;
  return (
    <div className="animate-rise">
      <p className="text-xs font-medium tracking-[0.18em] text-accent">BILILIVECUT · 桌面版</p>
      <h1 className="mt-1 text-2xl font-semibold tracking-tight">
        {snapshot.phase === "running"
          ? "服务运行中"
          : missingLauncher
            ? "未找到启动器"
            : stoppedBefore
              ? "服务已停止"
              : snapshot.fresh_install
                ? "准备首次部署"
                : "准备好了"}
      </h1>
      <p className="mt-1 text-sm text-dim">
        {snapshot.phase === "running"
          ? "控制台正在运行。关闭窗口会同时停止录制；需要后台运行时请在“设置”里改为最小化到托盘。"
          : missingLauncher
            ? "请确认已将完整压缩包全部解压到同一文件夹（含 BiliLiveCut-Portable.exe、portable-python、vendor、bin），或手动指认启动器位置。"
            : snapshot.layout !== "full"
              ? "检测到运行包目录不完整（见下方检查项），请先重新解压完整压缩包，不要只移动单个 exe。"
              : snapshot.fresh_install
                ? "随包 Python、离线依赖与 FFmpeg 已就绪。首次启动会在本地完成环境部署并准备语音模型；如需指定离线模型包、下载镜像或端口，可先点右上角“设置”。"
                : "点击启动即可，控制台会直接在这个窗口里打开。"}
      </p>
      <div className="mt-6 flex flex-wrap items-center gap-2.5">
        {snapshot.phase === "running" ? (
          <>
            <Button variant="primary" size="lg" onClick={() => void api.openConsoleInBrowser()}>
              <ExternalLink className="size-4" />
              在浏览器中打开
            </Button>
            <Button size="lg" variant="danger" onClick={onStop}>
              停止服务
            </Button>
          </>
        ) : missingLauncher ? (
          <Button variant="primary" size="lg" onClick={() => void pickLauncher()}>
            <FolderOpen className="size-4" />
            选择启动器位置
          </Button>
        ) : (
          <>
            <Button variant="primary" size="lg" onClick={onStart} loading={busyAction}>
              <Play className="size-4" />
              {snapshot.fresh_install ? "开始部署并启动" : "启动"}
            </Button>
            <Button size="lg" onClick={onRepair} disabled={busyAction} title="重新释放运行时并校验模型后启动">
              <RotateCw className="size-4" />
              修复并启动
            </Button>
          </>
        )}
      </div>
      {preflightBlocked && !missingLauncher && snapshot.phase === "idle" && (
        <p className="mt-4 inline-flex items-center gap-2 rounded-lg bg-warn/10 px-3 py-2 text-xs text-warn">
          <TriangleAlert className="size-3.5" />
          环境检查有未通过项（见下方）。仍然可以尝试启动，启动器会给出更具体的诊断。
        </p>
      )}
      {snapshot.note && <span className={cn("mt-2 block text-xs", meta.tone === "ok" ? "text-ok" : "text-faint")}>{snapshot.note}</span>}
    </div>
  );
}

export function Home() {
  const snapshot = useStore((s) => s.snapshot);
  const preflight = useStore((s) => s.preflight);
  const start = useStore((s) => s.start);
  const stop = useStore((s) => s.stop);
  const repairAndStart = useStore((s) => s.repairAndStart);
  const refreshPreflight = useStore((s) => s.refreshPreflight);
  const logOpen = useStore((s) => s.logOpen);

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-7">
      <div className="mx-auto flex w-full max-w-[980px] flex-1 flex-col gap-6">
        <Hero snapshot={snapshot} onStart={() => void start()} onStop={() => void stop()} onRepair={() => void repairAndStart()} />
        <div className="rounded-[var(--radius-card)] border border-line bg-surface px-6 py-5">
          <StepTimeline snapshot={snapshot} />
        </div>
        <PreflightPanel report={preflight} onRefresh={() => void refreshPreflight()} />
        <div className={cn(logOpen && "min-h-[14rem]", logOpen ? "flex-1" : "")}>
          <LogConsole />
        </div>
      </div>
    </div>
  );
}
