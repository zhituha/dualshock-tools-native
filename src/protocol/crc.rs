//! Bluetooth CRC used by DualSense / DualShock 4 HID reports.
//!
//! The original web app currently refuses Bluetooth (`reportLen != 63`).
//! Native HID still needs CRC when talking to a DualSense over BT.

/// Seed used by Sony Bluetooth HID reports.
pub const BT_CRC_SEED: u8 = 0xA1; // HID input
pub const BT_CRC_SEED_OUTPUT: u8 = 0xA2;
pub const BT_CRC_SEED_FEATURE: u8 = 0xA3;

pub fn crc32_sony(seed: u8, data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    crc = crc32_byte(crc, seed);
    for &b in data {
        crc = crc32_byte(crc, b);
    }
    !crc
}

fn crc32_byte(mut crc: u32, byte: u8) -> u32 {
    crc ^= u32::from(byte);
    for _ in 0..8 {
        if crc & 1 != 0 {
            crc = (crc >> 1) ^ 0xEDB8_8320;
        } else {
            crc >>= 1;
        }
    }
    crc
}

pub fn append_bt_crc(seed: u8, report_without_crc: &mut Vec<u8>) {
    let crc = crc32_sony(seed, report_without_crc);
    report_without_crc.extend_from_slice(&crc.to_le_bytes());
}

pub fn verify_bt_crc(seed: u8, report: &[u8]) -> bool {
    if report.len() < 5 {
        return false;
    }
    let (body, tail) = report.split_at(report.len() - 4);
    let expected = u32::from_le_bytes(tail.try_into().unwrap());
    crc32_sony(seed, body) == expected
}
