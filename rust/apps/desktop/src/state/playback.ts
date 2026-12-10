// 編集後の音を聞く（Python 版 gui/playback.py の PlaybackController）。音を鳴らすのは Rust（src-tauri/src/player.rs）。
// ここは、キー（Space・J・K・L・↑↓）の意味、速さの切り替えをまとめる所、再生位置の追いかけ（約 60 回/秒）を持つ。
//
// 再生に使う区間: カットの確認の区間（FileDoc.preview。state/preview.ts が入れる）があればそれ、無ければ字幕の区間（FileDoc.review）。
import { playerCommands as pc, type ChunkRow, type PlayerAction, type PlayerStatus } from "../backend/review";
import { wave } from "../waveform/shared";
import { appStore, currentDoc, type FileDoc } from "./app";
import { previewStore } from "./preview";
import { createStore, useStore } from "./store";

/** 再生の速さの段階（Python 版 core/player.py の RATES。Rust の RATES と同じ）。 */
export const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4, 6, 8, 12, 16] as const;

export interface PlaybackState {
  /** 音声の出力先がある（まだ聞いていなければ null）。 */
  available: boolean | null;
  loaded: boolean;
  playing: boolean;
  /** 音を読み込んでいる・速さを変えている（その間は操作を止める）。 */
  loading: boolean;
  rate: number;
  /** 編集後の時刻（秒）。 */
  position: number;
  /** 元の動画の時刻（秒）。 */
  sourcePosition: number;
  /** 編集後の長さ（秒）。 */
  duration: number;
  /** いま読み込んである音の、区間の印（区間が変わったら読み込み直す）。 */
  loadedKey: string | null;
  /** 最後の失敗（画面に出す）。 */
  error: string;
}

const initial: PlaybackState = {
  available: null,
  loaded: false,
  playing: false,
  loading: false,
  rate: 1,
  position: 0,
  sourcePosition: 0,
  duration: 0,
  loadedKey: null,
  error: "",
};

export const playbackStore = createStore<PlaybackState>(initial);

export function usePlayback<S>(selector: (s: PlaybackState) => S): S {
  return useStore(playbackStore, selector);
}

function patch(p: Partial<PlaybackState>): void {
  playbackStore.update((s) => {
    for (const k of Object.keys(p) as (keyof PlaybackState)[]) if (s[k] !== p[k]) return { ...s, ...p };
    return s;
  });
}

/** 再生に使う音と区間。区間が無ければ null（再生できない）。 */
export function playSource(doc: FileDoc | null): { path: string; chunks: readonly ChunkRow[]; tb: number; key: string } | null {
  if (!doc) return null;
  const src = doc.preview && doc.preview.chunks.length ? doc.preview : doc.review;
  if (!src || !src.chunks.length || !(src.tb > 0)) return null;
  return { path: doc.path, chunks: src.chunks, tb: src.tb, key: `${doc.id}|${src.tb}|${JSON.stringify(src.chunks)}` };
}

/**
 * いま、再生の操作ができるか（出力先があり、区間があり、カットの確認が古くも計算中でもなく、音を準備している最中でもない）。
 * Python 版 ready。
 */
export function isReady(s: PlaybackState = playbackStore.get()): boolean {
  const p = previewStore.get();
  return s.available !== false && !s.loading && !p.stale && !p.busy && playSource(currentDoc(appStore.get())) !== null;
}

const ctl = { rateBusy: false, then: null as (() => void) | null, polling: false, checked: false };

function adopt(st: PlayerStatus): void {
  patch({
    available: st.available,
    loaded: st.loaded,
    playing: st.playing,
    position: st.position,
    sourcePosition: st.sourcePosition,
    duration: st.duration,
  });
  if (st.loaded) {
    const [a, b] = wave.view();
    // 止まっているときは、見える範囲の中を押しても、波形を動かさない（Python 版 _on_position）
    if (st.playing || !(a <= st.sourcePosition && st.sourcePosition <= b)) wave.follow(st.sourcePosition);
    wave.setPlayhead(st.sourcePosition);
  }
}

function fail(e: unknown): void {
  const message = String(e);
  console.warn("[SnipSync] 再生:", message);
  patch({ error: message });
}

/** 出力先があるかを、最初に一度だけ聞く。 */
async function check(): Promise<void> {
  if (ctl.checked) return;
  ctl.checked = true;
  try {
    patch({ available: (await pc.status()).available });
  } catch (e) {
    fail(e);
  }
}

/** 再生中は、毎フレーム位置を聞いて、波形の再生位置を動かす（Python 版 _tick）。 */
function startPolling(): void {
  if (ctl.polling) return;
  ctl.polling = true;
  const raf = typeof requestAnimationFrame === "function" ? requestAnimationFrame : (fn: () => void) => setTimeout(fn, 16);
  const step = async () => {
    try {
      adopt(await pc.status());
    } catch (e) {
      fail(e);
    }
    if (playbackStore.get().playing) raf(() => void step());
    else ctl.polling = false; // 末尾まで再生した・止めた
  };
  void step();
}

/** 音の準備ができていれば action を実行する。まだなら、元の音を読み込み、編集後の音を組み立ててから実行する。 */
async function withPlayer(action: () => Promise<PlayerStatus | boolean | void>): Promise<void> {
  await check();
  if (!isReady()) return;
  const doc = currentDoc(appStore.get());
  const src = playSource(doc);
  if (!src) return;
  if (playbackStore.get().loadedKey !== src.key) {
    patch({ loading: true, error: "" });
    let ok = false;
    try {
      ok = await pc.load(src.path, src.chunks, src.tb, playbackStore.get().rate);
    } catch (e) {
      fail(e);
    }
    const still = playSource(currentDoc(appStore.get()))?.key === src.key; // 準備中に、ファイル・区間が変わっていなければ
    patch({ loading: false, loadedKey: ok && still ? src.key : null });
    if (!ok || !still) return;
  }
  try {
    const st = await action();
    if (st && typeof st === "object") adopt(st);
    else adopt(await pc.status());
  } catch (e) {
    fail(e);
  }
  if (playbackStore.get().playing) startPolling();
}

const act = (a: PlayerAction) => () => pc.act(a);

export const playback = {
  /** いま操作できるか（ボタンの有効・無効）。 */
  get ready(): boolean {
    return isReady();
  },

  /** Space: 再生・一時停止。 */
  toggle(): Promise<void> {
    if (!playbackStore.get().playing) wave.resumeFollow(); // 再生を始める: 波形は、再生位置を追いかける
    return withPlayer(act({ action: "toggle" }));
  },

  /** L: 止まっているときは、1 倍速にして再生を始める。再生中は、押すたびに、ひとつ速い段階へ。 */
  faster(): Promise<void> {
    const s = playbackStore.get();
    if (!s.playing) return playback.setRate(1, () => void playback.toggle());
    const later = RATES.filter((r) => r > s.rate + 1e-9);
    return later.length ? playback.setRate(later[0] as number) : Promise.resolve();
  },

  /** J: 再生中は、押すたびに、ひとつ遅い段階へ。止まっているときは、何もしない。 */
  slower(): Promise<void> {
    const s = playbackStore.get();
    if (!s.playing) return Promise.resolve();
    const earlier = RATES.filter((r) => r < s.rate - 1e-9);
    return earlier.length ? playback.setRate(earlier[earlier.length - 1] as number) : Promise.resolve();
  },

  /** K: 再生中なら止める。 */
  pause(): Promise<void> {
    return playbackStore.get().playing ? playback.toggle() : Promise.resolve();
  },

  /** ↓: 次のカット点へ。 */
  nextCut(): Promise<void> {
    wave.resumeFollow();
    return withPlayer(act({ action: "next_cut" }));
  },

  /** ↑: 前のカット点へ。 */
  prevCut(): Promise<void> {
    wave.resumeFollow();
    return withPlayer(act({ action: "prev_cut" }));
  },

  /** 元の時刻 sec へ移る（再生は始めない。波形を押したとき）。 */
  seekSource(sec: number): Promise<void> {
    wave.resumeFollow();
    if (!playbackStore.get().loaded) wave.setPlayhead(sec); // 音を読み込む前でも、押した所が見えるように
    return withPlayer(act({ action: "seek_source", sec }));
  },

  /** 元の時刻から再生を始める（字幕の時刻を押したとき）。 */
  playFromSource(sec: number): Promise<void> {
    wave.resumeFollow();
    return withPlayer(act({ action: "play_source", sec }));
  },

  /** 編集後の時刻から再生を始める（字幕と元の動画の対応が無いとき）。 */
  playFromEdited(sec: number): Promise<void> {
    wave.resumeFollow();
    return withPlayer(act({ action: "play_edited", sec }));
  },

  /**
   * 再生の速さを変える。then は、変え終わってから呼ぶ（変換に数秒かかることがある）。
   * 変換中にまた変えたら、最後に指定した速さに、続けて変える（途中の速さは飛ばす）。
   */
  async setRate(rate: number, then?: () => void): Promise<void> {
    patch({ rate });
    if (then) ctl.then = then;
    if (!playbackStore.get().loaded) {
      finishRate();
    } else if (!ctl.rateBusy) {
      await applyRate();
    }
  },

  /** 音を外す（ファイル・区間が変わったとき）。 */
  async reset(): Promise<void> {
    patch({ loadedKey: null, loaded: false, playing: false });
    wave.setPlayhead(null);
    try {
      await pc.unload();
    } catch (e) {
      fail(e);
    }
  },
};

async function applyRate(): Promise<void> {
  ctl.rateBusy = true;
  patch({ loading: true });
  const target = playbackStore.get().rate;
  try {
    await pc.setRate(target);
  } catch (e) {
    fail(e);
  }
  ctl.rateBusy = false;
  if (playbackStore.get().rate !== target) {
    await applyRate(); // 変換している間に、また変えた
    return;
  }
  patch({ loading: false });
  try {
    adopt(await pc.status());
  } catch (e) {
    fail(e);
  }
  finishRate();
}

function finishRate(): void {
  const then = ctl.then;
  ctl.then = null;
  then?.();
}

// ファイルを替えた・区間が変わったら、次の再生のときに組み立て直す（Python 版 reset）
let lastKey: string | null = null;
appStore.subscribe(() => {
  const key = playSource(currentDoc(appStore.get()))?.key ?? null;
  if (key === lastKey) return;
  lastKey = key;
  if (playbackStore.get().loadedKey !== null && playbackStore.get().loadedKey !== key) void playback.reset();
});

// 設定が変わった（カットの確認が古い・計算中）: 古い設定の音を流し続けない（Python 版 _on_preview_state）
previewStore.subscribe(() => {
  const p = previewStore.get();
  if (!(p.stale || p.busy) || !playbackStore.get().playing) return;
  pc.act({ action: "pause" }).then(adopt, fail);
});

/** テスト用: 状態を最初に戻す。 */
export function resetPlaybackForTest(): void {
  ctl.rateBusy = false;
  ctl.then = null;
  ctl.polling = false;
  ctl.checked = false;
  lastKey = null;
  playbackStore.update(() => ({ ...initial }));
}
