//! Native HID transport via hidapi. No WebHID, no browser.

use crate::protocol::{is_supported, Model, PID_DS4_V2, SONY_VID};
use hidapi::{HidApi, HidDevice};
use std::ffi::CString;
use std::time::{Duration, Instant};
use thiserror::Error;

/// DualShock 4 v2 USB exposes the gamepad HID collection on interface 3 (MI_03).
pub const DS4_V2_USB_INTERFACE: i32 = 3;

#[derive(Debug, Error)]
pub enum HidError {
    #[error("HID error: {0}")]
    Hid(#[from] hidapi::HidError),
    #[error("{0}")]
    Msg(String),
    #[error("timed out waiting for feature report 0x{0:02X}")]
    Timeout(u8),
}

#[derive(Debug, Clone)]
pub struct DetectedDevice {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    pub product: Option<String>,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub model: Model,
}

pub struct NativeDevice {
    device: HidDevice,
    pub model: Model,
    pub pid: u16,
    pub path: String,
}

pub fn enumerate() -> Result<Vec<DetectedDevice>, HidError> {
    let api = HidApi::new()?;
    let mut out = Vec::new();
    for info in api.device_list() {
        if !is_supported(info.vendor_id(), info.product_id()) {
            continue;
        }
        let model = match Model::from_pid(info.product_id()) {
            Some(m) => m,
            None => continue,
        };
        // Windows can expose more than one HID collection for the same VID/PID.
        // Keep every matching collection; Connect will fail cleanly on a non-pad path.
        let usage_page = info.usage_page();
        let usage = info.usage();
        let path = info.path().to_string_lossy().into_owned();
        out.push(DetectedDevice {
            path,
            vid: info.vendor_id(),
            pid: info.product_id(),
            serial: info.serial_number().map(|s| s.to_string()),
            product: info.product_string().map(|s| s.to_string()),
            interface: info.interface_number(),
            usage_page,
            usage,
            model,
        });
    }
    out.sort_by(|a, b| {
        collection_rank(a)
            .cmp(&collection_rank(b))
            .then(a.path.cmp(&b.path))
    });
    out.dedup_by(|a, b| a.path == b.path);
    let _ = SONY_VID;
    Ok(out)
}

/// Lower is better. DS4 v2 USB MI_03 / gamepad collections sort first.
pub fn collection_rank(dev: &DetectedDevice) -> u8 {
    collection_rank_parts(dev.pid, dev.interface, dev.usage_page, dev.usage, &dev.path)
}

pub fn collection_rank_parts(
    pid: u16,
    interface: i32,
    usage_page: u16,
    usage: u16,
    path: &str,
) -> u8 {
    let gamepad = usage_page == 0x01 && (usage == 0x04 || usage == 0x05);
    let ds4_v2 = pid == PID_DS4_V2;
    let mi03 = interface == DS4_V2_USB_INTERFACE || path_is_ds4_v2_usb(path);
    match (ds4_v2 && mi03 && gamepad, ds4_v2 && mi03, gamepad, ds4_v2) {
        (true, _, _, _) => 0,
        (_, true, _, _) => 1,
        (_, _, true, true) => 2,
        (_, _, true, _) => 3,
        (_, _, _, true) => 4,
        _ => 5,
    }
}

pub fn path_is_ds4_v2_usb(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("vid_054c") && p.contains("pid_09cc") && p.contains("mi_03")
}

/// Open the selected collection, then fall back to sibling collections of the same VID/PID.
pub fn open_detected(dev: &DetectedDevice) -> Result<NativeDevice, HidError> {
    match NativeDevice::open(&dev.path, dev.model, dev.pid) {
        Ok(opened) => Ok(opened),
        Err(first) => {
            let siblings = enumerate().unwrap_or_default();
            for other in siblings {
                if other.vid == dev.vid && other.pid == dev.pid && other.path != dev.path {
                    if let Ok(opened) = NativeDevice::open(&other.path, other.model, other.pid) {
                        return Ok(opened);
                    }
                }
            }
            Err(first)
        }
    }
}

impl NativeDevice {
    pub fn open(path: &str, model: Model, pid: u16) -> Result<Self, HidError> {
        let api = HidApi::new()?;
        // hidapi paths are ASCII (`\\?\hid#vid_...`) even when the user profile
        // contains Cyrillic. CString still accepts the UTF-8 path hidapi returns.
        let c_path = CString::new(path).map_err(|e| HidError::Msg(e.to_string()))?;
        let device = api.open_path(&c_path)?;
        device.set_blocking_mode(false)?;
        Ok(Self {
            device,
            model,
            pid,
            path: path.to_string(),
        })
    }

    pub fn send_feature(&self, report: &[u8]) -> Result<(), HidError> {
        self.device.send_feature_report(report)?;
        Ok(())
    }

    pub fn get_feature(&self, report_id: u8, len: usize, timeout: Duration) -> Result<Vec<u8>, HidError> {
        let mut buf = vec![0u8; len.max(2)];
        buf[0] = report_id;
        let start = Instant::now();
        loop {
            match self.device.get_feature_report(&mut buf) {
                Ok(n) if n > 0 => {
                    buf.truncate(n);
                    if buf[0] != report_id && n > 0 {
                        // Some stacks omit nothing; keep as returned.
                    }
                    return Ok(buf);
                }
                Ok(_) => {}
                Err(e) => {
                    if start.elapsed() >= timeout {
                        return Err(HidError::Hid(e));
                    }
                }
            }
            if start.elapsed() >= timeout {
                return Err(HidError::Timeout(report_id));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn read_input(&self, timeout_ms: i32) -> Result<Option<Vec<u8>>, HidError> {
        let mut buf = [0u8; 128];
        let n = self.device.read_timeout(&mut buf, timeout_ms)?;
        if n == 0 {
            Ok(None)
        } else {
            Ok(Some(buf[..n].to_vec()))
        }
    }

    /// Wait for one report, then drain every already-queued report and keep the newest.
    /// DualShock 4 USB sends about 250 reports per second. Reading one report per
    /// UI/worker cycle lets the HID queue grow and the live view lag by seconds.
    pub fn read_latest_input(&self, first_timeout_ms: i32) -> Result<Option<Vec<u8>>, HidError> {
        let Some(first) = self.read_input(first_timeout_ms)? else {
            return Ok(None);
        };
        let mut latest = first;
        // Bound the drain so a stuck flood cannot starve command handling.
        for _ in 0..256 {
            match self.read_input(0)? {
                Some(next) => latest = next,
                None => break,
            }
        }
        Ok(Some(latest))
    }
}

/// Keep the last report from a drained batch. Used by tests and by the live path.
pub fn keep_latest_report<T>(reports: impl IntoIterator<Item = T>) -> Option<T> {
    reports.into_iter().last()
}

/// Trait so protocol sessions can run against a mock device in tests.
pub trait HidTransport {
    fn send_feature(&mut self, report: &[u8]) -> Result<(), String>;
    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, String>;
    fn sleep_ms(&mut self, ms: u64);
}

impl HidTransport for NativeDevice {
    fn send_feature(&mut self, report: &[u8]) -> Result<(), String> {
        NativeDevice::send_feature(self, report).map_err(|e| e.to_string())
    }

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, String> {
        NativeDevice::get_feature(self, report_id, len, Duration::from_millis(1500))
            .map_err(|e| e.to_string())
    }

    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}
