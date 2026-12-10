"""Rust 版（rust/）の自動更新の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_updater.py        # → rust/golden/updater.json

対象は core/updater.py の純粋な関数（is_newer・parse_release・_clean_digest・_check_asset_url・check_due・
load_state と save_state の読み書き）と、gui/update_logic.py の collect・notes_for・mb、gui/dialogs.py の
リリースの説明文の切り詰め（NOTES_LIMIT）。通信・ダウンロード・入れ替えは除く（Rust の単体テストが手元の試験用
サーバーで確かめる）。乱数の種を固定しているので、Python 側を変えない限り、同じ内容になる（PYTHONHASHSEED にもよらない）。
突き合わせは rust/crates/snipsync-updater/tests/golden.rs と、画面の src/state/updates.test.ts（mb）。

リリースの見本は rust/golden/updater_release_sample.json（2026-12-11 に api.github.com の releases/latest を
1 回だけ読んだ応答。author・uploader は使わないので除いた）。これを崩した応答も作って読ませる。

表し方:
- リリースは [version, tag, notes, page_url, asset_url, size, sha256]。
- parse_release の入力は、GitHub が返す本文（JSON の文字列）。json.loads のあとで parse_release を呼ぶ。
  失敗は {"error": "unexpected"}（parse_release が出す UpdateError）か {"error": "exception"}（それ以外の例外）。
- _check_asset_url は "ok" か {"error": "failed", "message": 文} か {"error": "exception"}（urlparse の ValueError）。
- 設定のファイル（update.json）は、中身の文字列（null は、ファイルが無い）。bytes_hex は UTF-8 でない中身。
"""
from __future__ import annotations

import json
import random
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import updater  # noqa: E402
from snipsync.gui import update_logic  # noqa: E402
from snipsync.gui.update_logic import NOTES_LIMIT  # noqa: E402

OUT = ROOT / "rust" / "golden" / "updater.json"
SAMPLE = ROOT / "rust" / "golden" / "updater_release_sample.json"
HEX = "2523d9268c7915a6362069ce26ef3e0f5b04a9d4fcc9586dc5ec85bcdcd7fae5"
GOOD_URL = "https://github.com/R3NeR3N/SnipSync/releases/download/v0.2.0/SnipSync.exe"


def release_json(r: updater.Release) -> list:
    return [r.version, r.tag, r.notes, r.page_url, r.asset_url, r.size, r.sha256]


# ── 版の比較 ────────────────────────────────────────────────────────────────────────────

VERSIONS = [
    "0.3.0", "v0.3.0", "0.3", "0.3.0.0", "0.3.1", "0.4.0", "0.10.0", "1.0.0", "1.0", "1", "v1.0.0", "V1.0.0",
    "vv0.4.0", " 0.4.0 ", "\t0.4.0\n", "0.4.0　", "0.4.0\x1c", "\x1f0.4.0", " v0.4.0",
    "0.4.0-rc.1", "0.4.0rc1", "0.4.0-RC1", "0.4.0-beta.1", "0.4.0b2", "0.4.0a", "0.4.0alpha3", "0.4.0c1",
    "0.4.0pre", "0.4.0preview2", "0.4.0prev", "0.4.0.dev1", "0.4.0dev", "0.4.0DEV", "0.4.0-dev1", "0.4.0.dev",
    "0.4.0.post1", "0.4.0-1", "0.4.0post", "0.4.0.POST1", "0.4.0_post1", "0.4.0.rev2", "0.4.0r3", "0.4.0post.",
    "0.4.0+local", "0.4.0+ubuntu.1", "0.4.0+abc-1_2", "0.4.0+UPPER", "0.4.0+1", "0.4.0+01", "0.4.0+a.1",
    "1!0.1", "0!0.4.0", "0.3.0.post1", "0.3.0+1", "0.3.0+a", "0.3.0+1.a", "0.3.0+a.1", "0.3.0+a.b", "0.3.0+a.1.2",
    "00.04.00", "0.4.0.post1.dev2", "0.4.0rc1.post1", "0.4.0a1.dev1", "0.4.0a.1", "1.0.0-alpha+001",
    "2026.12.11", "99999999999999999999.0", "99999999999999999998.9",
    "", "abc", "v", "0.4.0-", "0.4.0.", "0..4", ".4", "0.4.0+", "0.4.0+abc.", "release-1.0", "０.４.０",
    "0.4.0 junk", "0.4.0 rc1", "1.0.0a1b2", "0.4.0-r", "0.4.0--1",
]


def version_cases() -> dict:
    matrix = ["".join("1" if updater.is_newer(r, loc) else "0" for loc in VERSIONS) for r in VERSIONS]
    default = [{"remote": r, "out": updater.is_newer(r)} for r in VERSIONS]
    return {"versions": VERSIONS, "matrix": matrix, "default_local": default}


# ── digest・取得先の確認 ──────────────────────────────────────────────────────────────────

DIGESTS = [
    f"sha256:{HEX}", f"sha256:{HEX.upper()}", f"sha256:{HEX[:32].upper()}{HEX[32:]}", f"sha256:{HEX[:-1]}",
    f"sha256:{HEX}0", f"SHA256:{HEX}", f"sha512:{HEX}", f"sha256: {HEX[1:]}", f"sha256:{HEX} ", f" sha256:{HEX}",
    "sha256:" + "g" * 64, "sha256:" + "Ａ" * 64, "sha256:" + "a" * 63 + "İ", "sha256:", "", HEX,
    None, 5, 1.5, True, [], {}, [f"sha256:{HEX}"],
]


def digest_cases() -> list:
    return [{"value": v, "out": updater._clean_digest(v)} for v in DIGESTS]


URLS = [
    GOOD_URL,
    "https://github.com/R3NeR3N/SnipSync/releases/download/",
    "https://github.com/R3NeR3N/SnipSync/releases/download",
    "http://github.com/R3NeR3N/SnipSync/releases/download/v1/SnipSync.exe",
    "HTTPS://GitHub.COM/R3NeR3N/SnipSync/releases/download/v1/SnipSync.exe",
    "https://github.com/r3ner3n/snipsync/releases/download/v1/SnipSync.exe",
    "https://github.com.evil.example/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://evil.example/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://user:pw@github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com@evil.example/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com:443/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com:/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com:abc/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "  https://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "\x00\x1fhttps://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://git\thub.com/R3NeR3N/Snip\nSync/releases/download/v1/x.exe\r",
    "https://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe?x=1#frag",
    "https://github.com?/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com#/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com/R3NeR3N/SnipSync/releases/download/../../../evil/repo/x.exe",
    "https://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe;params",
    "https://github.com/R3NeR3N/SnipSync/releases/download;x/v1/x.exe",
    "https:github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https:/github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "//github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "1https://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "ht_tps://github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://GITHUB.com./R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com%2f/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com/R3NeR3N/SnipSync/releases/download%2Fv1/x.exe",
    "https://github.com/R3NeR3N/SnipSync/releases/download/v1/%E3%81%82.exe",
    "https://github.com/R3NeR3N/SnipSync/releases/download/v1/あ.exe",
    "https://ｇｉｔｈｕｂ.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://github.com℀/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://githubℂom/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[::1]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[::1]:443/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[::1/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://::1]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://x[::1]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[::1]x/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[1.2.3.4]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[v1.abc]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[vz.abc]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[github.com]/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://[::1]@github.com/R3NeR3N/SnipSync/releases/download/v1/x.exe",
    "https://GitHub.com/R3NeR3N/SnipSync/releases/download/v0.2.0/SnipSync.exe",
    "",
    "https://",
    "https:///R3NeR3N/SnipSync/releases/download/v1/x.exe",
]


def url_cases() -> list:
    out = []
    for url in URLS:
        try:
            updater._check_asset_url(url)
            res = "ok"
        except updater.UpdateError as exc:
            res = {"error": "failed", "message": str(exc)}
        except Exception:
            res = {"error": "exception"}
        out.append({"url": url, "out": res})
    return out


# ── リリースの読み取り ────────────────────────────────────────────────────────────────────

ODD = [None, "", 0, 5, 1.5, -0.0, True, False, [], ["v1"], {}, {"a": 1}, "  ", "v", "vv0.9.0", "日本語"]
SIZES = [0, 134548719, "123", " 7 ", "-3", "+4", "1_000", "１２", "abc", "1.5", "", 3.7, -2.9, 1e3, True, False,
         None, [], [1], {}, {"a": 1}, float("nan"), float("inf"), "_1", "1__0"]
NAMES = ["SnipSync.exe", "snipsync.exe", "SnipSync.exe ", "SnipSync-setup.exe", None, 5]


def asset(rng: random.Random, name=None) -> dict:
    a = {"name": name if name is not None else rng.choice(NAMES)}
    if rng.random() < 0.85:
        a["browser_download_url"] = rng.choice([GOOD_URL, "", None, "http://example.com/x.exe"])
    if rng.random() < 0.85:
        a["size"] = rng.choice(SIZES) if rng.random() < 0.6 else 134548719
    if rng.random() < 0.85:
        a["digest"] = rng.choice(DIGESTS) if rng.random() < 0.5 else f"sha256:{HEX}"
    return a


def mutate(rng: random.Random, sample: dict) -> object:
    roll = rng.random()
    if roll < 0.04:
        return rng.choice([[], "x", None, 5, [sample]])
    d = json.loads(json.dumps(sample))
    d["body"] = "## 日本語\n\n本文\n\n## English\n\nBody"   # 本物の説明文（約 5KB）は、見本そのもののケースで読む
    for key in ("tag_name", "body", "html_url"):
        r = rng.random()
        if r < 0.2:
            d[key] = rng.choice(ODD)
        elif r < 0.28:
            d.pop(key, None)
    if rng.random() < 0.15:
        d["tag_name"] = rng.choice(["v0.4.0", "0.4.0", "v0.4.0-rc.1", "v1.0.0", "vv2.0", "v0.3.0", "release"])
    r = rng.random()
    if r < 0.1:
        d["assets"] = rng.choice([None, [], "abc", {"a": 1}, {}, 5, True])
    elif r < 0.15:
        d.pop("assets", None)
    elif r < 0.75:
        items = [asset(rng) for _ in range(rng.randint(0, 4))]
        if rng.random() < 0.6:
            items.insert(rng.randint(0, len(items)), asset(rng, "SnipSync.exe"))
        if rng.random() < 0.12:
            items.insert(rng.randint(0, len(items)), rng.choice(["x", 5, None, ["SnipSync.exe"]]))
        d["assets"] = items
    return d


def parse_one(text: str):
    try:
        return release_json(updater.parse_release(json.loads(text)))
    except updater.UpdateError as exc:
        assert str(exc) == "unexpected response from GitHub", exc
        return {"error": "unexpected"}
    except Exception:
        return {"error": "exception"}


def release_cases(rng: random.Random) -> list:
    sample_text = SAMPLE.read_text(encoding="utf-8")
    sample = json.loads(sample_text)
    texts = [sample_text, "", "{", "[]", "null", '{"tag_name": "v1"}', '{"tag_name": "v1", "assets": NaN}',
             '{"tag_name": NaN}', '{"tag_name": Infinity, "body": -Infinity}', '﻿{"tag_name": "v1"}',
             '{"tag_name": "v1", "tag_name": ""}', '{"tag_name": "", "tag_name": "v2"}',
             '{"tag_name": 100000000000000000000}', '{"tag_name": 1e16, "body": 1e-05}',
             '{"tag_name": "v1", "assets": [{"name": "SnipSync.exe", "size": 1e400}]}']
    for _ in range(600):
        texts.append(json.dumps(mutate(rng, sample), ensure_ascii=rng.random() < 0.5))
    return [{"text": t, "out": parse_one(t)} for t in texts]


# ── 設定の読み書きと、自動確認の間隔 ──────────────────────────────────────────────────────

STATE_TEXTS = [
    None,
    "",
    "{",
    "[]",
    '"x"',
    "5",
    "null",
    "{}",
    '{"check_enabled": false, "last_check": 1765432100.5, "skip_version": "0.4.0", "skip_models": {"small": "abc"}}',
    '{"check_enabled": 0, "last_check": 1765432100, "skip_version": 4, "skip_models": []}',
    '{"check_enabled": true, "last_check": 1e16, "skip_version": "", "skip_models": {}}',
    '{"check_enabled": true, "last_check": -0.0}',
    '{"check_enabled": true, "last_check": NaN}',
    '{"check_enabled": true, "last_check": Infinity}',
    '{"check_enabled": true, "last_check": -Infinity}',
    '{"last_check": 86400.0, "extra": [1, 2], "skip_models": {"b": [1, {"x": null}], "a": {}, "c": 1.5e-7}}',
    '{"skip_models": {"k": "v", "k": "w", "日本語": "\\u3042\\n\\t\\"\\\\"}}',
    '{"skip_version": "\\u0001\\u001f\\u007f\\u00e9😀"}',
    '{"check_enabled": false, "check_enabled": true}',
    '﻿{"check_enabled": false}',
    '  {"check_enabled": false}  \n',
    '{"skip_models": {"big": 100000000000000000000000, "neg": -5, "t": true, "n": null, "e": [], "f": 12345678901234567.0}}',
    {"bytes_hex": "7b22736b69705f76657273696f6e223a2022ff227d"},
]


def write_state_file(path: Path, content) -> None:
    if content is None:
        path.unlink(missing_ok=True)
    elif isinstance(content, dict):
        path.write_bytes(bytes.fromhex(content["bytes_hex"]))
    else:
        path.write_bytes(content.encode("utf-8"))


def state_cases(tmp: Path) -> tuple[list, list]:
    path = tmp / "update.json"
    updater._state_path = lambda: path   # 本物の %APPDATA% に触らない
    out_path = tmp / "saved" / "update.json"
    roundtrip, due = [], []
    nows = [0.0, 86399.999, 86400.0, 1765432100.5, 1765518500.4, 1765518500.5, 1e18, -1.0]
    for content in STATE_TEXTS:
        write_state_file(path, content)
        state = updater.load_state()
        updater._state_path = lambda: out_path
        updater.save_state(state)
        updater._state_path = lambda: path
        roundtrip.append({"file": content, "saved": out_path.read_bytes().decode("utf-8")})
        for now in nows:
            due.append({"file": content, "now": now, "out": updater.check_due(state, now)})
    return roundtrip, due


# ── 確認の結果のまとめ（collect） ─────────────────────────────────────────────────────────

def collect_cases(rng: random.Random) -> list:
    out = []
    versions = ["0.4.0", "0.3.0", "0.2.0", "0.4.0rc1", "1.0.0", "abc", "0.3.0.post1"]
    model_pool = [("tiny", "aa", 77000000), ("small", "bb", 0), ("medium", "cc", 1500000000), ("turbo", "dd", 5)]
    for _ in range(300):
        if rng.random() < 0.2:
            fetch_spec = {"error": rng.choice(["HTTP Error 403: rate limit exceeded", "timed out", ""])}
        else:
            v = rng.choice(versions)
            fetch_spec = {"release": [v, f"v{v}", "notes", "https://github.com/x", GOOD_URL, 12, HEX]}
        chosen = rng.sample(model_pool, rng.randint(0, len(model_pool)))
        models = {"updates": [list(m) for m in chosen], "checked": rng.randint(0, 5), "failed": rng.randint(0, 2)}
        skip_version = rng.choice(["", "0.4.0", "1.0.0", "0.3.0"])
        skip_models = {}
        for key, remote, _size in model_pool:
            r = rng.random()
            if r < 0.3:
                skip_models[key] = remote
            elif r < 0.45:
                skip_models[key] = rng.choice(["other", 5, None, [remote]])
        state = {"check_enabled": True, "last_check": 0.0, "skip_version": skip_version, "skip_models": skip_models}
        manual = rng.random() < 0.5

        def fetch(spec=fetch_spec):
            if "error" in spec:
                raise updater.UpdateError(spec["error"])
            return updater.Release(*spec["release"])

        def check(spec=models):
            ups = [SimpleNamespace(key=k, repo="r", local="l", remote=rem, size=s) for k, rem, s in spec["updates"]]
            return SimpleNamespace(updates=ups, checked=spec["checked"], failed=spec["failed"])

        f = update_logic.collect(state, manual=manual, fetch=fetch, check_models=check)
        out.append({
            "state": state, "manual": manual, "fetch": fetch_spec, "models": models,
            "out": {
                "release": release_json(f.release) if f.release else None,
                "latest": f.latest, "app_error": f.app_error,
                "model_updates": [[m.key, m.remote, m.size] for m in f.model_updates],
                "models_checked": f.models_checked, "models_failed": f.models_failed, "has_news": f.has_news,
            },
        })
    return out


# ── リリースの説明文 ─────────────────────────────────────────────────────────────────────

NOTE_TOKENS = ["#", "##", "######", "#######", " ", "\n", "\n\n\n", "\n\n\n\n", "**", "***", "`", "```", "[", "]",
               "(", ")", "x", "Text", "日本語", "## 日本語", "## English", "\t", "　", "\x1c", "\r\n",
               "https://e.com", "😀", " ", "|", "-", "\v", "\f", "\x85"]


def notes_texts(rng: random.Random) -> list:
    sample = json.loads(SAMPLE.read_text(encoding="utf-8"))["body"]
    fixed = [
        sample, "", "## 日本語\n\n本文\n\n## English\n\nBody", "## English\nonly english", "only text",
        "## 日本語\nあ\n## English\na\n## English\nb", "#\n\n\nfoo", "#######seven", "# a\n## b\n### c",
        "[[a](b)", "[a]()", "[](x)", "[a](b", "[a] (b)", "[a](b)(c)", "x [README](https://x/y#readme) y",
        "**bold** `code` ***", "a\n\n\n\nb\n\n\nc", "  \n\x1c 本文 　\n", "\r\n\r\n\r\n", "##English",
        "## English", "pre ## Englishpost", "## 日本語## 日本語 x ## English y", "#\t　heading",
        "line1\n#\x1c\x1dnot space for rust", "😀" * 2000, ("あ" * 1799) + "😀", ("a" * 1800), ("a" * 1801),
        "## 日本語\n" + "x" * 1900 + "\n## English\nshort",
    ]
    rand = ["".join(rng.choice(NOTE_TOKENS) for _ in range(rng.randint(0, 30))) for _ in range(300)]
    return fixed + rand


def notes_cases(rng: random.Random) -> list:
    out = []
    for text in notes_texts(rng):
        for lang in ("ja", "en", "xx"):
            shown = update_logic.notes_for(text, lang)
            shown = (shown[:NOTES_LIMIT] + "…") if len(shown) > NOTES_LIMIT else shown or "v9.9.9"
            out.append({"text": text, "lang": lang, "out": update_logic.notes_for(text, lang), "shown": shown})
    return out


def mb_cases() -> list:
    values = [0, 1, 499999, 500000, 500001, 1500000, 2500000, 3500000, 134548719, 999999999999, 10**12, -1, -500000,
              -1500000, 1234567890123, 77_000_000, 1_500_000_000]
    return [{"n": n, "out": update_logic.mb(n)} for n in values]


def main() -> int:
    rng = random.Random(20261211)
    with tempfile.TemporaryDirectory() as tmp:
        roundtrip, due = state_cases(Path(tmp))
    data = {
        "app_version": updater.APP_VERSION,
        "repo": updater.REPO,
        "api_url": updater.API_URL,
        "asset_name": updater.ASSET_NAME,
        "check_interval": updater.CHECK_INTERVAL,
        "notes_limit": NOTES_LIMIT,
        "is_newer": version_cases(),
        "clean_digest": digest_cases(),
        "check_asset_url": url_cases(),
        "parse_release": release_cases(rng),
        "state_roundtrip": roundtrip,
        "check_due": due,
        "collect": collect_cases(rng),
        "notes": notes_cases(rng),
        "mb": mb_cases(),
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    for key, value in data.items():
        if isinstance(value, (list, dict)):
            print(f"  {key}: {len(value)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
