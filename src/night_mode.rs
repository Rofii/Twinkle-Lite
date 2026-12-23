//! Manual desktop-wide warmth filter (night mode) using the Windows
//! Magnification API color matrix.
//!
//! All adjustments are derived directly from the original baseline matrix
//! (never by multiplying successive adjustments), verified via readback, and
//! released with `MagUninitialize` whenever the filter is off or ownership is
//! lost.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError, BOOL, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Magnification::MAGCOLOREFFECT;

use crate::win::wide;

pub const MIN_KELVIN: u16 = 2500;
pub const MAX_WARM_KELVIN: u16 = 6250;
pub const OFF_KELVIN: u16 = 6500;
pub const STEP_KELVIN: u16 = 250;
pub const DEFAULT_KELVIN: u16 = 4000;

/// Maximum per-element difference allowed when matching read-back 5x5 matrices.
pub const MATRIX_TOLERANCE: f32 = 1e-4;

pub type ColorMatrix = [f32; 25];

pub const IDENTITY_MATRIX: ColorMatrix = [
    1.0, 0.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Reproducible RGB channel gains for 2500 K–6500 K in 250 K steps, derived
/// from Tanner Helland's Planckian locus approximation and normalized to unity
/// at 6500 K so 6500 K represents unfiltered desktop color.
///
/// Formula before normalization (t = K / 100):
///   R(K) = 255
///   G(K) = clamp(99.4708025861 * ln(t) - 161.1195681661, 0, 255)
///   B(K) = clamp(138.5177312231 * ln(t - 10) - 305.0447927307, 0, 255)
/// Gain(K) = [R(K)/R(6500), G(K)/G(6500), B(K)/B(6500)] rounded to 4 decimals.
pub const KELVIN_GAIN_TABLE: [(u16, [f32; 3]); 17] = [
    (2500, [1.0000, 0.6260, 0.2802]),
    (2750, [1.0000, 0.6633, 0.3656]),
    (3000, [1.0000, 0.6973, 0.4396]),
    (3250, [1.0000, 0.7287, 0.5048]),
    (3500, [1.0000, 0.7577, 0.5632]),
    (3750, [1.0000, 0.7847, 0.6160]),
    (4000, [1.0000, 0.8099, 0.6642]),
    (4250, [1.0000, 0.8337, 0.7086]),
    (4500, [1.0000, 0.8561, 0.7496]),
    (4750, [1.0000, 0.8772, 0.7878]),
    (5000, [1.0000, 0.8973, 0.8236]),
    (5250, [1.0000, 0.9164, 0.8572]),
    (5500, [1.0000, 0.9346, 0.8888]),
    (5750, [1.0000, 0.9520, 0.9188]),
    (6000, [1.0000, 0.9687, 0.9472]),
    (6250, [1.0000, 0.9846, 0.9742]),
    (6500, [1.0000, 1.0000, 1.0000]),
];

const CONFLICT_EXISTING: &str =
    "Another color filter is active. Twinkle Lite left it untouched.";
const CONFLICT_TAKEN_OVER: &str =
    "Another app changed the color filter. Twinkle Lite left it untouched.";

/// Clamp a saved warm target to 2500–6250 K and round to the nearest 250 K step.
pub fn normalize_saved_kelvin(kelvin: u16) -> u16 {
    let clamped = kelvin.clamp(MIN_KELVIN, MAX_WARM_KELVIN);
    let offset = clamped - MIN_KELVIN;
    let steps = (offset + STEP_KELVIN / 2) / STEP_KELVIN;
    (MIN_KELVIN + steps * STEP_KELVIN).min(MAX_WARM_KELVIN)
}

/// Look up the normalized RGB gains for a Kelvin target (2500–6500 K).
pub fn rgb_gains(kelvin: u16) -> [f32; 3] {
    if kelvin >= OFF_KELVIN {
        return [1.0, 1.0, 1.0];
    }
    let normalized = normalize_saved_kelvin(kelvin);
    let index = ((normalized - MIN_KELVIN) / STEP_KELVIN) as usize;
    KELVIN_GAIN_TABLE[index].1
}

/// Derive a 5x5 color matrix directly from `baseline` by scaling the RGB output
/// columns while preserving alpha, black offset, and the homogeneous coordinate.
pub fn matrix_from_baseline(baseline: &ColorMatrix, kelvin: u16) -> ColorMatrix {
    let [r, g, b] = rgb_gains(kelvin);
    let mut out = *baseline;
    for row in 0..5 {
        let base = row * 5;
        out[base] *= r;
        out[base + 1] *= g;
        out[base + 2] *= b;
    }
    out
}

pub fn matrices_match(a: &ColorMatrix, b: &ColorMatrix, tolerance: f32) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(&x, &y)| x.is_finite() && y.is_finite() && (x - y).abs() <= tolerance)
}

pub fn is_identity(matrix: &ColorMatrix, tolerance: f32) -> bool {
    matrices_match(matrix, &IDENTITY_MATRIX, tolerance)
}

pub fn format_overlay_active(kelvin: u16) -> String {
    format!("Night mode · {kelvin} K")
}

pub const OVERLAY_OFF_TEXT: &str = "Night mode off";

pub trait ColorBackend {
    fn initialize(&mut self) -> Result<(), String>;
    fn uninitialize(&mut self);
    fn get_color_effect(&self) -> Result<ColorMatrix, String>;
    fn set_color_effect(&mut self, matrix: &ColorMatrix) -> Result<(), String>;
}

type MagInitFn = unsafe extern "system" fn() -> BOOL;
type MagUninitFn = unsafe extern "system" fn() -> BOOL;
type MagGetEffectFn = unsafe extern "system" fn(*mut MAGCOLOREFFECT) -> BOOL;
type MagSetEffectFn = unsafe extern "system" fn(*const MAGCOLOREFFECT) -> BOOL;

/// On-demand Win32 Magnification API adapter. Loads `Magnification.dll` only
/// while night mode is active so idle startup memory stays untouched.
pub struct Win32ColorBackend {
    module: HMODULE,
    initialized: bool,
    mag_uninit: Option<MagUninitFn>,
    mag_get: Option<MagGetEffectFn>,
    mag_set: Option<MagSetEffectFn>,
}

impl Default for Win32ColorBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32ColorBackend {
    pub fn new() -> Self {
        Self {
            module: null_mut(),
            initialized: false,
            mag_uninit: None,
            mag_get: None,
            mag_set: None,
        }
    }

    fn unload_module(&mut self) {
        self.mag_uninit = None;
        self.mag_get = None;
        self.mag_set = None;
        if !self.module.is_null() {
            unsafe {
                FreeLibrary(self.module);
            }
            self.module = null_mut();
        }
    }
}

impl Drop for Win32ColorBackend {
    fn drop(&mut self) {
        self.uninitialize();
    }
}

impl ColorBackend for Win32ColorBackend {
    fn initialize(&mut self) -> Result<(), String> {
        if self.initialized {
            return Ok(());
        }
        let dll = wide("Magnification.dll");
        let module = unsafe { LoadLibraryW(dll.as_ptr()) };
        if module.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("Could not load Magnification.dll (error {err})."));
        }
        self.module = module;

        let load_proc = |name: &[u8]| -> Option<unsafe extern "system" fn() -> isize> {
            unsafe { GetProcAddress(module, name.as_ptr()) }
        };

        let (Some(p_init), Some(p_uninit), Some(p_get), Some(p_set)) = (
            load_proc(b"MagInitialize\0"),
            load_proc(b"MagUninitialize\0"),
            load_proc(b"MagGetFullscreenColorEffect\0"),
            load_proc(b"MagSetFullscreenColorEffect\0"),
        ) else {
            self.unload_module();
            return Err("Windows Magnification color API is unavailable.".into());
        };

        let mag_init: MagInitFn = unsafe { std::mem::transmute(p_init) };
        let mag_uninit: MagUninitFn = unsafe { std::mem::transmute(p_uninit) };
        let mag_get: MagGetEffectFn = unsafe { std::mem::transmute(p_get) };
        let mag_set: MagSetEffectFn = unsafe { std::mem::transmute(p_set) };

        if unsafe { mag_init() } == 0 {
            let err = unsafe { GetLastError() };
            self.unload_module();
            return Err(format!(
                "Could not initialize Windows Magnification API (error {err})."
            ));
        }

        self.mag_uninit = Some(mag_uninit);
        self.mag_get = Some(mag_get);
        self.mag_set = Some(mag_set);
        self.initialized = true;
        Ok(())
    }

    fn uninitialize(&mut self) {
        if self.initialized {
            if let Some(mag_uninit) = self.mag_uninit {
                unsafe {
                    mag_uninit();
                }
            }
            self.initialized = false;
        }
        self.unload_module();
    }

    fn get_color_effect(&self) -> Result<ColorMatrix, String> {
        let Some(mag_get) = self.mag_get else {
            return Err("Magnification API is not initialized.".into());
        };
        let mut effect = MAGCOLOREFFECT {
            transform: [0.0; 25],
        };
        if unsafe { mag_get(&mut effect) } == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("Could not read desktop color filter (error {err})."));
        }
        Ok(effect.transform)
    }

    fn set_color_effect(&mut self, matrix: &ColorMatrix) -> Result<(), String> {
        let Some(mag_set) = self.mag_set else {
            return Err("Magnification API is not initialized.".into());
        };
        let effect = MAGCOLOREFFECT { transform: *matrix };
        if unsafe { mag_set(&effect) } == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "Could not apply desktop color filter (error {err})."
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionOutcome {
    /// No change required (for example Cooler when already Off).
    NoOp,
    /// Night mode is active at `kelvin` (verified via readback).
    Active {
        kelvin: u16,
        save_kelvin: bool,
    },
    /// Night mode is off and the Magnification API has been released.
    Off,
    /// The change failed or was skipped because another color effect was active.
    Error(String),
}

enum Ownership {
    Owned,
    ClearedExternally,
    TakenOver,
    ReadFailed(String),
}

pub struct NightModeController<B: ColorBackend = Win32ColorBackend> {
    backend: B,
    active_kelvin: Option<u16>,
    baseline: Option<ColorMatrix>,
    last_applied: Option<ColorMatrix>,
    restore_error: Option<String>,
    last_error: Option<String>,
}

impl Default for NightModeController<Win32ColorBackend> {
    fn default() -> Self {
        Self::new(Win32ColorBackend::new())
    }
}

impl<B: ColorBackend> NightModeController<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            active_kelvin: None,
            baseline: None,
            last_applied: None,
            restore_error: None,
            last_error: None,
        }
    }

    pub fn active_kelvin(&self) -> Option<u16> {
        self.active_kelvin
    }

    pub fn is_active(&self) -> bool {
        self.active_kelvin.is_some()
    }

    pub fn has_restore_error(&self) -> bool {
        self.restore_error.is_some()
    }

    /// Whether the Settings "Turn off night mode" button should be enabled.
    pub fn can_turn_off(&self) -> bool {
        self.baseline.is_some() || self.restore_error.is_some()
    }

    /// Error text to display in Settings (retryable restore errors take priority).
    pub fn settings_error(&self) -> Option<&str> {
        self.restore_error
            .as_deref()
            .or(self.last_error.as_deref())
    }

    pub fn clear_transient_error(&mut self) {
        self.last_error = None;
    }

    pub fn status_summary(&self, saved_kelvin: u16) -> String {
        if self.restore_error.is_some() {
            match self.active_kelvin {
                Some(k) => format!("Restore failed ({k} K)"),
                None => "Restore failed".into(),
            }
        } else if let Some(k) = self.active_kelvin {
            format!("Active · {k} K")
        } else {
            let next = normalize_saved_kelvin(saved_kelvin);
            format!("Off · Next: {next} K")
        }
    }

    fn release(&mut self) {
        self.backend.uninitialize();
        self.active_kelvin = None;
        self.baseline = None;
        self.last_applied = None;
        self.restore_error = None;
    }

    fn check_ownership(&self) -> Ownership {
        let (Some(baseline), Some(last_applied)) = (&self.baseline, &self.last_applied) else {
            return Ownership::ClearedExternally;
        };
        match self.backend.get_color_effect() {
            Ok(current) => {
                if matrices_match(&current, last_applied, MATRIX_TOLERANCE) {
                    Ownership::Owned
                } else if matrices_match(&current, baseline, MATRIX_TOLERANCE) {
                    Ownership::ClearedExternally
                } else {
                    Ownership::TakenOver
                }
            }
            Err(error) => Ownership::ReadFailed(error),
        }
    }

    /// Lower the color temperature by 250 K (from Off, start at 6250 K).
    pub fn warmer(&mut self) -> ActionOutcome {
        if self.baseline.is_none() {
            return self.start_warm(MAX_WARM_KELVIN, true);
        }
        match self.check_ownership() {
            Ownership::Owned => {
                let current = self.active_kelvin.unwrap_or(MAX_WARM_KELVIN);
                let target = current.saturating_sub(STEP_KELVIN).max(MIN_KELVIN);
                if target == current && self.restore_error.is_none() {
                    self.last_error = None;
                    return ActionOutcome::Active {
                        kelvin: target,
                        save_kelvin: false,
                    };
                }
                self.apply_warm_owned(target, true)
            }
            Ownership::ClearedExternally => {
                self.release();
                self.start_warm(MAX_WARM_KELVIN, true)
            }
            Ownership::TakenOver => {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                ActionOutcome::Error(CONFLICT_TAKEN_OVER.into())
            }
            Ownership::ReadFailed(error) => {
                self.last_error = Some(error.clone());
                ActionOutcome::Error(error)
            }
        }
    }

    /// Raise the color temperature by 250 K; at 6500 K turn the filter off.
    /// From Off, does nothing.
    pub fn cooler(&mut self) -> ActionOutcome {
        if self.baseline.is_none() {
            return ActionOutcome::NoOp;
        }
        match self.check_ownership() {
            Ownership::Owned => {
                let Some(current) = self.active_kelvin else {
                    return self.restore_and_release_owned(None);
                };
                let target = current.saturating_add(STEP_KELVIN);
                if target >= OFF_KELVIN {
                    self.restore_and_release_owned(None)
                } else {
                    self.apply_warm_owned(target, true)
                }
            }
            Ownership::ClearedExternally => {
                self.release();
                self.last_error = None;
                ActionOutcome::Off
            }
            Ownership::TakenOver => {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                ActionOutcome::Error(CONFLICT_TAKEN_OVER.into())
            }
            Ownership::ReadFailed(error) => {
                self.last_error = Some(error.clone());
                ActionOutcome::Error(error)
            }
        }
    }

    /// Toggle between Off and `saved_kelvin`.
    pub fn toggle(&mut self, saved_kelvin: u16) -> ActionOutcome {
        if self.baseline.is_some() {
            return self.turn_off();
        }
        let target = normalize_saved_kelvin(saved_kelvin);
        self.start_warm(target, target != saved_kelvin)
    }

    /// Directly apply a warm color temperature (`2500–6250 K` in `250 K` steps).
    /// Activates night mode if it is currently off.
    pub fn set_kelvin(&mut self, kelvin: u16) -> ActionOutcome {
        let target = normalize_saved_kelvin(kelvin);
        if self.baseline.is_none() {
            return self.start_warm(target, true);
        }
        match self.check_ownership() {
            Ownership::Owned => {
                if self.active_kelvin == Some(target) && self.restore_error.is_none() {
                    self.last_error = None;
                    return ActionOutcome::NoOp;
                }
                self.apply_warm_owned(target, true)
            }
            Ownership::ClearedExternally => {
                self.release();
                self.start_warm(target, true)
            }
            Ownership::TakenOver => {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                ActionOutcome::Error(CONFLICT_TAKEN_OVER.into())
            }
            Ownership::ReadFailed(error) => {
                self.last_error = Some(error.clone());
                ActionOutcome::Error(error)
            }
        }
    }

    /// Turn off night mode, restoring baseline only if ownership is confirmed.
    pub fn turn_off(&mut self) -> ActionOutcome {
        if self.baseline.is_none() {
            self.last_error = None;
            self.restore_error = None;
            return ActionOutcome::NoOp;
        }
        match self.check_ownership() {
            Ownership::ClearedExternally => {
                self.release();
                self.last_error = None;
                ActionOutcome::Off
            }
            Ownership::Owned => self.restore_and_release_owned(None),
            Ownership::TakenOver => {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                ActionOutcome::Error(CONFLICT_TAKEN_OVER.into())
            }
            Ownership::ReadFailed(error) => {
                let msg = format!(
                    "Could not verify desktop color filter to turn night mode off ({error}). Click Turn off night mode to retry."
                );
                self.restore_error = Some(msg.clone());
                ActionOutcome::Error(msg)
            }
        }
    }

    /// Recheck ownership on display-change and resume events. Returns `true`
    /// if the observed state changed (for example Windows cleared the filter).
    pub fn recheck_ownership(&mut self) -> bool {
        if self.baseline.is_none() {
            return false;
        }
        match self.check_ownership() {
            Ownership::Owned | Ownership::ReadFailed(_) => false,
            Ownership::ClearedExternally => {
                self.release();
                self.last_error = None;
                true
            }
            Ownership::TakenOver => {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                true
            }
        }
    }

    /// Clean up on normal exit or session shutdown. Restores baseline if owned
    /// and always releases the Magnification API before the process exits.
    pub fn shutdown_restore(&mut self) {
        if self.baseline.is_none() {
            return;
        }
        let _ = self.turn_off();
        if self.baseline.is_some() {
            // Process is exiting; ensure MagUninitialize is still called.
            self.release();
        }
    }

    fn start_warm(&mut self, target: u16, save_kelvin: bool) -> ActionOutcome {
        self.last_error = None;
        self.restore_error = None;
        if let Err(error) = self.backend.initialize() {
            self.last_error = Some(error.clone());
            return ActionOutcome::Error(error);
        }
        let baseline = match self.backend.get_color_effect() {
            Ok(matrix) => matrix,
            Err(error) => {
                self.backend.uninitialize();
                self.last_error = Some(error.clone());
                return ActionOutcome::Error(error);
            }
        };
        if !is_identity(&baseline, MATRIX_TOLERANCE) {
            self.backend.uninitialize();
            self.last_error = Some(CONFLICT_EXISTING.into());
            return ActionOutcome::Error(CONFLICT_EXISTING.into());
        }

        let desired = matrix_from_baseline(&baseline, target);
        let write_result = self.backend.set_color_effect(&desired);
        let readback = self.backend.get_color_effect();

        if write_result.is_ok() {
            if let Ok(actual) = &readback {
                if matrices_match(actual, &desired, MATRIX_TOLERANCE) {
                    self.baseline = Some(baseline);
                    self.last_applied = Some(desired);
                    self.active_kelvin = Some(target);
                    self.restore_error = None;
                    self.last_error = None;
                    return ActionOutcome::Active {
                        kelvin: target,
                        save_kelvin,
                    };
                }
            }
        }

        let err_msg = match (write_result, readback) {
            (Err(write_err), Ok(actual)) if matrices_match(&actual, &baseline, MATRIX_TOLERANCE) => {
                self.backend.uninitialize();
                write_err
            }
            (Ok(()), Ok(actual)) if matrices_match(&actual, &baseline, MATRIX_TOLERANCE) => {
                self.backend.uninitialize();
                "Windows did not apply the night mode color filter.".into()
            }
            (_, Ok(_other)) => {
                // Unknown matrix on screen; ownership is not confirmed, so do not overwrite.
                self.backend.uninitialize();
                CONFLICT_TAKEN_OVER.into()
            }
            (Err(write_err), Err(_)) => {
                self.backend.uninitialize();
                write_err
            }
            (Ok(()), Err(read_err)) => {
                // Write succeeded but verification read failed; ownership cannot be confirmed.
                self.backend.uninitialize();
                format!("Could not verify night mode color filter ({read_err}).")
            }
        };
        self.last_error = Some(err_msg.clone());
        ActionOutcome::Error(err_msg)
    }

    fn apply_warm_owned(&mut self, target: u16, save_kelvin: bool) -> ActionOutcome {
        let Some(baseline) = self.baseline else {
            return self.start_warm(target, save_kelvin);
        };
        let Some(prev_applied) = self.last_applied else {
            return self.start_warm(target, save_kelvin);
        };

        let desired = matrix_from_baseline(&baseline, target);
        let write_result = self.backend.set_color_effect(&desired);
        let readback = self.backend.get_color_effect();

        if write_result.is_ok() {
            if let Ok(actual) = &readback {
                if matrices_match(actual, &desired, MATRIX_TOLERANCE) {
                    self.last_applied = Some(desired);
                    self.active_kelvin = Some(target);
                    self.restore_error = None;
                    self.last_error = None;
                    return ActionOutcome::Active {
                        kelvin: target,
                        save_kelvin,
                    };
                }
            }
        }

        let failure_reason = match &write_result {
            Err(err) => err.clone(),
            Ok(()) => match &readback {
                Err(err) => format!("Could not verify night mode color filter ({err})."),
                Ok(_) => "Windows did not apply the night mode color filter.".into(),
            },
        };

        match readback {
            Ok(actual) if matrices_match(&actual, &baseline, MATRIX_TOLERANCE) => {
                self.release();
                self.last_error = Some(failure_reason.clone());
                ActionOutcome::Error(failure_reason)
            }
            Ok(actual) if matrices_match(&actual, &prev_applied, MATRIX_TOLERANCE) => {
                // Ownership is confirmed (screen still holds our previous matrix); restore baseline.
                self.restore_and_release_owned(Some(failure_reason))
            }
            Ok(_) => {
                // Another app took over during the write; relinquish without overwriting.
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                ActionOutcome::Error(CONFLICT_TAKEN_OVER.into())
            }
            Err(_) => {
                // Cannot confirm ownership; keep retryable error so user can retry Off in Settings.
                let msg = format!(
                    "{failure_reason} Click Turn off night mode in Settings to retry restoration."
                );
                self.restore_error = Some(msg.clone());
                ActionOutcome::Error(msg)
            }
        }
    }

    fn restore_and_release_owned(&mut self, cause: Option<String>) -> ActionOutcome {
        let Some(baseline) = self.baseline else {
            self.release();
            return ActionOutcome::Off;
        };
        let prev_applied = self.last_applied;
        let write_result = self.backend.set_color_effect(&baseline);
        let readback = self.backend.get_color_effect();

        if write_result.is_ok() {
            if let Ok(actual) = &readback {
                if matrices_match(actual, &baseline, MATRIX_TOLERANCE) {
                    self.release();
                    if let Some(reason) = cause {
                        let msg = format!("{reason} Night mode was turned off.");
                        self.last_error = Some(msg.clone());
                        return ActionOutcome::Error(msg);
                    }
                    self.last_error = None;
                    return ActionOutcome::Off;
                }
            }
        }

        // If another app took over while restoring, relinquish without retrying over it.
        if let (Ok(actual), Some(prev)) = (&readback, &prev_applied) {
            if !matrices_match(actual, &baseline, MATRIX_TOLERANCE)
                && !matrices_match(actual, prev, MATRIX_TOLERANCE)
            {
                self.release();
                self.last_error = Some(CONFLICT_TAKEN_OVER.into());
                return ActionOutcome::Error(CONFLICT_TAKEN_OVER.into());
            }
        }

        let detail = match (write_result, readback) {
            (Err(e), _) => e,
            (Ok(()), Err(e)) => e,
            (Ok(()), Ok(_)) => "desktop color filter did not return to baseline".into(),
        };
        let msg = match cause {
            Some(reason) => format!(
                "{reason} Could not restore desktop colors ({detail}). Click Turn off night mode to retry."
            ),
            None => format!(
                "Could not restore desktop colors ({detail}). Click Turn off night mode to retry."
            ),
        };
        self.restore_error = Some(msg.clone());
        ActionOutcome::Error(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend {
        initialized: bool,
        init_count: usize,
        uninit_count: usize,
        set_count: usize,
        current: ColorMatrix,
        fail_init: Option<String>,
        fail_get: Option<String>,
        fail_set: Option<String>,
        /// When true, `set_color_effect` returns Ok but leaves `current` unchanged.
        ignore_writes: bool,
        /// Optional matrix injected right after the next `set_color_effect`.
        inject_after_set: Option<ColorMatrix>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                initialized: false,
                init_count: 0,
                uninit_count: 0,
                set_count: 0,
                current: IDENTITY_MATRIX,
                fail_init: None,
                fail_get: None,
                fail_set: None,
                ignore_writes: false,
                inject_after_set: None,
            }
        }
    }

    impl ColorBackend for FakeBackend {
        fn initialize(&mut self) -> Result<(), String> {
            if let Some(err) = &self.fail_init {
                return Err(err.clone());
            }
            self.initialized = true;
            self.init_count += 1;
            Ok(())
        }

        fn uninitialize(&mut self) {
            if self.initialized {
                self.initialized = false;
                self.uninit_count += 1;
            }
        }

        fn get_color_effect(&self) -> Result<ColorMatrix, String> {
            assert!(self.initialized, "get_color_effect called while uninitialized");
            if let Some(err) = &self.fail_get {
                return Err(err.clone());
            }
            Ok(self.current)
        }

        fn set_color_effect(&mut self, matrix: &ColorMatrix) -> Result<(), String> {
            assert!(self.initialized, "set_color_effect called while uninitialized");
            self.set_count += 1;
            if let Some(err) = &self.fail_set {
                return Err(err.clone());
            }
            if !self.ignore_writes {
                self.current = *matrix;
            }
            if let Some(injected) = self.inject_after_set.take() {
                self.current = injected;
            }
            Ok(())
        }
    }

    #[test]
    fn kelvin_normalization_clamps_and_rounds() {
        assert_eq!(normalize_saved_kelvin(1000), 2500);
        assert_eq!(normalize_saved_kelvin(2500), 2500);
        assert_eq!(normalize_saved_kelvin(2624), 2500);
        assert_eq!(normalize_saved_kelvin(2625), 2750);
        assert_eq!(normalize_saved_kelvin(3900), 4000);
        assert_eq!(normalize_saved_kelvin(4000), 4000);
        assert_eq!(normalize_saved_kelvin(6250), 6250);
        assert_eq!(normalize_saved_kelvin(6500), 6250);
        assert_eq!(normalize_saved_kelvin(9000), 6250);
    }

    #[test]
    fn gain_table_and_matrix_invariants() {
        assert_eq!(rgb_gains(6500), [1.0, 1.0, 1.0]);
        assert!(matrices_match(
            &matrix_from_baseline(&IDENTITY_MATRIX, 6500),
            &IDENTITY_MATRIX,
            0.0
        ));

        // Verify monotonicity: as warmth increases (K decreases), R stays 1.0,
        // G and B strictly decrease, and B <= G <= R at every step.
        let mut prev_g = 2.0f32;
        let mut prev_b = 2.0f32;
        for &(k, [r, g, b]) in KELVIN_GAIN_TABLE.iter().rev() {
            assert_eq!(r, 1.0, "red gain at {k} K");
            assert!(g > 0.0 && g <= 1.0, "green bounds at {k} K");
            assert!(b > 0.0 && b <= g, "blue <= green at {k} K");
            assert!(g < prev_g, "green strictly decreases at {k} K");
            assert!(b < prev_b, "blue strictly decreases at {k} K");
            prev_g = g;
            prev_b = b;

            let m = matrix_from_baseline(&IDENTITY_MATRIX, k);
            // Diagonal RGB gains
            assert_eq!(m[0], r);
            assert_eq!(m[6], g);
            assert_eq!(m[12], b);
            // Alpha preserved
            assert_eq!(m[18], 1.0);
            // Homogeneous coordinate preserved
            assert_eq!(m[24], 1.0);
            // Black preserved (translation row 4 is zero for RGB/A)
            assert_eq!(m[20], 0.0);
            assert_eq!(m[21], 0.0);
            assert_eq!(m[22], 0.0);
            assert_eq!(m[23], 0.0);
            // Off-diagonals zero
            for row in 0..5 {
                for col in 0..5 {
                    if row != col {
                        assert_eq!(m[row * 5 + col], 0.0, "off-diagonal ({row},{col}) at {k} K");
                    }
                }
            }
        }
    }

    #[test]
    fn example_sequence_and_bounds() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        let mut saved = DEFAULT_KELVIN;

        // Cooler from Off does nothing and never initializes Magnification API.
        assert_eq!(ctrl.cooler(), ActionOutcome::NoOp);
        assert_eq!(ctrl.backend.init_count, 0);

        // Toggle on -> 4000 K.
        assert_eq!(
            ctrl.toggle(saved),
            ActionOutcome::Active {
                kelvin: 4000,
                save_kelvin: false
            }
        );
        assert_eq!(ctrl.active_kelvin(), Some(4000));

        // Warmer twice -> 3750 K, then 3500 K.
        match ctrl.warmer() {
            ActionOutcome::Active {
                kelvin: 3750,
                save_kelvin: true,
            } => saved = 3750,
            other => panic!("expected 3750 K, got {other:?}"),
        }
        assert_eq!(saved, 3750);
        match ctrl.warmer() {
            ActionOutcome::Active {
                kelvin: 3500,
                save_kelvin: true,
            } => saved = 3500,
            other => panic!("expected 3500 K, got {other:?}"),
        }

        // Toggle off -> Off, API released, remembered warm target stays 3500 K.
        assert_eq!(ctrl.toggle(saved), ActionOutcome::Off);
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.current, IDENTITY_MATRIX);

        // Toggle back on -> 3500 K.
        assert_eq!(
            ctrl.toggle(saved),
            ActionOutcome::Active {
                kelvin: 3500,
                save_kelvin: false
            }
        );
        assert_eq!(ctrl.active_kelvin(), Some(3500));

        // Turn off, then Warmer from Off -> starts at 6250 K.
        assert_eq!(ctrl.turn_off(), ActionOutcome::Off);
        assert_eq!(
            ctrl.warmer(),
            ActionOutcome::Active {
                kelvin: 6250,
                save_kelvin: true
            }
        );
        // Cooler from 6250 K -> 6500 K turns filter off!
        assert_eq!(ctrl.cooler(), ActionOutcome::Off);
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.current, IDENTITY_MATRIX);

        // Clamp at 2500 K.
        assert_eq!(
            ctrl.toggle(2500),
            ActionOutcome::Active {
                kelvin: 2500,
                save_kelvin: false
            }
        );
        assert_eq!(
            ctrl.warmer(),
            ActionOutcome::Active {
                kelvin: 2500,
                save_kelvin: false
            }
        );
        assert_eq!(ctrl.turn_off(), ActionOutcome::Off);
    }

    #[test]
    fn repeated_cycles_have_zero_drift() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        let expected_4000 = matrix_from_baseline(&IDENTITY_MATRIX, 4000);
        let expected_2500 = matrix_from_baseline(&IDENTITY_MATRIX, 2500);

        for _ in 0..50 {
            assert!(matches!(ctrl.toggle(4000), ActionOutcome::Active { kelvin: 4000, .. }));
            assert_eq!(ctrl.backend.current, expected_4000);
            for _ in 0..8 {
                let _ = ctrl.warmer();
            }
            assert_eq!(ctrl.active_kelvin(), Some(2500));
            assert_eq!(ctrl.backend.current, expected_2500);
            for _ in 0..6 {
                let _ = ctrl.cooler();
            }
            assert_eq!(ctrl.active_kelvin(), Some(4000));
            assert_eq!(ctrl.backend.current, expected_4000);
            assert_eq!(ctrl.turn_off(), ActionOutcome::Off);
            assert_eq!(ctrl.backend.current, IDENTITY_MATRIX);
            assert!(!ctrl.backend.initialized);
        }
        assert_eq!(ctrl.backend.init_count, ctrl.backend.uninit_count);
    }

    #[test]
    fn existing_external_filter_is_left_untouched() {
        let mut backend = FakeBackend::new();
        let mut other = IDENTITY_MATRIX;
        other[12] = 0.42;
        backend.current = other;

        let mut ctrl = NightModeController::new(backend);
        assert!(matches!(ctrl.toggle(4000), ActionOutcome::Error(_)));
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.set_count, 0);
        assert_eq!(ctrl.backend.current, other);
    }

    #[test]
    fn external_takeover_relinquishes_without_overwriting() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        assert!(matches!(ctrl.toggle(4000), ActionOutcome::Active { kelvin: 4000, .. }));

        // Another app sets a different color matrix.
        let mut other = IDENTITY_MATRIX;
        other[6] = 0.5;
        other[12] = 0.3;
        ctrl.backend.current = other;
        let writes_before = ctrl.backend.set_count;

        assert!(matches!(ctrl.warmer(), ActionOutcome::Error(_)));
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.set_count, writes_before);
        assert_eq!(ctrl.backend.current, other);
    }

    #[test]
    fn external_clear_on_display_change_shows_off_and_next_toggle_restores() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        assert!(matches!(ctrl.toggle(3500), ActionOutcome::Active { kelvin: 3500, .. }));

        // Windows clears the effect on display change or resume.
        ctrl.backend.current = IDENTITY_MATRIX;
        assert!(ctrl.recheck_ownership());
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert!(ctrl.settings_error().is_none());

        // Next toggle restores the remembered 3500 K target.
        assert_eq!(
            ctrl.toggle(3500),
            ActionOutcome::Active {
                kelvin: 3500,
                save_kelvin: false
            }
        );
        assert_eq!(ctrl.active_kelvin(), Some(3500));
    }

    #[test]
    fn failed_write_verification_restores_when_owned() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        assert!(matches!(ctrl.toggle(4000), ActionOutcome::Active { kelvin: 4000, .. }));

        // Next write silently fails to apply (readback stays at 4000 K -> owned),
        // then subsequent restore succeeds.
        ctrl.backend.fail_set = Some("simulated write failure".into());
        let outcome = ctrl.warmer();
        assert!(matches!(outcome, ActionOutcome::Error(_)));
        // Since fail_set stayed on, restore also failed -> retryable error kept!
        assert!(ctrl.has_restore_error());
        assert!(ctrl.can_turn_off());
        assert!(ctrl.backend.initialized);

        // Once writes work again, retrying Turn Off restores cleanly and releases API.
        ctrl.backend.fail_set = None;
        assert_eq!(ctrl.turn_off(), ActionOutcome::Off);
        assert!(!ctrl.has_restore_error());
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.current, IDENTITY_MATRIX);
    }

    #[test]
    fn failed_write_with_working_restore_turns_off_cleanly() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        assert!(matches!(ctrl.toggle(4000), ActionOutcome::Active { kelvin: 4000, .. }));

        // Simulate another app racing during write: must not overwrite it.
        let mut third_party = IDENTITY_MATRIX;
        third_party[6] = 0.77;
        ctrl.backend.inject_after_set = Some(third_party);

        let outcome = ctrl.warmer();
        assert!(matches!(outcome, ActionOutcome::Error(_)));
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.current, third_party);
    }

    #[test]
    fn failed_restore_is_retryable() {
        let mut ctrl = NightModeController::new(FakeBackend::new());
        assert!(matches!(ctrl.toggle(4000), ActionOutcome::Active { kelvin: 4000, .. }));

        ctrl.backend.ignore_writes = true;
        assert!(matches!(ctrl.turn_off(), ActionOutcome::Error(_)));
        assert!(ctrl.has_restore_error());
        assert!(ctrl.can_turn_off());
        assert!(ctrl.backend.initialized);

        // Retry after backend recovers.
        ctrl.backend.ignore_writes = false;
        assert_eq!(ctrl.turn_off(), ActionOutcome::Off);
        assert!(!ctrl.has_restore_error());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.current, IDENTITY_MATRIX);
    }

    #[test]
    fn set_kelvin_activates_updates_and_respects_ownership() {
        let mut ctrl = NightModeController::new(FakeBackend::new());

        // Setting a Kelvin from Off activates night mode at the normalized target.
        assert_eq!(
            ctrl.set_kelvin(3400),
            ActionOutcome::Active {
                kelvin: 3500,
                save_kelvin: true
            }
        );
        assert_eq!(ctrl.active_kelvin(), Some(3500));
        assert_eq!(
            ctrl.backend.current,
            matrix_from_baseline(&IDENTITY_MATRIX, 3500)
        );

        // Setting the same bucket again is a NoOp (no extra backend write).
        let writes_before = ctrl.backend.set_count;
        assert_eq!(ctrl.set_kelvin(3500), ActionOutcome::NoOp);
        assert_eq!(ctrl.backend.set_count, writes_before);

        // Moving to another Kelvin derives directly from baseline.
        assert_eq!(
            ctrl.set_kelvin(5750),
            ActionOutcome::Active {
                kelvin: 5750,
                save_kelvin: true
            }
        );
        assert_eq!(ctrl.active_kelvin(), Some(5750));
        assert_eq!(
            ctrl.backend.current,
            matrix_from_baseline(&IDENTITY_MATRIX, 5750)
        );

        // External takeover during slider use is respected without overwriting.
        let mut other = IDENTITY_MATRIX;
        other[12] = 0.55;
        ctrl.backend.current = other;
        let writes_before = ctrl.backend.set_count;
        assert!(matches!(ctrl.set_kelvin(3000), ActionOutcome::Error(_)));
        assert!(!ctrl.is_active());
        assert!(!ctrl.backend.initialized);
        assert_eq!(ctrl.backend.set_count, writes_before);
        assert_eq!(ctrl.backend.current, other);
    }
}
