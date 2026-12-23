"""Configuration persistence and optional Windows autostart registry helper."""

from __future__ import annotations

import dataclasses
import json
import os
import sys
from pathlib import Path
from typing import Any

from .policy import INTERVALS

CONFIG_DIR_NAME = "remote-gpu-monitor-windows"
CONFIG_FILE_NAME = "config.json"
RUN_REG_PATH = r"Software\Microsoft\Windows\CurrentVersion\Run"
RUN_REG_VALUE = "RemoteGpuMonitorWindows"


def default_config_path() -> Path:
    appdata = os.environ.get("APPDATA") or str(Path.home() / "AppData" / "Roaming")
    return Path(appdata) / CONFIG_DIR_NAME / CONFIG_FILE_NAME


@dataclasses.dataclass
class AppConfig:
    display_name: str = "Remote GPU"
    primary_host: str = ""
    fallback_host: str = ""
    ssh_config_path: str = ""
    ssh_executable: str = ""
    refresh_interval: int = 60
    power_aware: bool = True
    battery_interval: int = 300
    ui_language: str = "zh"
    appearance: str = "dark"
    auto_start: bool = False

    def normalized(self) -> "AppConfig":
        return AppConfig(
            display_name=self.display_name.strip() or "Remote GPU",
            primary_host=self.primary_host.strip(),
            fallback_host=self.fallback_host.strip(),
            ssh_config_path=self.ssh_config_path.strip(),
            ssh_executable=self.ssh_executable.strip(),
            refresh_interval=self.refresh_interval if self.refresh_interval in INTERVALS else 60,
            power_aware=bool(self.power_aware),
            battery_interval=self.battery_interval if self.battery_interval in INTERVALS else 300,
            ui_language="en" if self.ui_language == "en" else "zh",
            appearance="light" if self.appearance == "light" else "dark",
            auto_start=bool(self.auto_start),
        )

    def to_dict(self) -> dict[str, Any]:
        return dataclasses.asdict(self.normalized())

    @classmethod
    def from_dict(cls, data: dict[str, Any]) -> "AppConfig":
        if not isinstance(data, dict):
            return cls()
        kwargs: dict[str, Any] = {}
        for field in dataclasses.fields(cls):
            if field.name not in data:
                continue
            val = data[field.name]
            if field.name in ("refresh_interval", "battery_interval"):
                try:
                    kwargs[field.name] = int(val)
                except (TypeError, ValueError):
                    continue
            elif field.name in ("power_aware", "auto_start"):
                kwargs[field.name] = bool(val)
            else:
                kwargs[field.name] = str(val) if val is not None else ""
        return cls(**kwargs).normalized()


class ConfigStore:
    """Thread-safe JSON config store."""

    def __init__(self, path: Path | None = None) -> None:
        self.path = path or default_config_path()

    def load(self) -> AppConfig:
        try:
            raw = self.path.read_text(encoding="utf-8")
            data = json.loads(raw)
            return AppConfig.from_dict(data)
        except (OSError, json.JSONDecodeError, ValueError):
            return AppConfig()

    def save(self, config: AppConfig) -> AppConfig:
        normalized = config.normalized()
        self.path.parent.mkdir(parents=True, exist_ok=True)
        tmp_path = self.path.with_suffix(self.path.suffix + ".tmp")
        tmp_path.write_text(
            json.dumps(normalized.to_dict(), ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
        os.replace(tmp_path, self.path)
        return normalized


def build_autostart_command() -> str:
    """Build command line to launch the app hidden at Windows logon."""
    entry = Path(__file__).resolve().parent.parent / "main.py"
    exe = Path(sys.executable)
    pythonw = exe.with_name("pythonw.exe")
    launcher = pythonw if pythonw.exists() else exe
    return f'"{launcher}" "{entry}"'


def set_windows_autostart(enabled: bool, command: str | None = None) -> bool:
    """Enable or disable HKCU Run entry. Only called on explicit user action."""
    if sys.platform != "win32":
        return False
    try:
        import winreg

        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_REG_PATH, 0, winreg.KEY_SET_VALUE) as key:
            if enabled:
                cmd = command or build_autostart_command()
                winreg.SetValueEx(key, RUN_REG_VALUE, 0, winreg.REG_SZ, cmd)
            else:
                try:
                    winreg.DeleteValue(key, RUN_REG_VALUE)
                except FileNotFoundError:
                    pass
        return True
    except OSError:
        return False


def get_windows_autostart() -> bool:
    if sys.platform != "win32":
        return False
    try:
        import winreg

        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_REG_PATH, 0, winreg.KEY_READ) as key:
            val, _ = winreg.QueryValueEx(key, RUN_REG_VALUE)
            return bool(val)
    except OSError:
        return False
