// 部品から文言を引く。言語が変わると、使っている部品がすべて描き直される（日英の即時切替）。
import { useMemo } from "react";
import { useApp } from "../state/app";
import { options, t, type Arg, type Lang, type OptionsKey, type TextKey } from ".";

export interface Tr {
  (key: TextKey, ...args: Arg[]): string;
  lang: Lang;
  options: (key: OptionsKey) => Record<string, string>;
}

export function useT(): Tr {
  const lang = useApp((s) => s.lang);
  return useMemo(() => {
    const tr = ((key: TextKey, ...args: Arg[]) => t(lang, key, ...args)) as Tr;
    tr.lang = lang;
    tr.options = (key) => options(lang, key);
    return tr;
  }, [lang]);
}
