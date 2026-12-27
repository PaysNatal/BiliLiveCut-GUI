// 无依赖的基础控件：按钮、开关、下拉、徽标。统一圆角与状态色，保持剪映式的克制感。

import type { ButtonHTMLAttributes, ReactNode, SelectHTMLAttributes } from "react";
import { ChevronDown, LoaderCircle } from "lucide-react";
import { clsx, type ClassValue } from "./clsx";

export function cn(...inputs: ClassValue[]) {
  return clsx(inputs);
}

type Variant = "primary" | "secondary" | "ghost" | "danger";

export function Button({
  variant = "secondary",
  size = "md",
  loading = false,
  className,
  children,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: "sm" | "md" | "lg"; loading?: boolean }) {
  const variants: Record<Variant, string> = {
    primary: "bg-accent text-[#06201e] hover:brightness-110 active:brightness-95 glow-accent font-semibold",
    secondary: "bg-surface-3 text-fg hover:bg-line-strong border border-line",
    ghost: "bg-transparent text-dim hover:text-fg hover:bg-surface-3",
    danger: "bg-danger/15 text-danger hover:bg-danger/25 border border-danger/30",
  };
  const sizes = { sm: "h-8 px-3 text-[13px] gap-1.5", md: "h-10 px-4 text-sm gap-2", lg: "h-12 px-6 text-[15px] gap-2.5" };
  return (
    <button
      className={cn(
        "inline-flex shrink-0 cursor-pointer items-center justify-center rounded-[10px] whitespace-nowrap transition-all duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-45 disabled:active:scale-100",
        variants[variant],
        sizes[size],
        className,
      )}
      disabled={props.disabled || loading}
      {...props}
    >
      {loading && <LoaderCircle className="size-4 animate-spin" />}
      {children}
    </button>
  );
}

export function Toggle({
  checked,
  onChange,
  disabled,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative h-6 w-11 shrink-0 cursor-pointer rounded-full border transition-colors duration-200 disabled:cursor-not-allowed disabled:opacity-50",
        checked ? "border-accent bg-accent" : "border-line-strong bg-surface-3",
      )}
    >
      <span
        className={cn(
          "absolute top-[2px] left-[2px] size-[18px] rounded-full bg-white shadow transition-transform duration-200",
          checked && "translate-x-5",
        )}
      />
    </button>
  );
}

export function Select({ className, children, ...props }: SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <span className={cn("relative inline-flex items-center", className)}>
      <select
        className="blc-select h-10 w-full cursor-pointer appearance-none rounded-[10px] border border-line bg-surface-2 px-3 pr-9 text-sm text-fg outline-none transition-colors hover:border-line-strong focus:border-accent"
        {...props}
      >
        {children}
      </select>
      <ChevronDown
        aria-hidden
        className="pointer-events-none absolute right-2.5 size-4 text-dim"
      />
    </span>
  );
}

export function Badge({ tone = "idle", children, className }: { tone?: "ok" | "busy" | "warn" | "danger" | "idle"; children: ReactNode; className?: string }) {
  const tones = {
    ok: "bg-ok/15 text-ok border-ok/30",
    busy: "bg-accent/15 text-accent border-accent/30",
    warn: "bg-warn/15 text-warn border-warn/30",
    danger: "bg-danger/15 text-danger border-danger/30",
    idle: "bg-surface-3 text-dim border-line",
  };
  return (
    <span className={cn("inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium whitespace-nowrap", tones[tone], className)}>
      {children}
    </span>
  );
}

export function Dot({ tone = "idle", pulse = false }: { tone?: "ok" | "busy" | "warn" | "danger" | "idle"; pulse?: boolean }) {
  const colors = { ok: "bg-ok", busy: "bg-accent", warn: "bg-warn", danger: "bg-danger", idle: "bg-faint" };
  return <span className={cn("size-2 rounded-full", colors[tone], pulse && "animate-blink")} />;
}

export function Field({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <label className="flex items-start justify-between gap-6 py-3.5">
      <span className="min-w-0">
        <span className="block text-sm text-fg">{label}</span>
        {hint && <span className="mt-0.5 block text-xs leading-relaxed text-dim">{hint}</span>}
      </span>
      <span className="shrink-0">{children}</span>
    </label>
  );
}

export function SectionTitle({ children }: { children: ReactNode }) {
  return <h3 className="mb-1 mt-6 text-[11px] font-semibold tracking-[0.14em] text-faint first:mt-0">{children}</h3>;
}
