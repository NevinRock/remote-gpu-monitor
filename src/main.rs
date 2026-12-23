#![cfg_attr(not(test), windows_subsystem = "windows")]

mod collector;
mod config;
mod formatters;
mod i18n;
mod monitor;
mod parser;
mod policy;
mod popup;
mod power;
mod settings;
mod theme;
mod tray;
mod win_util;

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, MB_ICONINFORMATION,
    MB_OK, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_LBUTTONUP, WM_NCDESTROY, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_USER,
    WNDCLASSEXW,
};

use crate::config::{AppConfig, ConfigStore};
use crate::formatters::{format_copy_text, format_tray_tooltip};
use crate::i18n::tr;
use crate::monitor::Monitor;
use crate::popup::{PopupAction, PopupCallbacks, PopupWindow};
use crate::settings::{SettingsCallbacks, SettingsWindow};
use crate::tray::{get_cursor_pos, show_popup_menu, PopupMenuItem, SingleInstanceLock, TrayIcon};
use crate::win_util::{copy_to_clipboard, install_panic_hook, to_wide};

pub const REPO_URL: &str = "https://github.com/NevinRock/remote-gpu-monitor";

const WM_TRAY: u32 = WM_USER + 20;
const WM_APP_MONITOR_CHANGED: u32 = WM_USER + 21;
const WM_APP_START_ACTION: u32 = WM_USER + 22;
const WM_APP_OPEN_SETTINGS: u32 = WM_USER + 23;

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

/// Pure application state; never held across Win32 calls that can re-enter `host_wndproc`.
struct AppData {
    store: ConfigStore,
    config: AppConfig,
    monitor: Arc<Monitor>,
    hwnd: HWND,
    tray: Option<TrayIcon>,
    quitting: bool,
}

impl AppData {
    fn update_tooltip(&mut self) {
        let status = self.monitor.status();
        let tip = format_tray_tooltip(&status, &status.config.ui_language);
        if let Some(tray) = &mut self.tray {
            tray.set_tooltip(&tip);
        }
    }

    fn apply_config(&mut self, cfg: AppConfig) {
        self.config = self.store.save(&cfg);
        self.monitor.configure(self.config.clone());
        self.update_tooltip();
        unsafe { PostMessageW(self.hwnd, WM_APP_MONITOR_CHANGED, 0, 0) };
    }

    fn select_server(&mut self, server_id: &str) {
        if self.config.active_server_id == server_id {
            return;
        }
        let next = self.config.with_active_server(server_id);
        self.apply_config(next);
    }

    fn set_interval(&mut self, sec: u32) {
        let mut next = self.config.clone();
        next.refresh_interval = sec;
        self.apply_config(next);
    }

    fn toggle_pause(&self) {
        if self.monitor.status().paused {
            self.monitor.resume();
        } else {
            self.monitor.pause();
        }
    }

    fn copy_status(&self) {
        let status = self.monitor.status();
        let text = format_copy_text(&status, &status.config.ui_language);
        copy_to_clipboard(self.hwnd, &text);
    }

    fn build_tray_menu(&self) -> (HWND, Vec<PopupMenuItem>, Vec<String>) {
        let status = self.monitor.status();
        let lang = status.config.ui_language.as_str();
        let can_refresh = !status.paused && !status.config.primary_host().is_empty();

        let mut items = vec![PopupMenuItem::Command {
            id: 1,
            label: tr(lang, "showPanel").into(),
            enabled: true,
            checked: false,
        }];

        let mut server_ids = Vec::new();
        if status.config.servers.len() > 1 {
            items.push(PopupMenuItem::Separator);
            for (i, srv) in status.config.servers.iter().enumerate() {
                server_ids.push(srv.id.clone());
                items.push(PopupMenuItem::Command {
                    id: 100 + i,
                    label: srv.menu_label(),
                    enabled: true,
                    checked: srv.id == status.config.active_server_id,
                });
            }
        }

        items.extend([
            PopupMenuItem::Separator,
            PopupMenuItem::Command {
                id: 2,
                label: tr(lang, "refreshNow").into(),
                enabled: can_refresh,
                checked: false,
            },
            PopupMenuItem::Command {
                id: 3,
                label: tr(lang, if status.paused { "resume" } else { "pause" }).into(),
                enabled: true,
                checked: false,
            },
            PopupMenuItem::Command {
                id: 4,
                label: tr(lang, "copyStatus").into(),
                enabled: true,
                checked: false,
            },
            PopupMenuItem::Separator,
            PopupMenuItem::Command {
                id: 5,
                label: tr(lang, "connectionSettings").into(),
                enabled: true,
                checked: false,
            },
            PopupMenuItem::Separator,
            PopupMenuItem::Command {
                id: 6,
                label: tr(lang, "exit").into(),
                enabled: true,
                checked: false,
            },
        ]);
        (self.hwnd, items, server_ids)
    }
}

struct HostContext {
    data: Rc<RefCell<AppData>>,
    popup: RefCell<Option<PopupWindow>>,
    settings: RefCell<Option<SettingsWindow>>,
}

impl HostContext {
    fn quit(&self) {
        let hwnd = {
            let mut d = self.data.borrow_mut();
            if d.quitting {
                return;
            }
            d.quitting = true;
            d.monitor.stop();
            d.tray = None;
            d.hwnd
        };
        if let Some(mut s) = self.settings.borrow_mut().take() {
            s.destroy();
        }
        if let Some(mut p) = self.popup.borrow_mut().take() {
            p.destroy();
        }
        unsafe { DestroyWindow(hwnd) };
    }
}

fn main() {
    install_panic_hook();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let open_panel = args.iter().any(|a| a == "--show");
    let open_settings = args.iter().any(|a| a == "--settings");

    let store = ConfigStore::default_store();
    let config = store.load();

    let Some(_lock) = SingleInstanceLock::acquire(r"Local\RemoteGpuMonitorWindows") else {
        let title = to_wide(tr(&config.ui_language, "appTitle"));
        let msg = to_wide(tr(&config.ui_language, "alreadyRunning"));
        unsafe { MessageBoxW(null_mut(), msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION) };
        return;
    };

    let class_name = to_wide("RemoteGpuMonitorHostClass");
    let hwnd = unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(host_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&raw const wc);
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            to_wide("RemoteGpuMonitorHost").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let tb_msg = unsafe { RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr()) };
    TASKBAR_CREATED_MSG.store(tb_msg, Ordering::Relaxed);

    let hwnd_raw = hwnd as usize;
    let monitor = Arc::new(Monitor::new(config.clone(), move || unsafe {
        PostMessageW(hwnd_raw as HWND, WM_APP_MONITOR_CHANGED, 0, 0);
    }));

    let initial_tip = format_tray_tooltip(&monitor.status(), &config.ui_language);
    let tray = TrayIcon::new(hwnd, WM_TRAY, &initial_tip);

    let data = Rc::new(RefCell::new(AppData {
        store,
        config: config.clone(),
        monitor: monitor.clone(),
        hwnd,
        tray: Some(tray),
        quitting: false,
    }));

    let popup = PopupWindow::new(Rc::new(PopupCallbacks {
        get_status: {
            let m = monitor.clone();
            Box::new(move || m.status())
        },
        dispatch: {
            let d = data.clone();
            Box::new(move |action| match action {
                PopupAction::Refresh => d.borrow().monitor.refresh(),
                PopupAction::TogglePause => d.borrow().toggle_pause(),
                PopupAction::CopyStatus => d.borrow().copy_status(),
                PopupAction::SetInterval(sec) => d.borrow_mut().set_interval(sec),
                PopupAction::SelectServer(id) => d.borrow_mut().select_server(&id),
                PopupAction::OpenSettings => unsafe {
                    PostMessageW(hwnd_raw as HWND, WM_APP_OPEN_SETTINGS, 0, 0);
                },
                PopupAction::Exit => unsafe {
                    PostMessageW(hwnd_raw as HWND, WM_CLOSE, 0, 0);
                },
            })
        },
    }));

    let settings = SettingsWindow::new(Rc::new(SettingsCallbacks {
        get_config: {
            let d = data.clone();
            Box::new(move || d.borrow().config.clone())
        },
        on_save: {
            let d = data.clone();
            Box::new(move |cfg| d.borrow_mut().apply_config(cfg))
        },
    }));

    let ctx = Box::new(HostContext {
        data,
        popup: RefCell::new(Some(popup)),
        settings: RefCell::new(Some(settings)),
    });
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(ctx) as isize) };

    monitor.start();

    let start_mode: usize = if open_settings || config.primary_host().is_empty() {
        1
    } else if open_panel {
        2
    } else {
        0
    };
    if start_mode != 0 {
        unsafe { PostMessageW(hwnd, WM_APP_START_ACTION, start_mode, 0) };
    }

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&raw mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

unsafe extern "system" fn host_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const HostContext;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ptr as *mut HostContext));
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ctx = &*ptr;

    if msg == WM_TRAY {
        let event = (lparam as u32) & 0xFFFF;
        if event == WM_LBUTTONUP {
            let pos = get_cursor_pos();
            if let Ok(p) = ctx.popup.try_borrow() {
                if let Some(win) = p.as_ref() {
                    win.toggle(pos);
                }
            }
            return 0;
        }
        if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
            let (menu_hwnd, items, server_ids) = ctx.data.borrow().build_tray_menu();
            let (x, y) = get_cursor_pos();
            if let Some(cmd) = show_popup_menu(menu_hwnd, &items, x, y, true) {
                match cmd {
                    1 => {
                        if let Ok(p) = ctx.popup.try_borrow() {
                            if let Some(win) = p.as_ref() {
                                win.show();
                            }
                        }
                    }
                    2 => ctx.data.borrow().monitor.refresh(),
                    3 => ctx.data.borrow().toggle_pause(),
                    4 => ctx.data.borrow().copy_status(),
                    5 => {
                        if let Ok(s) = ctx.settings.try_borrow() {
                            if let Some(win) = s.as_ref() {
                                win.open();
                            }
                        }
                    }
                    6 => ctx.quit(),
                    c if c >= 100 => {
                        if let Some(id) = server_ids.get(c - 100) {
                            ctx.data.borrow_mut().select_server(id);
                        }
                    }
                    _ => {}
                }
            }
            return 0;
        }
        return 0;
    }

    if msg == WM_APP_MONITOR_CHANGED {
        if let Ok(mut d) = ctx.data.try_borrow_mut() {
            d.update_tooltip();
        }
        if let Ok(p) = ctx.popup.try_borrow() {
            if let Some(win) = p.as_ref() {
                win.on_data_changed();
            }
        }
        return 0;
    }

    if msg == WM_APP_OPEN_SETTINGS {
        if let Ok(s) = ctx.settings.try_borrow() {
            if let Some(win) = s.as_ref() {
                win.open();
            }
        }
        return 0;
    }

    if msg == WM_APP_START_ACTION {
        if wparam == 1 {
            if let Ok(s) = ctx.settings.try_borrow() {
                if let Some(win) = s.as_ref() {
                    win.open();
                }
            }
        } else if wparam == 2 {
            if let Ok(p) = ctx.popup.try_borrow() {
                if let Some(win) = p.as_ref() {
                    win.show();
                }
            }
        }
        return 0;
    }

    let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if tb_msg != 0 && msg == tb_msg {
        if let Ok(d) = ctx.data.try_borrow() {
            if let Some(t) = &d.tray {
                t.add();
            }
        }
        return 0;
    }

    match msg {
        WM_POWERBROADCAST => {
            if wparam == PBT_APMRESUMEAUTOMATIC as usize || wparam == PBT_APMRESUMESUSPEND as usize {
                if let Ok(d) = ctx.data.try_borrow() {
                    d.monitor.refresh();
                }
            }
            1
        }
        WM_SETTINGCHANGE => {
            if let Ok(mut d) = ctx.data.try_borrow_mut() {
                if let Some(t) = &mut d.tray {
                    t.refresh_theme_icon();
                }
            }
            0
        }
        WM_CLOSE => {
            ctx.quit();
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
