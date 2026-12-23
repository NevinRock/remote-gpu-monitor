"""Settings window mirroring prefs.js with live connection test."""

from __future__ import annotations

import threading
import tkinter as tk
import webbrowser
from pathlib import Path
from tkinter import filedialog
from typing import Callable

from . import REPO_URL
from .collector import Collector
from .config import AppConfig, set_windows_autostart
from .i18n import APPEARANCES, LANGUAGES, tr
from .policy import INTERVALS
from .theme import Theme, apply_dwm_attributes, get_theme, ui_font


class SettingsWindow:
    """Preferences dialog with instant theme/language switch and async SSH test."""

    def __init__(
        self,
        root: tk.Tk,
        icon_path: Path | None,
        get_config: Callable[[], AppConfig],
        on_save: Callable[[AppConfig], None],
    ) -> None:
        self._root = root
        self._icon_path = icon_path
        self._get_config = get_config
        self._on_save = on_save
        self._collector = Collector()
        self._win: tk.Toplevel | None = None
        self._testing = False
        self._test_state: tuple[str, str] = ("ready", "")
        self._draft: AppConfig | None = None
        self._vars: dict[str, tk.Variable] = {}

    def open(self) -> None:
        if self._win is not None and self._win.winfo_exists():
            self._win.deiconify()
            self._win.lift()
            self._win.focus_force()
            return

        self._draft = self._get_config().normalized()
        self._test_state = ("ready", "")
        win = tk.Toplevel(self._root)
        self._win = win
        win.resizable(False, False)
        win.protocol("WM_DELETE_WINDOW", self._close)
        if self._icon_path and self._icon_path.exists():
            try:
                win.iconbitmap(str(self._icon_path))
            except tk.TclError:
                pass

        self._vars = {
            "ui_language": tk.StringVar(value=self._draft.ui_language),
            "appearance": tk.StringVar(value=self._draft.appearance),
            "display_name": tk.StringVar(value=self._draft.display_name),
            "primary_host": tk.StringVar(value=self._draft.primary_host),
            "fallback_host": tk.StringVar(value=self._draft.fallback_host),
            "ssh_config_path": tk.StringVar(value=self._draft.ssh_config_path),
            "ssh_executable": tk.StringVar(value=self._draft.ssh_executable),
            "refresh_interval": tk.IntVar(value=self._draft.refresh_interval),
            "battery_interval": tk.IntVar(value=self._draft.battery_interval),
            "power_aware": tk.BooleanVar(value=self._draft.power_aware),
            "auto_start": tk.BooleanVar(value=self._draft.auto_start),
        }

        self._saved_message = ""
        self._render()
        win.update_idletasks()
        # Center on screen
        sw = win.winfo_screenwidth()
        sh = win.winfo_screenheight()
        ww = win.winfo_reqwidth()
        wh = win.winfo_reqheight()
        win.geometry(f"+{(sw - ww) // 2}+{max(40, (sh - wh) // 2)}")
        win.deiconify()
        win.lift()
        win.focus_force()

    def close(self) -> None:
        self._close()

    def _close(self) -> None:
        self._collector.cancel()
        if self._win is not None:
            try:
                self._win.destroy()
            except tk.TclError:
                pass
            self._win = None

    def _current_draft(self) -> AppConfig:
        return AppConfig(
            display_name=str(self._vars["display_name"].get()),
            primary_host=str(self._vars["primary_host"].get()),
            fallback_host=str(self._vars["fallback_host"].get()),
            ssh_config_path=str(self._vars["ssh_config_path"].get()),
            ssh_executable=str(self._vars["ssh_executable"].get()),
            refresh_interval=int(self._vars["refresh_interval"].get()),
            battery_interval=int(self._vars["battery_interval"].get()),
            power_aware=bool(self._vars["power_aware"].get()),
            ui_language=str(self._vars["ui_language"].get()),
            appearance=str(self._vars["appearance"].get()),
            auto_start=bool(self._vars["auto_start"].get()),
        ).normalized()

    def _render(self) -> None:
        win = self._win
        if win is None or not win.winfo_exists():
            return
        lang = str(self._vars["ui_language"].get())
        appearance = str(self._vars["appearance"].get())
        theme = get_theme(appearance)

        win.title(f"{tr(lang, 'appTitle')} — {tr(lang, 'connectionSettings').rstrip('…')}")
        win.configure(bg=theme.bg)
        apply_dwm_attributes(win, dark=(theme.name == "dark"), rounded=True)

        for child in win.winfo_children():
            child.destroy()

        outer = tk.Frame(win, bg=theme.bg, padx=18, pady=14)
        outer.pack(fill="both", expand=True)

        # --- Appearance ---
        self._section_title(outer, tr(lang, "appearance"), theme)
        app_card = self._card(outer, theme)
        self._option_row(
            app_card,
            tr(lang, "language"),
            self._vars["ui_language"],
            [("zh", "中文"), ("en", "English")],
            theme,
            on_change=self._on_instant_appearance_change,
        )
        self._option_row(
            app_card,
            tr(lang, "theme"),
            self._vars["appearance"],
            [(a, tr(lang, a)) for a in APPEARANCES],
            theme,
            on_change=self._on_instant_appearance_change,
        )

        # --- Connection ---
        self._section_title(outer, tr(lang, "connection"), theme, top_pad=12)
        tk.Label(
            outer,
            text=tr(lang, "connectionHint"),
            font=ui_font(8),
            fg=theme.muted,
            bg=theme.bg,
            anchor="w",
            justify="left",
            wraplength=460,
        ).pack(fill="x", pady=(0, 6))

        conn_card = self._card(outer, theme)
        self._entry_row(conn_card, tr(lang, "displayName"), self._vars["display_name"], theme)
        self._entry_row(conn_card, tr(lang, "primaryHost"), self._vars["primary_host"], theme)
        self._entry_row(conn_card, tr(lang, "fallbackHost"), self._vars["fallback_host"], theme)
        self._entry_row(
            conn_card,
            tr(lang, "sshConfigPath"),
            self._vars["ssh_config_path"],
            theme,
            browse=lambda: self._browse_file(
                "ssh_config_path",
                tr(lang, "selectSshConfig"),
                [(tr(lang, "filterAllFiles"), "*.*")],
            ),
            browse_label=tr(lang, "browse"),
        )
        self._entry_row(
            conn_card,
            tr(lang, "sshExecutable"),
            self._vars["ssh_executable"],
            theme,
            browse=lambda: self._browse_file(
                "ssh_executable",
                tr(lang, "selectSshExe"),
                [(tr(lang, "filterExeFiles"), "*.exe"), (tr(lang, "filterAllFiles"), "*.*")],
            ),
            browse_label=tr(lang, "browse"),
        )

        # Test connection row
        test_row = tk.Frame(conn_card, bg=theme.surface, pady=4)
        test_row.pack(fill="x")
        test_info = tk.Frame(test_row, bg=theme.surface)
        test_info.pack(side="left", fill="x", expand=True)
        tk.Label(
            test_info,
            text=tr(lang, "testConnection"),
            font=ui_font(9, "bold"),
            fg=theme.text,
            bg=theme.surface,
            anchor="w",
        ).pack(fill="x")

        status_kind, status_msg = self._test_state
        if self._testing:
            subtitle = tr(lang, "testing")
            sub_color = theme.status_warn
        elif status_kind == "success":
            subtitle = status_msg
            sub_color = theme.status_ok
        elif status_kind == "error":
            subtitle = status_msg
            sub_color = theme.status_err
        else:
            subtitle = tr(lang, "testHint")
            sub_color = theme.muted

        tk.Label(
            test_info,
            text=subtitle,
            font=ui_font(8),
            fg=sub_color,
            bg=theme.surface,
            anchor="w",
            justify="left",
            wraplength=340,
        ).pack(fill="x")

        test_btn = self._button(
            test_row,
            tr(lang, "test"),
            theme,
            self._start_test,
            enabled=not self._testing,
        )
        test_btn.pack(side="right", padx=(10, 0))

        # --- Polling ---
        self._section_title(outer, tr(lang, "polling"), theme, top_pad=12)
        poll_card = self._card(outer, theme)
        self._option_row(
            poll_card,
            tr(lang, "baseInterval"),
            self._vars["refresh_interval"],
            [(s, tr(lang, "secondsOption", seconds=s)) for s in INTERVALS],
            theme,
            is_int=True,
        )
        self._option_row(
            poll_card,
            tr(lang, "batteryInterval"),
            self._vars["battery_interval"],
            [(s, tr(lang, "secondsOption", seconds=s)) for s in INTERVALS],
            theme,
            is_int=True,
        )
        self._check_row(
            poll_card,
            tr(lang, "powerAware"),
            tr(lang, "powerAwareHint"),
            self._vars["power_aware"],
            theme,
        )

        # --- Windows Options ---
        self._section_title(outer, tr(lang, "windowsOptions"), theme, top_pad=12)
        win_card = self._card(outer, theme)
        self._check_row(
            win_card,
            tr(lang, "autoStart"),
            tr(lang, "autoStartHint"),
            self._vars["auto_start"],
            theme,
        )

        # --- Project ---
        self._section_title(outer, tr(lang, "project"), theme, top_pad=12)
        proj_card = self._card(outer, theme)
        proj_row = tk.Frame(proj_card, bg=theme.surface)
        proj_row.pack(fill="x")
        proj_left = tk.Frame(proj_row, bg=theme.surface)
        proj_left.pack(side="left", fill="x", expand=True)
        tk.Label(
            proj_left,
            text=tr(lang, "website"),
            font=ui_font(9),
            fg=theme.text,
            bg=theme.surface,
            anchor="w",
        ).pack(fill="x")
        tk.Label(
            proj_left,
            text=REPO_URL,
            font=ui_font(8),
            fg=theme.muted,
            bg=theme.surface,
            anchor="w",
        ).pack(fill="x")
        self._button(
            proj_row,
            tr(lang, "openGitHub"),
            theme,
            lambda: webbrowser.open(REPO_URL),
        ).pack(side="right", padx=(10, 0))

        # --- Footer ---
        footer = tk.Frame(outer, bg=theme.bg)
        footer.pack(fill="x", pady=(14, 0))

        if self._saved_message:
            tk.Label(
                footer,
                text=self._saved_message,
                font=ui_font(8, "bold"),
                fg=theme.status_ok,
                bg=theme.bg,
            ).pack(side="left")

        self._button(footer, tr(lang, "close"), theme, self._close).pack(side="right")
        save_btn = self._button(footer, tr(lang, "save"), theme, self._save, primary=True)
        save_btn.pack(side="right", padx=(0, 8))

    def _on_instant_appearance_change(self) -> None:
        cfg = self._current_draft()
        self._on_save(cfg)
        self._render()

    def _save(self) -> None:
        cfg = self._current_draft()
        prev = self._get_config()
        lang = cfg.ui_language
        autostart_ok = True
        if cfg.auto_start != prev.auto_start:
            autostart_ok = set_windows_autostart(cfg.auto_start)
        self._on_save(cfg)
        self._saved_message = tr(lang, "savedHint" if autostart_ok else "autoStartError")
        self._render()

    def _browse_file(self, key: str, title: str, filetypes: list[tuple[str, str]]) -> None:
        path = filedialog.askopenfilename(parent=self._win, title=title, filetypes=filetypes)
        if path:
            self._vars[key].set(path)

    def _start_test(self) -> None:
        if self._testing:
            return
        cfg = self._current_draft()
        lang = cfg.ui_language
        if not cfg.primary_host:
            self._test_state = ("error", tr(lang, "enterHost"))
            self._render()
            return

        self._testing = True
        self._test_state = ("testing", "")
        self._render()

        def _worker() -> None:
            try:
                route = "primary"
                try:
                    gpus = self._collector.collect(cfg, cfg.primary_host)
                except Exception as first_err:  # noqa: BLE001
                    if not cfg.fallback_host:
                        raise first_err
                    gpus = self._collector.collect(cfg, cfg.fallback_host)
                    route = "fallback"
                msg = tr(
                    lang,
                    "testSuccess",
                    route=tr(lang, "fallbackRoute" if route == "fallback" else "primaryRoute"),
                    count=len(gpus),
                    name=gpus[0].name,
                )
                result = ("success", msg)
            except Exception as exc:  # noqa: BLE001
                code = getattr(exc, "code", "ERROR")
                result = ("error", f"{code}: {str(exc)[:180]}")

            def _done() -> None:
                self._testing = False
                self._test_state = result
                if self._win is not None and self._win.winfo_exists():
                    self._render()

            self._root.after(0, _done)

        threading.Thread(target=_worker, name="ssh-test", daemon=True).start()

    @staticmethod
    def _section_title(parent: tk.Misc, text: str, theme: Theme, top_pad: int = 0) -> None:
        tk.Label(
            parent,
            text=text,
            font=ui_font(9, "bold"),
            fg=theme.title,
            bg=theme.bg,
            anchor="w",
        ).pack(fill="x", pady=(top_pad, 4))

    @staticmethod
    def _card(parent: tk.Misc, theme: Theme) -> tk.Frame:
        card = tk.Frame(
            parent,
            bg=theme.surface,
            highlightbackground=theme.border,
            highlightthickness=1,
            padx=12,
            pady=8,
        )
        card.pack(fill="x")
        return card

    @staticmethod
    def _entry_row(
        parent: tk.Frame,
        label_text: str,
        var: tk.Variable,
        theme: Theme,
        *,
        browse: Callable[[], None] | None = None,
        browse_label: str = "…",
    ) -> None:
        row = tk.Frame(parent, bg=theme.surface, pady=3)
        row.pack(fill="x")
        tk.Label(
            row,
            text=label_text,
            font=ui_font(8),
            fg=theme.text,
            bg=theme.surface,
            width=20,
            anchor="w",
        ).pack(side="left")

        entry = tk.Entry(
            row,
            textvariable=var,
            font=ui_font(9),
            bg=theme.input_bg,
            fg=theme.input_fg,
            insertbackground=theme.input_fg,
            relief="flat",
            highlightbackground=theme.border,
            highlightcolor=theme.accent_blue,
            highlightthickness=1,
            width=28 if browse is None else 21,
        )
        entry.pack(side="left", fill="x", expand=True, ipady=3)

        if browse is not None:
            btn = SettingsWindow._button(row, browse_label, theme, browse)
            btn.pack(side="left", padx=(6, 0))

    @staticmethod
    def _option_row(
        parent: tk.Frame,
        label_text: str,
        var: tk.Variable,
        options: list[tuple[object, str]],
        theme: Theme,
        *,
        is_int: bool = False,
        on_change: Callable[[], None] | None = None,
    ) -> None:
        row = tk.Frame(parent, bg=theme.surface, pady=3)
        row.pack(fill="x")
        tk.Label(
            row,
            text=label_text,
            font=ui_font(8),
            fg=theme.text,
            bg=theme.surface,
            width=20,
            anchor="w",
        ).pack(side="left")

        btn_group = tk.Frame(row, bg=theme.surface)
        btn_group.pack(side="left", fill="x", expand=True)

        current = int(var.get()) if is_int else str(var.get())
        group_btns: list[tuple[object, tk.Button]] = []
        for val, lbl in options:
            selected = val == current

            def _pick(v: object = val) -> None:
                var.set(v)  # type: ignore[arg-type]
                if on_change:
                    on_change()
                else:
                    # Update button styles in place
                    for b_val, b in group_btns:
                        active = b_val == v
                        b.configure(
                            bg=theme.accent_blue if active else theme.btn_bg,
                            fg="#ffffff" if active else theme.text,
                            font=ui_font(8, "bold" if active else "normal"),
                        )

            btn = tk.Button(
                btn_group,
                text=lbl,
                command=_pick,
                font=ui_font(8, "bold" if selected else "normal"),
                bg=theme.accent_blue if selected else theme.btn_bg,
                fg="#ffffff" if selected else theme.text,
                activebackground=theme.accent_blue,
                activeforeground="#ffffff",
                relief="flat",
                bd=0,
                padx=10,
                pady=4,
                cursor="hand2",
            )
            btn.pack(side="left", padx=(0, 6))
            group_btns.append((val, btn))

    @staticmethod
    def _check_row(
        parent: tk.Frame,
        label_text: str,
        hint: str,
        var: tk.Variable,
        theme: Theme,
    ) -> None:
        row = tk.Frame(parent, bg=theme.surface, pady=4)
        row.pack(fill="x")
        cb = tk.Checkbutton(
            row,
            text=label_text,
            variable=var,
            font=ui_font(9),
            bg=theme.surface,
            fg=theme.text,
            selectcolor=theme.input_bg,
            activebackground=theme.surface,
            activeforeground=theme.title,
            anchor="w",
        )
        cb.pack(fill="x")
        tk.Label(
            row,
            text=hint,
            font=ui_font(8),
            fg=theme.muted,
            bg=theme.surface,
            anchor="w",
            wraplength=420,
            justify="left",
        ).pack(fill="x", padx=(24, 0))

    @staticmethod
    def _button(
        parent: tk.Misc,
        text: str,
        theme: Theme,
        command: Callable[[], None],
        *,
        enabled: bool = True,
        primary: bool = False,
    ) -> tk.Button:
        bg = theme.accent_blue if primary else theme.btn_bg
        fg = "#ffffff" if primary else (theme.text if enabled else theme.muted)
        hover = "#3b8ae3" if primary else theme.btn_hover
        btn = tk.Button(
            parent,
            text=text,
            command=command,
            font=ui_font(8, "bold" if primary else "normal"),
            bg=bg,
            fg=fg,
            activebackground=hover,
            activeforeground=fg,
            relief="flat",
            bd=0,
            padx=12,
            pady=5,
            cursor="hand2" if enabled else "arrow",
            state="normal" if enabled else "disabled",
        )
        if enabled:
            btn.bind("<Enter>", lambda _e: btn.configure(bg=hover))
            btn.bind("<Leave>", lambda _e: btn.configure(bg=bg))
        return btn
