"""Color palettes and Windows DWM window helpers matching the original stylesheet."""

from __future__ import annotations

import ctypes
import sys
import tkinter as tk
from dataclasses import dataclass

from .policy import memory_level


@dataclass(frozen=True)
class Theme:
    name: str
    bg: str
    surface: str
    surface_hover: str
    border: str
    separator: str
    text: str
    title: str
    metadata: str
    muted: str
    project: str
    track: str
    accent_blue: str
    mem_normal: str
    mem_warning: str
    mem_critical: str
    btn_bg: str
    btn_hover: str
    btn_active: str
    input_bg: str
    input_fg: str
    toast_bg: str
    toast_fg: str
    status_ok: str
    status_warn: str
    status_err: str

    def memory_color(self, percent: float) -> str:
        level = memory_level(percent)
        if level == "critical":
            return self.mem_critical
        if level == "warning":
            return self.mem_warning
        return self.mem_normal


DARK_THEME = Theme(
    name="dark",
    bg="#18191d",
    surface="#1e2026",
    surface_hover="#282b33",
    border="#343842",
    separator="#2d3039",
    text="#f2f2f2",
    title="#f4f4f4",
    metadata="#c5c5c5",
    muted="#a8adb7",
    project="#8fc1ff",
    track="#40444e",
    accent_blue="#4b9af2",
    mem_normal="#62d36d",
    mem_warning="#f2ad3d",
    mem_critical="#e35858",
    btn_bg="#23262e",
    btn_hover="#303440",
    btn_active="#3b4050",
    input_bg="#141519",
    input_fg="#f2f2f2",
    toast_bg="#2f5a38",
    toast_fg="#e9f9ec",
    status_ok="#62d36d",
    status_warn="#f2ad3d",
    status_err="#e35858",
)

LIGHT_THEME = Theme(
    name="light",
    bg="#fafafc",
    surface="#f3f4f7",
    surface_hover="#e9ebf0",
    border="#d4d7de",
    separator="#dfe2e8",
    text="#303238",
    title="#202228",
    metadata="#5f636a",
    muted="#686b70",
    project="#2a6bb8",
    track="#d2d5dc",
    accent_blue="#4b9af2",
    mem_normal="#3eb24c",
    mem_warning="#d99120",
    mem_critical="#d64545",
    btn_bg="#eceef2",
    btn_hover="#dfe2e8",
    btn_active="#d2d6de",
    input_bg="#ffffff",
    input_fg="#202228",
    toast_bg="#d8f3dc",
    toast_fg="#1b4332",
    status_ok="#2d8a39",
    status_warn="#b5740e",
    status_err="#c93636",
)


def get_theme(appearance: str) -> Theme:
    return LIGHT_THEME if appearance == "light" else DARK_THEME


def ui_font(size: int = 9, weight: str = "normal") -> tuple[str, int, str]:
    family = "Microsoft YaHei UI" if sys.platform == "win32" else "TkDefaultFont"
    return (family, size, weight)


def mono_font(size: int = 8) -> tuple[str, int]:
    family = "Consolas" if sys.platform == "win32" else "TkFixedFont"
    return (family, size)


def enable_dpi_awareness() -> None:
    if sys.platform != "win32":
        return
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(1)
    except (OSError, AttributeError):
        try:
            ctypes.windll.user32.SetProcessDPIAware()
        except (OSError, AttributeError):
            pass


def _toplevel_hwnd(widget: tk.Misc) -> int:
    try:
        child = widget.winfo_id()
        parent = ctypes.windll.user32.GetParent(child)
        return parent if parent else child
    except (OSError, AttributeError, tk.TclError):
        return 0


def apply_dwm_attributes(window: tk.Misc, dark: bool, rounded: bool = True) -> None:
    """Apply Windows 11 rounded corners and dark title bar when supported."""
    if sys.platform != "win32":
        return
    hwnd = _toplevel_hwnd(window)
    if not hwnd:
        return
    dwmapi = getattr(ctypes.windll, "dwmapi", None)
    if dwmapi is None:
        return
    if rounded:
        try:
            # DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
            pref = ctypes.c_int(2)
            dwmapi.DwmSetWindowAttribute(hwnd, 33, ctypes.byref(pref), ctypes.sizeof(pref))
        except OSError:
            pass
    try:
        # DWMWA_USE_IMMERSIVE_DARK_MODE = 20
        val = ctypes.c_int(1 if dark else 0)
        dwmapi.DwmSetWindowAttribute(hwnd, 20, ctypes.byref(val), ctypes.sizeof(val))
    except OSError:
        pass
