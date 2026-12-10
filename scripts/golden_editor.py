"""Rust 版（rust/）の字幕の編集（CueEditor）と話者の整理の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_editor.py        # → rust/golden/editor.json

対象は core/subtitle_edit.py（ファイルに書く save を除く）と core/speaker_cleanup.py。編集は「操作の列」を
乱数で作り（種は固定）、操作ごとに、戻り値と、そのあとの状態を書き出す。突き合わせは
rust/crates/snipsync-core/tests/golden_editor.rs。

表し方: 字幕は [開始, 終了, 本文, 話者]、区間（chunks）は [開始フレーム, 終了フレーム, 速度]。
状態の export は、export_state() を json.dumps(ensure_ascii=False, separators=(",", ":")) にした文字列
（セッションの保存と同じ書き方）。undo_tick・redo_tick は、そのケースで初めて見た順の番号（1, 2, ..。無ければ 0）に
置き換える（番号は、プロセス全体で増えるので、値そのものは比べられない）。
"""
from __future__ import annotations

import json
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import speaker_cleanup as sc  # noqa: E402
from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402
from snipsync.core.manualcuts import CUT, SPEED, ManualEdit, apply_manual_edits  # noqa: E402
from snipsync.core.subtitle_edit import CueEditor, format_for_path, render  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.core.timemap import Retimer, TimeMap  # noqa: E402

OUT = ROOT / "rust" / "golden" / "editor.json"
TBS = [30.0, 30000 / 1001, 25.0, 60.0]

JA = ["こんにちは、", "今日は説明します。", "お願いします。", "はい", "うん", "え", "そうですね",
      "無音の部分を自動でカットします", "一行目\n二行目", "あいうえおかきくけこ", "よろしくお願いいたします！"]
EN = ["Hello", "world", "Today the weather is nice.", "OK", "a", "Can you explain that again?",
      "This video shows how to cut silent parts."]
BLANK = ["", "  ", "\u3000", " \n "]
SPEAKERS = [None, 0, 0, 1, 1, 2, 3, 7]
NAMES = ["山田", "  山田  ", "", "   ", "Bob", "話者A", "\u3000鈴木\u3000", "\x1f佐藤"]


def dumps(value) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def cue_json(c: Cue) -> list:
    return [c.start, c.end, c.text, c.speaker]


def random_text(rng: random.Random) -> str:
    r = rng.random()
    if r < 0.45:
        return rng.choice(JA)
    if r < 0.8:
        return rng.choice(EN)
    if r < 0.88:
        return rng.choice(BLANK)
    return rng.choice(JA) + rng.choice([" ", ""]) + rng.choice(EN)


def random_chunks(rng: random.Random, tb: float) -> list[list]:
    chunks, frame = [], rng.choice([0, 0, 0, 7])
    for _ in range(rng.randint(1, 7)):
        length = rng.randint(int(tb * 0.5), int(tb * 8))
        chunks.append([frame, frame + length, rng.choice([1.0, 1.0, 1.0, 1.0, 2.0, CUT_SPEED, CUT_SPEED])])
        frame += length
    if all(c[2] >= CUT_SPEED for c in chunks):
        chunks[0][2] = 1.0
    return chunks


def random_cues(rng: random.Random, duration: float) -> list[Cue]:
    n = rng.choice([0, 1, 2, 3, 4, 5, 6, 8, 10, 12])
    times = sorted(rng.uniform(0, duration) for _ in range(2 * n))
    out = []
    for i in range(n):
        a, b = times[2 * i], times[2 * i + 1]
        if rng.random() < 0.7:
            a, b = round(a, 3), round(b, 3)
        if rng.random() < 0.05:
            b = a                                       # 長さ 0 の字幕
        out.append(Cue(a, b, random_text(rng), rng.choice(SPEAKERS)))
    if out and rng.random() < 0.15:                     # 重なった字幕
        k = rng.randrange(len(out))
        out[k].start = max(0.0, out[k].start - rng.uniform(0, 3))
    return out


def random_edits(rng: random.Random, chunks: list, tb: float) -> list[ManualEdit]:
    src_end = chunks[-1][1] / tb
    edits = []
    for _ in range(rng.choice([0, 1, 1, 2, 3])):
        a = rng.uniform(0, src_end)
        b = a + rng.choice([rng.uniform(0.01, 0.1), rng.uniform(0.2, 4.0), rng.uniform(0.2, 4.0)])
        if rng.random() < 0.7:
            edits.append(ManualEdit(a, b, CUT))
        else:
            edits.append(ManualEdit(a, b, SPEED, rng.choice([1.5, 2.0, 8.0])))
    return edits


def new_timeline(rng: random.Random, ctx: dict) -> list[list]:
    if rng.random() < 0.3:
        return [list(c) for c in ctx["base"]]           # 手動の区間を、すべて外す
    return [list(c) for c in apply_manual_edits([tuple(c) for c in ctx["base"]], ctx["tb"],
                                                 random_edits(rng, ctx["base"], ctx["tb"]))]


def pick_indices(rng: random.Random, n: int, invalid: bool) -> list[int]:
    out = [rng.randrange(n) for _ in range(rng.randint(0, max(1, n)))] if n else []
    if invalid and rng.random() < 0.4:
        out += rng.sample([-2, -1, n, n + 3], rng.randint(1, 2))
    rng.shuffle(out)
    return out


def gen_op(rng: random.Random, ed: CueEditor, ctx: dict) -> dict:
    """操作を 1 つ作る。番号を確かめない操作は、今の件数の中の番号だけを渡す（Python 版は範囲外で例外）。"""
    n = len(ed)
    table = [("set_text", 12), ("typing", 4), ("set_speaker", 4), ("set_speakers", 3), ("reassign", 2),
             ("apply_plan", 3), ("merge_speakers", 2), ("renumber_speakers", 2), ("rename_speaker", 3),
             ("revert", 6), ("delete", 2), ("delete_and_cut", 3), ("delete_many", 3), ("merge_next", 4),
             ("merge_runs", 3), ("split", 6), ("end_typing", 2), ("undo", 10), ("redo", 6), ("mark_saved", 2),
             ("set_dirty", 1), ("retime_lossless", 6), ("retime", 1), ("roundtrip", 2)]
    name = rng.choices([t for t, _ in table], [w for _, w in table])[0]
    needs_index = {"set_text", "typing", "set_speaker", "revert", "delete", "delete_and_cut", "split"}
    if name in needs_index and n == 0:
        name = "undo"
    i = rng.randrange(n) if n else 0
    if name == "set_text":
        cur = ed.cue(i).text
        return {"op": "set_text", "index": i, "text": rng.choice([random_text(rng), cur, cur + "！", cur + "x"])}
    if name == "typing":
        return {"op": "typing", "index": i, "text": random_text(rng) + rng.choice(JA)}
    if name == "set_speaker":
        return {"op": "set_speaker", "index": i, "speaker": rng.choice([*SPEAKERS, 5])}
    if name == "set_speakers":
        return {"op": "set_speakers", "indices": pick_indices(rng, n, False), "speaker": rng.choice([*SPEAKERS, 5])}
    if name == "reassign":
        keys = pick_indices(rng, n, True)
        return {"op": "reassign", "mapping": [[k, rng.choice([*SPEAKERS, 4])] for k in dict.fromkeys(keys)]}
    if name == "apply_plan":
        if rng.random() < 0.5:
            return {"op": "apply_plan", "kind": "small", "value": rng.choice([0.0, 0.5, 2.0, 5.0, 30.0, 1e9])}
        return {"op": "apply_plan", "kind": "sandwiched", "value": rng.choice([0, 1, 2, 3, 10, 40])}
    if name == "merge_speakers":
        return {"op": "merge_speakers", "sources": rng.sample([0, 1, 2, 3, 7, 9], rng.randint(0, 3)),
                "target": rng.choice([0, 1, 2, 5])}
    if name == "rename_speaker":
        return {"op": "rename_speaker", "speaker": rng.choice([0, 1, 2, 3, 7, 9]), "name": rng.choice(NAMES)}
    if name in ("revert", "delete"):
        return {"op": name, "index": i}
    if name == "delete_and_cut":
        a = rng.uniform(0, 60)
        return {"op": "delete_and_cut", "index": i, "range": [a, a + rng.uniform(0, 5)]}
    if name == "delete_many":
        ranges = []
        for _ in range(rng.randint(0, 2)):
            a = rng.uniform(0, 60)
            ranges.append([a, a + rng.uniform(0, 5)])
        return {"op": "delete_many", "indices": pick_indices(rng, n, True), "ranges": ranges}
    if name == "merge_next":
        return {"op": "merge_next", "index": rng.choice([-1, i, i, max(0, n - 1), n])}
    if name == "merge_runs":
        return {"op": "merge_runs", "indices": pick_indices(rng, n, True)}
    if name == "split":
        length = len(ed.cue(i).text)
        return {"op": "split", "index": i, "offset": rng.randint(-3, length + 3)}
    if name == "set_dirty":
        return {"op": "set_dirty", "value": rng.random() < 0.5}
    if name == "retime_lossless":
        return {"op": "retime_lossless", "new": new_timeline(rng, ctx), "keep_cuts": rng.random() < 0.8}
    if name == "retime":
        return {"op": "retime", "new": new_timeline(rng, ctx), "keep_cuts": rng.random() < 0.5,
                "end": rng.random() < 0.7}
    return {"op": name}


def gen_ops(rng: random.Random, ed: CueEditor, ctx: dict) -> list[dict]:
    """操作を 1 つか、組み合わせで返す（元に戻す → やり直す → 別の操作、付け直しのあとに元に戻す、など）。"""
    r = rng.random()
    if r < 0.12:
        return [{"op": "undo"}, {"op": "redo"}, gen_op(rng, ed, ctx)]
    if r < 0.2:
        return [{"op": "undo"}, gen_op(rng, ed, ctx), {"op": "redo"}]
    if r < 0.28:
        return [{"op": "retime_lossless", "new": new_timeline(rng, ctx), "keep_cuts": True}, {"op": "undo"},
                gen_op(rng, ed, ctx), {"op": "undo"}, {"op": "redo"}]
    if r < 0.33:
        return [{"op": "undo"}] * rng.randint(2, 6) + [{"op": "redo"}] * rng.randint(1, 4)
    return [gen_op(rng, ed, ctx)]


def apply(ed: CueEditor, op: dict, ctx: dict):
    """op を ed に当てる。(戻り値, 新しい ed) を返す（roundtrip は、ed を作り直す）。"""
    name = op["op"]
    tb = ctx["tb"]
    if name == "set_text":
        return ed.set_text(op["index"], op["text"]), ed
    if name == "typing":                                # 1 文字ずつ打つ（元に戻すは 1 回分）
        text = op["text"]
        return [ed.set_text(op["index"], text[:k]) for k in range(1, len(text) + 1)], ed
    if name == "set_speaker":
        return ed.set_speaker(op["index"], op["speaker"]), ed
    if name == "set_speakers":
        return ed.set_speakers(op["indices"], op["speaker"]), ed
    if name == "reassign":
        return ed.reassign({k: v for k, v in op["mapping"]}), ed
    if name == "apply_plan":
        cues = ed.cues
        plan = (sc.plan_small_speakers(cues, op["value"]) if op["kind"] == "small"
                else sc.plan_sandwiched(cues, op["value"]))
        return ed.reassign(plan), ed
    if name == "merge_speakers":
        return ed.merge_speakers(op["sources"], op["target"]), ed
    if name == "renumber_speakers":
        return ed.renumber_speakers(), ed
    if name == "rename_speaker":
        return ed.rename_speaker(op["speaker"], op["name"]), ed
    if name == "revert":
        return ed.revert(op["index"]), ed
    if name == "delete":
        return ed.delete(op["index"]), ed
    if name == "delete_and_cut":
        return ed.delete_and_cut(op["index"], tuple(op["range"])), ed
    if name == "delete_many":
        return ed.delete_many(op["indices"], [tuple(r) for r in op["ranges"]]), ed
    if name == "merge_next":
        return ed.merge_next(op["index"]), ed
    if name == "merge_runs":
        return ed.merge_runs(op["indices"]), ed
    if name == "split":
        return ed.split(op["index"], op["offset"]), ed
    if name == "end_typing":
        return ed.end_typing(), ed
    if name == "undo":
        return ed.undo(), ed
    if name == "redo":
        return ed.redo(), ed
    if name == "mark_saved":
        return ed.mark_saved(), ed
    if name == "set_dirty":
        ed.dirty = op["value"]
        return None, ed
    if name in ("retime_lossless", "retime"):
        old = TimeMap([tuple(c) for c in ctx["chunks"]], tb)
        new = TimeMap([tuple(c) for c in op["new"]], tb)
        rt = Retimer(old, new)
        ctx["chunks"] = op["new"]
        if name == "retime_lossless":
            return ed.retime_lossless(rt, keep_cuts=op["keep_cuts"]), ed
        return ed.retime(rt, keep_cuts=op["keep_cuts"], end_fn=rt.end if op["end"] else None), ed
    if name == "roundtrip":
        return None, CueEditor.from_state(json.loads(dumps(ed.export_state())))
    raise ValueError(name)


def snapshot(ed: CueEditor, ranks: dict) -> dict:
    def rank(tick: int) -> int:
        return 0 if tick == 0 else ranks.setdefault(tick, len(ranks) + 1)

    return {"export": dumps(ed.export_state()), "can_undo": ed.can_undo, "can_redo": ed.can_redo,
            "dirty": ed.dirty, "undo_tick": rank(ed.undo_tick), "redo_tick": rank(ed.redo_tick),
            "changed": [ed.is_changed(i) for i in range(len(ed))], "speakers": ed.speakers(),
            "stats": [[s.speaker, s.seconds, s.cues, s.longest] for s in ed.speaker_stats()],
            "labels": [ed.speaker_name(s, "?") for s in [*ed.speakers(), None, 99]]}


def run_case(rng: random.Random, ed: CueEditor, ctx: dict, steps: int) -> list[dict]:
    ranks: dict[int, int] = {}
    out = []
    while len(out) < steps:
        for op in gen_ops(rng, ed, ctx):
            ret, ed = apply(ed, op, ctx)
            out.append({"op": op, "ret": ret, "state": snapshot(ed, ranks)})
    return out


def editor_cases(rng: random.Random) -> list[dict]:
    cases = []
    for _ in range(90):
        tb = rng.choice(TBS)
        base = random_chunks(rng, tb)
        cues = random_cues(rng, TimeMap([tuple(c) for c in base], tb).duration)
        ctx = {"tb": tb, "base": base, "chunks": [list(c) for c in base]}
        ed = CueEditor(cues)
        cases.append({"cues": [cue_json(c) for c in cues], "tb": tb, "chunks": base,
                      "initial": snapshot(ed, {}), "steps": run_case(rng, ed, ctx, rng.randint(15, 45))})
    return cases


def from_state_cases(rng: random.Random) -> list[dict]:
    """export_state の結果を書き換えた辞書から作る（古い形式・数の型の違い・数字の書き方）。numeric は、数の型
    （int と float）の違いを比べない印（Python 版は、読んだ int をそのまま書き戻す）。"""
    tb = 30.0
    base = [[0, 90, 1.0], [90, 150, CUT_SPEED], [150, 300, 1.0], [300, 330, CUT_SPEED], [330, 600, 1.0]]
    cues = [Cue(0.5, 1.5, "前", 0), Cue(2.5, 3.5, "カットの中", 0), Cue(4.0, 6.0, "半分かかる", 1),
            Cue(8.0, 9.0, "あと", 1), Cue(9.5, 12.0, "Hello", None)]
    ed = CueEditor(cues)
    ed.retime_lossless(Retimer(TimeMap(base, tb), TimeMap(apply_manual_edits(base, tb, [ManualEdit(2.0, 5.0, CUT)]),
                                                                      tb)))
    ed.rename_speaker(1, "山田")
    ed.rename_speaker(0, "鈴木")
    ed.merge_next(0)
    full = ed.export_state()

    def variant(**changes):
        state = json.loads(dumps(full))
        for key, value in changes.items():
            if value is None:
                state.pop(key, None)
            else:
                state[key] = value
        return state

    states = [
        ("full", variant(), False),
        ("no_src", variant(item_src=None, dropped_src=None, original_src=None), False),
        ("short_src", variant(item_src=full["item_src"][:-1]), False),
        ("not_a_list_src", variant(item_src={"a": 1}), False),
        ("null_src", variant(item_src=[None] * len(full["items"])), False),
        ("empty_src", variant(item_src=[[]] * len(full["items"])), False),
        ("old_format", {"original": full["original"], "items": full["items"]}, False),
        ("int_times", variant(original=[[0, 1, "a", 0], [1, 2, "b", None]], items=[[0, 2, "a b", 0, [0, 1]]],
                              item_src=[[0, 2, 2]], dropped=[], dropped_src=[], original_src=[[0, 1], [1, 2]],
                              cuts=[[1, 2]]), True),
        ("bool_src", variant(item_src=[[True, 2.5, False]] + full["item_src"][1:]), True),
        ("digit_names", variant(names={"01": "零一", "１": "全角", "٣": "アラビア", "10": "十"}), False),
        ("superscript_name", variant(names={"²": "上付き"}), False),
        ("empty", {"original": [], "items": []}, False),
    ]
    out = []
    for label, state, numeric in states:
        case = {"label": label, "state": dumps(state), "numeric": numeric}
        try:
            back = CueEditor.from_state(state)
        except (ValueError, TypeError, IndexError, KeyError) as exc:
            case["error"] = type(exc).__name__
            out.append(case)
            continue
        ctx = {"tb": tb, "base": base, "chunks": [list(c) for c in apply_manual_edits(base, tb,
                                                                                      [ManualEdit(2.0, 5.0, CUT)])]}
        case["chunks"] = ctx["chunks"]
        case["tb"] = tb
        case["base"] = base
        case["initial"] = snapshot(back, {})
        case["steps"] = run_case(rng, back, ctx, 20)
        out.append(case)
    return out


def render_cases(rng: random.Random) -> list[dict]:
    lists = [[], [Cue(0.0, 2.0, "こんにちは、", 0), Cue(2.0, 6.0, "今日は説明します。", 0), Cue(6.5, 8.0, "お願いします。", 1)],
             [Cue(0.0, 1.0, "  ", 0), Cue(1.0, 2.0, "Hello, world.", None), Cue(2.0, 3.5, "\u3000", 1)],
             [Cue(0.0, 1.0, "  ", 0), Cue(1.0, 2.0, "本文だけ", None)]]
    for _ in range(12):
        lists.append(random_cues(rng, 120.0))
    names_list = [None, {}, {0: "山田"}, {1: "Bob", 0: ""}, {0: "山田", 1: "鈴木", 7: "七"}]
    out = []
    for cues in lists:
        for _ in range(10):
            fmt = rng.choice(["srt", "srt", "txt", "md", "docx", ""])
            opts = {"timestamps": rng.random() < 0.7, "line_chars": rng.choice([0, 0, 8, 16]),
                    "ui_lang": rng.choice(["ja", "en"]), "title": rng.choice(["", "t", "会議の記録"]),
                    "show_speakers": rng.random() < 0.7, "reading": rng.random() < 0.3}
            names = rng.choice(names_list)
            case = {"cues": [cue_json(c) for c in cues], "fmt": fmt, **opts,
                    "names": None if names is None else [[k, v] for k, v in names.items()]}
            try:
                case["out"] = render(cues, fmt, names=names, **opts)
            except ValueError:
                case["error"] = "ValueError"
            out.append(case)
    return out


def path_cases() -> list[dict]:
    paths = ["a.srt", "a.MD", "a.txt", "a.xyz", "a", "a.", ".srt", ".md", "a.tar.md", "C:\\x\\y\\out.TXT",
             "C:/x/y.md/z.srt", "dir.md\\name", "dir.md/name", "out.srt/", "c:a.md", "C:", "", "..", "a..md",
             "字幕.Md", "a.sRt ", "\\\\server\\share\\x.md", "\\\\server\\share", "a.md/.", "x/a.md/..",
"a.\u0130", "a.ＭＤ", "out.md\\"]
    return [{"path": p, "out": format_for_path(p)} for p in paths]


def cleanup_cases(rng: random.Random) -> list[dict]:
    lists = [[], [Cue(0, 5, "a", 0), Cue(5, 8, "b", 1)], [Cue(0, 50, "a", 0), Cue(50.0, 51, "x", 9), Cue(52.5, 100, "b", 1)],
             [Cue(0, 4, "a", 0), Cue(4, 5, "b", None), Cue(5, 6, "c", 0)],
             [Cue(0, 10, "a", 0), Cue(11, 12, "x", 9), Cue(13, 23, "b", 1)],           # 前後の間が同じ、合計も同じ
             [Cue(0, 10, "a", 0), Cue(11, 12, "x", 9), Cue(13, 30, "b", 1)],           # 前後の間が同じ、後ろが長い
             [Cue(0, 5, "あ", 0), Cue(5, 6, "はい", 1), Cue(6, 9, "い", 2)],
             [Cue(0, 5, "あ", 0), Cue(5, 6, "は\nい", 1), Cue(6, 7, "うん", 1), Cue(7, 9, "い", 0)],
             [Cue(0, 5, "あ", None), Cue(5, 6, "はい", 1), Cue(6, 9, "い", None)],
             [Cue(0, 3, "a", 2), Cue(3, 1, "逆", 2), Cue(4, 9, "b", 3)]]
    t = 0.0
    frag = []
    for k in range(6):
        frag.append(Cue(t, t + 20, "Aの長い発言" * 5, 0))
        t += 20
        frag.append(Cue(t, t + 1, "うん", 10 + k))
        t += 1
        frag.append(Cue(t, t + 20, "Aの続き" * 5, 0))
        t += 20
        frag.append(Cue(t, t + 25, "Bの長い発言" * 5, 1))
        t += 25
    lists.append(frag)
    for _ in range(25):
        cues = random_cues(rng, rng.choice([20.0, 200.0, 2000.0]))
        for c in cues:
            if c.speaker is not None and rng.random() < 0.3:
                c.speaker = rng.choice([4, 5, 6, 11, 12])
        lists.append(cues)
    out = []
    for cues in lists:
        small = {}
        for m in (0.0, 1.0, 5.0, 30.0, 60.0, 1e9):
            small[repr(m)] = sorted(sc.plan_small_speakers(cues, m).items())
        sand = {str(k): sorted(sc.plan_sandwiched(cues, k).items()) for k in (0, 1, 2, 3, 10)}
        counts = [sc.count_after(cues, dict(p)) for p in [*small.values(), *sand.values()]]
        out.append({"cues": [cue_json(c) for c in cues], "seconds": sorted(sc.speaker_seconds(cues).items()),
                    "small": [[float(k), v] for k, v in small.items()],
                    "sandwiched": [[int(k), v] for k, v in sand.items()], "count_after": counts})
    return out


def main() -> int:
    rng = random.Random(20261210)
    data = {
        "editor": editor_cases(rng),
        "from_state": from_state_cases(rng),
        "render": render_cases(rng),
        "format_for_path": path_cases(),
        "speaker_cleanup": cleanup_cases(rng),
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(dumps(data) + "\n", encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    for key, value in data.items():
        steps = sum(len(c.get("steps", [])) for c in value)
        print(f"  {key}: {len(value)}" + (f"（操作 {steps}）" if steps else ""))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
