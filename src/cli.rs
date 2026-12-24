//! Command-line parsing and the single-instance IPC protocol.

use std::ffi::c_void;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::LPARAM;
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA,
};

use crate::win::wide;

pub const HOST_CLASS: &str = "TwinkleLite.Host";
pub const COPYDATA_MAGIC: usize = 0x5457_4C54; // "TWLT"
/// `WM_COPYDATA` results: rejected (0), accepted (1), or temporarily busy
/// because a menu or message box is open (2).
pub const COPYDATA_ACCEPTED: isize = 1;
pub const COPYDATA_BUSY: isize = 2;
const BUSY_RETRY: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    All,
    Num(u32),
    Id(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliOp {
    Set(u8),
    Offset(i32),
    Vcp { code: u8, value: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Help,
    Version,
    List,
    Show,
    Settings,
    Quit,
    Minimized,
    Action {
        selector: Selector,
        op: CliOp,
        overlay: bool,
        panel: bool,
    },
}

#[derive(Clone, Debug)]
pub struct ListDisplay {
    pub num: usize,
    pub id: String,
    pub name: String,
    pub brightness: u8,
    pub contrast: Option<u8>,
}

fn parse_number(value: &str) -> Result<u32, String> {
    let trimmed = value.trim();
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).map_err(|_| format!("Invalid number: {value}"))
    } else {
        trimmed
            .parse::<u32>()
            .map_err(|_| format!("Invalid number: {value}"))
    }
}

pub fn parse(args: &[String]) -> Result<Parsed, String> {
    if args.is_empty() {
        return Err("Missing arguments. Use --help for usage.".into());
    }
    let mut selector: Option<Selector> = None;
    let mut op: Option<CliOp> = None;
    let mut overlay = false;
    let mut panel = false;
    let mut list = false;
    let mut show = false;
    let mut settings = false;
    let mut quit = false;
    let mut minimized = false;
    let mut help = false;
    let mut version = false;

    let mut index = 0usize;
    while index < args.len() {
        let raw = &args[index];
        if !raw.starts_with("--") {
            return Err(format!("Unexpected argument: {raw}"));
        }
        let body = &raw[2..];
        let (name, inline) = match body.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (body, None),
        };
        let lname = name.to_ascii_lowercase();
        let needs_value = matches!(
            lname.as_str(),
            "monitornum" | "monitorid" | "set" | "offset" | "vcp"
        );
        let value = if needs_value {
            match inline {
                Some(value) => Some(value),
                None => {
                    index += 1;
                    if index >= args.len() {
                        return Err(format!("Missing value for --{name}."));
                    }
                    Some(args[index].clone())
                }
            }
        } else {
            if inline.is_some() {
                return Err(format!("--{name} does not take a value."));
            }
            None
        };

        match lname.as_str() {
            "list" => list = true,
            "all" => selector = Some(Selector::All),
            "overlay" => overlay = true,
            "panel" => panel = true,
            "show" => show = true,
            "settings" => settings = true,
            "quit" => quit = true,
            "minimized" => minimized = true,
            "help" => help = true,
            "version" => version = true,
            "monitornum" => {
                let n = parse_number(value.as_deref().unwrap_or(""))?;
                if n == 0 {
                    return Err("--MonitorNum starts at 1.".into());
                }
                selector = Some(Selector::Num(n));
            }
            "monitorid" => {
                let id = value.unwrap_or_default();
                if id.trim().is_empty() {
                    return Err("--MonitorID needs a non-empty value.".into());
                }
                selector = Some(Selector::Id(id));
            }
            "set" => {
                let n = parse_number(value.as_deref().unwrap_or(""))?;
                if n > 100 {
                    return Err("--Set must be between 0 and 100.".into());
                }
                op = Some(CliOp::Set(n as u8));
            }
            "offset" => {
                let text = value.unwrap_or_default();
                let n = text
                    .trim()
                    .parse::<i32>()
                    .map_err(|_| format!("Invalid --Offset value: {text}"))?;
                if !(-30..=30).contains(&n) {
                    return Err("--Offset must be between -30 and 30.".into());
                }
                op = Some(CliOp::Offset(n));
            }
            "vcp" => {
                let text = value.unwrap_or_default();
                let (code_text, value_text) = text
                    .split_once(':')
                    .ok_or_else(|| "Use --VCP=CODE:VALUE, for example --VCP=0x12:60.".to_string())?;
                let code = parse_number(code_text)?;
                if code == 0 || code > 0xFF {
                    return Err("VCP code must be between 1 and 255.".into());
                }
                let value = parse_number(value_text)?;
                if value > 0xFFFF {
                    return Err("VCP value must be between 0 and 65535.".into());
                }
                op = Some(CliOp::Vcp {
                    code: code as u8,
                    value,
                });
            }
            _ => return Err(format!("Unknown argument: --{name}")),
        }
        index += 1;
    }

    if help {
        return Ok(Parsed::Help);
    }
    if version {
        return Ok(Parsed::Version);
    }
    if list {
        return Ok(Parsed::List);
    }
    if let Some(selector) = selector {
        let Some(op) = op else {
            return Err("Missing brightness argument (--Set, --Offset or --VCP).".into());
        };
        return Ok(Parsed::Action {
            selector,
            op,
            overlay,
            panel,
        });
    }
    if op.is_some() {
        return Err("Missing monitor argument (--MonitorNum, --MonitorID or --All).".into());
    }
    if quit {
        return Ok(Parsed::Quit);
    }
    if settings {
        return Ok(Parsed::Settings);
    }
    if show || panel {
        return Ok(Parsed::Show);
    }
    if minimized {
        return Ok(Parsed::Minimized);
    }
    if overlay {
        return Err("Missing monitor and brightness arguments for --Overlay.".into());
    }
    Err("Missing monitor argument (--MonitorNum, --MonitorID or --All).".into())
}

pub fn format_list(displays: &[ListDisplay]) -> String {
    let mut blocks = Vec::new();
    for display in displays {
        let mut lines = vec![
            format!("MonitorNum: {}", display.num),
            format!("MonitorID: {}", display.id),
            format!("Name: {}", display.name),
            format!("Brightness: {}", display.brightness),
        ];
        if let Some(contrast) = display.contrast {
            lines.push(format!("Contrast: {contrast}"));
        }
        blocks.push(lines.join("\n"));
    }
    blocks.join("\n\n")
}

pub fn make_reply_path() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "twinkle-lite-{}-{}-{}.reply",
        std::process::id(),
        nanos,
        count
    ))
}

pub fn write_reply(path: &Path, result: Result<&str, &str>) -> io::Result<()> {
    let body = match result {
        Ok(payload) => {
            if payload.is_empty() {
                "OK\n".to_string()
            } else {
                format!("OK\n{payload}\n")
            }
        }
        Err(message) => format!("ERR\n{message}\n"),
    };
    let tmp = path.with_extension("reply.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

pub fn read_reply_file(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Could not read reply: {e}"))?;
    let (status, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let payload = rest.trim_end_matches(['\r', '\n']).to_string();
    if status == "OK" {
        Ok(payload)
    } else if status == "ERR" {
        Err(payload)
    } else {
        Err("Invalid reply from Twinkle Lite.".into())
    }
}

fn find_host_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    let class = wide(HOST_CLASS);
    let deadline = Instant::now() + Duration::from_millis(2500);
    loop {
        let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
        if !hwnd.is_null() {
            return Some(hwnd);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// Send arguments to the running host and wait for its reply file.
pub fn forward_to_running(args: &[String]) -> Result<String, String> {
    let Some(hwnd) = find_host_window() else {
        return Err("Twinkle Lite is not running. Start Twinkle Lite first.".into());
    };
    let reply_path = make_reply_path();
    let payload = format!(
        "{}\n{}",
        reply_path.to_string_lossy(),
        args.join("\0")
    );
    let payload_w = wide(&payload);
    let cds = COPYDATASTRUCT {
        dwData: COPYDATA_MAGIC,
        cbData: (payload_w.len() * std::mem::size_of::<u16>()) as u32,
        lpData: payload_w.as_ptr() as *mut c_void,
    };
    let mut result = 0usize;
    let busy_deadline = Instant::now() + BUSY_RETRY;
    let sent = loop {
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                0,
                &cds as *const COPYDATASTRUCT as LPARAM,
                SMTO_ABORTIFHUNG,
                10000,
                &mut result,
            )
        };
        if sent == 0 || result as isize != COPYDATA_BUSY {
            break sent;
        }
        if Instant::now() >= busy_deadline {
            return Err(
                "Twinkle Lite is busy because its menu or a message box is open. Close it and try again."
                    .into(),
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if sent == 0 || result == 0 {
        let _ = fs::remove_file(&reply_path);
        return Err("Could not send the command to Twinkle Lite.".into());
    }
    let deadline = Instant::now() + Duration::from_millis(15000);
    loop {
        if reply_path.exists() {
            let parsed = read_reply_file(&reply_path);
            let _ = fs::remove_file(&reply_path);
            let _ = fs::remove_file(reply_path.with_extension("reply.tmp"));
            return parsed;
        }
        if Instant::now() >= deadline {
            let _ = fs::remove_file(&reply_path);
            let _ = fs::remove_file(reply_path.with_extension("reply.tmp"));
            return Err("Timed out waiting for Twinkle Lite.".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub fn help_text() -> &'static str {
    concat!(
        "Twinkle Lite ",
        env!("CARGO_PKG_VERSION"),
        " - native monitor brightness for Windows

Usage:
  twinkle-lite.exe [--minimized | --show | --settings | --quit]

When Twinkle Lite is running, send commands to it:
  --List                     List detected DDC/CI displays and values
  --MonitorNum=N             Select display N (starts at 1, left to right)
  --MonitorID=TEXT           Select a display by part of its stable ID, or by its
                             exact device name (for example DISPLAY1)
  --All                      Select every display
  --Set=0..100               Set brightness percentage
  --Offset=-30..30           Adjust brightness by a percentage offset
  --VCP=CODE:VALUE           Send a raw DDC/CI VCP value (decimal or 0x hex,
                             code 1..255, value 0..65535)
  --Overlay                  Show the on-screen level after changing
  --Panel                    Open the brightness panel after changing
  --Show                     Open the brightness panel
  --Settings                 Open the settings window
  --Minimized                Start in the tray without opening a window
  --Quit                     Exit Twinkle Lite
  --Version                  Print version
  --Help                     Show this help

Examples:
  twinkle-lite.exe --List
  twinkle-lite.exe --MonitorNum=1 --Set=45
  twinkle-lite.exe --All --Offset=-10 --Overlay
  twinkle-lite.exe --MonitorID=UID4357 --VCP=0x12:60
"
    )
}

/// Attach to the parent console when stdout/stderr are not redirected, so
/// help, version and CLI replies are visible when run from a terminal.
fn ensure_console_output() {
    let invalid = |handle: *mut c_void| handle.is_null() || handle as isize == -1;
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        let err = GetStdHandle(STD_ERROR_HANDLE);
        if invalid(out) && invalid(err) {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn print_help() {
    ensure_console_output();
    let _ = io::stdout().write_all(help_text().as_bytes());
    let _ = io::stdout().flush();
}

pub fn print_version() {
    ensure_console_output();
    let _ = writeln!(io::stdout(), "Twinkle Lite {}", env!("CARGO_PKG_VERSION"));
}

pub fn print_payload(payload: &str) {
    if payload.is_empty() {
        return;
    }
    ensure_console_output();
    let mut out = io::stdout();
    let _ = writeln!(out, "{payload}");
    let _ = out.flush();
}

pub fn print_error(message: &str) {
    ensure_console_output();
    let _ = writeln!(io::stderr(), "error: {message}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_list_and_help() {
        assert_eq!(parse(&args(&["--List"])).unwrap(), Parsed::List);
        assert_eq!(parse(&args(&["--help"])).unwrap(), Parsed::Help);
        assert_eq!(parse(&args(&["--version"])).unwrap(), Parsed::Version);
        assert_eq!(parse(&args(&["--Show"])).unwrap(), Parsed::Show);
        assert_eq!(parse(&args(&["--Settings"])).unwrap(), Parsed::Settings);
        assert_eq!(parse(&args(&["--Quit"])).unwrap(), Parsed::Quit);
    }

    #[test]
    fn help_text_uses_package_version() {
        let first = help_text().lines().next().unwrap();
        assert!(first.starts_with(concat!("Twinkle Lite ", env!("CARGO_PKG_VERSION"), " ")));
    }

    #[test]
    fn parses_set_and_offset() {
        let parsed = parse(&args(&["--MonitorNum=2", "--Set=45", "--Overlay"])).unwrap();
        assert_eq!(
            parsed,
            Parsed::Action {
                selector: Selector::Num(2),
                op: CliOp::Set(45),
                overlay: true,
                panel: false,
            }
        );
        let parsed = parse(&args(&["--All", "--Offset", "-30", "--Panel"])).unwrap();
        assert_eq!(
            parsed,
            Parsed::Action {
                selector: Selector::All,
                op: CliOp::Offset(-30),
                overlay: false,
                panel: true,
            }
        );
    }

    #[test]
    fn parses_monitor_id_with_spaces() {
        let parsed = parse(&args(&["--MonitorID", "UID 4357", "--Set", "70"])).unwrap();
        match parsed {
            Parsed::Action { selector, op, .. } => {
                assert_eq!(selector, Selector::Id("UID 4357".into()));
                assert_eq!(op, CliOp::Set(70));
            }
            _ => panic!("expected action"),
        }
    }

    #[test]
    fn parses_vcp_decimal_and_hex() {
        let parsed = parse(&args(&["--MonitorNum=1", "--VCP=0x12:60"])).unwrap();
        match parsed {
            Parsed::Action { op, .. } => {
                assert_eq!(
                    op,
                    CliOp::Vcp {
                        code: 0x12,
                        value: 60
                    }
                );
            }
            _ => panic!("expected action"),
        }
        let parsed = parse(&args(&["--All", "--VCP=214:0x100"])).unwrap();
        match parsed {
            Parsed::Action { op, .. } => {
                assert_eq!(
                    op,
                    CliOp::Vcp {
                        code: 214,
                        value: 256
                    }
                );
            }
            _ => panic!("expected action"),
        }
    }

    #[test]
    fn later_selectors_and_ops_override() {
        let parsed = parse(&args(&[
            "--MonitorNum=1",
            "--Set=10",
            "--All",
            "--VCP=0x10:50",
        ]))
        .unwrap();
        assert_eq!(
            parsed,
            Parsed::Action {
                selector: Selector::All,
                op: CliOp::Vcp {
                    code: 0x10,
                    value: 50
                },
                overlay: false,
                panel: false,
            }
        );
    }

    #[test]
    fn rejects_missing_and_bad_arguments() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["--Set=50"])).is_err());
        assert!(parse(&args(&["--All"])).is_err());
        assert!(parse(&args(&["--All", "--Set=101"])).is_err());
        assert!(parse(&args(&["--All", "--Set=-1"])).is_err());
        assert!(parse(&args(&["--MonitorNum=0", "--Set=10"])).is_err());
        assert!(parse(&args(&["--All", "--Offset=abc"])).is_err());
        assert!(parse(&args(&["--All", "--VCP=0x12"])).is_err());
        assert!(parse(&args(&["--All", "--VCP=0x00:5"])).is_err());
        assert!(parse(&args(&["--All", "--VCP=0x12:5:6"])).is_err());
        assert!(parse(&args(&["--All", "--VCP=0x12:65536"])).is_err());
        assert!(parse(&args(&["--All", "--VCP=0x12:0xFFFF"])).is_ok());
        assert!(parse(&args(&["--Bogus"])).is_err());
        assert!(parse(&args(&["plain"])).is_err());
        assert!(parse(&args(&["--List=1"])).is_err());
    }

    #[test]
    fn rejects_out_of_range_offset() {
        assert!(parse(&args(&["--All", "--Offset=31"])).is_err());
        assert!(parse(&args(&["--All", "--Offset=-31"])).is_err());
        assert!(parse(&args(&["--All", "--Offset=30"])).is_ok());
        assert!(parse(&args(&["--All", "--Offset=-30"])).is_ok());
    }

    #[test]
    fn formats_list_blocks() {
        let text = format_list(&[
            ListDisplay {
                num: 1,
                id: r"\\?\DISPLAY#A".into(),
                name: "LG (DISPLAY1)".into(),
                brightness: 30,
                contrast: Some(70),
            },
            ListDisplay {
                num: 2,
                id: r"\\?\DISPLAY#B".into(),
                name: "LG (DISPLAY2)".into(),
                brightness: 45,
                contrast: None,
            },
        ]);
        assert!(text.contains("MonitorNum: 1"));
        assert!(text.contains("Contrast: 70"));
        assert!(text.contains("\n\nMonitorNum: 2"));
        assert!(!text.contains("Contrast: 0"));
    }
}
