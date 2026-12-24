//! Native settings window with dark/light theming, custom sliders, hotkey
//! capture, night mode controls, and behaviour options.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, InvalidateRect, SetBkMode, SetTextColor, DT_LEFT, DT_NOPREFIX,
    DT_TOP, DT_WORDBREAK, HFONT, HDC, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetDlgItem,
    GetParent, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, LoadCursorW, LoadIconW,
    LoadImageW, PostMessageW, RegisterClassExW, SendMessageW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, BS_OWNERDRAW, GWLP_USERDATA, HTCLIENT,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON,
    SM_CXSMICON, SM_CYICON, SM_CYSMICON, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_SHOW, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DPICHANGED,
    WM_DRAWITEM, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETDLGCODE, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_SETFOCUS, WM_SETFONT, WM_SYSCHAR,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::app::{modal_active, with_modal, App};
use crate::config::{autostart, Hotkey, HotkeyAction};
use crate::night_mode::{normalize_saved_kelvin, MAX_WARM_KELVIN, MIN_KELVIN, STEP_KELVIN};
use crate::theme::{
    self, apply_popup_dwm, draw_checkmark, draw_text_center, draw_text_left_vcenter,
    draw_text_right_vcenter, fill_circle, fill_rect, fill_round_rect, rgb, stroke_round_rect,
    SettingsPalette,
};
use crate::win::{
    center_on_work_area, loword, module_instance, outer_size, primary_dpi, rect, rect_contains,
    rect_height, rect_width, scale, wide, work_area, work_area_for_rect,
};

const SETTINGS_CLASS: &str = "TwinkleLite.Settings";
const HOTKEY_CLASS: &str = "TwinkleLite.Hotkey";
const SLIDER_CLASS: &str = "TwinkleLite.Slider";

pub const ID_HOTKEY_BRIGHTEN: usize = 201;
pub const ID_HOTKEY_DIM: usize = 202;
pub const ID_STEP_TRACK: usize = 203;
pub const ID_HOTKEY_MONITORS_OFF: usize = 204;
pub const ID_RESTORE: usize = 205;
pub const ID_OVERLAY: usize = 206;
pub const ID_AUTOSTART: usize = 207;
pub const ID_RESET: usize = 208;
pub const ID_CLOSE: usize = 209;
pub const ID_HOTKEY_WARMER: usize = 210;
pub const ID_HOTKEY_COOLER: usize = 211;
pub const ID_HOTKEY_NIGHT_MODE: usize = 212;
pub const ID_NIGHT_MODE_TOGGLE: usize = 213;
pub const ID_NIGHT_KELVIN_TRACK: usize = 214;

const ALL_CHILD_IDS: [usize; 14] = [
    ID_STEP_TRACK,
    ID_HOTKEY_BRIGHTEN,
    ID_HOTKEY_DIM,
    ID_HOTKEY_MONITORS_OFF,
    ID_NIGHT_MODE_TOGGLE,
    ID_NIGHT_KELVIN_TRACK,
    ID_HOTKEY_WARMER,
    ID_HOTKEY_COOLER,
    ID_HOTKEY_NIGHT_MODE,
    ID_RESTORE,
    ID_OVERLAY,
    ID_AUTOSTART,
    ID_RESET,
    ID_CLOSE,
];

fn action_for_control_id(id: usize) -> Option<HotkeyAction> {
    match id {
        ID_HOTKEY_BRIGHTEN => Some(HotkeyAction::Brighten),
        ID_HOTKEY_DIM => Some(HotkeyAction::Dim),
        ID_HOTKEY_MONITORS_OFF => Some(HotkeyAction::MonitorsOff),
        ID_HOTKEY_WARMER => Some(HotkeyAction::Warmer),
        ID_HOTKEY_COOLER => Some(HotkeyAction::Cooler),
        ID_HOTKEY_NIGHT_MODE => Some(HotkeyAction::NightModeToggle),
        _ => None,
    }
}

fn control_id_for_action(action: HotkeyAction) -> usize {
    match action {
        HotkeyAction::Brighten => ID_HOTKEY_BRIGHTEN,
        HotkeyAction::Dim => ID_HOTKEY_DIM,
        HotkeyAction::MonitorsOff => ID_HOTKEY_MONITORS_OFF,
        HotkeyAction::Warmer => ID_HOTKEY_WARMER,
        HotkeyAction::Cooler => ID_HOTKEY_COOLER,
        HotkeyAction::NightModeToggle => ID_HOTKEY_NIGHT_MODE,
    }
}

const IDCANCEL: usize = 2;
const WM_APP: u32 = 0x8000;
const WM_HOTKEY_BEGIN: u32 = WM_APP + 11;
const DM_GETDEFID: u32 = 0x0400;
const DC_HASDEFID: isize = 0x534B;
const DLGC_WANTARROWS: isize = 0x0001;
const DLGC_WANTMESSAGE: isize = 0x0004;
const KEY_REPEAT_FLAG: isize = 1 << 30;
const WINDOW_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;

// Logical client sizes of the two layouts.
const CARD_WIDTH: i32 = 532;
const CARD_GAP: i32 = 10;
const ONE_COLUMN_SIZE: (i32, i32) = (580, 712);
const TWO_COLUMN_SIZE: (i32, i32) = (580 + CARD_GAP + CARD_WIDTH, 494);
const DLGC_WANT_ALL: isize = 0x87; // WANTARROWS | WANTTAB | WANTALLKEYS | WANTCHARS

struct SettingsFonts {
    title: HFONT,
    heading: HFONT,
    body: HFONT,
    semibold: HFONT,
    small: HFONT,
    hotkey: HFONT,
}

impl SettingsFonts {
    fn new(dpi: f32) -> Self {
        let s = dpi / 96.0;
        Self {
            title: theme::font_title(s),
            heading: theme::font_heading(s),
            body: theme::font_body(s),
            semibold: theme::font_body_semibold(s),
            small: theme::font_small(s),
            hotkey: theme::create_font("Segoe UI", (12.5 * s).round() as i32, 600),
        }
    }

    fn delete(&self) {
        for font in [
            self.title,
            self.heading,
            self.body,
            self.semibold,
            self.small,
            self.hotkey,
        ] {
            theme::delete_object(font as _);
        }
    }
}

/// How the window content is arranged and scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SettingsFit {
    two_columns: bool,
    /// Content DPI; below the monitor DPI only when nothing else fits.
    dpi: f32,
}

impl SettingsFit {
    /// Prefer one column, then two, then the larger of the two shrunk to fit.
    fn choose(available_w: i32, available_h: i32, dpi: f32) -> Self {
        let largest = |(w, h): (i32, i32)| {
            let limit = (available_w as f32 / w as f32).min(available_h as f32 / h as f32) * 96.0;
            limit.floor().clamp(48.0, dpi.max(48.0))
        };
        let one = largest(ONE_COLUMN_SIZE);
        let two = largest(TWO_COLUMN_SIZE);
        let two_columns = one < dpi && two > one;
        Self {
            two_columns,
            dpi: if two_columns { two } else { one },
        }
    }

    fn for_work_area(work: &RECT, dpi: f32) -> Self {
        let (frame_w, frame_h) = outer_size(WINDOW_STYLE, 0, 0, dpi);
        Self::choose(
            rect_width(work) - frame_w,
            rect_height(work) - frame_h,
            dpi,
        )
    }

    fn client_size(&self) -> (i32, i32) {
        let (w, h) = if self.two_columns {
            TWO_COLUMN_SIZE
        } else {
            ONE_COLUMN_SIZE
        };
        (scale(w, self.dpi), scale(h, self.dpi))
    }
}

pub struct SettingsState {
    pub hwnd: HWND,
    pub capturing_id: Option<usize>,
    pub status_override: Option<String>,
    pub autostart_enabled: bool,
    fonts: SettingsFonts,
    fit: SettingsFit,
    /// DPI of the monitor the window is on.
    monitor_dpi: f32,
    moving: bool,
    refit_after_move: bool,
}

struct SettingsLayout {
    margin: i32,
    card1: RECT,
    card2: RECT,
    card3: RECT,
    padding: i32,
    track: RECT,
    value: RECT,
    bright_ctl: RECT,
    dim_ctl: RECT,
    off_ctl: RECT,
    night_status: RECT,
    night_toggle_btn: RECT,
    night_track: RECT,
    night_value: RECT,
    warmer_ctl: RECT,
    cooler_ctl: RECT,
    night_toggle_ctl: RECT,
    restore_cb: RECT,
    overlay_cb: RECT,
    autostart_cb: RECT,
    reset_btn: RECT,
    close_btn: RECT,
    status_top: i32,
    buttons_top: i32,
}

fn compute_layout(w: i32, h: i32, fit: SettingsFit) -> SettingsLayout {
    let dpi = fit.dpi;
    let margin = scale(24, dpi);
    let padding = scale(18, dpi);
    let card1 = RECT {
        left: margin,
        top: scale(62, dpi),
        right: if fit.two_columns {
            margin + scale(CARD_WIDTH, dpi)
        } else {
            w - margin
        },
        bottom: scale(62, dpi) + scale(200, dpi),
    };
    let gap = scale(CARD_GAP, dpi);
    let (card2_left, card2_top) = if fit.two_columns {
        (card1.right + gap, card1.top)
    } else {
        (margin, card1.bottom + gap)
    };
    let card2 = RECT {
        left: card2_left,
        top: card2_top,
        right: w - margin,
        bottom: card2_top + scale(208, dpi),
    };
    let card3_top = if fit.two_columns {
        card1.bottom + gap
    } else {
        card2.bottom + gap
    };
    let card3 = RECT {
        left: margin,
        top: card3_top,
        right: card1.right,
        bottom: card3_top + scale(116, dpi),
    };
    let control_x = card1.left + scale(178, dpi);
    let night_x = card2.left + scale(178, dpi);
    let control_w = scale(218, dpi);
    let slider_w = scale(234, dpi);
    let row_h = scale(28, dpi);

    let track = RECT {
        left: control_x,
        top: card1.top + scale(34, dpi),
        right: control_x + slider_w,
        bottom: card1.top + scale(34, dpi) + row_h,
    };
    let value = RECT {
        left: track.right + scale(10, dpi),
        top: track.top,
        right: card1.right - padding,
        bottom: track.bottom,
    };
    let bright_ctl = RECT {
        left: control_x,
        top: card1.top + scale(68, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(68, dpi) + row_h,
    };
    let dim_ctl = RECT {
        left: control_x,
        top: card1.top + scale(102, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(102, dpi) + row_h,
    };
    let off_ctl = RECT {
        left: control_x,
        top: card1.top + scale(136, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(136, dpi) + row_h,
    };

    let night_btn_w = scale(160, dpi);
    let night_toggle_btn = RECT {
        left: card2.right - padding - night_btn_w,
        top: card2.top + scale(34, dpi),
        right: card2.right - padding,
        bottom: card2.top + scale(34, dpi) + row_h,
    };
    let night_status = RECT {
        left: card2.left + padding,
        top: night_toggle_btn.top,
        right: night_toggle_btn.left - scale(12, dpi),
        bottom: night_toggle_btn.bottom,
    };
    let night_track = RECT {
        left: night_x,
        top: card2.top + scale(68, dpi),
        right: night_x + slider_w,
        bottom: card2.top + scale(68, dpi) + row_h,
    };
    let night_value = RECT {
        left: night_track.right + scale(10, dpi),
        top: night_track.top,
        right: card2.right - padding,
        bottom: night_track.bottom,
    };
    let warmer_ctl = RECT {
        left: night_x,
        top: card2.top + scale(102, dpi),
        right: night_x + control_w,
        bottom: card2.top + scale(102, dpi) + row_h,
    };
    let cooler_ctl = RECT {
        left: night_x,
        top: card2.top + scale(136, dpi),
        right: night_x + control_w,
        bottom: card2.top + scale(136, dpi) + row_h,
    };
    let night_toggle_ctl = RECT {
        left: night_x,
        top: card2.top + scale(170, dpi),
        right: night_x + control_w,
        bottom: card2.top + scale(170, dpi) + row_h,
    };

    let cb_left = card3.left + padding;
    let cb_right = card3.right - padding;
    let cb_row = |row: i32| -> RECT {
        RECT {
            left: cb_left,
            top: card3.top + scale(row, dpi),
            right: cb_right,
            bottom: card3.top + scale(row, dpi) + scale(24, dpi),
        }
    };
    let buttons_top = h - scale(46, dpi);
    let close_btn = RECT {
        left: w - margin - scale(92, dpi),
        top: buttons_top,
        right: w - margin,
        bottom: buttons_top + scale(32, dpi),
    };
    let reset_btn = RECT {
        left: close_btn.left - scale(10, dpi) - scale(104, dpi),
        top: buttons_top,
        right: close_btn.left - scale(10, dpi),
        bottom: buttons_top + scale(32, dpi),
    };
    let status_top = card3.bottom + scale(8, dpi);
    SettingsLayout {
        margin,
        card1,
        card2,
        card3,
        padding,
        track,
        value,
        bright_ctl,
        dim_ctl,
        off_ctl,
        night_status,
        night_toggle_btn,
        night_track,
        night_value,
        warmer_ctl,
        cooler_ctl,
        night_toggle_ctl,
        restore_cb: cb_row(34),
        overlay_cb: cb_row(60),
        autostart_cb: cb_row(86),
        reset_btn,
        close_btn,
        status_top,
        buttons_top,
    }
}

impl SettingsLayout {
    fn control_rects(&self) -> [(usize, RECT); ALL_CHILD_IDS.len()] {
        [
            (ID_STEP_TRACK, self.track),
            (ID_HOTKEY_BRIGHTEN, self.bright_ctl),
            (ID_HOTKEY_DIM, self.dim_ctl),
            (ID_HOTKEY_MONITORS_OFF, self.off_ctl),
            (ID_NIGHT_MODE_TOGGLE, self.night_toggle_btn),
            (ID_NIGHT_KELVIN_TRACK, self.night_track),
            (ID_HOTKEY_WARMER, self.warmer_ctl),
            (ID_HOTKEY_COOLER, self.cooler_ctl),
            (ID_HOTKEY_NIGHT_MODE, self.night_toggle_ctl),
            (ID_RESTORE, self.restore_cb),
            (ID_OVERLAY, self.overlay_cb),
            (ID_AUTOSTART, self.autostart_cb),
            (ID_RESET, self.reset_btn),
            (ID_CLOSE, self.close_btn),
        ]
    }
}

impl SettingsState {
    fn new(hwnd: HWND, fit: SettingsFit, monitor_dpi: f32) -> Self {
        Self {
            hwnd,
            capturing_id: None,
            status_override: None,
            autostart_enabled: autostart::is_enabled(),
            fonts: SettingsFonts::new(fit.dpi),
            fit,
            monitor_dpi,
            moving: false,
            refit_after_move: false,
        }
    }

    fn cleanup(&mut self) {
        self.fonts.delete();
    }
}

fn child_rect(r: RECT) -> (i32, i32, i32, i32) {
    (
        r.left,
        r.top,
        (r.right - r.left).max(1),
        (r.bottom - r.top).max(1),
    )
}

unsafe fn create_child(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    id: usize,
    rect: RECT,
    font: HFONT,
) -> HWND {
    let class_w = wide(class);
    let text_w = wide(text);
    let (x, y, w, h) = child_rect(rect);
    let hwnd = CreateWindowExW(
        0,
        class_w.as_ptr(),
        text_w.as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        id as *mut c_void,
        module_instance(),
        std::ptr::null(),
    );
    if !hwnd.is_null() && !font.is_null() {
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }
    hwnd
}

unsafe fn create_hotkey_control(parent: HWND, id: usize, rect: RECT) -> HWND {
    let class_w = wide(HOTKEY_CLASS);
    let text_w = wide("");
    let (x, y, w, h) = child_rect(rect);
    CreateWindowExW(
        0,
        class_w.as_ptr(),
        text_w.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        x,
        y,
        w,
        h,
        parent,
        id as *mut c_void,
        module_instance(),
        id as *const c_void,
    )
}

unsafe fn create_slider_control(parent: HWND, id: usize, rect: RECT) -> HWND {
    let class_w = wide(SLIDER_CLASS);
    let text_w = wide("");
    let (x, y, w, h) = child_rect(rect);
    CreateWindowExW(
        0,
        class_w.as_ptr(),
        text_w.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        x,
        y,
        w,
        h,
        parent,
        id as *mut c_void,
        module_instance(),
        id as *const c_void,
    )
}

fn load_app_icon(cx: i32, cy: i32) -> *mut c_void {
    unsafe {
        let handle = LoadImageW(
            module_instance(),
            1 as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        );
        if !handle.is_null() {
            return handle;
        }
        LoadIconW(module_instance(), 1 as *const u16)
    }
}

fn invalidate_all_controls(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
        for id in ALL_CHILD_IDS {
            let ctl = GetDlgItem(hwnd, id as i32);
            if !ctl.is_null() {
                InvalidateRect(ctl, std::ptr::null(), 0);
            }
        }
    }
}

pub fn sync_controls(app: &mut App) {
    let auto = autostart::is_enabled();
    let Some(state) = app.settings.as_mut() else {
        return;
    };
    state.autostart_enabled = auto;
    let hwnd = state.hwnd;
    invalidate_all_controls(hwnd);
}

pub fn on_theme_changed(app: &mut App) {
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    let palette = SettingsPalette::for_mode(app.dark);
    apply_popup_dwm(hwnd, app.dark, palette.border);
    invalidate_all_controls(hwnd);
}

pub fn register_classes() {
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
    let icon_big = load_app_icon(
        unsafe { GetSystemMetrics(SM_CXICON) },
        unsafe { GetSystemMetrics(SM_CYICON) },
    );
    let icon_sm = load_app_icon(
        unsafe { GetSystemMetrics(SM_CXSMICON) },
        unsafe { GetSystemMetrics(SM_CYSMICON) },
    );

    let settings_class = wide(SETTINGS_CLASS);
    let wc_settings = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0002 | 0x0001,
        lpfnWndProc: Some(settings_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: icon_big,
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: settings_class.as_ptr(),
        hIconSm: icon_sm,
    };
    unsafe {
        RegisterClassExW(&wc_settings);
    }

    let hotkey_class = wide(HOTKEY_CLASS);
    let wc_hotkey = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0002 | 0x0001,
        lpfnWndProc: Some(hotkey_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: std::ptr::null_mut(),
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: hotkey_class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc_hotkey);
    }

    let slider_class = wide(SLIDER_CLASS);
    let wc_slider = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0002 | 0x0001,
        lpfnWndProc: Some(slider_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: std::ptr::null_mut(),
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: slider_class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc_slider);
    }
}

pub fn open_settings(app: &mut App) {
    if app.settings.is_some() {
        return;
    }
    let dpi = primary_dpi();
    let palette = SettingsPalette::for_mode(app.dark);
    let work = work_area();
    let fit = SettingsFit::for_work_area(&work, dpi);
    let (cw, ch) = fit.client_size();
    let (outer_w, outer_h) = outer_size(WINDOW_STYLE, cw, ch, dpi);
    let (x, y) = center_on_work_area(&work, outer_w, outer_h);
    let class_w = wide(SETTINGS_CLASS);
    let title_w = wide("Twinkle Lite Settings");
    let app_ptr = app as *mut App as *const c_void;
    let hwnd = with_modal(|| unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            WINDOW_STYLE,
            x,
            y,
            outer_w,
            outer_h,
            app.hwnd,
            std::ptr::null_mut(),
            module_instance(),
            app_ptr,
        )
    });
    if hwnd.is_null() {
        return;
    }
    apply_popup_dwm(hwnd, app.dark, palette.border);
    let state = SettingsState::new(hwnd, fit, dpi);
    let layout = compute_layout(cw, ch, fit);
    with_modal(|| unsafe {
        create_slider_control(hwnd, ID_STEP_TRACK, layout.track);
        create_hotkey_control(hwnd, ID_HOTKEY_BRIGHTEN, layout.bright_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_DIM, layout.dim_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_MONITORS_OFF, layout.off_ctl);

        create_child(
            hwnd,
            "BUTTON",
            "Night mode",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_NIGHT_MODE_TOGGLE,
            layout.night_toggle_btn,
            state.fonts.body,
        );
        create_slider_control(hwnd, ID_NIGHT_KELVIN_TRACK, layout.night_track);
        create_hotkey_control(hwnd, ID_HOTKEY_WARMER, layout.warmer_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_COOLER, layout.cooler_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_NIGHT_MODE, layout.night_toggle_ctl);

        create_child(
            hwnd,
            "BUTTON",
            "Restore saved brightness when displays reconnect",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_RESTORE,
            layout.restore_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Show on-screen overlay for hotkeys and CLI changes",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_OVERLAY,
            layout.overlay_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Start with Windows for this account",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_AUTOSTART,
            layout.autostart_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Reset defaults",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_RESET,
            layout.reset_btn,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Close",
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            ID_CLOSE,
            layout.close_btn,
            state.fonts.semibold,
        );
    });
    app.settings = Some(state);
    present_settings(hwnd);
    invalidate_all_controls(hwnd);
}

/// Resize the window and rebuild fonts and child positions for a new fit.
fn apply_fit(app: &mut App, fit: SettingsFit, x: i32, y: i32, size: (i32, i32)) {
    let Some(state) = app.settings.as_mut() else {
        return;
    };
    let hwnd = state.hwnd;
    state.fit = fit;
    let old_fonts = std::mem::replace(&mut state.fonts, SettingsFonts::new(fit.dpi));
    let body = state.fonts.body;
    let semibold = state.fonts.semibold;
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    with_modal(|| unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, size.0, size.1, flags);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let layout = compute_layout(client.right, client.bottom, fit);
        for (id, r) in layout.control_rects() {
            let control = GetDlgItem(hwnd, id as i32);
            if control.is_null() {
                continue;
            }
            let (x, y, w, h) = child_rect(r);
            SetWindowPos(control, std::ptr::null_mut(), x, y, w, h, flags);
            let font = if id == ID_CLOSE { semibold } else { body };
            SendMessageW(control, WM_SETFONT, font as usize, 0);
        }
    });
    old_fonts.delete();
    invalidate_all_controls(hwnd);
}

/// Choose the best fit for the monitor under `r` and keep the window on it.
fn refit_window(app: &mut App, r: RECT) {
    let Some(dpi) = app.settings.as_ref().map(|state| state.monitor_dpi) else {
        return;
    };
    let work = work_area_for_rect(&r);
    let fit = SettingsFit::for_work_area(&work, dpi);
    let (cw, ch) = fit.client_size();
    let (w, h) = outer_size(WINDOW_STYLE, cw, ch, dpi);
    let x = r.left.min(work.right - w).max(work.left);
    let y = r.top.min(work.bottom - h).max(work.top);
    apply_fit(app, fit, x, y, (w, h));
}

fn on_dpi_changed(app: &mut App, dpi: f32, suggested: RECT) {
    let Some(state) = app.settings.as_mut() else {
        return;
    };
    let ratio = dpi / state.monitor_dpi;
    state.monitor_dpi = dpi;
    if state.moving {
        // While dragging, keep the suggested size: another size could move the
        // window back to the previous monitor. Choose the best fit on release.
        state.refit_after_move = true;
        let fit = SettingsFit {
            dpi: state.fit.dpi * ratio,
            ..state.fit
        };
        let size = (rect_width(&suggested), rect_height(&suggested));
        apply_fit(app, fit, suggested.left, suggested.top, size);
    } else {
        refit_window(app, suggested);
    }
}

/// Bring the settings window to the front reliably, even when Twinkle Lite is not
/// the foreground process (for example when started from the tray or via --Settings).
pub fn present_settings(hwnd: HWND) {
    with_modal(|| unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
    });
}

pub fn close_settings(app: &mut App) {
    let capturing = app
        .settings
        .as_ref()
        .and_then(|state| state.capturing_id);
    if capturing.is_some() {
        app.end_hotkey_capture(false);
    }
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    if let Some(state) = app.settings.take() {
        destroy_state(state);
    }
}

pub fn destroy_state(mut state: SettingsState) {
    let hwnd = state.hwnd;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    with_modal(|| unsafe {
        DestroyWindow(hwnd);
    });
    state.cleanup();
}

pub fn refresh_status(app: &mut App) {
    if let Some(state) = app.settings.as_ref() {
        unsafe {
            InvalidateRect(state.hwnd, std::ptr::null(), 0);
        }
    }
}

pub fn invalidate_hotkey_controls(app: &mut App) {
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    unsafe {
        for action in HotkeyAction::ALL {
            let id = control_id_for_action(action);
            let control = GetDlgItem(hwnd, id as i32);
            if !control.is_null() {
                InvalidateRect(control, std::ptr::null(), 0);
            }
        }
    }
}

pub fn focus_hotkey_control(app: &mut App, control_id: usize) {
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    unsafe {
        let control = GetDlgItem(hwnd, control_id as i32);
        if !control.is_null() {
            with_modal(|| {
                SetFocus(control);
            });
        }
    }
    invalidate_hotkey_controls(app);
}

fn draw_wrapped(
    hdc: HDC,
    text: &str,
    mut r: RECT,
    color: windows_sys::Win32::Foundation::COLORREF,
    font: HFONT,
) {
    let w = wide(text);
    unsafe {
        let old = windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, font as _);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            w.as_ptr(),
            -1,
            &mut r,
            DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX,
        );
        windows_sys::Win32::Graphics::Gdi::SelectObject(hdc, old);
    }
}

fn draw_settings(app: &App, state: &SettingsState, hdc: HDC, w: i32, h: i32) {
    let dpi = state.fit.dpi;
    let layout = compute_layout(w, h, state.fit);
    let palette = SettingsPalette::for_mode(app.dark);

    fill_rect(
        hdc,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        palette.bg,
    );

    // Title and subtitle.
    let title_rect = RECT {
        left: layout.margin,
        top: scale(10, dpi),
        right: w - layout.margin,
        bottom: scale(36, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Twinkle Lite Settings",
        title_rect,
        palette.text,
        state.fonts.title,
        false,
    );
    let subtitle = if app.scanning && !app.scan_finished_once {
        "Scanning displays...".to_string()
    } else {
        let n = app.displays.len();
        format!(
            "{} DDC/CI display{} detected · Settings save automatically",
            n,
            if n == 1 { "" } else { "s" }
        )
    };
    let sub_rect = RECT {
        left: layout.margin,
        top: scale(36, dpi),
        right: w - layout.margin,
        bottom: scale(55, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        &subtitle,
        sub_rect,
        palette.muted,
        state.fonts.small,
        true,
    );

    // Cards.
    for rect in [layout.card1, layout.card2, layout.card3] {
        fill_round_rect(hdc, rect, scale(10, dpi), palette.card);
        stroke_round_rect(hdc, rect, scale(10, dpi), palette.border, 1);
    }

    // Card 1: Display controls.
    let heading1 = RECT {
        left: layout.card1.left + layout.padding,
        top: layout.card1.top + scale(8, dpi),
        right: layout.card1.right - layout.padding,
        bottom: layout.card1.top + scale(30, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Display controls",
        heading1,
        palette.text,
        state.fonts.heading,
        false,
    );

    let label_x = layout.card1.left + layout.padding;
    let step_label = RECT {
        left: label_x,
        top: layout.track.top,
        right: layout.track.left - scale(8, dpi),
        bottom: layout.track.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Brightness step",
        step_label,
        palette.text,
        state.fonts.body,
        false,
    );
    draw_text_right_vcenter(
        hdc,
        &format!("{}%", app.config.step),
        layout.value,
        palette.text,
        state.fonts.semibold,
    );
    let bright_label = RECT {
        left: label_x,
        top: layout.bright_ctl.top,
        right: layout.bright_ctl.left - scale(8, dpi),
        bottom: layout.bright_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Brighten shortcut",
        bright_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let dim_label = RECT {
        left: label_x,
        top: layout.dim_ctl.top,
        right: layout.dim_ctl.left - scale(8, dpi),
        bottom: layout.dim_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Dim shortcut",
        dim_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let off_label = RECT {
        left: label_x,
        top: layout.off_ctl.top,
        right: layout.off_ctl.left - scale(8, dpi),
        bottom: layout.off_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Turn off shortcut",
        off_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let hint_rect = RECT {
        left: layout.card1.left + layout.padding,
        top: layout.card1.top + scale(168, dpi),
        right: layout.card1.right - layout.padding,
        bottom: layout.card1.top + scale(194, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Click a shortcut box, then press the new keys. Esc cancels · Delete clears.",
        hint_rect,
        palette.muted,
        state.fonts.small,
        true,
    );

    // Card 2: Night mode.
    let heading2 = RECT {
        left: layout.card2.left + layout.padding,
        top: layout.card2.top + scale(8, dpi),
        right: layout.card2.right - layout.padding,
        bottom: layout.card2.top + scale(30, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Night mode",
        heading2,
        palette.text,
        state.fonts.heading,
        false,
    );

    let night_summary = app.night_mode.status_summary(app.config.night_mode_kelvin);
    let night_color = if app.night_mode.has_restore_error() {
        palette.danger
    } else if app.night_mode.is_active() {
        palette.accent
    } else {
        palette.muted
    };
    draw_text_left_vcenter(
        hdc,
        &night_summary,
        layout.night_status,
        night_color,
        if app.night_mode.is_active() || app.night_mode.has_restore_error() {
            state.fonts.semibold
        } else {
            state.fonts.body
        },
        true,
    );

    let night_label_x = layout.card2.left + layout.padding;
    let night_kelvin_label = RECT {
        left: night_label_x,
        top: layout.night_track.top,
        right: layout.night_track.left - scale(8, dpi),
        bottom: layout.night_track.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Color temperature",
        night_kelvin_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let display_kelvin = app
        .night_mode
        .active_kelvin()
        .unwrap_or_else(|| normalize_saved_kelvin(app.config.night_mode_kelvin));
    draw_text_right_vcenter(
        hdc,
        &format!("{display_kelvin} K"),
        layout.night_value,
        if app.night_mode.is_active() {
            palette.accent
        } else {
            palette.text
        },
        state.fonts.semibold,
    );

    let warmer_label = RECT {
        left: night_label_x,
        top: layout.warmer_ctl.top,
        right: layout.warmer_ctl.left - scale(8, dpi),
        bottom: layout.warmer_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Warmer shortcut",
        warmer_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let cooler_label = RECT {
        left: night_label_x,
        top: layout.cooler_ctl.top,
        right: layout.cooler_ctl.left - scale(8, dpi),
        bottom: layout.cooler_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Cooler shortcut",
        cooler_label,
        palette.text,
        state.fonts.body,
        false,
    );
    let night_toggle_label = RECT {
        left: night_label_x,
        top: layout.night_toggle_ctl.top,
        right: layout.night_toggle_ctl.left - scale(8, dpi),
        bottom: layout.night_toggle_ctl.bottom,
    };
    draw_text_left_vcenter(
        hdc,
        "Toggle night mode",
        night_toggle_label,
        palette.text,
        state.fonts.body,
        false,
    );

    // Card 3: Behavior.
    let heading3 = RECT {
        left: layout.card3.left + layout.padding,
        top: layout.card3.top + scale(8, dpi),
        right: layout.card3.right - layout.padding,
        bottom: layout.card3.top + scale(30, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Behavior",
        heading3,
        palette.text,
        state.fonts.heading,
        false,
    );

    // Status line (capture errors, night mode errors, and hotkey status).
    let (status_text, danger) = if let Some(override_text) = &state.status_override {
        (override_text.clone(), true)
    } else if let Some(save_error) = &app.save_error {
        (format!("Settings are not saved. {save_error}"), true)
    } else if let Some(nm_err) = app.night_mode.settings_error() {
        if app.hotkey_has_failure() {
            (format!("{nm_err}  ·  {}", app.hotkey_status_text()), true)
        } else {
            (nm_err.to_string(), true)
        }
    } else {
        (app.hotkey_status_text(), app.hotkey_has_failure())
    };
    let status_rect = RECT {
        left: layout.margin,
        top: layout.status_top,
        right: w - layout.margin,
        bottom: layout.buttons_top - scale(4, dpi),
    };
    draw_wrapped(
        hdc,
        &status_text,
        status_rect,
        if danger { palette.danger } else { palette.muted },
        state.fonts.small,
    );
}

fn is_cursor_over(hwnd: HWND) -> bool {
    let mut pt = POINT { x: 0, y: 0 };
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
    }
    rect_contains(&r, pt.x, pt.y)
}

fn draw_owner_item(app: &App, state: &SettingsState, dis: &DRAWITEMSTRUCT) {
    let id = dis.CtlID as usize;
    let r = dis.rcItem;
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    let dpi = state.fit.dpi;
    let palette = SettingsPalette::for_mode(app.dark);
    let pressed = (dis.itemState & ODS_SELECTED) != 0;
    let focused = (dis.itemState & ODS_FOCUS) != 0;
    let disabled = (dis.itemState & ODS_DISABLED) != 0;
    let hovered = !disabled && is_cursor_over(dis.hwndItem);

    let paint = |hdc: HDC| {
        let local = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        match id {
            ID_RESTORE | ID_OVERLAY | ID_AUTOSTART => {
                let (checked, label) = match id {
                    ID_RESTORE => (
                        app.config.restore_brightness,
                        "Restore saved brightness when displays reconnect",
                    ),
                    ID_OVERLAY => (
                        app.config.show_overlay,
                        "Show on-screen overlay for hotkeys and CLI changes",
                    ),
                    _ => (state.autostart_enabled, "Start with Windows for this account"),
                };
                fill_rect(hdc, local, palette.card);
                let box_size = scale(17, dpi);
                let box_top = (h - box_size) / 2;
                let box_rect = RECT {
                    left: scale(1, dpi),
                    top: box_top,
                    right: scale(1, dpi) + box_size,
                    bottom: box_top + box_size,
                };
                let radius = scale(4, dpi);
                if checked {
                    let fill = if hovered && !pressed {
                        palette.accent_hover
                    } else {
                        palette.accent
                    };
                    fill_round_rect(hdc, box_rect, radius, fill);
                    draw_checkmark(
                        hdc,
                        box_rect,
                        palette.accent_text,
                        scale(2, dpi).max(2),
                    );
                } else {
                    let fill = if pressed {
                        palette.control_pressed
                    } else if hovered {
                        palette.control_hover
                    } else {
                        palette.control_bg
                    };
                    fill_round_rect(hdc, box_rect, radius, fill);
                    let border = if hovered || focused {
                        palette.accent
                    } else {
                        palette.border
                    };
                    stroke_round_rect(hdc, box_rect, radius, border, 1);
                }
                let text_rect = RECT {
                    left: box_rect.right + scale(10, dpi),
                    top: 0,
                    right: w - scale(2, dpi),
                    bottom: h,
                };
                draw_text_left_vcenter(
                    hdc,
                    label,
                    text_rect,
                    palette.text,
                    state.fonts.body,
                    true,
                );
                if focused {
                    stroke_round_rect(
                        hdc,
                        RECT {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        },
                        scale(4, dpi),
                        palette.border,
                        1,
                    );
                }
            }
            ID_NIGHT_MODE_TOGGLE | ID_RESET | ID_CLOSE => {
                let outer_bg = if id == ID_NIGHT_MODE_TOGGLE {
                    palette.card
                } else {
                    palette.bg
                };
                fill_rect(hdc, local, outer_bg);

                let (label, is_primary, is_danger, is_active_accent) = match id {
                    ID_NIGHT_MODE_TOGGLE => {
                        if app.night_mode.has_restore_error() {
                            ("Turn off night mode", false, true, false)
                        } else if app.night_mode.is_active() {
                            ("Turn off night mode", false, false, true)
                        } else {
                            ("Turn on night mode", true, false, false)
                        }
                    }
                    ID_RESET => ("Reset defaults", false, false, false),
                    _ => ("Close", true, false, false),
                };

                let radius = scale(6, dpi);
                let btn_rect = RECT {
                    left: 1,
                    top: 1,
                    right: w - 1,
                    bottom: h - 1,
                };

                let (fill, border, border_w, text_color, font) = if is_primary {
                    let bg = if pressed {
                        palette.accent
                    } else if hovered {
                        palette.accent_hover
                    } else {
                        palette.accent
                    };
                    let bdr = if focused { palette.text } else { bg };
                    (
                        bg,
                        bdr,
                        if focused { 2 } else { 1 },
                        palette.accent_text,
                        state.fonts.semibold,
                    )
                } else if is_danger {
                    let bg = if pressed {
                        palette.control_pressed
                    } else if hovered {
                        palette.control_hover
                    } else {
                        palette.control_bg
                    };
                    (bg, palette.danger, 2, palette.danger, state.fonts.semibold)
                } else if is_active_accent {
                    let bg = if pressed {
                        palette.control_pressed
                    } else if hovered {
                        palette.control_hover
                    } else {
                        palette.control_bg
                    };
                    (
                        bg,
                        palette.accent,
                        if focused { 2 } else { 1 },
                        palette.text,
                        state.fonts.semibold,
                    )
                } else {
                    let bg = if pressed {
                        palette.control_pressed
                    } else if hovered {
                        palette.control_hover
                    } else {
                        palette.control_bg
                    };
                    let bdr = if focused || hovered {
                        palette.accent
                    } else {
                        palette.border
                    };
                    (
                        bg,
                        bdr,
                        if focused { 2 } else { 1 },
                        if disabled {
                            palette.muted
                        } else {
                            palette.text
                        },
                        state.fonts.body,
                    )
                };

                fill_round_rect(hdc, btn_rect, radius, fill);
                stroke_round_rect(hdc, btn_rect, radius, border, border_w);
                draw_text_center(hdc, label, btn_rect, text_color, font);
            }
            _ => {}
        }
    };

    if let Some((back_dc, bitmap, old)) = theme::begin_buffered_paint(dis.hDC, w, h) {
        paint(back_dc);
        theme::end_buffered_paint(dis.hDC, back_dc, bitmap, old, w, h);
    } else {
        paint(dis.hDC);
    }
}

fn draw_hotkey_control(app: &App, ctl: &HotkeyCtl, hwnd: HWND, hdc: HDC, w: i32, h: i32) {
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let dpi = state.fit.dpi;
    let font = state.fonts.hotkey;
    let capturing = state.capturing_id == Some(ctl.id);
    let focused = unsafe { GetFocus() == hwnd };
    let palette = SettingsPalette::for_mode(app.dark);
    fill_rect(
        hdc,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        palette.card,
    );
    let rect = RECT {
        left: 1,
        top: 1,
        right: w - 1,
        bottom: h - 1,
    };
    fill_round_rect(hdc, rect, scale(6, dpi), palette.control_bg);
    let line = if capturing || focused {
        palette.accent
    } else {
        palette.border
    };
    let thickness = if capturing || focused { 2 } else { 1 };
    stroke_round_rect(hdc, rect, scale(6, dpi), line, thickness);

    let (text, muted) = if capturing {
        ("Press keys...".to_string(), true)
    } else {
        let hotkey = action_for_control_id(ctl.id).and_then(|action| app.config.hotkey(action));
        match hotkey {
            Some(hotkey) => (hotkey.display(), false),
            None => ("Not set".to_string(), true),
        }
    };
    let text_rect = RECT {
        left: scale(11, dpi),
        top: 0,
        right: w - scale(8, dpi),
        bottom: h,
    };
    draw_text_left_vcenter(
        hdc,
        &text,
        text_rect,
        if muted { palette.muted } else { palette.text },
        font,
        true,
    );
}

struct HotkeyCtl {
    id: usize,
}

fn hotkey_ctl_from_hwnd(hwnd: HWND) -> Option<&'static HotkeyCtl> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const HotkeyCtl;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &*ptr })
    }
}

fn content_dpi(app: &App) -> f32 {
    app.settings.as_ref().map_or(96.0, |state| state.fit.dpi)
}

struct SliderCtl {
    id: usize,
    min: i32,
    max: i32,
    step: i32,
    page: i32,
    dragging: bool,
    hovered: bool,
    tracking_leave: bool,
}

impl SliderCtl {
    fn for_id(id: usize) -> Self {
        match id {
            ID_NIGHT_KELVIN_TRACK => Self {
                id,
                min: MIN_KELVIN as i32,
                max: MAX_WARM_KELVIN as i32,
                step: STEP_KELVIN as i32,
                page: (STEP_KELVIN * 2) as i32,
                dragging: false,
                hovered: false,
                tracking_leave: false,
            },
            _ => Self {
                id,
                min: 1,
                max: 25,
                step: 1,
                page: 5,
                dragging: false,
                hovered: false,
                tracking_leave: false,
            },
        }
    }

    fn current_value(&self, app: &App) -> i32 {
        match self.id {
            ID_NIGHT_KELVIN_TRACK => app
                .night_mode
                .active_kelvin()
                .unwrap_or_else(|| normalize_saved_kelvin(app.config.night_mode_kelvin))
                as i32,
            _ => app.config.step.clamp(1, 25) as i32,
        }
    }

    fn snap(&self, raw: i32) -> i32 {
        let clamped = raw.clamp(self.min, self.max);
        let offset = clamped - self.min;
        let steps = (offset + self.step / 2) / self.step;
        (self.min + steps * self.step).min(self.max)
    }

    fn value_from_x(&self, x: i32, w: i32, dpi: f32) -> i32 {
        let pad = scale(9, dpi);
        let left = pad;
        let right = (w - pad).max(left + 1);
        let frac = ((x - left) as f32 / (right - left) as f32).clamp(0.0, 1.0);
        let raw = self.min as f32 + frac * (self.max - self.min) as f32;
        self.snap(raw.round() as i32)
    }

    fn apply_value(&self, app: &mut App, hwnd: HWND, parent: HWND, value: i32) {
        let snapped = self.snap(value);
        match self.id {
            ID_NIGHT_KELVIN_TRACK => {
                app.set_night_mode_kelvin(snapped as u16, false);
            }
            _ => {
                let step = snapped.clamp(1, 25) as u8;
                if app.config.step != step {
                    app.config.step = step;
                    app.schedule_save();
                }
            }
        }
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            InvalidateRect(parent, std::ptr::null(), 0);
        }
    }
}

fn slider_ctl_mut(hwnd: HWND) -> Option<&'static mut SliderCtl> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SliderCtl;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *ptr })
    }
}

fn draw_slider_control(app: &App, ctl: &SliderCtl, hwnd: HWND, hdc: HDC, w: i32, h: i32) {
    let dpi = content_dpi(app);
    let s = dpi / 96.0;
    let palette = SettingsPalette::for_mode(app.dark);
    let focused = unsafe { GetFocus() == hwnd };

    fill_rect(
        hdc,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        palette.card,
    );

    if focused {
        stroke_round_rect(
            hdc,
            RECT {
                left: 0,
                top: 1,
                right: w,
                bottom: h - 1,
            },
            scale(5, dpi),
            palette.border,
            1,
        );
    }

    let pad = scale(9, dpi);
    let left = pad;
    let right = (w - pad).max(left + 1);
    let cy = h / 2;
    let track_h = scale(6, dpi).max(2);
    let track_r = track_h / 2;

    let value = ctl.current_value(app);
    let frac = ((value - ctl.min) as f32 / (ctl.max - ctl.min).max(1) as f32).clamp(0.0, 1.0);

    let is_dimmed = ctl.id == ID_NIGHT_KELVIN_TRACK
        && !app.night_mode.is_active()
        && !ctl.hovered
        && !ctl.dragging
        && !focused;
    let fill_color = if is_dimmed {
        palette.muted
    } else {
        palette.accent
    };
    let thumb_center = if is_dimmed {
        palette.control_bg
    } else {
        rgb(255, 255, 255)
    };

    fill_round_rect(
        hdc,
        RECT {
            left,
            top: cy - track_h / 2,
            right,
            bottom: cy + track_h / 2,
        },
        track_r,
        palette.track,
    );
    let span = (right - left).max(1);
    let fill_w = (span as f32 * frac).round() as i32;
    if fill_w > 0 {
        let min_w = (track_r * 2).min(span);
        let right_fill = (left + fill_w.max(min_w)).min(right);
        fill_round_rect(
            hdc,
            RECT {
                left,
                top: cy - track_h / 2,
                right: right_fill,
                bottom: cy + track_h / 2,
            },
            track_r,
            fill_color,
        );
    }
    let cx = (left + (span as f32 * frac).round() as i32).clamp(left, right);
    let radius = if ctl.hovered || ctl.dragging || focused {
        (8.0 * s).round() as i32
    } else {
        (7.0 * s).round() as i32
    };
    fill_circle(hdc, cx, cy, radius + (2.0 * s).round() as i32, palette.card);
    fill_circle(hdc, cx, cy, radius, fill_color);
    fill_circle(
        hdc,
        cx,
        cy,
        (radius as f32 * 0.56).round() as i32,
        thumb_center,
    );
}

fn read_modifiers() -> u32 {
    let mut mods = 0u32;
    unsafe {
        let down = |vk: u32| -> bool { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 };
        if down(VK_CONTROL as u32) {
            mods |= MOD_CONTROL;
        }
        if down(VK_MENU as u32) {
            mods |= MOD_ALT;
        }
        if down(VK_SHIFT as u32) {
            mods |= MOD_SHIFT;
        }
        if down(VK_LWIN as u32) || down(VK_RWIN as u32) {
            mods |= MOD_WIN;
        }
    }
    mods
}

fn assign_hotkey(app: &mut App, id: usize, value: Option<Hotkey>) {
    let Some(action) = action_for_control_id(id) else {
        return;
    };
    app.config.set_hotkey(action, value);
    app.schedule_save();
    app.end_hotkey_capture(true);
}

fn handle_capture_key(app: &mut App, ctl: &HotkeyCtl, vk: u32) {
    if vk == VK_ESCAPE as u32 {
        app.end_hotkey_capture(false);
        return;
    }
    let mods = read_modifiers();
    // With a modifier these keys are ordinary shortcut keys.
    if mods == 0 && (vk == VK_DELETE as u32 || vk == VK_BACK as u32) {
        assign_hotkey(app, ctl.id, None);
        return;
    }
    if Hotkey::is_modifier_key(vk) {
        return;
    }
    app.set_status_override(None);
    if mods == 0 && !Hotkey::is_allowed_bare_key(vk) {
        app.set_status_override(Some(
            "Add Ctrl, Alt, Shift or Win, or use a function key alone.",
        ));
        return;
    }
    let Some(current_action) = action_for_control_id(ctl.id) else {
        return;
    };
    let new_hotkey = Hotkey::new(mods, vk);
    if HotkeyAction::ALL
        .into_iter()
        .any(|action| action != current_action && app.config.hotkey(action) == Some(new_hotkey))
    {
        app.set_status_override(Some(
            "That shortcut is already assigned to another action.",
        ));
        return;
    }
    assign_hotkey(app, ctl.id, Some(new_hotkey));
}

pub unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs =
                &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return 1;
        }
        if msg == WM_NCDESTROY {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if !ptr.is_null() {
                let app = &mut *ptr;
                if let Some(state) = app.settings.as_ref() {
                    if state.hwnd == hwnd {
                        if let Some(mut state) = app.settings.take() {
                            state.cleanup();
                        }
                    }
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        if modal_active() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let app = &mut *ptr;
        match msg {
            WM_ERASEBKGND => 1,
            DM_GETDEFID => (DC_HASDEFID << 16) | (ID_CLOSE as isize),
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                if let Some((back_dc, bitmap, old)) =
                    theme::begin_buffered_paint(hdc, client.right, client.bottom)
                {
                    if let Some(state) = app.settings.as_ref() {
                        if state.hwnd == hwnd {
                            draw_settings(app, state, back_dc, client.right, client.bottom);
                        }
                    }
                    theme::end_buffered_paint(
                        hdc,
                        back_dc,
                        bitmap,
                        old,
                        client.right,
                        client.bottom,
                    );
                } else if let Some(state) = app.settings.as_ref() {
                    if state.hwnd == hwnd {
                        draw_settings(app, state, hdc, client.right, client.bottom);
                    }
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_DRAWITEM => {
                if lparam != 0 {
                    let dis = &*(lparam as *const DRAWITEMSTRUCT);
                    if let Some(state) = app.settings.as_ref() {
                        if state.hwnd == hwnd {
                            draw_owner_item(app, state, dis);
                            return 1;
                        }
                    }
                }
                0
            }
            WM_HOTKEY_BEGIN => {
                let id = wparam;
                if action_for_control_id(id).is_some() {
                    app.begin_hotkey_capture(id);
                }
                0
            }
            WM_COMMAND => {
                let id = loword(wparam) as usize;
                if id == IDCANCEL {
                    app.close_settings();
                    return 0;
                }
                if action_for_control_id(id).is_some() {
                    app.begin_hotkey_capture(id);
                    return 0;
                }
                match id {
                    ID_NIGHT_MODE_TOGGLE => {
                        if app.night_mode.can_turn_off() {
                            app.turn_off_night_mode(false);
                        } else {
                            app.toggle_night_mode(false);
                        }
                        sync_controls(app);
                    }
                    ID_RESET => {
                        let was_capturing = app
                            .settings
                            .as_ref()
                            .and_then(|state| state.capturing_id)
                            .is_some();
                        app.turn_off_night_mode(false);
                        app.night_mode.clear_transient_error();
                        app.config.reset_general();
                        if was_capturing {
                            app.end_hotkey_capture(false);
                        } else {
                            app.register_hotkeys();
                        }
                        app.schedule_save();
                        sync_controls(app);
                    }
                    ID_CLOSE => {
                        app.close_settings();
                        return 0;
                    }
                    ID_RESTORE => {
                        app.config.restore_brightness = !app.config.restore_brightness;
                        app.schedule_save();
                        let button = GetDlgItem(hwnd, ID_RESTORE as i32);
                        if !button.is_null() {
                            InvalidateRect(button, std::ptr::null(), 0);
                        }
                    }
                    ID_OVERLAY => {
                        app.config.show_overlay = !app.config.show_overlay;
                        app.schedule_save();
                        let button = GetDlgItem(hwnd, ID_OVERLAY as i32);
                        if !button.is_null() {
                            InvalidateRect(button, std::ptr::null(), 0);
                        }
                    }
                    ID_AUTOSTART => {
                        let current = app
                            .settings
                            .as_ref()
                            .map(|state| state.autostart_enabled)
                            .unwrap_or_else(autostart::is_enabled);
                        let desired = !current;
                        match autostart::set_enabled(desired) {
                            Ok(()) => {
                                if let Some(state) = app.settings.as_mut() {
                                    state.autostart_enabled = desired;
                                }
                            }
                            Err(error) => {
                                app.warning_box("Start with Windows", &error);
                            }
                        }
                        let button = GetDlgItem(hwnd, ID_AUTOSTART as i32);
                        if !button.is_null() {
                            InvalidateRect(button, std::ptr::null(), 0);
                        }
                    }
                    _ => {
                        return DefWindowProcW(hwnd, msg, wparam, lparam);
                    }
                }
                0
            }
            WM_DPICHANGED => {
                if lparam != 0 {
                    let suggested = *(lparam as *const RECT);
                    on_dpi_changed(app, loword(wparam) as f32, suggested);
                }
                0
            }
            WM_ENTERSIZEMOVE => {
                if let Some(state) = app.settings.as_mut() {
                    state.moving = true;
                }
                0
            }
            WM_EXITSIZEMOVE => {
                let refit = app.settings.as_mut().is_some_and(|state| {
                    state.moving = false;
                    std::mem::take(&mut state.refit_after_move)
                });
                if refit {
                    let mut r = rect(0, 0, 0, 0);
                    GetWindowRect(hwnd, &mut r);
                    refit_window(app, r);
                }
                0
            }
            WM_CLOSE => {
                app.close_settings();
                0
            }
            WM_KEYDOWN => {
                let vk = wparam as u32;
                if vk == VK_ESCAPE as u32 {
                    app.close_settings();
                    return 0;
                }
                if vk == VK_RETURN as u32 || vk == VK_SPACE as u32 {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

pub unsafe extern "system" fn slider_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        let id = cs.lpCreateParams as usize;
        let boxed = Box::new(SliderCtl::for_id(id));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(boxed) as isize);
        return 1;
    }
    if msg == WM_NCDESTROY {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SliderCtl;
        if !ptr.is_null() {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            drop(Box::from_raw(ptr));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if modal_active() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let Some(ctl) = slider_ctl_mut(hwnd) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let parent = GetParent(hwnd);
    let app_ptr = GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut App;
    if app_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *app_ptr;

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            if let Some((back_dc, bitmap, old)) =
                theme::begin_buffered_paint(hdc, client.right, client.bottom)
            {
                draw_slider_control(app, ctl, hwnd, back_dc, client.right, client.bottom);
                theme::end_buffered_paint(hdc, back_dc, bitmap, old, client.right, client.bottom);
            } else {
                draw_slider_control(app, ctl, hwnd, hdc, client.right, client.bottom);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_SETCURSOR => {
            if (lparam as u32 & 0xFFFF) == HTCLIENT {
                let cursor = LoadCursorW(std::ptr::null_mut(), IDC_HAND);
                SetCursor(cursor);
                return 1;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam as i32) & 0xFFFF;
            let x = if x >= 0x8000 { x - 0x10000 } else { x };
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            // The shortcut box cannot see its focus loss inside `with_modal`.
            app.cancel_hotkey_capture();
            ctl.dragging = true;
            with_modal(|| {
                SetFocus(hwnd);
                SetCapture(hwnd);
            });
            let value = ctl.value_from_x(x, client.right, content_dpi(app));
            ctl.apply_value(app, hwnd, parent, value);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam as i32) & 0xFFFF;
            let x = if x >= 0x8000 { x - 0x10000 } else { x };
            if ctl.dragging {
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let value = ctl.value_from_x(x, client.right, content_dpi(app));
                ctl.apply_value(app, hwnd, parent, value);
            } else {
                let mut invalidate = false;
                if !ctl.hovered {
                    ctl.hovered = true;
                    invalidate = true;
                }
                if !ctl.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme) != 0 {
                        ctl.tracking_leave = true;
                    }
                }
                if invalidate {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_MOUSELEAVE => {
            ctl.tracking_leave = false;
            if ctl.hovered {
                ctl.hovered = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctl.dragging {
                ctl.dragging = false;
                with_modal(|| {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_CAPTURECHANGED => {
            if ctl.dragging {
                ctl.dragging = false;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETDLGCODE => DLGC_WANTARROWS,
        WM_KEYDOWN => {
            let vk = wparam as u32;
            let current = ctl.current_value(app);
            let next = if vk == VK_LEFT as u32 || vk == VK_DOWN as u32 {
                Some(current - ctl.step)
            } else if vk == VK_RIGHT as u32 || vk == VK_UP as u32 {
                Some(current + ctl.step)
            } else if vk == VK_PRIOR as u32 {
                Some(current + ctl.page)
            } else if vk == VK_NEXT as u32 {
                Some(current - ctl.page)
            } else if vk == VK_HOME as u32 {
                Some(ctl.min)
            } else if vk == VK_END as u32 {
                Some(ctl.max)
            } else {
                None
            };
            if let Some(value) = next {
                ctl.apply_value(app, hwnd, parent, value);
                return 0;
            }
            if vk == VK_ESCAPE as u32 {
                PostMessageW(parent, WM_COMMAND, IDCANCEL, 0);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub unsafe extern "system" fn hotkey_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        let id = cs.lpCreateParams as usize;
        let boxed = Box::new(HotkeyCtl { id });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(boxed) as isize);
        return 1;
    }
    if msg == WM_NCDESTROY {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HotkeyCtl;
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if modal_active() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let Some(ctl) = hotkey_ctl_from_hwnd(hwnd) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let parent = GetParent(hwnd);
    let app_ptr = GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut App;
    if app_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *app_ptr;
    let capturing = app
        .settings
        .as_ref()
        .and_then(|state| state.capturing_id)
        == Some(ctl.id);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            if let Some((back_dc, bitmap, old)) =
                theme::begin_buffered_paint(hdc, client.right, client.bottom)
            {
                draw_hotkey_control(app, ctl, hwnd, back_dc, client.right, client.bottom);
                theme::end_buffered_paint(hdc, back_dc, bitmap, old, client.right, client.bottom);
            } else {
                draw_hotkey_control(app, ctl, hwnd, hdc, client.right, client.bottom);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            with_modal(|| {
                SetFocus(hwnd);
            });
            PostMessageW(parent, WM_HOTKEY_BEGIN, ctl.id, 0);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_KILLFOCUS && capturing {
                app.end_hotkey_capture(false);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETDLGCODE => {
            if capturing {
                DLGC_WANT_ALL
            } else if lparam != 0 && wparam == VK_RETURN as usize {
                // Take Enter before the dialog code presses the Close button.
                DLGC_WANTMESSAGE
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u32;
            if capturing {
                // Ignore auto-repeat, such as the Enter that started capture.
                if lparam & KEY_REPEAT_FLAG == 0 {
                    handle_capture_key(app, ctl, vk);
                }
                return 0;
            }
            if msg == WM_KEYDOWN && (vk == VK_RETURN as u32 || vk == VK_SPACE as u32) {
                PostMessageW(parent, WM_HOTKEY_BEGIN, ctl.id, 0);
                return 0;
            }
            if vk == VK_ESCAPE as u32 {
                PostMessageW(parent, WM_COMMAND, IDCANCEL, 0);
                return 0;
            }
            if vk == VK_DOWN as u32 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SYSCHAR | WM_CHAR => {
            if capturing {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if capturing {
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_prefers_one_column_then_two_then_shrinks() {
        let one = SettingsFit::choose(1900, 1000, 96.0);
        assert_eq!((one.two_columns, one.dpi), (false, 96.0));
        // 1366x768 at 100% and 1920x1080 at 150%, minus taskbar and title bar.
        let small = SettingsFit::choose(1350, 681, 96.0);
        assert_eq!((small.two_columns, small.dpi), (true, 96.0));
        let scaled = SettingsFit::choose(1900, 960, 144.0);
        assert_eq!((scaled.two_columns, scaled.dpi), (true, 144.0));
        // Portrait screens are tall enough for one column.
        assert!(!SettingsFit::choose(1060, 1850, 144.0).two_columns);
        for (w, h, dpi) in [(1900, 920, 192.0), (1000, 560, 96.0), (780, 540, 120.0)] {
            let fit = SettingsFit::choose(w, h, dpi);
            let (cw, ch) = fit.client_size();
            assert!(fit.dpi < dpi && cw <= w && ch <= h, "{fit:?}");
        }
    }

    #[test]
    fn controls_stay_inside_both_layouts() {
        for two_columns in [false, true] {
            for dpi in [72.0, 96.0, 144.0, 192.0] {
                let fit = SettingsFit { two_columns, dpi };
                let (w, h) = fit.client_size();
                let layout = compute_layout(w, h, fit);
                let rects = layout.control_rects();
                for (index, (id, r)) in rects.iter().enumerate() {
                    assert_eq!(*id, ALL_CHILD_IDS[index]);
                    assert!(r.left >= 0 && r.top >= 0 && r.right <= w && r.bottom <= h);
                    for (_, other) in &rects[index + 1..] {
                        let apart = r.right <= other.left
                            || other.right <= r.left
                            || r.bottom <= other.top
                            || other.bottom <= r.top;
                        assert!(apart, "overlap at {fit:?}");
                    }
                }
                assert!(layout.status_top < layout.buttons_top);
            }
        }
    }
}
