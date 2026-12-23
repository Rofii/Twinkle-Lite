//! Native settings window with hotkey capture, step size and behaviour options.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, DrawTextW, EndPaint, GetSysColorBrush, InvalidateRect, SetBkColor, SetBkMode,
    SetTextColor, COLOR_WINDOW, DT_LEFT, DT_NOPREFIX, DT_TOP, DT_WORDBREAK, HFONT, HDC,
    PAINTSTRUCT,
};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, TBS_HORZ, TBS_NOTICKS};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
    VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetDlgItem, GetParent,
    GetWindowLongPtrW, LoadCursorW, PostMessageW, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, GWLP_USERDATA, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOW, WM_CHAR, WM_CLOSE,
    WM_COMMAND,
    WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_GETDLGCODE, WM_HSCROLL, WM_KEYDOWN, WM_KEYUP,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SYSCHAR,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::app::{modal_active, with_modal, App};
use crate::config::{autostart, Hotkey};
use crate::theme::{
    self, apply_popup_dwm, draw_text_left_vcenter, draw_text_right_vcenter, fill_rect,
    fill_round_rect, stroke_round_rect,
};
use crate::win::{
    center_on_work_area, loword, module_instance, outer_size, scale, wide, work_area,
};

const SETTINGS_CLASS: &str = "TwinkleLite.Settings";
const HOTKEY_CLASS: &str = "TwinkleLite.Hotkey";

pub const ID_HOTKEY_BRIGHTEN: usize = 201;
pub const ID_HOTKEY_DIM: usize = 202;
pub const ID_STEP_TRACK: usize = 203;
pub const ID_HOTKEY_MONITORS_OFF: usize = 204;
pub const ID_RESTORE: usize = 205;
pub const ID_OVERLAY: usize = 206;
pub const ID_AUTOSTART: usize = 207;
pub const ID_RESET: usize = 208;
pub const ID_CLOSE: usize = 209;

const IDCANCEL: usize = 2;
const WM_APP: u32 = 0x8000;
const WM_HOTKEY_BEGIN: u32 = WM_APP + 11;
const WM_SETFONT: u32 = 0x0030;
const TBM_GETPOS: u32 = 1024;
const TBM_SETPOS: u32 = 1029;
const TBM_SETRANGE: u32 = 1030;
const TBM_SETPAGESIZE: u32 = 1045;
const TBM_SETLINESIZE: u32 = 1047;
const DLGC_WANT_ALL: isize = 0x87; // WANTARROWS | WANTTAB | WANTALLKEYS | WANTCHARS

struct SettingsFonts {
    title: HFONT,
    heading: HFONT,
    body: HFONT,
    semibold: HFONT,
    small: HFONT,
}

pub struct SettingsState {
    pub hwnd: HWND,
    pub capturing_id: Option<usize>,
    pub status_override: Option<String>,
    fonts: SettingsFonts,
}

struct SettingsLayout {
    margin: i32,
    card1: RECT,
    card2: RECT,
    padding: i32,
    track: RECT,
    value: RECT,
    bright_ctl: RECT,
    dim_ctl: RECT,
    off_ctl: RECT,
    restore_cb: RECT,
    overlay_cb: RECT,
    autostart_cb: RECT,
    reset_btn: RECT,
    close_btn: RECT,
    status_top: i32,
    buttons_top: i32,
}

fn compute_layout(w: i32, h: i32, dpi: f32) -> SettingsLayout {
    let margin = scale(24, dpi);
    let padding = scale(18, dpi);
    let card1 = RECT {
        left: margin,
        top: scale(84, dpi),
        right: w - margin,
        bottom: scale(84, dpi) + scale(278, dpi),
    };
    let card2 = RECT {
        left: margin,
        top: card1.bottom + scale(14, dpi),
        right: w - margin,
        bottom: card1.bottom + scale(14, dpi) + scale(138, dpi),
    };
    let control_x = card1.left + scale(172, dpi);
    let control_w = scale(214, dpi);
    let track = RECT {
        left: control_x,
        top: card1.top + scale(44, dpi),
        right: control_x + scale(190, dpi),
        bottom: card1.top + scale(44, dpi) + scale(32, dpi),
    };
    let value = RECT {
        left: track.right + scale(12, dpi),
        top: track.top,
        right: card1.right - padding,
        bottom: track.bottom,
    };
    let bright_ctl = RECT {
        left: control_x,
        top: card1.top + scale(92, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(92, dpi) + scale(34, dpi),
    };
    let dim_ctl = RECT {
        left: control_x,
        top: card1.top + scale(142, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(142, dpi) + scale(34, dpi),
    };
    let off_ctl = RECT {
        left: control_x,
        top: card1.top + scale(192, dpi),
        right: control_x + control_w,
        bottom: card1.top + scale(192, dpi) + scale(34, dpi),
    };
    let cb_left = card2.left + padding;
    let cb_right = card2.right - padding;
    let cb_row = |row: i32| -> RECT {
        RECT {
            left: cb_left,
            top: card2.top + scale(row, dpi),
            right: cb_right,
            bottom: card2.top + scale(row, dpi) + scale(24, dpi),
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
        left: close_btn.left - scale(10, dpi) - scale(84, dpi),
        top: buttons_top,
        right: close_btn.left - scale(10, dpi),
        bottom: buttons_top + scale(32, dpi),
    };
    let status_top = card2.bottom + scale(12, dpi);
    SettingsLayout {
        margin,
        card1,
        card2,
        padding,
        track,
        value,
        bright_ctl,
        dim_ctl,
        off_ctl,
        restore_cb: cb_row(40),
        overlay_cb: cb_row(68),
        autostart_cb: cb_row(96),
        reset_btn,
        close_btn,
        status_top,
        buttons_top,
    }
}

impl SettingsState {
    fn new(hwnd: HWND, dpi: f32) -> Self {
        let s = dpi / 96.0;
        Self {
            hwnd,
            capturing_id: None,
            status_override: None,
            fonts: SettingsFonts {
                title: theme::font_title(s),
                heading: theme::font_heading(s),
                body: theme::font_body(s),
                semibold: theme::font_body_semibold(s),
                small: theme::font_small(s),
            },
        }
    }

    fn cleanup(&mut self) {
        theme::delete_object(self.fonts.title as _);
        theme::delete_object(self.fonts.heading as _);
        theme::delete_object(self.fonts.body as _);
        theme::delete_object(self.fonts.semibold as _);
        theme::delete_object(self.fonts.small as _);
    }
}

fn child_rect(r: RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1))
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

fn is_checked(button: HWND) -> bool {
    if button.is_null() {
        return false;
    }
    unsafe { SendMessageW(button, BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

fn set_checked(button: HWND, checked: bool) {
    if !button.is_null() {
        unsafe {
            SendMessageW(
                button,
                BM_SETCHECK,
                if checked { BST_CHECKED as usize } else { 0 },
                0,
            );
        }
    }
}

fn sync_controls(app: &mut App) {
    let Some(state) = app.settings.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    unsafe {
        let track = GetDlgItem(hwnd, ID_STEP_TRACK as i32);
        if !track.is_null() {
            SendMessageW(track, TBM_SETPOS, 1, app.config.step.clamp(1, 25) as isize);
        }
        let restore = GetDlgItem(hwnd, ID_RESTORE as i32);
        set_checked(restore, app.config.restore_brightness);
        let overlay = GetDlgItem(hwnd, ID_OVERLAY as i32);
        set_checked(overlay, app.config.show_overlay);
        let autostart_btn = GetDlgItem(hwnd, ID_AUTOSTART as i32);
        set_checked(autostart_btn, autostart::is_enabled());
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
    invalidate_hotkey_controls(app);
}

pub fn register_classes() {
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
    let settings_class = wide(SETTINGS_CLASS);
    let wc_settings = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0002 | 0x0001,
        lpfnWndProc: Some(settings_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: std::ptr::null_mut(),
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: settings_class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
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
}

pub fn open_settings(app: &mut App) {
    if app.settings.is_some() {
        return;
    }
    let dpi = app.dpi;
    let cw = scale(560, dpi);
    let ch = scale(638, dpi);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let (outer_w, outer_h) = outer_size(style, 0, cw, ch);
    let work = work_area();
    let (x, y) = center_on_work_area(&work, outer_w, outer_h);
    let class_w = wide(SETTINGS_CLASS);
    let title_w = wide("Twinkle Lite Settings");
    let app_ptr = app as *mut App as *const c_void;
    let hwnd = with_modal(|| unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            style,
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
    apply_popup_dwm(hwnd, false, theme::settings_border());
    let state = SettingsState::new(hwnd, dpi);
    let layout = compute_layout(cw, ch, dpi);
    with_modal(|| unsafe {
        create_child(
            hwnd,
            "msctls_trackbar32",
            "",
            TBS_HORZ | TBS_NOTICKS | WS_TABSTOP,
            ID_STEP_TRACK,
            layout.track,
            state.fonts.body,
        );
        create_hotkey_control(hwnd, ID_HOTKEY_BRIGHTEN, layout.bright_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_DIM, layout.dim_ctl);
        create_hotkey_control(hwnd, ID_HOTKEY_MONITORS_OFF, layout.off_ctl);
        create_child(
            hwnd,
            "BUTTON",
            "Restore saved brightness when displays reconnect",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
            ID_RESTORE,
            layout.restore_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Show on-screen overlay for hotkeys and CLI changes",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
            ID_OVERLAY,
            layout.overlay_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Start with Windows for this account",
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
            ID_AUTOSTART,
            layout.autostart_cb,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Reset defaults",
            BS_PUSHBUTTON as u32 | WS_TABSTOP,
            ID_RESET,
            layout.reset_btn,
            state.fonts.body,
        );
        create_child(
            hwnd,
            "BUTTON",
            "Close",
            BS_DEFPUSHBUTTON as u32 | WS_TABSTOP,
            ID_CLOSE,
            layout.close_btn,
            state.fonts.body,
        );
        let track = GetDlgItem(hwnd, ID_STEP_TRACK as i32);
        if !track.is_null() {
            SendMessageW(track, TBM_SETRANGE, 1, ((25u32 << 16) | 1u32) as isize);
            SendMessageW(track, TBM_SETPAGESIZE, 0, 5);
            SendMessageW(track, TBM_SETLINESIZE, 0, 1);
            SendMessageW(track, TBM_SETPOS, 1, app.config.step.clamp(1, 25) as isize);
        }
        let restore = GetDlgItem(hwnd, ID_RESTORE as i32);
        set_checked(restore, app.config.restore_brightness);
        let overlay = GetDlgItem(hwnd, ID_OVERLAY as i32);
        set_checked(overlay, app.config.show_overlay);
        let autostart_btn = GetDlgItem(hwnd, ID_AUTOSTART as i32);
        set_checked(autostart_btn, autostart::is_enabled());
    });
    app.settings = Some(state);
    present_settings(hwnd);
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
    invalidate_hotkey_controls(app);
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
        for id in [ID_HOTKEY_BRIGHTEN, ID_HOTKEY_DIM, ID_HOTKEY_MONITORS_OFF] {
            let control = GetDlgItem(hwnd, id as i32);
            if !control.is_null() {
                InvalidateRect(control, std::ptr::null(), 1);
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
        SetBkMode(hdc, windows_sys::Win32::Graphics::Gdi::TRANSPARENT as i32);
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
    let dpi = app.dpi;
    let layout = compute_layout(w, h, dpi);
    let bg = theme::settings_bg();
    let card = theme::settings_card();
    let text = theme::settings_text();
    let muted = theme::settings_muted();
    let border = theme::settings_border();

    fill_rect(
        hdc,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        bg,
    );

    // Title and subtitle.
    let title_rect = RECT {
        left: layout.margin,
        top: scale(14, dpi),
        right: w - layout.margin,
        bottom: scale(44, dpi),
    };
    draw_text_left_vcenter(hdc, "Twinkle Lite Settings", title_rect, text, state.fonts.title, false);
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
        top: scale(46, dpi),
        right: w - layout.margin,
        bottom: scale(68, dpi),
    };
    draw_text_left_vcenter(hdc, &subtitle, sub_rect, muted, state.fonts.small, true);

    // Cards.
    for rect in [layout.card1, layout.card2] {
        fill_round_rect(hdc, rect, scale(10, dpi), card);
        stroke_round_rect(hdc, rect, scale(10, dpi), border, 1);
    }

    // Card 1 heading.
    let heading1 = RECT {
        left: layout.card1.left + layout.padding,
        top: layout.card1.top + scale(12, dpi),
        right: layout.card1.right - layout.padding,
        bottom: layout.card1.top + scale(36, dpi),
    };
    draw_text_left_vcenter(hdc, "Display controls", heading1, text, state.fonts.heading, false);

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
        text,
        state.fonts.body,
        false,
    );
    draw_text_right_vcenter(
        hdc,
        &format!("{}%", app.config.step),
        layout.value,
        text,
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
        text,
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
        text,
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
        text,
        state.fonts.body,
        false,
    );
    let hint_rect = RECT {
        left: layout.card1.left + layout.padding,
        top: layout.card1.top + scale(234, dpi),
        right: layout.card1.right - layout.padding,
        bottom: layout.card1.top + scale(264, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Click a shortcut box, then press the new keys. Esc cancels · Delete clears.",
        hint_rect,
        muted,
        state.fonts.small,
        true,
    );

    // Card 2 heading.
    let heading2 = RECT {
        left: layout.card2.left + layout.padding,
        top: layout.card2.top + scale(12, dpi),
        right: layout.card2.right - layout.padding,
        bottom: layout.card2.top + scale(36, dpi),
    };
    draw_text_left_vcenter(hdc, "Behavior", heading2, text, state.fonts.heading, false);

    // Status line.
    let status_text = state
        .status_override
        .clone()
        .unwrap_or_else(|| app.hotkey_status_text());
    let danger = state.status_override.is_some() || app.hotkey_has_failure();
    let status_rect = RECT {
        left: layout.margin,
        top: layout.status_top,
        right: w - layout.margin,
        bottom: layout.buttons_top - scale(6, dpi),
    };
    draw_wrapped(
        hdc,
        &status_text,
        status_rect,
        if danger {
            theme::settings_danger()
        } else {
            muted
        },
        state.fonts.small,
    );
}

fn draw_hotkey_control(
    app: &App,
    ctl: &HotkeyCtl,
    hwnd: HWND,
    hdc: HDC,
    w: i32,
    h: i32,
) {
    let capturing = app
        .settings
        .as_ref()
        .and_then(|state| state.capturing_id)
        == Some(ctl.id);
    let focused = unsafe { GetFocus() == hwnd };
    let bg = theme::settings_card();
    let border = theme::settings_border();
    let accent = theme::settings_accent();
    fill_rect(
        hdc,
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        bg,
    );
    let rect = RECT {
        left: 1,
        top: 1,
        right: w - 1,
        bottom: h - 1,
    };
    let line = if capturing || focused { accent } else { border };
    let thickness = if capturing || focused { 2 } else { 1 };
    stroke_round_rect(hdc, rect, 6, line, thickness);

    let (text, font, muted) = if capturing {
        ("Press keys...".to_string(), ctl.font, true)
    } else {
        let hotkey = match ctl.id {
            ID_HOTKEY_BRIGHTEN => app.config.hotkey_brighten,
            ID_HOTKEY_DIM => app.config.hotkey_dim,
            ID_HOTKEY_MONITORS_OFF => app.config.hotkey_monitors_off,
            _ => None,
        };
        match hotkey {
            Some(hotkey) => (hotkey.display(), ctl.font, false),
            None => ("Not set".to_string(), ctl.font, true),
        }
    };
    let text_rect = RECT {
        left: 11,
        top: 0,
        right: w - 8,
        bottom: h,
    };
    draw_text_left_vcenter(
        hdc,
        &text,
        text_rect,
        if muted {
            theme::settings_muted()
        } else {
            theme::settings_text()
        },
        font,
        true,
    );
}

struct HotkeyCtl {
    id: usize,
    font: HFONT,
}

fn hotkey_ctl_from_hwnd(hwnd: HWND) -> Option<&'static HotkeyCtl> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const HotkeyCtl;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &*ptr })
    }
}

fn read_modifiers() -> u32 {
    let mut mods = 0u32;
    unsafe {
        let down = |vk: u32| -> bool {
            (GetKeyState(vk as i32) as u16 & 0x8000) != 0
        };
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
    match id {
        ID_HOTKEY_BRIGHTEN => app.config.hotkey_brighten = value,
        ID_HOTKEY_DIM => app.config.hotkey_dim = value,
        ID_HOTKEY_MONITORS_OFF => app.config.hotkey_monitors_off = value,
        _ => return,
    }
    app.schedule_save();
    app.end_hotkey_capture(true);
}

fn handle_capture_key(app: &mut App, ctl: &HotkeyCtl, vk: u32) {
    if vk == VK_ESCAPE as u32 {
        app.end_hotkey_capture(false);
        return;
    }
    if vk == VK_DELETE as u32 || vk == VK_BACK as u32 {
        assign_hotkey(app, ctl.id, None);
        return;
    }
    if Hotkey::is_modifier_key(vk) {
        return;
    }
    app.set_status_override(None);
    let mods = read_modifiers();
    if mods == 0 && !Hotkey::is_allowed_bare_key(vk) {
        app.set_status_override(Some(
            "Add Ctrl, Alt, Shift or Win, or use a function key alone.",
        ));
        return;
    }
    let new_hotkey = Hotkey::new(mods, vk);
    let others = [
        (ID_HOTKEY_BRIGHTEN, app.config.hotkey_brighten),
        (ID_HOTKEY_DIM, app.config.hotkey_dim),
        (ID_HOTKEY_MONITORS_OFF, app.config.hotkey_monitors_off),
    ];
    if others
        .into_iter()
        .any(|(id, existing)| id != ctl.id && existing == Some(new_hotkey))
    {
        app.set_status_override(Some(
            "That shortcut is already assigned to another action.",
        ));
        return;
    }
    assign_hotkey(app, ctl.id, Some(new_hotkey));
}

pub unsafe extern "system" fn settings_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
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
                    theme::end_buffered_paint(hdc, back_dc, bitmap, old, client.right, client.bottom);
                } else if let Some(state) = app.settings.as_ref() {
                    if state.hwnd == hwnd {
                        draw_settings(app, state, hdc, client.right, client.bottom);
                    }
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_CTLCOLORSTATIC => {
                let hdc = wparam as HDC;
                SetBkColor(hdc, theme::settings_card());
                SetTextColor(hdc, theme::settings_text());
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            }
            WM_HSCROLL => {
                let track = GetDlgItem(hwnd, ID_STEP_TRACK as i32);
                if !track.is_null() {
                    let pos = SendMessageW(track, TBM_GETPOS, 0, 0) as i32;
                    let step = pos.clamp(1, 25) as u8;
                    if app.config.step != step {
                        app.config.step = step;
                        app.schedule_save();
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_HOTKEY_BEGIN => {
                let id = wparam;
                if id == ID_HOTKEY_BRIGHTEN
                    || id == ID_HOTKEY_DIM
                    || id == ID_HOTKEY_MONITORS_OFF
                {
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
                match id {
                    ID_HOTKEY_BRIGHTEN | ID_HOTKEY_DIM | ID_HOTKEY_MONITORS_OFF => {
                        app.begin_hotkey_capture(id);
                    }
                    ID_RESET => {
                        let was_capturing = app
                            .settings
                            .as_ref()
                            .and_then(|state| state.capturing_id)
                            .is_some();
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
                        let button = GetDlgItem(hwnd, ID_RESTORE as i32);
                        let checked = is_checked(button);
                        app.config.restore_brightness = checked;
                        app.schedule_save();
                    }
                    ID_OVERLAY => {
                        let button = GetDlgItem(hwnd, ID_OVERLAY as i32);
                        let checked = is_checked(button);
                        app.config.show_overlay = checked;
                        app.schedule_save();
                    }
                    ID_AUTOSTART => {
                        let button = GetDlgItem(hwnd, ID_AUTOSTART as i32);
                        let desired = is_checked(button);
                        if let Err(error) = autostart::set_enabled(desired) {
                            set_checked(button, !desired);
                            app.warning_box("Start with Windows", &error);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                    _ => {
                        return DefWindowProcW(hwnd, msg, wparam, lparam);
                    }
                }
                0
            }
            WM_CLOSE => {
                app.close_settings();
                0
            }
            WM_KEYDOWN => {
                let vk = wparam as u32;
                if vk == VK_ESCAPE as u32 || vk == VK_RETURN as u32 || vk == VK_SPACE as u32 {
                    // Enter/Escape on the window itself: rely on IsDialogMessage for
                    // default button/close; reply to Escape explicitly as a fallback.
                    if vk == VK_ESCAPE as u32 {
                        app.close_settings();
                        return 0;
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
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
        let dpi = crate::win::dpi_for_window(hwnd);
        let s = dpi / 96.0;
        let boxed = Box::new(HotkeyCtl {
            id,
            font: theme::create_font("Segoe UI", (12.5 * s).round() as i32, 600),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(boxed) as isize);
        return 1;
    }
    if msg == WM_NCDESTROY {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HotkeyCtl;
        if !ptr.is_null() {
            let ctl = Box::from_raw(ptr);
            theme::delete_object(ctl.font as _);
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
            draw_hotkey_control(app, ctl, hwnd, hdc, client.right, client.bottom);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            with_modal(|| unsafe {
                SetFocus(hwnd);
            });
            PostMessageW(parent, WM_HOTKEY_BEGIN, ctl.id, 0);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if msg == WM_KILLFOCUS && capturing {
                app.end_hotkey_capture(false);
            }
            InvalidateRect(hwnd, std::ptr::null(), 1);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETDLGCODE => {
            if capturing {
                DLGC_WANT_ALL
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u32;
            if capturing {
                handle_capture_key(app, ctl, vk);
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
                // Let the dialog manager move focus to the next control.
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
