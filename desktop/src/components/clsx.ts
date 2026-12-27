// 极简的 className 合并（clsx 语义，避免多一个依赖）。

export type ClassValue = string | number | null | undefined | false | ClassValue[];

export function clsx(inputs: ClassValue[]): string {
  const out: string[] = [];
  const walk = (value: ClassValue) => {
    if (!value) return;
    if (Array.isArray(value)) {
      value.forEach(walk);
      return;
    }
    out.push(String(value));
  };
  inputs.forEach(walk);
  return out.join(" ");
}
