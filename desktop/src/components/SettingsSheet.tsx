// 设置面板：把启动器的命令行开关与常用网络镜像变成可点的选项。

import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { FolderOpen, Save, X } from "lucide-react";

import { api } from "../lib/ipc";
import { useStore } from "../lib/store";
import type { CloseBehavior, PipIndex, Settings } from "../types";
import { Button, Field, SectionTitle, Select, Toggle, cn } from "./ui";

const HF_MIRROR_URL = "https://hf-mirror.com";
type HfPreset = "default" | "hf_mirror" | "custom";

function hfPresetOf(endpoint: string | null): HfPreset {
  const clean = endpoint?.trim().replace(/\/+$/, "") ?? "";
  if (!clean) return "default";
  if (clean === HF_MIRROR_URL) return "hf_mirror";
  return "custom";
}

export function Sheet({ title, onClose, children, wide }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  const titleId = useId();
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    closeRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  return (
    <>
      <div className="absolute inset-0 z-20 bg-black/40" onClick={onClose} aria-hidden />
      <aside
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className={cn(
          "absolute top-0 right-0 bottom-0 z-30 flex animate-slide-in flex-col border-l border-line bg-surface shadow-2xl",
          wide ? "w-[520px] max-w-full" : "w-[440px] max-w-full",
        )}
      >
        <header className="flex h-14 shrink-0 items-center justify-between border-b border-line px-5">
          <h2 id={titleId} className="text-[15px] font-semibold">
            {title}
          </h2>
          <button
            ref={closeRef}
            type="button"
            aria-label="关闭面板"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-dim hover:bg-surface-3 hover:text-fg"
          >
            <X className="size-4" />
          </button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
      </aside>
    </>
  );
}

const MODELS = [
  { id: "qwen3_asr", label: "Qwen3-ASR-0.6B", hint: "备选主引擎，中文效果好，约 1–2 GB" },
  { id: "sensevoice", label: "SenseVoice-Small", hint: "辅助特征：情感、笑声等" },
];

export function SettingsSheet({ onClose }: { onClose: () => void }) {
  const settings = useStore((s) => s.settings);
  const webPort = useStore((s) => s.webPort);
  const phase = useStore((s) => s.snapshot.phase);
  const saveSettings = useStore((s) => s.saveSettings);
  const pickLauncher = useStore((s) => s.pickLauncher);
  const refreshWebPort = useStore((s) => s.refreshWebPort);
  const [draft, setDraft] = useState<Settings | null>(settings);
  const [port, setPort] = useState(String(webPort));
  const [hfPreset, setHfPreset] = useState<HfPreset>(() => hfPresetOf(settings?.hf_endpoint ?? null));
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const saveTimer = useRef<number | null>(null);

  // 打开面板时从磁盘刷新最新端口（兼容在内嵌 Web 控制台里改过端口的场景）。
  useEffect(() => {
    void refreshWebPort();
    return () => {
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
    };
  }, [refreshWebPort]);

  useEffect(() => {
    setDraft(settings);
    setHfPreset(hfPresetOf(settings?.hf_endpoint ?? null));
  }, [settings]);

  useEffect(() => {
    setPort(String(webPort));
  }, [webPort]);

  if (!draft) return null;

  const patch = (p: Partial<Settings>) => setDraft((prev) => (prev ? { ...prev, ...p } : prev));
  const toggleModel = (id: string) =>
    patch({ with_models: draft.with_models.includes(id) ? draft.with_models.filter((m) => m !== id) : [...draft.with_models, id] });

  const onHfPresetChange = (next: HfPreset) => {
    setHfPreset(next);
    if (next === "default") patch({ hf_endpoint: null });
    else if (next === "hf_mirror") patch({ hf_endpoint: HF_MIRROR_URL });
    else if (!draft.hf_endpoint || draft.hf_endpoint === HF_MIRROR_URL) patch({ hf_endpoint: "" });
  };

  const onPickEnginePack = async () => {
    const picked = await api.pickEnginePack();
    // 弹窗取消返回 null 时保留原有模型包路径，不误清空。
    if (picked !== null) patch({ engine_pack: picked });
  };

  const onPickLauncher = async () => {
    const updated = await pickLauncher();
    if (updated) {
      patch({ launcher_path: updated.launcher_path });
    }
  };

  const onSave = async () => {
    const portNumber = Number(port);
    if (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535) {
      setError("端口必须是 1 到 65535 之间的整数");
      return;
    }
    const cleanHf = draft.hf_endpoint?.trim() ?? "";
    if (hfPreset === "custom" && cleanHf && !(cleanHf.startsWith("https://") || cleanHf.startsWith("http://"))) {
      setError("自定义模型镜像地址必须以 http:// 或 https:// 开头");
      return;
    }
    const toSave: Settings = {
      ...draft,
      hf_endpoint: hfPreset === "default" ? null : cleanHf || null,
    };
    try {
      await saveSettings(toSave);
      if (portNumber !== webPort) await api.setWebPort(portNumber);
      useStore.setState({ webPort: portNumber });
      setError(null);
      setSaved(true);
      if (saveTimer.current !== null) window.clearTimeout(saveTimer.current);
      saveTimer.current = window.setTimeout(() => setSaved(false), 1500);
    } catch (e) {
      setError(String(e));
    }
  };

  const busy = phase === "installing" || phase === "running" || phase === "stopping";
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings) || port !== String(webPort);

  return (
    <Sheet title="设置" onClose={onClose}>
      <SectionTitle>启动</SectionTitle>
      <div className="divide-y divide-line/60">
        <Field label="打开软件后自动启动" hint="仅在环境检查通过且非首次部署时自动启动">
          <Toggle checked={draft.auto_start} onChange={(v) => patch({ auto_start: v })} label="打开软件后自动启动" />
        </Field>
        <Field label="Web 端口" hint="被占用时换一个；保存后下次启动生效">
          <input
            value={port}
            onChange={(e) => setPort(e.target.value.replace(/\D/g, "").slice(0, 5))}
            className="h-10 w-28 rounded-[10px] border border-line bg-surface-2 px-3 text-sm text-fg outline-none focus:border-accent"
          />
        </Field>
        <Field label="依赖下载源" hint="托管环境里 pip 拉取依赖时使用的镜像">
          <Select value={draft.pip_index} onChange={(e) => patch({ pip_index: e.target.value as PipIndex })} className="w-48">
            <option value="aliyun">阿里云镜像（推荐）</option>
            <option value="tuna">清华镜像</option>
            <option value="official">官方 PyPI</option>
          </Select>
        </Field>
      </div>

      <SectionTitle>语音模型与网络</SectionTitle>
      <div className="divide-y divide-line/60">
        <div className="py-3.5">
          <Field label="模型下载镜像" hint="通过 HF_ENDPOINT 传给启动器；大陆网络下载卡顿时推荐开启">
            <Select value={hfPreset} onChange={(e) => onHfPresetChange(e.target.value as HfPreset)} className="w-48">
              <option value="default">官方源（默认）</option>
              <option value="hf_mirror">HF-Mirror 镜像</option>
              <option value="custom">自定义地址</option>
            </Select>
          </Field>
          {hfPreset === "custom" && (
            <input
              type="url"
              placeholder="https://hf-mirror.com"
              value={draft.hf_endpoint ?? ""}
              onChange={(e) => patch({ hf_endpoint: e.target.value })}
              className="mt-1 h-9 w-full rounded-[10px] border border-line bg-surface-2 px-3 font-mono text-xs text-fg outline-none focus:border-accent"
            />
          )}
        </div>
        <div className="py-3">
          <p className="text-sm text-fg">额外安装的模型</p>
          <p className="mb-2 text-xs text-dim">默认已包含 Fun-ASR-Nano 与 Silero VAD；以下为选装，下次启动时下载。</p>
          <div className="flex flex-wrap gap-2">
            {MODELS.map((m) => {
              const on = draft.with_models.includes(m.id);
              return (
                <button
                  key={m.id}
                  type="button"
                  title={m.hint}
                  aria-pressed={on}
                  onClick={() => toggleModel(m.id)}
                  className={cn(
                    "cursor-pointer rounded-full border px-3 py-1 text-xs transition-colors",
                    on ? "border-accent bg-accent/15 text-accent" : "border-line bg-surface-2 text-dim hover:text-fg",
                  )}
                >
                  {m.label}
                </button>
              );
            })}
          </div>
        </div>
        <Field label="离线模式" hint="禁止联网下载依赖与模型，只使用本地已有的内容">
          <Toggle checked={draft.offline} onChange={(v) => patch({ offline: v })} label="离线模式" />
        </Field>
        <div className="py-3.5">
          <div className="flex items-start justify-between gap-6">
            <span className="min-w-0">
              <span className="block text-sm text-fg">Engine Pack 模型包</span>
              <span className="mt-0.5 block truncate text-xs text-dim" title={draft.engine_pack ?? ""}>
                {draft.engine_pack ? draft.engine_pack : "未指定；启动器会在同目录自动寻找 BiliLiveCut-EnginePack-*.zip"}
              </span>
            </span>
            <span className="flex shrink-0 gap-1.5">
              {draft.engine_pack && (
                <Button size="sm" variant="ghost" onClick={() => patch({ engine_pack: null, fallback_online: false })}>
                  清除
                </Button>
              )}
              <Button size="sm" onClick={() => void onPickEnginePack()}>
                <FolderOpen className="size-4" />
                选择
              </Button>
            </span>
          </div>
          {draft.engine_pack && (
            <div className="mt-2 flex items-center justify-end gap-3 border-t border-line/60 pt-3">
              <span className="text-xs text-dim">模型包校验失败时允许联网补齐</span>
              <Toggle checked={draft.fallback_online} onChange={(v) => patch({ fallback_online: v })} label="模型包校验失败时允许联网补齐" />
            </div>
          )}
        </div>
      </div>

      <SectionTitle>窗口</SectionTitle>
      <div className="divide-y divide-line/60">
        <Field label="点击关闭按钮时" hint="服务运行中">
          <Select value={draft.close_behavior} onChange={(e) => patch({ close_behavior: e.target.value as CloseBehavior })} className="w-48">
            <option value="stop">停止服务并退出</option>
            <option value="tray">最小化到托盘，继续录制</option>
          </Select>
        </Field>
      </div>

      <SectionTitle>启动器</SectionTitle>
      <div className="flex items-center justify-between gap-4 py-2">
        <p className="min-w-0 truncate font-mono text-xs text-dim" title={draft.launcher_path ?? ""}>
          {draft.launcher_path ?? "自动查找（GUI 同目录）"}
        </p>
        <Button size="sm" onClick={() => void onPickLauncher()}>
          <FolderOpen className="size-4" />
          重新指定
        </Button>
      </div>

      {error && <p className="mt-4 rounded-lg bg-danger/10 p-2.5 text-xs text-danger">{error}</p>}
      {busy && <p className="mt-4 text-xs text-warn">服务运行中：端口、模型、镜像与离线开关的改动会在下次启动时生效。</p>}

      <footer className="sticky bottom-0 -mx-5 mt-6 flex items-center justify-end gap-3 border-t border-line bg-surface px-5 py-3">
        {saved ? (
          <span className="mr-auto text-xs text-ok">已保存</span>
        ) : dirty ? (
          <span className="mr-auto text-xs text-dim">有未保存的改动</span>
        ) : null}
        <Button onClick={onClose}>关闭</Button>
        <Button variant="primary" onClick={() => void onSave()}>
          <Save className="size-4" />
          保存
        </Button>
      </footer>
    </Sheet>
  );
}
