// 波形（カットマップ）の Canvas。Python 版 gui/widgets/waveform.py の Waveform の、入力と描画の部分。
// 描き直しは requestAnimationFrame で 1 フレームに 1 回だけ。下絵（波形・区間・字幕の帯・目盛り）は、表示が変わったときだけ
// 描き直し、ふだんは下絵を写して、その上に選択・マウスの位置・再生位置だけを描く（再生中でも 60fps を保つため）。
import { useEffect, useRef } from "react";
import { commands } from "../backend/commands";
import { t } from "../i18n";
import { perf } from "../perf";
import { openMedia, selectCue, setReviewTab } from "../state/actions";
import { clickRow } from "../state/review";
import { appStore, currentDoc, useApp, type AppState } from "../state/app";
import { playback } from "../state/playback";
import { readTheme, type Theme } from "../styles/theme";
import { DRAG_PX, type CueBand } from "../waveform/model";
import { paintBase, paintOverlay, type Tr } from "../waveform/render";
import { useWaveView, wave } from "../waveform/shared";

function cueBands(s: AppState, th: Theme): CueBand[] {
  const doc = currentDoc(s);
  if (!doc) return [];
  return doc.cues.map((c, i) => [
    c.sourceStart,
    c.sourceEnd,
    c.speaker === null ? th.dust : (th.speakers[c.speaker % th.speakers.length] ?? th.dust),
    s.selectedCues.includes(i),
  ]);
}

/** 波形の字幕の帯を押した（Python 版 ReviewPanel.select_row: 字幕のタブへ移り、その行を選ぶ）。 */
function cueClicked(i: number): void {
  if (!currentDoc(appStore.get())?.review) {
    selectCue(i);
    return;
  }
  setReviewTab("edit");
  clickRow(i);
}

export function Waveform() {
  const boxRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const lang = useApp((s) => s.lang);
  const doc = useApp(currentDoc);
  const cues = useApp((s) => currentDoc(s)?.cues);
  const selectedCues = useApp((s) => s.selectedCues);
  const viewTick = useWaveView();

  // 描画の仕組み（部品の寿命のあいだ 1 つ）
  const painter = useRef<{
    theme: Theme;
    tr: Tr;
    base: HTMLCanvasElement;
    baseDirty: boolean;
    raf: number;
    schedule: (base: boolean) => void;
  } | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    const box = boxRef.current;
    if (!canvas || !box) return;
    const p = {
      theme: readTheme(),
      tr: ((key: string, ...args: (string | number)[]) => t(lang, key, ...args)) as Tr,
      base: document.createElement("canvas"),
      baseDirty: true,
      raf: 0,
      schedule: (base: boolean) => {
        if (base) p.baseDirty = true;
        if (!p.raf) p.raf = requestAnimationFrame(frame);
      },
    };
    painter.current = p;

    function frame() {
      p.raf = 0;
      if (!canvas) return;
      const t0 = performance.now();
      const dpr = window.devicePixelRatio || 1;
      const w = wave.width;
      const h = wave.height;
      const drewBase = p.baseDirty;
      if (p.baseDirty) {
        const bctx = p.base.getContext("2d");
        if (!bctx) return;
        bctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        paintBase(bctx, wave, p.theme, p.tr, w, h);
        p.baseDirty = false;
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.drawImage(p.base, 0, 0);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      paintOverlay(ctx, wave, p.theme, p.tr, w, h);
      perf.record(performance.now() - t0, drewBase);
    }

    wave.onChange = (base) => p.schedule(base);

    const ro = new ResizeObserver(() => {
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(1, box.clientWidth);
      const h = Math.max(1, box.clientHeight);
      wave.width = w;
      wave.height = h;
      for (const c of [canvas, p.base]) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      canvas.style.width = `${w}px`;
      canvas.style.height = `${h}px`;
      p.schedule(true);
      requestDetail();
    });
    ro.observe(box);
    // 書体を読み終えたら、文字（目盛り・案内）を描き直す
    void document.fonts.ready.then(() => p.schedule(true));

    // ホイール（既定のスクロールを止めるので、passive にしない）
    const onWheel = (e: WheelEvent) => {
      if (wave.kind !== "ready" || wave.duration <= 0) return;
      e.preventDefault();
      const up = e.deltaY < 0;
      if (e.ctrlKey) wave.zoomGain(up ? 1 : -1); // Ctrl: 波形の大きさ
      else if (e.shiftKey) {
        const [a, b] = wave.view(); // Shift: 左右へ
        wave.pan((b - a) * 0.15 * (up ? -1 : 1));
      } else {
        const rect = canvas.getBoundingClientRect(); // ホイール: 時間の拡大・縮小（カーソルの位置が動かない）
        wave.zoomTime(up ? 0.8 : 1.25, wave.timeAt(e.clientX - rect.left));
      }
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      ro.disconnect();
      canvas.removeEventListener("wheel", onWheel);
      cancelAnimationFrame(p.raf);
      wave.onChange = () => {};
      painter.current = null;
    };
    // 言語は下の効果で差し替える（ここで作り直すと、Canvas の大きさの監視まで作り直すため）
  }, []);

  // 言語の切り替え: 波形の中の文字（空・計算中の案内、古いの札）を描き直す
  useEffect(() => {
    const p = painter.current;
    if (!p) return;
    p.tr = ((key: string, ...args: (string | number)[]) => t(lang, key, ...args)) as Tr;
    p.schedule(true);
  }, [lang]);

  // いま見ているファイルの波形を、描画の側へ渡す
  const waveState = doc?.wave;
  useEffect(() => {
    if (!waveState) wave.setEmpty();
    else if (waveState.kind === "busy") wave.setBusy();
    else if (waveState.kind === "error") wave.setError(waveState.message);
    else if (waveState.kind === "ready") {
      const d = waveState.data;
      wave.setData(d.peaks, d.regions, d.duration);
    } else wave.setEmpty();
  }, [waveState]);

  useEffect(() => {
    const p = painter.current;
    if (p) wave.setCues(cueBands(appStore.get(), p.theme));
  }, [cues, selectedCues]);

  // 拡大したら、その範囲の細かい波形を Rust から取り寄せる
  pathRef.current = doc?.path ?? null;
  useEffect(requestDetail, [viewTick, doc?.path]);

  // ── マウス ──
  const press = useRef<{ x: number; dragging: boolean } | null>(null);
  const xy = (e: React.PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    return [Math.trunc(e.clientX - r.left), Math.trunc(e.clientY - r.top)] as const;
  };

  return (
    <div className="wave-box" ref={boxRef}>
      <canvas
        ref={canvasRef}
        className={`wave-canvas ${!waveState || waveState.kind === "ready" ? "clickable" : ""}`}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          const [x] = xy(e);
          press.current = { x, dragging: false };
          e.currentTarget.setPointerCapture(e.pointerId);
          if (wave.kind === "empty") void openMedia();
        }}
        onPointerMove={(e) => {
          const [x] = xy(e);
          const pr = press.current;
          if (pr && e.buttons & 1 && wave.kind === "ready" && wave.duration > 0) {
            if (pr.dragging || Math.abs(x - pr.x) >= DRAG_PX) {
              pr.dragging = true;
              const [a, b] = [wave.timeAt(pr.x), wave.timeAt(x)].sort((m, n) => m - n) as [number, number];
              wave.setSelection([a, b]);
            }
            return;
          }
          if (wave.kind === "ready") wave.setHover(x);
        }}
        onPointerLeave={() => wave.setHover(null)}
        onPointerUp={(e) => {
          const pr = press.current;
          press.current = null;
          if (e.button !== 0 || !pr || wave.kind !== "ready") return;
          if (pr.dragging) {
            // 選んだ区間は、ドラッグ中に入れてある。0.2 秒より短ければ外す（Python 版 WorkPanel._on_select）
            const sel = wave.selection;
            if (sel && sel[1] - sel[0] < 0.2) wave.setSelection(null);
            return;
          }
          if (wave.duration <= 0) return;
          const [x, y] = xy(e);
          const cue = wave.cueAt(x, y);
          if (cue !== null) cueClicked(cue);
          else playback.seekSource(wave.timeAt(x));
        }}
      />
    </div>
  );
}

// 細かい波形の取り寄せ（1 度に 1 つ。取り寄せ中に範囲が変われば、終わってからもう 1 度）。窓に波形は 1 つなので、状態もここに 1 つ。
const pathRef: { current: string | null } = { current: null };
const fetching = { busy: false, again: false };

function requestDetail(): void {
  const path = pathRef.current;
  if (!path || !wave.zoomed || wave.kind !== "ready") return;
  if (fetching.busy) {
    fetching.again = true;
    return;
  }
  fetching.busy = true;
  const [a, b] = wave.view();
  const bins = Math.max(1, Math.round(wave.width));
  commands
    .waveformDetail(path, a, b, bins)
    .then((v) => {
      // 取り寄せているあいだに、別のファイルへ切り替えていたら捨てる
      if (v && v.length && pathRef.current === path) wave.setDetail({ start: a, end: b, values: Float32Array.from(v) });
    })
    .catch((e: unknown) => console.warn("[SnipSync] waveform_detail:", e))
    .finally(() => {
      fetching.busy = false;
      if (fetching.again) {
        fetching.again = false;
        requestDetail();
      }
    });
}
