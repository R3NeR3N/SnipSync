"""画面の一部を、画像として撮る（Windows）。ドラッグ中の画面を、本物の部品の代わりに、画像で動かすのに使う。

本物の部品（ボタンや欄）は、一つずつ別の窓で、大きさが変わるたびに、一つずつ描き直す。そのため、動かしている間に、描き終わっていない部分が見える。
撮った画像なら、動かすのは画像だけで、描き直しは要らない（Chrome が、描き終えた絵を動かすのと同じ考え方）。
Pillow は使わない（同梱していないため）。Windows の描画の呼び出し（GDI）で撮り、PPM 形式にして、Tk の画像にする。
"""
from __future__ import annotations

import sys
import tkinter as tk

import numpy as np


def capture(x: int, y: int, w: int, h: int):
    """画面の (x, y) から w×h を撮る。高さ h・幅 w・色 3 つの numpy 配列（RGB）。撮れなければ None（Windows 以外・失敗）。"""
    if sys.platform != "win32" or w <= 0 or h <= 0:
        return None
    try:
        import ctypes
        from ctypes import wintypes

        user32, gdi32 = ctypes.windll.user32, ctypes.windll.gdi32
        handle = ctypes.c_void_p
        user32.GetDC.restype, user32.GetDC.argtypes = handle, [handle]
        user32.ReleaseDC.argtypes = [handle, handle]
        gdi32.CreateCompatibleDC.restype, gdi32.CreateCompatibleDC.argtypes = handle, [handle]
        gdi32.CreateCompatibleBitmap.restype = handle
        gdi32.CreateCompatibleBitmap.argtypes = [handle, ctypes.c_int, ctypes.c_int]
        gdi32.SelectObject.restype, gdi32.SelectObject.argtypes = handle, [handle, handle]
        gdi32.BitBlt.argtypes = [handle, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, handle,
                                 ctypes.c_int, ctypes.c_int, wintypes.DWORD]
        gdi32.GetDIBits.argtypes = [handle, handle, wintypes.UINT, wintypes.UINT, ctypes.c_void_p, ctypes.c_void_p, wintypes.UINT]
        gdi32.DeleteObject.argtypes = [handle]
        gdi32.DeleteDC.argtypes = [handle]

        class BitmapInfoHeader(ctypes.Structure):
            _fields_ = [("biSize", wintypes.DWORD), ("biWidth", wintypes.LONG), ("biHeight", wintypes.LONG),
                        ("biPlanes", wintypes.WORD), ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
                        ("biSizeImage", wintypes.DWORD), ("biXPelsPerMeter", wintypes.LONG),
                        ("biYPelsPerMeter", wintypes.LONG), ("biClrUsed", wintypes.DWORD),
                        ("biClrImportant", wintypes.DWORD)]

        screen = user32.GetDC(None)
        mem = gdi32.CreateCompatibleDC(screen)
        bitmap = gdi32.CreateCompatibleBitmap(screen, w, h)
        old = gdi32.SelectObject(mem, bitmap)
        try:
            if not gdi32.BitBlt(mem, 0, 0, w, h, screen, x, y, 0x00CC0020 | 0x40000000):   # SRCCOPY | CAPTUREBLT（重なった窓も）
                return None
            header = BitmapInfoHeader(ctypes.sizeof(BitmapInfoHeader), w, -h, 1, 32, 0, 0, 0, 0, 0, 0)    # 上から下へ・32 ビット
            buf = (ctypes.c_ubyte * (w * h * 4))()
            if gdi32.GetDIBits(mem, bitmap, 0, h, buf, ctypes.byref(header), 0) == 0:
                return None
        finally:
            gdi32.SelectObject(mem, old)
            gdi32.DeleteObject(bitmap)
            gdi32.DeleteDC(mem)
            user32.ReleaseDC(None, screen)
        bgra = np.frombuffer(buf, dtype=np.uint8).reshape(h, w, 4)
        return np.ascontiguousarray(bgra[:, :, [2, 1, 0]])
    except Exception:
        return None


def to_photo(master, rgb) -> tk.PhotoImage:
    """RGB の配列を、Tk の画像にする（PPM 形式を、そのまま渡す）。"""
    h, w = rgb.shape[:2]
    return tk.PhotoImage(master=master, data=b"P6 %d %d 255\n" % (w, h) + rgb.tobytes())
