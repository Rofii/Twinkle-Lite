//! Small Win32 and text helpers shared by the rest of the app.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
};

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

fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromWindow(null_mut(), MONITOR_DEFAULTTOPRIMARY) }
}

/// Current DPI of the primary monitor, where every window opens. Unlike
/// `GetDpiForSystem` this follows scale changes made while the app runs.
pub fn primary_dpi() -> f32 {
    let (mut x, mut y) = (0u32, 0u32);
    let status =
        unsafe { GetDpiForMonitor(primary_monitor(), MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    if status != 0 || x == 0 {
        96.0
    } else {
        x as f32
    }
}

/// Primary monitor work area (excludes the taskbar).
pub fn work_area() -> RECT {
    monitor_work_area(primary_monitor())
}

/// Work area of the monitor that contains most of `r`.
pub fn work_area_for_rect(r: &RECT) -> RECT {
    monitor_work_area(unsafe { MonitorFromRect(r, MONITOR_DEFAULTTONEAREST) })
}

fn monitor_work_area(hmon: HMONITOR) -> RECT {
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            info.rcWork
        } else {
            rect(0, 0, 1280, 720)
        }
    }
}

/// Window size for a client size. `dpi` is the monitor DPI used for the frame.
pub fn outer_size(style: u32, client_w: i32, client_h: i32, dpi: f32) -> (i32, i32) {
    let mut r = rect(0, 0, client_w, client_h);
    unsafe {
        AdjustWindowRectExForDpi(&mut r, style, 0, 0, dpi as u32);
    }
    (r.right - r.left, r.bottom - r.top)
}

pub fn center_on_work_area(work: &RECT, width: i32, height: i32) -> (i32, i32) {
    let x = work.left + (rect_width(work) - width) / 2;
    let y = work.top + (rect_height(work) - height) / 2;
    // Never place the title bar outside the work area.
    (x.max(work.left), y.max(work.top))
}

pub fn app_data_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(dir) => PathBuf::from(dir).join("Twinkle Lite"),
        None => PathBuf::from(".twinkle-lite"),
    }
}

