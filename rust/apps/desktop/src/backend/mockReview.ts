// 偽物のモード（ブラウザーで開いたとき）の、字幕の確認・編集と再生のコマンド。画面の確認（スクリーンショット）用の、
// 簡単な作り。本物の編集の結果は Rust（snipsync-core の CueEditor）が出し、正解データのテストで確かめている。
import { chunksFromRegions, CUT_SPEED, editedToSource, sourceToEdited } from "./sampleReview";
import type {
  ChunkRow,
  CueView,
  EditOp,
  ManualRow,
  OpOutcome,
  PlayerAction,
  PlayerStatus,
  ReviewInput,
  ReviewView,
  SaveOutcome,
  SaveRequest,
  SpeakerPlan,
  ViewOpts,
} from "./review";

interface Item {
  start: number;
  end: number;
  text: string;
  speaker: number | null;
  orig: { text: string; speaker: number | null; start: number; end: number };
}

interface Snapshot {
  items: Item[];
  names: Map<number, string>;
  manual: ManualRow[];
  cuts: [number, number][];
}

interface Doc extends Snapshot {
  input: ReviewInput;
  undo: Snapshot[];
  redo: Snapshot[];
  lastKey: number | null;
  dirty: boolean;
  pending: boolean;
  dest: string[];
  stem: string;
  /** 保存のあとに、タイムラインの書き直しを頼まれているか（Rust の ReviewDoc.rewrite）。 */
  rewrite?: boolean;
}

const docs = new Map<string, Doc>();

function snap(d: Snapshot): Snapshot {
  return { items: d.items.map((i) => ({ ...i })), names: new Map(d.names), manual: [...d.manual], cuts: [...d.cuts] };
}

function push(d: Doc, key: number | null = null): void {
  if (key !== null && key === d.lastKey) return; // 打ち続けた分は 1 回にまとめる
  d.undo.push(snap(d));
  d.redo = [];
  d.lastKey = key;
  d.dirty = true;
}

function chunks(d: Doc): ChunkRow[] {
  const base = d.input.chunks ?? [];
  const tb = d.input.chunksTb ?? 30;
  if (!d.manual.length) return [...base];
  // 手動の区間を、元の区間に重ねる（簡単な作り: 区間の境目で分け、手動の区間の中は、その種類にする）
  const cuts = new Set<number>([...base.flatMap(([s, e]) => [s, e]), ...d.manual.flatMap(([a, b]) => [Math.round(a * tb), Math.round(b * tb)])]);
  const edges = [...cuts].sort((a, b) => a - b);
  const out: ChunkRow[] = [];
  for (let k = 0; k + 1 < edges.length; k++) {
    const s = edges[k] as number;
    const e = edges[k + 1] as number;
    const mid = (s + e) / 2 / tb;
    const man = d.manual.find(([a, b]) => a <= mid && mid < b);
    const orig = base.find(([bs, be]) => bs <= s && e <= be);
    if (!orig) continue;
    const speed = man ? (man[2] === "cut" ? CUT_SPEED : orig[2] >= CUT_SPEED ? CUT_SPEED : man[3]) : orig[2];
    out.push([s, e, speed]);
  }
  return out;
}

function view(d: Doc): ReviewView {
  const tb = d.input.chunksTb ?? 30;
  const ch = chunks(d);
  const cues: CueView[] = d.items.map((it) => ({
    start: it.start,
    end: it.end,
    sourceStart: ch.length ? editedToSource(ch, tb, it.start) : it.start,
    sourceEnd: ch.length ? editedToSource(ch, tb, it.end) : it.end,
    text: it.text,
    speaker: it.speaker,
    changed: it.text !== it.orig.text || it.speaker !== it.orig.speaker || it.start !== it.orig.start || it.end !== it.orig.end,
  }));
  const speakers = [...new Set(d.items.flatMap((i) => (i.speaker === null ? [] : [i.speaker])))].sort((a, b) => a - b);
  const stats = speakers
    .map((sp) => {
      const mine = d.items.map((it, i) => [it, i] as const).filter(([it]) => it.speaker === sp);
      const longest = mine.reduce((a, b) => (b[0].end - b[0].start > a[0].end - a[0].start ? b : a));
      return { speaker: sp, seconds: mine.reduce((acc, [it]) => acc + it.end - it.start, 0), cues: mine.length, longest: longest[1] };
    })
    .sort((a, b) => b.seconds - a.seconds);
  const regions = ch.map(([s, e, sp]) => [s / tb, e / tb, sp >= CUT_SPEED ? "cut" : sp !== 1 ? "speed" : "keep"] as [number, number, "keep" | "cut" | "speed"]);
  return {
    cues,
    names: [...d.names.entries()].sort((a, b) => a[0] - b[0]),
    speakers,
    stats,
    canUndo: d.undo.length > 0,
    canRedo: d.redo.length > 0,
    unsaved: d.dirty || (d.pending && d.items.length > 0),
    pending: d.pending,
    cuts: [...d.cuts],
    canCut: ch.length > 0 && d.input.export !== "media",
    manual: [...d.manual],
    chunks: ch,
    tb,
    regions,
    dest: d.dest,
    stem: d.stem,
    source: d.input.source,
  };
}

const outcome = (ok: boolean, more: Partial<OpOutcome> = {}): OpOutcome => ({
  ok,
  history: null,
  reason: null,
  retimed: false,
  dropped: 0,
  replaced: 0,
  ...more,
});

function apply(d: Doc, o: EditOp): OpOutcome {
  const it = (i: number) => d.items[i] as Item;
  switch (o.op) {
    case "set_text":
      if (it(o.index).text === o.text) return outcome(false);
      push(d, o.index);
      it(o.index).text = o.text;
      return outcome(true);
    case "end_typing":
      d.lastKey = null;
      return outcome(false);
    case "set_speaker":
    case "set_speakers": {
      const idx = o.op === "set_speaker" ? [o.index] : o.indices;
      if (idx.every((i) => it(i).speaker === o.speaker)) return outcome(false);
      push(d);
      for (const i of idx) it(i).speaker = o.speaker;
      return outcome(true);
    }
    case "rename_speaker":
      if ((d.names.get(o.speaker) ?? "") === o.name.trim()) return outcome(false);
      push(d);
      if (o.name.trim()) d.names.set(o.speaker, o.name.trim());
      else d.names.delete(o.speaker);
      return outcome(true);
    case "revert": {
      const x = it(o.index);
      push(d);
      Object.assign(x, { text: x.orig.text, speaker: x.orig.speaker, start: x.orig.start, end: x.orig.end });
      return outcome(true);
    }
    case "split": {
      const x = it(o.index);
      const chars = [...x.text];
      if (o.offset <= 0 || o.offset >= chars.length) return outcome(false);
      push(d);
      const mid = x.start + ((x.end - x.start) * o.offset) / chars.length;
      const a = chars.slice(0, o.offset).join("").trim();
      const b = chars.slice(o.offset).join("").trim();
      d.items.splice(o.index, 1, { ...x, text: a, end: mid }, { ...x, text: b, start: mid });
      return outcome(true);
    }
    case "merge_next": {
      if (o.index < 0 || o.index + 1 >= d.items.length) return outcome(false);
      push(d);
      const a = it(o.index);
      const b = it(o.index + 1);
      d.items.splice(o.index, 2, { ...a, text: a.text + b.text, end: b.end });
      return outcome(true);
    }
    case "merge_runs": {
      const idx = [...new Set(o.indices)].sort((a, b) => a - b);
      const runs: number[][] = [];
      for (const i of idx) {
        const last = runs[runs.length - 1];
        if (last && last[last.length - 1] === i - 1) last.push(i);
        else runs.push([i]);
      }
      const merging = runs.filter((r) => r.length > 1);
      if (!merging.length) return outcome(false);
      push(d);
      for (const r of [...merging].reverse()) {
        const first = it(r[0] as number);
        const last = it(r[r.length - 1] as number);
        const textAll = r.map((i) => it(i).text).join("");
        d.items.splice(r[0] as number, r.length, { ...first, text: textAll, end: last.end });
      }
      return outcome(true);
    }
    case "delete_many":
    case "delete_cut": {
      const idx = [...new Set(o.indices)].filter((i) => i >= 0 && i < d.items.length).sort((a, b) => b - a);
      if (!idx.length) return outcome(false);
      push(d);
      const v = view(d);
      if (o.op === "delete_cut" && v.canCut) {
        for (const i of [...idx].reverse()) {
          const c = v.cues[i] as CueView;
          d.cuts.push([Math.max(0, c.sourceStart - o.margin), c.sourceEnd + o.margin]);
        }
      }
      for (const i of idx) d.items.splice(i, 1);
      return outcome(true);
    }
    case "merge_speakers":
      push(d);
      for (const x of d.items) if (x.speaker !== null && o.sources.includes(x.speaker)) x.speaker = o.target;
      return outcome(true);
    case "renumber_speakers": {
      const order = view(d).stats.map((s) => s.speaker);
      if (order.every((sp, i) => sp === i)) return outcome(false);
      push(d);
      for (const x of d.items) if (x.speaker !== null) x.speaker = order.indexOf(x.speaker);
      return outcome(true);
    }
    case "reassign":
      push(d);
      for (const [i, sp] of o.mapping) it(i).speaker = sp;
      return outcome(true);
    case "apply_plan": {
      const plan = speakerPlan(d, o.kind, o.value);
      if (!plan.mapping.length) return outcome(false);
      return apply(d, { op: "reassign", mapping: plan.mapping });
    }
    case "replace": {
      if (!o.find) return outcome(false);
      const targets = o.indices ?? d.items.map((_, i) => i);
      const re = new RegExp(o.find.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), o.match_case ? "g" : "gi");
      const changes = targets.filter((i) => re.test(it(i).text) && ((re.lastIndex = 0), true));
      if (!changes.length) return outcome(false);
      push(d);
      for (const i of changes) it(i).text = it(i).text.replace(re, o.replace);
      return outcome(true, { replaced: changes.length });
    }
    case "undo": {
      const prev = d.undo.pop();
      if (!prev) return outcome(false);
      const manualChanged = prev.manual.join() !== d.manual.join();
      d.redo.push(snap(d));
      Object.assign(d, snap(prev));
      d.lastKey = null;
      d.dirty = true;
      return outcome(true, { history: manualChanged ? "manual" : "subs", retimed: manualChanged });
    }
    case "redo": {
      const next = d.redo.pop();
      if (!next) return outcome(false);
      const manualChanged = next.manual.join() !== d.manual.join();
      d.undo.push(snap(d));
      Object.assign(d, snap(next));
      return outcome(true, { history: manualChanged ? "manual" : "subs", retimed: manualChanged });
    }
    case "set_manual": {
      const edits = [...o.edits].sort((a, b) => a[0] - b[0]);
      if (edits.join() === d.manual.join()) return outcome(false);
      if (d.input.export === "media") return outcome(true, { reason: "ed_manual_media" });
      const redo = d.redo;
      push(d);
      d.redo = redo.length ? [] : d.redo;
      d.manual = edits;
      return outcome(true, { retimed: true });
    }
  }
}

function speakerPlan(d: Doc, kind: "small" | "sandwiched", value: number): SpeakerPlan {
  const v = view(d);
  const top = v.stats[0]?.speaker ?? null;
  const mapping: [number, number | null][] = [];
  if (kind === "small") {
    const small = new Set(v.stats.filter((s) => s.seconds < value).map((s) => s.speaker));
    d.items.forEach((x, i) => {
      if (x.speaker !== null && small.has(x.speaker) && top !== null && x.speaker !== top) mapping.push([i, top]);
    });
  } else {
    d.items.forEach((x, i) => {
      const a = d.items[i - 1];
      const b = d.items[i + 1];
      if (a && b && a.speaker === b.speaker && x.speaker !== a.speaker && [...x.text].length <= value) mapping.push([i, a.speaker]);
    });
  }
  const after = new Set(d.items.map((x, i) => mapping.find((m) => m[0] === i)?.[1] ?? x.speaker).filter((s) => s !== null)).size;
  return { before: v.speakers.length, after, mapping };
}

function render(d: Doc, fmt: string, opts: ViewOpts): string {
  const name = (sp: number | null) => (sp === null ? "" : (d.names.get(sp) ?? `Speaker ${sp + 1}`));
  const ts = (t: number) => {
    const ms = Math.round(t * 1000);
    const p = (n: number, w = 2) => String(n).padStart(w, "0");
    return `${p(Math.floor(ms / 3600000))}:${p(Math.floor(ms / 60000) % 60)}:${p(Math.floor(ms / 1000) % 60)},${p(ms % 1000, 3)}`;
  };
  if (fmt === "srt") {
    return d.items
      .map((x, i) => `${i + 1}\n${ts(x.start)} --> ${ts(x.end)}\n${opts.speakerNames && x.speaker !== null ? `${name(x.speaker)}: ` : ""}${x.text}\n`)
      .join("\n");
  }
  const lines = d.items.map(
    (x) => `${opts.timestamps ? `[${ts(x.start).slice(0, 8)}] ` : ""}${opts.speakerNames && x.speaker !== null ? `${name(x.speaker)}: ` : ""}${x.text}`,
  );
  return fmt === "md" ? `# ${d.stem}\n\n${lines.join("\n\n")}\n` : `${lines.join("\n")}\n`;
}

function load(id: string, input: ReviewInput): ReviewView | null {
  if (!input.cues.length) return null;
  const items = input.cues.map((c) => ({ ...c, orig: { ...c } }));
  const pending = !!input.pendingPaths && !input.stopped;
  const dest = pending && input.pendingPaths ? [input.pendingPaths.srt.split(/[\\/]/).pop() ?? ""] : [];
  const d: Doc = {
    input,
    items,
    names: new Map(),
    manual: [...(input.manual ?? [])],
    cuts: [],
    undo: [],
    redo: [],
    lastKey: null,
    dirty: false,
    pending,
    dest,
    stem: input.title,
  };
  docs.set(id, d);
  return view(d);
}

function save(d: Doc, req: SaveRequest): SaveOutcome {
  if (req.path) {
    const name = req.path.split(/[\\/]/).pop() ?? req.path;
    d.dest = [name];
    d.stem = name.replace(/\.[^.]+$/, "");
  }
  if (!d.dest.length) return { kind: "needsPath", suggested: `${d.stem || "subtitles"}.srt` };
  if (d.cuts.length && !req.confirmCuts) {
    const saved = d.cuts.reduce((acc, [a, b]) => acc + b - a, 0);
    return { kind: "confirm", count: d.cuts.length, saved, name: `${d.stem}.fcpxml`, overwrite: !req.path };
  }
  const cutsApplied = d.cuts.length > 0;
  if (cutsApplied) {
    d.manual = [...d.manual, ...d.cuts.map(([a, b]) => [a, b, "cut", 8] as ManualRow)].sort((a, b) => a[0] - b[0]);
    d.cuts = [];
    d.undo = [];
    d.redo = [];
  }
  d.dirty = false;
  d.pending = false;
  const first = d.items[0]?.start ?? 0;
  d.rewrite = cutsApplied || d.manual.length > 0;
  return {
    kind: "saved",
    written: d.dest,
    placement: [`00:00:${String(Math.floor(first)).padStart(2, "0")}:00`, first],
    needsRewrite: d.rewrite,
    sessionError: null,
    cutsApplied,
  };
}

// ── 再生（時計で位置を進めるだけ。音は出さない） ─────────────────────────────────────

const player = { loaded: false, playing: false, rate: 1, pos: 0, t0: 0, chunks: [] as ChunkRow[], tb: 30 };

function duration(): number {
  return sourceToEdited(player.chunks, player.tb, player.chunks.length ? (player.chunks[player.chunks.length - 1] as ChunkRow)[1] / player.tb : 0);
}

function position(): number {
  if (!player.playing) return player.pos;
  const p = player.pos + ((performance.now() - player.t0) / 1000) * player.rate;
  if (p >= duration()) {
    player.playing = false;
    player.pos = duration();
    return player.pos;
  }
  return p;
}

function setPos(p: number): void {
  player.pos = Math.max(0, Math.min(duration(), p));
  player.t0 = performance.now();
}

function cutPoints(): number[] {
  return player.chunks.filter(([, , sp]) => sp >= CUT_SPEED).map(([s]) => sourceToEdited(player.chunks, player.tb, s / player.tb));
}

function status(): PlayerStatus {
  const pos = position();
  return {
    available: true,
    loaded: player.loaded,
    playing: player.playing,
    rate: player.rate,
    position: pos,
    sourcePosition: player.loaded ? editedToSource(player.chunks, player.tb, pos) : 0,
    duration: player.loaded ? duration() : 0,
  };
}

function act(a: PlayerAction): PlayerStatus {
  const pos = position();
  const play = () => {
    if (pos >= duration()) setPos(0);
    else setPos(position());
    player.playing = true;
  };
  switch (a.action) {
    case "toggle":
      if (player.playing) {
        setPos(pos);
        player.playing = false;
      } else play();
      break;
    case "play":
      if (!player.playing) play();
      break;
    case "pause":
      setPos(pos);
      player.playing = false;
      break;
    case "next_cut":
      setPos(cutPoints().find((t) => t > pos + 0.05) ?? duration());
      break;
    case "prev_cut":
      setPos([...cutPoints()].reverse().find((t) => t < pos - 0.6) ?? 0);
      break;
    case "seek":
      setPos(a.sec);
      break;
    case "seek_source":
      setPos(sourceToEdited(player.chunks, player.tb, a.sec));
      break;
    case "play_source":
      setPos(sourceToEdited(player.chunks, player.tb, a.sec));
      player.playing = true;
      break;
    case "play_edited":
      setPos(a.sec);
      player.playing = true;
      break;
  }
  return status();
}

/** 偽物のバックエンドの、字幕と再生のコマンド。知らないコマンドなら undefined。 */
export function handleReview(cmd: string, args: Record<string, unknown>): unknown {
  const id = String(args.id ?? "");
  const d = docs.get(id);
  switch (cmd) {
    case "review_load":
      return load(id, args.input as ReviewInput);
    case "review_op": {
      if (!d) throw new Error(`no subtitles for ${id}`);
      const out = apply(d, args.op as EditOp);
      return { outcome: out, view: view(d) };
    }
    case "review_view":
      if (!d) throw new Error(`no subtitles for ${id}`);
      return view(d);
    case "review_render":
      return d ? render(d, String(args.fmt), args.view as ViewOpts) : "";
    case "review_speaker_plan":
      return d ? speakerPlan(d, args.kind as "small" | "sandwiched", Number(args.value)) : { before: 0, after: 0, mapping: [] };
    case "review_save":
      if (!d) throw new Error(`no subtitles for ${id}`);
      return save(d, args.req as SaveRequest);
    case "review_rewrite": {
      // 保存のあとのタイムラインの書き直し。頼まれていなければ null（Rust の take_rewrite と同じ）
      if (!d?.rewrite) return null;
      d.rewrite = false;
      const detail = `${d.stem}_snipsynced.fcpxml`;
      return new Promise((done) => setTimeout(() => done({ ok: true, detail, sessionError: null }), 600));
    }
    case "review_pick_save":
      return `C:\\Users\\demo\\Videos\\${String(args.suggested)}`;
    case "review_pick_open":
    case "review_sibling":
      return null;
    case "review_open":
      throw new Error("偽物のモードでは、字幕のファイルを開けません");
    case "review_close":
      docs.delete(id);
      return null;
    case "review_rekey": {
      const from = docs.get(String(args.from));
      if (from) {
        docs.delete(String(args.from));
        docs.set(String(args.to), from);
      }
      return null;
    }
    case "player_status":
      return status();
    case "player_load":
      player.chunks = args.chunks as ChunkRow[];
      player.tb = Number(args.tb);
      player.rate = Number(args.rate);
      player.loaded = true;
      player.playing = false;
      setPos(0);
      return true;
    case "player_unload":
      player.loaded = false;
      player.playing = false;
      return null;
    case "player_act":
      return act(args.action as PlayerAction);
    case "player_set_rate": {
      const pos = position();
      player.rate = Number(args.rate);
      setPos(pos);
      return true;
    }
    default:
      return undefined;
  }
}

/** 見本の区間（[開始秒, 終了秒, 種類]）から、chunks を作る（偽物の処理の結果用）。 */
export { chunksFromRegions };
