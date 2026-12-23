//! Colours, GDI helpers, fonts and DWM window polish.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, Ellipse, GetStockObject, LineTo, MoveToEx, RoundRect,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT, HGDIOBJ, NULL_BRUSH,
    NULL_PEN, OUT_DEFAULT_PRECIS, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
};

use crate::win::wide;

pub fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: COLORREF,
    pub bg_alt: COLORREF,
    pub separator: COLORREF,
    pub text: COLORREF,
    pub muted: COLORREF,
    pub track: COLORREF,
    pub accent: COLORREF,
    pub accent_text: COLORREF,
    pub danger: COLORREF,
    pub overlay_bg: COLORREF,
    pub overlay_text: COLORREF,
    pub overlay_muted: COLORREF,
}

impl Palette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(30, 30, 30),
                bg_alt: rgb(45, 45, 45),
                separator: rgb(55, 55, 55),
                text: rgb(255, 255, 255),
                muted: rgb(164, 164, 164),
                track: rgb(74, 74, 74),
                accent: rgb(255, 200, 61),
                accent_text: rgb(255, 208, 92),
                danger: rgb(255, 128, 128),
                overlay_bg: rgb(28, 28, 28),
                overlay_text: rgb(255, 255, 255),
                overlay_muted: rgb(174, 174, 174),
            }
        } else {
            Self {
                bg: rgb(249, 249, 249),
                bg_alt: rgb(235, 235, 235),
                separator: rgb(222, 222, 222),
                text: rgb(26, 26, 26),
                muted: rgb(92, 92, 92),
                track: rgb(211, 211, 211),
                accent: rgb(224, 150, 0),
                accent_text: rgb(176, 112, 0),
                danger: rgb(192, 40, 28),
                overlay_bg: rgb(30, 30, 30),
                overlay_text: rgb(255, 255, 255),
                overlay_muted: rgb(174, 174, 174),
            }
        }
    }
}

pub fn is_dark_mode() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    status == 0 && data == 0
}

#[derive(Clone, Copy)]
pub struct SettingsPalette {
    pub bg: COLORREF,
    pub card: COLORREF,
    pub control_bg: COLORREF,
    pub control_hover: COLORREF,
    pub control_pressed: COLORREF,
    pub border: COLORREF,
    pub text: COLORREF,
    pub muted: COLORREF,
    pub track: COLORREF,
    pub accent: COLORREF,
    pub accent_hover: COLORREF,
    pub accent_text: COLORREF,
    pub danger: COLORREF,
}

impl SettingsPalette {
    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: rgb(24, 24, 24),
                card: rgb(34, 34, 34),
                control_bg: rgb(46, 46, 46),
                control_hover: rgb(58, 58, 58),
                control_pressed: rgb(38, 38, 38),
                border: rgb(62, 62, 62),
                text: rgb(245, 245, 245),
                muted: rgb(164, 164, 164),
                track: rgb(74, 74, 74),
                accent: rgb(255, 200, 61),
                accent_hover: rgb(255, 212, 102),
                accent_text: rgb(24, 24, 24),
                danger: rgb(255, 128, 128),
            }
        } else {
            Self {
                bg: rgb(246, 246, 246),
                card: rgb(255, 255, 255),
                control_bg: rgb(242, 242, 242),
                control_hover: rgb(232, 232, 232),
                control_pressed: rgb(220, 220, 220),
                border: rgb(218, 218, 218),
                text: rgb(26, 26, 26),
                muted: rgb(96, 96, 96),
                track: rgb(211, 211, 211),
                accent: rgb(224, 150, 0),
                accent_hover: rgb(236, 164, 16),
                accent_text: rgb(255, 255, 255),
                danger: rgb(192, 40, 28),
            }
        }
    }
}

pub fn create_font(face: &str, px: i32, weight: u32) -> HFONT {
    let face_w = wide(face);
    unsafe {
        CreateFontW(
            -px.max(1),
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face_w.as_ptr(),
        )
    }
}

pub fn delete_object(obj: HGDIOBJ) {
    if !obj.is_null() {
        unsafe {
            DeleteObject(obj);
        }
    }
}

/// Fill a rectangle with a solid colour using a temporary brush.
pub fn fill_rect(hdc: HDC, r: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush.is_null() {
            return;
        }
        windows_sys::Win32::Graphics::Gdi::FillRect(hdc, &r, brush);
        DeleteObject(brush);
    }
}

pub fn fill_round_rect(hdc: HDC, r: RECT, radius: i32, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush.is_null() {
            return;
        }
        let old = SelectObject(hdc, brush as HGDIOBJ);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old);
        DeleteObject(brush);
    }
}

pub fn stroke_round_rect(hdc: HDC, r: RECT, radius: i32, color: COLORREF, thickness: i32) {
    unsafe {
        let pen = CreatePen(PS_SOLID, thickness.max(1), color);
        if pen.is_null() {
            return;
        }
        let old_pen = SelectObject(hdc, pen as HGDIOBJ);
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(pen);
    }
}

pub fn fill_circle(hdc: HDC, cx: i32, cy: i32, radius: i32, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush.is_null() {
            return;
        }
        let old = SelectObject(hdc, brush as HGDIOBJ);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old);
        DeleteObject(brush);
    }
}

pub fn draw_line(hdc: HDC, x1: i32, y1: i32, x2: i32, y2: i32, color: COLORREF) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 1, color);
        if pen.is_null() {
            return;
        }
        let old_pen = SelectObject(hdc, pen as HGDIOBJ);
        MoveToEx(hdc, x1, y1, null_mut::<POINT>());
        LineTo(hdc, x2, y2);
        SelectObject(hdc, old_pen);
        DeleteObject(pen);
    }
}

pub fn draw_checkmark(hdc: HDC, r: RECT, color: COLORREF, thickness: i32) {
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    let x1 = r.left + (w * 24) / 100;
    let y1 = r.top + (h * 52) / 100;
    let x2 = r.left + (w * 43) / 100;
    let y2 = r.top + (h * 72) / 100;
    let x3 = r.left + (w * 77) / 100;
    let y3 = r.top + (h * 30) / 100;
    unsafe {
        let pen = CreatePen(PS_SOLID, thickness.max(1), color);
        if pen.is_null() {
            return;
        }
        let old_pen = SelectObject(hdc, pen as HGDIOBJ);
        MoveToEx(hdc, x1, y1, null_mut::<POINT>());
        LineTo(hdc, x2, y2);
        LineTo(hdc, x3, y3);
        SelectObject(hdc, old_pen);
        DeleteObject(pen);
    }
}

pub fn draw_toggle_switch(
    hdc: HDC,
    r: RECT,
    on: bool,
    hovered: bool,
    accent: COLORREF,
    track: COLORREF,
    border: COLORREF,
    thumb_on: COLORREF,
    thumb_off: COLORREF,
) {
    let h = (r.bottom - r.top).max(2);
    let radius = h / 2;
    if on {
        fill_round_rect(hdc, r, radius, accent);
    } else {
        fill_round_rect(hdc, r, radius, track);
        stroke_round_rect(hdc, r, radius, if hovered { accent } else { border }, 1);
    }
    let pad = (h / 5).max(3);
    let thumb_r = ((h - pad * 2) / 2).max(2);
    let cy = (r.top + r.bottom) / 2;
    let cx = if on {
        r.right - pad - thumb_r
    } else {
        r.left + pad + thumb_r
    };
    fill_circle(hdc, cx, cy, thumb_r, if on { thumb_on } else { thumb_off });
}

pub fn draw_text(
    hdc: HDC,
    text: &str,
    mut r: RECT,
    color: COLORREF,
    font: HFONT,
    format: u32,
) -> i32 {
    let w = wide(text);
    unsafe {
        let old_font = SelectObject(hdc, font as HGDIOBJ);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let height = DrawTextW(hdc, w.as_ptr(), -1, &mut r, format | DT_NOPREFIX | DT_SINGLELINE);
        SelectObject(hdc, old_font);
        height
    }
}

pub fn draw_text_left_vcenter(
    hdc: HDC,
    text: &str,
    r: RECT,
    color: COLORREF,
    font: HFONT,
    ellipsis: bool,
) -> i32 {
    let mut flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE;
    if ellipsis {
        flags |= DT_END_ELLIPSIS;
    }
    draw_text(hdc, text, r, color, font, flags)
}

pub fn draw_text_right_vcenter(hdc: HDC, text: &str, r: RECT, color: COLORREF, font: HFONT) -> i32 {
    draw_text(
        hdc,
        text,
        r,
        color,
        font,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    )
}

pub fn draw_text_center(hdc: HDC, text: &str, r: RECT, color: COLORREF, font: HFONT) -> i32 {
    draw_text(
        hdc,
        text,
        r,
        color,
        font,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    )
}

pub fn font_title(scale: f32) -> HFONT {
    create_font("Segoe UI", (18.0 * scale).round() as i32, FW_SEMIBOLD)
}

pub fn font_heading(scale: f32) -> HFONT {
    create_font("Segoe UI", (13.5 * scale).round() as i32, FW_SEMIBOLD)
}

pub fn font_body(scale: f32) -> HFONT {
    create_font("Segoe UI", (12.5 * scale).round() as i32, FW_NORMAL)
}

pub fn font_body_semibold(scale: f32) -> HFONT {
    create_font("Segoe UI", (12.5 * scale).round() as i32, FW_SEMIBOLD)
}

pub fn font_small(scale: f32) -> HFONT {
    create_font("Segoe UI", (10.8 * scale).round() as i32, FW_NORMAL)
}

pub fn apply_popup_dwm(hwnd: HWND, dark: bool, border: COLORREF) {
    let corner: i32 = DWMWCP_ROUND;
    let dark_value: i32 = if dark { 1 } else { 0 };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            &border as *const COLORREF as *const c_void,
            std::mem::size_of::<COLORREF>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_value as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// Create an off-screen buffer for flicker-free GDI painting.
pub fn begin_buffered_paint(target: HDC, width: i32, height: i32) -> Option<(HDC, HBITMAP, HGDIOBJ)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(target, width, height);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap as HGDIOBJ);
        Some((dc, bitmap, old))
    }
}

pub fn end_buffered_paint(
    target: HDC,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
) {
    unsafe {
        BitBlt(target, 0, 0, width, height, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bitmap as HGDIOBJ);
        DeleteDC(dc);
    }
}
