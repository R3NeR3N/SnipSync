// ショートカットの受け口: 窓の keydown を最初に（capture で）受け、registry.ts の割り当てに当たれば、その動作を呼ぶ。
// 動作の中身は actions の表（HANDLERS）。字幕の欄と再生は state/review.ts・state/playback.ts、処理の開始は state/run.ts。
import { openMedia } from "../state/actions";
import { playback } from "../state/playback";
import * as review from "../state/review";
import { startRun } from "../state/run";
import { findBinding, isBrowserKey, type ActionId, type FocusInfo, type KeyInput } from "./registry";

/** 最後に動かしたショートカット（偽物のモードの確認用。window.__snipsyncDebug から読む）。 */
export const lastShortcut: { action: ActionId | null; scope: string | null } = { action: null, scope: null };

const stub = (action: ActionId) => () => console.info("[SnipSync] まだ中身のないショートカット:", action);

/** 字幕の欄にフォーカスがあるか（Ctrl+Enter を「分ける」にするか、「処理を開始」にするか）。 */
function inReview(): boolean {
  return typeof document !== "undefined" && focusInfo(document.activeElement).inReview;
}

/** 動作の中身。中身を入れる担当は、ここのスタブを差し替える。 */
export const HANDLERS: Record<ActionId, () => void> = {
  undo: () => void review.undo(),
  redo: () => void review.redo(),
  open: () => void openMedia(),
  openFolder: stub("openFolder"),
  save: () => void review.save(),
  saveAs: () => void review.saveAs(),
  // 字幕の欄なら「分ける」、それ以外は「処理を開始」
  ctrlEnter: () => (inReview() ? void review.split() : void startRun()),
  playToggle: () => void playback.toggle(),
  faster: () => void playback.faster(),
  slower: () => void playback.slower(),
  pause: () => void playback.pause(),
  prevCut: () => void playback.prevCut(),
  nextCut: () => void playback.nextCut(),
  showKeys: stub("showKeys"),
  merge: () => void review.merge(),
  delete: () => void review.deleteSelected(),
  split: () => void review.split(),
  revert: () => void review.revert(),
  prevRow: () => review.moveRow(-1),
  nextRow: () => review.moveRow(1),
  selectAllRows: () => review.selectAllRows(),
  speaker0: () => review.setSpeakerKey(0),
  speaker1: () => review.setSpeakerKey(1),
  speaker2: () => review.setSpeakerKey(2),
  speaker3: () => review.setSpeakerKey(3),
  speaker4: () => review.setSpeakerKey(4),
  speaker5: () => review.setSpeakerKey(5),
  speaker6: () => review.setSpeakerKey(6),
  speaker7: () => review.setSpeakerKey(7),
  speaker8: () => review.setSpeakerKey(8),
  speaker9: () => review.setSpeakerKey(9),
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
