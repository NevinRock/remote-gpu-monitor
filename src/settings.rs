use std::cell::RefCell;
use std::collections::HashSet;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, InvalidateRect, SetBkColor, SetTextColor,
    HBRUSH, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, LoadCursorW, MoveWindow, PostMessageW, RegisterClassExW, SendMessageW,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    ES_AUTOHSCROLL, GWLP_USERDATA, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, SWP_NOMOVE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, WM_CLOSE, WM_CTLCOLOREDIT, WM_DPICHANGED, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SETICON,
    WM_USER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};

use crate::collector::{collect_with_fallback, Collector, GpuCollector};
use crate::config::{new_server_id, set_windows_autostart, AppConfig, ServerConfig};
use crate::i18n::{tr, tr_default_server, tr_seconds, tr_test_success, APPEARANCES};
use crate::policy::INTERVALS;
use crate::theme::{
    apply_dwm_attributes, draw_text_line, draw_text_wrapped, fill_rect, fill_round_rect,
    get_theme, make_rect, measure_text_width, pt_in_rect, sc, track_mouse_leave, window_dpi,
    DoubleBuffer, FontSet, Theme,
};
use crate::tray::{get_work_area, load_embedded_icon, ICON_APP};
use crate::win_util::{browse_file, from_wide_slice, lock_or_recover, open_url, to_wide};
use crate::REPO_URL;

const WIN_W_DIP: i32 = 500;
const WM_APP_TEST_DONE: u32 = WM_USER + 40;
const WM_SETTINGS_OPEN: u32 = WM_USER + 41;

#[derive(Clone)]
enum HitAction {
    SetLang(&'static str),
    SetAppearance(&'static str),
    SelectServer(String),
    AddServer,
    RemoveServer,
    TestConnection,
    BrowseConfig,
    BrowseExe,
    SetBaseInterval(u32),
    SetBatteryInterval(u32),
    TogglePowerAware,
    ToggleAutoStart,
    OpenGitHub,
    Save,
    Close,
}

struct HitItem {
    rect: RECT,
    action: HitAction,
    enabled: bool,
}

pub struct SettingsCallbacks {
    pub get_config: Box<dyn Fn() -> AppConfig>,
    pub on_save: Box<dyn Fn(AppConfig)>,
}

struct SettingsState {
    hwnd: HWND,
    cb: Rc<SettingsCallbacks>,
    collector: Arc<Collector>,
    alive: Arc<AtomicBool>,
    test_gen: u64,
    test_result: Arc<Mutex<Option<(u64, bool, String)>>>,
    visible: bool,
    servers: Vec<ServerConfig>,
    editing_id: String,
    ui_language: String,
    appearance: String,
    refresh_interval: u32,
    battery_interval: u32,
    power_aware: bool,
    auto_start: bool,
    testing: bool,
    test_status: Option<(bool, String)>,
    saved_message: String,
    edits: [HWND; 5], // name, primary, fallback, ssh_cfg, ssh_exe
    edit_brush: HBRUSH,
    edit_brush_color: u32,
    hits: Vec<HitItem>,
    hover_idx: Option<usize>,
    tracking_mouse: bool,
    fonts: Option<FontSet>,
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        self.collector.cancel();
        if !self.edit_brush.is_null() {
            unsafe { DeleteObject(self.edit_brush) };
            self.edit_brush = null_mut();
        }
    }
}

/// Safe handle wrapper: owns only `HWND`; `SettingsState` is owned by `GWLP_USERDATA`
/// and freed in `WM_NCDESTROY`, preventing any aliased `&mut` UB across Win32 callbacks.
pub struct SettingsWindow {
    hwnd: HWND,
}

impl SettingsWindow {
    pub fn new(cb: Rc<SettingsCallbacks>) -> Self {
        let class_name = to_wide("RemoteGpuMonitorSettingsClass");
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(null());
            let app_icon = load_embedded_icon(ICON_APP);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(settings_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: app_icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: app_icon,
            };
            RegisterClassExW(&raw const wc);

            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                to_wide("Remote GPU Monitor").as_ptr(),
                style,
                100,
                100,
                WIN_W_DIP,
                640,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if !hwnd.is_null() {
                if !app_icon.is_null() {
                    SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, app_icon as isize);
                    SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, app_icon as isize);
                }
                let edits = [
                    create_edit(hwnd, hinst),
                    create_edit(hwnd, hinst),
                    create_edit(hwnd, hinst),
                    create_edit(hwnd, hinst),
                    create_edit(hwnd, hinst),
                ];
                let state = Box::new(RefCell::new(SettingsState {
                    hwnd,
                    cb,
                    collector: Arc::new(Collector::new()),
                    alive: Arc::new(AtomicBool::new(true)),
                    test_gen: 0,
                    test_result: Arc::new(Mutex::new(None)),
                    visible: false,
                    servers: vec![ServerConfig::default()],
                    editing_id: "server-1".into(),
                    ui_language: "zh".into(),
                    appearance: "dark".into(),
                    refresh_interval: 60,
                    battery_interval: 300,
                    power_aware: true,
                    auto_start: false,
                    testing: false,
                    test_status: None,
                    saved_message: String::new(),
                    edits,
                    edit_brush: null_mut(),
                    edit_brush_color: 0,
                    hits: Vec::new(),
                    hover_idx: None,
                    tracking_mouse: false,
                    fonts: None,
                }));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            }
            hwnd
        };
        Self { hwnd }
    }

    pub fn open(&self) {
        if !self.hwnd.is_null() {
            unsafe { PostMessageW(self.hwnd, WM_SETTINGS_OPEN, 0, 0) };
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_null() {
            let h = self.hwnd;
            self.hwnd = null_mut();
            unsafe { DestroyWindow(h) };
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe fn create_edit(parent: HWND, hinst: *mut core::ffi::c_void) -> HWND {
    CreateWindowExW(
        0,
        to_wide("EDIT").as_ptr(),
        null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        0,
        0,
        100,
        22,
        parent,
        null_mut(),
        hinst,
        null(),
    )
}

fn set_edit_text(hwnd: HWND, text: &str) {
    if !hwnd.is_null() {
        let w = to_wide(text);
        unsafe { SetWindowTextW(hwnd, w.as_ptr()) };
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide_slice(&buf)
    }
}

struct SettingsLayoutPlan {
    title: String,
    ww: i32,
    wh: i32,
    edits: [HWND; 5],
    edit_rects: [RECT; 5],
    dark: bool,
    new_font: Option<*mut core::ffi::c_void>,
}

impl SettingsState {
    fn ensure_fonts_and_brush(&mut self) -> (i32, Option<*mut core::ffi::c_void>) {
        let dpi = window_dpi(self.hwnd);
        let mut new_font = None;
        if self.fonts.as_ref().is_none_or(|f| f.dpi != dpi) {
            let fs = FontSet::new(dpi);
            new_font = Some(fs.ui9);
            self.fonts = Some(fs);
        }
        let theme = get_theme(&self.appearance);
        if self.edit_brush.is_null() || self.edit_brush_color != theme.input_bg {
            if !self.edit_brush.is_null() {
                unsafe { DeleteObject(self.edit_brush) };
            }
            self.edit_brush = unsafe { CreateSolidBrush(theme.input_bg) };
            self.edit_brush_color = theme.input_bg;
        }
        (dpi, new_font)
    }

    fn sync_editing_server(&mut self) {
        let updated = ServerConfig {
            id: self.editing_id.clone(),
            display_name: get_edit_text(self.edits[0]),
            primary_host: get_edit_text(self.edits[1]),
            fallback_host: get_edit_text(self.edits[2]),
        };
        if let Some(slot) = self.servers.iter_mut().find(|s| s.id == self.editing_id) {
            *slot = updated;
        }
    }

    fn current_draft(&mut self, forced_active_id: Option<&str>) -> AppConfig {
        self.sync_editing_server();
        let editing_srv = self
            .servers
            .iter()
            .find(|s| s.id == self.editing_id)
            .cloned()
            .unwrap_or_else(|| self.servers.first().cloned().unwrap_or_default());

        let active_id = if let Some(id) = forced_active_id {
            id.to_string()
        } else if !editing_srv.primary_host.trim().is_empty() {
            editing_srv.id
        } else {
            let prev = (self.cb.get_config)().active_server_id;
            if self.servers.iter().any(|s| s.id == prev) {
                prev
            } else {
                self.servers.first().map(|s| s.id.clone()).unwrap_or_else(|| "server-1".into())
            }
        };

        AppConfig {
            servers: self.servers.clone(),
            active_server_id: active_id,
            ssh_config_path: get_edit_text(self.edits[3]),
            ssh_executable: get_edit_text(self.edits[4]),
            refresh_interval: self.refresh_interval,
            power_aware: self.power_aware,
            battery_interval: self.battery_interval,
            ui_language: self.ui_language.clone(),
            appearance: self.appearance.clone(),
            auto_start: self.auto_start,
        }
        .normalized()
    }

    fn server_tab_rows(&self) -> usize {
        self.servers.len().max(1).div_ceil(4)
    }

    fn compute_layout(&self, dpi: i32) -> (i32, i32, [RECT; 5]) {
        let w = sc(WIN_W_DIP, dpi);
        let pad = sc(16, dpi);
        let card_pad = sc(12, dpi);
        let inner_l = pad + card_pad;
        let inner_r = w - pad - card_pad;
        let lbl_w = sc(144, dpi);
        let ed_x = inner_l + lbl_w;
        let browse_w = sc(64, dpi);
        let ed_h = sc(24, dpi);
        let row_step = sc(30, dpi);

        let mut y = sc(12, dpi);
        y += sc(20, dpi) + sc(8, dpi) + sc(28, dpi) * 2 + sc(8, dpi); // appearance
        y += sc(10, dpi) + sc(20, dpi) + sc(30, dpi) + sc(8, dpi); // connection header
        let tab_rows = self.server_tab_rows() as i32;
        y += tab_rows * sc(26, dpi) + (tab_rows - 1) * sc(4, dpi) + sc(10, dpi);

        let r_name = make_rect(ed_x, y, inner_r, y + ed_h);
        y += row_step;
        let r_primary = make_rect(ed_x, y, inner_r, y + ed_h);
        y += row_step;
        let r_fallback = make_rect(ed_x, y, inner_r, y + ed_h);
        y += row_step + sc(44, dpi);

        let r_cfg = make_rect(ed_x, y, inner_r - browse_w - sc(6, dpi), y + ed_h);
        y += row_step;
        let r_exe = make_rect(ed_x, y, inner_r - browse_w - sc(6, dpi), y + ed_h);
        y += row_step + sc(4, dpi);

        y += sc(10, dpi) + sc(20, dpi) + sc(8, dpi) + sc(28, dpi) * 2 + sc(36, dpi) + sc(8, dpi); // polling
        y += sc(10, dpi) + sc(20, dpi) + sc(8, dpi) + sc(36, dpi) + sc(8, dpi); // windows options
        y += sc(14, dpi) + sc(30, dpi) + sc(14, dpi); // footer

        (w, y, [r_name, r_primary, r_fallback, r_cfg, r_exe])
    }

    fn plan_relayout(&mut self) -> SettingsLayoutPlan {
        let (dpi, new_font) = self.ensure_fonts_and_brush();
        let theme = get_theme(&self.appearance);
        let lang = self.ui_language.as_str();
        let title = format!("{} — {}", tr(lang, "appTitle"), tr(lang, "connectionSettings").trim_end_matches('…'));
        let (cw, ch, edit_rects) = self.compute_layout(dpi);

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let mut wr = make_rect(0, 0, cw, ch);
        unsafe { AdjustWindowRectExForDpi(&raw mut wr, style, 0, 0, dpi as u32) };

        SettingsLayoutPlan {
            title,
            ww: wr.right - wr.left,
            wh: wr.bottom - wr.top,
            edits: self.edits,
            edit_rects,
            dark: theme.is_dark,
            new_font,
        }
    }

    fn paint(&mut self) {
        let (dpi, _) = self.ensure_fonts_and_brush();
        let theme = get_theme(&self.appearance);
        let lang = self.ui_language.as_str();
        let (w, h, edits) = self.compute_layout(dpi);

        let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        let screen_dc = unsafe { BeginPaint(self.hwnd, &raw mut ps) };
        let db = DoubleBuffer::new(screen_dc, w, h);
        let mem_dc = db.dc();

        let Some(fonts) = self.fonts.as_ref() else {
            unsafe { EndPaint(self.hwnd, &raw const ps) };
            return;
        };

        let mut hits: Vec<HitItem> = Vec::with_capacity(32);
        fill_rect(mem_dc, &make_rect(0, 0, w, h), theme.bg);
        let pad = sc(16, dpi);
        let cpad = sc(12, dpi);
        let inner_l = pad + cpad;
        let inner_r = w - pad - cpad;
        let lbl_w = sc(144, dpi);

        // --- Appearance ---
        let mut y = sc(12, dpi);
        draw_text_line(mem_dc, tr(lang, "appearance"), make_rect(pad, y, w - pad, y + sc(18, dpi)), fonts.ui9_bold, theme.title, false, false);
        y += sc(20, dpi);
        let app_card = make_rect(pad, y, w - pad, y + sc(72, dpi));
        fill_round_rect(mem_dc, &app_card, sc(6, dpi), theme.surface, Some(theme.border));
        y += sc(8, dpi);

        paint_option_row(
            mem_dc, &mut hits, self.hover_idx, inner_l, inner_r, y, lbl_w, tr(lang, "language"),
            &[("中文", self.ui_language == "zh", HitAction::SetLang("zh")), ("English", self.ui_language == "en", HitAction::SetLang("en"))],
            theme, fonts, dpi,
        );
        y += sc(28, dpi);
        paint_option_row(
            mem_dc, &mut hits, self.hover_idx, inner_l, inner_r, y, lbl_w, tr(lang, "theme"),
            &[
                (tr(lang, APPEARANCES[0]), self.appearance == "dark", HitAction::SetAppearance("dark")),
                (tr(lang, APPEARANCES[1]), self.appearance == "light", HitAction::SetAppearance("light")),
            ],
            theme, fonts, dpi,
        );
        y = app_card.bottom + sc(10, dpi);

        // --- Connection ---
        draw_text_line(mem_dc, tr(lang, "connection"), make_rect(pad, y, w - pad, y + sc(18, dpi)), fonts.ui9_bold, theme.title, false, false);
        y += sc(20, dpi);
        draw_text_wrapped(mem_dc, tr(lang, "connectionHint"), make_rect(pad, y, w - pad, y + sc(28, dpi)), fonts.ui8, theme.muted);
        y += sc(30, dpi);

        let conn_bottom = edits[4].bottom + sc(10, dpi);
        fill_round_rect(mem_dc, &make_rect(pad, y, w - pad, conn_bottom), sc(6, dpi), theme.surface, Some(theme.border));

        y += sc(8, dpi);
        let add_w = measure_text_width(mem_dc, tr(lang, "addServer"), fonts.ui8) + sc(16, dpi);
        let rem_w = measure_text_width(mem_dc, tr(lang, "removeServer"), fonts.ui8) + sc(16, dpi);
        let rem_r = make_rect(inner_r - rem_w, y, inner_r, y + sc(24, dpi));
        let add_r = make_rect(rem_r.left - sc(5, dpi) - add_w, y, rem_r.left - sc(5, dpi), y + sc(24, dpi));

        let add_idx = hits.len();
        hits.push(HitItem { rect: add_r, action: HitAction::AddServer, enabled: true });
        paint_btn(mem_dc, &add_r, tr(lang, "addServer"), true, false, self.hover_idx == Some(add_idx), theme, fonts.ui8, dpi);

        let can_rem = self.servers.len() > 1;
        let rem_idx = hits.len();
        hits.push(HitItem { rect: rem_r, action: HitAction::RemoveServer, enabled: can_rem });
        paint_btn(mem_dc, &rem_r, tr(lang, "removeServer"), can_rem, false, self.hover_idx == Some(rem_idx), theme, fonts.ui8, dpi);

        let tabs_right = add_r.left - sc(8, dpi);
        let mut tx = inner_l;
        let mut ty = y;
        for (i, srv) in self.servers.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                tx = inner_l;
                ty += sc(30, dpi);
            }
            let raw = if !srv.display_name.trim().is_empty() {
                srv.display_name.trim().to_string()
            } else if !srv.primary_host.trim().is_empty() {
                srv.primary_host.trim().to_string()
            } else {
                tr_default_server(lang, i + 1)
            };
            let label: String = if raw.chars().count() > 12 {
                format!("{}…", raw.chars().take(11).collect::<String>())
            } else {
                raw
            };
            let tw = (measure_text_width(mem_dc, &label, fonts.ui8_bold) + sc(16, dpi))
                .min(((tabs_right - inner_l) / 2).max(sc(48, dpi)));
            let tr_rect = make_rect(tx, ty, (tx + tw).min(tabs_right), ty + sc(24, dpi));
            let is_ed = srv.id == self.editing_id;
            let idx = hits.len();
            hits.push(HitItem { rect: tr_rect, action: HitAction::SelectServer(srv.id.clone()), enabled: true });
            paint_btn(mem_dc, &tr_rect, &label, true, is_ed, self.hover_idx == Some(idx), theme, if is_ed { fonts.ui8_bold } else { fonts.ui8 }, dpi);
            tx = tr_rect.right + sc(5, dpi);
        }

        fill_rect(mem_dc, &make_rect(inner_l, edits[0].top - sc(6, dpi), inner_r, edits[0].top - sc(6, dpi) + 1), theme.separator);

        for (lbl, er) in [tr(lang, "displayName"), tr(lang, "primaryHost"), tr(lang, "fallbackHost")].into_iter().zip(&edits[0..3]) {
            draw_text_line(mem_dc, lbl, make_rect(inner_l, er.top, inner_l + lbl_w - sc(6, dpi), er.bottom), fonts.ui8, theme.text, false, false);
            fill_round_rect(mem_dc, er, sc(4, dpi), theme.input_bg, Some(theme.border));
        }

        let test_y = edits[2].bottom + sc(6, dpi);
        let test_r = make_rect(inner_r - sc(64, dpi), test_y + sc(4, dpi), inner_r, test_y + sc(28, dpi));
        let test_idx = hits.len();
        hits.push(HitItem { rect: test_r, action: HitAction::TestConnection, enabled: !self.testing });
        paint_btn(mem_dc, &test_r, tr(lang, "test"), !self.testing, false, self.hover_idx == Some(test_idx), theme, fonts.ui8, dpi);

        draw_text_line(mem_dc, tr(lang, "testConnection"), make_rect(inner_l, test_y, test_r.left - sc(8, dpi), test_y + sc(16, dpi)), fonts.ui9_bold, theme.text, false, false);
        let (sub_txt, sub_col) = if self.testing {
            (tr(lang, "testing").to_string(), theme.status_warn)
        } else if let Some((ok, msg)) = &self.test_status {
            (msg.clone(), if *ok { theme.status_ok } else { theme.status_err })
        } else {
            (tr(lang, "testHint").to_string(), theme.muted)
        };
        draw_text_line(mem_dc, &sub_txt, make_rect(inner_l, test_y + sc(17, dpi), test_r.left - sc(8, dpi), test_y + sc(33, dpi)), fonts.ui8, sub_col, false, false);

        fill_rect(mem_dc, &make_rect(inner_l, edits[3].top - sc(6, dpi), inner_r, edits[3].top - sc(6, dpi) + 1), theme.separator);

        for (lbl, er, act) in [
            (tr(lang, "sshConfigPath"), &edits[3], HitAction::BrowseConfig),
            (tr(lang, "sshExecutable"), &edits[4], HitAction::BrowseExe),
        ] {
            draw_text_line(mem_dc, lbl, make_rect(inner_l, er.top, inner_l + lbl_w - sc(6, dpi), er.bottom), fonts.ui8, theme.text, false, false);
            fill_round_rect(mem_dc, er, sc(4, dpi), theme.input_bg, Some(theme.border));
            let br = make_rect(er.right + sc(6, dpi), er.top, inner_r, er.bottom);
            let idx = hits.len();
            hits.push(HitItem { rect: br, action: act, enabled: true });
            paint_btn(mem_dc, &br, tr(lang, "browse"), true, false, self.hover_idx == Some(idx), theme, fonts.ui8, dpi);
        }

        // --- Polling ---
        y = conn_bottom + sc(10, dpi);
        draw_text_line(mem_dc, tr(lang, "polling"), make_rect(pad, y, w - pad, y + sc(18, dpi)), fonts.ui9_bold, theme.title, false, false);
        y += sc(20, dpi);
        let poll_card = make_rect(pad, y, w - pad, y + sc(108, dpi));
        fill_round_rect(mem_dc, &poll_card, sc(6, dpi), theme.surface, Some(theme.border));
        y += sc(8, dpi);

        let iv_labels: Vec<String> = INTERVALS.iter().map(|&s| tr_seconds(lang, s)).collect();
        let base_opts: Vec<(&str, bool, HitAction)> = INTERVALS.iter().zip(&iv_labels).map(|(&s, l)| (l.as_str(), self.refresh_interval == s, HitAction::SetBaseInterval(s))).collect();
        paint_option_row(mem_dc, &mut hits, self.hover_idx, inner_l, inner_r, y, lbl_w, tr(lang, "baseInterval"), &base_opts, theme, fonts, dpi);
        y += sc(28, dpi);

        let bat_opts: Vec<(&str, bool, HitAction)> = INTERVALS.iter().zip(&iv_labels).map(|(&s, l)| (l.as_str(), self.battery_interval == s, HitAction::SetBatteryInterval(s))).collect();
        paint_option_row(mem_dc, &mut hits, self.hover_idx, inner_l, inner_r, y, lbl_w, tr(lang, "batteryInterval"), &bat_opts, theme, fonts, dpi);
        y += sc(30, dpi);

        paint_checkbox_row(mem_dc, &mut hits, inner_l, inner_r, y, tr(lang, "powerAware"), tr(lang, "powerAwareHint"), self.power_aware, HitAction::TogglePowerAware, theme, fonts, dpi);

        // --- Windows Options ---
        y = poll_card.bottom + sc(10, dpi);
        draw_text_line(mem_dc, tr(lang, "windowsOptions"), make_rect(pad, y, w - pad, y + sc(18, dpi)), fonts.ui9_bold, theme.title, false, false);
        y += sc(20, dpi);
        let win_card = make_rect(pad, y, w - pad, y + sc(52, dpi));
        fill_round_rect(mem_dc, &win_card, sc(6, dpi), theme.surface, Some(theme.border));
        paint_checkbox_row(mem_dc, &mut hits, inner_l, inner_r, y + sc(8, dpi), tr(lang, "autoStart"), tr(lang, "autoStartHint"), self.auto_start, HitAction::ToggleAutoStart, theme, fonts, dpi);

        // --- Footer ---
        y = win_card.bottom + sc(14, dpi);
        let fbtn_h = sc(30, dpi);
        let close_w = sc(74, dpi);
        let save_w = sc(106, dpi);
        let close_r = make_rect(w - pad - close_w, y, w - pad, y + fbtn_h);
        let save_r = make_rect(close_r.left - sc(8, dpi) - save_w, y, close_r.left - sc(8, dpi), y + fbtn_h);

        if !self.saved_message.is_empty() {
            draw_text_line(mem_dc, &self.saved_message, make_rect(pad, y, save_r.left - sc(8, dpi), y + fbtn_h), fonts.ui8_bold, theme.status_ok, false, false);
        } else {
            let gh_txt = format!("{} ↗", tr(lang, "openGitHub"));
            let gh_w = measure_text_width(mem_dc, &gh_txt, fonts.ui8) + sc(6, dpi);
            let gh_r = make_rect(pad, y, pad + gh_w, y + fbtn_h);
            hits.push(HitItem { rect: gh_r, action: HitAction::OpenGitHub, enabled: true });
            draw_text_line(mem_dc, &gh_txt, gh_r, fonts.ui8, theme.project, false, false);
        }

        let save_idx = hits.len();
        hits.push(HitItem { rect: save_r, action: HitAction::Save, enabled: true });
        paint_btn(mem_dc, &save_r, tr(lang, "save"), true, true, self.hover_idx == Some(save_idx), theme, fonts.ui8_bold, dpi);

        let close_idx = hits.len();
        hits.push(HitItem { rect: close_r, action: HitAction::Close, enabled: true });
        paint_btn(mem_dc, &close_r, tr(lang, "close"), true, false, self.hover_idx == Some(close_idx), theme, fonts.ui8, dpi);

        self.hits = hits;
        db.present();
        drop(db);
        unsafe { EndPaint(self.hwnd, &raw const ps) };
    }
}

fn apply_settings_relayout(cell: &RefCell<SettingsState>, hwnd: HWND, center: bool) {
    let plan = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        s.plan_relayout()
    };
    unsafe {
        SetWindowTextW(hwnd, to_wide(&plan.title).as_ptr());
        if let Some(font) = plan.new_font {
            for ed in plan.edits {
                SendMessageW(ed, WM_SETFONT, font as usize, 1);
            }
        }
        if center {
            let work = get_work_area();
            let x = work.left + ((work.right - work.left - plan.ww) / 2).max(12);
            let y = work.top + ((work.bottom - work.top - plan.wh) / 2).max(16);
            SetWindowPos(hwnd, null_mut(), x, y, plan.ww, plan.wh, SWP_NOZORDER);
        } else {
            SetWindowPos(hwnd, null_mut(), 0, 0, plan.ww, plan.wh, SWP_NOZORDER | SWP_NOMOVE);
        }
        for (ed, r) in plan.edits.into_iter().zip(plan.edit_rects) {
            MoveWindow(ed, r.left + 4, r.top + 3, (r.right - r.left - 8).max(20), (r.bottom - r.top - 6).max(14), 1);
            InvalidateRect(ed, null(), 1);
        }
        apply_dwm_attributes(hwnd, plan.dark, true);
        InvalidateRect(hwnd, null(), 0);
    }
}

fn open_settings(cell: &RefCell<SettingsState>, hwnd: HWND) {
    let init = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        if s.visible {
            None
        } else {
            let cfg = (s.cb.get_config)().normalized();
            s.servers = cfg.servers.clone();
            s.editing_id = cfg.active_server_id.clone();
            s.ui_language = cfg.ui_language.clone();
            s.appearance = cfg.appearance.clone();
            s.refresh_interval = cfg.refresh_interval;
            s.battery_interval = cfg.battery_interval;
            s.power_aware = cfg.power_aware;
            s.auto_start = cfg.auto_start;
            s.test_gen = s.test_gen.wrapping_add(1);
            s.testing = false;
            s.test_status = None;
            s.saved_message.clear();
            s.visible = true;
            let active = cfg.active_server().clone();
            Some((
                s.edits,
                [
                    active.display_name,
                    active.primary_host,
                    active.fallback_host,
                    cfg.ssh_config_path,
                    cfg.ssh_executable,
                ],
            ))
        }
    };
    if let Some((edits, values)) = init {
        for (ed, val) in edits.into_iter().zip(values) {
            set_edit_text(ed, &val);
        }
        apply_settings_relayout(cell, hwnd, true);
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn hide_settings(cell: &RefCell<SettingsState>, hwnd: HWND) {
    let collector = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        s.test_gen = s.test_gen.wrapping_add(1);
        s.testing = false;
        s.visible = false;
        s.collector.clone()
    };
    collector.cancel();
    unsafe { ShowWindow(hwnd, SW_HIDE) };
}

fn load_server_into_edits(cell: &RefCell<SettingsState>, hwnd: HWND, server_id: &str) {
    let target = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        if let Some(srv) = s.servers.iter().find(|x| x.id == server_id).cloned() {
            s.editing_id = srv.id;
            s.test_gen = s.test_gen.wrapping_add(1);
            s.testing = false;
            s.test_status = None;
            s.saved_message.clear();
            Some((s.edits, srv.display_name, srv.primary_host, srv.fallback_host))
        } else {
            None
        }
    };
    if let Some((edits, name, primary, fallback)) = target {
        set_edit_text(edits[0], &name);
        set_edit_text(edits[1], &primary);
        set_edit_text(edits[2], &fallback);
        apply_settings_relayout(cell, hwnd, false);
    }
}

fn handle_settings_click(cell: &RefCell<SettingsState>, hwnd: HWND, x: i32, y: i32) {
    let hit = {
        let Ok(s) = cell.try_borrow() else { return };
        s.hits.iter().find(|h| pt_in_rect(&h.rect, x, y)).filter(|h| h.enabled).map(|h| h.action.clone())
    };
    let Some(action) = hit else { return };

    match action {
        HitAction::SetLang(l) => {
            let draft_and_cb = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                s.ui_language = l.into();
                let prev = (s.cb.get_config)().active_server_id;
                (s.current_draft(Some(&prev)), s.cb.clone())
            };
            (draft_and_cb.1.on_save)(draft_and_cb.0);
            apply_settings_relayout(cell, hwnd, false);
        }
        HitAction::SetAppearance(a) => {
            let draft_and_cb = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                s.appearance = a.into();
                let prev = (s.cb.get_config)().active_server_id;
                (s.current_draft(Some(&prev)), s.cb.clone())
            };
            (draft_and_cb.1.on_save)(draft_and_cb.0);
            apply_settings_relayout(cell, hwnd, false);
        }
        HitAction::SelectServer(id) => {
            let should_switch = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                if s.editing_id == id {
                    false
                } else {
                    s.sync_editing_server();
                    true
                }
            };
            if should_switch {
                load_server_into_edits(cell, hwnd, &id);
            }
        }
        HitAction::AddServer => {
            let new_id = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                s.sync_editing_server();
                let ids: HashSet<String> = s.servers.iter().map(|x| x.id.clone()).collect();
                let nid = new_server_id(&ids);
                let name = tr_default_server(&s.ui_language, s.servers.len() + 1);
                s.servers.push(ServerConfig {
                    id: nid.clone(),
                    display_name: name,
                    primary_host: String::new(),
                    fallback_host: String::new(),
                });
                nid
            };
            load_server_into_edits(cell, hwnd, &new_id);
        }
        HitAction::RemoveServer => {
            let next_id = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                if s.servers.len() <= 1 {
                    None
                } else {
                    s.sync_editing_server();
                    let idx = s.servers.iter().position(|x| x.id == s.editing_id).unwrap_or(0);
                    s.servers.remove(idx);
                    Some(s.servers[idx.saturating_sub(1)].id.clone())
                }
            };
            if let Some(id) = next_id {
                load_server_into_edits(cell, hwnd, &id);
            }
        }
        HitAction::TestConnection => start_connection_test(cell, hwnd),
        HitAction::BrowseConfig => {
            let (lang, ed) = {
                let Ok(s) = cell.try_borrow() else { return };
                (s.ui_language.clone(), s.edits[3])
            };
            if let Some(p) = browse_file(hwnd, tr(&lang, "selectSshConfig"), &[(tr(&lang, "filterAllFiles"), "*.*")]) {
                set_edit_text(ed, &p);
            }
        }
        HitAction::BrowseExe => {
            let (lang, ed) = {
                let Ok(s) = cell.try_borrow() else { return };
                (s.ui_language.clone(), s.edits[4])
            };
            if let Some(p) = browse_file(
                hwnd,
                tr(&lang, "selectSshExe"),
                &[(tr(&lang, "filterExeFiles"), "*.exe"), (tr(&lang, "filterAllFiles"), "*.*")],
            ) {
                set_edit_text(ed, &p);
            }
        }
        HitAction::SetBaseInterval(sec) => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.refresh_interval = sec;
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitAction::SetBatteryInterval(sec) => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.battery_interval = sec;
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitAction::TogglePowerAware => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.power_aware = !s.power_aware;
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitAction::ToggleAutoStart => {
            if let Ok(mut s) = cell.try_borrow_mut() {
                s.auto_start = !s.auto_start;
            }
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitAction::OpenGitHub => open_url(REPO_URL),
        HitAction::Save => {
            let save_bundle = {
                let Ok(mut s) = cell.try_borrow_mut() else { return };
                let cfg = s.current_draft(None);
                let prev = (s.cb.get_config)();
                let autostart_ok = if cfg.auto_start != prev.auto_start {
                    set_windows_autostart(cfg.auto_start)
                } else {
                    true
                };
                s.servers = cfg.servers.clone();
                let editing = s
                    .servers
                    .iter()
                    .find(|x| x.id == s.editing_id)
                    .cloned()
                    .unwrap_or_else(|| s.servers[0].clone());
                s.editing_id = editing.id.clone();
                s.saved_message = tr(&cfg.ui_language, if autostart_ok { "savedHint" } else { "autoStartError" }).into();
                (s.edits, editing, cfg, s.cb.clone())
            };
            set_edit_text(save_bundle.0[0], &save_bundle.1.display_name);
            set_edit_text(save_bundle.0[1], &save_bundle.1.primary_host);
            set_edit_text(save_bundle.0[2], &save_bundle.1.fallback_host);
            (save_bundle.3.on_save)(save_bundle.2);
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
        HitAction::Close => hide_settings(cell, hwnd),
    }
}

fn start_connection_test(cell: &RefCell<SettingsState>, hwnd: HWND) {
    let launch = {
        let Ok(mut s) = cell.try_borrow_mut() else { return };
        if s.testing {
            return;
        }
        let ed_id = s.editing_id.clone();
        let cfg = s.current_draft(Some(&ed_id));
        let lang = cfg.ui_language.clone();
        if cfg.primary_host().is_empty() {
            s.test_status = Some((false, tr(&lang, "enterHost").into()));
            None
        } else {
            s.test_gen = s.test_gen.wrapping_add(1);
            s.testing = true;
            s.test_status = None;
            Some((cfg, lang, s.test_gen, s.collector.clone(), s.test_result.clone(), s.alive.clone()))
        }
    };
    unsafe { InvalidateRect(hwnd, null(), 0) };
    let Some((cfg, lang, gen_id, collector, slot, alive)) = launch else { return };

    let hwnd_raw = hwnd as usize;
    std::thread::spawn(move || {
        let (ok, msg) = match collect_with_fallback(
            collector.as_ref(),
            &cfg,
            Duration::from_secs(15),
            || alive.load(Ordering::SeqCst),
        ) {
            Ok((route, _host, gpus)) => {
                let route_lbl = tr(&lang, if route == "fallback" { "fallbackRoute" } else { "primaryRoute" });
                let name = gpus.first().map(|g| g.name.as_str()).unwrap_or("GPU");
                (true, tr_test_success(&lang, route_lbl, gpus.len(), name))
            }
            Err(err) => {
                let snippet: String = err.message.chars().take(180).collect();
                (false, format!("{}: {snippet}", err.code))
            }
        };
        if alive.load(Ordering::SeqCst) {
            *lock_or_recover(&slot) = Some((gen_id, ok, msg));
            unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_TEST_DONE, 0, 0) };
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_btn(
    hdc: *mut core::ffi::c_void,
    r: &RECT,
    label: &str,
    enabled: bool,
    primary: bool,
    hovered: bool,
    theme: &Theme,
    font: *mut core::ffi::c_void,
    dpi: i32,
) {
    let (bg, fg) = if primary {
        (if hovered { theme.accent_blue_hover } else { theme.accent_blue }, crate::theme::rgb(255, 255, 255))
    } else if !enabled {
        (theme.btn_bg, theme.muted)
    } else {
        (if hovered { theme.btn_hover } else { theme.btn_bg }, theme.text)
    };
    fill_round_rect(hdc, r, sc(5, dpi), bg, None);
    draw_text_line(hdc, label, *r, font, fg, false, true);
}

#[allow(clippy::too_many_arguments)]
fn paint_option_row(
    hdc: *mut core::ffi::c_void,
    hits: &mut Vec<HitItem>,
    hover_idx: Option<usize>,
    left: i32,
    right: i32,
    y: i32,
    lbl_w: i32,
    label: &str,
    options: &[(&str, bool, HitAction)],
    theme: &Theme,
    fonts: &FontSet,
    dpi: i32,
) {
    let h = sc(24, dpi);
    draw_text_line(hdc, label, make_rect(left, y, left + lbl_w - sc(6, dpi), y + h), fonts.ui8, theme.text, false, false);
    let mut x = left + lbl_w;
    for (text, selected, act) in options {
        let bw = measure_text_width(hdc, text, fonts.ui8_bold) + sc(18, dpi);
        let r = make_rect(x, y, (x + bw).min(right), y + h);
        let idx = hits.len();
        hits.push(HitItem { rect: r, action: act.clone(), enabled: true });
        paint_btn(hdc, &r, text, true, *selected, hover_idx == Some(idx), theme, if *selected { fonts.ui8_bold } else { fonts.ui8 }, dpi);
        x = r.right + sc(6, dpi);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_checkbox_row(
    hdc: *mut core::ffi::c_void,
    hits: &mut Vec<HitItem>,
    left: i32,
    right: i32,
    y: i32,
    label: &str,
    hint: &str,
    checked: bool,
    action: HitAction,
    theme: &Theme,
    fonts: &FontSet,
    dpi: i32,
) {
    let box_sz = sc(15, dpi);
    let box_r = make_rect(left, y + sc(2, dpi), left + box_sz, y + sc(2, dpi) + box_sz);
    hits.push(HitItem { rect: make_rect(left, y, right, y + sc(34, dpi)), action, enabled: true });

    let fill = if checked { theme.accent_blue } else { theme.input_bg };
    let border = if checked { theme.accent_blue } else { theme.border };
    fill_round_rect(hdc, &box_r, sc(3, dpi), fill, Some(border));
    if checked {
        draw_text_line(hdc, "✓", box_r, fonts.ui8_bold, crate::theme::rgb(255, 255, 255), false, true);
    }
    let tx = left + box_sz + sc(8, dpi);
    draw_text_line(hdc, label, make_rect(tx, y, right, y + sc(18, dpi)), fonts.ui9, theme.text, false, false);
    draw_text_line(hdc, hint, make_rect(tx, y + sc(18, dpi), right, y + sc(34, dpi)), fonts.ui8, theme.muted, false, false);
}

unsafe extern "system" fn settings_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<SettingsState>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ptr as *mut RefCell<SettingsState>));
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
        WM_SETTINGS_OPEN => {
            open_settings(cell, hwnd);
            0
        }
        WM_DPICHANGED => {
            apply_settings_relayout(cell, hwnd, false);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as *mut core::ffi::c_void;
            if let Ok(s) = cell.try_borrow() {
                let theme = get_theme(&s.appearance);
                SetTextColor(hdc, theme.input_fg);
                SetBkColor(hdc, theme.input_bg);
                return s.edit_brush as isize;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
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
            handle_settings_click(cell, hwnd, x, y);
            0
        }
        WM_APP_TEST_DONE => {
            let should_repaint = {
                let Ok(mut s) = cell.try_borrow_mut() else { return 0 };
                let taken = lock_or_recover(&s.test_result).take();
                if let Some((gen_id, ok, msg_txt)) = taken {
                    if gen_id == s.test_gen {
                        s.testing = false;
                        s.test_status = Some((ok, msg_txt));
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if should_repaint {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_CLOSE => {
            hide_settings(cell, hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
