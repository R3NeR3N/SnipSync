// Python 版の文言（rust/golden/gui.json の i18n。scripts/golden_gui.py が書く）を、画面の文言ファイル
// （src/i18n/ja.json・en.json）へ写す。Python 版の文言を変えたら、golden_gui.py → このスクリプトの順に走らせる。
//
//     node scripts/sync-i18n.mjs
//
// 違いは 1 つだけ: 「title」の版の数字を {version} に置き換える（版の正本は package.json。src/i18n/index.ts が埋める）。
// 写したものが正解データと食い違わないことは、src/i18n/i18n.test.ts が確かめる。
import { readFileSync, writeFileSync } from "node:fs";

const golden = JSON.parse(readFileSync(new URL("../../../golden/gui.json", import.meta.url), "utf8"));
const version = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;

for (const lang of ["ja", "en"]) {
  const strings = { ...golden.i18n[lang] };
  const title = `SnipSync v${version}`;
  if (strings.title !== title) {
    throw new Error(`${lang}: title が ${JSON.stringify(strings.title)}。package.json の版（${version}）とそろえる`);
  }
  strings.title = "SnipSync v{version}";
  writeFileSync(new URL(`../src/i18n/${lang}.json`, import.meta.url), JSON.stringify(strings, null, 1) + "\n");
  console.log(`OK: src/i18n/${lang}.json（${Object.keys(strings).length} キー）`);
}
