// 部品から、Rust 版で足した文言（i18n/extra.ts）を引く。
import { useCallback } from "react";
import type { Arg } from "../../i18n";
import { tx, type ExtraKey } from "../../i18n/extra";
import { useApp } from "../../state/app";

export function useTx(): (key: ExtraKey, ...args: Arg[]) => string {
  const lang = useApp((s) => s.lang);
  return useCallback((key: ExtraKey, ...args: Arg[]) => tx(lang, key, ...args), [lang]);
}
