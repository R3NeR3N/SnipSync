"""Rust 版の NLE 処理（rust/crates/snipsync-core/src/nle.rs）の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_nle.py        # → rust/golden/nle.json

対象は、マーカー（core/markers.py）と、FCPXML の後処理（core/pipeline.py の _rewrite_fcpxml_track_paths・
_reorder_fcpxml_tracks）。ファイルを読み書きする関数は、一時ファイルに入力を書いてから本物を呼び、書き換わった中身を
記録する（書き換えなければ null）。

入力の XML は、auto-editor 31.7.2 が実際に書き出したもの（rust/golden/nle_samples/）。合成した 6 秒の動画（30fps と
29.97fps、音声 1 本と 3 本）を、アプリと同じ引数（autoeditor.build_cut_cmd、margin 0.2 秒・しきい値 4%、カットと 8 倍速）で
resolve / final-cut-pro / premiere に書き出した。手元のフォルダのパスだけを C:/Users/user/Videos に置き換えてある。
ほかに、tests/ に埋め込まれた XML（手書きの縮約版）と、壊れた XML・攻撃用の XML（tests/test_security.py と同じもの）も使う。

ファイルへの書き出しは、Python がテキストモードで書くので、Windows では改行が CRLF になる。記録するのは、その変換の前の
文字列（読み戻した中身の CRLF を LF に戻したもの）。変換は呼び出し側（ファイルを書く層）の仕事として、Rust には移さない。

乱数の種を固定しているので、Python 側を変えない限り、同じ内容になる。
"""
from __future__ import annotations

import json
import os
import random
import sys
import tempfile
from pathlib import Path, PureWindowsPath

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import markers  # noqa: E402
from snipsync.core.pipeline import _reorder_fcpxml_tracks, _rewrite_fcpxml_track_paths  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402

OUT = ROOT / "rust" / "golden"
SAMPLES = OUT / "nle_samples"
STEM = "2026-06-20 11-04-28"

NAMES = ["カット 1", "話者1", "Speaker 2", "山田", "", "  空白  の 名前 ", "a<b&c>\"'", "tab\tnew\nline", "縦|棒",
         "絵文字🎬", "x" * 40]

# tests/test_security.py と同じ攻撃用の XML（defusedxml が拒むもの）
XXE = """<?xml version="1.0"?>
<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///C:/Windows/win.ini">]>
<fcpxml version="1.11"><resources><format id="r1" frameDuration="1/30s"/></resources>&xxe;</fcpxml>
"""
BILLION_LAUGHS = """<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]>
<xmeml version="5"><sequence><name>&b;</name></sequence></xmeml>
"""

# tests/test_transcript_markers_models.py・test_pipeline.py・test_pipeline_v2.py に埋め込まれた XML（手書きの縮約版）
TEST_FCPXML = """<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11">
  <resources>
    <format id="r1" frameDuration="1/30s" width="320" height="240"/>
    <asset id="r2" name="clip" hasVideo="1" hasAudio="1" start="0s" duration="40s"/>
  </resources>
  <library><event name="e"><project name="p"><sequence format="r1"><spine>
    <asset-clip offset="0s" duration="60/30s" start="30/30s" name="clip" ref="r2"/>
    <asset-clip offset="60/30s" duration="90/30s" start="300/30s" name="clip" ref="r2"/>
  </spine></sequence></project></event></library>
</fcpxml>
"""
TEST_XMEML = """<?xml version='1.0' encoding='utf-8'?>
<xmeml version="5"><sequence><name>s</name><duration>100</duration>
<rate><timebase>30</timebase><ntsc>TRUE</ntsc></rate><media><video/></media></sequence></xmeml>
"""
TEST_XMEML_FLAT = ('<?xml version="1.0"?><xmeml version="5"><sequence><name>s</name><duration>300</duration>'
                   '<rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><media><video/></media></sequence></xmeml>')


def timeline_60(frame: str = "1/60s", tc: str = "0s") -> str:
    return f"""<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11"><resources><format id="r1" frameDuration="{frame}"/></resources>
<library><event name="e"><project name="p"><sequence tcStart="{tc}" format="r1"><spine/></sequence></project></event></library>
</fcpxml>"""


REORDER_COMPREHENSIVE = """<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11">
  <resources>
    <asset id="r2" name="vid" hasVideo="1" hasAudio="1">
      <media-rep src="file:///x/vid.mp4" kind="original-media" />
    </asset>
    <asset id="r4" name="vid_3" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/vid_tracks/vid_3.wav" kind="original-media" />
    </asset>
    <asset id="r6" name="vid_1" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/vid_tracks/vid_1.wav" kind="original-media" />
    </asset>
    <asset id="r8" name="vid_2" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/vid_tracks/vid_2.wav" kind="original-media" />
    </asset>
  </resources>
  <library>
    <event name="Auto-Editor Media Group">
      <project name="vid">
        <sequence tcStart="0s" tcFormat="NDF">
          <spine>
            <!-- セグメント 1 (offset="0s", duration="10s") -->
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="0s" name="vid" ref="r8" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="1s" name="vid" ref="r6" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="2s" name="vid" ref="r4" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="3s" name="vid" ref="r2" />
            <!-- gap 要素 (非破壊であるべき) -->
            <gap offset="10s" name="Gap" duration="5s" start="0s" />
            <!-- セグメント 2 (offset="15s", duration="5s") -->
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="10s" name="vid" ref="r4" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="11s" name="vid" ref="r2" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="12s" name="vid" ref="r8" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="13s" name="vid" ref="r6" />
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"""

REORDER_SINGLE = """<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11">
  <resources>
    <asset id="r2" name="solo" hasVideo="1" hasAudio="1">
      <media-rep src="file:///x/solo.mp4" kind="original-media" />
    </asset>
  </resources>
  <library><event><project name="solo"><sequence><spine>
    <asset-clip offset="0s" duration="180/30s" start="0s" name="solo" ref="r2" />
  </spine></sequence></project></event></library>
</fcpxml>"""

REORDER_INVALID = """<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11">
  <resources>
    <asset id="r2" name="vid" hasVideo="1" hasAudio="1">
      <media-rep src="file:///x/vid.mp4" kind="original-media" />
    </asset>
    <asset id="r4" name="vid_1" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/vid_tracks/vid_1.wav" kind="original-media" />
    </asset>
  </resources>
  <library><event><project name="vid"><sequence><spine>
    <asset-clip offset="0s" duration="10s" start="0s" name="vid" ref="r4" />
  </spine></sequence></project></event></library>
</fcpxml>"""

# 壊れた入力（Python 版は、読み込みで例外 → 0 / False / 例外）
BROKEN = {
    "empty": "",
    "not_xml": "not xml",
    "unclosed": "<fcpxml><resources>",
    "mismatched": "<fcpxml></xmeml>",
    "two_roots": "<fcpxml/><xmeml/>",
    "junk_after": "<fcpxml/>x",
    "undefined_entity": "<xmeml><sequence><name>&bogus;</name></sequence></xmeml>",
    "bad_char_ref": "<xmeml><sequence><name>&#1;</name></sequence></xmeml>",
    "raw_control_char": "<xmeml><sequence><name>\x01</name></sequence></xmeml>",
    "lt_in_attr": "<fcpxml a='<'/>",
    "bad_name": "<1fcpxml/>",
    "dup_attr": "<fcpxml a='1' a='2'/>",
    "late_decl": " <?xml version='1.0'?><fcpxml/>",
    "bare_amp": "<xmeml><sequence><name>&amp</name></sequence></xmeml>",
    "xxe": XXE,
    "billion_laughs": BILLION_LAUGHS,
    "other_root": "<other/>",
    "root_only_fcpxml": "<fcpxml/>",
    "root_only_xmeml": "<xmeml/>",
}


def sample(name: str) -> str:
    # git の autocrlf で CRLF になっていても、auto-editor が書いたとおりの LF に戻す（見本は LF だけ）
    return (SAMPLES / name).read_bytes().decode("utf-8").replace("\r\n", "\n")


def from_file(data: bytes) -> str:
    text = data.decode("utf-8")
    return text.replace("\r\n", "\n") if os.linesep == "\r\n" else text


def run_on_file(func, text: str, *args, suffix: str = ".fcpxml"):
    """一時ファイルに text を書いて func(path, *args) を呼ぶ。(戻り値, 書き換えた中身 or None) か、例外の名前を返す。"""
    with tempfile.TemporaryDirectory() as d:
        p = Path(d) / f"t{suffix}"
        before = text.encode("utf-8")
        p.write_bytes(before)
        try:
            ret = func(p, *args)
        except Exception as e:  # noqa: BLE001 - 例外になること自体を記録する
            return {"error": type(e).__name__}
        after = p.read_bytes()
        return {"ret": ret, "out": None if after == before else from_file(after)}


def marks_json(marks) -> list:
    return [list(m) for m in marks]


def clip_times(text: str) -> list[float]:
    """FCPXML のクリップの境目（秒）。マーカーを境目ちょうど・すぐ手前・すぐ後に置くのに使う。"""
    from fractions import Fraction

    from snipsync.core import safexml

    with tempfile.TemporaryDirectory() as d:
        p = Path(d) / "t.fcpxml"
        p.write_text(text, encoding="utf-8")
        root = safexml.parse(p).getroot()
    out = set()
    for c in root.iter("asset-clip"):
        off = markers._frac(c.get("offset", "0s"))
        dur = markers._frac(c.get("duration", "0s"))
        out |= {float(off), float(off + dur)}
    fmt = root.find(".//resources/format")
    fd = markers._frac(fmt.get("frameDuration")) if fmt is not None else Fraction(1, 30)
    times = set()
    for t in out:
        times |= {t, t - 1e-6, t + 1e-6, t - float(fd) / 2, t - float(fd) * 0.4, round(t, 6), round(t, 3)}
    return sorted(times)


def random_marks(rng: random.Random, seconds: float, n: int) -> list[tuple[float, str]]:
    return [(round(rng.uniform(-0.5, seconds + 0.5), rng.choice([1, 3, 6, 9])), rng.choice(NAMES)) for _ in range(n)]


def marker_inputs() -> dict[str, str]:
    inputs = {name: sample(name) for name in sorted(os.listdir(SAMPLES))}
    inputs |= {"test_fcpxml": TEST_FCPXML, "test_xmeml": TEST_XMEML, "test_xmeml_flat": TEST_XMEML_FLAT,
               "timeline_60": timeline_60(), "timeline_60_tc3600": timeline_60(tc="3600s"),
               "timeline_ntsc": timeline_60(frame="1001/30000s"), "reorder_comprehensive": REORDER_COMPREHENSIVE}
    # 実物の見本を少しだけ変えた入力（形はそのままで、値だけを境界へ寄せる）
    solo = sample("solo_resolve.fcpxml")
    inputs["solo_tcstart"] = solo.replace('tcStart="0s"', 'tcStart="108108/30000s"')
    inputs["solo_bad_frame"] = solo.replace('frameDuration="1001/30000s"', 'frameDuration="abc"')
    inputs["solo_zero_frame"] = solo.replace('frameDuration="1001/30000s"', 'frameDuration="0/1s"')
    inputs["solo_decimal_frame"] = solo.replace('frameDuration="1001/30000s"', 'frameDuration="0.04s"')
    inputs["solo_no_video"] = solo.replace('hasVideo="1"', 'hasVideo="0"')
    inputs["premiere_bad_timebase"] = sample("solo_premiere.xml").replace(
        "<timebase>30</timebase>", "<timebase>x</timebase>", 1)
    inputs["premiere_empty_timebase"] = TEST_XMEML_FLAT.replace("<timebase>30</timebase>", "<timebase></timebase>")
    inputs["premiere_no_media"] = TEST_XMEML_FLAT.replace("<media><video/></media>", "")
    inputs["entities_and_cdata"] = (
        "<?xml version=\"1.0\"?>\r\n<xmeml version='5'>\r\n<sequence a=\"x&#10;y\tz\" b='&lt;&amp;&quot;&apos;'>"
        "<name><![CDATA[a<b]]>&#x41;&#13;c</name><!-- c --><?pi x?>\r<rate><timebase> 25 </timebase>"
        "<ntsc>true</ntsc></rate>\n<media/></sequence>\n</xmeml>\n")
    inputs |= {f"broken_{k}": v for k, v in BROKEN.items()}
    return inputs


def add_markers_cases(rng: random.Random, inputs: dict[str, str]) -> list[dict]:
    cases = []
    for name, text in inputs.items():
        sets = [[], [(0.0, "カット 1")], random_marks(rng, 7.0, 6)]
        if name.endswith(".fcpxml") or name in ("test_fcpxml", "solo_tcstart", "solo_decimal_frame"):
            times = clip_times(text)
            sets.append([(t, rng.choice(NAMES)) for t in times])
            sets.append(random_marks(rng, 7.0, 25))
        elif name.endswith(".xml") or "xmeml" in name:
            sets.append([(t, rng.choice(NAMES)) for t in (0.5, 1.5, 2.5, -0.5, 1 / 30, 1001 / 30000, 1e6)])
        for ms in sets:
            r = run_on_file(markers.add_markers, text, ms)
            cases.append({"input": name, "markers": marks_json(ms), "count": r["ret"], "out": r["out"]})
    return cases


def direct_cases(inputs: dict[str, str]) -> list[dict]:
    """add_fcpxml_markers / add_xmeml_markers を、形式を問わず直接呼ぶ（add_markers が握りつぶす例外も記録する）。"""
    ms = [(1.2, "カット 1"), (0.0, "話者1"), (3.1, "x")]
    cases = []
    for name, text in inputs.items():
        for kind, func in (("fcpxml", markers.add_fcpxml_markers), ("xmeml", markers.add_xmeml_markers)):
            r = run_on_file(func, text, ms)
            case = {"kind": kind, "input": name, "markers": marks_json(ms)}
            case |= {"error": r["error"]} if "error" in r else {"count": r["ret"], "out": r["out"]}
            cases.append(case)
    return cases


def edl_cases(rng: random.Random, inputs: dict[str, str]) -> list[dict]:
    cases = []
    for name, text in inputs.items():
        if not (name.endswith(".fcpxml") or name.startswith(("timeline", "solo_", "broken_", "test_fcpxml"))):
            continue
        cut = markers.cut_point_markers([0.0, 1.2, 3.1333333333333333, 4.366666666666666, 6.0], "カット")
        speaker = markers.speaker_turn_markers([Cue(0.0, 1.0, "a", 0), Cue(1.5, 2.0, "b", 1), Cue(4.0, 5.0, "c", 0)])
        head = markers.subtitle_head_marker([Cue(0.0, 1.0, "a", 0)], "字幕の先頭")
        mark_sets = [
            [],
            markers.resolve_marks(cut, speaker, head),
            markers.resolve_marks(random_marks(rng, 7.0, 5), random_marks(rng, 7.0, 3), []),
            [(-1.0, "負の時刻", "ResolveColorBlue"), (3600.5, "一時間後", "ResolveColorGreen")],
        ]
        for marks in mark_sets:
            for title in ("", "demo"):
                def write(p, marks=marks, title=title):
                    edl = p.with_suffix(".edl")
                    n = markers.write_marker_edl(edl, p, marks, title=title)
                    return n, (edl.read_bytes().decode("utf-8") if edl.exists() else None)

                r = run_on_file(write, text)
                case = {"input": name, "marks": marks_json(marks), "title": title}
                if "error" in r:
                    case["error"] = r["error"]
                else:
                    assert r["out"] is None, "write_marker_edl はタイムラインを書き換えない"
                    case |= {"count": r["ret"][0], "edl": r["ret"][1]}
                cases.append(case)
    return cases


def list_cases(rng: random.Random) -> dict:
    cut = []
    for b in ([0.0, 3.0, 5.0, 7.5], [0.0, 6.0], [], [5.0], [3.0, 1.0, 3.0, 0.0, -2.0, 9.0, 1.0], [-1.0, -0.5]):
        for label in ("カット", "Cut"):
            cut.append({"boundaries": b, "label": label, "out": marks_json(markers.cut_point_markers(b, label))})
    for _ in range(40):
        b = [round(rng.uniform(-1, 30), rng.choice([0, 1, 3, 6])) for _ in range(rng.randint(0, 10))]
        cut.append({"boundaries": b, "label": "カット", "out": marks_json(markers.cut_point_markers(b, "カット"))})

    def rand_cues(n):
        out, t = [], round(rng.uniform(0, 2), 3)
        for i in range(n):
            out.append(Cue(t, round(t + rng.uniform(0.1, 3), 3), f"字幕{i}", rng.choice([None, 0, 0, 1, 2])))
            t = round(t + rng.uniform(0, 4), 3)
        return out

    def cues_json(cues):
        return [[c.start, c.end, c.text, c.speaker] for c in cues]

    turns, heads = [], []
    name_sets = [None, {}, {0: "山田"}, {1: "佐藤", 2: ""}, {0: "Alice", 1: "Bob", 2: "Carol"}]
    for _ in range(40):
        cues = rand_cues(rng.randint(0, 8))
        lang, names = rng.choice(["ja", "en"]), rng.choice(name_sets)
        names_json = None if names is None else [[k, v] for k, v in names.items()]
        turns.append({"cues": cues_json(cues), "lang": lang, "names": names_json,
                      "out": marks_json(markers.speaker_turn_markers(cues, lang, names))})
        rng.shuffle(cues)
        heads.append({"cues": cues_json(cues), "label": "字幕の先頭",
                      "out": marks_json(markers.subtitle_head_marker(cues, "字幕の先頭"))})

    merges = []
    for _ in range(40):
        marks = sorted([(round(rng.uniform(0, 10), rng.choice([1, 3])), rng.choice(NAMES),
                         *rng.choice([(), ("ResolveColorBlue",), ("ResolveColorYellow",)])) for _ in range(rng.randint(0, 5))],
                       key=lambda m: m[0])
        head = []
        if rng.random() < 0.8:
            t = rng.choice([m[0] for m in marks]) if marks and rng.random() < 0.5 else round(rng.uniform(0, 10), 1)
            head = [(t + rng.choice([0.0, 0.0, 5e-7, 2e-6]), "字幕の先頭")]
        color = rng.choice([None, "", "ResolveColorGreen"])
        merges.append({"marks": marks_json(marks), "head": marks_json(head), "color": color,
                       "out": marks_json(markers.merge_head_marker(marks, head, color))})
    resolves = []
    for _ in range(30):
        c, s = random_marks(rng, 10, rng.randint(0, 4)), random_marks(rng, 10, rng.randint(0, 4))
        h = [(rng.choice([m[0] for m in c + s] or [1.0]), "字幕の先頭")] if rng.random() < 0.7 else []
        resolves.append({"cut": marks_json(c), "speaker": marks_json(s), "head": marks_json(h),
                         "out": marks_json(markers.resolve_marks(c, s, h))})
    return {"cut_point_markers": cut, "speaker_turn_markers": turns, "subtitle_head_marker": heads,
            "merge_head_marker": merges, "resolve_marks": resolves}


def rewrite_cases() -> list[dict]:
    # Windows のパス（str(Path) と同じ形）。どの OS で書き出しても同じになるよう PureWindowsPath を使う。
    def call(text, old, new):
        return run_on_file(lambda p: _rewrite_fcpxml_track_paths(p, old, new), text)

    old = PureWindowsPath("C:/Users/user/Videos/録画 テスト") / f"{STEM}_tracks"
    new = PureWindowsPath("D:/出力 先") / f"{STEM}_snipsynced_tracks"
    old_fwd = str(old).replace("\\", "/")
    texts = {
        "resolve": sample(f"{STEM}_resolve.fcpxml"),
        "resolve_speed": sample(f"{STEM}_resolve_speed.fcpxml"),
        "raw": f'<media-rep src="file:///{old_fwd}/{STEM}_1.wav" />',
        "backslash": f'<media-rep src="file:///{old}/{STEM}_1.wav" />',
        "nothing": '<media-rep src="file:///Z:/somewhere/else/x_1.wav" />',
        "empty": "",
    }
    pairs = [(old, new), (PureWindowsPath("C:/a/x_tracks"), PureWindowsPath("C:/b/x_tracks")),
             (old, PureWindowsPath("E:/100% 完了/#1 ~x+y&z")), (PureWindowsPath("C:/Users/user/Videos"), new)]
    cases = []
    for tname, text in texts.items():
        for o, n in pairs:
            r = call(text, o, n)
            assert r["ret"] == (r["out"] is not None), (tname, o, n)
            cases.append({"text": text, "old": str(o), "new": str(n), "changed": r["ret"], "out": r["out"]})
    return cases


def reorder_cases(rng: random.Random) -> list[dict]:
    real = sample(f"{STEM}_resolve.fcpxml")
    speed = sample(f"{STEM}_resolve_speed.fcpxml")
    texts = {
        "real": (real, STEM), "real_speed": (speed, STEM), "real_wrong_stem": (real, "other"),
        "real_fcp": (sample(f"{STEM}_final-cut-pro.fcpxml"), STEM), "solo": (sample("solo_resolve.fcpxml"), "solo"),
        "comprehensive": (REORDER_COMPREHENSIVE, "vid"), "single": (REORDER_SINGLE, "solo"),
        "invalid": (REORDER_INVALID, "vid"),
        "dup_index": (REORDER_COMPREHENSIVE.replace('name="vid_3"', 'name="vid_01"'), "vid"),
        "missing_id": (REORDER_COMPREHENSIVE.replace('id="r8" ', ""), "vid"),
        "spine_attr": (real.replace("<spine>", '<spine lane="x">'), STEM),
        "no_spine": (real.replace("<spine>", "<spline>").replace("</spine>", "</spline>"), STEM),
        "stray_ref": (real.replace('start="68/30s" name="2026-06-20 11-04-28" ref="r4"',
                                   'start="68/30s" name="2026-06-20 11-04-28" ref="r9"'), STEM),
        "xxe": (XXE, "clip"), "broken": ("<fcpxml>", STEM), "empty": ("", STEM),
    }
    # 実物の spine の子を並べ替えた入力（auto-editor が別の順で書いても、決まった順に戻ることを見る）
    lines = real.split("\n")
    clip_rows = [i for i, s in enumerate(lines) if s.strip().startswith("<asset-clip")]
    for k in range(6):
        rows = [lines[i] for i in clip_rows]
        rng.shuffle(rows)
        shuffled = list(lines)
        for i, row in zip(clip_rows, rows, strict=True):
            shuffled[i] = row
        texts[f"real_shuffled_{k}"] = ("\n".join(shuffled), STEM)
    cases = []
    for name, (text, stem) in texts.items():
        r = run_on_file(_reorder_fcpxml_tracks, text, stem)
        case = {"name": name, "text": text, "stem": stem}
        if "error" in r:
            case["error"] = r["error"]
        else:
            assert r["ret"] == (r["out"] is not None), name
            case["out"] = r["out"]
        cases.append(case)
    return cases


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    rng = random.Random(20261210)
    inputs = marker_inputs()
    data = {
        "inputs": inputs,
        "add_markers": add_markers_cases(rng, inputs),
        "direct": direct_cases(inputs),
        "marker_edl": edl_cases(rng, inputs),
        **list_cases(rng),
        "rewrite_track_paths": rewrite_cases(),
        "reorder_tracks": reorder_cases(rng),
    }
    path = OUT / "nle.json"
    path.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                    encoding="utf-8")
    counts = {k: len(v) for k, v in data.items()}
    print(f"{path.relative_to(ROOT)}  {path.stat().st_size // 1024} KB  {counts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
