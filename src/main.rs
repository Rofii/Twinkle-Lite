#![windows_subsystem = "windows"]

mod app;
mod cli;
mod config;
mod flyout;
mod monitor;
mod night_mode;
mod overlay;
mod settings_ui;
mod theme;
mod win;
mod worker;

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::mpsc;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyIcon, DispatchMessageW, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    IsChild, IsDialogMessageW, LoadIconW, LoadImageW, RegisterClassExW, SetWindowLongPtrW,
    TranslateMessage, GWLP_USERDATA, IMAGE_ICON, LR_DEFAULTCOLOR, MSG, SM_CXICON, SM_CXSMICON,
    SM_CYICON, SM_CYSMICON, WNDCLASSEXW, WS_OVERLAPPED,
};

use crate::app::App;
use crate::cli::Parsed;
use crate::config::Settings;
use crate::win::{module_instance, wide};

const HOST_TITLE: &str = "Twinkle Lite";
const MUTEX_NAME: &str = "Local\\TwinkleLite.SingleInstance";

fn load_icon(cx: i32, cy: i32) -> *mut c_void {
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

fn close_mutex_and_exit(mutex: *mut c_void, code: i32) -> ! {
    if !mutex.is_null() {
        unsafe {
            CloseHandle(mutex);
        }
    }
    std::process::exit(code);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Help and version never need a running instance.
    if !args.is_empty() {
        if let Ok(parsed) = cli::parse(&args) {
            match parsed {
                Parsed::Help => {
                    cli::print_help();
                    return;
                }
                Parsed::Version => {
                    cli::print_version();
                    return;
                }
                _ => {}
            }
        }
    }

    let mutex_name = wide(MUTEX_NAME);
    let (mutex, last_error) = unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        let error = GetLastError();
        (handle, error)
    };
    if mutex.is_null() {
        cli::print_error("Could not create the single-instance mutex.");
        std::process::exit(1);
    }
    if last_error == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(mutex);
        }
        let forward_args = if args.is_empty() {
            vec!["--Show".to_string()]
        } else {
            args.clone()
        };
        match cli::forward_to_running(&forward_args) {
            Ok(payload) => {
                cli::print_payload(&payload);
                std::process::exit(0);
            }
            Err(error) => {
                cli::print_error(&error);
                std::process::exit(1);
            }
        }
    }

    // This process is the primary instance. Decide what its own arguments mean.
    let mut want_show = false;
    let mut want_settings = false;
    if !args.is_empty() {
        match cli::parse(&args) {
            Ok(Parsed::Show) => want_show = true,
            Ok(Parsed::Settings) => want_settings = true,
            Ok(Parsed::Minimized) => {}
            Ok(Parsed::Quit) => close_mutex_and_exit(mutex, 0),
            Ok(Parsed::List) | Ok(Parsed::Action { .. }) => {
                cli::print_error("Twinkle Lite is not running. Start Twinkle Lite first.");
                close_mutex_and_exit(mutex, 1);
            }
            Ok(Parsed::Help) => {
                cli::print_help();
                close_mutex_and_exit(mutex, 0);
            }
            Ok(Parsed::Version) => {
                cli::print_version();
                close_mutex_and_exit(mutex, 0);
            }
            Err(error) => {
                cli::print_error(&error);
                close_mutex_and_exit(mutex, 1);
            }
        }
    }

    // Common controls (trackbar, buttons, checkboxes) and window classes.
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }
    flyout::register_class();
    settings_ui::register_classes();
    overlay::register_class();

    let icon_small = load_icon(
        unsafe { GetSystemMetrics(SM_CXSMICON) },
        unsafe { GetSystemMetrics(SM_CYSMICON) },
    );
    let icon_big = load_icon(
        unsafe { GetSystemMetrics(SM_CXICON) },
        unsafe { GetSystemMetrics(SM_CYICON) },
    );

    let host_class = wide(cli::HOST_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(app::host_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module_instance(),
        hIcon: icon_big,
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: host_class.as_ptr(),
        hIconSm: icon_small,
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        cli::print_error("Could not register the host window class.");
        if !icon_small.is_null() {
            unsafe {
                DestroyIcon(icon_small);
            }
        }
        if !icon_big.is_null() {
            unsafe {
                DestroyIcon(icon_big);
            }
        }
        close_mutex_and_exit(mutex, 1);
    }

    let host_title = wide(HOST_TITLE);
    let host_hwnd: HWND = unsafe {
        CreateWindowExW(
            0,
            host_class.as_ptr(),
            host_title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module_instance(),
            std::ptr::null(),
        )
    };
    if host_hwnd.is_null() {
        cli::print_error("Could not create the host window.");
        close_mutex_and_exit(mutex, 1);
    }

    let (config, config_needs_backup) = Settings::load();
    let (command_tx, command_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let worker_handle = worker::spawn_worker(host_hwnd, command_rx, event_tx);

    let mut app = Box::new(App::new(
        host_hwnd,
        config,
        config_needs_backup,
        command_tx,
        event_rx,
        worker_handle,
        icon_small,
    ));
    let app_ptr = app.as_mut() as *mut App;
    unsafe {
        SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, app_ptr as isize);
    }

    app.add_tray_icon();
    app.register_hotkeys();
    app.restore_night_mode();
    app.request_auto_scan();
    if want_show {
        app.open_flyout();
    }
    if want_settings {
        app.open_settings();
    }

    let mut exit_code = 0;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            exit_code = 1;
            break;
        }
        let mut handled = false;
        if let Some(state) = app.settings.as_ref() {
            let settings_hwnd = state.hwnd;
            if msg.hwnd == settings_hwnd || unsafe { IsChild(settings_hwnd, msg.hwnd) } != 0 {
                if unsafe { IsDialogMessageW(settings_hwnd, &msg) } != 0 {
                    handled = true;
                }
            }
        }
        if !handled {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    app.shutdown();
    unsafe {
        if GetWindowLongPtrW(host_hwnd, GWLP_USERDATA) != 0 {
            SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, 0);
        }
        CloseHandle(mutex);
        if !icon_small.is_null() {
            DestroyIcon(icon_small);
        }
        if !icon_big.is_null() {
            DestroyIcon(icon_big);
        }
    }
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}

