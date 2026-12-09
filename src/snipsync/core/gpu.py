"""この PC の GPU（グラフィックスカード）を調べる。画面に依存しない。

文字起こしを GPU で速くできるのは、いまは NVIDIA の GPU だけ（CTranslate2 が CUDA にしか対応していない）。
AMD・Intel の GPU は、見つけて、使えないことを知らせる（CPU で実行する）。
"""
from __future__ import annotations

import sys
from dataclasses import dataclass

VENDORS = {"10de": "nvidia", "1002": "amd", "1022": "amd", "8086": "intel"}      # PCI のベンダー ID
DISPLAY_CLASS = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}"   # 「ディスプレイ アダプター」
SOFTWARE_NAMES = ("microsoft basic", "remote display", "virtual", "parsec", "displaylink")        # 本物の GPU ではないもの


@dataclass(frozen=True)
class Gpu:
    name: str
    vendor: str            # "nvidia" | "amd" | "intel" | "other"


def vendor_of(device_id: str) -> str:
    """PCI のデバイス ID（例: PCI\\VEN_10DE&DEV_2F04）から、ベンダー。"""
    text = (device_id or "").lower()
    if "ven_" in text:
        return VENDORS.get(text.split("ven_", 1)[1][:4], "other")
    return "other"


def parse_adapters(entries) -> list[Gpu]:
    """(表示名, デバイス ID) の並びから、本物の GPU だけを、重ならないように返す。"""
    out: list[Gpu] = []
    for name, device_id in entries:
        name = (name or "").strip()
        if not name or any(s in name.lower() for s in SOFTWARE_NAMES):
            continue
        gpu = Gpu(name, vendor_of(device_id))
        if gpu not in out:
            out.append(gpu)
    return out


def _registry_entries() -> list[tuple[str, str]]:
    import winreg
    entries = []
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, DISPLAY_CLASS) as root:
        index = 0
        while True:
            try:
                sub = winreg.EnumKey(root, index)
            except OSError:
                break
            index += 1
            if not sub.isdigit():
                continue
            try:
                with winreg.OpenKey(root, sub) as key:
                    name = winreg.QueryValueEx(key, "DriverDesc")[0]
                    device_id = winreg.QueryValueEx(key, "MatchingDeviceId")[0]
            except OSError:
                continue
            entries.append((str(name), str(device_id)))
    return entries


_cache: list[Gpu] | None = None


def detect_gpus(refresh: bool = False) -> list[Gpu]:
    """この PC の GPU の一覧（NVIDIA を先頭に）。調べられなければ、空。Windows のレジストリを読むだけなので、速い。"""
    global _cache
    if _cache is None or refresh:
        try:
            found = parse_adapters(_registry_entries()) if sys.platform == "win32" else []
        except Exception:
            found = []
        order = {"nvidia": 0, "amd": 1, "intel": 2, "other": 3}
        _cache = sorted(found, key=lambda g: order[g.vendor])
    return list(_cache)


def summarize(gpus, cuda_ok: bool) -> tuple[str, str]:
    """(状態, 名前)。状態: "cuda"（文字起こしに使える）/ "nvidia_unavailable"（NVIDIA だが、CUDA を使えない）/
    "unsupported"（AMD・Intel だけ。この版は、使えない）/ "none"（見つからない）。"""
    nvidia = next((g for g in gpus if g.vendor == "nvidia"), None)
    if nvidia is not None:
        return ("cuda" if cuda_ok else "nvidia_unavailable"), nvidia.name
    other = next((g for g in gpus if g.vendor in ("amd", "intel")), None)
    if other is not None:
        return "unsupported", other.name
    return "none", ""
