use std::cell::RefCell;
use std::collections::HashSet;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateRectRgnIndirect, DeleteObject, EndPaint, GetDC,
    InvalidateRect, ReleaseDC, SelectClipRgn, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT,
    WM_SETCURSOR, WM_TIMER, WM_USER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::formatters::{format_updated, gib, gib_value, process_summary, shown, state_text};
use crate::i18n::{
    tr, tr_gpu_count, tr_historical, tr_process_count, tr_refresh_status, tr_seconds,
};
use crate::monitor::MonitorState;
use crate::parser::{project_path, GpuInfo};
use crate::policy::INTERVALS;
use crate::theme::{
    apply_dwm_attributes, draw_text_line, draw_text_wrapped, fill_rect, fill_round_rect,
    get_theme, make_rect, measure_text_width, measure_wrapped_height, pt_in_rect, sc,
    track_mouse_leave, window_dpi, DoubleBuffer, FontSet, Theme,
};
use crate::tray::{get_cursor_pos, get_work_area_at, show_popup_menu, PopupMenuItem};
use crate::win_util::to_wide;

const PANEL_WIDTH_DIP: i32 = 360;
const MAX_SCROLL_DIP: i32 = 460;
const TIMER_AGE: usize = 1;
const TIMER_TOAST: usize = 2;

const WM_POPUP_TOGGLE: u32 = WM_USER + 60;
const WM_POPUP_SHOW: u32 = WM_USER + 61;
const WM_POPUP_DATA_CHANGED: u32 = WM_USER + 62;

#[derive(Clone)]
pub enum PopupAction {
    Refresh,
    TogglePause,
    CopyStatus,
    SetInterval(u32),
    SelectServer(String),
    OpenSettings,
    Exit,
}

#[derive(Clone)]
enum HitKind {
    SwitchServer,
    TogglePin,
    Close,
    ToggleGpu(String),
    ToggleError,
    Refresh,
    TogglePause,
    CopyStatus,
    PickInterval,
    OpenSettings,
    Exit,
}

struct HitRegion {
    rect: RECT,
    kind: HitKind,
    enabled: bool,
}

pub struct PopupCallbacks {
    pub get_status: Box<dyn Fn() -> MonitorState>,
    pub dispatch: Box<dyn Fn(PopupAction)>,
}

struct PopupState {
    hwnd: HWND,
    cb: Rc<PopupCallbacks>,
    visible: bool,
    pinned: bool,
    menu_open: bool,
    error_expanded: bool,
    toast_visible: bool,
    expanded_gpus: HashSet<String>,
    scroll_y: i32,
    content_h: i32,
    viewport: RECT,
    win_w: i32,
    win_h: i32,
    hover_idx: Option<usize>,
    tracking_mouse: bool,
    last_toggle: Instant,
    hits: Vec<HitRegion>,
    fonts: Option<FontSet>,
}

/// Safe handle wrapper: owns only `HWND`; `PopupState` is owned by `GWLP_USERDATA`
/// and freed in `WM_NCDESTROY`, preventing any aliased `&mut` UB across Win32 callbacks.
pub struct PopupWindow {
    hwnd: HWND,
}

impl PopupWindow {
    pub fn new(cb: Rc<PopupCallbacks>) -> Self {
        let class_name = to_wide("RemoteGpuMonitorPopupClass");
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(popup_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&raw const wc);

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                PANEL_WIDTH_DIP,
                320,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if !hwnd.is_null() {
                let state = Box::new(RefCell::new(PopupState {
                    hwnd,
                    cb,
                    visible: false,
                    pinned: false,
                    menu_open: false,
                    error_expanded: false,
                    toast_visible: false,
                    expanded_gpus: HashSet::new(),
                    scroll_y: 0,
                    content_h: 0,
                    viewport: make_rect(0, 0, 0, 0),
                    win_w: PANEL_WIDTH_DIP,
                    win_h: 320,
                    hover_idx: None,
                    tracking_mouse: false,
                    last_toggle: Instant::now() - Duration::from_secs(5),
                    hits: Vec::new(),
                    fonts: None,
                }));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            }
            hwnd
        };
        Self { hwnd }
    }

    pub fn toggle(&self, anchor: (i32, i32)) {
        if !self.hwnd.is_null() {
            unsafe { PostMessageW(self.hwnd, WM_POPUP_TOGGLE, anchor.0 as usize, anchor.1 as isize) };
        }
    }

    pub fn show(&self) {
        if !self.hwnd.is_null() {
            unsafe { PostMessageW(self.hwnd, WM_POPUP_SHOW, 0, 0) };
        }
    }

    pub fn on_data_changed(&self) {
        if !self.hwnd.is_null() {
            unsafe { PostMessageW(self.hwnd, WM_POPUP_DATA_CHANGED, 0, 0) };
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_null() {
            let h = self.hwnd;
            self.hwnd = null_mut();
            unsafe {
                KillTimer(h, TIMER_AGE);
                KillTimer(h, TIMER_TOAST);
                DestroyWindow(h);
            }
        }
    }
}

impl Drop for PopupWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct RelayoutPlan {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dark: bool,
}

impl PopupState {
    fn ensure_fonts(&mut self) -> i32 {
        let dpi = window_dpi(self.hwnd);
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            self.fonts = Some(FontSet::new(dpi));
        }
        dpi
    }

    fn plan_relayout(&mut self, anchor: Option<(i32, i32)>) -> RelayoutPlan {
        let status = (self.cb.get_status)();
        let dpi = self.ensure_fonts();
        let theme = get_theme(&status.config.appearance);

        let ref_pt = if let Some(pt) = anchor {
            pt
        } else {
            let mut wr: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(self.hwnd, &raw mut wr) };
            (wr.left + (wr.right - wr.left) / 2, wr.top + (wr.bottom - wr.top) / 2)
        };
        let work = get_work_area_at(ref_pt);

        let win_w = sc(PANEL_WIDTH_DIP, dpi);
        let (total_h, viewport, content_h) = self.measure_layout(&status, win_w, dpi, &work);
        self.win_w = win_w;
        self.win_h = total_h;
        self.viewport = viewport;
        self.content_h = content_h;
        let max_scroll = (content_h - (viewport.bottom - viewport.top)).max(0);
        self.scroll_y = self.scroll_y.clamp(0, max_scroll);

        let (x, y) = if let Some((ax, ay)) = anchor {
            let x = (ax - win_w + sc(48, dpi)).clamp(work.left + 8, (work.right - win_w - 8).max(work.left + 8));
            let y = if ay >= work.bottom - sc(80, dpi) {
                work.bottom - total_h - sc(8, dpi)
            } else {
                ay + sc(12, dpi)
            }
            .clamp(work.top + 8, (work.bottom - total_h - 8).max(work.top + 8));
            (x, y)
        } else {
            let mut wr: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(self.hwnd, &raw mut wr) };
            let x = wr.left.clamp(work.left + 8, (work.right - win_w - 8).max(work.left + 8));
            let y = wr.top.clamp(work.top + 8, (work.bottom - total_h - 8).max(work.top + 8));
            (x, y)
        };

        RelayoutPlan {
            x,
            y,
            w: win_w,
            h: total_h,
            dark: theme.is_dark,
        }
    }

    fn measure_layout(&self, status: &MonitorState, win_w: i32, dpi: i32, work: &RECT) -> (i32, RECT, i32) {
        let pad_x = sc(14, dpi);
        let mut y = sc(10, dpi) + sc(26, dpi);
        if status.snapshot.is_some() {
            y += sc(18, dpi);
            if status.stale || status.paused {
                y += sc(18, dpi);
            }
        }
        y += sc(10, dpi) + 1;

        let body_top = y;
        let max_scroll_h = sc(MAX_SCROLL_DIP, dpi).min(((work.bottom - work.top) - sc(250, dpi)).max(sc(160, dpi)));

        let (body_h, content_h) = if let Some(snap) = &status.snapshot {
            if snap.gpus.is_empty() {
                (self.measure_empty_h(status, dpi), 0)
            } else {
                let mut ch = sc(8, dpi);
                for (i, gpu) in snap.gpus.iter().enumerate() {
                    ch += self.measure_gpu_card_h(gpu, dpi);
                    if i + 1 < snap.gpus.len() {
                        ch += sc(6, dpi);
                    }
                }
                ch += sc(8, dpi);
                (ch.min(max_scroll_h), ch)
            }
        } else {
            (self.measure_empty_h(status, dpi), 0)
        };

        let viewport = make_rect(1, body_top, win_w - 1, body_top + body_h);
        y += body_h + sc(8, dpi) + sc(16, dpi);

        if let Some(err) = &status.error {
            y += sc(20, dpi);
            if self.error_expanded {
                let hdc = unsafe { GetDC(self.hwnd) };
                if !hdc.is_null() {
                    if let Some(fonts) = &self.fonts {
                        let eh = measure_wrapped_height(hdc, &err.message, win_w - pad_x * 2 - sc(16, dpi), fonts.mono8);
                        y += eh + sc(16, dpi);
                    }
                    unsafe { ReleaseDC(self.hwnd, hdc) };
                }
            }
        }
        if self.toast_visible {
            y += sc(26, dpi);
        }
        y += sc(8, dpi) + 1;
        y += sc(8, dpi) + sc(28, dpi) + sc(6, dpi) + sc(28, dpi) + sc(10, dpi);

        let max_win_h = ((work.bottom - work.top) - sc(24, dpi)).max(sc(240, dpi));
        (y.min(max_win_h), viewport, content_h)
    }

    fn measure_empty_h(&self, status: &MonitorState, dpi: i32) -> i32 {
        if status.config.primary_host().is_empty() {
            sc(70, dpi)
        } else {
            sc(48, dpi)
        }
    }

    fn measure_gpu_card_h(&self, gpu: &GpuInfo, dpi: i32) -> i32 {
        let mut h = sc(8, dpi) + sc(20, dpi) + sc(15, dpi) + sc(15, dpi) + sc(18, dpi) + sc(8, dpi);
        if self.expanded_gpus.contains(&gpu.uuid) {
            h += sc(12, dpi);
            if gpu.processes.is_empty() {
                h += sc(18, dpi);
            } else {
                for (i, proc) in gpu.processes.iter().enumerate() {
                    if i > 0 {
                        h += sc(6, dpi);
                    }
                    h += sc(16, dpi);
                    if project_path(proc).is_some() {
                        h += sc(16, dpi);
                    }
                    if !proc.command.is_empty() {
                        h += sc(15, dpi);
                    }
                }
            }
        }
        h
    }

    fn paint(&mut self) {
        let status = (self.cb.get_status)();
        let dpi = self.ensure_fonts();
        let theme = get_theme(&status.config.appearance);
        let lang = status.config.ui_language.as_str();

        let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        let screen_dc = unsafe { BeginPaint(self.hwnd, &raw mut ps) };
        let w = self.win_w;
        let h = self.win_h;

        let db = DoubleBuffer::new(screen_dc, w, h);
        let mem_dc = db.dc();

        let Some(fonts) = self.fonts.as_ref() else {
            unsafe { EndPaint(self.hwnd, &raw const ps) };
            return;
        };

        let mut hits: Vec<HitRegion> = Vec::with_capacity(24);
        fill_rect(mem_dc, &make_rect(0, 0, w, h), theme.border);
        fill_rect(mem_dc, &make_rect(1, 1, w - 1, h - 1), theme.bg);

        let pad_x = sc(14, dpi);
        let mut y = sc(10, dpi);
        let row_h = sc(24, dpi);

        // --- Header ---
        let pin_lbl = tr(lang, if self.pinned { "unpinWindow" } else { "pinWindow" });
        let pin_w = measure_text_width(mem_dc, pin_lbl, fonts.ui8) + sc(16, dpi);
        let close_w = sc(24, dpi);
        let pin_r = make_rect(w - pad_x - pin_w, y, w - pad_x, y + row_h);
        let close_r = make_rect(pin_r.left - sc(6, dpi) - close_w, y, pin_r.left - sc(6, dpi), y + row_h);

        let state_lbl = state_text(lang, status.state);
        let summary = status
            .snapshot
            .as_ref()
            .map(|s| tr_gpu_count(lang, s.gpus.len()))
            .unwrap_or_else(|| state_lbl.to_string());
        let name_text = format!("{} ▾", status.config.display_name());
        let name_w = measure_text_width(mem_dc, &name_text, fonts.ui10_bold);
        let dot_w = sc(14, dpi);
        let sw_right = (pad_x + dot_w + name_w + sc(12, dpi)).min(close_r.left - sc(8, dpi));
        let sw_rect = make_rect(pad_x - sc(4, dpi), y, sw_right, y + row_h);
        let sw_hit_rect = make_rect(sw_rect.left, y, close_r.left - sc(6, dpi), y + row_h);
        let sw_idx = hits.len();
        hits.push(HitRegion { rect: sw_hit_rect, kind: HitKind::SwitchServer, enabled: true });

        if self.hover_idx == Some(sw_idx) {
            fill_round_rect(mem_dc, &sw_rect, sc(6, dpi), theme.btn_hover, None);
        }
        draw_text_line(mem_dc, "●", make_rect(pad_x, y, pad_x + dot_w, y + row_h), fonts.ui9, state_dot_color(&status, theme), false, false);
        draw_text_line(mem_dc, &name_text, make_rect(pad_x + dot_w, y, sw_rect.right - sc(4, dpi), y + row_h), fonts.ui10_bold, theme.title, false, false);
        if sw_rect.right + sc(4, dpi) < close_r.left - sc(6, dpi) {
            draw_text_line(mem_dc, &format!("· {summary}"), make_rect(sw_rect.right + sc(4, dpi), y, close_r.left - sc(6, dpi), y + row_h), fonts.ui10_bold, theme.title, false, false);
        }

        let close_idx = hits.len();
        hits.push(HitRegion { rect: close_r, kind: HitKind::Close, enabled: true });
        let close_hovered = self.hover_idx == Some(close_idx);
        fill_round_rect(mem_dc, &close_r, sc(5, dpi), if close_hovered { theme.btn_hover } else { theme.btn_bg }, None);
        draw_text_line(mem_dc, "✕", close_r, fonts.ui8, if close_hovered { theme.title } else { theme.muted }, false, true);

        let pin_idx = hits.len();
        hits.push(HitRegion { rect: pin_r, kind: HitKind::TogglePin, enabled: true });
        let pin_hovered = self.hover_idx == Some(pin_idx);
        let pin_fill = if pin_hovered { theme.btn_hover } else if self.pinned { theme.btn_active } else { theme.btn_bg };
        let pin_text_color = if self.pinned || pin_hovered { theme.title } else { theme.muted };
        fill_round_rect(mem_dc, &pin_r, sc(5, dpi), pin_fill, None);
        draw_text_line(mem_dc, pin_lbl, pin_r, fonts.ui8, pin_text_color, false, true);

        y += sc(26, dpi);
        if status.snapshot.is_some() {
            draw_text_line(mem_dc, &format_updated(&status, lang), make_rect(pad_x, y, w - pad_x, y + sc(16, dpi)), fonts.ui8, theme.muted, false, false);
            y += sc(18, dpi);
            if status.stale || status.paused {
                draw_text_line(mem_dc, &tr_historical(lang, state_lbl), make_rect(pad_x, y, w - pad_x, y + sc(16, dpi)), fonts.ui8_bold, theme.status_warn, false, false);
                y += sc(18, dpi);
            }
        }
        y += sc(10, dpi);
        fill_rect(mem_dc, &make_rect(1, y, w - 1, y + 1), theme.separator);

        // --- Body ---
        let vp = self.viewport;
        if let Some(snap) = &status.snapshot {
            if !snap.gpus.is_empty() {
                let clip_rgn = unsafe { CreateRectRgnIndirect(&raw const vp) };
                if !clip_rgn.is_null() {
                    unsafe { SelectClipRgn(mem_dc, clip_rgn) };
                }

                let needs_scroll = self.content_h > (vp.bottom - vp.top);
                let card_left = sc(10, dpi);
                let card_right = w - sc(if needs_scroll { 16 } else { 10 }, dpi);
                let mut cy = vp.top + sc(8, dpi) - self.scroll_y;

                for gpu in &snap.gpus {
                    let ch = self.measure_gpu_card_h(gpu, dpi);
                    let card_r = make_rect(card_left, cy, card_right, cy + ch);
                    if card_r.bottom >= vp.top && card_r.top <= vp.bottom {
                        let hit_idx = hits.len();
                        hits.push(HitRegion {
                            rect: make_rect(card_r.left, card_r.top.max(vp.top), card_r.right, card_r.bottom.min(vp.bottom)),
                            kind: HitKind::ToggleGpu(gpu.uuid.clone()),
                            enabled: true,
                        });
                        self.paint_gpu_card(mem_dc, &card_r, gpu, lang, theme, fonts, dpi, self.hover_idx == Some(hit_idx));
                    }
                    cy += ch + sc(6, dpi);
                }

                if needs_scroll {
                    let vp_h = (vp.bottom - vp.top).max(1);
                    let thumb_h = ((vp_h as f64 * vp_h as f64 / self.content_h as f64) as i32).max(sc(28, dpi));
                    let max_scroll = (self.content_h - vp_h).max(1);
                    let track_h = (vp_h - thumb_h - sc(8, dpi)).max(1);
                    let thumb_y = vp.top + sc(4, dpi) + (self.scroll_y as f64 * track_h as f64 / max_scroll as f64) as i32;
                    fill_round_rect(mem_dc, &make_rect(w - sc(9, dpi), thumb_y, w - sc(4, dpi), thumb_y + thumb_h), sc(3, dpi), theme.track, None);
                }

                if !clip_rgn.is_null() {
                    unsafe {
                        SelectClipRgn(mem_dc, null_mut());
                        DeleteObject(clip_rgn);
                    }
                }
            } else {
                paint_empty(mem_dc, &status, vp.top, w, pad_x, lang, theme, fonts, dpi);
            }
        } else {
            paint_empty(mem_dc, &status, vp.top, w, pad_x, lang, theme, fonts, dpi);
        }

        // --- Meta ---
        y = vp.bottom + sc(8, dpi);
        draw_text_line(mem_dc, &tr_refresh_status(lang, status.interval, status.on_battery == Some(true)), make_rect(pad_x, y, w - pad_x, y + sc(16, dpi)), fonts.ui8, theme.muted, false, false);
        y += sc(16, dpi);

        if let Some(err) = &status.error {
            y += sc(4, dpi);
            let arrow = if self.error_expanded { "▾" } else { "▸" };
            let err_r = make_rect(pad_x, y, w - pad_x, y + sc(16, dpi));
            hits.push(HitRegion { rect: err_r, kind: HitKind::ToggleError, enabled: true });
            draw_text_line(mem_dc, &format!("{arrow} {}: {}", tr(lang, "errorDetails"), err.code), err_r, fonts.ui8_bold, theme.status_err, false, false);
            y += sc(16, dpi);
            if self.error_expanded {
                let eh = measure_wrapped_height(mem_dc, &err.message, w - pad_x * 2 - sc(16, dpi), fonts.mono8);
                let box_r = make_rect(pad_x, y + sc(4, dpi), w - pad_x, y + sc(4, dpi) + eh + sc(12, dpi));
                fill_round_rect(mem_dc, &box_r, sc(5, dpi), theme.surface, None);
                draw_text_wrapped(mem_dc, &err.message, make_rect(box_r.left + sc(8, dpi), box_r.top + sc(6, dpi), box_r.right - sc(8, dpi), box_r.bottom - sc(4, dpi)), fonts.mono8, theme.text);
                y = box_r.bottom;
            }
        }

        if self.toast_visible {
            let tr_box = make_rect(pad_x, y + sc(4, dpi), w - pad_x, y + sc(26, dpi));
            fill_round_rect(mem_dc, &tr_box, sc(5, dpi), theme.toast_bg, None);
            draw_text_line(mem_dc, tr(lang, "copied"), tr_box, fonts.ui8_bold, theme.toast_fg, false, true);
            y += sc(26, dpi);
        }

        y += sc(8, dpi);
        fill_rect(mem_dc, &make_rect(1, y, w - 1, y + 1), theme.separator);
        y += 1 + sc(8, dpi);

        // --- Action Buttons ---
        let btn_h = sc(28, dpi);
        let gap = sc(6, dpi);
        let bx = sc(10, dpi);
        let avail_w = w - bx * 2;
        let can_refresh = !status.paused && !status.config.primary_host().is_empty();

        let r1 = [
            (tr(lang, "refreshNow"), HitKind::Refresh, can_refresh),
            (tr(lang, if status.paused { "resume" } else { "pause" }), HitKind::TogglePause, true),
            (tr(lang, "copyStatus"), HitKind::CopyStatus, true),
        ];
        let r1_rects = distribute_row(mem_dc, bx, y, avail_w, btn_h, gap, &r1.each_ref().map(|x| x.0), fonts.ui8, dpi);
        for ((label, kind, enabled), br) in r1.into_iter().zip(r1_rects) {
            let idx = hits.len();
            hits.push(HitRegion { rect: br, kind, enabled });
            paint_button(mem_dc, &br, label, enabled, self.hover_idx == Some(idx), theme, fonts.ui8, dpi);
        }

        y += btn_h + gap;
        let iv_label = format!("{} {}s ▾", tr(lang, "refreshInterval"), status.config.refresh_interval);
        let r2 = [
            (iv_label.as_str(), HitKind::PickInterval, true),
            (tr(lang, "connectionSettings"), HitKind::OpenSettings, true),
            (tr(lang, "exit"), HitKind::Exit, true),
        ];
        let r2_rects = distribute_row(mem_dc, bx, y, avail_w, btn_h, gap, &r2.each_ref().map(|x| x.0), fonts.ui8, dpi);
        for ((label, kind, enabled), br) in r2.into_iter().zip(r2_rects) {
            let idx = hits.len();
            hits.push(HitRegion { rect: br, kind, enabled });
            paint_button(mem_dc, &br, label, enabled, self.hover_idx == Some(idx), theme, fonts.ui8, dpi);
        }

        self.hits = hits;
        db.present();
        drop(db);
        unsafe { EndPaint(self.hwnd, &raw const ps) };
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_gpu_card(
        &self,
        hdc: *mut core::ffi::c_void,
        r: &RECT,
        gpu: &GpuInfo,
        lang: &str,
        theme: &Theme,
        fonts: &FontSet,
        dpi: i32,
        hovered: bool,
    ) {
        fill_round_rect(hdc, r, sc(6, dpi), if hovered { theme.surface_hover } else { theme.surface }, None);

        let expanded = self.expanded_gpus.contains(&gpu.uuid);
        let pad = sc(10, dpi);
        let left = r.left + pad;
        let right = r.right - pad;
        let mut y = r.top + sc(8, dpi);

        let pct_txt = shown(gpu.utilization_percent, "%");
        let pct_w = sc(38, dpi);
        let meta_txt = format!("{} · {}", shown(gpu.temperature_c, "°C"), shown(gpu.power_w, " W"));
        let meta_w = measure_text_width(hdc, &meta_txt, fonts.ui8) + sc(8, dpi);

        let arrow = if expanded { "▾" } else { "▸" };
        draw_text_line(hdc, &format!("{arrow} GPU {} · {}", gpu.index, gpu.name), make_rect(left, y, right - pct_w - meta_w, y + sc(18, dpi)), fonts.ui9_bold, theme.title, false, false);
        draw_text_line(hdc, &meta_txt, make_rect(right - pct_w - meta_w, y, right - pct_w - sc(4, dpi), y + sc(18, dpi)), fonts.ui8, theme.metadata, true, false);
        draw_text_line(hdc, &pct_txt, make_rect(right - pct_w, y, right, y + sc(18, dpi)), fonts.ui9_bold, theme.title, true, false);
        y += sc(20, dpi);

        let lbl_w = sc(38, dpi);
        let bar_h = sc(3, dpi).max(2);
        paint_meter(hdc, left, right, y, lbl_w, bar_h, "GPU", gpu.utilization_percent, theme.accent_blue, theme, fonts.ui7, dpi);
        y += sc(15, dpi);

        let mem_pct = if gpu.total_mib > 0.0 { 100.0 * gpu.used_mib / gpu.total_mib } else { 0.0 };
        paint_meter(hdc, left, right, y, lbl_w, bar_h, tr(lang, "vram"), Some(mem_pct), theme.memory_color(mem_pct), theme, fonts.ui7, dpi);
        y += sc(15, dpi);

        let sub = format!(
            "{} {} / {} GiB   {} {}   {}",
            tr(lang, "vram"),
            gib_value(gpu.used_mib),
            gib_value(gpu.total_mib),
            tr(lang, "free"),
            gib(gpu.free_mib),
            tr_process_count(lang, gpu.processes.len())
        );
        draw_text_line(hdc, &sub, make_rect(left, y, right, y + sc(16, dpi)), fonts.ui8, theme.muted, false, false);
        y += sc(18, dpi);

        if expanded {
            y += sc(5, dpi);
            fill_rect(hdc, &make_rect(left, y, right, y + 1), theme.separator);
            y += sc(6, dpi);
            let pleft = left + sc(8, dpi);
            if gpu.processes.is_empty() {
                draw_text_line(hdc, tr(lang, "noProcesses"), make_rect(pleft, y, right, y + sc(16, dpi)), fonts.ui8, theme.muted, false, false);
            } else {
                for (i, proc) in gpu.processes.iter().enumerate() {
                    if i > 0 {
                        y += sc(6, dpi);
                    }
                    draw_text_line(hdc, &process_summary(proc, lang), make_rect(pleft, y, right, y + sc(16, dpi)), fonts.ui8_bold, theme.text, false, false);
                    y += sc(16, dpi);
                    if let Some(proj) = project_path(proc) {
                        draw_text_line(hdc, &proj, make_rect(pleft, y, right, y + sc(16, dpi)), fonts.ui8, theme.project, false, false);
                        y += sc(16, dpi);
                    }
                    if !proc.command.is_empty() {
                        draw_text_line(hdc, &proc.command, make_rect(pleft, y, right, y + sc(15, dpi)), fonts.mono7, theme.muted, false, false);
                        y += sc(15, dpi);
                    }
                }
            }
        }
    }
}

fn apply_relayout(cell: &RefCell<PopupState>, hwnd: HWND, anchor: Option<(i32, i32)>, show: bool) {
    let plan = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        s.plan_relayout(anchor)
    };
    unsafe {
        let flags = if show { SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
        SetWindowPos(hwnd, HWND_TOPMOST, plan.x, plan.y, plan.w, plan.h, flags);
        apply_dwm_attributes(hwnd, plan.dark, true);
        InvalidateRect(hwnd, null(), 0);
    }
}

fn hide_popup(cell: &RefCell<PopupState>, hwnd: HWND) {
    let should_hide = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        if !s.visible {
            false
        } else {
            s.visible = false;
            s.hover_idx = None;
            true
        }
    };
    if should_hide {
        unsafe {
            KillTimer(hwnd, TIMER_AGE);
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn show_popup(cell: &RefCell<PopupState>, hwnd: HWND, anchor: Option<(i32, i32)>) {
    {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        s.visible = true;
        s.hover_idx = None;
    }
    let pt = anchor.unwrap_or_else(get_cursor_pos);
    apply_relayout(cell, hwnd, Some(pt), true);
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, TIMER_AGE, 1000, None);
    }
}

fn handle_click(cell: &RefCell<PopupState>, hwnd: HWND, x: i32, y: i32) {
    let hit = {
        let Ok(s) = cell.try_borrow() else { return };
        s.hits
            .iter()
            .find(|h| pt_in_rect(&h.rect, x, y))
            .filter(|h| h.enabled)
            .map(|h| (h.kind.clone(), h.rect, s.cb.clone()))
    };
    let Some((kind, rect, cb)) = hit else { return };

    match kind {
        HitKind::SwitchServer => open_server_menu(cell, hwnd, rect, &cb),
        HitKind::PickInterval => open_interval_menu(cell, hwnd, rect, &cb),
        HitKind::TogglePin => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.pinned = !s.pinned;
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitKind::Close => hide_popup(cell, hwnd),
        HitKind::ToggleGpu(uuid) => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                if !s.expanded_gpus.remove(&uuid) {
                    s.expanded_gpus.insert(uuid);
                }
            }
            apply_relayout(cell, hwnd, None, false);
        }
        HitKind::ToggleError => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.error_expanded = !s.error_expanded;
            }
            apply_relayout(cell, hwnd, None, false);
        }
        HitKind::Refresh => (cb.dispatch)(PopupAction::Refresh),
        HitKind::TogglePause => (cb.dispatch)(PopupAction::TogglePause),
        HitKind::CopyStatus => {
            (cb.dispatch)(PopupAction::CopyStatus);
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.toast_visible = true;
            }
            apply_relayout(cell, hwnd, None, false);
            unsafe { SetTimer(hwnd, TIMER_TOAST, 1800, None) };
        }
        HitKind::OpenSettings => {
            let pinned = cell.try_borrow().map(|s| s.pinned).unwrap_or(false);
            if !pinned {
                hide_popup(cell, hwnd);
            }
            (cb.dispatch)(PopupAction::OpenSettings);
        }
        HitKind::Exit => (cb.dispatch)(PopupAction::Exit),
    }
}

fn open_server_menu(cell: &RefCell<PopupState>, hwnd: HWND, anchor_rect: RECT, cb: &Rc<PopupCallbacks>) {
    let status = (cb.get_status)();
    let lang = status.config.ui_language.as_str();
    let active_id = status.config.active_server_id.clone();

    let mut items: Vec<PopupMenuItem> = status
        .config
        .servers
        .iter()
        .enumerate()
        .map(|(i, srv)| PopupMenuItem::Command {
            id: i + 1,
            label: srv.menu_label(),
            enabled: true,
            checked: srv.id == active_id,
        })
        .collect();
    let manage_id = status.config.servers.len() + 1;
    items.push(PopupMenuItem::Separator);
    items.push(PopupMenuItem::Command {
        id: manage_id,
        label: tr(lang, "manageServers").into(),
        enabled: true,
        checked: false,
    });

    let mut pt = POINT { x: anchor_rect.left, y: anchor_rect.bottom + 2 };
    unsafe { ClientToScreen(hwnd, &raw mut pt) };
    if let Ok(mut s) = cell.try_borrow_mut() {
        s.menu_open = true;
    }
    let chosen = show_popup_menu(hwnd, &items, pt.x, pt.y, false);
    if let Ok(mut s) = cell.try_borrow_mut() {
        s.menu_open = false;
        s.last_toggle = Instant::now();
    }

    if let Some(cmd) = chosen {
        if cmd == manage_id {
            let pinned = cell.try_borrow().map(|s| s.pinned).unwrap_or(false);
            if !pinned {
                hide_popup(cell, hwnd);
            }
            (cb.dispatch)(PopupAction::OpenSettings);
        } else if let Some(srv) = status.config.servers.get(cmd - 1) {
            if srv.id != active_id {
                if let Ok(mut s) = cell.try_borrow_mut() {
                    s.error_expanded = false;
                    s.scroll_y = 0;
                }
                (cb.dispatch)(PopupAction::SelectServer(srv.id.clone()));
            }
        }
    }
}

fn open_interval_menu(cell: &RefCell<PopupState>, hwnd: HWND, anchor_rect: RECT, cb: &Rc<PopupCallbacks>) {
    let status = (cb.get_status)();
    let lang = status.config.ui_language.as_str();
    let items: Vec<PopupMenuItem> = INTERVALS
        .iter()
        .enumerate()
        .map(|(i, &sec)| PopupMenuItem::Command {
            id: i + 1,
            label: tr_seconds(lang, sec),
            enabled: true,
            checked: status.config.refresh_interval == sec,
        })
        .collect();

    let mut pt = POINT { x: anchor_rect.left, y: anchor_rect.top - 2 };
    unsafe { ClientToScreen(hwnd, &raw mut pt) };
    if let Ok(mut s) = cell.try_borrow_mut() {
        s.menu_open = true;
    }
    let chosen = show_popup_menu(hwnd, &items, pt.x, pt.y, true);
    if let Ok(mut s) = cell.try_borrow_mut() {
        s.menu_open = false;
        s.last_toggle = Instant::now();
    }

    if let Some(cmd) = chosen {
        if let Some(&sec) = INTERVALS.get(cmd - 1) {
            (cb.dispatch)(PopupAction::SetInterval(sec));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_empty(
    hdc: *mut core::ffi::c_void,
    status: &MonitorState,
    top: i32,
    w: i32,
    pad_x: i32,
    lang: &str,
    theme: &Theme,
    fonts: &FontSet,
    dpi: i32,
) {
    let y = top + sc(16, dpi);
    draw_text_line(hdc, tr(lang, "noData"), make_rect(pad_x, y, w - pad_x, y + sc(18, dpi)), fonts.ui9_bold, theme.text, false, false);
    if status.config.primary_host().is_empty() {
        draw_text_line(hdc, tr(lang, "noHostHint"), make_rect(pad_x, y + sc(22, dpi), w - pad_x, y + sc(40, dpi)), fonts.ui8, theme.muted, false, false);
    }
}

fn state_dot_color(status: &MonitorState, theme: &Theme) -> u32 {
    if status.state == "CONNECTED" && !status.stale {
        theme.status_ok
    } else if matches!(status.state, "STALE" | "REFRESHING" | "CONNECTING") {
        theme.status_warn
    } else if status.state == "PAUSED" {
        theme.muted
    } else {
        theme.status_err
    }
}

#[allow(clippy::too_many_arguments)]
fn distribute_row(
    hdc: *mut core::ffi::c_void,
    x0: i32,
    y: i32,
    avail_w: i32,
    h: i32,
    gap: i32,
    labels: &[&str; 3],
    font: *mut core::ffi::c_void,
    dpi: i32,
) -> [RECT; 3] {
    let min_pad = sc(12, dpi);
    let natural: [i32; 3] = labels.map(|l| measure_text_width(hdc, l, font) + min_pad);
    let total_nat: i32 = natural.iter().sum();
    let usable = (avail_w - gap * 2).max(3);
    let extra = usable - total_nat;
    let widths = if extra >= 0 {
        let add = extra / 3;
        [natural[0] + add, natural[1] + add, usable - (natural[0] + add) - (natural[1] + add)]
    } else {
        let w0 = (natural[0] * usable) / total_nat.max(1);
        let w1 = (natural[1] * usable) / total_nat.max(1);
        [w0, w1, usable - w0 - w1]
    };
    let x1 = x0 + widths[0] + gap;
    let x2 = x1 + widths[1] + gap;
    [
        make_rect(x0, y, x0 + widths[0], y + h),
        make_rect(x1, y, x1 + widths[1], y + h),
        make_rect(x2, y, x0 + avail_w, y + h),
    ]
}

#[allow(clippy::too_many_arguments)]
fn paint_button(
    hdc: *mut core::ffi::c_void,
    r: &RECT,
    label: &str,
    enabled: bool,
    hovered: bool,
    theme: &Theme,
    font: *mut core::ffi::c_void,
    dpi: i32,
) {
    let bg = if enabled && hovered { theme.btn_hover } else { theme.btn_bg };
    let fg = if enabled { theme.text } else { theme.muted };
    fill_round_rect(hdc, r, sc(5, dpi), bg, None);
    draw_text_line(hdc, label, *r, font, fg, false, true);
}

#[allow(clippy::too_many_arguments)]
fn paint_meter(
    hdc: *mut core::ffi::c_void,
    left: i32,
    right: i32,
    y: i32,
    lbl_w: i32,
    bar_h: i32,
    label: &str,
    percent: Option<f64>,
    fill_color: u32,
    theme: &Theme,
    font: *mut core::ffi::c_void,
    dpi: i32,
) {
    let row_h = sc(14, dpi);
    draw_text_line(hdc, label, make_rect(left, y, left + lbl_w, y + row_h), font, theme.muted, false, false);
    let bx = left + lbl_w + sc(4, dpi);
    let bw = (right - bx).max(10);
    let by = y + (row_h - bar_h) / 2;
    fill_rect(hdc, &make_rect(bx, by, bx + bw, by + bar_h), theme.track);
    if let Some(p) = percent {
        let fw = ((bw as f64) * p.clamp(0.0, 100.0) / 100.0).round() as i32;
        if fw > 0 {
            fill_rect(hdc, &make_rect(bx, by, bx + fw, by + bar_h), fill_color);
        }
    }
}

unsafe extern "system" fn popup_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<PopupState>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ptr as *mut RefCell<PopupState>));
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let cell = &*ptr;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.paint();
            }
            0
        }
        WM_POPUP_TOGGLE => {
            let was_vis = {
                let Ok(mut s) = cell.try_borrow_mut() else { return 0 };
                s.last_toggle = Instant::now();
                s.visible
            };
            if was_vis {
                hide_popup(cell, hwnd);
            } else {
                show_popup(cell, hwnd, Some((wparam as i32, lparam as i32)));
            }
            0
        }
        WM_POPUP_SHOW => {
            show_popup(cell, hwnd, None);
            0
        }
        WM_POPUP_DATA_CHANGED | WM_DPICHANGED => {
            let vis = cell.try_borrow().map(|s| s.visible).unwrap_or(false);
            if vis {
                apply_relayout(cell, hwnd, None, false);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = ((lparam as i32) & 0xFFFF) as i16 as i32;
            let y = (((lparam as i32) >> 16) & 0xFFFF) as i16 as i32;
            let (need_track, changed) = {
                let Ok(mut s) = cell.try_borrow_mut() else { return 0 };
                let need = !s.tracking_mouse;
                if need {
                    s.tracking_mouse = true;
                }
                let next = s
                    .hits
                    .iter()
                    .enumerate()
                    .find(|(_, h)| h.enabled && pt_in_rect(&h.rect, x, y))
                    .map(|(i, _)| i);
                let ch = next != s.hover_idx;
                s.hover_idx = next;
                (need, ch)
            };
            if need_track {
                track_mouse_leave(hwnd);
            }
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = {
                let Ok(mut s) = cell.try_borrow_mut() else { return 0 };
                s.tracking_mouse = false;
                s.hover_idx.take().is_some()
            };
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SETCURSOR => {
            let hovered = cell.try_borrow().map(|s| s.hover_idx.is_some()).unwrap_or(false);
            SetCursor(LoadCursorW(null_mut(), if hovered { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONDOWN => {
            let x = ((lparam as i32) & 0xFFFF) as i16 as i32;
            let y = (((lparam as i32) >> 16) & 0xFFFF) as i16 as i32;
            handle_click(cell, hwnd, x, y);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as u16) as i16;
            let changed = {
                let Ok(mut s) = cell.try_borrow_mut() else { return 0 };
                let max_scroll = (s.content_h - (s.viewport.bottom - s.viewport.top)).max(0);
                if max_scroll > 0 {
                    let step = sc(40, window_dpi(hwnd));
                    let next = (s.scroll_y - if delta > 0 { step } else { -step }).clamp(0, max_scroll);
                    let ch = next != s.scroll_y;
                    s.scroll_y = next;
                    ch
                } else {
                    false
                }
            };
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE as usize {
                hide_popup(cell, hwnd);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ACTIVATE => {
            let active = (wparam & 0xFFFF) as u32;
            if active == WA_INACTIVE {
                let should_hide = cell
                    .try_borrow()
                    .map(|s| {
                        s.visible
                            && !s.pinned
                            && !s.menu_open
                            && s.last_toggle.elapsed() > Duration::from_millis(220)
                    })
                    .unwrap_or(false);
                if should_hide {
                    hide_popup(cell, hwnd);
                }
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_AGE {
                if cell.try_borrow().map(|s| s.visible).unwrap_or(false) {
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if wparam == TIMER_TOAST {
                KillTimer(hwnd, TIMER_TOAST);
                let had_toast = cell
                    .try_borrow_mut()
                    .map(|mut s| std::mem::replace(&mut s.toast_visible, false))
                    .unwrap_or(false);
                if had_toast {
                    apply_relayout(cell, hwnd, None, false);
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
