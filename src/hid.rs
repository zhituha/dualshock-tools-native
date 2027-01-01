//! Native HID transport via hidapi. No WebHID, no browser.

use crate::protocol::{is_supported, Model, SONY_VID};
use hidapi::{HidApi, HidDevice};
use std::ffi::CString;
use std::time::{Duration, Instant};
use thiserror::Error;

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
        let rank = |d: &DetectedDevice| {
            if d.usage_page == 0x01 && (d.usage == 0x04 || d.usage == 0x05) {
                0
            } else {
                1
            }
        };
        rank(a).cmp(&rank(b)).then(a.path.cmp(&b.path))
    });
    out.dedup_by(|a, b| a.path == b.path);
    let _ = SONY_VID;
    Ok(out)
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
