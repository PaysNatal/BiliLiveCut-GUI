// 自定义标题栏：拖拽区、状态徽标、控制台地址快捷操作与窗口控制按钮。

import { useEffect, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Check, Copy, ExternalLink, Minus, Power, RefreshCw, Settings, Square, Wrench, X } from "lucide-react";

import { copyText } from "../lib/clipboard";
import { api } from "../lib/ipc";
import { phaseMeta, useStore } from "../lib/store";
import { Badge, Button, Dot, cn } from "./ui";
import logo from "../../src-tauri/icons/128x128.png";

function IconBtn({ onClick, danger, children, title }: { onClick: () => void; danger?: boolean; children: ReactNode; title: string }) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      onClick={onClick}
      className={cn(
        "flex size-9 cursor-pointer items-center justify-center rounded-lg text-dim transition-colors hover:bg-surface-3 hover:text-fg",
        danger && "hover:bg-danger hover:text-white",
      )}
    >
      {children}
    </button>
  );
}

function RestoreIcon() {
  return (
    <span className="relative flex size-3.5 items-center justify-center" aria-hidden>
      <span className="absolute top-0 right-0 size-2.5 rounded-[2px] border border-current opacity-70" />
      <span className="absolute bottom-0 left-0 size-2.5 rounded-[2px] border border-current bg-surface" />
    </span>
  );
}

export function TitleBar() {
  const snapshot = useStore((s) => s.snapshot);
  const webPort = useStore((s) => s.webPort);
  const panel = useStore((s) => s.panel);
  const setPanel = useStore((s) => s.setPanel);
  const stop = useStore((s) => s.stop);
  const busyAction = useStore((s) => s.busyAction);
  const [maximized, setMaximized] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | null>(null);

  useEffect(() => {
    const win = getCurrentWindow();
    const update = () => void win.isMaximized().then(setMaximized);
    update();
    const pending = win.onResized(update);
    return () => {
      void pending.then((unlisten) => unlisten());
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    };
  }, []);

  const meta = phaseMeta(snapshot);
  const busy = snapshot.phase !== "idle" && snapshot.phase !== "failed";
  const running = snapshot.phase === "running" || snapshot.phase === "stopping";
  const url = snapshot.console_url ?? `http://127.0.0.1:${webPort}`;

  const onCopy = async () => {
    if (await copyText(url)) {
      setCopied(true);
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1200);
    }
  };

  return (
    <header data-tauri-drag-region className="flex h-[52px] shrink-0 items-center gap-2 border-b border-line bg-surface pl-4 pr-2 select-none">
      <div className="pointer-events-none flex items-center gap-2.5 pr-2">
        <img src={logo} alt="" className="size-7 rounded-lg" draggable={false} />
        <span className="text-[15px] font-semibold tracking-tight">BiliLiveCut</span>
        <Badge tone={meta.tone}>
          <Dot tone={busy ? "busy" : meta.tone} pulse={snapshot.phase === "installing" || snapshot.phase === "stopping"} />
          {meta.label}
        </Badge>
      </div>

      <div data-tauri-drag-region className="h-full min-w-4 flex-1" />

      {running && (
        <button
          type="button"
          onClick={onCopy}
          title="复制控制台地址"
          className="hidden h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-line bg-surface-2 px-2.5 font-mono text-xs text-dim transition-colors hover:text-fg sm:flex"
        >
          {url}
          {copied ? <Check className="size-3.5 text-ok" /> : <Copy className="size-3.5" />}
        </button>
      )}
      {snapshot.phase === "running" && (
        <>
          <Button size="sm" variant="ghost" onClick={() => void api.openConsoleInBrowser()} title="在默认浏览器里打开控制台">
            <ExternalLink className="size-4" />
            浏览器打开
          </Button>
          <Button size="sm" variant="ghost" onClick={() => void api.reloadConsole()} title="重新加载内嵌控制台" aria-label="重新加载内嵌控制台">
            <RefreshCw className="size-4" />
          </Button>
        </>
      )}
      {(snapshot.phase === "installing" || snapshot.phase === "running") && (
        <Button size="sm" variant="danger" onClick={() => void stop()} loading={busyAction} title="停止服务并结束部署">
          <Power className="size-4" />
          停止
        </Button>
      )}

      <Button
        size="sm"
        variant="ghost"
        aria-expanded={panel === "settings"}
        className={cn(panel === "settings" && "bg-surface-3 text-fg")}
        onClick={() => void setPanel("settings")}
      >
        <Settings className="size-4" />
        设置
      </Button>
      <Button
        size="sm"
        variant="ghost"
        aria-expanded={panel === "toolbox"}
        className={cn(panel === "toolbox" && "bg-surface-3 text-fg")}
        onClick={() => void setPanel("toolbox")}
      >
        <Wrench className="size-4" />
        工具箱
      </Button>

      <div className="ml-1 flex items-center">
        <IconBtn title="最小化" onClick={() => void getCurrentWindow().minimize()}>
          <Minus className="size-4" />
        </IconBtn>
        <IconBtn title={maximized ? "还原" : "最大化"} onClick={() => void getCurrentWindow().toggleMaximize()}>
          {maximized ? <RestoreIcon /> : <Square className="size-3.5" />}
        </IconBtn>
        <IconBtn title="关闭（服务运行中会先停止服务）" danger onClick={() => void getCurrentWindow().close()}>
          <X className="size-4" />
        </IconBtn>
      </div>
    </header>
  );
}
