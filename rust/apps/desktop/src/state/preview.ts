// 切れる場所の確認（カットマップ。Python 版 gui/preview.py の PreviewController）。
//   - 見るファイルを替えたら、まだ確認していなければ（または設定が違えば）計算する。
//   - 波形に効く設定が変わったら「古い」の札を出し、700ms 待って計算し直す（スライダーを動かすたびに重い処理を走らせない）。
//   - 計算中に頼まれたら、終わってから最新の設定でやり直す。ファイルを替えたら、計算中の結果は捨てる。
// 計算は Rust（compute_cut_preview）。実際の処理と同じ判定（auto-editor / Silero VAD）を使う。
// Python 版と違い、波形の全体はファイルを開いたときに先に出す（actions.loadWave）。音声の読み込みを二重にしないよう、
// 確認は、その読み込みが終わってから始める。
import { PREVIEW_STOPPED, runCommands, type PreviewRequest } from "../backend/run-commands";
import { wave } from "../waveform/shared";
import { appStore, currentDoc, type AppState, type FileDoc } from "./app";
import { CUT_KEYS } from "./settings";
import { createStore, useStore } from "./store";

/** 設定を変えてから、計算し直すまで（Python 版 DEBOUNCE_MS）。 */
export const DEBOUNCE_MS = 700;

export interface PreviewState {
  /** 計算中（状態欄の「波形とカットを計算しています」）。 */
  busy: boolean;
  /** 結果が出たあとで設定が変わった（波形に「設定が変わりました」の札）。 */
  stale: boolean;
}

export const previewStore = createStore<PreviewState>({ busy: false, stale: false });

export function usePreview<S>(selector: (s: PreviewState) => S): S {
  return useStore(previewStore, selector);
}

let gen = 0; // ファイルを替えたら増やす（計算中の結果を捨てる）
let again = false;
let waiting = false; // 波形の読み込みが終わるのを待っている
let timer: ReturnType<typeof setTimeout> | null = null;

function setState(patch: Partial<PreviewState>): void {
  previewStore.update((s) => ({ ...s, ...patch }));
  wave.setStale(previewStore.get().stale && wave.hasData);
}

function request(doc: FileDoc, s: AppState): PreviewRequest {
  const st = s.settings;
  return {
    path: doc.path,
    margin: st.margin,
    threshold: st.threshold,
    cutMode: st.cut_mode,
    silentSpeed: st.silence === "speed" ? st.speed : null,
  };
}

/** 同じ設定かどうかの比べ方（Python 版 preview_cfg）。 */
const keyOf = (r: PreviewRequest) => JSON.stringify([r.margin, r.threshold, r.cutMode, r.silentSpeed]);

function patchDoc(id: string, patch: Partial<FileDoc>): void {
  appStore.update((s) => ({ ...s, files: s.files.map((f) => (f.id === id ? { ...f, ...patch } : f)) }));
}

/** 計算する（Python 版 run）。「切れる場所を確認」「確認し直す」のボタンも、これ。 */
export function runPreview(): void {
  const s = appStore.get();
  const doc = currentDoc(s);
  if (!doc) return;
  if (doc.wave.kind === "busy") {
    waiting = true; // 音声を読み込み中: 終わってから（Rust の側で、読み込んだ音声を使い回す）
    return;
  }
  waiting = false;
  if (previewStore.get().busy) {
    again = true; // 実行中なら、終わってから、最新の設定でやり直す
    return;
  }
  again = false;
  const req = request(doc, s);
  const myGen = gen;
  setState({ busy: true });
  runCommands.computePreview(req).then(
    (result) => done(myGen, doc.id, keyOf(req), result, null),
    (e: unknown) => done(myGen, doc.id, keyOf(req), null, String(e)),
  );
}

function done(myGen: number, id: string, key: string, result: Awaited<ReturnType<typeof runCommands.computePreview>> | null, error: string | null): void {
  const current = myGen === gen && appStore.get().currentId === id;
  if (current && error !== PREVIEW_STOPPED) {
    if (result) {
      const data = { peaks: Float32Array.from(result.peaks), duration: result.duration, regions: result.regions };
      patchDoc(id, { preview: result, previewKey: key, wave: { kind: "ready", data } });
    } else {
      patchDoc(id, { preview: null, previewKey: undefined, wave: { kind: "error", message: error ?? "" } });
    }
    setState({ busy: false, stale: false });
  } else {
    setState({ busy: false });
  }
  if (again || !current) {
    const doc = currentDoc(appStore.get());
    if (doc && (again || doc.preview == null)) runPreview();
  }
}

/** 設定が変わった。結果が出ているなら、少し待って、自動で更新する（Python 版 mark_stale）。 */
export function markStale(): void {
  const doc = currentDoc(appStore.get());
  if (!doc?.preview) return;
  setState({ stale: true });
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    runPreview();
  }, DEBOUNCE_MS);
}

function onCurrent(doc: FileDoc | null): void {
  gen += 1; // 計算中の確認は破棄する
  if (timer) clearTimeout(timer);
  timer = null;
  waiting = false;
  if (!doc) {
    setState({ busy: false, stale: false });
    return;
  }
  setState({ stale: false });
  const key = keyOf(request(doc, appStore.get()));
  if (doc.preview && doc.previewKey === key) return; // すでに計算してある（設定も同じ）: そのまま出す
  if (doc.preview) patchDoc(doc.id, { preview: null, previewKey: undefined });
  runPreview();
}

/** 見るファイル・設定・波形の読み込みを見張る（起動したときに 1 回）。 */
export function installPreview(): () => void {
  let last = appStore.get();
  // 起動の途中で（見張りを始める前に）開かれたファイルも確認する
  if (currentDoc(last)) onCurrent(currentDoc(last));
  return appStore.subscribe(() => {
    const s = appStore.get();
    const prev = last;
    last = s;
    if (s.currentId !== prev.currentId) {
      onCurrent(currentDoc(s));
      return;
    }
    if (s.settings !== prev.settings && CUT_KEYS.some((k) => s.settings[k] !== prev.settings[k])) markStale();
    if (waiting && currentDoc(s)?.wave.kind !== "busy") runPreview();
  });
}
