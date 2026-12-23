"""Application entry coordinator wiring TrayIcon, Monitor, Popup, and Settings."""

from __future__ import annotations

import queue
import sys
import tkinter as tk
from pathlib import Path
from tkinter import messagebox
from typing import Callable

from .config import AppConfig, ConfigStore
from .formatters import format_copy_text, format_tray_tooltip
from .i18n import tr
from .monitor import Monitor
from .popup import GpuPopupWindow
from .power import is_taskbar_light_theme
from .settings_ui import SettingsWindow
from .theme import enable_dpi_awareness
from .tray import MenuItem, SingleInstanceLock, TrayIcon


def assets_dir() -> Path:
    return Path(__file__).resolve().parent.parent / "assets"


def pick_tray_icon() -> Path:
    base = assets_dir()
    if is_taskbar_light_theme():
        dark_ico = base / "tray_dark.ico"
        if dark_ico.exists():
            return dark_ico
    light_ico = base / "tray_light.ico"
    return light_ico if light_ico.exists() else base / "app.ico"


class RemoteGpuApp:
    def __init__(self, *, open_panel: bool = False, open_settings: bool = False) -> None:
        self._store = ConfigStore()
        self._config = self._store.load()
        self._ui_queue: queue.Queue[Callable[[], None]] = queue.Queue()
        self._open_panel_on_start = open_panel
        self._open_settings_on_start = open_settings
        self._quitting = False

        self._root = tk.Tk()
        self._root.withdraw()
        app_ico = assets_dir() / "app.ico"
        if app_ico.exists():
            try:
                self._root.iconbitmap(str(app_ico))
            except tk.TclError:
                pass

        self._monitor = Monitor(
            config=self._config,
            on_change=lambda: self._enqueue(self._on_monitor_change),
        )
        self._popup = GpuPopupWindow(
            root=self._root,
            get_status=self._monitor.status,
            on_refresh=self._monitor.refresh,
            on_toggle_pause=self._toggle_pause,
            on_stop=self._monitor.pause,
            on_set_interval=self._set_interval,
            on_open_settings=self._open_settings,
            on_exit=self.quit,
        )
        self._settings = SettingsWindow(
            root=self._root,
            icon_path=app_ico if app_ico.exists() else None,
            get_config=lambda: self._config,
            on_save=self._apply_config,
        )
        self._tray = TrayIcon(
            icon_path=pick_tray_icon(),
            tooltip=format_tray_tooltip(self._monitor.status(), self._config.ui_language),
            on_left_click=lambda x, y: self._enqueue(lambda: self._popup.toggle(x, y)),
            menu_builder=self._build_tray_menu,
        )

    def _enqueue(self, fn: Callable[[], None]) -> None:
        self._ui_queue.put(fn)

    def _pump_queue(self) -> None:
        if self._quitting:
            return
        while True:
            try:
                fn = self._ui_queue.get_nowait()
            except queue.Empty:
                break
            try:
                fn()
            except Exception:  # noqa: BLE001
                pass
        self._root.after(80, self._pump_queue)

    def _on_monitor_change(self) -> None:
        status = self._monitor.status()
        self._tray.set_tooltip(format_tray_tooltip(status, status.config.ui_language))
        if self._popup.visible:
            self._popup.render()

    def _toggle_pause(self) -> None:
        if self._monitor.status().paused:
            self._monitor.resume()
        else:
            self._monitor.pause()

    def _set_interval(self, seconds: int) -> None:
        new_cfg = AppConfig(**{**self._config.to_dict(), "refresh_interval": seconds}).normalized()
        self._apply_config(new_cfg)

    def _apply_config(self, cfg: AppConfig) -> None:
        self._config = self._store.save(cfg)
        self._monitor.configure(self._config)
        self._on_monitor_change()

    def _open_settings(self) -> None:
        self._settings.open()

    def _copy_status(self) -> None:
        status = self._monitor.status()
        text = format_copy_text(status, status.config.ui_language)
        self._root.clipboard_clear()
        self._root.clipboard_append(text)
        self._root.update_idletasks()

    def _build_tray_menu(self) -> list[MenuItem]:
        status = self._monitor.status()
        lang = status.config.ui_language
        can_refresh = (not status.paused) and bool(status.config.primary_host)
        return [
            MenuItem(
                tr(lang, "showPanel"),
                lambda: self._enqueue(self._popup.show),
            ),
            MenuItem(separator=True),
            MenuItem(
                tr(lang, "refreshNow"),
                lambda: self._enqueue(self._monitor.refresh),
                enabled=can_refresh,
            ),
            MenuItem(
                tr(lang, "resume" if status.paused else "pause"),
                lambda: self._enqueue(self._toggle_pause),
            ),
            MenuItem(
                tr(lang, "copyStatus"),
                lambda: self._enqueue(self._copy_status),
            ),
            MenuItem(separator=True),
            MenuItem(
                tr(lang, "connectionSettings"),
                lambda: self._enqueue(self._open_settings),
            ),
            MenuItem(
                tr(lang, "stop"),
                lambda: self._enqueue(self._monitor.pause),
            ),
            MenuItem(separator=True),
            MenuItem(
                tr(lang, "exit"),
                lambda: self._enqueue(self.quit),
            ),
        ]

    def run(self) -> int:
        self._tray.start()
        self._monitor.start()
        self._pump_queue()

        if self._open_settings_on_start or (self._open_panel_on_start and not self._config.primary_host):
            self._root.after(150, self._open_settings)
        elif self._open_panel_on_start:
            self._root.after(150, self._popup.show)
        elif not self._config.primary_host:
            # First run without a configured host: open Settings gently so the user knows where to start.
            self._root.after(200, self._open_settings)

        try:
            self._root.mainloop()
        finally:
            self._cleanup()
        return 0

    def quit(self) -> None:
        if self._quitting:
            return
        self._quitting = True
        self._cleanup()
        try:
            self._root.quit()
            self._root.destroy()
        except tk.TclError:
            pass

    def _cleanup(self) -> None:
        self._monitor.stop()
        self._settings.close()
        self._popup.destroy()
        self._tray.stop()


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    enable_dpi_awareness()

    lock = SingleInstanceLock()
    if not lock.acquire():
        root = tk.Tk()
        root.withdraw()
        cfg = ConfigStore().load()
        messagebox.showinfo(tr(cfg.ui_language, "appTitle"), tr(cfg.ui_language, "alreadyRunning"))
        root.destroy()
        return 0

    try:
        app = RemoteGpuApp(
            open_panel="--show" in args,
            open_settings="--settings" in args,
        )
        return app.run()
    finally:
        lock.release()
