// 环境预检结果：通过项一行带过，告警或失败项展开说明与补救入口。

import { Check, ExternalLink, FolderOpen, RefreshCw, TriangleAlert, X } from "lucide-react";

import { api } from "../lib/ipc";
import { useStore } from "../lib/store";
import type { CheckItem, PreflightReport } from "../types";
import { Button, cn } from "./ui";

function Row({ item }: { item: CheckItem }) {
  const failed = !item.ok;
  const warned = item.ok && item.warn;
  return (
    <li className="animate-rise">
      <div className="flex items-start gap-3 py-2.5">
        <span
          className={cn(
            "mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full",
            failed ? "bg-danger/15 text-danger" : warned ? "bg-warn/15 text-warn" : "bg-ok/15 text-ok",
          )}
        >
          {failed ? <X className="size-3" /> : warned ? <TriangleAlert className="size-3" /> : <Check className="size-3" />}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="text-sm text-fg">{item.title}</span>
            <span className={cn("truncate text-xs", failed ? "text-danger/90" : warned ? "text-warn" : "text-dim")}>{item.detail}</span>
          </div>
          {(failed || warned) && item.hint && <p className="mt-1 text-xs leading-relaxed text-dim">{item.hint}</p>}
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
  const pickLauncher = useStore((s) => s.pickLauncher);
  const items = report ? [report.python, report.wheels, report.ffmpeg, report.ffprobe, report.disk, report.directory] : [];
  const failedCount = items.filter((item) => !item.ok).length + (report && !report.launcher ? 1 : 0);

  return (
    <section className="rounded-[var(--radius-card)] border border-line bg-surface p-4">
      <header className="mb-1 flex items-center justify-between">
        <div className="flex items-center gap-2">
          <h2 className="text-sm font-semibold">环境检查</h2>
          {report && (
            <span
              className={cn(
                "rounded-full px-2 py-0.5 text-[11px]",
                report.layout === "full" ? "bg-ok/15 text-ok" : "bg-warn/15 text-warn",
              )}
            >
              {report.layout === "full" ? "完整包组件齐全" : "运行包不完整"}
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
          {report.launcher ? (
            <p className="mb-1 truncate font-mono text-[11px] text-faint" title={report.launcher}>
              启动器：{report.launcher}
            </p>
          ) : (
            <div className="mb-2 flex items-center justify-between gap-3 rounded-lg border border-danger/25 bg-danger/5 px-3 py-2 text-xs text-danger">
              <span>未在同目录找到 BiliLiveCut-Portable.exe 启动器，请确认完整压缩包已全部解压。</span>
              <Button size="sm" variant="secondary" className="h-7 shrink-0" onClick={() => void pickLauncher()}>
                <FolderOpen className="size-3.5" />
                手动指定
              </Button>
            </div>
          )}
          <ul className="divide-y divide-line/60">
            {items.map((item) => (
              <Row key={item.id} item={item} />
            ))}
          </ul>
          {!report.ready && (
            <p className="mt-3 flex items-start gap-2 rounded-lg bg-warn/10 p-2.5 text-xs leading-relaxed text-warn">
              <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
              有 {failedCount} 项未通过。请先按上面的提示补齐，或点“重试/启动”查看启动器的详细诊断。
            </p>
          )}
        </>
      )}
    </section>
  );
}
