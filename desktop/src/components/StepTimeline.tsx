// 六步部署时间线：横向节点由连接线串起，当前步呼吸闪烁，完成步点亮。

import { Check, LoaderCircle, X } from "lucide-react";

import type { Snapshot, StepState } from "../types";
import { cn } from "./ui";

const ICONS: Record<string, string> = {
  "释放程序文件": "①",
  "生成配置文件": "②",
  "准备 Python 环境": "③",
  "安装运行依赖": "④",
  "准备语音模型": "⑤",
  "启动 Web 服务": "⑥",
};

function Node({ step, active }: { step: StepState; active: boolean }) {
  const base = "flex size-7 items-center justify-center rounded-full border text-xs font-semibold transition-all duration-300";
  if (step.status === "done") {
    return (
      <span className={cn(base, "border-accent bg-accent text-[#06201e]")}>
        <Check className="size-3.5" />
      </span>
    );
  }
  if (step.status === "failed") {
    return (
      <span className={cn(base, "border-danger bg-danger/20 text-danger")}>
        <X className="size-3.5" />
      </span>
    );
  }
  if (step.status === "active") {
    return (
      <span className={cn(base, "border-accent bg-accent/15 text-accent glow-accent")}>
        <LoaderCircle className={cn("size-3.5", active ? "animate-spin" : "animate-blink")} />
      </span>
    );
  }
  if (step.status === "cancelled") {
    return <span className={cn(base, "border-line bg-surface-2 text-dim")}>—</span>;
  }
  return <span className={cn(base, "border-line bg-surface-2 text-faint")}>{ICONS[step.label] ?? step.index}</span>;
}

export function StepTimeline({ snapshot }: { snapshot: Snapshot }) {
  const { steps, phase } = snapshot;
  return (
    <ol className="grid grid-cols-6" aria-label="部署进度">
      {steps.map((step, i) => {
        const previousDone = i === 0 || steps[i - 1].status === "done";
        const connectorOn = step.status !== "pending" && previousDone;
        return (
          <li key={step.index} className="relative flex flex-col items-center gap-2.5 pt-0">
            {i > 0 && (
              <span
                className={cn("absolute top-[14px] right-1/2 h-[2px] w-full transition-colors duration-500", connectorOn ? "bg-accent" : "bg-line")}
              aria-hidden
              />
            )}
            <Node step={step} active={phase === "installing"} />
            <span
              className={cn(
                "max-w-full truncate px-1 text-xs transition-colors",
                step.status === "pending" ? "text-faint" : step.status === "failed" ? "text-danger" : "text-fg",
              )}
            >
              {step.label}
            </span>
          </li>
        );
      })}
    </ol>
  );
}
