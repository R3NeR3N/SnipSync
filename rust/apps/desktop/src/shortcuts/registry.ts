// ショートカット。Python 版の割り当て（gui/main_window.py と gui/review_panel.py の QShortcut）を、同じキーで登録する。
// キーの書き方は Qt の PortableText と同じ（"Ctrl+Shift+Z"・"Del"・"Up"・"Return"）。全件が Python 版と同じことは
// registry.test.ts が rust/golden/gui.json（実際の窓から読んだ一覧）と比べて確かめる。
//
// 効く範囲（scope）:
//   window = 窓のどこにいても（Qt の WindowShortcut）
//   review = 字幕の欄（data-scope="review" の要素）の中にいるときだけ（Qt の WidgetWithChildrenShortcut）
//
// 入力欄の中では、入力欄の働きを優先する（Python 版と同じ考え方。DESIGN.md §8.3）:
//   - 修飾キーなしのキー（Space・J・K・L・Del・Backspace・↑↓）は、文字の入力・削除・カーソルの移動に使う。
//   - Ctrl+A・C・V・X は、入力欄の全選択・コピー・貼り付け・切り取り。
//   - それ以外の Ctrl・Alt つきのキーは、入力欄の中でもショートカットとして効く（「入力欄の中でも効く」）。
// 表・一覧・選択欄（data-arrow-owner、role=listbox/grid、select）にいるときの ↑↓ は、その部品の移動に使う（Python 版 _ArrowGuard）。

export type Scope = "window" | "review";

export type ActionId =
  | "undo" | "redo" | "open" | "openFolder" | "save" | "saveAs" | "ctrlEnter"
  | "playToggle" | "faster" | "slower" | "pause" | "prevCut" | "nextCut" | "showKeys"
  | "merge" | "delete" | "split" | "revert" | "prevRow" | "nextRow" | "selectAllRows"
  | `speaker${0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9}`;

export interface Binding {
  keys: string;
  scope: Scope;
  action: ActionId;
}

const speakerKeys: Binding[] = ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9] as const).map((n) => ({
  keys: `Ctrl+${n}`,
  scope: "review",
  action: `speaker${n}`,
}));

/** 登録の一覧。並びは Python 版の登録順。 */
export const BINDINGS: readonly Binding[] = [
  // 字幕の欄（review_panel.py の _bind_keys）
  { keys: "Ctrl+J", scope: "review", action: "merge" },
  { keys: "Ctrl+D", scope: "review", action: "delete" },
  { keys: "Del", scope: "review", action: "delete" }, // DaVinci Resolve と同じ
  { keys: "Backspace", scope: "review", action: "delete" },
  { keys: "Ctrl+\\", scope: "review", action: "split" }, // Resolve の「クリップを分割」
  { keys: "Ctrl+¥", scope: "review", action: "split" }, // 日本語配列の ¥ キー
  { keys: "Ctrl+R", scope: "review", action: "revert" },
  { keys: "Alt+Up", scope: "review", action: "prevRow" },
  { keys: "Alt+Down", scope: "review", action: "nextRow" },
  { keys: "Ctrl+A", scope: "review", action: "selectAllRows" },
  ...speakerKeys,
  // 窓全体（main_window.py の _connect）。キーは DaVinci Resolve に合わせる
  { keys: "Ctrl+Z", scope: "window", action: "undo" },
  { keys: "Ctrl+Y", scope: "window", action: "redo" },
  { keys: "Ctrl+Shift+Z", scope: "window", action: "redo" },
  { keys: "Ctrl+I", scope: "window", action: "open" },
  { keys: "Ctrl+O", scope: "window", action: "open" },
  { keys: "Ctrl+Shift+O", scope: "window", action: "openFolder" },
  { keys: "Ctrl+S", scope: "window", action: "save" },
  { keys: "Ctrl+Shift+S", scope: "window", action: "saveAs" },
  { keys: "Ctrl+Return", scope: "window", action: "ctrlEnter" }, // 字幕の欄なら「分ける」、それ以外は「処理を開始」
  { keys: "Ctrl+Enter", scope: "window", action: "ctrlEnter" }, // テンキーの Enter
  { keys: "Space", scope: "window", action: "playToggle" },
  { keys: "L", scope: "window", action: "faster" },
  { keys: "J", scope: "window", action: "slower" },
  { keys: "K", scope: "window", action: "pause" },
  { keys: "Up", scope: "window", action: "prevCut" },
  { keys: "Down", scope: "window", action: "nextCut" },
  { keys: "F1", scope: "window", action: "showKeys" },
];

export interface Chord {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  key: string;
}

export function parseKeys(keys: string): Chord {
  const parts = keys.split("+");
  // 「Ctrl++」のように、キーそのものが「+」の書き方は使っていない
  const key = parts.pop() ?? "";
  return { ctrl: parts.includes("Ctrl"), shift: parts.includes("Shift"), alt: parts.includes("Alt"), key };
}

/** キーボードの出来事（KeyboardEvent の必要な部分）。 */
export interface KeyInput {
  key: string;
  code: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** 押されたキーの名前の候補（Qt の名前で）。記号のキーは配列で変わるので、key と code の両方から作る。 */
export function keyNames(e: KeyInput): string[] {
  const names: string[] = [];
  const c = e.code;
  if (/^Key[A-Z]$/.test(c)) names.push(c.slice(3));
  else if (/^Digit\d$/.test(c)) names.push(c.slice(5));
  else if (/^F\d{1,2}$/.test(c)) names.push(c);
  else if (c === "Enter") names.push("Return");
  else if (c === "NumpadEnter") names.push("Enter");
  else if (c === "Space") names.push("Space");
  else if (c === "Delete") names.push("Del");
  else if (c === "Backspace") names.push("Backspace");
  else if (c === "ArrowUp") names.push("Up");
  else if (c === "ArrowDown") names.push("Down");
  else if (c === "IntlYen") names.push("¥", "\\");
  if (e.key === "\\" || e.key === "¥") names.push(e.key);
  return names;
}

export function matches(chord: Chord, e: KeyInput): boolean {
  return (
    chord.ctrl === e.ctrlKey &&
    chord.shift === e.shiftKey &&
    chord.alt === e.altKey &&
    !e.metaKey &&
    keyNames(e).includes(chord.key)
  );
}

/** 押した場所（フォーカスのある要素）の性質。 */
export interface FocusInfo {
  /** 字幕の欄の中か。 */
  inReview: boolean;
  /** 文字を打てる部品か（input・textarea・contenteditable）。 */
  editable: boolean;
  /** ↑↓ で動く部品か（表・一覧・選択欄・入力欄）。 */
  arrowOwner: boolean;
}

const FIELD_KEYS = new Set(["A", "C", "V", "X"]);

/** このキーで動かすショートカット。無ければ null（入力欄などの、部品の働きに任せる）。 */
export function findBinding(e: KeyInput, focus: FocusInfo, bindings: readonly Binding[] = BINDINGS): Binding | null {
  const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
  const names = keyNames(e);
  if (focus.editable) {
    if (plain && !names.some((n) => /^F\d+$/.test(n))) return null;
    if (e.ctrlKey && !e.altKey && !e.shiftKey && names.some((n) => FIELD_KEYS.has(n))) return null;
  }
  if (focus.arrowOwner && plain && (names.includes("Up") || names.includes("Down"))) return null;
  const hits = bindings.filter((b) => (b.scope === "window" || focus.inReview) && matches(parseKeys(b.keys), e));
  // 範囲の狭いもの（字幕の欄）を先に
  return hits.find((b) => b.scope === "review") ?? hits[0] ?? null;
}

/**
 * WebView2（ブラウザーの部品）が持っている、ブラウザーとしてのキー。アプリのショートカットで無いときも、既定の動作を止める
 * （再読み込みで編集中の内容が消える、印刷・検索・拡大の窓が出る、など）。
 */
export const BROWSER_KEYS: readonly string[] = [
  "F3", "F5", "F7", "F12", "Ctrl+R", "Ctrl+Shift+R", "Ctrl+F", "Ctrl+G", "Ctrl+Shift+G", "Ctrl+P", "Ctrl+Shift+P",
  "Ctrl+U", "Ctrl+H", "Ctrl+J", "Ctrl+D", "Ctrl+S", "Ctrl+Shift+S", "Ctrl+O", "Ctrl+N", "Ctrl+Shift+N", "Ctrl+T",
  "Ctrl+0", "Ctrl+=", "Ctrl+-", "Ctrl+Shift+I", "Ctrl+Shift+J", "Ctrl+Shift+C", "Alt+Left", "Alt+Right",
];

export function isBrowserKey(e: KeyInput): boolean {
  return BROWSER_KEYS.some((k) => {
    const chord = parseKeys(k);
    if (chord.key === "=" || chord.key === "-" || chord.key === "Left" || chord.key === "Right") {
      const key = { "=": ["=", "+", ";"], "-": ["-"], Left: ["ArrowLeft"], Right: ["ArrowRight"] }[chord.key] ?? [];
      return chord.ctrl === e.ctrlKey && chord.alt === e.altKey && !e.metaKey && key.includes(e.key);
    }
    return matches(chord, e);
  });
}
