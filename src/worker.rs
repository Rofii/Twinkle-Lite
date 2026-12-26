//! DDC/CI worker: owns monitor handles and blocks on a command channel.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::monitor::{enumerate_monitor_handles, MonitorHandle, MonitorSnapshot};
use crate::win::WM_WORKER_EVENT;

/// How long brightness hotkeys must pause before their combined change is
/// written. Dials and knobs send one hotkey press per detent.
const HOTKEY_SETTLE: Duration = Duration::from_millis(100);

pub const HOTKEY_BRIGHTEN_ID: i32 = 1;
pub const HOTKEY_DIM_ID: i32 = 2;
pub const HOTKEY_MONITORS_OFF_ID: i32 = 3;
pub const HOTKEY_WARMER_ID: i32 = 4;
pub const HOTKEY_COOLER_ID: i32 = 5;
pub const HOTKEY_NIGHT_MODE_ID: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Panel slider change with its request number.
    Ui(u64),
    Hotkey,
    Cli { overlay: bool, panel: bool },
}

#[derive(Clone, Debug)]
pub struct CliReply {
    pub path: PathBuf,
}

#[derive(Debug)]
pub enum Command {
    Scan {
        generation: u64,
        restore: bool,
        saved: Vec<(String, u8)>,
    },
    SetBrightness {
        ids: Vec<String>,
        pct: u8,
        source: Source,
        response: Option<CliReply>,
    },
    AdjustBrightness {
        ids: Option<Vec<String>>,
        delta: i32,
        source: Source,
        response: Option<CliReply>,
    },
    SetContrast {
        ids: Vec<String>,
        pct: u8,
        source: Source,
        response: Option<CliReply>,
    },
    SetVcp {
        ids: Vec<String>,
        code: u8,
        value: u32,
        source: Source,
        response: Option<CliReply>,
    },
    Shutdown,
}

#[derive(Clone, Debug)]
pub struct ValueUpdate {
    pub id: String,
    pub brightness: Option<u8>,
    pub contrast: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct OverlayInfo {
    pub label: String,
    pub value: Option<u8>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct OpDone {
    pub updates: Vec<ValueUpdate>,
    pub overlay: Option<OverlayInfo>,
    pub error: Option<String>,
    pub response: Option<CliReply>,
    pub source: Source,
}

#[derive(Debug)]
pub enum Event {
    ScanDisplay {
        generation: u64,
        snapshot: MonitorSnapshot,
    },
    ScanFinished {
        generation: u64,
        /// An active display did not open, had no stable ID, or rejected its
        /// brightness restore, so a later scan may do better.
        incomplete: bool,
    },
    OpDone(OpDone),
}

pub fn spawn_worker(
    hwnd: HWND,
    rx: Receiver<Command>,
    event_tx: Sender<Event>,
) -> JoinHandle<()> {
    let hwnd_addr = hwnd as usize;
    std::thread::Builder::new()
        .name("ddc-worker".into())
        .spawn(move || run_worker(hwnd_addr as HWND, rx, event_tx))
        .expect("spawn DDC worker thread")
}

/// Collect the brightness hotkey presses that follow `first` until they pause
/// for `settle`. Any other command ends the burst early and is returned so it
/// still runs after the presses that preceded it.
fn collect_hotkey_burst(
    rx: &Receiver<Command>,
    first: i32,
    settle: Duration,
) -> (Vec<i32>, Option<Command>) {
    let mut deltas = vec![first];
    loop {
        match rx.recv_timeout(settle) {
            Ok(Command::AdjustBrightness {
                ids: None,
                delta,
                source: Source::Hotkey,
                response: None,
            }) => deltas.push(delta),
            Ok(other) => return (deltas, Some(other)),
            // On disconnect, the caller's next `recv` ends the worker.
            Err(_) => return (deltas, None),
        }
    }
}

/// Apply each step in turn, so steps past 0 or 100 are ignored just as they
/// would be if every press were written separately.
fn apply_steps(brightness: u8, deltas: &[i32]) -> u8 {
    deltas.iter().fold(brightness, |value, delta| {
        (value as i32 + delta).clamp(0, 100) as u8
    })
}

fn run_worker(hwnd: HWND, rx: Receiver<Command>, event_tx: Sender<Event>) {
    let mut worker = Worker {
        hwnd,
        tx: event_tx,
        displays: Vec::new(),
        applied: HashMap::new(),
    };
    let mut next = None;
    while let Some(command) = next.take().or_else(|| rx.recv().ok()) {
        match command {
            Command::Shutdown => break,
            Command::Scan {
                generation,
                restore,
                saved,
            } => worker.scan(generation, restore, saved),
            Command::SetBrightness {
                ids,
                pct,
                source,
                response,
            } => worker.set_brightness(&ids, pct, source, response),
            Command::AdjustBrightness {
                ids: None,
                delta,
                source: Source::Hotkey,
                response: None,
            } => {
                let (deltas, other) = collect_hotkey_burst(&rx, delta, HOTKEY_SETTLE);
                next = other;
                worker.adjust_brightness(None, &deltas, Source::Hotkey, None);
            }
            Command::AdjustBrightness {
                ids,
                delta,
                source,
                response,
            } => worker.adjust_brightness(ids.as_deref(), &[delta], source, response),
            Command::SetContrast {
                ids,
                pct,
                source,
                response,
            } => worker.set_contrast(&ids, pct, source, response),
            Command::SetVcp {
                ids,
                code,
                value,
                source,
                response,
            } => worker.set_vcp(&ids, code, value, source, response),
        }
    }
    // Monitor handles are released here by MonitorHandle::drop.
}

struct Worker {
    hwnd: HWND,
    tx: Sender<Event>,
    displays: Vec<MonitorHandle>,
    /// Last brightness this worker set per display. A scan request carries saved
    /// values captured before queued changes ran, so these take precedence.
    applied: HashMap<String, u8>,
}

impl Worker {
    fn emit(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            unsafe {
                PostMessageW(self.hwnd, WM_WORKER_EVENT, 0 as WPARAM, 0 as LPARAM);
            }
        }
    }

    fn scan(&mut self, generation: u64, restore: bool, saved: Vec<(String, u8)>) {
        // Drop old handles before enumerating again.
        self.displays.clear();
        let mut saved: HashMap<String, u8> = saved.into_iter().collect();
        saved.extend(self.applied.iter().map(|(id, pct)| (id.clone(), *pct)));
        let mut incomplete = false;
        for (info, hmonitor) in enumerate_monitor_handles() {
            incomplete |= info.has_fallback_id();
            let Some(mut monitor) = MonitorHandle::open(info, hmonitor) else {
                incomplete = true;
                continue;
            };
            if restore {
                if let Some(&target) = saved.get(monitor.info.id.as_str()) {
                    if target != monitor.brightness {
                        incomplete |= monitor.set_brightness_pct(target).is_err();
                    }
                }
            }
            let snapshot = monitor.snapshot();
            self.displays.push(monitor);
            self.emit(Event::ScanDisplay {
                generation,
                snapshot,
            });
        }
        self.emit(Event::ScanFinished {
            generation,
            incomplete,
        });
    }

    fn find_index(&self, id: &str) -> Option<usize> {
        self.displays.iter().position(|display| display.info.id == id)
    }

    fn remember_brightness(&mut self, index: usize) {
        let display = &self.displays[index];
        self.applied
            .insert(display.info.id.clone(), display.brightness);
    }

    fn update_for(&self, index: usize) -> ValueUpdate {
        let display = &self.displays[index];
        ValueUpdate {
            id: display.info.id.clone(),
            brightness: Some(display.brightness),
            contrast: display.contrast_pct(),
        }
    }

    fn average_brightness_over(&self, indices: &[usize]) -> Option<u8> {
        let values: Vec<u32> = indices
            .iter()
            .filter_map(|&i| self.displays.get(i).map(|d| d.brightness as u32))
            .collect();
        if values.is_empty() {
            None
        } else {
            Some((values.iter().sum::<u32>() as f64 / values.len() as f64).round() as u8)
        }
    }

    fn average_contrast_over(&self, indices: &[usize]) -> Option<u8> {
        let values: Vec<u32> = indices
            .iter()
            .filter_map(|&i| {
                self.displays
                    .get(i)
                    .and_then(|d| d.contrast_pct().map(|pct| pct as u32))
            })
            .collect();
        if values.is_empty() {
            None
        } else {
            Some((values.iter().sum::<u32>() as f64 / values.len() as f64).round() as u8)
        }
    }

    fn finish(
        &self,
        updates: Vec<ValueUpdate>,
        overlay: Option<OverlayInfo>,
        errors: Vec<String>,
        response: Option<CliReply>,
        source: Source,
    ) {
        let error = if errors.is_empty() {
            None
        } else {
            Some(errors.join("; "))
        };
        let overlay = overlay.map(|mut info| {
            if updates.is_empty() {
                if let Some(err) = &error {
                    info.value = None;
                    info.error = Some(err.clone());
                }
            }
            info
        });
        self.emit(Event::OpDone(OpDone {
            updates,
            overlay,
            error,
            response,
            source,
        }));
    }

    fn resolve_targets(&self, ids: &[String]) -> (Vec<usize>, Vec<String>) {
        let mut indices = Vec::new();
        let mut errors = Vec::new();
        for id in ids {
            match self.find_index(id) {
                Some(index) => indices.push(index),
                None => errors.push(format!("Display is no longer connected: {id}")),
            }
        }
        if ids.is_empty() {
            errors.push("No compatible DDC/CI displays detected.".into());
        }
        (indices, errors)
    }

    fn set_brightness(
        &mut self,
        ids: &[String],
        pct: u8,
        source: Source,
        response: Option<CliReply>,
    ) {
        let (indices, mut errors) = self.resolve_targets(ids);
        let mut updates = Vec::new();
        let mut succeeded = Vec::new();
        for index in indices {
            match self.displays[index].set_brightness_pct(pct) {
                Ok(()) => {
                    self.remember_brightness(index);
                    succeeded.push(index);
                    updates.push(self.update_for(index));
                }
                Err(error) => errors.push(error),
            }
        }
        let average = self
            .average_brightness_over(&succeeded)
            .or_else(|| self.average_brightness_over(&(0..self.displays.len()).collect::<Vec<_>>()));
        let overlay = Some(OverlayInfo {
            label: "Brightness".into(),
            value: average,
            error: None,
        });
        self.finish(updates, overlay, errors, response, source);
    }

    fn adjust_brightness(
        &mut self,
        ids: Option<&[String]>,
        deltas: &[i32],
        source: Source,
        response: Option<CliReply>,
    ) {
        let (indices, mut errors) = match ids {
            Some(ids) => self.resolve_targets(ids),
            None => ((0..self.displays.len()).collect(), Vec::new()),
        };
        if ids.is_none() && self.displays.is_empty() {
            errors.push("No compatible DDC/CI displays detected.".into());
        }
        let mut updates = Vec::new();
        let mut succeeded = Vec::new();
        for index in indices {
            let target = apply_steps(self.displays[index].brightness, deltas);
            match self.displays[index].set_brightness_pct(target) {
                Ok(()) => {
                    self.remember_brightness(index);
                    succeeded.push(index);
                    updates.push(self.update_for(index));
                }
                Err(error) => errors.push(error),
            }
        }
        let average = self.average_brightness_over(&succeeded);
        let overlay = Some(OverlayInfo {
            label: "Brightness".into(),
            value: average,
            error: None,
        });
        self.finish(updates, overlay, errors, response, source);
    }

    fn set_contrast(
        &mut self,
        ids: &[String],
        pct: u8,
        source: Source,
        response: Option<CliReply>,
    ) {
        let (indices, mut errors) = self.resolve_targets(ids);
        let mut updates = Vec::new();
        let mut succeeded = Vec::new();
        for index in indices {
            match self.displays[index].set_contrast_pct(pct) {
                Ok(()) => {
                    succeeded.push(index);
                    updates.push(self.update_for(index));
                }
                Err(error) => errors.push(error),
            }
        }
        let average = self.average_contrast_over(&succeeded);
        let overlay = Some(OverlayInfo {
            label: "Contrast".into(),
            value: average,
            error: None,
        });
        self.finish(updates, overlay, errors, response, source);
    }

    fn set_vcp(
        &mut self,
        ids: &[String],
        code: u8,
        value: u32,
        source: Source,
        response: Option<CliReply>,
    ) {
        let (indices, mut errors) = self.resolve_targets(ids);
        let mut updates = Vec::new();
        let mut succeeded = Vec::new();
        for index in indices {
            match self.displays[index].set_vcp(code, value) {
                Ok(()) => {
                    succeeded.push(index);
                    if code == 0x10 || code == 0x12 {
                        self.remember_brightness(index);
                        updates.push(self.update_for(index));
                    }
                }
                Err(error) => errors.push(error),
            }
        }
        let overlay = match code {
            0x10 => Some(OverlayInfo {
                label: "Brightness".into(),
                value: self.average_brightness_over(&succeeded),
                error: None,
            }),
            0x12 => Some(OverlayInfo {
                label: "Contrast".into(),
                value: self.average_contrast_over(&succeeded),
                error: None,
            }),
            _ => Some(OverlayInfo {
                label: format!("VCP 0x{code:02X}"),
                value: None,
                error: None,
            }),
        };
        self.finish(updates, overlay, errors, response, source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn press(delta: i32) -> Command {
        Command::AdjustBrightness {
            ids: None,
            delta,
            source: Source::Hotkey,
            response: None,
        }
    }

    #[test]
    fn hotkey_burst_is_combined() {
        let (tx, rx) = channel();
        for _ in 0..3 {
            tx.send(press(10)).unwrap();
        }
        let (deltas, next) = collect_hotkey_burst(&rx, 10, Duration::from_millis(1));
        assert_eq!(deltas, [10; 4]);
        assert!(next.is_none());
        assert_eq!(apply_steps(10, &deltas), 50);
    }

    #[test]
    fn other_command_ends_burst_in_order() {
        let (tx, rx) = channel();
        tx.send(press(-5)).unwrap();
        tx.send(Command::Shutdown).unwrap();
        tx.send(press(5)).unwrap();
        let (deltas, next) = collect_hotkey_burst(&rx, 5, Duration::from_secs(5));
        assert_eq!(deltas, [5, -5]);
        assert!(matches!(next, Some(Command::Shutdown)));
        assert!(matches!(rx.try_recv(), Ok(Command::AdjustBrightness { delta: 5, .. })));
    }

    #[test]
    fn steps_clamp_individually() {
        assert_eq!(apply_steps(90, &[10, 10, 10, -10]), 90);
        assert_eq!(apply_steps(5, &[-10, -10, 10]), 10);
        assert_eq!(apply_steps(0, &[10; 10]), 100);
    }
}
