// 波形（カットマップ）の状態と、表示範囲の計算（Python 版 gui/widgets/waveform.py の Waveform の、描画以外の部分）。
// 横軸は、元の動画の時刻。描画は render.ts、マウス・ホイールと 60fps の描き直しは Waveform.tsx。
//
// 状態は React の state に入れない（再生中は毎フレーム変わるため）。変わったら onChange を呼ぶ。

export const RULER = 8; // 上の、削除・倍速の帯の高さ
export const FOOT = 22; // 下の、時間の目盛りの高さ
export const CUE_BAND = 20; // 字幕の帯の高さ
export const DRAG_PX = 6; // これ以上ドラッグしたら、位置の指定ではなく、区間の選択とみなす
export const MIN_VIEW = 0.5; // 最大まで拡大したときの、表示する長さ（秒）
export const GAINS = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0] as const;

export type RegionKind = "keep" | "cut" | "speed";
/** 区間（開始秒, 終了秒, 種類）。Rust の snipsync_media::waveform::chunk_regions と同じ形。 */
export type Region = readonly [number, number, RegionKind];
/** 字幕の帯（開始秒, 終了秒, 色, 選んでいるか）。元の時刻。 */
export type CueBand = readonly [number, number, string, boolean];
export type Selection = readonly [number, number];
export type WaveKind = "empty" | "busy" | "error" | "ready";

/** 拡大したときの細かい波形（Rust の waveform_detail の結果）と、その範囲。 */
export interface Detail {
  start: number;
  end: number;
  values: Float32Array;
}

export class WaveformModel {
  kind: WaveKind = "empty";
  error = "";
  peaks: Float32Array | null = null;
  /** 全体でいちばん大きな音（波形の大きさの基準）。 */
  top = 1;
  regions: readonly Region[] = [];
  duration = 0;
  stale = false;
  selection: Selection | null = null;
  playhead: number | null = null;
  hoverX: number | null = null;
  cues: readonly CueBand[] = [];
  detail: Detail | null = null;
  /** 横幅（CSS ピクセル）。描画の側が、大きさが変わるたびに入れる。 */
  width = 1;
  height = 1;

  private vs = 0; // 表示している範囲の開始（秒）
  private vl: number | null = null; // 表示している範囲の長さ（null = 全体）
  private gainIndex = GAINS.indexOf(1.0);
  private userMoved = false; // 利用者が拡大・縮小・移動した（次に再生を始めるまで、再生位置を追いかけない）
  private autoScroll = false; // 再生位置を追いかけて動かしている最中（利用者の操作ではない）

  /** 描き直しが要る。base = 波形そのもの（下絵）も描き直すか（false なら、上に重ねる線・選択だけ）。 */
  onChange: (base: boolean) => void = () => {};
  /** 表示範囲・波形の大きさ・選んだ区間が変わった（拡大と手動区間の操作の欄を更新する）。 */
  onViewChange: () => void = () => {};

  // ── 状態 ──
  setEmpty(): void {
    this.kind = "empty";
    this.peaks = null;
    this.regions = [];
    this.cues = [];
    this.detail = null;
    this.resetView();
    this.onChange(true);
  }

  setBusy(): void {
    this.kind = "busy";
    this.onChange(true);
  }

  setError(message: string): void {
    this.kind = "error";
    this.error = message;
    this.onChange(true);
  }

  setData(peaks: Float32Array, regions: readonly Region[], duration: number): void {
    const same = this.kind === "ready" && Math.abs(duration - this.duration) < 0.5; // 同じ動画の再計算では、拡大を保つ
    this.kind = "ready";
    this.peaks = peaks;
    this.regions = regions;
    this.duration = duration;
    this.stale = false;
    this.detail = null;
    let top = 0;
    for (const p of peaks) if (p > top) top = p;
    this.top = top || 1;
    if (!same) this.resetView();
    this.onChange(true);
    this.onViewChange();
  }

  setCues(cues: readonly CueBand[]): void {
    this.cues = cues;
    this.onChange(true);
  }

  setStale(stale: boolean): void {
    if (this.kind === "ready" && stale !== this.stale) {
      this.stale = stale;
      this.onChange(true);
    }
  }

  setDetail(detail: Detail | null): void {
    this.detail = detail;
    this.onChange(true);
  }

  get hasData(): boolean {
    return this.kind === "ready";
  }

  // ── 表示範囲（拡大・縮小・移動） ──
  private resetView(): void {
    this.vs = 0;
    this.vl = null;
  }

  view(): [number, number] {
    const dur = this.duration;
    if (this.vl === null || dur <= 0 || this.vl >= dur) return [0, dur];
    const vs = Math.min(Math.max(0, this.vs), dur - this.vl);
    return [vs, vs + this.vl];
  }

  get zoomed(): boolean {
    return this.vl !== null && this.vl < this.duration;
  }

  get gain(): number {
    return GAINS[this.gainIndex] ?? 1;
  }

  get gainIndexValue(): number {
    return this.gainIndex;
  }

  get following(): boolean {
    return this.autoScroll;
  }

  viewFraction(): [number, number] {
    if (this.duration <= 0) return [0, 1];
    const [a, b] = this.view();
    return [a / this.duration, b / this.duration];
  }

  /** 表示する長さを factor 倍にする（0.5 = 2 倍に拡大）。anchor（秒）の画面上の位置は、動かさない。 */
  zoomTime(factor: number, anchor: number | null = null): void {
    if (this.kind !== "ready" || this.duration <= 0) return;
    const [a, b] = this.view();
    const length = b - a;
    const next = Math.min(this.duration, Math.max(Math.min(MIN_VIEW, this.duration), length * factor));
    if (next >= this.duration - 1e-6) {
      this.resetView();
    } else {
      const anc = anchor === null ? (a + b) / 2 : Math.min(Math.max(anchor, a), b);
      const rel = length > 0 ? (anc - a) / length : 0.5;
      this.vl = next;
      this.vs = Math.min(Math.max(0, anc - rel * next), this.duration - next);
    }
    this.changed();
  }

  zoomAll(): void {
    this.resetView();
    this.changed();
  }

  pan(seconds: number): void {
    if (this.zoomed && this.vl !== null) {
      this.vs = Math.min(Math.max(0, this.view()[0] + seconds), this.duration - this.vl);
      this.changed();
    }
  }

  /** 拡大しているとき、seconds が真ん中に来るように動かす。 */
  centerOn(seconds: number): void {
    if (this.zoomed && this.vl !== null) {
      this.vs = Math.min(Math.max(0, seconds - this.vl / 2), this.duration - this.vl);
      this.changed();
    }
  }

  zoomGain(step: number): void {
    const i = Math.min(Math.max(this.gainIndex + step, 0), GAINS.length - 1);
    if (i !== this.gainIndex) {
      this.gainIndex = i;
      this.changed(false);
    }
  }

  resetGain(): void {
    this.gainIndex = GAINS.indexOf(1.0);
    this.changed(false);
  }

  /** スクロールバーから: 表示の開始を、全体の first（0〜1）の位置へ。 */
  setViewFraction(first: number): void {
    if (!this.zoomed) return;
    const [a, b] = this.view();
    this.vs = Math.min(Math.max(0, first * this.duration), this.duration - (b - a));
    this.changed();
  }

  /** 表示が変わった。時間の方向の操作（拡大・縮小・移動）なら、再生位置の追いかけを、いったん止める。 */
  private changed(timeAxis = true): void {
    if (timeAxis && !this.autoScroll) this.userMoved = true;
    this.onChange(true);
    this.onViewChange();
  }

  /** 再生を始める（または、位置を指定して再生する）とき。再生位置を、また追いかけるようにする。 */
  resumeFollow(): void {
    this.userMoved = false;
  }

  /**
   * 再生中、拡大している波形を、再生位置に合わせて動かす。再生位置が表示範囲の真ん中に来たら、そこに固定して波形のほうを動かす。
   * 表示範囲の外にあるときは、真ん中に出す。利用者が拡大・縮小・移動を操作したときは、次に再生を始めるまで、何もしない。
   */
  follow(sourceSec: number | null): void {
    if (sourceSec === null || this.kind !== "ready" || !this.zoomed || this.userMoved || this.vl === null) return;
    const [a, b] = this.view();
    if (a <= sourceSec && sourceSec <= b && sourceSec < (a + b) / 2) return;
    const vs = Math.min(Math.max(0, sourceSec - this.vl / 2), this.duration - this.vl);
    if (Math.abs(vs - a) < 1e-9) return;
    // 1 ピクセルに満たない動きでは、描き直さない（動きが 1 ピクセルに届くまで、ためる）
    if (a <= sourceSec && sourceSec <= b && this.width > 1 && (Math.abs(vs - a) / (b - a)) * this.width < 1.0) return;
    this.vs = vs;
    this.autoScroll = true;
    try {
      this.changed();
    } finally {
      this.autoScroll = false;
    }
  }

  // ── 再生位置・選択・マウス ──
  setPlayhead(sourceSec: number | null): void {
    if (sourceSec !== this.playhead) {
      this.playhead = sourceSec;
      this.onChange(false);
    }
  }

  setSelection(sel: Selection | null): void {
    this.selection = sel;
    this.onChange(false);
    this.onViewChange(); // 手動区間の欄（選んだ範囲の表示・ボタン）も更新する
  }

  setHover(x: number | null): void {
    if (x !== this.hoverX) {
      this.hoverX = x;
      this.onChange(false);
    }
  }

  // ── 座標 ──
  xOf(t: number, w = this.width): number {
    const [a, b] = this.view();
    return b > a ? Math.trunc(((t - a) / (b - a)) * w) : 0;
  }

  timeAt(x: number): number {
    const [a, b] = this.view();
    const w = Math.max(this.width, 1);
    return Math.min(b, Math.max(a, a + (x / w) * (b - a)));
  }

  waveBounds(): [number, number] {
    const top = RULER + 12;
    const bottom = this.height - FOOT - (this.cues.length ? CUE_BAND + 4 : 0);
    return [top, Math.max(bottom, top + 20)];
  }

  cueBandY(): [number, number] {
    const y1 = this.height - FOOT;
    return [y1 - CUE_BAND - 2, y1 - 2];
  }

  kindAt(x: number): RegionKind | null {
    const t = this.timeAt(x);
    for (const [s, e, kind] of this.regions) if (s <= t && t < e) return kind;
    return null;
  }

  cueAt(x: number, y: number): number | null {
    if (!this.cues.length) return null;
    const [y0, y1] = this.cueBandY();
    if (!(y0 <= y && y <= y1)) return null;
    const t = this.timeAt(x);
    const i = this.cues.findIndex(([s, e]) => s <= t && t <= e);
    return i >= 0 ? i : null;
  }

  /**
   * 表示範囲の、横 1 ピクセルごとの波形の大きさ（全体の最大で割ったもの）。
   * 拡大していて、細かい波形（detail）がその位置を含めば、それを使う。無い位置は、全体の粗い波形から引く（Python 版 _visible_peaks）。
   */
  visiblePeaks(a: number, b: number, w: number): Float32Array {
    const out = new Float32Array(w);
    const peaks = this.peaks;
    if (!peaks || peaks.length === 0 || this.duration <= 0) return out;
    const n = peaks.length;
    const i0 = (a / this.duration) * n;
    const i1 = (b / this.duration) * n;
    const d = this.zoomed ? this.detail : null;
    const dSpan = d ? d.end - d.start : 0;
    for (let x = 0; x < w; x++) {
      if (d && dSpan > 0) {
        const t = a + ((x + 0.5) / w) * (b - a);
        if (t >= d.start && t < d.end) {
          const j = Math.min(d.values.length - 1, Math.trunc(((t - d.start) / dSpan) * d.values.length));
          out[x] = (d.values[j] ?? 0) / this.top;
          continue;
        }
      }
      const idx = Math.min(n - 1, Math.trunc(i0 + ((x + 0.5) / w) * (i1 - i0)));
      out[x] = (peaks[idx] ?? 0) / this.top;
    }
    return out;
  }
}
