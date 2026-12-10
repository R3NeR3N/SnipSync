// 波形の描画（Python 版 gui/widgets/waveform.py の paintEvent 以下）。
// 下絵（波形・区間・字幕の帯・目盛り）は、表示が変わったときだけ描き直す。上に重ねるもの（選択・マウスの位置・再生位置）は毎回描く。
import { blend } from "../styles/color";
import type { Theme } from "../styles/theme";
import { fmtTimeStep, niceStepFine } from "./fmt";
import { FOOT, RULER, type RegionKind, type WaveformModel } from "./model";

type Ctx = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;
export type Tr = (key: string, ...args: (string | number)[]) => string;

const KINDS: readonly RegionKind[] = ["keep", "cut", "speed"];

function font(size: number, family: string, bold = false): string {
  return `${bold ? "bold " : ""}${size}px ${family}`;
}

function roundRect(ctx: Ctx, x: number, y: number, w: number, h: number, r: number): void {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

function vline(ctx: Ctx, x: number, y0: number, y1: number, color: string, width = 1): void {
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.beginPath();
  const cx = width % 2 === 1 ? Math.round(x) + 0.5 : Math.round(x);
  ctx.moveTo(cx, y0);
  ctx.lineTo(cx, y1);
  ctx.stroke();
}

/** 下絵。w・h は CSS ピクセル（ctx は devicePixelRatio に合わせて拡大してある）。 */
export function paintBase(ctx: Ctx, m: WaveformModel, th: Theme, tr: Tr, w: number, h: number): void {
  ctx.fillStyle = th.well;
  ctx.fillRect(0, 0, w, h);
  if (m.kind === "ready" && m.peaks && m.duration > 0) {
    paintWave(ctx, m, th, w, h);
    if (m.stale) chip(ctx, th, w / 2, h / 2, tr("map_stale"), th.pencil);
    return;
  }
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  if (m.kind === "empty") {
    ctx.setLineDash([3, 3]);
    ctx.strokeStyle = th.edge;
    ctx.lineWidth = 1;
    roundRect(ctx, 6.5, 6.5, w - 13, h - 13, th.rControl);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.font = font(th.sizeTitle, th.fontUi, true);
    ctx.fillStyle = th.chalk;
    ctx.fillText(tr("map_empty_1"), w / 2, h / 2 - 16);
    ctx.font = font(th.sizeCaption, th.fontUi);
    ctx.fillStyle = th.dust;
    ctx.fillText(tr("map_empty_2"), w / 2, h / 2 + 13);
  } else if (m.kind === "busy") {
    ctx.font = font(th.sizeBody, th.fontUi);
    ctx.fillStyle = th.chalk;
    ctx.fillText(tr("map_busy"), w / 2, h / 2);
  } else if (m.kind === "error") {
    ctx.font = font(th.sizeBody, th.fontUi);
    ctx.fillStyle = th.cut;
    wrapCentered(ctx, tr("map_error", m.error), w / 2, h / 2, w - 40, th.sizeBody + 6);
  }
}

function wrapCentered(ctx: Ctx, text: string, cx: number, cy: number, maxW: number, lineH: number): void {
  const lines: string[] = [];
  let cur = "";
  for (const ch of text) {
    if (ch === "\n" || ctx.measureText(cur + ch).width > maxW) {
      lines.push(cur);
      cur = ch === "\n" ? "" : ch;
    } else cur += ch;
  }
  lines.push(cur);
  const y0 = cy - ((lines.length - 1) * lineH) / 2;
  lines.forEach((l, i) => ctx.fillText(l, cx, y0 + i * lineH));
}

function paintWave(ctx: Ctx, m: WaveformModel, th: Theme, w: number, h: number): void {
  const [top, bottom] = m.waveBounds();
  const mid = (top + bottom) / 2;
  const room = mid - top;
  const [va, vb] = m.view();
  const span = vb - va;
  const waveColor: Record<RegionKind, string> = { keep: th.keep, cut: th.cutWave, speed: th.speed };
  const barColor: Record<RegionKind, string> = { keep: th.keepBar, cut: th.cut, speed: th.speed };
  const kinds = new Uint8Array(w); // 0 = 残る, 1 = 削除, 2 = 倍速
  for (const [s, e, kind] of m.regions) {
    if (e < va || s > vb) continue;
    const x0 = Math.max(0, m.xOf(s, w));
    const x1 = Math.min(w, Math.max(m.xOf(e, w), x0 + 1));
    ctx.fillStyle = barColor[kind];
    ctx.fillRect(x0, 0, x1 - x0, RULER);
    kinds.fill(KINDS.indexOf(kind), x0, x1);
  }
  const peaks = m.visiblePeaks(va, vb, w);
  const halves = new Float32Array(w);
  for (let x = 0; x < w; x++) halves[x] = Math.min(room, Math.max(1, (peaks[x] ?? 0) * m.gain * room));
  ctx.strokeStyle = th.edge;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, Math.round(mid) + 0.5);
  ctx.lineTo(w, Math.round(mid) + 0.5);
  ctx.stroke();
  // 同じ種類が続く範囲ごとに、上の縁と下の縁でできた多角形を塗る
  let s = 0;
  while (s < w) {
    const k = kinds[s] ?? 0;
    let e = s + 1;
    while (e < w && kinds[e] === k) e++;
    ctx.beginPath();
    for (let x = s; x < e; x++) ctx.lineTo(x, mid - (halves[x] ?? 0));
    for (let x = e - 1; x >= s; x--) ctx.lineTo(x, mid + (halves[x] ?? 0));
    ctx.closePath();
    ctx.fillStyle = waveColor[KINDS[k] ?? "keep"];
    ctx.fill();
    s = e;
  }
  if (m.cues.length) paintCues(ctx, m, th, w);
  // 時間の目盛り
  const step = niceStepFine(span, w);
  const base = h - FOOT;
  ctx.font = font(th.sizeCaption - 1, th.fontMono);
  ctx.fillStyle = th.dust;
  ctx.textAlign = "left";
  ctx.textBaseline = "alphabetic";
  let t = Math.floor(va / step) * step;
  if (t < va) t += step;
  while (t <= vb) {
    const x = m.xOf(t, w);
    vline(ctx, x, base + 1, base + 6, th.dust);
    if (x < w - 36) ctx.fillText(fmtTimeStep(t, step), x + 4, base + 17);
    t += step;
  }
}

function paintCues(ctx: Ctx, m: WaveformModel, th: Theme, w: number): void {
  const [y0, y1] = m.cueBandY();
  const [va, vb] = m.view();
  for (const [s, e, color, selected] of m.cues) {
    if (e < va || s > vb) continue;
    const x0 = Math.max(0, m.xOf(s, w));
    const x1 = Math.min(w, Math.max(m.xOf(e, w), x0 + 2));
    ctx.fillStyle = blend(color, th.well, selected ? 0.55 : 0.28);
    ctx.strokeStyle = selected ? th.pencil : color;
    ctx.lineWidth = 1;
    roundRect(ctx, x0 + 0.5, y0 + 0.5, x1 - x0 - 1, y1 - y0, 3);
    ctx.fill();
    ctx.stroke();
  }
}

function chip(ctx: Ctx, th: Theme, x: number, y: number, text: string, color: string): void {
  ctx.font = font(th.sizeBody, th.fontUi, true);
  const tw = ctx.measureText(text).width;
  roundRect(ctx, x - tw / 2 - 12, y - 14, tw + 24, 28, 6);
  ctx.fillStyle = th.panel;
  ctx.fill();
  ctx.strokeStyle = th.edge;
  ctx.lineWidth = 1;
  ctx.stroke();
  ctx.fillStyle = color;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(text, x, y);
}

/** 上に重ねるもの: 選んだ区間・マウスの位置と時刻・再生位置。 */
export function paintOverlay(ctx: Ctx, m: WaveformModel, th: Theme, tr: Tr, w: number, h: number): void {
  if (m.kind !== "ready") return;
  const [a, b] = m.view();
  const bottom = h - FOOT;
  const sel = m.selection;
  if (sel && !(sel[1] < a || sel[0] > b)) {
    const x0 = Math.max(0, m.xOf(sel[0], w));
    const x1 = Math.min(w, Math.max(m.xOf(sel[1], w), x0 + 1));
    ctx.globalAlpha = 60 / 255;
    ctx.fillStyle = th.pencil;
    ctx.fillRect(x0, 0, x1 - x0, bottom + 6);
    ctx.globalAlpha = 1;
    vline(ctx, x0, 0, bottom + 6, th.pencil);
    vline(ctx, x1, 0, bottom + 6, th.pencil);
  }
  const hx = m.hoverX;
  if (hx !== null && hx >= 0 && hx < w) {
    vline(ctx, hx, 0, bottom + 6, th.pencil);
    const kind = m.kindAt(hx);
    let label = fmtTimeStep(m.timeAt(hx), b - a < 60 ? 0.1 : 1);
    if (kind) label += "  " + tr(`hover_${kind}`);
    ctx.font = font(th.sizeCaption, th.fontMono);
    const tw = ctx.measureText(label).width;
    const tx = hx < w - tw - 24 ? hx + 8 : hx - tw - 20;
    roundRect(ctx, tx - 5 + 0.5, RULER + 4 + 0.5, tw + 10, 20, 4);
    ctx.fillStyle = th.panel;
    ctx.fill();
    ctx.strokeStyle = th.edge;
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.fillStyle = kind === "cut" ? th.cut : kind === "speed" ? th.speed : th.chalk;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(label, tx + tw / 2, RULER + 14.5);
  }
  const ph = m.playhead;
  if (ph !== null && a <= ph && ph <= b) {
    const x = Math.min(w - 1, Math.max(0, m.xOf(ph, w)));
    vline(ctx, x, 0, bottom + 6, th.chalk, 2);
  }
}
