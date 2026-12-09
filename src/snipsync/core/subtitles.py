"""Subtitle (.srt) helpers."""
import os
import sys
import unicodedata
from dataclasses import dataclass
from pathlib import Path

from snipsync.core.punctuation import punctuate_words, strip_subtitle_punctuation

_cuda_dll_registered = False

# v1 JSON の chunk で「カット」を表す速度値（auto-editor 仕様）
_CUT_SPEED = 99999


def add_cuda_dll_dirs() -> None:
    """Register pip-installed CUDA libs so ctranslate2 can load cuBLAS/cuDNN.

    The GPU libs ship as ``nvidia-*`` wheels under ``site-packages/nvidia/*/bin``
    (kept inside the venv, not on the host) but ctranslate2 does not auto-discover
    them on Windows -> a CUDA WhisperModel fails with ``cublas64_12.dll ... cannot
    be loaded``. Add each ``bin`` dir to the DLL search path AND PATH *before* the
    model is built. No-op off Windows, when the wheels are absent, or if already run.
    """
    global _cuda_dll_registered
    if _cuda_dll_registered or sys.platform != "win32":
        return
    dirs = []
    try:
        import nvidia  # ty: ignore[import-not-found]  GPU 用の任意の依存（.[gpu]）。無ければ下の except へ
        dirs += [sub / "bin" for sub in Path(list(nvidia.__path__)[0]).iterdir()]
    except ImportError:
        pass
    try:                                    # アプリが取得した DLL の置き場（cudalibs.py）
        from snipsync.core.cudalibs import cuda_bin_dir
        dirs.append(cuda_bin_dir())
    except Exception:
        pass
    dirs = [d for d in dirs if d.is_dir()]
    for bind in dirs:
        os.add_dll_directory(str(bind))
        if str(bind) not in os.environ.get("PATH", ""):
            os.environ["PATH"] = str(bind) + os.pathsep + os.environ.get("PATH", "")
    _cuda_dll_registered = bool(dirs)


def cuda_libs_ready() -> bool:
    """GPU で動かすのに必要な cuBLAS / cuDNN を、いま読み込めるか（pip の nvidia-*、取得済みの DLL、
    システムの CUDA のどれでもよい）。読み込めなければ、GPU を指定しても CPU へ切り替わる。"""
    if sys.platform != "win32":
        return True                         # Windows 以外は、このアプリでは確かめない
    add_cuda_dll_dirs()
    try:
        import ctypes
        ctypes.WinDLL("cublas64_12.dll")
        ctypes.WinDLL("cudnn64_9.dll")
        return True
    except OSError:
        return False


def format_timestamp(seconds: float) -> str:
    """Seconds -> SRT timestamp ``HH:MM:SS,mmm``.

    Rounds to whole milliseconds first to avoid float truncation errors.
    """
    total_ms = int(round(seconds * 1000))
    hrs = total_ms // 3600000
    mins = (total_ms % 3600000) // 60000
    secs = (total_ms % 60000) // 1000
    ms = total_ms % 1000
    return f"{hrs:02d}:{mins:02d}:{secs:02d},{ms:03d}"


def cuda_available() -> bool:
    """Check if ctranslate2 can find at least one CUDA device. Return False on error."""
    try:
        import ctranslate2
        return ctranslate2.get_cuda_device_count() > 0
    except Exception:
        return False


def resolve_device(use_gpu: bool) -> tuple[str, str]:
    """Resolve (device, compute_type) based on GPU preference and availability."""
    if use_gpu and cuda_available():
        return "cuda", "int8_float16"
    return "cpu", "int8"


def parse_timestamp(ts_str: str) -> float:
    """SRT timestamp ``HH:MM:SS,mmm`` -> seconds (float)."""
    ts_str = ts_str.strip().replace(".", ",")
    parts = ts_str.split(":")
    if len(parts) != 3:
        raise ValueError(f"Invalid timestamp format: {ts_str}")
    hrs = int(parts[0])
    mins = int(parts[1])
    secs_parts = parts[2].split(",")
    if len(secs_parts) != 2:
        raise ValueError(f"Invalid timestamp format: {ts_str}")
    secs = int(secs_parts[0])
    ms = int(secs_parts[1])
    return hrs * 3600.0 + mins * 60.0 + secs + ms / 1000.0


def chunks_to_boundaries(chunks, tb):
    """v1 chunks [(start_frame, end_frame, speed)] -> タイムライン境界(秒)。

    speed>=99999 は cut(除去)。残る chunk の長さ (end-start)/speed を小数のまま累積し、
    境界ごとに最も近いフレームへ丸める。先頭 0.0 と終端を含む。

    倍速モードでは、auto-editor 31.7.2 の XML 上のクリップ位置と最大1フレーム以内で一致する（実測）。
    クリップごとの丸め規則は誤差を全体へ配分する方式で単純には再現できないが、累積して丸める
    この方式なら誤差が溜まらない。等速のみの場合は完全に一致する。
    tb 無し/残る区間無し -> []。
    """
    if not chunks or not tb:
        return []
    boundaries = [0.0]
    acc = 0.0
    for chunk in chunks:
        try:
            start, end, speed = chunk[0], chunk[1], chunk[2]
        except (IndexError, TypeError):
            continue
        if speed >= _CUT_SPEED:
            continue
        if speed <= 0:
            speed = 1.0
        acc += (end - start) / speed
        boundaries.append(round(int(acc + 0.5) / tb, 6))      # 四捨五入（.5 は切り上げ。実測の XML と同じ）
    if len(boundaries) <= 1:
        return []
    return sorted(set(boundaries))


def parse_v1_boundaries(json_path, tb):
    """auto-editor v1 JSON の chunks からタイムライン境界(秒)を作る。解析不能 -> []。"""
    import json
    try:
        data = json.loads(Path(json_path).read_text(encoding="utf-8"))
    except Exception:
        return []
    return chunks_to_boundaries(data.get("chunks", []), tb)


# ── 日本語向けの改行・字幕分割 ─────────────────────────────────────────────────────
# BudouX（Google 製・純Python）で文節境界を求め、文節の途中で改行しない。

_parsers: dict = {}


def _is_kana(ch: str) -> bool:
    return "぀" <= ch <= "ヿ"


def _is_cjk(ch: str) -> bool:
    return "一" <= ch <= "鿿" or _is_kana(ch)


def detect_cjk_lang(text: str, hint: str | None = None) -> str | None:
    """BudouX が使える言語コード(ja / zh-hans)を返す。使えなければ None。"""
    if hint:
        h = hint.lower()
        if h == "ja":
            return "ja"
        if h in ("zh", "zh-hans", "zh-cn"):
            return "zh-hans"
        if h == "zh-hant":
            return "zh-hant"
        return None
    if any(_is_kana(c) for c in text):
        return "ja"
    return None


def _get_parser(lang: str):
    if lang in _parsers:
        return _parsers[lang]
    parser = None
    try:
        import budoux
        loader = {
            "ja": "load_default_japanese_parser",
            "zh-hans": "load_default_simplified_chinese_parser",
            "zh-hant": "load_default_traditional_chinese_parser",
        }.get(lang)
        if loader:
            parser = getattr(budoux, loader)()
    except Exception:
        parser = None
    _parsers[lang] = parser
    return parser


def display_width(text: str) -> int:
    """半角=1・全角=2 で数えた表示幅。"""
    return sum(2 if unicodedata.east_asian_width(c) in ("W", "F") else 1 for c in text)


def _phrases(text: str, lang: str | None) -> list[str]:
    """文節（BudouX）または空白区切りの塊に分ける。結合すると元の text に戻る。"""
    cjk = detect_cjk_lang(text, lang)
    if cjk:
        parser = _get_parser(cjk)
        if parser is not None:
            return parser.parse(text)
        return list(text)
    # 空白区切り語（空白は直前の語へ付ける）
    out, cur = [], ""
    for ch in text:
        cur += ch
        if ch == " ":
            out.append(cur)
            cur = ""
    if cur:
        out.append(cur)
    return out


def wrap_text(text: str, max_chars: int, lang: str | None = None) -> str:
    """text を 1行 max_chars 全角文字（表示幅 max_chars*2）以内に改行する。

    max_chars<=0 は無加工。文節の途中では改行しない（1文節が1行を超える場合のみ強制分割）。
    """
    text = text.strip()
    limit = max_chars * 2
    if max_chars <= 0 or display_width(text) <= limit:
        return text
    lines: list[str] = []
    cur = ""
    for ph in _phrases(text, lang):
        if cur and display_width(cur + ph) > limit:
            lines.append(cur.strip())
            cur = ""
        while display_width(ph) > limit:           # 1文節が1行を超える
            head = ""
            for i, ch in enumerate(ph):
                if display_width(head + ch) > limit:
                    break
                head += ch
            lines.append((cur + head).strip())
            cur = ""
            ph = ph[len(head):]
        cur += ph
    if cur.strip():
        lines.append(cur.strip())
    return "\n".join(lines)


# ── 話者 ────────────────────────────────────────────────────────────────────────

def speaker_label(index: int, lang: str = "ja", names: dict | None = None) -> str:
    """話者の表示名。names（番号 -> 名前）に付けた名前があればそれ、無ければ「話者N」。"""
    if names and names.get(index):
        return names[index]
    return f"話者{index + 1}" if lang == "ja" else f"Speaker {index + 1}"


def normalize_turns(turns):
    """[(start, end, raw_id)] を開始順に並べ、話者番号を登場順の 0,1,2.. に振り直す。"""
    ordered = sorted(turns, key=lambda t: (t[0], t[1]))
    mapping: dict = {}
    out = []
    for s, e, raw in ordered:
        if raw not in mapping:
            mapping[raw] = len(mapping)
        out.append((s, e, mapping[raw]))
    return out


def speaker_for_span(start: float, end: float, turns, max_gap: float = 1.0):
    """[start,end] と最も重なる話者。重なりが無ければ max_gap 秒以内で最寄りの話者、無ければ None。"""
    best, best_ov = None, 0.0
    for s, e, spk in turns:
        ov = min(end, e) - max(start, s)
        if ov > best_ov:
            best, best_ov = spk, ov
    if best is not None:
        return best
    mid = (start + end) / 2
    near, near_d = None, max_gap
    for s, e, spk in turns:
        d = 0.0 if s <= mid <= e else min(abs(mid - s), abs(mid - e))
        if d <= near_d:
            near, near_d = spk, d
    return near


SMOOTH_SANDWICH_SECONDS = 0.5      # 前後を同じ話者に挟まれた、これより短い話者の入れ替わりは、元の話者に戻す


def smooth_word_speakers(words, lang: str | None = None):
    """(start, end, text, speaker) の語列の話者を、なめらかにして返す。

    話者分離の区間の境目は、語や文節の途中に来ることがある。語の単位は、日本語では 1〜2 文字のこともあり、
    そのまま使うと「毎」と「月」のように、1 語が 2 人に分かれて、字幕が語の途中で切れる（実測）。
    1) 文節（BudouX）の中は、いちばん長く話した話者に揃える（日本語・中国語のとき）。
    2) 前後を同じ話者に挟まれた、SMOOTH_SANDWICH_SECONDS 秒に満たない入れ替わりは、その話者に戻す。
    """
    if not words:
        return list(words)
    text = "".join(w[2] for w in words)
    ends, pos = [], 0
    if detect_cjk_lang(text, lang):             # 空白で区切る言語は、語がもう単位なので、文節にそろえる処理は要らない
        for ph in _phrases(text, lang):
            pos += len(ph)
            ends.append(pos)
    speakers = [w[3] for w in words]
    i, offset = 0, 0
    for end in ends:
        j = i
        weight: dict = {}
        while j < len(words) and offset < end:
            span = max(0.0, words[j][1] - words[j][0]) or 1e-3
            weight[speakers[j]] = weight.get(speakers[j], 0.0) + span
            offset += len(words[j][2]) or 1
            j += 1
        if j > i:
            pick = max(weight, key=lambda s: weight[s])
            for k in range(i, j):
                speakers[k] = pick
        i = j
    runs: list[list[int]] = []                                   # [話者, 最初の語, 最後の語]
    for k, s in enumerate(speakers):
        if runs and runs[-1][0] == s:
            runs[-1][2] = k
        else:
            runs.append([s, k, k])
    for r in range(1, len(runs) - 1):
        before, mid, after = runs[r - 1], runs[r], runs[r + 1]
        if before[0] == after[0] and mid[0] != before[0]:
            if words[mid[2]][1] - words[mid[1]][0] < SMOOTH_SANDWICH_SECONDS:
                for k in range(mid[1], mid[2] + 1):
                    speakers[k] = before[0]
    return [(w[0], w[1], w[2], s) for w, s in zip(words, speakers, strict=True)]


def tag_words(words, turns, lang: str | None = None):
    """(start, end, text) の単語列へ話者番号を付け (start, end, text, speaker) にする。
    話者の切り替わりが、語や文節の途中に来ないよう、なめらかにする（smooth_word_speakers）。"""
    tagged = [(w[0], w[1], w[2], speaker_for_span(w[0], w[1], turns)) for w in words]
    return smooth_word_speakers(tagged, lang)


# ── 字幕（Cue）の生成 ───────────────────────────────────────────────────────────

@dataclass
class Cue:
    start: float
    end: float
    text: str
    speaker: int | None = None


def _spk(word):
    return word[3] if len(word) > 3 else None


def _group_by_speaker(words):
    groups: list[list] = []
    for w in words:
        if groups and _spk(groups[-1][-1]) == _spk(w):
            groups[-1].append(w)
        else:
            groups.append([w])
    return groups


def _split_words_by_length(words, max_chars: int, max_lines: int, lang: str | None):
    """1つの字幕が長すぎるとき、文節境界を優先して単語列を複数の字幕に分ける。

    1字幕の上限は「max_chars 全角文字で文節改行して max_lines 行に収まる長さ」。
    上限を超える直前で、直近の文節終端（BudouX）に切る。ただし極端に短い字幕を作らないよう、
    文節終端が現在の長さの 1/3 未満の位置にしか無いときは単語境界で切る。
    """
    if max_chars <= 0:
        return [words]

    def fits(ws):
        txt = "".join(w[2] for w in ws)
        return wrap_text(txt, max_chars, lang).count("\n") + 1 <= max_lines

    text = "".join(w[2] for w in words)
    if fits(words):
        return [words]
    ends, pos = set(), 0
    for ph in _phrases(text, lang):
        pos += len(ph)
        ends.add(pos)
    offs, pos = [], 0
    for w in words:
        pos += len(w[2])
        offs.append(pos)
    groups, start_i, last_ok, i = [], 0, None, 0
    while i < len(words):
        if i > start_i and not fits(words[start_i:i + 1]):
            use_phrase = last_ok is not None and (last_ok - start_i) * 3 >= (i - start_i)
            cut = last_ok if use_phrase else i
            groups.append(words[start_i:cut])
            start_i, last_ok, i = cut, None, cut
            continue
        if offs[i] in ends:
            last_ok = i + 1
        i += 1
    groups.append(words[start_i:])
    return groups


def _cues_from_word_groups(groups, first_start, hard_end):
    """単語グループ列 -> Cue 列。最初の Cue だけ first_start に揃え、重なりを除く。"""
    cues: list[Cue] = []
    for idx, g in enumerate(groups):
        text = "".join(w[2] for w in g).strip()
        if not text:
            continue
        start = first_start if idx == 0 else g[0][0]
        end = min(max(w[1] for w in g), hard_end)
        cues.append(Cue(start, end, text, _spk(g[0])))
    for a, b in zip(cues, cues[1:], strict=False):
        if a.end > b.start:
            a.end = b.start
    return [c for c in cues if c.start < c.end]


def build_cut_aligned_cues(words, natural_segments, boundaries, *,
                           max_chars: int = 0, max_lines: int = 2, lang: str | None = None):
    """whisper word-level を「カット境界 ∪ 文境界」で再分割した Cue 列を返す。

    各区間 [b_i, b_{i+1}) に start が入る単語を 1 字幕に連結。
    カット境界由来の b_i は字幕 start に厳密一致する。空区間/ゼロ尺は除外。
    単語が (start, end, text, speaker) の4要素なら、話者が変わる所でも字幕を分ける。
    max_chars>0 のとき、長い字幕は文節境界で複数に分ける。
    boundaries か words が空なら [] を返す（呼び出し側でフォールバック）。
    """
    if not boundaries or not words:
        return []

    breaks = {round(b, 3) for b in boundaries}
    for seg_start, _seg_end in natural_segments:
        breaks.add(round(seg_start, 3))
    last_word_end = max(w[1] for w in words)
    breaks.add(round(last_word_end, 3))
    breaks = sorted(breaks)

    cues: list[Cue] = []
    for i in range(len(breaks) - 1):
        b0, b1 = breaks[i], breaks[i + 1]
        seg_words = [w for w in words if b0 <= round(w[0], 3) < b1]
        if not seg_words:
            continue
        groups: list[list] = []
        for sg in _group_by_speaker(seg_words):
            groups.extend(_split_words_by_length(sg, max_chars, max_lines, lang))
        cues.extend(_cues_from_word_groups(groups, b0, b1))
    return cues


def refine_cue_times(cues, speech, boundaries=(), total=None, *, onset_slack: float = 0.15,
                     extend_slack: float = 0.15, shrink_slack: float = 0.3, gap_join: float = 0.25,
                     clipped_gap_join: float = 0.6, tail_max: float = 0.4, min_dur: float = 0.3):
    """Whisper が付けた字幕の時刻を、実際に声がある区間（VAD）に合わせて補正した Cue 列を返す。

    なぜ必要か（実測）: Whisper の語の開始時刻は、直前の字幕が終わった時刻に張り付きやすく、間に無音があると、
    字幕が声より早く出る。また、字幕はカット点で区切るため、カット点をまたいで続く声の後半が、字幕なしになる。

    規則（入力の Cue は、時刻順で、重ならないものとする）:
    - 開始: 実際の声が、字幕の開始より onset_slack 秒以上あとに始まるなら、声の開始へ遅らせる。
      ただし、カット点に開始が一致している字幕は動かさない（クリップと字幕の位置をそろえる設計のため）。
      字幕の頭に、直前の字幕の声の端（tail_max 秒未満）が食い込んでいて、そのあとに無音をはさんで声が続くなら、
      その端は数えず、次の声の開始へ遅らせる。
    - 終了: 声が、字幕の終了より extend_slack 秒以上あとまで続くなら、声の終わりまで延ばす。
      声が shrink_slack 秒以上早く終わるなら、声の終わりへ縮める。
    - 延ばす範囲は、次の字幕の（補正後の）開始まで。最後の字幕は total まで。
      声の途切れが gap_join 秒以内なら、続いているとみなす。それより長い無音をこえては、延ばさない
      （Whisper が文字にしなかった声まで、字幕に取り込まないため）。
      ただし、終了がカット点にぴったり重なる字幕（カット点で切られた字幕）は、途切れの上限を clipped_gap_join 秒に広げる。
      kotoba のように、語の時刻が粗いモデルは、間をはさんだ「今から」の「から」を、カット点の手前に置くため。
    - 声が重ならない字幕、補正で長さが min_dur 未満になる字幕は、そのままにする。
    speech は [(開始秒, 終了秒)]、boundaries はカット点の秒、total はカット後の音声の長さ（秒）。
    """
    if not cues or not speech:
        return list(cues)
    ranges = sorted((float(a), float(b)) for a, b in speech if b > a)
    cuts = [float(b) for b in boundaries]

    def at_cut(t):
        return any(abs(t - b) < 0.01 for b in cuts)

    # この字幕の声: 字幕と 0.12 秒以上重なる区間（わずかに食い込んでいるだけのものは除く）
    inside = [[r for r in ranges if min(r[1], c.end) - max(r[0], c.start) >= 0.12] for c in cues]

    # 1 巡目: 開始を決める（終了の延ばす範囲が、次の字幕の補正後の開始に依るため、先に）
    starts = []
    for c, rs in zip(cues, inside, strict=True):
        s = c.start
        if not rs:
            starts.append(s)
            continue
        first = rs[0]
        if len(rs) > 1 and first[0] < s and first[1] - s < tail_max:
            first = rs[1]                                  # 直前の字幕の声の端: 数えない
        starts.append(first[0] if (not at_cut(s) and first[0] - s > onset_slack) else s)

    out = []
    for i, (c, rs) in enumerate(zip(cues, inside, strict=True)):
        s, e, ns = c.start, c.end, starts[i]
        if not rs:
            out.append(c)
            continue
        nxt = starts[i + 1] if i + 1 < len(cues) else total
        limit = nxt if nxt is not None else max(e, ranges[-1][1])
        off = rs[-1][1]
        join = clipped_gap_join if at_cut(e) else gap_join
        for r in ranges:                                   # 声が、この字幕のあとへ続くなら、たどる
            if r[0] >= limit:
                break
            if r[1] > off and r[0] <= off + join:
                off = min(r[1], limit)
        if off - e > extend_slack:
            ne = min(off, limit)
        elif e - off > shrink_slack:
            ne = off
        else:
            ne = e
        if ne - ns < min_dur or ne <= ns:
            ns, ne = s, e
        out.append(Cue(round(ns, 3), round(ne, 3), c.text, c.speaker) if (ns, ne) != (s, e) else c)
    # 補正を取りやめた字幕が、前の字幕の延びと重ならないように、前の字幕の終了を、次の開始までに収める
    for i in range(len(out) - 1):
        if out[i].end > out[i + 1].start and out[i + 1].start > out[i].start:
            out[i] = Cue(out[i].start, out[i + 1].start, out[i].text, out[i].speaker)
    return out


def cues_from_segments(segments, turns=None, *, max_chars: int = 0, max_lines: int = 2,
                       lang: str | None = None, punctuate: bool = False):
    """自然な whisper セグメントから Cue 列を作る（カット整合を使わない経路）。

    segments: [(start, end, text, words|None)]。turns があれば話者を付ける。
    話者も分割も不要な場合は、セグメントをそのまま 1 字幕にする（従来と同じ出力）。
    """
    cues: list[Cue] = []
    for start, end, text, words in segments:
        text = text.strip()
        if not text:
            continue
        if words and (turns or max_chars > 0):
            w4 = tag_words(words, turns, lang) if turns else words
            if punctuate:
                w4 = punctuate_words(w4, lang)
            groups: list[list] = []
            for sg in _group_by_speaker(w4):
                groups.extend(_split_words_by_length(sg, max_chars, max_lines, lang))
            made = _cues_from_word_groups(groups, start, end)
            if made:
                cues.extend(made)
                continue
        if words and punctuate:                       # 区切りも話者も要らないとき: 時刻はセグメントのまま、句読点だけ付ける
            text = "".join(w[2] for w in punctuate_words(words, lang)).strip() or text
        spk = speaker_for_span(start, end, turns) if turns else None
        cues.append(Cue(start, end, text, spk))
    return cues


def format_srt(cues, *, max_chars: int = 0, lang: str | None = None,
               speaker_labels: bool = False, ui_lang: str = "ja", names: dict | None = None,
               strip_punct: bool = False) -> str:
    """Cue 列 -> SRT 文字列。max_chars>0 で日本語の文節改行、speaker_labels で話者名を前置。
    strip_punct: 「、。」を除く（字幕には句読点を付けない慣習。文字起こし .txt / .md には残る）。"""
    out = []
    for idx, c in enumerate(cues, start=1):
        text = wrap_text(c.text, max_chars, lang) if max_chars > 0 else c.text
        if strip_punct:
            text = strip_subtitle_punctuation(text)
        if speaker_labels and c.speaker is not None:
            sep = "：" if ui_lang == "ja" else ": "
            text = f"{speaker_label(c.speaker, ui_lang, names)}{sep}{text}"
        out.append(str(idx))
        out.append(f"{format_timestamp(c.start)} --> {format_timestamp(c.end)}")
        out.append(text)
        out.append("")
    return "\n".join(out)


def build_cut_aligned_srt(words, natural_segments, boundaries):
    """build_cut_aligned_cues を SRT 文字列にしたもの（従来の呼び出し口を維持）。"""
    return format_srt(build_cut_aligned_cues(words, natural_segments, boundaries))
