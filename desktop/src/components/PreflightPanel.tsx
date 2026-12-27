// 环境预检结果：通过项一行带过，失败项展开说明与补救入口。

import { Check, ExternalLink, RefreshCw, TriangleAlert, X } from "lucide-react";

import { api } from "../lib/ipc";
import type { CheckItem, PreflightReport } from "../types";
import { Button, cn } from "./ui";

function Row({ item }: { item: CheckItem }) {
  const failed = !item.ok;
  return (
    <li className="animate-rise">
      <div className="flex items-start gap-3 py-2.5">
        <span
          className={cn(
            "mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full",
            item.ok ? "bg-ok/15 text-ok" : "bg-danger/15 text-danger",
          )}
        >
          {item.ok ? <Check className="size-3" /> : <X className="size-3" />}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="text-sm text-fg">{item.title}</span>
            <span className={cn("truncate text-xs", item.ok ? "text-dim" : "text-danger/90")}>{item.detail}</span>
          </div>
          {failed && item.hint && <p className="mt-1 text-xs leading-relaxed text-dim">{item.hint}</p>}
          {failed && item.link && (
            <Button size="sm" variant="secondary" className="mt-2 h-7" onClick={() => void api.openUrl(item.link!)}>
              <ExternalLink className="size-3.5" />
              打开下载页
            </Button>
          )}
        </div>
      </div>
    </li>
  );
}

export function PreflightPanel({ report, onRefresh }: { report: PreflightReport | null; onRefresh: () => void }) {
  const items = report ? [report.python, report.ffmpeg, report.ffprobe, report.disk] : [];
  const failedCount = items.filter((item) => !item.ok).length;
  return (
    <section className="rounded-[var(--radius-card)] border border-line bg-surface p-4">
      <header className="mb-1 flex items-center justify-between">
        <div className="flex items-center gap-2">
          <h2 className="text-sm font-semibold">环境检查</h2>
          {report && (
            <span className="rounded-full bg-surface-3 px-2 py-0.5 text-[11px] text-dim">
              {report.layout === "full" ? "Full 完整包" : "Lite 轻量版"}
            </span>
          )}
        </div>
        <Button size="sm" variant="ghost" className="h-7 px-2" onClick={onRefresh} disabled={!report}>
          <RefreshCw className="size-3.5" />
          重新检查
        </Button>
      </header>
      {!report ? (
        <p className="py-6 text-center text-xs text-faint">正在检查运行环境…</p>
      ) : (
        <>
          {report.launcher && (
            <p className="mb-1 truncate font-mono text-[11px] text-faint" title={report.launcher}>
              启动器：{report.launcher}
            </p>
          )}
          <ul className="divide-y divide-line/60">
            {items.map((item) => (
              <Row key={item.id} item={item} />
            ))}
          </ul>
          {!report.ready && (
            <p className="mt-3 flex items-start gap-2 rounded-lg bg-warn/10 p-2.5 text-xs leading-relaxed text-warn">
              <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
              有 {failedCount} 项未通过。可以直接尝试启动查看启动器的详细诊断，或先按上面的提示补齐。
            </p>
          )}
        </>
      )}
    </section>
  );
}
