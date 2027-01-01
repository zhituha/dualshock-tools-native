//! Feature report IDs, USB sizes (including report ID), and buffer helpers.
//!
//! Sizes come from the USB HID descriptors used by DualShock 4 and DualSense.
//! `alloc_req` in the original JS pads to `reportCount`; hidapi needs the same
//! total length including the report ID.

use super::{Family, Model};

/// USB feature report length including the report ID byte.
pub fn usb_feature_len(model: Model, report_id: u8) -> Option<usize> {
    match model.family() {
        Family::Ds4 => ds4_usb_feature_len(report_id),
        Family::Ds5 => ds5_usb_feature_len(report_id),
    }
}

fn ds4_usb_feature_len(report_id: u8) -> Option<usize> {
    Some(match report_id {
        0x02 => 37,
        0x04 => 37,
        0x08 => 4,
        0x11 => 3,
        0x12 => 16,
        0x81 => 7,
        0x90 => 6,
        0x91 => 4,
        0x92 => 4,
        0xA0 => 7,
        0xA3 => 49,
        _ => return None,
    })
}

fn ds5_usb_feature_len(report_id: u8) -> Option<usize> {
    Some(match report_id {
        0x05 => 41,
        0x08 => 48,
        0x09 => 20,
        0x20 => 64,
        0x22 => 64,
        0x80 => 64,
        0x81 => 64,
        0x82 => 10,
        0x83 => 64,
        _ => return None,
    })
}

/// Build a hidapi/WebHID feature buffer: `[report_id, data..., zero pad]`.
pub fn alloc_feature(model: Model, report_id: u8, data: &[u8]) -> Vec<u8> {
    let total = usb_feature_len(model, report_id).unwrap_or(1 + data.len());
    let mut buf = vec![0u8; total.max(1 + data.len())];
    buf[0] = report_id;
    let copy = data.len().min(buf.len().saturating_sub(1));
    buf[1..1 + copy].copy_from_slice(&data[..copy]);
    buf
}

/// Prepare a GET buffer: first byte is the report ID, rest zeroed.
pub fn alloc_get(model: Model, report_id: u8) -> Vec<u8> {
    let total = usb_feature_len(model, report_id).unwrap_or(64);
    let mut buf = vec![0u8; total.max(2)];
    buf[0] = report_id;
    buf
}

pub fn u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*buf.get(offset)?, *buf.get(offset + 1)?]))
}

pub fn u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *buf.get(offset)?,
        *buf.get(offset + 1)?,
        *buf.get(offset + 2)?,
        *buf.get(offset + 3)?,
    ]))
}

/// Big-endian u32, matching JS `DataView.getUint32(offset, false)`.
pub fn u32_be(buf: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *buf.get(offset)?,
        *buf.get(offset + 1)?,
        *buf.get(offset + 2)?,
        *buf.get(offset + 3)?,
    ]))
}

pub fn ascii_trim(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end])
        .trim_end_matches('\0')
        .to_string()
}

pub fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// MAC formatting from `format_mac_from_view`: six bytes reversed.
pub fn format_mac(buf: &[u8], start: usize) -> Option<String> {
    if buf.len() < start + 6 {
        return None;
    }
    let mut parts = Vec::with_capacity(6);
    for i in 0..6 {
        parts.push(format!("{:02X}", buf[start + (5 - i)]));
    }
    Some(parts.join(":"))
}

pub fn reverse_ascii(s: &str) -> String {
    s.chars().rev().collect()
}
