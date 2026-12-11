"""scripts/native_licenses.py（exe に静的にリンクされるネイティブのライブラリのライセンス一覧）の判定。"""

import importlib.util
import json
import sys
from pathlib import Path

import pytest

_SCRIPTS = Path(__file__).resolve().parent.parent / "scripts"
sys.path.insert(0, str(_SCRIPTS))  # native_licenses.py が third_party_licenses を import する
_spec = importlib.util.spec_from_file_location("native_licenses", _SCRIPTS / "native_licenses.py")
assert _spec is not None and _spec.loader is not None
nl = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(nl)


def _ar(path: Path, members: list[tuple[str, bytes]]) -> Path:
    """MSVC・rustc と同じ ar 形式（長い名前は // の表）を書く。"""
    long_table = b""
    entries = []
    for name, data in members:
        if len(name) > 15:
            entries.append((f"/{len(long_table)}", data))
            long_table += name.encode() + b"/\n"
        else:
            entries.append((name + "/", data))
    body = b"!<arch>\n"
    for name, data in [("//", long_table), *entries]:
        body += f"{name:<16}{0:<12}{0:<6}{0:<6}{644:<8}{len(data):<10}`\n".encode() + data
        if len(data) % 2:
            body += b"\n"
    path.write_bytes(body)
    return path


def _crate(tmp_path: Path, name: str, version: str, *, libs=(), objects=(), external=None):
    """ビルドスクリプトの出力（OUT_DIR に .lib を置く）と rlib を持つクレートの、cargo の JSON の 2 行。"""
    out_dir = tmp_path / name / "out"
    out_dir.mkdir(parents=True)
    for lib in libs:
        (out_dir / f"{lib}.lib").write_bytes(b"!<arch>\n")
    linked_paths = [f"native={out_dir}"]
    linked_libs = [f"static={lib}" for lib in libs]
    if external:
        lib, folder = external
        folder.mkdir(parents=True, exist_ok=True)
        (folder / f"{lib}.lib").write_bytes(b"!<arch>\n")
        linked_paths.append(str(folder))
        linked_libs.append(lib)
    rlib = _ar(tmp_path / name / f"lib{name}.rlib",
               [("lib.rmeta", b"x"), (f"{name}-0.{name}.abc-cgu.0.rcgu.o", b"x"), *[(o, b"x") for o in objects]])
    pid = f"registry+https://github.com/rust-lang/crates.io-index#{name}@{version}"
    return [
        {"reason": "build-script-executed", "package_id": pid, "linked_libs": linked_libs,
         "linked_paths": linked_paths, "out_dir": str(out_dir)},
        {"reason": "compiler-artifact", "package_id": pid, "manifest_path": str(tmp_path / name / "Cargo.toml"),
         "target": {"kind": ["lib"]}, "filenames": [str(rlib)]},
    ]


def _units(tmp_path: Path, lines: list[dict], noise: str = "") -> dict:
    path = tmp_path / "messages.jsonl"
    path.write_text(noise + "\n".join(json.dumps(x) for x in lines) + "\n", encoding="utf-8")
    return nl.read_messages(path)


def _spec_for(version="1.0.0", libs=("foo",), license="MIT", note=""):
    comp = nl.Component("Foo", "1.0", license, "https://example.invalid/foo", ("vendored:foo/LICENSE",), note)
    return {"foo-sys": nl.NativeCrate(version=version, how="built", components=(comp,), static_libs=frozenset(libs))}


@pytest.mark.parametrize(
    ("pid", "expected"),
    [
        ("registry+https://github.com/rust-lang/crates.io-index#ring@0.17.14", ("ring", "0.17.14")),
        ("path+file:///C:/x/rust/crates/snipsync-core#0.1.0", ("snipsync-core", "0.1.0")),
        ("path+file:///C:/x/rust/apps/desktop/src-tauri#snipsync-desktop@0.1.0", ("snipsync-desktop", "0.1.0")),
    ],
)
def test_package_id_is_split_into_name_and_version(pid, expected):
    assert nl.package_name_version(pid) == expected


def test_archive_members_reads_long_names(tmp_path):
    rlib = _ar(tmp_path / "x.rlib", [("lib.rmeta", b"m"), ("short.o", b"abc"),
                                    ("onnxruntime_mlas.dir\\Release\\sgemm.obj", b"1234")])
    assert nl.archive_members(rlib) == ["lib.rmeta", "short.o", "onnxruntime_mlas.dir\\Release\\sgemm.obj"]
    assert nl.native_objects(rlib) == ["short.o", "onnxruntime_mlas.dir\\Release\\sgemm.obj"]


def _coff(sections: list[bytes]) -> bytes:
    head = (0x8664).to_bytes(2, "little") + len(sections).to_bytes(2, "little") + bytes(16)
    return head + b"".join(s.ljust(8, b"\0") + bytes(32) for s in sections)


def test_rustc_raw_dylib_import_data_is_not_native_code(tmp_path):
    """windows・windows-sys の rlib には、rustc が作るシステムの DLL への取り込みの印（kernel32.dll など）が入る。
    コードではないので数えない。/bigobj のオブジェクト（先頭 4 バイトが印と同じ）と、ふつうのオブジェクトは数える。"""
    short_import = b"\x00\x00\xff\xff\x00\x00\x64\x86" + bytes(12)
    bigobj = b"\x00\x00\xff\xff\x02\x00\x64\x86" + bytes(40)
    rlib = _ar(tmp_path / "x.rlib", [
        ("kernel32.dll", short_import),
        ("kernel32.dll", _coff([b".idata$2", b".idata$6"])),
        ("big.obj", bigobj),
        ("code.obj", _coff([b".text", b".data"])),
    ])

    assert nl.native_objects(rlib) == ["big.obj", "code.obj"]


def test_known_native_crate_is_listed_and_noise_lines_are_skipped(tmp_path):
    lines = _crate(tmp_path, "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"])
    units = _units(tmp_path, lines, noise="> vite build\n{not json\n")

    found = nl.inspect(units, {("foo-sys", "1.0.0")}, _spec_for())

    assert found.errors == []
    assert found.crates["foo-sys"][1] == ["foo"]
    assert [c.name for _, c in found.components] == ["Foo"]


def test_native_code_in_a_crate_missing_from_the_table_stops(tmp_path):
    units = _units(tmp_path, _crate(tmp_path, "bar-sys", "2.0.0", libs=["bar"], objects=["bar.obj"]))

    found = nl.inspect(units, {("bar-sys", "2.0.0")}, {})

    assert any("bar-sys 2.0.0" in e and "NATIVE に無い" in e for e in found.errors)


def test_a_static_link_from_source_attributes_is_found_through_the_rlib(tmp_path):
    """ビルドスクリプトが何も指示しなくても、rlib にネイティブのオブジェクトがあれば見つける（webview2-com-sys の形）。"""
    units = _units(tmp_path, _crate(tmp_path, "baz-sys", "1.0.0", objects=["loader_impl.obj"]))

    found = nl.inspect(units, {("baz-sys", "1.0.0")}, {})

    assert any("baz-sys" in e for e in found.errors)


def test_crates_outside_the_exe_are_ignored(tmp_path):
    """ビルド用の依存（bzip2-sys など）のネイティブのコードは exe に入らない。"""
    units = _units(tmp_path, _crate(tmp_path, "bar-sys", "2.0.0", libs=["bar"], objects=["bar.obj"]))

    found = nl.inspect(units, set(), {})

    assert found.errors == [] and found.crates == {}


def test_version_change_and_new_static_library_stop(tmp_path):
    lines = _crate(tmp_path, "foo-sys", "1.1.0", libs=["foo", "extra"], objects=["foo.obj"])

    found = nl.inspect(_units(tmp_path, lines), {("foo-sys", "1.1.0")}, _spec_for())

    assert any("版が 1.1.0" in e for e in found.errors)
    assert any("増えた ['extra']" in e for e in found.errors)


def test_table_entry_not_seen_in_the_build_stops(tmp_path):
    found = nl.inspect(_units(tmp_path, []), set(), _spec_for())

    assert any("foo-sys が、このビルドで見つからない" in e for e in found.errors)


def test_unknown_system_and_external_libraries_stop(tmp_path):
    lines = _crate(tmp_path, "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"],
                   external=("mystery", tmp_path / "elsewhere"))
    lines[0]["linked_libs"] += ["advapi32", "notasystemlib"]

    found = nl.inspect(_units(tmp_path, lines), {("foo-sys", "1.0.0")}, _spec_for())

    assert "advapi32" in found.system
    assert any("知らない置き場のライブラリ mystery" in e for e in found.errors)
    assert any("notasystemlib" in e for e in found.errors)


def test_vulkan_import_library_is_accepted_only_from_the_pinned_sdk(tmp_path):
    good = _crate(tmp_path / "a", "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"],
                  external=("vulkan-1", tmp_path / "VulkanSDK" / "1.4.363.0" / "Lib"))
    bad = _crate(tmp_path / "b", "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"],
                 external=("vulkan-1", tmp_path / "VulkanSDK" / "1.4.400.0" / "Lib"))

    ok = nl.inspect(_units(tmp_path / "a", good), {("foo-sys", "1.0.0")}, _spec_for())
    ng = nl.inspect(_units(tmp_path / "b", bad), {("foo-sys", "1.0.0")}, _spec_for())

    assert ok.errors == [] and "vulkan-1" in ok.external
    assert any("vulkan-1" in e for e in ng.errors)


def test_non_permissive_license_needs_a_reason(tmp_path):
    lines = _crate(tmp_path, "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"])
    units = _units(tmp_path, lines)
    without = nl.inspect(units, {("foo-sys", "1.0.0")}, _spec_for(license="MPL-2.0"))
    with_note = nl.inspect(units, {("foo-sys", "1.0.0")}, _spec_for(license="MPL-2.0", note="unmodified"))

    nl.check_licenses(without)
    nl.check_licenses(with_note)

    assert any("MPL-2.0" in e for e in without.errors)
    assert with_note.errors == []


def test_render_includes_the_texts_and_stops_when_one_is_missing(tmp_path):
    lines = _crate(tmp_path, "foo-sys", "1.0.0", libs=["foo"], objects=["foo.obj"])
    units = _units(tmp_path, lines)
    found = nl.inspect(units, {("foo-sys", "1.0.0")}, _spec_for())
    vendored = tmp_path / "vendored"

    with pytest.raises(SystemExit, match="ライセンス文が無い"):
        nl.render("0.1.0", found, units, vendored)

    (vendored / "foo").mkdir(parents=True)
    (vendored / "foo" / "LICENSE").write_text("Foo License text\r\n", encoding="utf-8")
    text = nl.render("0.1.0", found, units, vendored)
    assert "foo.lib" in text and "Foo 1.0  MIT  https://example.invalid/foo" in text
    assert "Foo License text" in text


def test_every_table_entry_points_at_existing_vendored_texts():
    """rust/native-licenses/ に写したライセンス文が、表の指す名前でそろっている（ビルドの前に気づくため）。"""
    for crate, spec in nl.NATIVE.items():
        for comp in spec.components:
            for ref in comp.texts:
                kind, _, rel = ref.partition(":")
                assert kind in ("crate", "vendored"), (crate, ref)
                if kind == "vendored":
                    assert (nl.VENDORED / rel).is_file(), (crate, ref)
            assert nl.tpl.verdict(comp.license) == "ok" or comp.note, (crate, comp.name)
