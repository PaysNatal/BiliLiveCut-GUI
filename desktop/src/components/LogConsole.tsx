// 日志面板：跟随滚动、按来源着色，可复制与清空。

import { useEffect, useRef } from "react";
import { ChevronDown, ChevronUp, Copy, Trash2 } from "lucide-react";

import { api } from "../lib/ipc";
import { useStore } from "../lib/store";
import { Button, cn } from "./ui";

function timeOf(ts: number) {
  const d = new Date(ts);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

export function LogConsole() {
  const logs = useStore((s) => s.logs);
  const open = useStore((s) => s.logOpen);
  const toggle = useStore((s) => s.toggleLog);
  const bodyRef = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  useEffect(() => {
    const el = bodyRef.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [logs, open]);

  const onScroll = () => {
    const el = bodyRef.current;
    if (!el) return;
    pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
  };

  return (
    <section className={cn("flex min-h-0 shrink-0 flex-col rounded-[var(--radius-card)] border border-line bg-surface transition-all", open ? "h-56" : "")}>
      <header className="flex h-10 items-center gap-2 border-b border-line px-3">
        <button type="button" onClick={toggle} className="flex cursor-pointer items-center gap-2 text-xs font-medium text-dim hover:text-fg">
          {open ? <ChevronDown className="size-4" /> : <ChevronUp className="size-4" />}
          运行日志
          <span className="text-faint">{logs.length} 行</span>
        </button>
        <span className="flex-1" />
        <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => void navigator.clipboard.writeText(logs.map((l) => `[${timeOf(l.ts)}] ${l.text}`).join("\n"))} disabled={!logs.length}>
          <Copy className="size-3.5" />
          复制
        </Button>
        <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={() => void api.clearLogs().then(() => useStore.setState({ logs: [] }))} disabled={!logs.length}>
          <Trash2 className="size-3.5" />
          清空
        </Button>
      </header>
      {open && (
        <div ref={bodyRef} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto py-2 font-mono text-[12px] leading-[1.65] select-text">
          {logs.length === 0 && <p className="px-4 text-faint">还没有日志。</p>}
          {logs.map((line, i) => (
            <div key={i} className="flex gap-3 px-4 whitespace-pre-wrap break-all hover:bg-surface-2">
              <span className="shrink-0 text-faint">{timeOf(line.ts)}</span>
              <span className={cn("min-w-0 flex-1", line.stream === "stderr" && "text-warn", line.stream === "host" && "text-accent")}>{line.text}</span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
