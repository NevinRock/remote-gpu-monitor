use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, POINT, RECT,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadImageW, PostMessageW,
    SetForegroundWindow, SystemParametersInfoW, TrackPopupMenu, HICON, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_SHARED, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SPI_GETWORKAREA, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN,
};

use crate::power::is_taskbar_light_theme;
use crate::win_util::to_wide;

pub const ICON_APP: u16 = 1;
pub const ICON_TRAY_DARK: u16 = 2;
pub const ICON_TRAY_LIGHT: u16 = 3;

pub fn get_work_area_at(pt: (i32, i32)) -> RECT {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST);
        if !hmon.is_null() {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &raw mut info) != 0 {
                return info.rcWork;
            }
        }
        let mut rect: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut rect).cast(), 0) != 0 {
            return rect;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

pub fn get_work_area() -> RECT {
    get_work_area_at(get_cursor_pos())
}

pub fn get_cursor_pos() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&raw mut pt) } != 0 {
        (pt.x, pt.y)
    } else {
        (0, 0)
    }
}

/// Load an embedded icon using `LR_SHARED` so the OS caches and reuses the handle without leaks.
pub fn load_embedded_icon(id: u16) -> HICON {
    unsafe {
        let hinst = GetModuleHandleW(null());
        LoadImageW(
            hinst,
            id as usize as *const u16,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        )
    }
}

pub fn pick_tray_icon_id() -> u16 {
    if is_taskbar_light_theme() {
        ICON_TRAY_DARK
    } else {
        ICON_TRAY_LIGHT
    }
}

pub struct SingleInstanceLock {
    handle: HANDLE,
}

impl SingleInstanceLock {
    pub fn acquire(name: &str) -> Option<Self> {
        let wide = to_wide(name);
        unsafe {
            let handle = CreateMutexW(null(), 0, wide.as_ptr());
            if handle.is_null() {
                return Some(Self { handle: null_mut() });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

pub enum PopupMenuItem {
    Separator,
    Command {
        id: usize,
        label: String,
        enabled: bool,
        checked: bool,
    },
}

pub fn show_popup_menu(
    hwnd: HWND,
    items: &[PopupMenuItem],
    x: i32,
    y: i32,
    align_bottom: bool,
) -> Option<usize> {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return None;
        }
        for item in items {
            match item {
                PopupMenuItem::Separator => {
                    AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
                }
                PopupMenuItem::Command {
                    id,
                    label,
                    enabled,
                    checked,
                } => {
                    let mut flags = MF_STRING;
                    if !enabled {
                        flags |= MF_GRAYED;
                    }
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    let wide = to_wide(label);
                    AppendMenuW(hmenu, flags, *id, wide.as_ptr());
                }
            }
        }

        SetForegroundWindow(hwnd);
        let align = if align_bottom { TPM_BOTTOMALIGN } else { TPM_TOPALIGN };
        let cmd = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | align | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            x,
            y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, 0, 0, 0);
        DestroyMenu(hmenu);
        if cmd != 0 { Some(cmd as usize) } else { None }
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    callback_msg: u32,
    icon_id: u16,
    hicon: HICON,
    tooltip: String,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, callback_msg: u32, tooltip: &str) -> Self {
        let icon_id = pick_tray_icon_id();
        let mut hicon = load_embedded_icon(icon_id);
        if hicon.is_null() {
            hicon = load_embedded_icon(ICON_APP);
        }
        let icon = Self {
            hwnd,
            callback_msg,
            icon_id,
            hicon,
            tooltip: tooltip.chars().take(127).collect(),
        };
        icon.add();
        icon
    }

    fn build_nid(&self, flags: u32) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = 1;
        nid.uFlags = flags;
        nid.uCallbackMessage = self.callback_msg;
        if (flags & NIF_ICON) != 0 {
            nid.hIcon = self.hicon;
        }
        if (flags & NIF_TIP) != 0 {
            let wide = to_wide(&self.tooltip);
            let copy_len = wide.len().min(nid.szTip.len());
            nid.szTip[..copy_len].copy_from_slice(&wide[..copy_len]);
        }
        nid
    }

    pub fn add(&self) {
        let nid = self.build_nid(NIF_MESSAGE | NIF_ICON | NIF_TIP);
        unsafe { Shell_NotifyIconW(NIM_ADD, &raw const nid) };
    }

    pub fn set_tooltip(&mut self, tooltip: &str) {
        let next: String = tooltip.chars().take(127).collect();
        if next == self.tooltip {
            return;
        }
        self.tooltip = next;
        let nid = self.build_nid(NIF_TIP);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const nid) };
    }

    pub fn refresh_theme_icon(&mut self) {
        let next_id = pick_tray_icon_id();
        if next_id == self.icon_id {
            return;
        }
        let next_icon = load_embedded_icon(next_id);
        if !next_icon.is_null() {
            self.icon_id = next_id;
            self.hicon = next_icon;
            let nid = self.build_nid(NIF_ICON);
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &raw const nid) };
        }
    }

    pub fn remove(&self) {
        let nid = self.build_nid(0);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const nid) };
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        // `hicon` was loaded with `LR_SHARED`, so it must not be passed to DestroyIcon.
    }
}
