// ショートカットの受け口: 窓の keydown を最初に（capture で）受け、registry.ts の割り当てに当たれば、その動作を呼ぶ。
// 動作の中身は actions の表（HANDLERS）。いまは「開く」と字幕の行の移動だけが本物で、ほかはスタブ（console に出すだけ）。
import { openMedia, selectCue } from "../state/actions";
import { appStore, currentDoc } from "../state/app";
import { startRun } from "../state/run";
import { findBinding, isBrowserKey, type ActionId, type FocusInfo, type KeyInput } from "./registry";

/** 最後に動かしたショートカット（偽物のモードの確認用。window.__snipsyncDebug から読む）。 */
export const lastShortcut: { action: ActionId | null; scope: string | null } = { action: null, scope: null };

const stub = (action: ActionId) => () => console.info("[SnipSync] まだ中身のないショートカット:", action);

function moveRow(step: number): void {
  const s = appStore.get();
  const n = currentDoc(s)?.cues.length ?? 0;
  if (!n) return;
  const i = s.selectedCue === null ? (step > 0 ? 0 : n - 1) : Math.min(n - 1, Math.max(0, s.selectedCue + step));
  selectCue(i);
}

/** 動作の中身。中身を入れる担当は、ここのスタブを差し替える。 */
export const HANDLERS: Record<ActionId, () => void> = {
  undo: stub("undo"),
  redo: stub("redo"),
  open: () => void openMedia(),
  openFolder: stub("openFolder"),
  save: stub("save"),
  saveAs: stub("saveAs"),
  // 字幕の欄なら「分ける」、それ以外は「処理を開始」
  ctrlEnter: () => (focusInfo(document.activeElement).inReview ? HANDLERS.split() : void startRun()),
  playToggle: stub("playToggle"),
  faster: stub("faster"),
  slower: stub("slower"),
  pause: stub("pause"),
  prevCut: stub("prevCut"),
  nextCut: stub("nextCut"),
  showKeys: stub("showKeys"),
  merge: stub("merge"),
  delete: stub("delete"),
  split: stub("split"),
  revert: stub("revert"),
  prevRow: () => moveRow(-1),
  nextRow: () => moveRow(1),
  selectAllRows: stub("selectAllRows"),
  speaker0: stub("speaker0"),
  speaker1: stub("speaker1"),
  speaker2: stub("speaker2"),
  speaker3: stub("speaker3"),
  speaker4: stub("speaker4"),
  speaker5: stub("speaker5"),
  speaker6: stub("speaker6"),
  speaker7: stub("speaker7"),
  speaker8: stub("speaker8"),
  speaker9: stub("speaker9"),
};

const TEXT_INPUTS = new Set(["text", "search", "number", "email", "url", "tel", "password", ""]);

/** フォーカスのある要素の性質（registry.ts の FocusInfo）。 */
export function focusInfo(el: Element | null): FocusInfo {
  if (!el || el === document.body) return { inReview: false, editable: false, arrowOwner: false };
  const tag = el.tagName;
  const editable =
    tag === "TEXTAREA" ||
    (tag === "INPUT" && TEXT_INPUTS.has((el as HTMLInputElement).type)) ||
    (el as HTMLElement).isContentEditable;
  const arrowOwner =
    editable ||
    tag === "SELECT" ||
    (tag === "INPUT" && (el as HTMLInputElement).type === "range") ||
    el.closest('[data-arrow-owner], [role="listbox"], [role="grid"]') !== null;
  return { inReview: el.closest('[data-scope="review"]') !== null, editable, arrowOwner };
}

export function onKeyDown(e: KeyboardEvent): void {
  if (e.isComposing || e.key === "Process") return; // 日本語入力の変換中は、何もしない
  const focus = focusInfo(document.activeElement);
  const b = findBinding(e as KeyInput, focus);
  if (b) {
    e.preventDefault();
    e.stopPropagation();
    lastShortcut.action = b.action;
    lastShortcut.scope = b.scope;
    HANDLERS[b.action]();
    return;
  }
  if (isBrowserKey(e)) e.preventDefault(); // 再読み込み・印刷・検索などの、ブラウザーとしての動作を止める
}

export function installShortcuts(): () => void {
  window.addEventListener("keydown", onKeyDown, true);
  return () => window.removeEventListener("keydown", onKeyDown, true);
}
