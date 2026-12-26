//! Host window, tray icon, hotkeys, CLI handling and the application state.

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
    GetWindowLongPtrW, KillTimer, MessageBoxW, PostMessageW, PostQuitMessage, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, TrackPopupMenuEx, GWLP_USERDATA,
};

use crate::cli::{self, CliOp, Parsed, Selector};
use crate::config::{autostart, HotkeyAction, Settings};
use crate::flyout;
use crate::monitor::MonitorInfo;
use crate::night_mode::{
    format_overlay_active, normalize_saved_kelvin, ActionOutcome, NightModeController,
    OVERLAY_OFF_TEXT,
};
use crate::overlay;
use crate::settings_ui;
use crate::theme::is_dark_mode;
use crate::win::{loword, wide, WM_TRAYICON, WM_WORKER_EVENT};
use crate::worker::{CliReply, Command, Event, Source, ValueUpdate};

// Local message and command constants (kept explicit so old and new SDK headers agree).
const WM_NCCREATE: u32 = 0x0081;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_TIMER: u32 = 0x0113;
const WM_HOTKEY: u32 = 0x0312;
const WM_COPYDATA: u32 = 0x004A;
const WM_NULL: u32 = 0x0000;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_POWERBROADCAST: u32 = 0x0218;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_ENDSESSION: u32 = 0x0016;
const ENDSESSION_CLOSEAPP: usize = 0x0000_0001;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MONITORPOWER: WPARAM = 0xF170;
const MONITOR_POWER_OFF: LPARAM = 2;

const PBT_APMRESUMESUSPEND: usize = 0x0007;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;

const TIMER_SAVE: usize = 101;
const TIMER_TRIM: usize = 102;
const TIMER_RESCAN: usize = 103;
const TIMER_MONITORS_OFF: usize = 104;

/// One-shot delays for repeating an automatic scan in which an active display
/// did not answer, for example while it is still waking up.
const SCAN_RETRY_DELAYS_MS: [u32; 3] = [1000, 2000, 4000];

const MF_STRING: u32 = 0x0000;
const MF_SEPARATOR: u32 = 0x0800;
const MF_CHECKED: u32 = 0x0008;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_RIGHTBUTTON: u32 = 0x0002;

const MB_OK: u32 = 0x0000;
const MB_ICONWARNING: u32 = 0x0030;

const IDM_SHOW: usize = 100;
const IDM_SETTINGS: usize = 101;
const IDM_REFRESH: usize = 102;
const IDM_AUTOSTART: usize = 103;
const IDM_EXIT: usize = 104;
const IDM_MONITORS_OFF: usize = 105;
const IDM_NIGHT_MODE: usize = 106;

const TRAY_ICON_ID: u32 = 1;
const NIN_KEYSELECT: u32 = 0x0401;

thread_local! {
    static MODAL_DEPTH: Cell<u32> = const { Cell::new(0) };
}

pub fn modal_active() -> bool {
    MODAL_DEPTH.with(|depth| depth.get() > 0)
}

fn valid_reply_path(path: &Path) -> bool {
    if path.parent() != Some(std::env::temp_dir().as_path()) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with("twinkle-lite-") && name.ends_with(".reply")
}

pub fn with_modal<T>(f: impl FnOnce() -> T) -> T {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            MODAL_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
    MODAL_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let _guard = Guard;
    f()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyStatus {
    Active,
    Disabled,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Display {
    pub info: MonitorInfo,
    pub brightness: u8,
    pub contrast: Option<u8>,
}

struct PendingCli {
    args: Vec<String>,
    reply: PathBuf,
}

pub struct App {
    pub hwnd: HWND,
    pub dark: bool,
    pub config: Settings,
    pub displays: Vec<Display>,
    pub scanning: bool,
    pub scan_generation: u64,
    pub scan_finished_once: bool,
    pub worker_tx: Sender<Command>,
    pub worker_rx: Receiver<Event>,
    pub worker: Option<JoinHandle<()>>,
    pub tray_added: bool,
    pub tray_icon: *mut c_void,
    pub flyout: Option<flyout::FlyoutState>,
    pub settings: Option<settings_ui::SettingsState>,
    pub overlay: Option<overlay::OverlayState>,
    pub night_mode: NightModeController,
    pub hotkey_status: [HotkeyStatus; HotkeyAction::COUNT],
    pub hotkey_error: [Option<String>; HotkeyAction::COUNT],
    pub save_error: Option<String>,
    pending_cli: VecDeque<PendingCli>,
    scan_seen: Vec<String>,
    scan_retries_used: usize,
    scan_retry_allowed: bool,
    rescan_is_retry: bool,
    ui_request: u64,
    config_dirty: bool,
    config_needs_backup: bool,
    save_timer: bool,
    trim_timer: bool,
    rescan_timer: bool,
    monitors_off_timer: bool,
    monitors_off_wait_keys: bool,
    monitors_off_retries: u8,
    last_tray_toggle: Instant,
    flyout_deactivated: Option<Instant>,
    tray_press_closes: bool,
    last_tray_menu: Instant,
    taskbar_created_msg: u32,
}

impl App {
    pub fn new(
        hwnd: HWND,
        config: Settings,
        config_needs_backup: bool,
        worker_tx: Sender<Command>,
        worker_rx: Receiver<Event>,
        worker: JoinHandle<()>,
        tray_icon: *mut c_void,
    ) -> Self {
        let taskbar_created_msg = {
            let name = wide("TaskbarCreated");
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(name.as_ptr()) }
        };
        Self {
            hwnd,
            dark: is_dark_mode(),
            config,
            displays: Vec::new(),
            scanning: false,
            scan_generation: 0,
            scan_finished_once: false,
            worker_tx,
            worker_rx,
            worker: Some(worker),
            tray_added: false,
            tray_icon,
            flyout: None,
            settings: None,
            overlay: None,
            night_mode: NightModeController::default(),
            hotkey_status: [HotkeyStatus::Disabled; HotkeyAction::COUNT],
            hotkey_error: std::array::from_fn(|_| None),
            save_error: None,
            pending_cli: VecDeque::new(),
            scan_seen: Vec::new(),
            scan_retries_used: 0,
            scan_retry_allowed: false,
            rescan_is_retry: false,
            ui_request: 0,
            config_dirty: false,
            config_needs_backup,
            save_timer: false,
            trim_timer: false,
            rescan_timer: false,
            monitors_off_timer: false,
            monitors_off_wait_keys: false,
            monitors_off_retries: 0,
            last_tray_toggle: Instant::now() - Duration::from_secs(1),
            flyout_deactivated: None,
            tray_press_closes: false,
            last_tray_menu: Instant::now() - Duration::from_secs(1),
            taskbar_created_msg,
        }
    }

    // ---------- Worker commands ----------

    pub fn send_command(&self, command: Command) {
        if self.worker_tx.send(command).is_err() {
            eprintln!("Twinkle Lite: DDC worker is not available");
        }
    }

    /// Number for the next panel slider command, used to match its result.
    pub fn next_ui_request(&mut self) -> u64 {
        self.ui_request += 1;
        self.ui_request
    }

    /// Scan requested by the user. Leaves hardware brightness as it is.
    pub fn request_scan(&mut self) {
        if self.rescan_is_retry {
            self.cancel_rescan();
        }
        self.scan_retry_allowed = false;
        self.displays.clear();
        self.start_scan(false);
    }

    /// Scan at launch, after resume, or after a display change. Restores saved
    /// brightness and is repeated a few times if a display does not answer yet.
    pub fn request_auto_scan(&mut self) {
        self.scan_retry_allowed = true;
        self.scan_retries_used = 0;
        self.displays.clear();
        self.start_scan(true);
    }

    fn start_scan(&mut self, restore: bool) {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.scanning = true;
        self.scan_seen.clear();
        if self.flyout.is_some() {
            flyout::on_data_changed(self);
        }
        if self.settings.is_some() {
            settings_ui::refresh_status(self);
        }
        let saved: Vec<(String, u8)> = self
            .config
            .displays
            .iter()
            .filter_map(|(id, pref)| pref.brightness.map(|b| (id.clone(), b)))
            .collect();
        self.send_command(Command::Scan {
            generation: self.scan_generation,
            restore: restore && self.config.restore_brightness,
            saved,
        });
    }

    fn cancel_rescan(&mut self) {
        self.rescan_is_retry = false;
        if self.rescan_timer {
            self.rescan_timer = false;
            unsafe {
                KillTimer(self.hwnd, TIMER_RESCAN);
            }
        }
    }

    fn schedule_rescan(&mut self) {
        // Reset the debounce and replace any pending retry.
        self.cancel_rescan();
        self.rescan_timer = true;
        unsafe {
            SetTimer(self.hwnd, TIMER_RESCAN, 500, None);
        }
    }

    /// Returns true when another scan was scheduled.
    fn schedule_scan_retry(&mut self) -> bool {
        // A newer display change already scheduled a full scan.
        if self.rescan_timer {
            return true;
        }
        if !self.scan_retry_allowed {
            return false;
        }
        let Some(&delay) = SCAN_RETRY_DELAYS_MS.get(self.scan_retries_used) else {
            return false;
        };
        self.scan_retries_used += 1;
        self.rescan_is_retry = true;
        self.rescan_timer = true;
        unsafe {
            SetTimer(self.hwnd, TIMER_RESCAN, delay, None);
        }
        true
    }

    pub fn schedule_save(&mut self) {
        self.config_dirty = true;
        if !self.save_timer {
            self.save_timer = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_SAVE, 400, None);
            }
        }
    }

    pub fn save_config_now(&mut self) {
        if self.save_timer {
            self.save_timer = false;
            unsafe {
                KillTimer(self.hwnd, TIMER_SAVE);
            }
        }
        if self.config_dirty {
            let error = self.write_config().err();
            if let Some(error) = &error {
                eprintln!("Twinkle Lite: {error}");
            }
            // Stay dirty after a failure so the next save tries again.
            self.config_dirty = error.is_some();
            if self.save_error != error {
                self.save_error = error;
                settings_ui::refresh_status(self);
            }
        }
    }

    fn write_config(&mut self) -> Result<(), String> {
        if self.config_needs_backup {
            Settings::backup_existing()?;
            self.config_needs_backup = false;
        }
        self.config.save()
    }

    pub(crate) fn trim_working_set_soon(&mut self) {
        if !self.trim_timer {
            self.trim_timer = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_TRIM, 500, None);
            }
        }
    }

    fn trim_working_set() {
        unsafe {
            SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }

    // ---------- Tray icon ----------

    fn tray_data(&self, flags: u32, callback: u32) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = flags;
        nid.uCallbackMessage = callback;
        nid.hIcon = self.tray_icon;
        let tip = wide("Twinkle Lite - click for brightness");
        let len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&tip[..len]);
        nid
    }

    pub fn add_tray_icon(&mut self) {
        let mut nid = self.tray_data(NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP, WM_TRAYICON);
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
        if added {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            unsafe {
                Shell_NotifyIconW(NIM_SETVERSION, &nid);
            }
            self.tray_added = true;
        }
    }

    pub fn remove_tray_icon(&mut self) {
        if self.tray_added {
            let nid = self.tray_data(0, 0);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.tray_added = false;
        }
    }

    /// Called when the panel closes because another window was activated.
    pub fn on_flyout_deactivated(&mut self) {
        self.flyout_deactivated = Some(Instant::now());
    }

    fn take_recent_deactivation(&mut self) -> bool {
        self.flyout_deactivated
            .take()
            .is_some_and(|closed| closed.elapsed() < Duration::from_millis(400))
    }

    /// Clicking the tray icon can take focus and close the panel before the click
    /// is reported, either on press or on release. Remember a close on press here
    /// because the button may be held for any time.
    fn on_tray_press(&mut self) {
        self.tray_press_closes = self.take_recent_deactivation();
    }

    fn toggle_tray_flyout(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_tray_toggle) < Duration::from_millis(220) {
            return;
        }
        self.last_tray_toggle = now;
        let closed_by_click =
            std::mem::take(&mut self.tray_press_closes) | self.take_recent_deactivation();
        if self.flyout.is_some() {
            self.close_flyout();
        } else if !closed_by_click {
            self.open_flyout();
        }
    }

    fn show_tray_menu(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_tray_menu) < Duration::from_millis(220) {
            return;
        }
        self.last_tray_menu = now;
        self.cancel_hotkey_capture();
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        let auto_checked = autostart::is_enabled();
        let night_checked = self.night_mode.is_active();
        let add = |flags: u32, id: usize, text: &str| {
            let w = wide(text);
            unsafe {
                AppendMenuW(menu, flags, id, w.as_ptr());
            }
        };
        add(MF_STRING, IDM_SHOW, "Brightness controls");
        add(MF_STRING, IDM_SETTINGS, "Settings...");
        add(MF_SEPARATOR, 0, "");
        add(
            MF_STRING | if night_checked { MF_CHECKED } else { 0 },
            IDM_NIGHT_MODE,
            "Night mode",
        );
        add(MF_STRING, IDM_MONITORS_OFF, "Turn off displays");
        add(MF_STRING, IDM_REFRESH, "Refresh displays");
        add(
            MF_STRING | if auto_checked { MF_CHECKED } else { 0 },
            IDM_AUTOSTART,
            "Start with Windows",
        );
        add(MF_SEPARATOR, 0, "");
        add(MF_STRING, IDM_EXIT, "Exit");

        let mut point = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut point);
        }
        let hwnd = self.hwnd;
        with_modal(|| unsafe {
            SetForegroundWindow(hwnd);
        });
        let command = with_modal(|| unsafe {
            TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                hwnd,
                null_mut(),
            )
        }) as usize;
        unsafe {
            DestroyMenu(menu);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
        }
        // Events posted while the native menu loop was running are still queued.
        self.drain_worker_events();
        match command {
            IDM_SHOW => self.open_flyout(),
            IDM_SETTINGS => self.open_settings(),
            IDM_NIGHT_MODE => self.toggle_night_mode(false),
            IDM_MONITORS_OFF => self.schedule_monitors_off(false),
            IDM_REFRESH => self.request_scan(),
            IDM_AUTOSTART => {
                if let Err(error) = autostart::set_enabled(!auto_checked) {
                    self.warning_box("Start with Windows", &error);
                }
            }
            IDM_EXIT => self.request_exit(),
            _ => {}
        }
        if let Some(state) = self.flyout.as_ref() {
            unsafe {
                InvalidateRect(state.hwnd, std::ptr::null(), 0);
            }
        }
    }

    // ---------- Flyout / settings ----------

    pub fn open_flyout(&mut self) {
        if let Some(hwnd) = self.flyout.as_ref().map(|state| state.hwnd) {
            with_modal(|| unsafe {
                SetForegroundWindow(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            });
            return;
        }
        // Settings loses focus while re-entrant messages are ignored.
        self.cancel_hotkey_capture();
        flyout::show_flyout(self);
    }

    pub fn close_flyout(&mut self) {
        flyout::close_flyout(self);
    }

    pub fn open_settings(&mut self) {
        if self.settings.is_some() {
            if let Some(state) = self.settings.as_ref() {
                settings_ui::present_settings(state.hwnd);
            }
            return;
        }
        if self.flyout.is_some() {
            self.close_flyout();
        }
        settings_ui::open_settings(self);
    }

    pub fn close_settings(&mut self) {
        settings_ui::close_settings(self);
        self.save_config_now();
        self.trim_working_set_soon();
    }

    /// Close the host window and end the message loop without re-entering the
    /// host window procedure through a nested DestroyWindow dispatch.
    pub fn request_exit(&mut self) {
        self.unregister_hotkeys();
        self.night_mode.shutdown_restore();
        self.remove_tray_icon();
        self.save_config_now();
        self.fail_pending_cli();
        let hwnd = self.hwnd;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        }
        with_modal(|| unsafe {
            DestroyWindow(hwnd);
        });
        unsafe {
            PostQuitMessage(0);
        }
    }

    pub fn set_status_override(&mut self, text: Option<&str>) {
        if let Some(state) = self.settings.as_mut() {
            state.status_override = text.map(str::to_string);
        }
        settings_ui::refresh_status(self);
    }

    pub fn begin_hotkey_capture(&mut self, control_id: usize) {
        if let Some(state) = self.settings.as_mut() {
            state.capturing_id = Some(control_id);
            state.status_override = None;
        }
        self.unregister_hotkeys();
        settings_ui::refresh_status(self);
        settings_ui::focus_hotkey_control(self, control_id);
        settings_ui::invalidate_hotkey_controls(self);
    }

    pub fn end_hotkey_capture(&mut self, changed: bool) {
        if let Some(state) = self.settings.as_mut() {
            state.capturing_id = None;
            state.status_override = None;
        }
        self.register_hotkeys();
        if changed {
            self.save_config_now();
        }
        settings_ui::refresh_status(self);
        settings_ui::invalidate_hotkey_controls(self);
    }

    /// End an active capture and register the hotkeys again. Call this before
    /// moving focus inside `with_modal`, where `WM_KILLFOCUS` is not handled.
    pub fn cancel_hotkey_capture(&mut self) {
        let capturing = self
            .settings
            .as_ref()
            .is_some_and(|state| state.capturing_id.is_some());
        if capturing {
            self.end_hotkey_capture(false);
        }
    }

    pub fn warning_box(&self, title: &str, text: &str) {
        self.message_box(title, text, MB_OK | MB_ICONWARNING);
    }

    pub fn message_box(&self, title: &str, text: &str, flags: u32) -> i32 {
        let owner = self
            .settings
            .as_ref()
            .map(|state| state.hwnd)
            .unwrap_or(self.hwnd);
        let title_w = wide(title);
        let text_w = wide(text);
        let result = with_modal(|| unsafe {
            MessageBoxW(owner, text_w.as_ptr(), title_w.as_ptr(), flags)
        });
        // Notifications posted while the box was open were ignored; handle the
        // queued worker events once the caller is done.
        unsafe {
            PostMessageW(self.hwnd, WM_WORKER_EVENT, 0, 0);
        }
        result
    }

    // ---------- Hotkeys ----------

    pub fn unregister_hotkeys(&mut self) {
        unsafe {
            for action in HotkeyAction::ALL {
                UnregisterHotKey(self.hwnd, action.hotkey_id());
            }
        }
    }

    pub fn register_hotkeys(&mut self) {
        self.unregister_hotkeys();
        for action in HotkeyAction::ALL {
            let index = action.index();
            match self.config.hotkey(action) {
                None => {
                    self.hotkey_status[index] = HotkeyStatus::Disabled;
                    self.hotkey_error[index] = None;
                }
                Some(hotkey) => {
                    let ok = unsafe {
                        RegisterHotKey(
                            self.hwnd,
                            action.hotkey_id(),
                            hotkey.mods | MOD_NOREPEAT,
                            hotkey.vk,
                        )
                    } != 0;
                    if ok {
                        self.hotkey_status[index] = HotkeyStatus::Active;
                        self.hotkey_error[index] = None;
                    } else {
                        let code = unsafe { GetLastError() };
                        self.hotkey_status[index] = HotkeyStatus::Failed;
                        self.hotkey_error[index] =
                            Some(format!("in use or not allowed, error {code}"));
                    }
                }
            }
        }
        settings_ui::refresh_status(self);
    }

    pub fn hotkey_status_text(&self) -> String {
        let mut parts = Vec::new();
        for action in HotkeyAction::ALL {
            let Some(hotkey) = self.config.hotkey(action) else {
                continue;
            };
            let index = action.index();
            let label = action.status_label();
            match self.hotkey_status[index] {
                HotkeyStatus::Active => parts.push(format!("{label}: {}", hotkey.display())),
                HotkeyStatus::Disabled => {}
                HotkeyStatus::Failed => {
                    let reason = self.hotkey_error[index]
                        .clone()
                        .unwrap_or_else(|| "unavailable".into());
                    parts.push(format!("{label} unavailable: {} ({reason})", hotkey.display()));
                }
            }
        }
        if parts.is_empty() {
            "Hotkeys are off.".into()
        } else {
            parts.join("  ·  ")
        }
    }

    pub fn hotkey_has_failure(&self) -> bool {
        self.hotkey_status
            .iter()
            .any(|status| *status == HotkeyStatus::Failed)
    }

    // ---------- Night mode ----------

    pub fn toggle_night_mode(&mut self, from_hotkey: bool) {
        let was_on = self.night_mode.can_turn_off();
        let outcome = self.night_mode.toggle(self.config.night_mode_kelvin);
        self.apply_night_mode_outcome(outcome, from_hotkey);
        if was_on && !self.night_mode.can_turn_off() {
            // Also covers a turn-off that found another app's filter in place.
            self.remember_night_mode(false);
        }
    }

    /// Turn night mode back on at launch if the user left it on.
    pub fn restore_night_mode(&mut self) {
        if self.config.night_mode_on && !self.night_mode.is_active() {
            self.toggle_night_mode(false);
        }
    }

    /// Record the user's on/off choice. Exit cleanup, a filter cleared by
    /// Windows and failed changes must not reach this, so the choice survives.
    fn remember_night_mode(&mut self, on: bool) {
        if self.config.night_mode_on != on {
            self.config.night_mode_on = on;
            self.schedule_save();
        }
    }

    pub fn turn_off_night_mode(&mut self, from_hotkey: bool) {
        let outcome = self.night_mode.turn_off();
        self.apply_night_mode_outcome(outcome, from_hotkey);
        if !self.night_mode.can_turn_off() {
            self.remember_night_mode(false);
        }
    }

    pub fn set_night_mode_kelvin(&mut self, kelvin: u16, activate_if_off: bool) {
        let target = normalize_saved_kelvin(kelvin);
        if self.night_mode.is_active() || activate_if_off {
            let outcome = self.night_mode.set_kelvin(target);
            self.apply_night_mode_outcome(outcome, false);
            return;
        }
        if self.config.night_mode_kelvin != target {
            self.config.night_mode_kelvin = target;
            self.schedule_save();
        }
        if self.settings.is_some() {
            settings_ui::sync_controls(self);
        }
        if self.flyout.is_some() {
            flyout::on_night_mode_changed(self);
        }
    }

    fn trigger_night_mode_hotkey(&mut self, action: HotkeyAction) {
        let outcome = match action {
            HotkeyAction::Warmer => self.night_mode.warmer(),
            HotkeyAction::Cooler => self.night_mode.cooler(),
            HotkeyAction::NightModeToggle => return self.toggle_night_mode(true),
            _ => return,
        };
        self.apply_night_mode_outcome(outcome, true);
    }

    fn apply_night_mode_outcome(&mut self, outcome: ActionOutcome, from_hotkey: bool) {
        match outcome {
            ActionOutcome::NoOp => {}
            ActionOutcome::Active {
                kelvin,
                save_kelvin,
            } => {
                self.remember_night_mode(true);
                if save_kelvin && self.config.night_mode_kelvin != kelvin {
                    self.config.night_mode_kelvin = kelvin;
                    self.schedule_save();
                }
                if self.settings.is_some() {
                    settings_ui::sync_controls(self);
                }
                if self.flyout.is_some() {
                    flyout::on_night_mode_changed(self);
                }
                if from_hotkey && self.config.show_overlay {
                    overlay::show_text(self, &format_overlay_active(kelvin), None, true);
                }
            }
            ActionOutcome::Off => {
                self.remember_night_mode(false);
                if self.settings.is_some() {
                    settings_ui::sync_controls(self);
                }
                if self.flyout.is_some() {
                    flyout::on_night_mode_changed(self);
                }
                self.trim_working_set_soon();
                if from_hotkey && self.config.show_overlay {
                    overlay::show_text(self, OVERLAY_OFF_TEXT, None, false);
                }
            }
            ActionOutcome::Error(error) => {
                if self.settings.is_some() {
                    settings_ui::sync_controls(self);
                }
                if self.flyout.is_some() {
                    flyout::on_night_mode_changed(self);
                }
                if !self.night_mode.is_active() {
                    self.trim_working_set_soon();
                }
                if from_hotkey {
                    overlay::show_text(self, "Night mode", Some(&error), false);
                }
            }
        }
    }

    fn recheck_night_mode(&mut self) {
        if self.night_mode.recheck_ownership() {
            if self.settings.is_some() {
                settings_ui::sync_controls(self);
            }
            if self.flyout.is_some() {
                flyout::on_night_mode_changed(self);
            }
            self.trim_working_set_soon();
        }
    }

    fn schedule_monitors_off(&mut self, wait_keys: bool) {
        if self.monitors_off_timer {
            unsafe {
                KillTimer(self.hwnd, TIMER_MONITORS_OFF);
            }
        }
        self.monitors_off_timer = true;
        self.monitors_off_wait_keys = wait_keys;
        self.monitors_off_retries = 0;
        let delay = if wait_keys { 350 } else { 250 };
        unsafe {
            SetTimer(self.hwnd, TIMER_MONITORS_OFF, delay, None);
        }
    }

    fn monitors_off_hotkey_still_down(&self) -> bool {
        let Some(hotkey) = self.config.hotkey_monitors_off else {
            return false;
        };
        let down = |vk: u32| -> bool {
            unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
        };
        if down(hotkey.vk) {
            return true;
        }
        if hotkey.mods & MOD_CONTROL != 0 && down(VK_CONTROL as u32) {
            return true;
        }
        if hotkey.mods & MOD_ALT != 0 && down(VK_MENU as u32) {
            return true;
        }
        if hotkey.mods & MOD_SHIFT != 0 && down(VK_SHIFT as u32) {
            return true;
        }
        if hotkey.mods & MOD_WIN != 0 && (down(VK_LWIN as u32) || down(VK_RWIN as u32)) {
            return true;
        }
        false
    }

    fn trigger_monitors_off_now(&mut self) {
        if self.monitors_off_timer {
            self.monitors_off_timer = false;
            unsafe {
                KillTimer(self.hwnd, TIMER_MONITORS_OFF);
            }
        }
        unsafe {
            PostMessageW(self.hwnd, WM_SYSCOMMAND, SC_MONITORPOWER, MONITOR_POWER_OFF);
        }
    }

    fn trigger_hotkey(&mut self, id: i32) {
        let Some(action) = HotkeyAction::from_hotkey_id(id) else {
            return;
        };
        match action {
            HotkeyAction::MonitorsOff => self.schedule_monitors_off(true),
            HotkeyAction::Brighten => {
                self.send_command(Command::AdjustBrightness {
                    ids: None,
                    delta: self.config.step as i32,
                    source: Source::Hotkey,
                    response: None,
                });
            }
            HotkeyAction::Dim => {
                self.send_command(Command::AdjustBrightness {
                    ids: None,
                    delta: -(self.config.step as i32),
                    source: Source::Hotkey,
                    response: None,
                });
            }
            HotkeyAction::Warmer | HotkeyAction::Cooler | HotkeyAction::NightModeToggle => {
                self.trigger_night_mode_hotkey(action);
            }
        }
    }

    // ---------- CLI handling ----------

    pub fn handle_copydata(&mut self, lparam: LPARAM) -> LRESULT {
        if lparam == 0 {
            return 0;
        }
        let cds = unsafe { &*(lparam as *const COPYDATASTRUCT) };
        if cds.dwData != cli::COPYDATA_MAGIC || cds.lpData.is_null() || cds.cbData < 2 {
            return 0;
        }
        let words = cds.cbData as usize / std::mem::size_of::<u16>();
        let slice = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, words) };
        // Drop only the terminating NUL added by `wide`, so trailing empty
        // arguments stay in the NUL-separated argument list.
        let end = if words > 0 && slice[words - 1] == 0 {
            words - 1
        } else {
            words
        };
        let text = String::from_utf16_lossy(&slice[..end]);
        let Some((reply_text, args_text)) = text.split_once('\n') else {
            return 0;
        };
        let reply = PathBuf::from(reply_text);
        if !valid_reply_path(&reply) {
            return 0;
        }
        let args: Vec<String> = if args_text.is_empty() {
            Vec::new()
        } else {
            args_text.split('\0').map(str::to_string).collect()
        };
        self.handle_cli_args(args, reply);
        cli::COPYDATA_ACCEPTED
    }

    fn write_cli_reply(&self, reply: PathBuf, result: Result<String, String>) {
        let converted = match &result {
            Ok(payload) => Ok(payload.as_str()),
            Err(error) => Err(error.as_str()),
        };
        if let Err(error) = cli::write_reply(&reply, converted) {
            eprintln!("Twinkle Lite: could not write CLI reply: {error}");
        }
    }

    fn handle_cli_args(&mut self, args: Vec<String>, reply: PathBuf) {
        let parsed = match cli::parse(&args) {
            Ok(parsed) => parsed,
            Err(error) => {
                self.write_cli_reply(reply, Err(error));
                return;
            }
        };
        match parsed {
            Parsed::Help => {
                self.write_cli_reply(reply, Ok(cli::help_text().to_string()));
            }
            Parsed::Version => {
                self.write_cli_reply(
                    reply,
                    Ok(format!("Twinkle Lite {}", env!("CARGO_PKG_VERSION"))),
                );
            }
            Parsed::Minimized => {
                self.write_cli_reply(reply, Ok(String::new()));
            }
            Parsed::Show => {
                self.open_flyout();
                self.write_cli_reply(reply, Ok(String::new()));
            }
            Parsed::Settings => {
                self.open_settings();
                self.write_cli_reply(reply, Ok(String::new()));
            }
            Parsed::Quit => {
                self.write_cli_reply(reply, Ok(String::new()));
                self.request_exit();
            }
            Parsed::List => {
                if self.scanning || !self.scan_finished_once {
                    self.pending_cli.push_back(PendingCli { args, reply });
                } else {
                    let payload = self.list_payload();
                    self.write_cli_reply(reply, Ok(payload));
                }
            }
            Parsed::Action {
                selector,
                op,
                overlay,
                panel,
            } => {
                if self.scanning || !self.scan_finished_once {
                    self.pending_cli.push_back(PendingCli { args, reply });
                } else {
                    self.execute_cli_action(selector, op, overlay, panel, reply);
                }
            }
        }
    }

    pub fn display_title_with_device(&self, display: &Display) -> String {
        let base = self
            .config
            .displays
            .get(&display.info.id)
            .and_then(|pref| pref.name.clone())
            .unwrap_or_else(|| display.info.title().to_string());
        format!("{base} · {}", display.info.short_device())
    }

    fn list_payload(&self) -> String {
        let items: Vec<cli::ListDisplay> = self
            .displays
            .iter()
            .enumerate()
            .map(|(index, display)| cli::ListDisplay {
                num: index + 1,
                id: display.info.id.clone(),
                name: self.display_title_with_device(display),
                brightness: display.brightness,
                contrast: display.contrast,
            })
            .collect();
        cli::format_list(&items)
    }

    fn resolve_selector(&self, selector: &Selector) -> Result<Vec<String>, String> {
        match selector {
            Selector::All => {
                if self.displays.is_empty() {
                    Err("No compatible DDC/CI displays detected.".into())
                } else {
                    Ok(self.displays.iter().map(|d| d.info.id.clone()).collect())
                }
            }
            Selector::Num(num) => {
                let index = (*num as usize).saturating_sub(1);
                match self.displays.get(index) {
                    Some(display) => Ok(vec![display.info.id.clone()]),
                    None => Err(format!(
                        "MonitorNum {num} is out of range ({} detected).",
                        self.displays.len()
                    )),
                }
            }
            Selector::Id(needle) => {
                let needle_lower = needle.to_lowercase();
                let matches: Vec<&Display> = self
                    .displays
                    .iter()
                    .filter(|display| {
                        display.info.id.to_lowercase().contains(&needle_lower)
                            || display
                                .info
                                .short_device()
                                .eq_ignore_ascii_case(needle.trim())
                    })
                    .collect();
                match matches.len() {
                    0 => Err(format!("No display matches --MonitorID={needle}.")),
                    1 => Ok(vec![matches[0].info.id.clone()]),
                    count => Err(format!(
                        "--MonitorID={needle} matches {count} displays; use a longer ID."
                    )),
                }
            }
        }
    }

    fn execute_cli_action(
        &mut self,
        selector: Selector,
        op: CliOp,
        overlay: bool,
        panel: bool,
        reply: PathBuf,
    ) {
        let ids = match self.resolve_selector(&selector) {
            Ok(ids) => ids,
            Err(error) => {
                self.write_cli_reply(reply, Err(error));
                return;
            }
        };
        let source = Source::Cli { overlay, panel };
        let response = Some(CliReply { path: reply });
        let command = match op {
            CliOp::Set(pct) => Command::SetBrightness {
                ids,
                pct,
                source,
                response,
            },
            CliOp::Offset(delta) => Command::AdjustBrightness {
                ids: Some(ids),
                delta,
                source,
                response,
            },
            CliOp::Vcp { code, value } => Command::SetVcp {
                ids,
                code,
                value,
                source,
                response,
            },
        };
        self.send_command(command);
    }

    fn process_pending_cli(&mut self) {
        let pending = std::mem::take(&mut self.pending_cli);
        for item in pending {
            self.handle_cli_args(item.args, item.reply);
        }
    }

    /// Answer queued CLI callers at exit so they do not wait for a timeout.
    fn fail_pending_cli(&mut self) {
        for item in std::mem::take(&mut self.pending_cli) {
            self.write_cli_reply(item.reply, Err("Twinkle Lite is closing.".into()));
        }
    }

    // ---------- Worker events ----------

    pub fn drain_worker_events(&mut self) {
        let events: Vec<Event> = self.worker_rx.try_iter().collect();
        for event in events {
            self.handle_worker_event(event);
        }
    }

    fn handle_worker_event(&mut self, event: Event) {
        match event {
            Event::ScanDisplay {
                generation,
                snapshot,
            } => {
                if generation != self.scan_generation {
                    return;
                }
                self.scan_seen.push(snapshot.info.id.clone());
                let display = Display {
                    info: snapshot.info.clone(),
                    brightness: snapshot.brightness,
                    contrast: snapshot.contrast,
                };
                if let Some(existing) = self
                    .displays
                    .iter_mut()
                    .find(|d| d.info.id == display.info.id)
                {
                    *existing = display;
                } else {
                    self.displays.push(display);
                }
                self.displays.sort_by(|a, b| {
                    a.info
                        .left
                        .cmp(&b.info.left)
                        .then(a.info.top.cmp(&b.info.top))
                        .then(a.info.device.cmp(&b.info.device))
                });
                if self.flyout.is_some() {
                    flyout::on_data_changed(self);
                }
                if self.settings.is_some() {
                    settings_ui::refresh_status(self);
                }
            }
            Event::ScanFinished {
                generation,
                incomplete,
            } => {
                if generation != self.scan_generation {
                    return;
                }
                self.scanning = false;
                self.scan_finished_once = true;
                // A retry keeps the old list while it runs; drop what is gone.
                let seen = std::mem::take(&mut self.scan_seen);
                self.displays.retain(|d| seen.contains(&d.info.id));
                let retrying = incomplete && self.schedule_scan_retry();
                let mut config_changed = false;
                for display in &self.displays {
                    // The stable ID may still turn up in the next attempt.
                    if retrying && display.info.has_fallback_id() {
                        continue;
                    }
                    let entry = self
                        .config
                        .displays
                        .entry(display.info.id.clone())
                        .or_default();
                    if entry.brightness.is_none() {
                        entry.brightness = Some(display.brightness);
                        config_changed = true;
                    }
                }
                if config_changed {
                    self.schedule_save();
                }
                if self.flyout.is_some() {
                    flyout::on_data_changed(self);
                }
                if self.settings.is_some() {
                    settings_ui::refresh_status(self);
                }
                self.process_pending_cli();
                self.trim_working_set_soon();
            }
            Event::OpDone(done) => {
                let had_updates = !done.updates.is_empty();
                let mut brightness_changed = false;
                for update in &done.updates {
                    // Save the value even if a rescan has cleared the list.
                    brightness_changed |= self.remember_brightness(update);
                    if let Some(display) = self
                        .displays
                        .iter_mut()
                        .find(|d| d.info.id == update.id)
                    {
                        if let Some(brightness) = update.brightness {
                            display.brightness = brightness;
                        }
                        if let Some(contrast) = update.contrast {
                            display.contrast = Some(contrast);
                        }
                    }
                }
                if brightness_changed {
                    self.schedule_save();
                }
                if self.flyout.is_some() {
                    flyout::on_worker_done(self, done.source);
                }
                // Overlay feedback.
                let wants_overlay = match done.source {
                    Source::Hotkey => self.config.show_overlay,
                    Source::Cli { overlay, .. } => overlay,
                    Source::Ui(_) => false,
                };
                let should_report_error = matches!(done.source, Source::Hotkey)
                    || (match done.source {
                        Source::Cli { overlay, .. } => overlay,
                        _ => false,
                    });
                if wants_overlay || (should_report_error && done.error.is_some() && !had_updates) {
                    if let Some(info) = &done.overlay {
                        if let Some(error) = &done.error {
                            if !had_updates {
                                overlay::show(self, &info.label, None, Some(error));
                            } else if let Some(value) = info.value {
                                overlay::show(self, &info.label, Some(value), None);
                            }
                        } else if let Some(value) = info.value {
                            overlay::show(self, &info.label, Some(value), None);
                        } else if should_report_error {
                            overlay::show(self, &info.label, None, None);
                        }
                    } else if let Some(error) = &done.error {
                        if should_report_error {
                            overlay::show(self, "DDC/CI error", None, Some(error));
                        }
                    }
                }
                if matches!(done.source, Source::Cli { panel: true, .. }) && done.error.is_none() {
                    self.open_flyout();
                }
                if let Some(reply) = done.response {
                    let result = match &done.error {
                        Some(error) => Err(error.clone()),
                        None => Ok(String::new()),
                    };
                    self.write_cli_reply(reply.path, result);
                }
            }
        }
    }

    fn remember_brightness(&mut self, update: &ValueUpdate) -> bool {
        let Some(brightness) = update.brightness else {
            return false;
        };
        self.config
            .displays
            .entry(update.id.clone())
            .or_default()
            .brightness = Some(brightness);
        true
    }

    /// Record and answer commands the worker finished while the app was exiting.
    fn finish_worker_events(&mut self) {
        let events: Vec<Event> = self.worker_rx.try_iter().collect();
        for event in events {
            let Event::OpDone(done) = event else {
                continue;
            };
            for update in &done.updates {
                self.config_dirty |= self.remember_brightness(update);
            }
            if let Some(reply) = done.response {
                let result = match done.error {
                    Some(error) => Err(error),
                    None => Ok(String::new()),
                };
                self.write_cli_reply(reply.path, result);
            }
        }
    }

    fn refresh_theme(&mut self) {
        self.dark = is_dark_mode();
        if self.flyout.is_some() {
            flyout::on_theme_changed(self);
        }
        if self.settings.is_some() {
            settings_ui::on_theme_changed(self);
        }
    }

    // ---------- Host window messages ----------

    pub fn on_host_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if self.taskbar_created_msg != 0 && msg == self.taskbar_created_msg {
            self.tray_added = false;
            self.add_tray_icon();
            return 0;
        }
        match msg {
            WM_TRAYICON => {
                let event = loword(lparam as usize);
                match event {
                    WM_LBUTTONDOWN => self.on_tray_press(),
                    NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => self.toggle_tray_flyout(),
                    WM_CONTEXTMENU | WM_RBUTTONUP => self.show_tray_menu(),
                    _ => {}
                }
                0
            }
            WM_WORKER_EVENT => {
                self.drain_worker_events();
                0
            }
            WM_HOTKEY => {
                self.trigger_hotkey(wparam as i32);
                0
            }
            WM_COPYDATA => self.handle_copydata(lparam),
            WM_TIMER => {
                match wparam {
                    TIMER_SAVE => {
                        if self.save_timer {
                            self.save_timer = false;
                            unsafe {
                                KillTimer(self.hwnd, TIMER_SAVE);
                            }
                        }
                        self.save_config_now();
                    }
                    TIMER_TRIM => {
                        if self.trim_timer {
                            self.trim_timer = false;
                            unsafe {
                                KillTimer(self.hwnd, TIMER_TRIM);
                            }
                        }
                        Self::trim_working_set();
                    }
                    TIMER_RESCAN => {
                        let retry = self.rescan_is_retry;
                        self.cancel_rescan();
                        if retry {
                            self.start_scan(true);
                        } else {
                            self.request_auto_scan();
                        }
                    }
                    TIMER_MONITORS_OFF => {
                        if self.monitors_off_wait_keys
                            && self.monitors_off_retries < 15
                            && self.monitors_off_hotkey_still_down()
                        {
                            self.monitors_off_retries += 1;
                            unsafe {
                                SetTimer(self.hwnd, TIMER_MONITORS_OFF, 100, None);
                            }
                        } else {
                            self.trigger_monitors_off_now();
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_DISPLAYCHANGE => {
                self.recheck_night_mode();
                self.schedule_rescan();
                0
            }
            WM_POWERBROADCAST => {
                if wparam == PBT_APMRESUMEAUTOMATIC || wparam == PBT_APMRESUMESUSPEND {
                    self.recheck_night_mode();
                    self.schedule_rescan();
                }
                1
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                self.refresh_theme();
                0
            }
            WM_QUERYENDSESSION => {
                self.save_config_now();
                1
            }
            WM_ENDSESSION => {
                if wparam != 0 {
                    if (lparam as usize & ENDSESSION_CLOSEAPP) != 0 {
                        self.request_exit();
                    } else {
                        self.night_mode.shutdown_restore();
                        self.save_config_now();
                    }
                }
                0
            }
            WM_CLOSE => {
                self.request_exit();
                0
            }
            WM_DESTROY => {
                self.night_mode.shutdown_restore();
                self.remove_tray_icon();
                self.save_config_now();
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub fn shutdown(&mut self) {
        self.unregister_hotkeys();
        self.night_mode.shutdown_restore();
        self.save_config_now();
        self.fail_pending_cli();
        if self.save_timer {
            unsafe {
                KillTimer(self.hwnd, TIMER_SAVE);
            }
        }
        if self.trim_timer {
            unsafe {
                KillTimer(self.hwnd, TIMER_TRIM);
            }
        }
        if self.rescan_timer {
            unsafe {
                KillTimer(self.hwnd, TIMER_RESCAN);
            }
        }
        if self.monitors_off_timer {
            unsafe {
                KillTimer(self.hwnd, TIMER_MONITORS_OFF);
            }
        }
        if let Some(state) = self.flyout.take() {
            flyout::destroy_state(state);
        }
        if let Some(state) = self.settings.take() {
            settings_ui::destroy_state(state);
        }
        if let Some(mut state) = self.overlay.take() {
            unsafe {
                SetWindowLongPtrW(state.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(state.hwnd);
            }
            state.cleanup();
        }
        let _ = self.worker_tx.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.finish_worker_events();
        self.save_config_now();
        self.remove_tray_icon();
    }
}

pub unsafe extern "system" fn host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if msg == WM_COPYDATA && !ptr.is_null() && modal_active() {
        // `App` is in use further up the stack; ask the caller to try again.
        return cli::COPYDATA_BUSY;
    }
    if ptr.is_null() || modal_active() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = &mut *ptr;
    app.on_host_message(hwnd, msg, wparam, lparam)
}
