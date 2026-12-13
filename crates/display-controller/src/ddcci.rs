use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetMonitorContrast,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR,
    SetMonitorBrightness, SetMonitorContrast,
};
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::core::BOOL;

use wincommon::utf16::from_wide_slice;

#[derive(Debug, Clone)]
pub struct MonitorSnapshot {
    pub index: usize,
    pub device_name: String,
    pub description: String,
    pub brightness: Option<u32>,
    pub contrast: Option<u32>,
}

struct PhysicalMonitorGuard {
    monitors: Vec<PHYSICAL_MONITOR>,
}

impl Drop for PhysicalMonitorGuard {
    fn drop(&mut self) {
        if !self.monitors.is_empty() {
            unsafe {
                DestroyPhysicalMonitors(self.monitors.len() as u32, self.monitors.as_ptr());
            }
        }
    }
}

struct EnumEntry {
    hmonitor: HMONITOR,
    device_name: String,
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = unsafe { &mut *(lparam as *mut Vec<EnumEntry>) };
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let device_name = unsafe {
        if GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _ as *mut _) != 0 {
            from_wide_slice(&info.szDevice)
        } else {
            format!("DISPLAY_{}", list.len())
        }
    };
    list.push(EnumEntry {
        hmonitor,
        device_name,
    });
    1
}

fn enumerate_hmonitors() -> Vec<EnumEntry> {
    let mut entries = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(enum_monitor_proc),
            &mut entries as *mut Vec<EnumEntry> as LPARAM,
        );
    }
    entries
}

fn acquire_physical_monitors(hmonitor: HMONITOR) -> Option<PhysicalMonitorGuard> {
    unsafe {
        let mut count: u32 = 0;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) == 0 || count == 0 {
            return None;
        }
        let mut vec: Vec<PHYSICAL_MONITOR> = vec![std::mem::zeroed(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmonitor, count, vec.as_mut_ptr()) == 0 {
            return None;
        }
        Some(PhysicalMonitorGuard { monitors: vec })
    }
}

fn normalize_to_pct(min: u32, cur: u32, max: u32) -> u32 {
    if max <= min {
        return cur.min(100);
    }
    let clamped = cur.clamp(min, max);
    let num = (clamped - min) as u64 * 100;
    let den = (max - min) as u64;
    ((num + den / 2) / den).min(100) as u32
}

fn pct_to_raw(pct: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let p = pct.min(100) as u64;
    let span = (max - min) as u64;
    min + ((p * span + 50) / 100) as u32
}

fn retry_ddcci<T, F>(mut op: F) -> Option<T>
where
    F: FnMut() -> Option<T>,
{
    for attempt in 0..3 {
        if let Some(val) = op() {
            return Some(val);
        }
        if attempt < 2 {
            thread::sleep(Duration::from_millis(50));
        }
    }
    None
}

fn read_brightness(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<(u32, u32, u32)> {
    retry_ddcci(|| {
        let (mut min, mut cur, mut max) = (0, 0, 0);
        let ok = unsafe { GetMonitorBrightness(handle, &mut min, &mut cur, &mut max) };
        if ok != 0 && max >= min {
            Some((min, cur, max))
        } else {
            None
        }
    })
}

fn read_contrast(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<(u32, u32, u32)> {
    retry_ddcci(|| {
        let (mut min, mut cur, mut max) = (0, 0, 0);
        let ok = unsafe { GetMonitorContrast(handle, &mut min, &mut cur, &mut max) };
        if ok != 0 && max >= min {
            Some((min, cur, max))
        } else {
            None
        }
    })
}

fn write_brightness(handle: windows_sys::Win32::Foundation::HANDLE, pct: u32) -> bool {
    let Some((min, _, max)) = read_brightness(handle) else {
        return false;
    };
    let raw = pct_to_raw(pct, min, max);
    retry_ddcci(|| {
        let ok = unsafe { SetMonitorBrightness(handle, raw) };
        if ok != 0 { Some(()) } else { None }
    })
    .is_some()
}

fn write_contrast(handle: windows_sys::Win32::Foundation::HANDLE, pct: u32) -> bool {
    let Some((min, _, max)) = read_contrast(handle) else {
        return false;
    };
    let raw = pct_to_raw(pct, min, max);
    retry_ddcci(|| {
        let ok = unsafe { SetMonitorContrast(handle, raw) };
        if ok != 0 { Some(()) } else { None }
    })
    .is_some()
}

/// Lists all physical monitors with their current brightness/contrast percentages.
pub fn list_monitors() -> Vec<MonitorSnapshot> {
    let entries = enumerate_hmonitors();
    let mut result = Vec::new();
    let mut index = 0usize;

    for entry in entries {
        let Some(guard) = acquire_physical_monitors(entry.hmonitor) else {
            result.push(MonitorSnapshot {
                index,
                device_name: entry.device_name,
                description: "Generic Display".to_string(),
                brightness: None,
                contrast: None,
            });
            index += 1;
            continue;
        };

        for pm in &guard.monitors {
            let sz_desc = pm.szPhysicalMonitorDescription;
            let desc = from_wide_slice(&sz_desc);
            let brightness = read_brightness(pm.hPhysicalMonitor)
                .map(|(min, cur, max)| normalize_to_pct(min, cur, max));
            let contrast = read_contrast(pm.hPhysicalMonitor)
                .map(|(min, cur, max)| normalize_to_pct(min, cur, max));

            result.push(MonitorSnapshot {
                index,
                device_name: entry.device_name.clone(),
                description: if desc.is_empty() {
                    "Physical Monitor".to_string()
                } else {
                    desc
                },
                brightness,
                contrast,
            });
            index += 1;
        }
    }

    result
}

#[derive(Debug, Clone, Copy)]
pub enum ValueChange {
    Set(u32),
    Delta(i32),
}

pub fn apply_delta(current: u32, change: ValueChange) -> u32 {
    match change {
        ValueChange::Set(v) => v.min(100),
        ValueChange::Delta(d) => (current as i32 + d).clamp(0, 100) as u32,
    }
}

pub fn parse_value_change(s: &str) -> Result<ValueChange, String> {
    let t = s.trim();
    if let Some(rest) = t.strip_prefix('+') {
        let val: i32 = rest
            .parse()
            .map_err(|_| format!("invalid positive delta '{s}'"))?;
        Ok(ValueChange::Delta(val))
    } else if t.starts_with('-') {
        let val: i32 = t
            .parse()
            .map_err(|_| format!("invalid negative delta '{s}'"))?;
        Ok(ValueChange::Delta(val))
    } else {
        let val: u32 = t
            .parse()
            .map_err(|_| format!("invalid percentage '{s}' (expected 0..100 or +N/-N)"))?;
        if val > 100 {
            return Err(format!("percentage out of range 0..100: {val}"));
        }
        Ok(ValueChange::Set(val))
    }
}

/// Applies brightness and/or contrast changes to `target_monitor` (`None` = all monitors).
/// Returns number of DDC/CI monitors successfully updated.
pub fn apply_monitor_changes(
    target_monitor: Option<usize>,
    brightness: Option<ValueChange>,
    contrast: Option<ValueChange>,
) -> usize {
    if brightness.is_none() && contrast.is_none() {
        return 0;
    }

    let entries = enumerate_hmonitors();
    let mut index = 0usize;
    let mut updated = 0usize;

    for entry in entries {
        let Some(guard) = acquire_physical_monitors(entry.hmonitor) else {
            index += 1;
            continue;
        };

        for pm in &guard.monitors {
            let matches = target_monitor.is_none_or(|t| t == index);
            if matches {
                let mut did_any = false;
                if let Some(chg) = brightness {
                    let target_pct = match chg {
                        ValueChange::Set(v) => Some(v.min(100)),
                        ValueChange::Delta(_) => {
                            read_brightness(pm.hPhysicalMonitor).map(|(min, cur, max)| {
                                apply_delta(normalize_to_pct(min, cur, max), chg)
                            })
                        }
                    };
                    if let Some(pct) = target_pct
                        && write_brightness(pm.hPhysicalMonitor, pct)
                    {
                        did_any = true;
                    }
                }

                if brightness.is_some() && contrast.is_some() {
                    thread::sleep(Duration::from_millis(40));
                }

                if let Some(chg) = contrast {
                    let target_pct = match chg {
                        ValueChange::Set(v) => Some(v.min(100)),
                        ValueChange::Delta(_) => {
                            read_contrast(pm.hPhysicalMonitor).map(|(min, cur, max)| {
                                apply_delta(normalize_to_pct(min, cur, max), chg)
                            })
                        }
                    };
                    if let Some(pct) = target_pct
                        && write_contrast(pm.hPhysicalMonitor, pct)
                    {
                        did_any = true;
                    }
                }

                if did_any {
                    updated += 1;
                }
            }
            index += 1;
        }
    }

    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_denormalizes_percentages() {
        assert_eq!(normalize_to_pct(0, 50, 100), 50);
        assert_eq!(normalize_to_pct(20, 60, 100), 50);
        assert_eq!(normalize_to_pct(10, 10, 50), 0);
        assert_eq!(normalize_to_pct(10, 50, 50), 100);
        assert_eq!(pct_to_raw(50, 20, 100), 60);
        assert_eq!(pct_to_raw(0, 20, 100), 20);
        assert_eq!(pct_to_raw(100, 20, 100), 100);
    }

    #[test]
    fn parses_and_clamps_value_changes() {
        match parse_value_change("+15").unwrap() {
            ValueChange::Delta(15) => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_value_change("-20").unwrap() {
            ValueChange::Delta(-20) => {}
            other => panic!("unexpected {other:?}"),
        }
        match parse_value_change("75").unwrap() {
            ValueChange::Set(75) => {}
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse_value_change("101").is_err());

        assert_eq!(apply_delta(95, ValueChange::Delta(10)), 100);
        assert_eq!(apply_delta(5, ValueChange::Delta(-10)), 0);
        assert_eq!(apply_delta(50, ValueChange::Set(120)), 100);
    }
}
