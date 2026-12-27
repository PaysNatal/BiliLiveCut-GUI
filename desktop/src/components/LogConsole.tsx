// 日志面板：跟随滚动、按来源着色、支持异常过滤，可复制、清空与直达日志目录。

import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, ChevronUp, Copy, Filter, FolderOpen, Trash2 } from "lucide-react";

import { copyText } from "../lib/clipboard";
import { api } from "../lib/ipc";
import { useStore } from "../lib/store";
import type { LogLine } from "../types";
import { Button, cn } from "./ui";

function timeOf(ts: number) {
  const d = new Date(ts);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

function isWarningOrError(line: LogLine): boolean {
  if (line.stream === "stderr") return true;
  return /\[error\]|\[warn|traceback|exception|failed|失败|错误/i.test(line.text);
}

export function LogConsole() {
  const logs = useStore((s) => s.logs);
  const open = useStore((s) => s.logOpen);
  const toggle = useStore((s) => s.toggleLog);
  const [onlyErrors, setOnlyErrors] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  const visibleLogs = useMemo(() => (onlyErrors ? logs.filter(isWarningOrError) : logs), [logs, onlyErrors]);

  useEffect(() => {
    const el = bodyRef.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [visibleLogs, open]);

  useEffect(() => {
    return () => {
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    };
  }, []);

  const onScroll = () => {
    const el = bodyRef.current;
    if (!el) return;
    pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
  };

  const onCopy = async () => {
    const payload = visibleLogs.map((l) => `[${timeOf(l.ts)}] ${l.text}`).join("\n");
    if (await copyText(payload)) {
      setCopied(true);
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1200);
    }
  };

  return (
    <section className={cn("flex min-h-0 shrink-0 flex-col rounded-[var(--radius-card)] border border-line bg-surface transition-all", open ? "h-56" : "")}>
      <header className="flex h-10 items-center gap-2 border-b border-line px-3">
        <button type="button" onClick={toggle} className="flex cursor-pointer items-center gap-2 text-xs font-medium text-dim hover:text-fg">
          {open ? <ChevronDown className="size-4" /> : <ChevronUp className="size-4" />}
          运行日志
          <span className="text-faint">{onlyErrors ? `${visibleLogs.length} / ${logs.length}` : `${logs.length} 行`}</span>
        </button>
        <span className="flex-1" />
        <Button
          size="sm"
          variant="ghost"
          className={cn("h-7 px-2 text-xs", onlyErrors && "bg-warn/15 text-warn hover:text-warn")}
          onClick={() => setOnlyErrors((v) => !v)}
          disabled={!logs.length}
          title="只看警告和错误行"
        >
          <Filter className="size-3.5" />
          仅异常
        </Button>
        <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => void api.openPath("launcher_logs")} title="打开启动器日志目录">
          <FolderOpen className="size-3.5" />
          目录
        </Button>
        <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => void onCopy()} disabled={!visibleLogs.length}>
          {copied ? <Check className="size-3.5 text-ok" /> : <Copy className="size-3.5" />}
          {copied ? "已复制" : "复制"}
        </Button>
        <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => void api.clearLogs().then(() => useStore.setState({ logs: [] }))} disabled={!logs.length}>
          <Trash2 className="size-3.5" />
          清空
        </Button>
      </header>
      {open && (
        <div ref={bodyRef} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto py-2 font-mono text-[12px] leading-[1.65] select-text">
          {visibleLogs.length === 0 && (
            <p className="px-4 text-faint">{logs.length === 0 ? "还没有日志。" : "当前没有匹配到警告或错误日志。"}</p>
          )}
          {visibleLogs.map((line) => (
            <div key={line.id} className="flex gap-3 px-4 whitespace-pre-wrap break-all hover:bg-surface-2">
              <span className="shrink-0 text-faint">{timeOf(line.ts)}</span>
              <span className={cn("min-w-0 flex-1", line.stream === "stderr" && "text-warn", line.stream === "host" && "text-accent")}>{line.text}</span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
