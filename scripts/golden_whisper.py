"""Rust 版（rust/）の文字起こしまわりの正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_whisper.py        # → rust/golden/whisper.json
    .venv\\Scripts\\python.exe scripts/golden_whisper.py --asr rust/golden/asr base   # → 比較用の音声の faster-whisper の結果

対象（通信とモデルの計算は除く）:
- core/models.py: モデルの一覧（キー・言語・固定の引数）、未知のキーの扱い（get_spec）、lang_hint、置き場（models_dir）。
- core/pipeline.py: transcribe_kwargs（言語・見本文の引数）、_hotwords、_cpu_kwargs、用語辞書の足し方、
  抜けの埋め直し（_fill_transcript_gaps）と混在言語（mixedlang.transcribe_mixed）に渡す引数の整え方。
- faster_whisper: 語の区切り（Tokenizer.split_to_word_tokens）と句読点の併合（merge_punctuations）。
  Rust 版は whisper.cpp のトークンから語を組み立てるので、faster-whisper と同じ区切り方を正解にする。
  トークンの中身は、取得済みの faster-whisper-tiny の tokenizer.json から取る（無ければ、語の区切りは書かない）。
  語の時刻の手直し（WhisperModel.add_word_timestamps の、DTW の結果を受け取ったあとの部分）も正解にする。

乱数の種を固定し、集合は回さない（並べ替えた一覧だけを回す）ので、PYTHONHASHSEED を変えても同じ内容になる。
突き合わせは rust/crates/snipsync-whisper/tests/golden.rs。
"""
from __future__ import annotations

import json
import os
import random
import sys
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import mixedlang, models, pipeline  # noqa: E402

OUT = ROOT / "rust" / "golden" / "whisper.json"
SEED = 20261210

LANGUAGES = ["auto", "ja", "en", "zh", "de", "", "JA", "fr"]
DETECTED = [None, "ja", "en", "zh", "ko", "JA"]
UNKNOWN_KEYS = ["", "Tiny", "large", "large-v2", "kotoba", "kotoba-ja ", "distil", "faster-whisper-small", "日本語",
                "large-v3-turbo", "turbo-v2"]
HOT_TEXTS = ["", " ", "SnipSync", "SnipSync, Resolve", "a,b,,c", " a , b ", "改行\n区切り\n\n", "読点、区切り、",
             "全角，カンマ", "mixed\n, 、 ,x", ",,,", "\n", "  空白  だけ  ", "タブ\tは\t区切らない", "a、、b\n\nc,",
             "カンマ,  と、改行\nの、混在", "\u3000全角空白\u3000", "x" * 50]
HOT_PIECES = ["SnipSync", "DaVinci Resolve", "auto-editor", "話者", "字幕", "kotoba", "Whisper", "  ", "", "あ", "東京"]
SEPS = [",", "、", "\n", ", ", " ,", "\n\n", "、 ", "，", ";", " "]


def kw_json(kwargs: dict) -> dict:
    """引数の辞書（キーで並べる）。"""
    return {k: kwargs[k] for k in sorted(kwargs)}


def random_hot(rng: random.Random) -> str:
    if rng.random() < 0.3:
        return rng.choice(HOT_TEXTS)
    parts = [rng.choice(HOT_PIECES) for _ in range(rng.randint(0, 5))]
    out = ""
    for p in parts:
        out += p + rng.choice(SEPS)
    return out if rng.random() < 0.5 else out.rstrip(",、\n ")


def models_section(rng: random.Random) -> dict:
    keys = list(models.MODELS)
    specs = {}
    for key in keys:
        spec = models.MODELS[key]
        specs[key] = {"langs": spec.langs, "lang_hint": models.lang_hint(key),
                      "transcribe_kwargs": kw_json(spec.transcribe_kwargs)}
    get_spec = [[k, models.get_spec(k).key, models.lang_hint(k)] for k in keys + UNKNOWN_KEYS]
    dirs = []
    for appdata in [None, "", "C:\\Users\\user\\AppData\\Roaming", "D:\\設定 置き場", "Z:\\"]:
        for home in ["C:\\Users\\user", "D:\\ホーム"]:
            env = {k: v for k, v in os.environ.items() if k != "APPDATA"}
            if appdata is not None:
                env["APPDATA"] = appdata
            with mock.patch.dict(os.environ, env, clear=True), mock.patch.object(Path, "home", return_value=Path(home)):
                dirs.append([appdata, home, str(models.models_dir())])
    rng.shuffle(dirs)
    return {"keys": keys, "default": models.DEFAULT_MODEL, "specs": specs, "get_spec": get_spec, "models_dir": dirs}


def kwargs_case(rng: random.Random) -> dict:
    model = rng.choice(list(models.MODELS) + ["", "unknown"])
    language = rng.choice(LANGUAGES)
    multilingual = rng.random() < 0.3
    punctuate = rng.random() < 0.7
    want_words = rng.random() < 0.8
    detected = rng.choice(DETECTED)
    info_lang = rng.choice(DETECTED)
    hot_text = random_hot(rng)
    params = SimpleNamespace(language=language, multilingual=multilingual, punctuate=punctuate)
    spec = models.get_spec(model)
    calls = []

    def detect():
        calls.append(1)
        return detected

    # pipeline._decode と同じ順で組み立てる
    kwargs = pipeline.transcribe_kwargs(params, spec, want_words, detect)
    mixed = multilingual and "language" not in spec.transcribe_kwargs and spec.langs == "multi"
    hot = pipeline._hotwords(hot_text)
    if hot:
        kwargs["hotwords"] = hot
    gap = {k: v for k, v in kwargs.items() if k != "initial_prompt"}
    # 抜けの埋め直しは、判定した言語（無ければモデルの固定の言語）で
    lang = info_lang or models.lang_hint(model)
    if lang and gap.get("language") is None:
        gap["language"] = lang
    base = {k: v for k, v in kwargs.items() if k not in ("language", "initial_prompt", "multilingual")}
    base["condition_on_previous_text"] = False
    return {"model": model, "language": language, "multilingual": multilingual, "punctuate": punctuate,
            "want_words": want_words, "detected": detected, "info_lang": info_lang, "hot_text": hot_text,
            "kwargs": kw_json(kwargs), "detect_called": len(calls), "mixed": mixed,
            "gapfill_kwargs": kw_json(gap), "mixed_kwargs": kw_json(base)}


def cpu_section() -> list:
    out = []
    for count in [None, 0, 1, 2, 4, 7, 8, 9, 12, 16, 17, 32, 128]:
        for device in ["cpu", "cuda"]:
            with mock.patch.object(os, "cpu_count", return_value=count):
                out.append([count, device, pipeline._cpu_kwargs(device)])
    return out


# ── 語の区切り（faster-whisper） ─────────────────────────────────────────────────────────

def bytes_to_unicode() -> dict:
    """GPT-2 のバイト → 文字の対応（tokenizer.json の語彙は、この文字で書かれている）。"""
    bs = list(range(ord("!"), ord("~") + 1)) + list(range(ord("¡"), ord("¬") + 1)) + list(range(ord("®"), ord("ÿ") + 1))
    cs = bs[:]
    n = 0
    for b in range(256):
        if b not in bs:
            bs.append(b)
            cs.append(256 + n)
            n += 1
    return dict(zip(bs, [chr(c) for c in cs], strict=True))


TEXTS_JA = ["こんにちは、今日は良い天気ですね。", "私は東京に住んでいます！本当？", "えーと、SnipSync で字幕を作ります。",
            "１２３円です。", "「引用」と（括弧）と…三点リーダー", "😀絵文字👍も入れる", "髙橋さんと𠮷野家", "ｶﾀｶﾅ半角"]
TEXTS_EN = ["Hello, world! How are you?", " This is a test.", "\"Quoted\" words, and (parens).", "It's 3.14 -- pi.",
            " Mr. Smith's dog-walker; ok?", "naïve café façade", "emoji 😀 here", "e.g. U.S.A. ¿qué?"]


def words_section(rng: random.Random) -> list:
    snap = Path.home() / ".cache" / "huggingface" / "hub" / "models--Systran--faster-whisper-tiny" / "snapshots"
    files = sorted(snap.glob("*/tokenizer.json"))
    if not files:
        print("faster-whisper-tiny の tokenizer.json が無いので、語の区切りは書かない", file=sys.stderr)
        return []
    import tokenizers
    from faster_whisper.tokenizer import Tokenizer

    hf = tokenizers.Tokenizer.from_file(str(files[0]))
    inv = {c: b for b, c in bytes_to_unicode().items()}
    cases = []
    for lang in ["ja", "en", "zh", "de"]:
        tok = Tokenizer(hf, True, task="transcribe", language=lang)
        for _ in range(60):
            src = rng.choice(TEXTS_JA + TEXTS_EN)
            if rng.random() < 0.5:
                src += rng.choice(TEXTS_JA + TEXTS_EN)
            ids = hf.encode(src, add_special_tokens=False).ids
            if rng.random() < 0.4 and len(ids) > 2:      # 途中から・途中までにして、壊れた UTF-8 を作る
                a = rng.randint(0, len(ids) - 1)
                ids = ids[a:rng.randint(a + 1, len(ids))]
            words, word_tokens = tok.split_to_word_tokens(ids)
            toks = [[bytes(inv[c] for c in hf.id_to_token(i)).hex(), i >= tok.eot] for i in ids]
            cases.append({"lang": lang, "tokens": toks, "words": words, "counts": [len(t) for t in word_tokens]})
    return cases


PUNCT_WORDS = [" (", "(", " \"", "\"", " “", " ¿", " -", "-", " [", " {", " '", ".", "。", ",", "，", "!", "！", "?",
               "？", ":", "：", "”", ")", "]", "}", "、", "'", " ", "", " hello", "world", " 今日", "は", " it's",
               "s", " .", ". ", "\"'", " \"'", "?!", " [{", "」", "「"]


def merge_section(rng: random.Random) -> list:
    from faster_whisper.transcribe import merge_punctuations

    pre, app = "\"'“¿([{-", "\"'.。,，!！?？:：”)]}、"
    cases = []
    for _ in range(400):
        n = rng.randint(0, 9)
        alignment = [{"word": rng.choice(PUNCT_WORDS), "tokens": [rng.randint(0, 50000) for _ in range(rng.randint(0, 3))]}
                     for _ in range(n)]
        before = [[a["word"], list(a["tokens"])] for a in alignment]
        merge_punctuations(alignment, pre, app)
        cases.append({"in": before, "out": [[a["word"], a["tokens"]] for a in alignment]})
    return cases


PLACE_WORDS = [" One", " two", "今日", "は", " it's", "s", "x", " Hello", "世界", " .", "?!", ""]


def place_section(rng: random.Random) -> list:
    """WhisperModel.add_word_timestamps のうち、DTW の結果（find_alignment）を受け取ったあとの手直し（窓 1 つ分）。
    find_alignment とモデルの計算は差し替え、手直しだけを本物のコードで走らせる。"""
    from faster_whisper.transcribe import WhisperModel

    eot = 50257
    cases = []
    for _ in range(600):
        n = rng.randint(0, 12)
        t = rng.randint(0, 200)  # 1/50 秒（faster-whisper の DTW の刻み）
        alignment = []
        for _ in range(n):
            word = rng.choice(PLACE_WORDS + PUNCT_WORDS)
            r = rng.random()
            dur = 0 if r < 0.15 else rng.randint(60, 200) if r < 0.3 else rng.randint(1, 25)
            alignment.append({"word": word, "tokens": [rng.randint(0, eot - 1) for _ in range(rng.randint(1, 3))],
                              "start": t / 50, "end": (t + dur) / 50, "probability": 0.5})
            t += dur + (rng.randint(0, 100) if rng.random() < 0.2 else 0)
        total = sum(len(a["tokens"]) for a in alignment)
        cuts = sorted(rng.randint(0, total) for _ in range(rng.randint(0, 3)))
        counts = [b - a for a, b in zip([0] + cuts, cuts + [total], strict=True)]
        seek = rng.randint(0, 3000)
        offset = seek / 100
        lines = []
        pos = 0.0
        for c in counts:
            start = pos + rng.randint(-30, 60) / 50
            end = start + rng.randint(0, 400) / 50
            pos = end
            lines.append({"seek": seek, "start": offset + start, "end": offset + end,
                          "tokens": [rng.randint(0, eot - 1) for _ in range(c)]})
        last = rng.choice([0.0, offset, offset + rng.randint(0, 300) / 50])
        before = {"alignment": [[a["word"], len(a["tokens"]), a["start"], a["end"]] for a in alignment],
                  "lines": [[s["start"], s["end"], len(s["tokens"])] for s in lines],
                  "time_offset": offset, "last_speech": last}
        fake = SimpleNamespace(find_alignment=lambda *_a, al=alignment: [al], frames_per_second=100)
        got = WhisperModel.add_word_timestamps(fake, [lines], SimpleNamespace(eot=eot), None, 0,
                                               "\"'“¿([{-", "\"'.。,，!！?？:：”)]}、", last)
        cases.append({"in": before, "last_speech": got,
                      "lines": [[s["start"], s["end"]] for s in lines],
                      "words": [[[w["start"], w["end"], w["word"]] for w in s["words"]] for s in lines]})
    return cases


def mixed_constants() -> dict:
    return {"gap": mixedlang.GAP, "max_chunk": mixedlang.MAX_CHUNK, "pad": mixedlang.PAD}


def asr_reference(sample_dir: Path, model_key: str) -> None:
    """比較用の音声（Windows の音声合成で作った rust/golden/asr/*.wav）を、Python 版と同じ引数で faster-whisper にかけ、
    結果を <名前>_faster_<モデル>.json に書く。pipeline._decode の最初の文字起こしと同じ引数（言語は自動・句読点を補う・
    語の時刻あり・CPU の int8）。抜けの埋め直しはしない（エンジンどうしの比較のため）。"""
    from faster_whisper import WhisperModel
    from faster_whisper.audio import decode_audio

    path = models.prepare_model(model_key)
    model = WhisperModel(path, device="cpu", compute_type="int8", **pipeline._cpu_kwargs("cpu"))
    params = SimpleNamespace(language="auto", multilingual=False, punctuate=True)
    for wav in sorted(sample_dir.glob("*.wav")):
        audio = decode_audio(str(wav), sampling_rate=16000)
        kwargs = pipeline.transcribe_kwargs(params, models.get_spec(model_key), True,
                                            lambda a=audio: model.detect_language(a[:30 * 16000])[0])
        segs, info = model.transcribe(audio, **kwargs)
        out = {"model": model_key, "kwargs": kw_json(kwargs), "language": info.language,
               "language_probability": info.language_probability,
               "segments": [{"start": s.start, "end": s.end, "text": s.text,
                             "words": [{"start": w.start, "end": w.end, "word": w.word} for w in (s.words or [])]}
                            for s in segs]}
        dest = wav.with_name(f"{wav.stem}_faster_{model_key}.json")
        dest.write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
        print(f"{dest}: {len(out['segments'])} 行 {info.language}")


def main() -> int:
    if len(sys.argv) == 4 and sys.argv[1] == "--asr":
        asr_reference(Path(sys.argv[2]), sys.argv[3])
        return 0
    rng = random.Random(SEED)
    data = {
        "models": models_section(rng),
        "kwargs": [kwargs_case(rng) for _ in range(1500)],
        "hotwords": [[t, pipeline._hotwords(t)] for t in HOT_TEXTS + [random_hot(rng) for _ in range(300)]],
        "cpu_threads": cpu_section(),
        "words": words_section(rng),
        "merge": merge_section(rng),
        "place": place_section(rng),
        "mixed": mixed_constants(),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, indent=0) + "\n", encoding="utf-8", newline="\n")
    counts = {k: (len(v) if isinstance(v, list) else 1) for k, v in data.items()}
    print(f"{OUT}: {counts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
