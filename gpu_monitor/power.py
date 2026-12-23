"""Windows power source (AC / battery) and taskbar theme helpers."""

from __future__ import annotations

import ctypes
import sys


class _SYSTEM_POWER_STATUS(ctypes.Structure):
    _fields_ = [
        ("ACLineStatus", ctypes.c_byte),
        ("BatteryFlag", ctypes.c_byte),
        ("BatteryLifePercent", ctypes.c_byte),
        ("SystemStatusFlag", ctypes.c_byte),
        ("BatteryLifeTime", ctypes.c_ulong),
        ("BatteryFullLifeTime", ctypes.c_ulong),
    ]


def read_on_battery() -> bool | None:
    """Return True on battery, False on AC power, or None if unavailable."""
    if sys.platform != "win32":
        return None
    try:
        status = _SYSTEM_POWER_STATUS()
        ok = ctypes.windll.kernel32.GetSystemPowerStatus(ctypes.byref(status))
        if not ok:
            return None
        # ACLineStatus: 0 = offline (battery), 1 = online (AC), 255 (-1 signed) = unknown
        ac = status.ACLineStatus & 0xFF
        if ac == 0:
            return True
        if ac == 1:
            return False
        return None
    except (OSError, AttributeError):
        return None


def is_taskbar_light_theme() -> bool:
    """Detect whether Windows taskbar uses light theme (to pick contrasting tray icon)."""
    if sys.platform != "win32":
        return False
    try:
        import winreg

        path = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_READ) as key:
            val, _ = winreg.QueryValueEx(key, "SystemUsesLightTheme")
            return bool(val)
    except OSError:
        return False
