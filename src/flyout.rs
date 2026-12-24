//! Custom-drawn brightness and contrast panel that opens from the tray icon.

use std::ffi::c_void;
use std::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, HFONT, HDC, PAINTSTRUCT,
};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWLP_USERDATA, HTCLIENT, IDC_ARROW, IDC_HAND, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::{modal_active, with_modal, App, Display};
use crate::night_mode::{
    normalize_saved_kelvin, MAX_WARM_KELVIN, MIN_KELVIN, STEP_KELVIN,
};
use crate::theme::{
    self, apply_popup_dwm, create_font, draw_line, draw_text_left_vcenter,
    draw_text_right_vcenter, draw_toggle_switch, fill_circle, fill_rect, fill_round_rect, rgb,
    Palette,
};
use crate::win::{module_instance, primary_dpi, rect_contains, scale, wide, work_area};
use crate::worker::{Command, Source};

const FLYOUT_CLASS: &str = "TwinkleLite.Flyout";
const TIMER_DRAG_SEND: usize = 1;
const TIMER_PREVIEW_EXPIRE: usize = 2;
const WA_INACTIVE: u32 = 0;
const VK_ESCAPE: u32 = 0x1B;
const DRAG_SEND_MS: u32 = 80;
const PREVIEW_EXPIRE_MS: u32 = 1600;
const EMPTY_HEIGHT_LOGICAL: i32 = 122;
const HEADER_HEIGHT_LOGICAL: i32 = 46;
const NIGHT_SECTION_HEIGHT_LOGICAL: i32 = 76;
const FOOTER_HEIGHT_LOGICAL: i32 = 40;
const ROW_HEIGHT_LOGICAL: i32 = 74;
const MONITOR_TOP_NO_ALL_LOGICAL: i32 = 54;
const MONITOR_TOP_WITH_ALL_LOGICAL: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderMode {
    Brightness,
    Contrast,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HitTarget {
    TabBrightness,
    TabContrast,
    Gear,
    Refresh,
    All,
    Monitor(String),
    NightToggle,
    NightSlider,
}

#[derive(Clone, Debug)]
struct DragState {
    target: HitTarget,
    mode: SliderMode,
    value: u8,
    last_sent: Option<u8>,
}

#[derive(Clone, Debug)]
struct Preview {
    target: HitTarget,
    mode: SliderMode,
    value: u8,
}

struct FlyoutFonts {
    tab: HFONT,
    name: HFONT,
    sub: HFONT,
    value: HFONT,
    icon: HFONT,
    footer: HFONT,
}

pub struct FlyoutState {
    pub hwnd: HWND,
    pub dpi: f32,
    pub palette: Palette,
    pub dark: bool,
    pub mode: SliderMode,
    drag: Option<DragState>,
    night_dragging: bool,
    preview: Option<Preview>,
    /// Newest slider command sent, and newest one the worker finished.
    last_request: u64,
    finished_request: u64,
    hover: Option<HitTarget>,
    tracking_leave: bool,
    drag_timer: bool,
    preview_timer: bool,
    fonts: FlyoutFonts,
}

impl FlyoutState {
    fn new(hwnd: HWND, dpi: f32, dark: bool) -> Self {
        let s = dpi / 96.0;
        Self {
            hwnd,
            dpi,
            palette: Palette::for_mode(dark),
            dark,
            mode: SliderMode::Brightness,
            drag: None,
            night_dragging: false,
            preview: None,
            last_request: 0,
            finished_request: 0,
            hover: None,
            tracking_leave: false,
            drag_timer: false,
            preview_timer: false,
            fonts: FlyoutFonts {
                tab: create_font("Segoe UI", (12.8 * s).round() as i32, 600),
                name: create_font("Segoe UI", (12.8 * s).round() as i32, 600),
                sub: create_font("Segoe UI", (10.5 * s).round() as i32, 400),
                value: create_font("Segoe UI", (12.8 * s).round() as i32, 600),
                icon: create_font("Segoe MDL2 Assets", (12.5 * s).round() as i32, 400),
                footer: create_font("Segoe UI", (10.5 * s).round() as i32, 400),
            },
        }
    }

    pub fn cleanup(&mut self) {
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            if self.drag_timer {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(self.hwnd, TIMER_DRAG_SEND);
            }
            if self.preview_timer {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                    self.hwnd,
                    TIMER_PREVIEW_EXPIRE,
                );
            }
            self.drag_timer = false;
            self.preview_timer = false;
        }
        theme::delete_object(self.fonts.tab as _);
        theme::delete_object(self.fonts.name as _);
        theme::delete_object(self.fonts.sub as _);
        theme::delete_object(self.fonts.value as _);
        theme::delete_object(self.fonts.icon as _);
        theme::delete_object(self.fonts.footer as _);
    }
}

fn target_indices(app: &App, mode: SliderMode) -> Vec<usize> {
    match mode {
        SliderMode::Brightness => (0..app.displays.len()).collect(),
        SliderMode::Contrast => app
            .displays
            .iter()
            .enumerate()
            .filter(|(_, display)| display.contrast.is_some())
            .map(|(index, _)| index)
            .collect(),
    }
}

fn any_contrast(app: &App) -> bool {
    app.displays.iter().any(|display| display.contrast.is_some())
}

fn display_value(display: &Display, mode: SliderMode) -> u8 {
    match mode {
        SliderMode::Brightness => display.brightness,
        SliderMode::Contrast => display.contrast.unwrap_or(0),
    }
}

fn effective_value(
    app: &App,
    state: Option<&FlyoutState>,
    target: &HitTarget,
    mode: SliderMode,
    display_index: Option<usize>,
) -> u8 {
    if let Some(state) = state {
        if let Some(preview) = &state.preview {
            if preview.mode == mode && &preview.target == target {
                return preview.value;
            }
        }
    }
    match display_index {
        Some(index) => app
            .displays
            .get(index)
            .map(|display| display_value(display, mode))
            .unwrap_or(0),
        None => {
            let targets = target_indices(app, mode);
            let mut total = 0u32;
            let mut count = 0u32;
            for index in targets {
                if let Some(display) = app.displays.get(index) {
                    // For the "All displays" value, an individual preview also contributes.
                    let value = if let Some(state) = state {
                        if let Some(preview) = &state.preview {
                            if preview.mode == mode
                                && preview.target == HitTarget::Monitor(display.info.id.clone())
                            {
                                preview.value
                            } else {
                                display_value(display, mode)
                            }
                        } else {
                            display_value(display, mode)
                        }
                    } else {
                        display_value(display, mode)
                    };
                    total += value as u32;
                    count += 1;
                }
            }
            if count == 0 {
                0
            } else {
                (total as f64 / count as f64).round() as u8
            }
        }
    }
}

#[derive(Clone)]
struct SliderHit {
    hit: RECT,
    track_left: i32,
    track_right: i32,
    center_y: i32,
    target: HitTarget,
    value: u8,
}

struct MonitorHit {
    display_index: usize,
    slider: SliderHit,
}

enum EmptyState {
    Scanning,
    NoDisplays,
    NoContrast,
}

#[derive(Clone)]
struct NightSliderHit {
    hit: RECT,
    track_left: i32,
    track_right: i32,
    center_y: i32,
    kelvin: u16,
    active: bool,
}

struct Layout {
    tab_bright: RECT,
    tab_contrast: Option<RECT>,
    gear: RECT,
    separator_y: i32,
    content_top: i32,
    all: Option<SliderHit>,
    monitors: Vec<MonitorHit>,
    empty: Option<EmptyState>,
    night_sep_y: i32,
    night_toggle: RECT,
    night_slider: NightSliderHit,
    footer_sep_y: i32,
    refresh: Option<RECT>,
    target_count: usize,
}

fn compute_height(app: &App, mode: SliderMode, dpi: f32) -> i32 {
    let targets = target_indices(app, mode).len();
    if app.displays.is_empty() || targets == 0 {
        return scale(
            HEADER_HEIGHT_LOGICAL
                + EMPTY_HEIGHT_LOGICAL
                + NIGHT_SECTION_HEIGHT_LOGICAL
                + FOOTER_HEIGHT_LOGICAL,
            dpi,
        );
    }
    let monitors_top = if targets > 1 {
        MONITOR_TOP_WITH_ALL_LOGICAL
    } else {
        MONITOR_TOP_NO_ALL_LOGICAL
    };
    scale(
        monitors_top
            + ROW_HEIGHT_LOGICAL * targets as i32
            + NIGHT_SECTION_HEIGHT_LOGICAL
            + FOOTER_HEIGHT_LOGICAL,
        dpi,
    )
}

fn make_layout(
    app: &App,
    state: Option<&FlyoutState>,
    width: i32,
    height: i32,
    dpi: f32,
    mode: SliderMode,
) -> Layout {
    let margin = scale(22, dpi);
    let tab_y_top = scale(10, dpi);
    let tab_y_bottom = scale(38, dpi);
    let tab_bright = RECT {
        left: margin,
        top: tab_y_top,
        right: margin + scale(100, dpi),
        bottom: tab_y_bottom,
    };
    let has_contrast = any_contrast(app);
    let tab_contrast = if has_contrast {
        Some(RECT {
            left: tab_bright.right + scale(6, dpi),
            top: tab_y_top,
            right: tab_bright.right + scale(6 + 84, dpi),
            bottom: tab_y_bottom,
        })
    } else {
        None
    };
    let gear_size = scale(30, dpi);
    let gear = RECT {
        left: width - margin - gear_size,
        top: scale(9, dpi),
        right: width - margin,
        bottom: scale(9, dpi) + gear_size,
    };
    let separator_y = scale(HEADER_HEIGHT_LOGICAL, dpi);
    let content_top = separator_y;
    let targets = target_indices(app, mode);
    let empty = if app.displays.is_empty() {
        Some(if app.scanning {
            EmptyState::Scanning
        } else {
            EmptyState::NoDisplays
        })
    } else if targets.is_empty() {
        Some(EmptyState::NoContrast)
    } else {
        None
    };

    let footer_sep_y = height - scale(34, dpi);
    let night_sep_y = footer_sep_y - scale(NIGHT_SECTION_HEIGHT_LOGICAL, dpi);
    let track_left = margin + scale(7, dpi);
    let track_right = width - margin - scale(7, dpi);
    let night_toggle = RECT {
        left: width - margin - scale(38, dpi),
        top: night_sep_y + scale(13, dpi),
        right: width - margin,
        bottom: night_sep_y + scale(33, dpi),
    };
    let night_kelvin = app
        .night_mode
        .active_kelvin()
        .unwrap_or_else(|| normalize_saved_kelvin(app.config.night_mode_kelvin));
    let night_slider = NightSliderHit {
        hit: RECT {
            left: margin,
            top: night_sep_y + scale(36, dpi),
            right: width - margin,
            bottom: night_sep_y + scale(68, dpi),
        },
        track_left,
        track_right,
        center_y: night_sep_y + scale(52, dpi),
        kelvin: night_kelvin,
        active: app.night_mode.is_active(),
    };
    let refresh = Some(RECT {
        left: width - margin - scale(62, dpi),
        top: footer_sep_y + scale(2, dpi),
        right: width - margin,
        bottom: height - scale(2, dpi),
    });

    let mut layout = Layout {
        tab_bright,
        tab_contrast,
        gear,
        separator_y,
        content_top,
        all: None,
        monitors: Vec::new(),
        empty,
        night_sep_y,
        night_toggle,
        night_slider,
        footer_sep_y,
        refresh,
        target_count: targets.len(),
    };
    if layout.empty.is_some() {
        return layout;
    }

    let mut block_top = if targets.len() > 1 {
        let all_hit_rect = RECT {
            left: margin,
            top: scale(76, dpi),
            right: width - margin,
            bottom: scale(108, dpi),
        };
        layout.all = Some(SliderHit {
            hit: all_hit_rect,
            track_left,
            track_right,
            center_y: scale(92, dpi),
            target: HitTarget::All,
            value: effective_value(app, state, &HitTarget::All, mode, None),
        });
        scale(MONITOR_TOP_WITH_ALL_LOGICAL, dpi)
    } else {
        scale(MONITOR_TOP_NO_ALL_LOGICAL, dpi)
    };

    for index in targets {
        let Some(display) = app.displays.get(index) else {
            continue;
        };
        let target = HitTarget::Monitor(display.info.id.clone());
        let hit_rect = RECT {
            left: margin,
            top: block_top + scale(35, dpi),
            right: width - margin,
            bottom: block_top + scale(68, dpi),
        };
        layout.monitors.push(MonitorHit {
            display_index: index,
            slider: SliderHit {
                hit: hit_rect,
                track_left,
                track_right,
                center_y: block_top + scale(52, dpi),
                target: target.clone(),
                value: effective_value(app, state, &target, mode, Some(index)),
            },
        });
        block_top += scale(ROW_HEIGHT_LOGICAL, dpi);
    }
    layout
}

fn hit_test(app: &App, state: &FlyoutState, x: i32, y: i32) -> Option<HitTarget> {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(state.hwnd, &mut client);
    }
    let layout = make_layout(app, Some(state), client.right, client.bottom, state.dpi, state.mode);
    if rect_contains(&layout.gear, x, y) {
        return Some(HitTarget::Gear);
    }
    if rect_contains(&layout.tab_bright, x, y) {
        return Some(HitTarget::TabBrightness);
    }
    if let Some(tab) = &layout.tab_contrast {
        if rect_contains(tab, x, y) {
            return Some(HitTarget::TabContrast);
        }
    }
    if let Some(refresh) = &layout.refresh {
        if rect_contains(refresh, x, y) {
            return Some(HitTarget::Refresh);
        }
    }
    if rect_contains(&layout.night_toggle, x, y) {
        return Some(HitTarget::NightToggle);
    }
    if rect_contains(&layout.night_slider.hit, x, y) {
        return Some(HitTarget::NightSlider);
    }
    if let Some(all) = &layout.all {
        if rect_contains(&all.hit, x, y) {
            return Some(all.target.clone());
        }
    }
    for monitor in &layout.monitors {
        if rect_contains(&monitor.slider.hit, x, y) {
            return Some(monitor.slider.target.clone());
        }
    }
    None
}

fn value_from_x(x: i32, track_left: i32, track_right: i32) -> u8 {
    let span = (track_right - track_left).max(1);
    let frac = ((x - track_left) as f32 / span as f32).clamp(0.0, 1.0);
    (frac * 100.0).round() as u8
}

fn kelvin_from_x(x: i32, track_left: i32, track_right: i32) -> u16 {
    let span = (track_right - track_left).max(1);
    let frac = ((x - track_left) as f32 / span as f32).clamp(0.0, 1.0);
    let max_steps = (MAX_WARM_KELVIN - MIN_KELVIN) / STEP_KELVIN;
    let step = (frac * max_steps as f32).round() as u16;
    MIN_KELVIN + step.min(max_steps) * STEP_KELVIN
}

fn kelvin_fraction(kelvin: u16) -> f32 {
    let clamped = kelvin.clamp(MIN_KELVIN, MAX_WARM_KELVIN);
    (clamped - MIN_KELVIN) as f32 / (MAX_WARM_KELVIN - MIN_KELVIN) as f32
}

fn send_target_value(app: &mut App, target: &HitTarget, mode: SliderMode, pct: u8) {
    let ids: Vec<String> = match target {
        HitTarget::All => target_indices(app, mode)
            .into_iter()
            .filter_map(|index| app.displays.get(index).map(|d| d.info.id.clone()))
            .collect(),
        HitTarget::Monitor(id) => {
            let supported = app.displays.iter().any(|display| {
                display.info.id == *id
                    && (mode == SliderMode::Brightness || display.contrast.is_some())
            });
            if supported {
                vec![id.clone()]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    if ids.is_empty() {
        return;
    }
    let request = app.next_ui_request();
    if let Some(state) = app.flyout.as_mut() {
        state.last_request = request;
    }
    let source = Source::Ui(request);
    let command = match mode {
        SliderMode::Brightness => Command::SetBrightness {
            ids,
            pct,
            source,
            response: None,
        },
        SliderMode::Contrast => Command::SetContrast {
            ids,
            pct,
            source,
            response: None,
        },
    };
    app.send_command(command);
}

pub fn register_class() {
    let class = wide(FLYOUT_CLASS);
    let cursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0002 | 0x0001, // CS_HREDRAW | CS_VREDRAW
        lpfnWndProc: Some(flyout_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: std::ptr::null_mut(),
        hCursor: cursor,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub fn show_flyout(app: &mut App) {
    if app.flyout.is_some() {
        return;
    }
    let dpi = primary_dpi();
    let dark = app.dark;
    let palette = Palette::for_mode(dark);
    let width = scale(376, dpi);
    let height = compute_height(app, SliderMode::Brightness, dpi);
    let work = work_area();
    let x = work.right - width - scale(12, dpi);
    let y = work.bottom - height - scale(12, dpi);
    let class = wide(FLYOUT_CLASS);
    let title = wide("Twinkle Lite Brightness");
    let app_ptr = app as *mut App as *const c_void;
    let hwnd = with_modal(|| unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x.max(work.left + scale(8, dpi)),
            y.max(work.top + scale(8, dpi)),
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
    apply_popup_dwm(hwnd, dark, palette.separator);
    app.flyout = Some(FlyoutState::new(hwnd, dpi, dark));
    with_modal(|| unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    });
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

pub fn close_flyout(app: &mut App) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    if let Some(mut state) = app.flyout.take() {
        state.cleanup();
        with_modal(|| unsafe {
            DestroyWindow(hwnd);
        });
    }
    app.trim_working_set_soon();
}

pub fn destroy_state(mut state: FlyoutState) {
    let hwnd = state.hwnd;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    state.cleanup();
    with_modal(|| unsafe {
        DestroyWindow(hwnd);
    });
}

pub fn on_data_changed(app: &mut App) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    let hwnd = state.hwnd;
    let dpi = state.dpi;
    let mode = state.mode;
    let has_contrast = any_contrast(app);
    let drag_info = state.drag.as_ref().map(|d| (d.target.clone(), d.mode));
    let needs_switch = mode == SliderMode::Contrast && !has_contrast;
    let drag_invalid = match &drag_info {
        Some((HitTarget::Monitor(id), drag_mode)) => !app.displays.iter().any(|d| {
            d.info.id == *id && (*drag_mode == SliderMode::Brightness || d.contrast.is_some())
        }),
        Some((HitTarget::All, drag_mode)) => target_indices(app, *drag_mode).is_empty(),
        Some(_) => true,
        None => false,
    };
    if needs_switch || drag_invalid {
        let mut release_capture = false;
        if let Some(state) = app.flyout.as_mut() {
            if needs_switch {
                state.mode = SliderMode::Brightness;
                state.preview = None;
                if state.drag.take().is_some() {
                    release_capture = true;
                }
            } else if drag_invalid {
                state.drag = None;
                state.preview = None;
                release_capture = true;
            }
        }
        if release_capture {
            with_modal(|| unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            });
        }
    }
    let mode = app
        .flyout
        .as_ref()
        .map(|state| state.mode)
        .unwrap_or(SliderMode::Brightness);
    let height = compute_height(app, mode, dpi);
    let width = scale(376, dpi);
    let work = work_area();
    let x = (work.right - width - scale(12, dpi)).max(work.left + scale(8, dpi));
    let y = (work.bottom - height - scale(12, dpi)).max(work.top + scale(8, dpi));
    with_modal(|| unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
    });
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

pub fn on_worker_done(app: &mut App, source: Source) {
    let Some(state) = app.flyout.as_mut() else {
        return;
    };
    if let Source::Ui(request) = source {
        state.finished_request = state.finished_request.max(request);
    }
    // Keep the preview until the newest slider value has been applied.
    if state.drag.is_none() && state.finished_request >= state.last_request {
        state.preview = None;
        if state.preview_timer {
            state.preview_timer = false;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                    state.hwnd,
                    TIMER_PREVIEW_EXPIRE,
                );
            }
        }
    }
    unsafe {
        InvalidateRect(state.hwnd, std::ptr::null(), 0);
    }
}

pub fn on_theme_changed(app: &mut App) {
    let dark = app.dark;
    let Some(state) = app.flyout.as_mut() else {
        return;
    };
    state.dark = dark;
    state.palette = Palette::for_mode(dark);
    apply_popup_dwm(state.hwnd, dark, state.palette.separator);
    unsafe {
        InvalidateRect(state.hwnd, std::ptr::null(), 0);
    }
}

pub fn on_night_mode_changed(app: &mut App) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    unsafe {
        InvalidateRect(state.hwnd, std::ptr::null(), 0);
    }
}

fn begin_drag(app: &mut App, hwnd: HWND, target: HitTarget, mode: SliderMode, value: u8) {
    {
        let Some(state) = app.flyout.as_mut() else {
            return;
        };
        state.drag = Some(DragState {
            target: target.clone(),
            mode,
            value,
            last_sent: Some(value),
        });
        state.preview = Some(Preview {
            target: target.clone(),
            mode,
            value,
        });
        if state.preview_timer {
            state.preview_timer = false;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                    state.hwnd,
                    TIMER_PREVIEW_EXPIRE,
                );
            }
        }
    }
    with_modal(|| unsafe {
        SetCapture(hwnd);
    });
    send_target_value(app, &target, mode, value);
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn update_drag(app: &mut App, hwnd: HWND, x: i32) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    let Some(drag) = state.drag.as_ref() else {
        return;
    };
    let target = drag.target.clone();
    let mode = drag.mode;
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    let layout = make_layout(app, Some(state), client.right, client.bottom, state.dpi, mode);
    let slider = if let Some(all) = &layout.all {
        if all.target == target {
            Some(all.clone())
        } else {
            layout
                .monitors
                .iter()
                .find(|m| m.slider.target == target)
                .map(|m| m.slider.clone())
        }
    } else {
        layout
            .monitors
            .iter()
            .find(|m| m.slider.target == target)
            .map(|m| m.slider.clone())
    };
    let Some(slider) = slider else {
        return;
    };
    let value = value_from_x(x, slider.track_left, slider.track_right);
    let mut changed = false;
    let mut schedule_send = false;
    {
        let Some(state) = app.flyout.as_mut() else {
            return;
        };
        if let Some(drag) = state.drag.as_mut() {
            if drag.value != value {
                drag.value = value;
                changed = true;
            }
            if drag.last_sent != Some(value) {
                schedule_send = true;
            }
        }
        if let Some(preview) = state.preview.as_mut() {
            if preview.value != value {
                preview.value = value;
                changed = true;
            }
        }
        // Restarting a running timer would postpone the send until the mouse stops.
        if schedule_send && !state.drag_timer {
            state.drag_timer = true;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                    hwnd,
                    TIMER_DRAG_SEND,
                    DRAG_SEND_MS,
                    None,
                );
            }
        }
    }
    if changed {
        unsafe {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }
}

fn finish_drag(app: &mut App, hwnd: HWND) {
    let Some(state) = app.flyout.as_mut() else {
        return;
    };
    let Some(drag) = state.drag.take() else {
        return;
    };
    if state.drag_timer {
        state.drag_timer = false;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_DRAG_SEND);
        }
    }
    with_modal(|| unsafe {
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
    });
    if drag.last_sent != Some(drag.value) {
        send_target_value(app, &drag.target, drag.mode, drag.value);
    }
    if let Some(state) = app.flyout.as_mut() {
        if state.finished_request >= state.last_request {
            state.preview = None;
        } else if !state.preview_timer {
            state.preview_timer = true;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                    hwnd,
                    TIMER_PREVIEW_EXPIRE,
                    PREVIEW_EXPIRE_MS,
                    None,
                );
            }
        }
    }
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn switch_mode(app: &mut App, mode: SliderMode) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    if state.mode == mode {
        return;
    }
    if mode == SliderMode::Contrast && !any_contrast(app) {
        return;
    }
    if let Some(state) = app.flyout.as_mut() {
        state.mode = mode;
        state.preview = None;
        state.drag = None;
        let hwnd = state.hwnd;
        if state.preview_timer {
            state.preview_timer = false;
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_PREVIEW_EXPIRE);
            }
        }
    }
    on_data_changed(app);
}

fn draw_slider_bar(
    hdc: HDC,
    palette: &Palette,
    track_left: i32,
    track_right: i32,
    center_y: i32,
    frac: f32,
    fill_color: windows_sys::Win32::Foundation::COLORREF,
    thumb_center: windows_sys::Win32::Foundation::COLORREF,
    hovered: bool,
    dragging: bool,
    dpi: f32,
) {
    let s = dpi / 96.0;
    let track_h = scale(6, dpi).max(2);
    let track_r = track_h / 2;
    let left = track_left;
    let right = track_right;
    let cy = center_y;
    let clamped = frac.clamp(0.0, 1.0);
    let track_rect = RECT {
        left,
        top: cy - track_h / 2,
        right,
        bottom: cy + track_h / 2,
    };
    fill_round_rect(hdc, track_rect, track_r, palette.track);
    let span = (right - left).max(1);
    let fill_w = (span as f32 * clamped).round() as i32;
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
    let cx = (left + (span as f32 * clamped).round() as i32).clamp(left, right);
    let radius = if hovered || dragging {
        (8.0 * s).round() as i32
    } else {
        (7.0 * s).round() as i32
    };
    fill_circle(hdc, cx, cy, radius + (2.0 * s).round() as i32, palette.bg);
    fill_circle(hdc, cx, cy, radius, fill_color);
    fill_circle(
        hdc,
        cx,
        cy,
        (radius as f32 * 0.56).round() as i32,
        thumb_center,
    );
}

fn draw_slider(
    hdc: HDC,
    palette: &Palette,
    slider: &SliderHit,
    hovered: bool,
    dragging: bool,
    dpi: f32,
) {
    draw_slider_bar(
        hdc,
        palette,
        slider.track_left,
        slider.track_right,
        slider.center_y,
        slider.value.min(100) as f32 / 100.0,
        palette.accent,
        rgb(255, 255, 255),
        hovered,
        dragging,
        dpi,
    );
}

fn draw(app: &App, state: &FlyoutState, hdc: HDC) {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(state.hwnd, &mut client);
    }
    let w = client.right;
    let h = client.bottom;
    let palette = &state.palette;
    let dpi = state.dpi;
    let layout = make_layout(app, Some(state), w, h, dpi, state.mode);

    // Window background.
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

    // Header tabs.
    let paint_tab = |rect: &RECT, label: &str, selected: bool, hovered: bool| {
        if selected {
            fill_round_rect(hdc, *rect, scale(8, dpi), palette.accent);
            theme::draw_text_center(
                hdc,
                label,
                *rect,
                rgb(26, 26, 26),
                state.fonts.tab,
            );
        } else {
            if hovered {
                fill_round_rect(hdc, *rect, scale(8, dpi), palette.bg_alt);
            }
            theme::draw_text_center(
                hdc,
                label,
                *rect,
                if hovered { palette.text } else { palette.muted },
                state.fonts.tab,
            );
        }
    };
    paint_tab(
        &layout.tab_bright,
        "Brightness",
        state.mode == SliderMode::Brightness,
        state.hover == Some(HitTarget::TabBrightness),
    );
    if let Some(tab) = &layout.tab_contrast {
        paint_tab(
            tab,
            "Contrast",
            state.mode == SliderMode::Contrast,
            state.hover == Some(HitTarget::TabContrast),
        );
    }
    if state.hover == Some(HitTarget::Gear) {
        fill_round_rect(hdc, layout.gear, scale(8, dpi), palette.bg_alt);
    }
    theme::draw_text_center(
        hdc,
        "\u{E713}",
        layout.gear,
        if state.hover == Some(HitTarget::Gear) {
            palette.text
        } else {
            palette.muted
        },
        state.fonts.icon,
    );
    draw_line(
        hdc,
        scale(22, dpi),
        layout.separator_y,
        w - scale(22, dpi),
        layout.separator_y,
        palette.separator,
    );

    // Empty states.
    if let Some(empty) = &layout.empty {
        let (title, subtitle) = match empty {
            EmptyState::Scanning => ("Scanning displays...", "Reading DDC/CI brightness and contrast."),
            EmptyState::NoDisplays => (
                "No DDC/CI displays found",
                "Turn on DDC/CI in the monitor menu, then refresh.",
            ),
            EmptyState::NoContrast => (
                "No contrast controls found",
                "Try the Brightness tab.",
            ),
        };
        let content_h = layout.night_sep_y - layout.content_top;
        let mid = layout.content_top + content_h / 2;
        let title_rect = RECT {
            left: scale(28, dpi),
            top: mid - scale(26, dpi),
            right: w - scale(28, dpi),
            bottom: mid + scale(2, dpi),
        };
        let sub_rect = RECT {
            left: scale(28, dpi),
            top: mid + scale(6, dpi),
            right: w - scale(28, dpi),
            bottom: mid + scale(28, dpi),
        };
        theme::draw_text_center(hdc, title, title_rect, palette.text, state.fonts.name);
        theme::draw_text_center(hdc, subtitle, sub_rect, palette.muted, state.fonts.sub);
    }

    // All displays row.
    if let Some(all) = &layout.all {
        let margin = scale(22, dpi);
        let label_rect = RECT {
            left: margin,
            top: scale(54, dpi),
            right: w - margin - scale(60, dpi),
            bottom: scale(74, dpi),
        };
        draw_text_left_vcenter(
            hdc,
            "All displays",
            label_rect,
            palette.text,
            state.fonts.name,
            true,
        );
        let value_rect = RECT {
            left: w - margin - scale(64, dpi),
            top: scale(54, dpi),
            right: w - margin,
            bottom: scale(74, dpi),
        };
        draw_text_right_vcenter(
            hdc,
            &format!("{}%", all.value),
            value_rect,
            palette.text,
            state.fonts.value,
        );
        draw_slider(
            hdc,
            palette,
            all,
            state.hover == Some(HitTarget::All),
            state
                .drag
                .as_ref()
                .map(|d| d.target == HitTarget::All)
                .unwrap_or(false),
            dpi,
        );
        draw_line(
            hdc,
            margin,
            scale(116, dpi),
            w - margin,
            scale(116, dpi),
            palette.separator,
        );
    }

    // Display rows.
    let margin = scale(22, dpi);
    for monitor in &layout.monitors {
        let Some(display) = app.displays.get(monitor.display_index) else {
            continue;
        };
        let top = monitor.slider.center_y - scale(52, dpi);
        let custom_name = app
            .config
            .displays
            .get(&display.info.id)
            .and_then(|pref| pref.name.clone());
        let name = custom_name.unwrap_or_else(|| display.info.title().to_string());
        let name_rect = RECT {
            left: margin,
            top,
            right: w - margin - scale(62, dpi),
            bottom: top + scale(21, dpi),
        };
        draw_text_left_vcenter(
            hdc,
            &name,
            name_rect,
            palette.text,
            state.fonts.name,
            true,
        );
        let value_rect = RECT {
            left: w - margin - scale(64, dpi),
            top,
            right: w - margin,
            bottom: top + scale(21, dpi),
        };
        draw_text_right_vcenter(
            hdc,
            &format!("{}%", monitor.slider.value),
            value_rect,
            palette.text,
            state.fonts.value,
        );
        let subtitle = format!(
            "{}  ·  {}×{}",
            display.info.short_device(),
            display.info.width,
            display.info.height
        );
        let sub_rect = RECT {
            left: margin,
            top: top + scale(20, dpi),
            right: w - margin,
            bottom: top + scale(37, dpi),
        };
        draw_text_left_vcenter(
            hdc,
            &subtitle,
            sub_rect,
            palette.muted,
            state.fonts.sub,
            true,
        );
        let target = &monitor.slider.target;
        let hovered = state.hover.as_ref() == Some(target);
        let dragging = state
            .drag
            .as_ref()
            .map(|d| &d.target == target)
            .unwrap_or(false);
        draw_slider(hdc, palette, &monitor.slider, hovered, dragging, dpi);
    }

    // Night mode section (always available regardless of Brightness/Contrast tab).
    draw_line(
        hdc,
        margin,
        layout.night_sep_y,
        w - margin,
        layout.night_sep_y,
        palette.separator,
    );
    let night_label_rect = RECT {
        left: margin,
        top: layout.night_sep_y + scale(11, dpi),
        right: layout.night_toggle.left - scale(108, dpi),
        bottom: layout.night_sep_y + scale(35, dpi),
    };
    draw_text_left_vcenter(
        hdc,
        "Night mode",
        night_label_rect,
        palette.text,
        state.fonts.name,
        true,
    );
    let night_value_rect = RECT {
        left: night_label_rect.right + scale(4, dpi),
        top: layout.night_sep_y + scale(11, dpi),
        right: layout.night_toggle.left - scale(10, dpi),
        bottom: layout.night_sep_y + scale(35, dpi),
    };
    let (night_value_text, night_value_color, night_value_font) =
        if app.night_mode.has_restore_error() {
            (
                "Restore failed".to_string(),
                palette.danger,
                state.fonts.value,
            )
        } else if app.night_mode.settings_error().is_some() && !layout.night_slider.active {
            (
                "Filter conflict".to_string(),
                palette.danger,
                state.fonts.sub,
            )
        } else if layout.night_slider.active {
            (
                format!("{} K", layout.night_slider.kelvin),
                palette.accent_text,
                state.fonts.value,
            )
        } else {
            (
                format!("Off · {} K", layout.night_slider.kelvin),
                palette.muted,
                state.fonts.sub,
            )
        };
    draw_text_right_vcenter(
        hdc,
        &night_value_text,
        night_value_rect,
        night_value_color,
        night_value_font,
    );
    draw_toggle_switch(
        hdc,
        layout.night_toggle,
        layout.night_slider.active,
        state.hover == Some(HitTarget::NightToggle),
        palette.accent,
        palette.bg_alt,
        palette.muted,
        rgb(26, 26, 26),
        palette.muted,
    );
    let night_hovered = state.hover == Some(HitTarget::NightSlider);
    let night_fill = if layout.night_slider.active || night_hovered || state.night_dragging {
        palette.accent
    } else {
        palette.muted
    };
    let night_thumb_center = if layout.night_slider.active || night_hovered || state.night_dragging {
        rgb(255, 255, 255)
    } else {
        palette.bg_alt
    };
    draw_slider_bar(
        hdc,
        palette,
        layout.night_slider.track_left,
        layout.night_slider.track_right,
        layout.night_slider.center_y,
        kelvin_fraction(layout.night_slider.kelvin),
        night_fill,
        night_thumb_center,
        night_hovered,
        state.night_dragging,
        dpi,
    );

    // Footer.
    draw_line(
        hdc,
        margin,
        layout.footer_sep_y,
        w - margin,
        layout.footer_sep_y,
        palette.separator,
    );
    let footer_rect = RECT {
        left: margin,
        top: layout.footer_sep_y,
        right: w - margin - scale(66, dpi),
        bottom: h,
    };
    let footer_text = if app.scanning && !app.displays.is_empty() {
        "Scanning displays...".to_string()
    } else {
        let n = layout.target_count;
        format!("{} display{}  ·  DDC/CI", n, if n == 1 { "" } else { "s" })
    };
    draw_text_left_vcenter(
        hdc,
        &footer_text,
        footer_rect,
        palette.muted,
        state.fonts.footer,
        true,
    );
    if let Some(refresh) = layout.refresh {
        let hovered = state.hover == Some(HitTarget::Refresh);
        if hovered {
            let bg = RECT {
                left: refresh.left - scale(6, dpi),
                top: refresh.top + scale(1, dpi),
                right: refresh.right + scale(6, dpi),
                bottom: refresh.bottom - scale(1, dpi),
            };
            fill_round_rect(hdc, bg, scale(6, dpi), palette.bg_alt);
        }
        theme::draw_text_center(
            hdc,
            "Refresh",
            refresh,
            palette.accent_text,
            state.fonts.footer,
        );
    }
}

fn draw_for_window(app: &App, hwnd: HWND, hdc: HDC) {
    let Some(state) = app.flyout.as_ref() else {
        return;
    };
    if state.hwnd != hwnd {
        return;
    }
    draw(app, state, hdc);
}

pub unsafe extern "system" fn flyout_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
                if let Some(state) = app.flyout.as_ref() {
                    if state.hwnd == hwnd {
                        if let Some(mut state) = app.flyout.take() {
                            state.cleanup();
                        }
                    }
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            return windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
                hwnd, msg, wparam, lparam,
            );
        }
        if modal_active() {
            return windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
                hwnd, msg, wparam, lparam,
            );
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if ptr.is_null() {
            return windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
                hwnd, msg, wparam, lparam,
            );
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
                    draw_for_window(app, hwnd, back_dc);
                    theme::end_buffered_paint(hdc, back_dc, bitmap, old, client.right, client.bottom);
                } else {
                    draw_for_window(app, hwnd, hdc);
                }
                EndPaint(hwnd, &ps);
                0
            }
            WM_SETCURSOR => {
                let hit = if (lparam as u32 & 0xFFFF) == HTCLIENT {
                    let mut point = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut point);
                    ScreenToClient(hwnd, &mut point);
                    app.flyout
                        .as_ref()
                        .and_then(|state| hit_test(app, state, point.x, point.y))
                        .is_some()
                } else {
                    false
                };
                let cursor_name = if hit { IDC_HAND } else { IDC_ARROW };
                let cursor = LoadCursorW(std::ptr::null_mut(), cursor_name);
                SetCursor(cursor);
                1
            }
            WM_MOUSEMOVE => {
                let x = (lparam as i32) & 0xFFFF;
                let x = if x >= 0x8000 { x - 0x10000 } else { x };
                let y = ((lparam as i32) >> 16) & 0xFFFF;
                let y = if y >= 0x8000 { y - 0x10000 } else { y };
                let night_dragging = app
                    .flyout
                    .as_ref()
                    .map(|state| state.night_dragging)
                    .unwrap_or(false);
                if night_dragging {
                    let kelvin = {
                        let Some(state) = app.flyout.as_ref() else {
                            return 0;
                        };
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(hwnd, &mut client);
                        let layout = make_layout(
                            app,
                            Some(state),
                            client.right,
                            client.bottom,
                            state.dpi,
                            state.mode,
                        );
                        kelvin_from_x(
                            x,
                            layout.night_slider.track_left,
                            layout.night_slider.track_right,
                        )
                    };
                    app.set_night_mode_kelvin(kelvin, true);
                    return 0;
                }
                let dragging = app
                    .flyout
                    .as_ref()
                    .and_then(|state| state.drag.as_ref())
                    .is_some();
                if dragging {
                    update_drag(app, hwnd, x);
                } else {
                    let mut invalidate = false;
                    let mut start_tracking = false;
                    let hit = app
                        .flyout
                        .as_ref()
                        .and_then(|state| hit_test(app, state, x, y));
                    {
                        let Some(state) = app.flyout.as_mut() else {
                            return 0;
                        };
                        if state.hover != hit {
                            state.hover = hit;
                            invalidate = true;
                        }
                        if !state.tracking_leave {
                            start_tracking = true;
                        }
                    }
                    if start_tracking {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme) != 0 {
                            if let Some(state) = app.flyout.as_mut() {
                                state.tracking_leave = true;
                            }
                        }
                    }
                    if invalidate {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_MOUSELEAVE => {
                if let Some(state) = app.flyout.as_mut() {
                    state.tracking_leave = false;
                    if state.hover.take().is_some() {
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (lparam as i32) & 0xFFFF;
                let x = if x >= 0x8000 { x - 0x10000 } else { x };
                let y = ((lparam as i32) >> 16) & 0xFFFF;
                let y = if y >= 0x8000 { y - 0x10000 } else { y };
                let target = {
                    let Some(state) = app.flyout.as_ref() else {
                        return 0;
                    };
                    hit_test(app, state, x, y)
                };
                let Some(target) = target else {
                    return 0;
                };
                match target {
                    HitTarget::Gear => {
                        app.open_settings();
                        return 0;
                    }
                    HitTarget::Refresh => {
                        app.request_scan();
                        return 0;
                    }
                    HitTarget::TabBrightness => {
                        switch_mode(app, SliderMode::Brightness);
                        return 0;
                    }
                    HitTarget::TabContrast => {
                        switch_mode(app, SliderMode::Contrast);
                        return 0;
                    }
                    HitTarget::NightToggle => {
                        app.toggle_night_mode(false);
                        return 0;
                    }
                    HitTarget::NightSlider => {
                        let kelvin = {
                            let Some(state) = app.flyout.as_ref() else {
                                return 0;
                            };
                            let mut client: RECT = std::mem::zeroed();
                            GetClientRect(hwnd, &mut client);
                            let layout = make_layout(
                                app,
                                Some(state),
                                client.right,
                                client.bottom,
                                state.dpi,
                                state.mode,
                            );
                            kelvin_from_x(
                                x,
                                layout.night_slider.track_left,
                                layout.night_slider.track_right,
                            )
                        };
                        if let Some(state) = app.flyout.as_mut() {
                            state.night_dragging = true;
                        }
                        with_modal(|| {
                            SetCapture(hwnd);
                        });
                        app.set_night_mode_kelvin(kelvin, true);
                        return 0;
                    }
                    HitTarget::All | HitTarget::Monitor(_) => {
                        let slider_info = {
                            let Some(state) = app.flyout.as_ref() else {
                                return 0;
                            };
                            let mut client: RECT = std::mem::zeroed();
                            GetClientRect(hwnd, &mut client);
                            let layout = make_layout(
                                app,
                                Some(state),
                                client.right,
                                client.bottom,
                                state.dpi,
                                state.mode,
                            );
                            let mode = state.mode;
                            let slider = if let Some(all) = &layout.all {
                                if all.target == target {
                                    Some(all.clone())
                                } else {
                                    layout
                                        .monitors
                                        .iter()
                                        .find(|m| m.slider.target == target)
                                        .map(|m| m.slider.clone())
                                }
                            } else {
                                layout
                                    .monitors
                                    .iter()
                                    .find(|m| m.slider.target == target)
                                    .map(|m| m.slider.clone())
                            };
                            slider.map(|slider| (slider, mode))
                        };
                        if let Some((slider, mode)) = slider_info {
                            let value = value_from_x(x, slider.track_left, slider.track_right);
                            begin_drag(app, hwnd, target, mode, value);
                        }
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if let Some(state) = app.flyout.as_mut() {
                    if state.night_dragging {
                        state.night_dragging = false;
                        with_modal(|| {
                            if GetCapture() == hwnd {
                                ReleaseCapture();
                            }
                        });
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        return 0;
                    }
                }
                finish_drag(app, hwnd);
                0
            }
            WM_CAPTURECHANGED => {
                if let Some(state) = app.flyout.as_mut() {
                    if state.night_dragging {
                        state.night_dragging = false;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        return 0;
                    }
                }
                finish_drag(app, hwnd);
                0
            }
            WM_ACTIVATE => {
                let activated = (wparam as u32) & 0xFFFF;
                if activated == WA_INACTIVE && !modal_active() {
                    app.on_flyout_deactivated();
                    close_flyout(app);
                }
                0
            }
            WM_KEYDOWN => {
                if wparam as u32 == VK_ESCAPE {
                    close_flyout(app);
                }
                0
            }
            WM_CLOSE => {
                close_flyout(app);
                0
            }
            WM_TIMER => {
                if wparam == TIMER_DRAG_SEND {
                    let send = {
                        let Some(state) = app.flyout.as_mut() else {
                            return 0;
                        };
                        if !state.drag_timer {
                            return 0;
                        }
                        state.drag_timer = false;
                        windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_DRAG_SEND);
                        match state.drag.as_mut() {
                            Some(drag) if drag.last_sent != Some(drag.value) => {
                                drag.last_sent = Some(drag.value);
                                Some((drag.target.clone(), drag.mode, drag.value))
                            }
                            _ => None,
                        }
                    };
                    if let Some((target, mode, value)) = send {
                        send_target_value(app, &target, mode, value);
                    }
                } else if wparam == TIMER_PREVIEW_EXPIRE {
                    if let Some(state) = app.flyout.as_mut() {
                        if !state.preview_timer {
                            return 0;
                        }
                        state.preview_timer = false;
                        windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(
                            hwnd,
                            TIMER_PREVIEW_EXPIRE,
                        );
                        if state.drag.is_none() {
                            state.preview = None;
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                }
                0
            }
            _ => windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW(
                hwnd, msg, wparam, lparam,
            ),
        }
    }
}
