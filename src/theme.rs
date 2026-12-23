use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{COLORREF, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, FillRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, DEFAULT_CHARSET, DT_CALCRECT, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FW_BOLD, FW_NORMAL, HBITMAP, HDC, HFONT,
    HGDIOBJ, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};

use crate::policy::{memory_level, MemoryLevel};
use crate::win_util::to_wide;

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub bg: COLORREF,
    pub surface: COLORREF,
    pub surface_hover: COLORREF,
    pub border: COLORREF,
    pub separator: COLORREF,
    pub text: COLORREF,
    pub title: COLORREF,
    pub metadata: COLORREF,
    pub muted: COLORREF,
    pub project: COLORREF,
    pub track: COLORREF,
    pub accent_blue: COLORREF,
    pub accent_blue_hover: COLORREF,
    pub mem_normal: COLORREF,
    pub mem_warning: COLORREF,
    pub mem_critical: COLORREF,
    pub btn_bg: COLORREF,
    pub btn_hover: COLORREF,
    pub btn_active: COLORREF,
    pub input_bg: COLORREF,
    pub input_fg: COLORREF,
    pub toast_bg: COLORREF,
    pub toast_fg: COLORREF,
    pub status_ok: COLORREF,
    pub status_warn: COLORREF,
    pub status_err: COLORREF,
}

impl Theme {
    pub fn memory_color(&self, percent: f64) -> COLORREF {
        match memory_level(percent) {
            MemoryLevel::Critical => self.mem_critical,
            MemoryLevel::Warning => self.mem_warning,
            MemoryLevel::Normal => self.mem_normal,
        }
    }
}

pub const DARK_THEME: Theme = Theme {
    is_dark: true,
    bg: rgb(0x18, 0x19, 0x1d),
    surface: rgb(0x1e, 0x20, 0x26),
    surface_hover: rgb(0x28, 0x2b, 0x33),
    border: rgb(0x34, 0x38, 0x42),
    separator: rgb(0x2d, 0x30, 0x39),
    text: rgb(0xf2, 0xf2, 0xf2),
    title: rgb(0xf4, 0xf4, 0xf4),
    metadata: rgb(0xc5, 0xc5, 0xc5),
    muted: rgb(0xa8, 0xad, 0xb7),
    project: rgb(0x8f, 0xc1, 0xff),
    track: rgb(0x40, 0x44, 0x4e),
    accent_blue: rgb(0x4b, 0x9a, 0xf2),
    accent_blue_hover: rgb(0x3b, 0x8a, 0xe3),
    mem_normal: rgb(0x62, 0xd3, 0x6d),
    mem_warning: rgb(0xf2, 0xad, 0x3d),
    mem_critical: rgb(0xe3, 0x58, 0x58),
    btn_bg: rgb(0x23, 0x26, 0x2e),
    btn_hover: rgb(0x30, 0x34, 0x40),
    btn_active: rgb(0x3b, 0x40, 0x50),
    input_bg: rgb(0x14, 0x15, 0x19),
    input_fg: rgb(0xf2, 0xf2, 0xf2),
    toast_bg: rgb(0x2f, 0x5a, 0x38),
    toast_fg: rgb(0xe9, 0xf9, 0xec),
    status_ok: rgb(0x62, 0xd3, 0x6d),
    status_warn: rgb(0xf2, 0xad, 0x3d),
    status_err: rgb(0xe3, 0x58, 0x58),
};

pub const LIGHT_THEME: Theme = Theme {
    is_dark: false,
    bg: rgb(0xfa, 0xfa, 0xfc),
    surface: rgb(0xf3, 0xf4, 0xf7),
    surface_hover: rgb(0xe9, 0xeb, 0xf0),
    border: rgb(0xd4, 0xd7, 0xde),
    separator: rgb(0xdf, 0xe2, 0xe8),
    text: rgb(0x30, 0x32, 0x38),
    title: rgb(0x20, 0x22, 0x28),
    metadata: rgb(0x5f, 0x63, 0x6a),
    muted: rgb(0x68, 0x6b, 0x70),
    project: rgb(0x2a, 0x6b, 0xb8),
    track: rgb(0xd2, 0xd5, 0xdc),
    accent_blue: rgb(0x4b, 0x9a, 0xf2),
    accent_blue_hover: rgb(0x3b, 0x8a, 0xe3),
    mem_normal: rgb(0x3e, 0xb2, 0x4c),
    mem_warning: rgb(0xd9, 0x91, 0x20),
    mem_critical: rgb(0xd6, 0x45, 0x45),
    btn_bg: rgb(0xec, 0xee, 0xf2),
    btn_hover: rgb(0xdf, 0xe2, 0xe8),
    btn_active: rgb(0xd2, 0xd6, 0xde),
    input_bg: rgb(0xff, 0xff, 0xff),
    input_fg: rgb(0x20, 0x22, 0x28),
    toast_bg: rgb(0xd8, 0xf3, 0xdc),
    toast_fg: rgb(0x1b, 0x43, 0x32),
    status_ok: rgb(0x2d, 0x8a, 0x39),
    status_warn: rgb(0xb5, 0x74, 0x0e),
    status_err: rgb(0xc9, 0x36, 0x36),
};

pub fn get_theme(appearance: &str) -> &'static Theme {
    if appearance == "light" {
        &LIGHT_THEME
    } else {
        &DARK_THEME
    }
}

pub fn window_dpi(hwnd: HWND) -> i32 {
    if !hwnd.is_null() {
        let d = unsafe { GetDpiForWindow(hwnd) };
        if d >= 96 {
            return d as i32;
        }
    }
    96
}

pub fn sc(px: i32, dpi: i32) -> i32 {
    (px * dpi + 48) / 96
}

pub fn track_mouse_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&raw mut tme) };
}

pub fn apply_dwm_attributes(hwnd: HWND, dark: bool, rounded: bool) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        if rounded {
            let pref: i32 = 2; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(
                hwnd,
                33, // DWMWA_WINDOW_CORNER_PREFERENCE
                (&raw const pref).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
        let dark_val: i32 = i32::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            20, // DWMWA_USE_IMMERSIVE_DARK_MODE
            (&raw const dark_val).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// RAII GDI double buffer that guarantees zero handle leaks even on allocation failure.
pub struct DoubleBuffer {
    screen_dc: HDC,
    mem_dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    w: i32,
    h: i32,
}

impl DoubleBuffer {
    pub fn new(screen_dc: HDC, w: i32, h: i32) -> Self {
        if screen_dc.is_null() || w <= 0 || h <= 0 {
            return Self {
                screen_dc,
                mem_dc: null_mut(),
                bmp: null_mut(),
                old_bmp: null_mut(),
                w,
                h,
            };
        }
        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return Self {
                    screen_dc,
                    mem_dc: null_mut(),
                    bmp: null_mut(),
                    old_bmp: null_mut(),
                    w,
                    h,
                };
            }
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            if bmp.is_null() {
                DeleteDC(mem_dc);
                return Self {
                    screen_dc,
                    mem_dc: null_mut(),
                    bmp: null_mut(),
                    old_bmp: null_mut(),
                    w,
                    h,
                };
            }
            let old_bmp = SelectObject(mem_dc, bmp);
            Self {
                screen_dc,
                mem_dc,
                bmp,
                old_bmp,
                w,
                h,
            }
        }
    }

    pub fn dc(&self) -> HDC {
        if !self.mem_dc.is_null() {
            self.mem_dc
        } else {
            self.screen_dc
        }
    }

    pub fn present(&self) {
        if !self.mem_dc.is_null() && !self.screen_dc.is_null() {
            unsafe {
                BitBlt(self.screen_dc, 0, 0, self.w, self.h, self.mem_dc, 0, 0, SRCCOPY);
            }
        }
    }
}

impl Drop for DoubleBuffer {
    fn drop(&mut self) {
        if !self.mem_dc.is_null() {
            unsafe {
                if !self.old_bmp.is_null() {
                    SelectObject(self.mem_dc, self.old_bmp);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct FontSet {
    pub dpi: i32,
    pub ui7: HFONT,
    pub ui8: HFONT,
    pub ui8_bold: HFONT,
    pub ui9: HFONT,
    pub ui9_bold: HFONT,
    pub ui10_bold: HFONT,
    pub mono7: HFONT,
    pub mono8: HFONT,
}

impl FontSet {
    pub fn new(dpi: i32) -> Self {
        Self {
            dpi,
            ui7: create_font("Microsoft YaHei UI", 7, false, dpi),
            ui8: create_font("Microsoft YaHei UI", 8, false, dpi),
            ui8_bold: create_font("Microsoft YaHei UI", 8, true, dpi),
            ui9: create_font("Microsoft YaHei UI", 9, false, dpi),
            ui9_bold: create_font("Microsoft YaHei UI", 9, true, dpi),
            ui10_bold: create_font("Microsoft YaHei UI", 10, true, dpi),
            mono7: create_font("Consolas", 7, false, dpi),
            mono8: create_font("Consolas", 8, false, dpi),
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.ui7,
                self.ui8,
                self.ui8_bold,
                self.ui9,
                self.ui9_bold,
                self.ui10_bold,
                self.mono7,
                self.mono8,
            ] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
    }
}

pub fn create_font(family: &str, pt: i32, bold: bool, dpi: i32) -> HFONT {
    let height = -((pt * dpi + 36) / 72);
    let face = to_wide(family);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            if bold { FW_BOLD as i32 } else { FW_NORMAL as i32 },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        )
    }
}

pub fn fill_rect(hdc: HDC, r: &RECT, color: COLORREF) {
    if hdc.is_null() {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(color);
        if !brush.is_null() {
            FillRect(hdc, r, brush);
            DeleteObject(brush);
        }
    }
}

pub fn fill_round_rect(hdc: HDC, r: &RECT, radius: i32, fill: COLORREF, border: Option<COLORREF>) {
    if hdc.is_null() {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border.unwrap_or(fill));
        if !brush.is_null() && !pen.is_null() {
            let old_b = SelectObject(hdc, brush);
            let old_p = SelectObject(hdc, pen);
            RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
        }
        if !brush.is_null() {
            DeleteObject(brush);
        }
        if !pen.is_null() {
            DeleteObject(pen);
        }
    }
}

pub fn draw_text_line(
    hdc: HDC,
    text: &str,
    r: RECT,
    font: HFONT,
    color: COLORREF,
    align_right: bool,
    center: bool,
) {
    if hdc.is_null() {
        return;
    }
    let wide = to_wide(text);
    let mut rc = r;
    let mut flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    flags |= if center {
        1 // DT_CENTER
    } else if align_right {
        DT_RIGHT
    } else {
        DT_LEFT
    };
    unsafe {
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let old = SelectObject(hdc, font);
        DrawTextW(hdc, wide.as_ptr(), (wide.len().saturating_sub(1)) as i32, &raw mut rc, flags);
        SelectObject(hdc, old);
    }
}

pub fn measure_text_width(hdc: HDC, text: &str, font: HFONT) -> i32 {
    if hdc.is_null() {
        return 0;
    }
    let wide = to_wide(text);
    let mut rc = make_rect(0, 0, 0, 0);
    unsafe {
        let old = SelectObject(hdc, font);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len().saturating_sub(1)) as i32,
            &raw mut rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
    }
    rc.right - rc.left
}

pub fn measure_wrapped_height(hdc: HDC, text: &str, width: i32, font: HFONT) -> i32 {
    if hdc.is_null() || text.is_empty() || width <= 0 {
        return 0;
    }
    let wide = to_wide(text);
    let mut rc = make_rect(0, 0, width, 0);
    unsafe {
        let old = SelectObject(hdc, font);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len().saturating_sub(1)) as i32,
            &raw mut rc,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | 0x0000_2000,
        );
        SelectObject(hdc, old);
    }
    rc.bottom - rc.top
}

pub fn draw_text_wrapped(hdc: HDC, text: &str, r: RECT, font: HFONT, color: COLORREF) {
    if hdc.is_null() {
        return;
    }
    let wide = to_wide(text);
    let mut rc = r;
    unsafe {
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let old = SelectObject(hdc, font);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len().saturating_sub(1)) as i32,
            &raw mut rc,
            DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | 0x0000_2000,
        );
        SelectObject(hdc, old);
    }
}

pub fn pt_in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn make_rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT { left, top, right, bottom }
}
