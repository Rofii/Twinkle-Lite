//! Display discovery and direct DDC/CI access through dxva2.dll.

use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::{addr_of, read_unaligned};

use windows_sys::Win32::Devices::Display::{
    DestroyPhysicalMonitors, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    GetMonitorBrightness, GetMonitorContrast, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, QueryDisplayConfig, SetMonitorBrightness, SetMonitorContrast,
    SetVCPFeature, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, PHYSICAL_MONITOR, QDC_ONLY_ACTIVE_PATHS,
};
use windows_sys::Win32::Foundation::{GetLastError, BOOL, ERROR_INSUFFICIENT_BUFFER, HANDLE, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};

use crate::win::{from_wide, rect_height, rect_width};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: String,
    pub friendly: String,
    pub device: String,
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
}

impl MonitorInfo {
    pub fn short_device(&self) -> &str {
        self.device.strip_prefix(r"\\.\").unwrap_or(&self.device)
    }

    pub fn title(&self) -> &str {
        if self.friendly.is_empty() {
            "Display"
        } else {
            &self.friendly
        }
    }

    /// True when only the GDI name (`\\.\DISPLAYn`) is known, which can change
    /// between sessions and must not be treated as a stable ID.
    pub fn has_fallback_id(&self) -> bool {
        self.id == self.device
    }
}

#[derive(Clone, Debug)]
pub struct MonitorSnapshot {
    pub info: MonitorInfo,
    pub brightness: u8,
    pub contrast: Option<u8>,
}

struct RawMonitor {
    hmonitor: HMONITOR,
    info: MonitorInfo,
}

struct ContrastRange {
    min: u32,
    max: u32,
    pct: u8,
}

pub struct MonitorHandle {
    pub info: MonitorInfo,
    physical: Vec<PHYSICAL_MONITOR>,
    handle: HANDLE,
    min_b: u32,
    max_b: u32,
    pub brightness: u8,
    contrast: Option<ContrastRange>,
}

// The physical monitor handle is only used by the worker thread that owns it.
// Keeping the type free of a Send impl catches accidental moves to the UI thread.

impl MonitorHandle {
    pub fn open(info: MonitorInfo, hmonitor: HMONITOR) -> Option<Self> {
        unsafe {
            let mut count = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) == 0 || count == 0 {
                return None;
            }
            let mut physical: Vec<PHYSICAL_MONITOR> = vec![std::mem::zeroed(); count as usize];
            if GetPhysicalMonitorsFromHMONITOR(hmonitor, count, physical.as_mut_ptr()) == 0 {
                return None;
            }
            let first = physical.as_ptr();
            let handle = read_unaligned(addr_of!((*first).hPhysicalMonitor));

            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            if GetMonitorBrightness(handle, &mut min, &mut cur, &mut max) == 0 || max <= min {
                DestroyPhysicalMonitors(count, physical.as_ptr());
                return None;
            }
            let brightness = pct_from_raw(cur, min, max);

            let mut contrast = None;
            let (mut cmin, mut ccur, mut cmax) = (0u32, 0u32, 0u32);
            if GetMonitorContrast(handle, &mut cmin, &mut ccur, &mut cmax) != 0 && cmax > cmin {
                contrast = Some(ContrastRange {
                    min: cmin,
                    max: cmax,
                    pct: pct_from_raw(ccur, cmin, cmax),
                });
            }

            Some(Self {
                info,
                physical,
                handle,
                min_b: min,
                max_b: max,
                brightness,
                contrast,
            })
        }
    }

    pub fn snapshot(&self) -> MonitorSnapshot {
        MonitorSnapshot {
            info: self.info.clone(),
            brightness: self.brightness,
            contrast: self.contrast_pct(),
        }
    }

    pub fn contrast_pct(&self) -> Option<u8> {
        self.contrast.as_ref().map(|c| c.pct)
    }

    pub fn set_brightness_pct(&mut self, pct: u8) -> Result<(), String> {
        let pct = pct.min(100);
        let raw = raw_from_pct(pct, self.min_b, self.max_b);
        let ok = unsafe { SetMonitorBrightness(self.handle, raw) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return Err(format!(
                "{} rejected brightness (DDC/CI error {code})",
                self.info.title()
            ));
        }
        self.brightness = pct;
        Ok(())
    }

    pub fn set_contrast_pct(&mut self, pct: u8) -> Result<(), String> {
        let Some(range) = self.contrast.as_mut() else {
            return Err(format!("{} has no contrast control", self.info.title()));
        };
        let pct = pct.min(100);
        let raw = raw_from_pct(pct, range.min, range.max);
        let ok = unsafe { SetMonitorContrast(self.handle, raw) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return Err(format!(
                "{} rejected contrast (DDC/CI error {code})",
                self.info.title()
            ));
        }
        range.pct = pct;
        Ok(())
    }

    pub fn set_vcp(&mut self, code: u8, value: u32) -> Result<(), String> {
        let ok = unsafe { SetVCPFeature(self.handle, code, value) };
        if ok == 0 {
            let error = unsafe { GetLastError() };
            return Err(format!(
                "{} rejected VCP 0x{code:02X} (DDC/CI error {error})",
                self.info.title()
            ));
        }
        if code == 0x10 || code == 0x12 {
            self.read_hardware_values();
        }
        Ok(())
    }

    /// Re-read structured brightness/contrast after a raw VCP write.
    pub fn read_hardware_values(&mut self) {
        unsafe {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            if GetMonitorBrightness(self.handle, &mut min, &mut cur, &mut max) != 0 && max > min {
                self.brightness = pct_from_raw(cur, min, max);
            }
            let (mut cmin, mut ccur, mut cmax) = (0u32, 0u32, 0u32);
            if GetMonitorContrast(self.handle, &mut cmin, &mut ccur, &mut cmax) != 0 && cmax > cmin {
                if let Some(range) = self.contrast.as_mut() {
                    range.pct = pct_from_raw(ccur, cmin, cmax);
                } else {
                    self.contrast = Some(ContrastRange {
                        min: cmin,
                        max: cmax,
                        pct: pct_from_raw(ccur, cmin, cmax),
                    });
                }
            }
        }
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        if !self.physical.is_empty() {
            unsafe {
                DestroyPhysicalMonitors(self.physical.len() as u32, self.physical.as_ptr());
            }
        }
    }
}

pub fn enumerate_monitor_handles() -> Vec<(MonitorInfo, HMONITOR)> {
    let mut raw: Vec<(HMONITOR, String, RECT)> = Vec::new();
    unsafe {
        let ok = EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(enum_monitor_callback),
            (&mut raw as *mut Vec<(HMONITOR, String, RECT)>) as LPARAM,
        );
        if ok == 0 {
            return Vec::new();
        }
    }

    let config = display_config_map();
    let mut monitors: Vec<RawMonitor> = Vec::new();
    for (hmonitor, device, rect) in raw {
        let (friendly, id) = match config.get(&device) {
            Some((friendly, path)) => (friendly.clone(), path.clone()),
            None => (String::new(), device.clone()),
        };
        monitors.push(RawMonitor {
            hmonitor,
            info: MonitorInfo {
                id,
                friendly,
                device,
                width: rect_width(&rect),
                height: rect_height(&rect),
                left: rect.left,
                top: rect.top,
            },
        });
    }
    // Left-to-right, then top-to-bottom, then by GDI device name for a stable order.
    monitors.sort_by(|a, b| {
        a.info
            .left
            .cmp(&b.info.left)
            .then(a.info.top.cmp(&b.info.top))
            .then(a.info.device.cmp(&b.info.device))
    });
    monitors.into_iter().map(|m| (m.info, m.hmonitor)).collect()
}

unsafe extern "system" fn enum_monitor_callback(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<(HMONITOR, String, RECT)>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info as *mut _ as *mut MONITORINFO) != 0 {
        list.push((
            hmonitor,
            from_wide(&info.szDevice),
            info.monitorInfo.rcMonitor,
        ));
    }
    1
}

fn active_display_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    // The topology can change between the two calls; retry with fresh sizes.
    for _ in 0..4 {
        unsafe {
            let (mut path_count, mut mode_count) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != 0
                || path_count == 0
            {
                break;
            }
            let mut paths =
                vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); path_count as usize];
            let mut modes =
                vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); mode_count as usize];
            let status = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            );
            if status == 0 {
                paths.truncate(path_count as usize);
                return paths;
            }
            if status != ERROR_INSUFFICIENT_BUFFER {
                break;
            }
        }
    }
    Vec::new()
}

/// Map `\\.\DISPLAYn` to (friendly name, stable monitor device path).
fn display_config_map() -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    unsafe {
        for path in &active_display_paths() {
            let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId = path.sourceInfo.adapterId;
            source.header.id = path.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                continue;
            }
            let device = from_wide(&source.viewGdiDeviceName);
            if device.is_empty() {
                continue;
            }

            let mut target: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
            target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId = path.targetInfo.adapterId;
            target.header.id = path.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                continue;
            }
            let friendly = from_wide(&target.monitorFriendlyDeviceName);
            let path_id = from_wide(&target.monitorDevicePath);
            if path_id.is_empty() {
                continue;
            }
            map.insert(device, (friendly, path_id));
        }
    }
    map
}

pub fn pct_from_raw(current: u32, min: u32, max: u32) -> u8 {
    if max <= min {
        return 0;
    }
    let fraction = current.saturating_sub(min) as f64 / (max - min) as f64;
    (fraction * 100.0).round().clamp(0.0, 100.0) as u8
}

pub fn raw_from_pct(pct: u8, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let pct = pct.min(100) as f64 / 100.0;
    min + (pct * (max - min) as f64).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_scaling() {
        assert_eq!(pct_from_raw(0, 0, 100), 0);
        assert_eq!(pct_from_raw(30, 0, 100), 30);
        assert_eq!(pct_from_raw(100, 0, 100), 100);
        assert_eq!(pct_from_raw(25, 0, 50), 50);
        assert_eq!(pct_from_raw(55, 10, 100), 50);
        assert_eq!(pct_from_raw(4, 4, 95), 0);
        assert_eq!(pct_from_raw(95, 4, 95), 100);
        assert_eq!(pct_from_raw(500, 0, 100), 100);
    }

    #[test]
    fn raw_round_trip() {
        assert_eq!(raw_from_pct(50, 0, 100), 50);
        assert_eq!(raw_from_pct(50, 0, 50), 25);
        assert_eq!(raw_from_pct(50, 10, 100), 55);
        assert_eq!(raw_from_pct(0, 4, 95), 4);
        assert_eq!(raw_from_pct(100, 4, 95), 95);
        assert_eq!(raw_from_pct(200, 0, 100), 100);
        for pct in 0..=100u8 {
            let raw = raw_from_pct(pct, 10, 100);
            let back = pct_from_raw(raw, 10, 100);
            assert!((back as i32 - pct as i32).abs() <= 1, "pct {pct} -> {raw} -> {back}");
        }
    }
}
