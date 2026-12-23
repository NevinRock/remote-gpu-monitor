use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};

use windows_sys::Win32::Foundation::{GlobalFree, FILETIME, HWND, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::config::default_config_path;

const CF_UNICODETEXT: u32 = 13;
const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;

pub fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn from_wide_slice(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

pub fn atomic_replace_file(src: &Path, dst: &Path) -> bool {
    let src_w = to_wide(&src.to_string_lossy());
    let dst_w = to_wide(&dst.to_string_lossy());
    unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        ) != 0
    }
}

pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        if let Some(dir) = default_config_path().parent() {
            let _ = std::fs::create_dir_all(dir);
            let log_path = dir.join("crash.log");
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
                let ts = format_local_ymd_hms(crate::policy::now_epoch_ms());
                let _ = writeln!(file, "[{ts}] PANIC: {info}");
            }
        }
    }));
}

pub fn epoch_ms_to_local_systemtime(epoch_ms: u64) -> SYSTEMTIME {
    let ft_val = epoch_ms.saturating_mul(10_000).saturating_add(EPOCH_DIFF_100NS);
    let utc = FILETIME {
        dwLowDateTime: (ft_val & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ft_val >> 32) as u32,
    };
    let mut utc_st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local_st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        if FileTimeToSystemTime(&raw const utc, &raw mut utc_st) != 0 {
            if SystemTimeToTzSpecificLocalTime(null(), &raw const utc_st, &raw mut local_st) != 0 {
                return local_st;
            }
            return utc_st;
        }
    }
    local_st
}

pub fn format_local_hms(epoch_ms: u64) -> String {
    let st = epoch_ms_to_local_systemtime(epoch_ms);
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

pub fn format_local_ymd_hms(epoch_ms: u64) -> String {
    let st = epoch_ms_to_local_systemtime(epoch_ms);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

pub fn copy_to_clipboard(hwnd: HWND, text: &str) -> bool {
    let wide = to_wide(text);
    let bytes = wide.len().saturating_mul(std::mem::size_of::<u16>());
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem).cast::<u16>();
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        let ok = !SetClipboardData(CF_UNICODETEXT, hmem).is_null();
        if !ok {
            // Ownership transfers to the system only when SetClipboardData succeeds.
            GlobalFree(hmem);
        }
        CloseClipboard();
        ok
    }
}

pub fn open_url(url: &str) {
    let op = to_wide("open");
    let target = to_wide(url);
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

pub fn browse_file(owner: HWND, title: &str, filters: &[(&str, &str)]) -> Option<String> {
    let title_w = to_wide(title);
    let mut filter_w: Vec<u16> = Vec::new();
    for (desc, pat) in filters {
        filter_w.extend(OsStr::new(desc).encode_wide());
        filter_w.push(0);
        filter_w.extend(OsStr::new(pat).encode_wide());
        filter_w.push(0);
    }
    filter_w.push(0);

    let mut file_buf = vec![0u16; 1024];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title_w.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&raw mut ofn) };
    if ok != 0 {
        let s = from_wide_slice(&file_buf);
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}
