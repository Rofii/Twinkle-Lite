//! Small Win32 and text helpers shared by the rest of the app.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::AdjustWindowRectEx;

pub const WM_APP: u32 = 0x8000;
pub const WM_TRAYICON: u32 = WM_APP + 1;
pub const WM_WORKER_EVENT: u32 = WM_APP + 2;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn module_instance() -> *mut c_void {
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

pub fn loword(value: usize) -> u32 {
    (value & 0xFFFF) as u32
}

pub fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

pub fn rect_contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn rect_width(r: &RECT) -> i32 {
    r.right - r.left
}

pub fn rect_height(r: &RECT) -> i32 {
    r.bottom - r.top
}

pub fn scale(value: i32, dpi: f32) -> i32 {
    (value as f32 * dpi / 96.0).round() as i32
}

pub fn dpi_for_window(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96.0
    } else {
        dpi as f32
    }
}

pub fn work_area() -> RECT {
    // Primary monitor work area (excludes the taskbar).
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        let hmon = MonitorFromWindow(null_mut(), MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            info.rcWork
        } else {
            rect(0, 0, 1280, 720)
        }
    }
}

pub fn outer_size(style: u32, ex_style: u32, client_w: i32, client_h: i32) -> (i32, i32) {
    let mut r = rect(0, 0, client_w, client_h);
    unsafe {
        AdjustWindowRectEx(&mut r, style, 0, ex_style);
    }
    (r.right - r.left, r.bottom - r.top)
}

pub fn center_on_work_area(work: &RECT, width: i32, height: i32) -> (i32, i32) {
    let x = work.left + (rect_width(work) - width) / 2;
    let y = work.top + (rect_height(work) - height) / 2;
    (x, y)
}

pub fn app_data_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(dir) => PathBuf::from(dir).join("Twinkle Lite"),
        None => PathBuf::from(".twinkle-lite"),
    }
}

