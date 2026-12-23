"""Floating tray popover panel displaying live GPU cards and controls."""

from __future__ import annotations

import time
import tkinter as tk
from typing import Callable

from .formatters import (
    format_copy_text,
    format_updated,
    gib,
    gib_value,
    process_summary,
    shown,
    state_text,
)
from .i18n import tr
from .monitor import MonitorState
from .parser import GpuInfo, project_path
from .policy import INTERVALS
from .theme import Theme, apply_dwm_attributes, get_theme, mono_font, ui_font
from .tray import get_cursor_pos, get_work_area

PANEL_WIDTH = 420
BAR_WIDTH = 310
MAX_SCROLL_HEIGHT = 440


class GpuPopupWindow:
    """Frameless topmost popover anchored near the Windows system tray."""

    def __init__(
        self,
        root: tk.Tk,
        get_status: Callable[[], MonitorState],
        on_refresh: Callable[[], None],
        on_toggle_pause: Callable[[], None],
        on_stop: Callable[[], None],
        on_set_interval: Callable[[int], None],
        on_open_settings: Callable[[], None],
        on_exit: Callable[[], None],
    ) -> None:
        self._root = root
        self._get_status = get_status
        self._on_refresh = on_refresh
        self._on_toggle_pause = on_toggle_pause
        self._on_stop = on_stop
        self._on_set_interval = on_set_interval
        self._on_open_settings = on_open_settings
        self._on_exit = on_exit

        self._expanded_gpus: set[str] = set()
        self._error_expanded = False
        self._pinned = False
        self._visible = False
        self._menu_open = False
        self._last_toggle_ts = 0.0
        self._age_job: str | None = None
        self._toast_job: str | None = None
        self._updated_label: tk.Label | None = None
        self._toast_label: tk.Label | None = None
        self._canvas: tk.Canvas | None = None
        self._interval_menu_win: tk.Menu | None = None

        self._win = tk.Toplevel(root)
        self._win.withdraw()
        self._win.overrideredirect(True)
        self._win.attributes("-topmost", True)
        self._win.bind("<Escape>", lambda _e: self.hide())
        self._win.bind("<FocusOut>", self._handle_focus_out)

        self._container = tk.Frame(self._win, highlightthickness=1)
        self._container.pack(fill="both", expand=True)

        self._scroll_pos = 0.0

    @property
    def visible(self) -> bool:
        return self._visible

    def toggle(self, anchor_x: int | None = None, anchor_y: int | None = None) -> None:
        self._last_toggle_ts = time.monotonic()
        if self._visible:
            self.hide()
        else:
            self.show(anchor_x, anchor_y)

    def show(self, anchor_x: int | None = None, anchor_y: int | None = None) -> None:
        self._visible = True
        self.render()
        if anchor_x is None or anchor_y is None:
            anchor_x, anchor_y = get_cursor_pos()
        self._position_near(anchor_x, anchor_y)
        self._win.deiconify()
        self._win.lift()
        status = self._get_status()
        apply_dwm_attributes(self._win, dark=(status.config.appearance != "light"), rounded=True)
        try:
            self._win.focus_force()
        except tk.TclError:
            pass
        self._schedule_age_tick()

    def hide(self) -> None:
        if not self._visible:
            return
        self._visible = False
        self._cancel_age_tick()
        self._win.withdraw()

    def destroy(self) -> None:
        self._cancel_age_tick()
        if self._toast_job:
            try:
                self._root.after_cancel(self._toast_job)
            except tk.TclError:
                pass
            self._toast_job = None
        try:
            self._win.destroy()
        except tk.TclError:
            pass

    def _handle_focus_out(self, _event: tk.Event) -> None:
        if not self._visible or self._pinned or self._menu_open:
            return
        # Avoid fighting with the tray icon click that toggles this window.
        if time.monotonic() - self._last_toggle_ts < 0.25:
            return
        self._root.after(120, self._maybe_auto_hide)

    def _maybe_auto_hide(self) -> None:
        if not self._visible or self._pinned or self._menu_open:
            return
        if time.monotonic() - self._last_toggle_ts < 0.25:
            return
        try:
            focused = self._win.focus_get()
        except (tk.TclError, KeyError):
            focused = None
        if focused is None:
            self.hide()

    def _cancel_age_tick(self) -> None:
        if self._age_job:
            try:
                self._root.after_cancel(self._age_job)
            except tk.TclError:
                pass
            self._age_job = None

    def _schedule_age_tick(self) -> None:
        self._cancel_age_tick()
        if not self._visible:
            return
        self._update_age_label()
        self._age_job = self._root.after(1000, self._schedule_age_tick)

    def _update_age_label(self) -> None:
        lbl = self._updated_label
        if lbl is None or not lbl.winfo_exists():
            return
        status = self._get_status()
        if status.snapshot:
            lbl.configure(text=format_updated(status, status.config.ui_language))

    def _position_near(self, anchor_x: int, anchor_y: int) -> None:
        self._win.update_idletasks()
        req_w = max(PANEL_WIDTH, self._win.winfo_reqwidth())
        left, top, right, bottom = get_work_area()
        max_h = max(240, bottom - top - 24)
        req_h = min(self._win.winfo_reqheight(), max_h)

        # Anchor horizontally around tray click, clamped inside work area.
        x = anchor_x - req_w + 48
        if x + req_w > right - 8:
            x = right - req_w - 8
        if x < left + 8:
            x = left + 8

        # Anchor above taskbar when near bottom; otherwise just below cursor.
        if anchor_y >= bottom - 80:
            y = bottom - req_h - 8
        else:
            y = min(anchor_y + 12, bottom - req_h - 8)
        if y < top + 8:
            y = top + 8

        self._win.geometry(f"{req_w}x{req_h}+{x}+{y}")

    def render(self) -> None:
        if not self._visible:
            return

        # Save previous scroll position if canvas existed.
        if self._canvas is not None and self._canvas.winfo_exists():
            try:
                self._scroll_pos = self._canvas.yview()[0]
            except tk.TclError:
                self._scroll_pos = 0.0

        status = self._get_status()
        lang = status.config.ui_language
        theme = get_theme(status.config.appearance)

        self._updated_label = None
        self._toast_label = None
        self._canvas = None

        for child in self._container.winfo_children():
            child.destroy()

        self._container.configure(
            bg=theme.bg,
            highlightbackground=theme.border,
            highlightcolor=theme.border,
        )
        self._win.configure(bg=theme.bg)

        # --- Header ---
        header = tk.Frame(self._container, bg=theme.bg, padx=14, pady=10)
        header.pack(fill="x")

        state_lbl = state_text(lang, status.state)
        summary = (
            tr(lang, "gpuCount", count=len(status.snapshot.gpus))
            if status.snapshot
            else state_lbl
        )
        dot_color = self._state_dot_color(status, theme)

        title_row = tk.Frame(header, bg=theme.bg)
        title_row.pack(fill="x")

        tk.Label(
            title_row,
            text="●",
            font=ui_font(9, "normal"),
            fg=dot_color,
            bg=theme.bg,
        ).pack(side="left", padx=(0, 6))

        tk.Label(
            title_row,
            text=f"{status.config.display_name} · {summary}",
            font=ui_font(10, "bold"),
            fg=theme.title,
            bg=theme.bg,
            anchor="w",
        ).pack(side="left", fill="x", expand=True)

        # Pin / close controls
        pin_text = "📌" if self._pinned else "Pin" if lang == "en" else "置顶"
        pin_btn = self._make_chip_button(
            title_row,
            text=pin_text if not self._pinned else tr(lang, "unpinWindow"),
            theme=theme,
            command=self._toggle_pin,
            active=self._pinned,
        )
        pin_btn.pack(side="right", padx=(6, 0))

        close_btn = self._make_chip_button(
            title_row,
            text="✕",
            theme=theme,
            command=self.hide,
            padx=6,
        )
        close_btn.pack(side="right")

        # Subtitle / timestamp
        if status.snapshot:
            self._updated_label = tk.Label(
                header,
                text=format_updated(status, lang),
                font=ui_font(8),
                fg=theme.muted,
                bg=theme.bg,
                anchor="w",
            )
            self._updated_label.pack(fill="x", pady=(3, 0))

            if status.stale or status.paused:
                tk.Label(
                    header,
                    text=tr(lang, "historical", state=state_lbl),
                    font=ui_font(8, "bold"),
                    fg=theme.status_warn,
                    bg=theme.bg,
                    anchor="w",
                ).pack(fill="x", pady=(2, 0))

        self._separator(self._container, theme)

        # --- Body (scrollable GPU list or empty state) ---
        if status.snapshot and status.snapshot.gpus:
            self._render_gpu_list(status.snapshot.gpus, lang, theme)
        else:
            empty = tk.Frame(self._container, bg=theme.bg, padx=14, pady=18)
            empty.pack(fill="x")
            msg = tr(lang, "noData")
            tk.Label(
                empty,
                text=msg,
                font=ui_font(9, "bold"),
                fg=theme.text,
                bg=theme.bg,
                anchor="w",
            ).pack(fill="x")
            if not status.config.primary_host:
                tk.Label(
                    empty,
                    text=tr(lang, "noHostHint"),
                    font=ui_font(8),
                    fg=theme.muted,
                    bg=theme.bg,
                    anchor="w",
                ).pack(fill="x", pady=(4, 0))

        # --- Status line & optional error details ---
        meta = tk.Frame(self._container, bg=theme.bg, padx=14, pady=6)
        meta.pack(fill="x")

        battery_str = tr(lang, "batteryMode") if status.on_battery is True else ""
        tk.Label(
            meta,
            text=tr(lang, "refreshStatus", seconds=status.interval, battery=battery_str),
            font=ui_font(8),
            fg=theme.muted,
            bg=theme.bg,
            anchor="w",
        ).pack(fill="x")

        if status.error:
            arrow = "▾" if self._error_expanded else "▸"
            err_btn = tk.Label(
                meta,
                text=f"{arrow} {tr(lang, 'errorDetails')}: {status.error.code}",
                font=ui_font(8, "bold"),
                fg=theme.status_err,
                bg=theme.bg,
                anchor="w",
                cursor="hand2",
            )
            err_btn.pack(fill="x", pady=(4, 0))
            err_btn.bind("<Button-1>", lambda _e: self._toggle_error_details())

            if self._error_expanded:
                err_box = tk.Frame(meta, bg=theme.surface, padx=8, pady=6)
                err_box.pack(fill="x", pady=(4, 0))
                tk.Label(
                    err_box,
                    text=status.error.message,
                    font=mono_font(8),
                    fg=theme.text,
                    bg=theme.surface,
                    justify="left",
                    anchor="w",
                    wraplength=PANEL_WIDTH - 52,
                ).pack(fill="x")

        self._toast_label = tk.Label(
            meta,
            text="",
            font=ui_font(8, "bold"),
            fg=theme.toast_fg,
            bg=theme.toast_bg,
            padx=8,
            pady=3,
        )

        self._separator(self._container, theme)

        # --- Action buttons ---
        self._render_actions(status, lang, theme)

        # Re-clamp window height after content changes.
        if self._visible:
            self._win.update_idletasks()
            x = self._win.winfo_x()
            y = self._win.winfo_y()
            left, top, right, bottom = get_work_area()
            max_h = max(240, bottom - top - 24)
            req_w = max(PANEL_WIDTH, self._win.winfo_reqwidth())
            req_h = min(self._win.winfo_reqheight(), max_h)
            if y + req_h > bottom - 8:
                y = max(top + 8, bottom - req_h - 8)
            if x + req_w > right - 8:
                x = max(left + 8, right - req_w - 8)
            self._win.geometry(f"{req_w}x{req_h}+{x}+{y}")
            apply_dwm_attributes(self._win, dark=(theme.name == "dark"), rounded=True)

    def _render_gpu_list(self, gpus: tuple[GpuInfo, ...], lang: str, theme: Theme) -> None:
        wrapper = tk.Frame(self._container, bg=theme.bg)
        wrapper.pack(fill="both", expand=True)

        canvas = tk.Canvas(
            wrapper,
            bg=theme.bg,
            highlightthickness=0,
            bd=0,
            width=PANEL_WIDTH - 2,
        )
        scrollbar = tk.Scrollbar(
            wrapper,
            orient="vertical",
            command=canvas.yview,
            width=8,
            bg=theme.bg,
            troughcolor=theme.bg,
            activebackground=theme.muted,
            highlightthickness=0,
            bd=0,
        )
        inner = tk.Frame(canvas, bg=theme.bg, padx=10, pady=6)
        inner_id = canvas.create_window((0, 0), window=inner, anchor="nw")

        for idx, gpu in enumerate(gpus):
            self._render_gpu_card(inner, gpu, lang, theme)
            if idx < len(gpus) - 1:
                spacer = tk.Frame(inner, bg=theme.bg, height=4)
                spacer.pack(fill="x")

        inner.update_idletasks()
        content_h = inner.winfo_reqheight()
        left, top, right, bottom = get_work_area()
        max_h = min(MAX_SCROLL_HEIGHT, max(160, bottom - top - 240))
        visible_h = min(content_h, max_h)
        needs_scroll = content_h > max_h

        canvas.configure(
            height=visible_h,
            scrollregion=(0, 0, PANEL_WIDTH - (14 if needs_scroll else 2), content_h),
            yscrollcommand=scrollbar.set if needs_scroll else None,
        )
        canvas.itemconfigure(inner_id, width=PANEL_WIDTH - (14 if needs_scroll else 2))

        canvas.pack(side="left", fill="both", expand=True)
        if needs_scroll:
            scrollbar.pack(side="right", fill="y")

            def _on_wheel(event: tk.Event) -> None:
                delta = -1 if event.delta > 0 else 1
                canvas.yview_scroll(delta * 2, "units")

            def _bind_wheel(_e: tk.Event) -> None:
                canvas.bind_all("<MouseWheel>", _on_wheel)

            def _unbind_wheel(_e: tk.Event) -> None:
                canvas.unbind_all("<MouseWheel>")

            wrapper.bind("<Enter>", _bind_wheel)
            wrapper.bind("<Leave>", _unbind_wheel)
        else:
            self._scroll_pos = 0.0

        self._canvas = canvas
        if needs_scroll and self._scroll_pos > 0:
            self._win.after_idle(lambda: self._restore_scroll(canvas))

    def _restore_scroll(self, canvas: tk.Canvas) -> None:
        if canvas.winfo_exists():
            try:
                canvas.yview_moveto(self._scroll_pos)
            except tk.TclError:
                pass

    def _render_gpu_card(self, parent: tk.Frame, gpu: GpuInfo, lang: str, theme: Theme) -> None:
        expanded = gpu.uuid in self._expanded_gpus
        card = tk.Frame(
            parent,
            bg=theme.surface,
            padx=10,
            pady=8,
            cursor="hand2",
        )
        card.pack(fill="x")

        clickable_widgets: list[tk.Widget] = [card]

        def _register(w: tk.Widget) -> None:
            clickable_widgets.append(w)

        header = tk.Frame(card, bg=theme.surface)
        header.pack(fill="x")
        _register(header)

        arrow = "▾" if expanded else "▸"
        short_name = gpu.name
        title_lbl = tk.Label(
            header,
            text=f"{arrow} GPU {gpu.index} · {short_name}",
            font=ui_font(9, "bold"),
            fg=theme.title,
            bg=theme.surface,
            anchor="w",
        )
        title_lbl.pack(side="left", fill="x", expand=True)
        _register(title_lbl)

        pct_lbl = tk.Label(
            header,
            text=shown(gpu.utilization_percent, "%"),
            font=ui_font(9, "bold"),
            fg=theme.title,
            bg=theme.surface,
            width=5,
            anchor="e",
        )
        pct_lbl.pack(side="right")
        _register(pct_lbl)

        meta_lbl = tk.Label(
            header,
            text=f"{shown(gpu.temperature_c, '°C')} · {shown(gpu.power_w, ' W')}",
            font=ui_font(8),
            fg=theme.metadata,
            bg=theme.surface,
            anchor="e",
        )
        meta_lbl.pack(side="right", padx=(6, 4))
        _register(meta_lbl)

        # 2px GPU utilization bar (blue)
        self._render_meter(
            card,
            label_text="GPU",
            percent=gpu.utilization_percent,
            fill_color=theme.accent_blue,
            theme=theme,
            register=_register,
        )

        # 2px VRAM bar (green / orange / red)
        mem_pct = (100.0 * gpu.used_mib / gpu.total_mib) if gpu.total_mib > 0 else 0.0
        self._render_meter(
            card,
            label_text=tr(lang, "vram"),
            percent=mem_pct,
            fill_color=theme.memory_color(mem_pct),
            theme=theme,
            register=_register,
        )

        mem_text = f"{tr(lang, 'vram')} {gib_value(gpu.used_mib)} / {gib_value(gpu.total_mib)} GiB"
        free_text = f"{tr(lang, 'free')} {gib(gpu.free_mib)}"
        proc_text = tr(lang, "processCount", count=len(gpu.processes))
        sub_lbl = tk.Label(
            card,
            text=f"{mem_text}   {free_text}   {proc_text}",
            font=ui_font(8),
            fg=theme.muted,
            bg=theme.surface,
            anchor="w",
        )
        sub_lbl.pack(fill="x", pady=(4, 0))
        _register(sub_lbl)

        if expanded:
            self._separator(card, theme, pady=(7, 5))
            proc_frame = tk.Frame(card, bg=theme.surface, padx=6)
            proc_frame.pack(fill="x")
            if not gpu.processes:
                tk.Label(
                    proc_frame,
                    text=tr(lang, "noProcesses"),
                    font=ui_font(8),
                    fg=theme.muted,
                    bg=theme.surface,
                    anchor="w",
                ).pack(fill="x")
            else:
                for p_idx, proc in enumerate(gpu.processes):
                    item = tk.Frame(proc_frame, bg=theme.surface)
                    item.pack(fill="x", pady=(0 if p_idx == 0 else 6, 0))
                    tk.Label(
                        item,
                        text=process_summary(proc, lang),
                        font=ui_font(8, "bold"),
                        fg=theme.text,
                        bg=theme.surface,
                        anchor="w",
                    ).pack(fill="x")
                    proj = project_path(proc)
                    if proj:
                        tk.Label(
                            item,
                            text=proj,
                            font=ui_font(8),
                            fg=theme.project,
                            bg=theme.surface,
                            anchor="w",
                            wraplength=PANEL_WIDTH - 68,
                            justify="left",
                        ).pack(fill="x")
                    if proc.command:
                        tk.Label(
                            item,
                            text=proc.command,
                            font=mono_font(7),
                            fg=theme.muted,
                            bg=theme.surface,
                            anchor="w",
                            wraplength=PANEL_WIDTH - 68,
                            justify="left",
                        ).pack(fill="x")

        def _toggle(_e: tk.Event, uuid: str = gpu.uuid) -> None:
            if uuid in self._expanded_gpus:
                self._expanded_gpus.remove(uuid)
            else:
                self._expanded_gpus.add(uuid)
            self.render()

        def _set_hover(color: str) -> None:
            for w in clickable_widgets:
                try:
                    w.configure(bg=color)
                except tk.TclError:
                    pass

        for w in clickable_widgets:
            w.bind("<Button-1>", _toggle)
            w.bind("<Enter>", lambda _e: _set_hover(theme.surface_hover))
            w.bind("<Leave>", lambda _e: _set_hover(theme.surface))

    def _render_meter(
        self,
        parent: tk.Frame,
        label_text: str,
        percent: float | None,
        fill_color: str,
        theme: Theme,
        register: Callable[[tk.Widget], None],
    ) -> None:
        row = tk.Frame(parent, bg=theme.surface)
        row.pack(fill="x", pady=(4, 0))
        register(row)

        lbl = tk.Label(
            row,
            text=label_text,
            font=ui_font(7),
            fg=theme.muted,
            bg=theme.surface,
            width=5,
            anchor="w",
        )
        lbl.pack(side="left")
        register(lbl)

        bar = tk.Canvas(
            row,
            width=BAR_WIDTH,
            height=4,
            bg=theme.surface,
            highlightthickness=0,
            bd=0,
        )
        bar.pack(side="left", fill="x", expand=True, padx=(4, 0))
        register(bar)

        def _draw(event: tk.Event | None = None) -> None:
            w = event.width if event is not None and event.width > 10 else BAR_WIDTH
            bar.delete("all")
            bar.create_rectangle(0, 1, w, 3, fill=theme.track, outline="")
            if percent is not None:
                clamped = max(0.0, min(100.0, percent))
                fill_w = round(w * clamped / 100.0)
                if fill_w > 0:
                    bar.create_rectangle(0, 1, fill_w, 3, fill=fill_color, outline="")

        _draw()
        bar.bind("<Configure>", _draw)

    def _render_actions(self, status: MonitorState, lang: str, theme: Theme) -> None:
        actions = tk.Frame(self._container, bg=theme.bg, padx=10, pady=8)
        actions.pack(fill="x")

        # Row 1: Primary controls
        row1 = tk.Frame(actions, bg=theme.bg)
        row1.pack(fill="x")

        can_refresh = (not status.paused) and bool(status.config.primary_host)
        self._make_action_button(
            row1,
            tr(lang, "refreshNow"),
            theme,
            self._on_refresh,
            enabled=can_refresh,
        ).pack(side="left", fill="x", expand=True, padx=(0, 3))

        self._make_action_button(
            row1,
            tr(lang, "resume" if status.paused else "pause"),
            theme,
            self._on_toggle_pause,
        ).pack(side="left", fill="x", expand=True, padx=3)

        self._make_action_button(
            row1,
            tr(lang, "copyStatus"),
            theme,
            self._copy_status,
        ).pack(side="left", fill="x", expand=True, padx=(3, 0))

        # Row 2: Interval, Settings, Stop / Exit
        row2 = tk.Frame(actions, bg=theme.bg)
        row2.pack(fill="x", pady=(6, 0))

        interval_btn = self._make_action_button(
            row2,
            f"{tr(lang, 'refreshInterval')}: {status.config.refresh_interval}s ▾",
            theme,
            lambda: None,
        )
        interval_btn.configure(command=lambda: self._show_interval_menu(interval_btn, status, lang, theme))
        interval_btn.pack(side="left", fill="x", expand=True, padx=(0, 3))

        self._make_action_button(
            row2,
            tr(lang, "connectionSettings"),
            theme,
            self._open_settings,
        ).pack(side="left", fill="x", expand=True, padx=3)

        self._make_action_button(
            row2,
            tr(lang, "exit"),
            theme,
            self._on_exit,
        ).pack(side="left", padx=(3, 0))

    def _show_interval_menu(
        self,
        button: tk.Button,
        status: MonitorState,
        lang: str,
        theme: Theme,
    ) -> None:
        self._last_toggle_ts = time.monotonic()
        menu = tk.Menu(
            self._win,
            tearoff=0,
            bg=theme.surface,
            fg=theme.text,
            activebackground=theme.btn_hover,
            activeforeground=theme.title,
            bd=1,
            relief="solid",
            font=ui_font(9),
        )
        for sec in INTERVALS:
            check = " ✓" if status.config.refresh_interval == sec else ""
            menu.add_command(
                label=f"{tr(lang, 'secondsOption', seconds=sec)}{check}",
                command=lambda s=sec: self._on_set_interval(s),
            )
        x = button.winfo_rootx()
        y = button.winfo_rooty() - 4
        self._menu_open = True
        try:
            menu.tk_popup(x, y)
        finally:
            self._menu_open = False
            self._last_toggle_ts = time.monotonic()
            menu.grab_release()

    def _open_settings(self) -> None:
        if not self._pinned:
            self.hide()
        self._on_open_settings()

    def _copy_status(self) -> None:
        status = self._get_status()
        lang = status.config.ui_language
        text = format_copy_text(status, lang)
        self._root.clipboard_clear()
        self._root.clipboard_append(text)
        self._root.update_idletasks()
        if self._toast_label is not None and self._toast_label.winfo_exists():
            self._toast_label.configure(text=tr(lang, "copied"))
            self._toast_label.pack(fill="x", pady=(6, 0))
            if self._toast_job:
                try:
                    self._root.after_cancel(self._toast_job)
                except tk.TclError:
                    pass
            self._toast_job = self._root.after(1800, self._hide_toast)

    def _hide_toast(self) -> None:
        self._toast_job = None
        if self._toast_label is not None and self._toast_label.winfo_exists():
            self._toast_label.pack_forget()

    def _toggle_pin(self) -> None:
        self._pinned = not self._pinned
        self.render()

    def _toggle_error_details(self) -> None:
        self._error_expanded = not self._error_expanded
        self.render()

    @staticmethod
    def _state_dot_color(status: MonitorState, theme: Theme) -> str:
        if status.state == "CONNECTED" and not status.stale:
            return theme.status_ok
        if status.state in ("STALE", "REFRESHING", "CONNECTING"):
            return theme.status_warn
        if status.state == "PAUSED":
            return theme.muted
        return theme.status_err

    @staticmethod
    def _separator(parent: tk.Misc, theme: Theme, pady: tuple[int, int] = (0, 0)) -> None:
        tk.Frame(parent, bg=theme.separator, height=1).pack(fill="x", pady=pady)

    @staticmethod
    def _make_action_button(
        parent: tk.Misc,
        text: str,
        theme: Theme,
        command: Callable[[], None],
        *,
        enabled: bool = True,
    ) -> tk.Button:
        btn = tk.Button(
            parent,
            text=text,
            command=command,
            font=ui_font(8),
            bg=theme.btn_bg,
            fg=theme.text if enabled else theme.muted,
            activebackground=theme.btn_active,
            activeforeground=theme.title,
            disabledforeground=theme.muted,
            relief="flat",
            bd=0,
            padx=8,
            pady=5,
            cursor="hand2" if enabled else "arrow",
            state="normal" if enabled else "disabled",
        )
        if enabled:
            btn.bind("<Enter>", lambda _e: btn.configure(bg=theme.btn_hover))
            btn.bind("<Leave>", lambda _e: btn.configure(bg=theme.btn_bg))
        return btn

    @staticmethod
    def _make_chip_button(
        parent: tk.Misc,
        text: str,
        theme: Theme,
        command: Callable[[], None],
        *,
        active: bool = False,
        padx: int = 7,
    ) -> tk.Button:
        base_bg = theme.btn_active if active else theme.btn_bg
        btn = tk.Button(
            parent,
            text=text,
            command=command,
            font=ui_font(8),
            bg=base_bg,
            fg=theme.title if active else theme.muted,
            activebackground=theme.btn_active,
            activeforeground=theme.title,
            relief="flat",
            bd=0,
            padx=padx,
            pady=2,
            cursor="hand2",
        )
        btn.bind("<Enter>", lambda _e: btn.configure(bg=theme.btn_hover, fg=theme.title))
        btn.bind(
            "<Leave>",
            lambda _e: btn.configure(bg=base_bg, fg=theme.title if active else theme.muted),
        )
        return btn
