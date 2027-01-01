//! NVS lock / unlock / status / reset command bytes from the original JS.

use super::feature::alloc_feature;
use super::{u32_be, Family, Model};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvStatus {
    pub device: &'static str,
    pub status: NvState,
    pub locked: Option<bool>,
    pub mode: Option<&'static str>,
    pub code: u32,
    pub raw: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvState {
    Locked,
    Unlocked,
    PendingReboot,
    Unknown,
    Error,
}

impl NvStatus {
    pub fn label(&self) -> &'static str {
        match self.status {
            NvState::Locked => "locked",
            NvState::Unlocked => "unlocked",
            NvState::PendingReboot => "pending reboot",
            NvState::Unknown => "unknown",
            NvState::Error => "error",
        }
    }
}

/// DS4: `sendFeatureReport(0xa0, [10, 1, 0])`
pub fn ds4_nvs_lock(model: Model) -> Vec<u8> {
    alloc_feature(model, 0xA0, &[10, 1, 0])
}

/// DS4: `sendFeatureReport(0xa0, [10, 2, 0x3e, 0x71, 0x7f, 0x89])`
pub fn ds4_nvs_unlock(model: Model) -> Vec<u8> {
    alloc_feature(model, 0xA0, &[10, 2, 0x3e, 0x71, 0x7f, 0x89])
}

/// DS4: `sendFeatureReport(0xa0, [4, 1, 0])`
pub fn ds4_reset(model: Model) -> Vec<u8> {
    alloc_feature(model, 0xA0, &[4, 1, 0])
}

/// DS4: `sendFeatureReport(0x08, [0xff, 0, 12])` then GET 0x11
pub fn ds4_nvs_query_cmd(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x08, &[0xff, 0, 12])
}

pub fn parse_ds4_nv_status(report_0x11: &[u8]) -> NvStatus {
    let ret = report_0x11.get(1).copied().unwrap_or(0xff) as u32;
    match ret {
        1 => NvStatus {
            device: "ds4",
            status: NvState::Locked,
            locked: Some(true),
            mode: Some("temporary"),
            code: ret,
            raw: None,
        },
        0 => NvStatus {
            device: "ds4",
            status: NvState::Unlocked,
            locked: Some(false),
            mode: Some("permanent"),
            code: ret,
            raw: None,
        },
        _ => NvStatus {
            device: "ds4",
            status: NvState::Unknown,
            locked: None,
            mode: None,
            code: ret,
            raw: None,
        },
    }
}

/// DS5 / Edge / VR2: `sendFeatureReport(0x80, [3, 1])`
pub fn ds5_nvs_lock(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[3, 1])
}

/// DS5 / Edge / VR2: `sendFeatureReport(0x80, [3, 2, 101, 50, 64, 12])`
pub fn ds5_nvs_unlock(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[3, 2, 101, 50, 64, 12])
}

/// DS5: `sendFeatureReport(0x80, [1, 1])`
pub fn ds5_reset(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[1, 1])
}

/// DS5: `sendFeatureReport(0x80, [3, 3])` then GET 0x81
pub fn ds5_nvs_query_cmd(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[3, 3])
}

pub fn parse_ds5_nv_status(report_0x81: &[u8]) -> NvStatus {
    let ret = u32_be(report_0x81, 1).unwrap_or(0);
    if ret == 0x1501_0100 {
        return NvStatus {
            device: "ds5",
            status: NvState::PendingReboot,
            locked: None,
            mode: None,
            code: 4,
            raw: Some(ret),
        };
    }
    if ret == 0x0303_0201 {
        return NvStatus {
            device: "ds5",
            status: NvState::Locked,
            locked: Some(true),
            mode: Some("temporary"),
            code: 1,
            raw: Some(ret),
        };
    }
    if ret == 0x0303_0200 {
        return NvStatus {
            device: "ds5",
            status: NvState::Unlocked,
            locked: Some(false),
            mode: Some("permanent"),
            code: 0,
            raw: Some(ret),
        };
    }
    if ret == 1 || ret == 2 {
        return NvStatus {
            device: "ds5",
            status: NvState::Unknown,
            locked: None,
            mode: None,
            code: 2,
            raw: Some(ret),
        };
    }
    NvStatus {
        device: "ds5",
        status: NvState::Unknown,
        locked: None,
        mode: None,
        code: ret,
        raw: Some(ret),
    }
}

pub fn nvs_lock_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => ds4_nvs_lock(model),
        Family::Ds5 => ds5_nvs_lock(model),
    }
}

pub fn nvs_unlock_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => ds4_nvs_unlock(model),
        Family::Ds5 => ds5_nvs_unlock(model),
    }
}

pub fn reset_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => ds4_reset(model),
        Family::Ds5 => ds5_reset(model),
    }
}

/// DualSense Edge module commands from `ds5-edge-controller.js`.
pub fn edge_unlock_module(model: Model, index: u8) -> Vec<u8> {
    alloc_feature(model, 0x80, &[21, 6, index, 11])
}

pub fn edge_lock_module(model: Model, index: u8) -> Vec<u8> {
    alloc_feature(model, 0x80, &[21, 4, index, 8])
}

pub fn edge_store_module(model: Model, index: u8) -> Vec<u8> {
    alloc_feature(model, 0x80, &[21, 5, index])
}

pub fn edge_barcode_cmd(model: Model, index: u8) -> Vec<u8> {
    alloc_feature(model, 0x80, &[21, 34, index])
}

pub fn edge_read_finetune(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[12, 4])
}

pub fn ds5_read_finetune(model: Model) -> Vec<u8> {
    alloc_feature(model, 0x80, &[12, 2])
}

pub fn write_finetune(model: Model, data: &[u16; 12]) -> Vec<u8> {
    let mut pkg = Vec::with_capacity(26);
    pkg.extend_from_slice(&[12, 1]);
    for v in data {
        pkg.push((v & 0xff) as u8);
        pkg.push((v >> 8) as u8);
    }
    alloc_feature(model, 0x80, &pkg)
}

pub fn parse_finetune_reply(report_0x81: &[u8]) -> Option<[u16; 12]> {
    if report_0x81.len() < 28 {
        return None;
    }
    let cmd = report_0x81[0];
    let p1 = report_0x81[1];
    let p2 = report_0x81[2];
    let p3 = report_0x81[3];
    if cmd != 129 || p1 != 12 || (p2 != 2 && p2 != 4) || p3 != 2 {
        return None;
    }
    let mut out = [0u16; 12];
    for i in 0..12 {
        let o = 4 + i * 2;
        out[i] = u16::from_le_bytes([report_0x81[o], report_0x81[o + 1]]);
    }
    Some(out)
}
