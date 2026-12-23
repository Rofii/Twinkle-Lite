//! Transient on-screen level display for hotkeys and CLI --Overlay.

use std::ffi::c_void;
use std::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, HFONT, HDC, PAINTSTRUCT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, GetWindowLongPtrW, KillTimer, RegisterClassExW,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, ShowWindow, GWLP_USERDATA,
    LWA_ALPHA, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::app::{modal_active, with_modal, App};
use crate::theme::{
    self, apply_popup_dwm, create_font, draw_line, draw_text_left_vcenter,
    draw_text_right_vcenter, fill_circle, fill_round_rect, rgb, stroke_round_rect, Palette,
};
use crate::win::{module_instance, scale, wide, work_area};

const OVERLAY_CLASS: &str = "TwinkleLite.Overlay";
const TIMER_HIDE: usize = 1;
const OVERLAY_DURATION_MS: u32 = 1300;

pub struct OverlayState {
    pub hwnd: HWND,
    pub title: String,
    pub value: Option<u8>,
    pub error: Option<String>,
    pub dpi: f32,
    pub font_label: HFONT,
    pub font_value: HFONT,
    pub font_error: HFONT,
}

impl OverlayState {
    fn new(hwnd: HWND, dpi: f32, title: &str, value: Option<u8>, error: Option<&str>) -> Self {
        Self {
            hwnd,
            title: title.to_string(),
            value,
            error: error.map(str::to_string),
            dpi,
            font_label: create_font("Segoe UI", scale(12, dpi), 600),
            font_value: create_font("Segoe UI", scale(21, dpi), 600),
            font_error: create_font("Segoe UI", scale(12, dpi), 400),
        }
    }

    pub fn cleanup(&mut self) {
        theme::delete_object(self.font_label as _);
        theme::delete_object(self.font_value as _);
        theme::delete_object(self.font_error as _);
    }
}

pub fn register_class() {
    let class = wide(OVERLAY_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(overlay_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub fn show(app: &mut App, title: &str, value: Option<u8>, error: Option<&str>) {
    if let Some(overlay) = app.overlay.as_mut() {
        overlay.title = title.to_string();
        overlay.value = value;
        overlay.error = error.map(str::to_string);
        unsafe {
            KillTimer(overlay.hwnd, TIMER_HIDE);
            SetTimer(overlay.hwnd, TIMER_HIDE, OVERLAY_DURATION_MS, None);
            InvalidateRect(overlay.hwnd, std::ptr::null(), 0);
        }
        return;
    }

    let dpi = app.dpi;
    let width = scale(304, dpi);
    let height = scale(76, dpi);
    let work = work_area();
    let x = work.left + ((work.right - work.left) - width) / 2;
    let y = work.bottom - scale(126, dpi) - height;
    let class = wide(OVERLAY_CLASS);
    let window_name = wide("Twinkle Lite Level");
    let app_ptr = app as *mut App as *const c_void;
    let hwnd = with_modal(|| unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class.as_ptr(),
            window_name.as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            module_instance(),
            app_ptr,
        )
    });
    if hwnd.is_null() {
        return;
    }
    let palette = Palette::for_mode(true);
    apply_popup_dwm(hwnd, true, palette.separator);
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, 244, LWA_ALPHA);
    }
    app.overlay = Some(OverlayState::new(hwnd, dpi, title, value, error));
    with_modal(|| unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_HIDE, OVERLAY_DURATION_MS, None);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    });
}

fn draw(app: &App, hwnd: HWND, hdc: HDC) {
    let Some(overlay) = app.overlay.as_ref() else {
        return;
    };
    if overlay.hwnd != hwnd {
        return;
    }
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let w = client.right;
    let h = client.bottom;
    let palette = Palette::for_mode(true);
    let s = overlay.dpi / 96.0;
    let outer = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    theme::fill_round_rect(hdc, outer, (15.0 * s).round() as i32, palette.overlay_bg);
    let inset = RECT {
        left: 1,
        top: 1,
        right: w - 1,
        bottom: h - 1,
    };
    stroke_round_rect(hdc, inset, (14.0 * s).round() as i32, rgb(64, 64, 64), 1);

    let pad = scale(18, overlay.dpi);
    let left = pad;
    let right = w - pad;

    if let Some(error) = &overlay.error {
        let title_rect = RECT {
            left,
            top: scale(13, overlay.dpi),
            right,
            bottom: scale(31, overlay.dpi),
        };
        draw_text_left_vcenter(
            hdc,
            error,
            title_rect,
            palette.danger,
            overlay.font_error,
            true,
        );
        let hint_rect = RECT {
            left,
            top: scale(35, overlay.dpi),
            right,
            bottom: scale(56, overlay.dpi),
        };
        draw_text_left_vcenter(
            hdc,
            "The display did not accept the change.",
            hint_rect,
            palette.overlay_muted,
            overlay.font_error,
            true,
        );
        return;
    }

    let title_rect = RECT {
        left,
        top: scale(11, overlay.dpi),
        right: right - scale(80, overlay.dpi),
        bottom: scale(34, overlay.dpi),
    };
    draw_text_left_vcenter(
        hdc,
        &overlay.title,
        title_rect,
        palette.overlay_muted,
        overlay.font_label,
        true,
    );
    if let Some(value) = overlay.value {
        let value_rect = RECT {
            left: right - scale(120, overlay.dpi),
            top: scale(7, overlay.dpi),
            right,
            bottom: scale(39, overlay.dpi),
        };
        draw_text_right_vcenter(
            hdc,
            &format!("{value}%"),
            value_rect,
            palette.overlay_text,
            overlay.font_value,
        );
        let track = RECT {
            left,
            top: scale(52, overlay.dpi),
            right,
            bottom: scale(57, overlay.dpi),
        };
        let center_y = (track.top + track.bottom) / 2;
        let radius = (track.bottom - track.top) / 2;
        fill_round_rect(
            hdc,
            RECT {
                left: track.left,
                top: center_y - radius,
                right: track.right,
                bottom: center_y + radius,
            },
            radius,
            rgb(68, 68, 68),
        );
        let fill_w = ((track.right - track.left) as f32 * value.min(100) as f32 / 100.0).round() as i32;
        if fill_w > 0 {
            fill_round_rect(
                hdc,
                RECT {
                    left: track.left,
                    top: center_y - radius,
                    right: (track.left + fill_w).max(track.left + radius * 2).min(track.right),
                    bottom: center_y + radius,
                },
                radius,
                palette.accent,
            );
        }
        let knob_x = (track.left + fill_w).clamp(track.left, track.right);
        fill_circle(hdc, knob_x, center_y, scale(5, overlay.dpi), palette.accent);
    } else {
        let body_rect = RECT {
            left,
            top: scale(34, overlay.dpi),
            right,
            bottom: scale(56, overlay.dpi),
        };
        draw_text_left_vcenter(
            hdc,
            "Applied to the selected display.",
            body_rect,
            palette.overlay_muted,
            overlay.font_error,
            true,
        );
    }

    // Subtle accent line along the top edge for a recognizable Windows-style level pill.
    let line_y = scale(1, overlay.dpi);
    draw_line(hdc, left, line_y, right, line_y, rgb(52, 52, 52));
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            1
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if !ptr.is_null() {
                let app = &mut *ptr;
                if let Some(mut state) = app.overlay.take() {
                    if state.hwnd == hwnd {
                        state.cleanup();
                    } else {
                        app.overlay = Some(state);
                    }
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ if modal_active() => windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
            hwnd, msg, wparam, lparam,
        ),
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
            if ptr.is_null() {
                return windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
                    hwnd, msg, wparam, lparam,
                );
            }
            let app = &mut *ptr;
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            // Paint to an off-screen buffer to avoid flicker.
            let (w, h) = {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                (r.right, r.bottom)
            };
            if let Some((back_dc, bitmap, old)) = theme::begin_buffered_paint(hdc, w, h) {
                draw(app, hwnd, back_dc);
                theme::end_buffered_paint(hdc, back_dc, bitmap, old, w, h);
            } else {
                draw(app, hwnd, hdc);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_HIDE {
                KillTimer(hwnd, TIMER_HIDE);
                DestroyWindow(hwnd);
            }
            0
        }
        _ => windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
