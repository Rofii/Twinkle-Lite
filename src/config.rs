//! Persistent settings, hotkey serialization and the HKCU autostart value.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_SZ, RRF_RT_REG_BINARY,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};

use crate::night_mode;
use crate::win::{app_data_dir, from_wide, wide};
use crate::worker::{
    HOTKEY_BRIGHTEN_ID, HOTKEY_COOLER_ID, HOTKEY_DIM_ID, HOTKEY_MONITORS_OFF_ID,
    HOTKEY_NIGHT_MODE_ID, HOTKEY_WARMER_ID,
};

pub const CONFIG_FILE: &str = "settings.ini";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps the on/off switch that Settings > Apps > Startup and
/// Task Manager show for each Run value. No value here means on.
const STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_VALUE: &str = "TwinkleLite";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    Brighten,
    Dim,
    MonitorsOff,
    Warmer,
    Cooler,
    NightModeToggle,
}

impl HotkeyAction {
    pub const COUNT: usize = 6;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Brighten,
        Self::Dim,
        Self::MonitorsOff,
        Self::Warmer,
        Self::Cooler,
        Self::NightModeToggle,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Brighten => 0,
            Self::Dim => 1,
            Self::MonitorsOff => 2,
            Self::Warmer => 3,
            Self::Cooler => 4,
            Self::NightModeToggle => 5,
        }
    }

    pub const fn hotkey_id(self) -> i32 {
        match self {
            Self::Brighten => HOTKEY_BRIGHTEN_ID,
            Self::Dim => HOTKEY_DIM_ID,
            Self::MonitorsOff => HOTKEY_MONITORS_OFF_ID,
            Self::Warmer => HOTKEY_WARMER_ID,
            Self::Cooler => HOTKEY_COOLER_ID,
            Self::NightModeToggle => HOTKEY_NIGHT_MODE_ID,
        }
    }

    pub fn from_hotkey_id(id: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.hotkey_id() == id)
    }

    pub const fn status_label(self) -> &'static str {
        match self {
            Self::Brighten => "Brighten",
            Self::Dim => "Dim",
            Self::MonitorsOff => "Turn off",
            Self::Warmer => "Warmer",
            Self::Cooler => "Cooler",
            Self::NightModeToggle => "Night mode",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

impl Hotkey {
    pub fn new(mods: u32, vk: u32) -> Self {
        Self {
            mods: mods & (MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN),
            vk,
        }
    }

    pub fn default_brighten() -> Self {
        Self::new(MOD_CONTROL | MOD_ALT, VK_UP as u32)
    }

    pub fn default_dim() -> Self {
        Self::new(MOD_CONTROL | MOD_ALT, VK_DOWN as u32)
    }

    pub fn is_modifier_key(vk: u32) -> bool {
        matches!(
            vk,
            v if v == VK_SHIFT as u32
                || v == VK_CONTROL as u32
                || v == VK_MENU as u32
                || v == VK_LWIN as u32
                || v == VK_RWIN as u32
                || (0xA0..=0xA5).contains(&v)
        )
    }

    pub fn is_function_key(vk: u32) -> bool {
        (0x70..=0x87).contains(&vk)
    }

    /// Keys that are safe as a global shortcut without a modifier.
    /// Only function keys are allowed bare so navigation keys are never hijacked.
    pub fn is_allowed_bare_key(vk: u32) -> bool {
        Self::is_function_key(vk)
    }

    pub fn display(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.mods & MOD_CONTROL != 0 {
            parts.push("Ctrl");
        }
        if self.mods & MOD_ALT != 0 {
            parts.push("Alt");
        }
        if self.mods & MOD_SHIFT != 0 {
            parts.push("Shift");
        }
        if self.mods & MOD_WIN != 0 {
            parts.push("Win");
        }
        let key = key_name(self.vk);
        parts.push(&key);
        parts.join("+")
    }

    pub fn parse(text: &str) -> Option<Option<Self>> {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Some(None);
        }
        let mut mods = 0u32;
        let mut key_vk = None;
        for token in trimmed.split('+') {
            let part = token.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods |= MOD_CONTROL,
                "alt" => mods |= MOD_ALT,
                "shift" => mods |= MOD_SHIFT,
                "win" | "windows" | "super" => mods |= MOD_WIN,
                _ => {
                    if key_vk.is_some() {
                        return None;
                    }
                    key_vk = match vk_from_name(part) {
                        Some(vk) => Some(vk),
                        None => return None,
                    };
                }
            }
        }
        let vk = match key_vk {
            Some(vk) => vk,
            None => return None,
        };
        if mods == 0 && !Self::is_allowed_bare_key(vk) {
            return None;
        }
        if vk == 0 || Self::is_modifier_key(vk) || vk == VK_ESCAPE as u32 {
            return None;
        }
        Some(Some(Self::new(mods, vk)))
    }
}

pub fn key_name(vk: u32) -> String {
    match vk {
        v if v == VK_LEFT as u32 => "Left".into(),
        v if v == VK_RIGHT as u32 => "Right".into(),
        v if v == VK_UP as u32 => "Up".into(),
        v if v == VK_DOWN as u32 => "Down".into(),
        v if v == VK_PRIOR as u32 => "PageUp".into(),
        v if v == VK_NEXT as u32 => "PageDown".into(),
        v if v == VK_HOME as u32 => "Home".into(),
        v if v == VK_END as u32 => "End".into(),
        v if v == VK_INSERT as u32 => "Insert".into(),
        v if v == VK_DELETE as u32 => "Delete".into(),
        v if v == VK_SPACE as u32 => "Space".into(),
        v if v == VK_TAB as u32 => "Tab".into(),
        v if v == VK_BACK as u32 => "Backspace".into(),
        v if v == VK_RETURN as u32 => "Enter".into(),
        v if (0x30..=0x39).contains(&v) => char::from_u32(v).unwrap_or('0').to_string(),
        v if (0x41..=0x5A).contains(&v) => char::from_u32(v).unwrap_or('A').to_string(),
        v if (0x70..=0x87).contains(&v) => format!("F{}", v - 0x6F),
        0xBA => "Semicolon".into(),
        0xBB => "Equals".into(),
        0xBC => "Comma".into(),
        0xBD => "Minus".into(),
        0xBE => "Period".into(),
        0xBF => "Slash".into(),
        0xC0 => "Backtick".into(),
        0xDB => "LeftBracket".into(),
        0xDC => "Backslash".into(),
        0xDD => "RightBracket".into(),
        0xDE => "Quote".into(),
        v => format!("VK_0x{v:02X}"),
    }
}

pub fn vk_from_name(name: &str) -> Option<u32> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "left" => return Some(VK_LEFT as u32),
        "right" => return Some(VK_RIGHT as u32),
        "up" => return Some(VK_UP as u32),
        "down" => return Some(VK_DOWN as u32),
        "pageup" | "pgup" => return Some(VK_PRIOR as u32),
        "pagedown" | "pgdn" => return Some(VK_NEXT as u32),
        "home" => return Some(VK_HOME as u32),
        "end" => return Some(VK_END as u32),
        "insert" | "ins" => return Some(VK_INSERT as u32),
        "delete" | "del" => return Some(VK_DELETE as u32),
        "space" => return Some(VK_SPACE as u32),
        "tab" => return Some(VK_TAB as u32),
        "backspace" => return Some(VK_BACK as u32),
        "enter" | "return" => return Some(VK_RETURN as u32),
        "semicolon" => return Some(0xBA),
        "equals" | "equal" => return Some(0xBB),
        "comma" => return Some(0xBC),
        "minus" => return Some(0xBD),
        "period" | "dot" => return Some(0xBE),
        "slash" => return Some(0xBF),
        "backtick" | "grave" => return Some(0xC0),
        "leftbracket" => return Some(0xDB),
        "backslash" => return Some(0xDC),
        "rightbracket" => return Some(0xDD),
        "quote" => return Some(0xDE),
        _ => {}
    }
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    if lower.starts_with("vk_0x") {
        return u32::from_str_radix(&lower[5..], 16).ok();
    }
    let chars: Vec<char> = name.trim().chars().collect();
    if chars.len() == 1 {
        let c = chars[0].to_ascii_uppercase();
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    None
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayPref {
    pub name: Option<String>,
    pub brightness: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub step: u8,
    pub hotkey_brighten: Option<Hotkey>,
    pub hotkey_dim: Option<Hotkey>,
    pub hotkey_monitors_off: Option<Hotkey>,
    pub night_mode_kelvin: u16,
    /// Whether the user last left night mode on, so launch can turn it back on.
    pub night_mode_on: bool,
    pub hotkey_warmer: Option<Hotkey>,
    pub hotkey_cooler: Option<Hotkey>,
    pub hotkey_night_mode: Option<Hotkey>,
    pub restore_brightness: bool,
    pub show_overlay: bool,
    pub displays: BTreeMap<String, DisplayPref>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            step: 10,
            hotkey_brighten: Some(Hotkey::default_brighten()),
            hotkey_dim: Some(Hotkey::default_dim()),
            hotkey_monitors_off: None,
            night_mode_kelvin: night_mode::DEFAULT_KELVIN,
            night_mode_on: false,
            hotkey_warmer: None,
            hotkey_cooler: None,
            hotkey_night_mode: None,
            restore_brightness: true,
            show_overlay: true,
            displays: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn hotkey(&self, action: HotkeyAction) -> Option<Hotkey> {
        match action {
            HotkeyAction::Brighten => self.hotkey_brighten,
            HotkeyAction::Dim => self.hotkey_dim,
            HotkeyAction::MonitorsOff => self.hotkey_monitors_off,
            HotkeyAction::Warmer => self.hotkey_warmer,
            HotkeyAction::Cooler => self.hotkey_cooler,
            HotkeyAction::NightModeToggle => self.hotkey_night_mode,
        }
    }

    pub fn set_hotkey(&mut self, action: HotkeyAction, value: Option<Hotkey>) {
        match action {
            HotkeyAction::Brighten => self.hotkey_brighten = value,
            HotkeyAction::Dim => self.hotkey_dim = value,
            HotkeyAction::MonitorsOff => self.hotkey_monitors_off = value,
            HotkeyAction::Warmer => self.hotkey_warmer = value,
            HotkeyAction::Cooler => self.hotkey_cooler = value,
            HotkeyAction::NightModeToggle => self.hotkey_night_mode = value,
        }
    }

    pub fn reset_general(&mut self) {
        let displays = std::mem::take(&mut self.displays);
        *self = Self::default();
        self.displays = displays;
    }

    pub fn config_path() -> PathBuf {
        app_data_dir().join(CONFIG_FILE)
    }

    /// Load settings. The second value is true when the file on disk holds data
    /// that could not be read exactly, so it must be backed up before a save.
    pub fn load() -> (Self, bool) {
        Self::load_from(&Self::config_path())
    }

    fn load_from(path: &Path) -> (Self, bool) {
        let mut attempts = 0;
        loop {
            match fs::read(path) {
                Ok(bytes) => {
                    let (text, exact) = decode_ini(&bytes);
                    return (Self::from_ini(&text), !exact);
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return (Self::default(), false);
                }
                Err(error) => {
                    // Another program may hold the file open for a moment.
                    attempts += 1;
                    if attempts >= 5 {
                        eprintln!("Twinkle Lite: could not read settings: {error}");
                        return (Self::default(), true);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    /// Keep the current file as `settings.ini.bak` before it is replaced.
    pub fn backup_existing() -> Result<(), String> {
        backup_file(&Self::config_path())
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Could not create config folder: {e}"))?;
        }
        let tmp = path.with_extension("ini.tmp");
        fs::write(&tmp, self.to_ini()).map_err(|e| format!("Could not write settings: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("Could not replace settings: {e}"))?;
        Ok(())
    }

    pub fn to_ini(&self) -> String {
        let mut out = String::new();
        out.push_str("[General]\r\n");
        out.push_str(&format!("Step={}\r\n", self.step));
        out.push_str(&format!(
            "HotkeyBrighten={}\r\n",
            self.hotkey_brighten.map(|h| h.display()).unwrap_or_default()
        ));
        out.push_str(&format!(
            "HotkeyDim={}\r\n",
            self.hotkey_dim.map(|h| h.display()).unwrap_or_default()
        ));
        out.push_str(&format!(
            "HotkeyMonitorsOff={}\r\n",
            self.hotkey_monitors_off
                .map(|h| h.display())
                .unwrap_or_default()
        ));
        out.push_str(&format!(
            "NightModeKelvin={}\r\n",
            night_mode::normalize_saved_kelvin(self.night_mode_kelvin)
        ));
        out.push_str(&format!(
            "NightModeOn={}\r\n",
            if self.night_mode_on { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "HotkeyWarmer={}\r\n",
            self.hotkey_warmer.map(|h| h.display()).unwrap_or_default()
        ));
        out.push_str(&format!(
            "HotkeyCooler={}\r\n",
            self.hotkey_cooler.map(|h| h.display()).unwrap_or_default()
        ));
        out.push_str(&format!(
            "HotkeyNightMode={}\r\n",
            self.hotkey_night_mode
                .map(|h| h.display())
                .unwrap_or_default()
        ));
        out.push_str(&format!(
            "RestoreBrightness={}\r\n",
            if self.restore_brightness { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "ShowOverlay={}\r\n",
            if self.show_overlay { 1 } else { 0 }
        ));
        for (id, pref) in &self.displays {
            if pref.name.is_none() && pref.brightness.is_none() {
                continue;
            }
            let clean_id = id.replace(['\r', '\n'], "");
            out.push_str(&format!("\r\n[Display: {clean_id}]\r\n"));
            if let Some(brightness) = pref.brightness {
                out.push_str(&format!("Brightness={}\r\n", brightness.min(100)));
            }
            if let Some(name) = &pref.name {
                let clean = name.replace(['\r', '\n', '='], " ").trim().to_string();
                if !clean.is_empty() {
                    out.push_str(&format!("Name={clean}\r\n"));
                }
            }
        }
        out
    }

    pub fn from_ini(text: &str) -> Self {
        let mut settings = Self::default();
        let mut section = String::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = rest.trim().to_string();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            if section.eq_ignore_ascii_case("General") {
                match key {
                    "Step" => {
                        if let Ok(step) = value.parse::<u8>() {
                            settings.step = step.clamp(1, 25);
                        }
                    }
                    "HotkeyBrighten" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_brighten = parsed,
                        None => eprintln!("Ignoring invalid HotkeyBrighten value: {value}"),
                    },
                    "HotkeyDim" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_dim = parsed,
                        None => eprintln!("Ignoring invalid HotkeyDim value: {value}"),
                    },
                    "HotkeyMonitorsOff" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_monitors_off = parsed,
                        None => eprintln!("Ignoring invalid HotkeyMonitorsOff value: {value}"),
                    },
                    "NightModeKelvin" => {
                        if let Ok(kelvin) = value.parse::<u32>() {
                            settings.night_mode_kelvin = night_mode::normalize_saved_kelvin(
                                kelvin.min(u16::MAX as u32) as u16,
                            );
                        } else {
                            settings.night_mode_kelvin = night_mode::DEFAULT_KELVIN;
                        }
                    }
                    "NightModeOn" => {
                        settings.night_mode_on = parse_bool(value).unwrap_or(settings.night_mode_on);
                    }
                    "HotkeyWarmer" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_warmer = parsed,
                        None => eprintln!("Ignoring invalid HotkeyWarmer value: {value}"),
                    },
                    "HotkeyCooler" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_cooler = parsed,
                        None => eprintln!("Ignoring invalid HotkeyCooler value: {value}"),
                    },
                    "HotkeyNightMode" => match Hotkey::parse(value) {
                        Some(parsed) => settings.hotkey_night_mode = parsed,
                        None => eprintln!("Ignoring invalid HotkeyNightMode value: {value}"),
                    },
                    "RestoreBrightness" => {
                        settings.restore_brightness = parse_bool(value).unwrap_or(settings.restore_brightness);
                    }
                    "ShowOverlay" => {
                        settings.show_overlay = parse_bool(value).unwrap_or(settings.show_overlay);
                    }
                    _ => {}
                }
            } else if let Some(id) = section.strip_prefix("Display:") {
                let id = id.trim();
                if id.is_empty() {
                    continue;
                }
                let entry = settings.displays.entry(id.to_string()).or_default();
                match key {
                    "Brightness" => {
                        if let Ok(b) = value.parse::<u8>() {
                            entry.brightness = Some(b.min(100));
                        }
                    }
                    "Name" => {
                        let clean = value.replace(['\r', '\n'], " ").trim().to_string();
                        entry.name = if clean.is_empty() { None } else { Some(clean) };
                    }
                    _ => {}
                }
            }
        }
        // Remove empty entries created by unknown keys.
        settings
            .displays
            .retain(|_, pref| pref.name.is_some() || pref.brightness.is_some());
        settings
    }
}

fn backup_file(path: &Path) -> Result<(), String> {
    let backup = path.with_extension("ini.bak");
    match fs::copy(path, &backup) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        // An unreadable file can sometimes still be renamed.
        Err(_) => fs::rename(path, &backup)
            .map_err(|e| format!("Could not back up unreadable settings: {e}")),
    }
}

/// Decode an INI file saved as UTF-8 (with or without BOM) or UTF-16 with BOM.
/// The second value is false when some bytes had to be replaced.
fn decode_ini(bytes: &[u8]) -> (String, bool) {
    let utf16 = |body: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        match String::from_utf16(&units) {
            Ok(text) => (text, body.len().is_multiple_of(2)),
            Err(_) => (String::from_utf16_lossy(&units), false),
        }
    };
    if let Some(body) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(body, u16::from_le_bytes);
    }
    if let Some(body) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(body, u16::from_be_bytes);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(text) => (text.to_string(), true),
        Err(_) => (String::from_utf8_lossy(body).into_owned(), false),
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub mod autostart {
    use super::*;

    fn current_command() -> String {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "twinkle-lite.exe".to_string());
        format!("\"{exe}\" --minimized")
    }

    /// Windows paths are case-insensitive, so compare the command that way.
    pub(super) fn same_command(stored: &str, expected: &str) -> bool {
        stored.trim().to_lowercase() == expected.to_lowercase()
    }

    /// Windows marks a startup entry as switched off with an odd first byte.
    pub(super) fn is_switched_off(approval: &[u8]) -> bool {
        approval.first().is_some_and(|state| state & 1 == 1)
    }

    /// True only when the Run value starts this executable and Windows has not
    /// switched it off. A value left by a moved or deleted copy counts as off,
    /// so enabling it again repairs it.
    pub fn is_enabled() -> bool {
        stored_command().is_some_and(|command| same_command(&command, &current_command()))
            && !switched_off_in_windows()
    }

    fn switched_off_in_windows() -> bool {
        let key = wide(STARTUP_APPROVED_KEY);
        let name = wide(RUN_VALUE);
        // Windows writes 12 bytes: a state and the time it was switched off.
        let mut buffer = [0u8; 64];
        let mut size = buffer.len() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut _,
                &mut size,
            )
        };
        status == 0 && is_switched_off(&buffer[..size as usize])
    }

    /// Without its own record, Windows treats the startup entry as on.
    fn clear_windows_switch() -> Result<(), String> {
        let key = wide(STARTUP_APPROVED_KEY);
        let name = wide(RUN_VALUE);
        let status =
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if status == 0 || status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!(
                "Windows has Twinkle Lite switched off in Settings > Apps > Startup, and it \
                 could not be switched back on (error {status})."
            ))
        }
    }

    fn stored_command() -> Option<String> {
        let key = wide(RUN_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        };
        if status != 0 {
            return None;
        }
        let name = wide(RUN_VALUE);
        let mut kind = 0u32;
        // Windows limits Run commands to 260 characters; allow for longer values.
        let mut buffer = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buffer.as_mut_ptr() as *mut u8,
                &mut size,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if status != 0 || kind != REG_SZ {
            return None;
        }
        Some(from_wide(&buffer[..size as usize / 2]))
    }

    pub fn set_enabled(enabled: bool) -> Result<(), String> {
        let key = wide(RUN_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(format!("Could not open the startup registry key (error {status})."));
        }
        let name = wide(RUN_VALUE);
        let result = if enabled {
            let command = wide(&current_command());
            let bytes = command.len() * std::mem::size_of::<u16>();
            let status = unsafe {
                RegSetValueExW(
                    hkey,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr() as *const u8,
                    bytes as u32,
                )
            };
            if status == 0 {
                if switched_off_in_windows() {
                    clear_windows_switch()
                } else {
                    Ok(())
                }
            } else {
                Err(format!("Could not enable Start with Windows (error {status})."))
            }
        } else {
            let status = unsafe { RegDeleteValueW(hkey, name.as_ptr()) };
            if status == 0 || status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("Could not disable Start with Windows (error {status})."))
            }
        };
        unsafe {
            RegCloseKey(hkey);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkeys_round_trip() {
        let bright = Hotkey::default_brighten();
        assert_eq!(bright.display(), "Ctrl+Alt+Up");
        assert_eq!(Hotkey::parse("Ctrl+Alt+Up"), Some(Some(bright)));
        let dim = Hotkey::default_dim();
        assert_eq!(dim.display(), "Ctrl+Alt+Down");
        assert_eq!(Hotkey::parse("Ctrl+Alt+Down"), Some(Some(dim)));
    }

    #[test]
    fn hotkey_parse_formats_various_keys() {
        let cases = [
            "Ctrl+Shift+F9",
            "Alt+PageUp",
            "Alt+Win+Left",
            "Ctrl+Alt+Shift+Win+Semicolon",
            "F12",
        ];
        for case in cases {
            let parsed = Hotkey::parse(case).unwrap().unwrap();
            assert_eq!(parsed.display(), case, "round trip {case}");
        }
    }

    #[test]
    fn hotkey_rejects_invalid_values() {
        assert_eq!(Hotkey::parse(""), Some(None));
        assert_eq!(Hotkey::parse("None"), Some(None));
        assert_eq!(Hotkey::parse("A"), None); // bare letter rejected
        assert_eq!(Hotkey::parse("Ctrl+Alt"), None); // only modifiers
        assert_eq!(Hotkey::parse("Ctrl+NotAKey"), None);
        assert_eq!(Hotkey::parse("Ctrl+A+B"), None); // two keys
        assert_eq!(Hotkey::parse("Home"), None); // bare navigation keys rejected
        assert_eq!(Hotkey::parse("End"), None);
        assert_eq!(Hotkey::parse("PageUp"), None);
        assert_eq!(Hotkey::parse("PageDown"), None);
        assert_eq!(Hotkey::parse("Up"), None);
    }

    #[test]
    fn config_round_trip() {
        let mut settings = Settings::default();
        assert_eq!(settings.hotkey_monitors_off, None);
        settings.step = 7;
        settings.hotkey_brighten = Some(Hotkey::parse("Ctrl+Alt+Shift+F9").unwrap().unwrap());
        settings.hotkey_dim = None;
        settings.hotkey_monitors_off = Some(Hotkey::parse("Ctrl+Alt+End").unwrap().unwrap());
        settings.restore_brightness = false;
        settings.show_overlay = true;
        settings.displays.insert(
            r"\\?\DISPLAY#GSM5CE4#5&1ff9c080&0&UID4357#{e6f07b5f}".into(),
            DisplayPref {
                name: Some("Left".into()),
                brightness: Some(42),
            },
        );
        let text = settings.to_ini();
        let loaded = Settings::from_ini(&text);
        assert_eq!(loaded, settings);
        assert!(text.contains("[Display: \\\\?\\DISPLAY#GSM5CE4"));
    }

    #[test]
    fn config_tolerates_bad_lines_and_clamps() {
        let text = "\
not a section
[General]
Step=99
RestoreBrightness=banana
HotkeyBrighten=Ctrl+Alt+Up
HotkeyDim=
HotkeyMonitorsOff=InvalidKey
[Display: id1]
Brightness=250
Name= Desk 
[Unknown]
Foo=Bar
";
        let s = Settings::from_ini(text);
        assert_eq!(s.step, 25);
        assert!(s.restore_brightness);
        assert_eq!(s.hotkey_dim, None);
        assert_eq!(s.hotkey_monitors_off, None);
        assert_eq!(s.displays["id1"].brightness, Some(100));
        assert_eq!(s.displays["id1"].name.as_deref(), Some("Desk"));
    }

    #[test]
    fn decodes_common_encodings() {
        let text = "[General]\r\nStep=7\r\n[Display: id1]\r\nName=Caf\u{e9}\r\n";
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(text.as_bytes());
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        for bytes in [text.as_bytes().to_vec(), bom, utf16] {
            assert_eq!(decode_ini(&bytes), (text.to_string(), true));
        }
        // ANSI text keeps every readable setting and asks for a backup.
        let ansi: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
        let (decoded, exact) = decode_ini(&ansi);
        assert!(!exact);
        let settings = Settings::from_ini(&decoded);
        assert_eq!(settings.step, 7);
        assert!(settings.displays["id1"].name.as_deref().unwrap().starts_with("Caf"));
    }

    #[test]
    fn unreadable_settings_request_a_backup() {
        let dir = std::env::temp_dir().join(format!("twinkle-lite-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(CONFIG_FILE);
        assert_eq!(Settings::load_from(&path), (Settings::default(), false));
        assert!(backup_file(&path).is_ok());
        fs::write(&path, b"[General]\r\nStep=7\r\n;\xE9\r\n").unwrap();
        let (settings, needs_backup) = Settings::load_from(&path);
        assert_eq!((settings.step, needs_backup), (7, true));
        backup_file(&path).unwrap();
        assert_eq!(
            fs::read(dir.join("settings.ini.bak")).unwrap(),
            fs::read(&path).unwrap()
        );
        // A directory in place of the file is an error other than "not found".
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(Settings::load_from(&path), (Settings::default(), true));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn autostart_matches_only_this_executable() {
        let expected = "\"C:\\Apps\\twinkle-lite.exe\" --minimized";
        assert!(autostart::same_command(
            "\"c:\\apps\\Twinkle-Lite.exe\" --minimized",
            expected
        ));
        assert!(!autostart::same_command(
            "\"C:\\Old\\twinkle-lite.exe\" --minimized",
            expected
        ));
        assert!(!autostart::same_command("", expected));
    }

    #[test]
    fn autostart_reads_the_windows_startup_switch() {
        // Switched off, as written by Settings and by Task Manager.
        assert!(autostart::is_switched_off(&[
            0x01, 0, 0, 0, 0x99, 0x2D, 0x8B, 0xC0, 0x39, 0x93, 0xDD, 0x01
        ]));
        assert!(autostart::is_switched_off(&[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        // Switched on, or no usable record.
        assert!(!autostart::is_switched_off(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!autostart::is_switched_off(&[0x00]));
        assert!(!autostart::is_switched_off(&[]));
    }

    #[test]
    fn bare_function_keys_are_valid() {
        let parsed = Hotkey::parse("F9").unwrap().unwrap();
        assert_eq!(parsed.display(), "F9");
        assert_eq!(parsed.mods, 0);
    }

    #[test]
    fn old_ini_defaults_night_mode_fields() {
        let old_ini = "\
[General]
Step=10
HotkeyBrighten=Ctrl+Alt+Up
HotkeyDim=Ctrl+Alt+Down
HotkeyMonitorsOff=
RestoreBrightness=1
ShowOverlay=1
";
        let s = Settings::from_ini(old_ini);
        assert_eq!(s.night_mode_kelvin, 4000);
        assert_eq!(s.hotkey_warmer, None);
        assert_eq!(s.hotkey_cooler, None);
        assert_eq!(s.hotkey_night_mode, None);
    }

    #[test]
    fn night_mode_on_round_trip_and_reset() {
        let mut settings = Settings::default();
        assert!(!settings.night_mode_on);
        settings.night_mode_on = true;
        assert!(Settings::from_ini(&settings.to_ini()).night_mode_on);
        assert!(!Settings::from_ini("[General]\r\nNightModeOn=maybe\r\n").night_mode_on);
        assert!(!Settings::from_ini("[General]\r\nNightModeKelvin=3500\r\n").night_mode_on);
        settings.reset_general();
        assert!(!settings.night_mode_on);
    }

    #[test]
    fn night_mode_ini_round_trip_clamping_and_reset() {
        let mut settings = Settings::default();
        settings.night_mode_kelvin = 3500;
        settings.hotkey_warmer = Some(Hotkey::parse("Ctrl+Alt+Left").unwrap().unwrap());
        settings.hotkey_cooler = Some(Hotkey::parse("Ctrl+Alt+Right").unwrap().unwrap());
        settings.hotkey_night_mode = Some(Hotkey::parse("Ctrl+Alt+N").unwrap().unwrap());
        settings.displays.insert(
            "id-keep".into(),
            DisplayPref {
                name: Some("Main".into()),
                brightness: Some(30),
            },
        );
        let text = settings.to_ini();
        let loaded = Settings::from_ini(&text);
        assert_eq!(loaded, settings);

        // Invalid and out-of-range temperatures.
        let malformed = "[General]\r\nNightModeKelvin=warm\r\nHotkeyWarmer=BadKey\r\n";
        let s = Settings::from_ini(malformed);
        assert_eq!(s.night_mode_kelvin, 4000);
        assert_eq!(s.hotkey_warmer, None);

        let low = Settings::from_ini("[General]\r\nNightModeKelvin=1000\r\n");
        assert_eq!(low.night_mode_kelvin, 2500);

        let high = Settings::from_ini("[General]\r\nNightModeKelvin=6500\r\n");
        assert_eq!(high.night_mode_kelvin, 6250);

        let unaligned = Settings::from_ini("[General]\r\nNightModeKelvin=3900\r\n");
        assert_eq!(unaligned.night_mode_kelvin, 4000);

        // Reset defaults resets night mode settings while preserving displays.
        settings.reset_general();
        assert_eq!(settings.night_mode_kelvin, 4000);
        assert_eq!(settings.hotkey_warmer, None);
        assert_eq!(settings.hotkey_cooler, None);
        assert_eq!(settings.hotkey_night_mode, None);
        assert_eq!(settings.displays["id-keep"].brightness, Some(30));
    }
}
