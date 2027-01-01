//! Controller info decoding: firmware, board model, color, clone heuristics.

use super::feature::{ascii_trim, hex_bytes, reverse_ascii, u16_le, u32_le};
use super::Model;

#[derive(Debug, Clone)]
pub struct InfoItem {
    pub key: String,
    pub value: String,
    pub category: &'static str,
    pub extra: bool,
    pub danger: bool,
}

impl InfoItem {
    pub fn new(key: impl Into<String>, value: impl Into<String>, category: &'static str) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            category,
            extra: false,
            danger: false,
        }
    }

    pub fn extra(mut self) -> Self {
        self.extra = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    pub items: Vec<InfoItem>,
    pub serial: Option<String>,
    pub is_clone: bool,
    pub outdated_firmware: bool,
    pub disable_bits: u32,
    pub pending_reboot: bool,
    pub rare: bool,
}

pub fn ds4_board_model(hw_ver_minor: u16) -> String {
    let a = hw_ver_minor >> 8;
    if a == 0x31 {
        "JDM-001".into()
    } else if a == 0x43 {
        "JDM-011".into()
    } else if a == 0x54 {
        "JDM-030".into()
    } else if (0x64..=0x74).contains(&a) {
        "JDM-040".into()
    } else if (a > 0x80 && a < 0x84) || a == 0x93 {
        "JDM-020".into()
    } else if a == 0xa4 || a == 0x90 || a == 0xa0 {
        "JDM-050".into()
    } else if a == 0xb0 {
        "JDM-055 (Scuf?)".into()
    } else if a == 0xb4 {
        "JDM-055".into()
    } else if ds4_is_rare(hw_ver_minor) {
        "WOW!".into()
    } else {
        "Unknown".into()
    }
}

pub fn ds4_is_rare(hw_ver: u16) -> bool {
    let a = hw_ver >> 8;
    let b = a >> 4;
    (b == 7 && a > 0x74) || (b == 9 && a != 0x93 && a != 0x90)
}

pub fn ds5_board_model(hwinfo: u32) -> String {
    let a = ((hwinfo >> 8) & 0xff) as u8;
    match a {
        0x03 => "BDM-010",
        0x04 => "BDM-020",
        0x05 => "BDM-030",
        0x06 => "BDM-040",
        0x07 | 0x08 => "BDM-050",
        0x09 => "BDM-060R",
        0x11 => "BDM-060M",
        0x13 => "BDM-060X",
        _ => "Unknown",
    }
    .into()
}

pub fn ds5_color(serial: &str) -> &'static str {
    let code = serial.get(4..6).unwrap_or("");
    match code {
        "00" => "White",
        "01" => "Midnight Black",
        "02" => "Cosmic Red",
        "03" => "Nova Pink",
        "04" => "Galactic Purple",
        "05" => "Starlight Blue",
        "06" => "Grey Camouflage",
        "07" => "Volcanic Red",
        "08" => "Sterling Silver",
        "09" => "Cobalt Blue",
        "10" => "Chroma Teal",
        "11" => "Chroma Indigo",
        "12" => "Chroma Pearl",
        "13" => "HyperPop Techno Red",
        "14" => "HyperPop Remix Green",
        "15" => "HyperPop Rhythm Blue",
        "30" => "30th Anniversary",
        "Z1" => "God of War Ragnarok",
        "Z2" => "Spider-Man 2",
        "Z3" => "Astro Bot",
        "Z4" => "Fortnite",
        "Z5" => "Monster Hunter Wilds Limited Edition",
        "Z6" => "The Last of Us",
        "Z7" => "Ghost of Yōtei Gold Limited Edition",
        "Z8" => "Ghost of Yōtei Black Limited Edition",
        "ZA" => "God of War 20th Anniversary",
        "ZB" => "Icon Blue Limited Edition",
        "ZC" => "Astro Bot Joyful Limited Edition",
        "ZD" => "Marathon Limited Edition",
        "ZE" => "Genshin Impact Limited Edition",
        "ZF" => "007 First Light Limited Edition",
        "ZH" => "Grand Theft Auto VI Black Limited Edition",
        "ZI" => "Grand Theft Auto VI White Limited Edition",
        "ZJ" => "Marvel's Wolverine Battle Yellow Limited Edition",
        "ZK" => "Marvel's Wolverine Adamantium Limited Edition",
        "ZM" => "Gran Turismo Limited Edition",
        _ => "Unknown",
    }
}

fn hex16(v: u16) -> String {
    format!("{v:04X}")
}

fn hex32(v: u32) -> String {
    format!("{v:08X}")
}

/// Parse DS4 feature report 0xA3 (49 bytes including ID), matching `ds4-controller.js`.
pub fn parse_ds4_info_a3(report: &[u8]) -> Result<(DeviceInfo, u16), String> {
    if report.len() < 49 {
        let mut info = DeviceInfo::default();
        info.is_clone = report.len() != 49;
        info.items.push(InfoItem::new("Device Type", "clone", "hw").danger());
        return Ok((info, 0));
    }
    if report[0] != 0xA3 {
        return Err("Invalid DS4 info report".into());
    }
    let k1 = ascii_trim(&report[1..0x10]);
    let k2 = ascii_trim(&report[0x10..0x20]);
    let hw_major = u16_le(report, 0x21).unwrap_or(0);
    let hw_minor = u16_le(report, 0x23).unwrap_or(0);
    let sw_major = u32_le(report, 0x25).unwrap_or(0);
    let sw_minor = u16_le(report, 0x29).unwrap_or(0);
    let mut info = DeviceInfo::default();
    info.items.push(InfoItem::new(
        "Build Date",
        format!("{k1} {k2}"),
        "fw",
    ));
    info.items.push(InfoItem::new(
        "HW Version",
        format!("{}:{}", hex16(hw_major), hex16(hw_minor)),
        "hw",
    ));
    info.items.push(InfoItem::new(
        "SW Version",
        format!("{}:{}", hex32(sw_major), hex16(sw_minor)),
        "fw",
    ));
    info.rare = ds4_is_rare(hw_minor);
    Ok((info, hw_minor))
}

#[derive(Debug, Clone)]
pub struct Ds5Firmware {
    pub build_date: String,
    pub build_time: String,
    pub fwtype: u16,
    pub swseries: u16,
    pub hwinfo: u32,
    pub fwversion: u32,
    pub updversion: u16,
    pub unk: u8,
    pub fwversion1: u32,
    pub fwversion2: u32,
    pub fwversion3: u32,
}

pub fn parse_ds5_info_20(report: &[u8]) -> Result<Ds5Firmware, String> {
    if report.len() != 64 || report[0] != 0x20 {
        return Err("Invalid response for ds5_info".into());
    }
    Ok(Ds5Firmware {
        build_date: ascii_trim(&report[1..12]),
        build_time: ascii_trim(&report[12..20]),
        fwtype: u16_le(report, 20).unwrap_or(0),
        swseries: u16_le(report, 22).unwrap_or(0),
        hwinfo: u32_le(report, 24).unwrap_or(0),
        fwversion: u32_le(report, 28).unwrap_or(0),
        updversion: u16_le(report, 44).unwrap_or(0),
        unk: report[46],
        fwversion1: u32_le(report, 48).unwrap_or(0),
        fwversion2: u32_le(report, 52).unwrap_or(0),
        fwversion3: u32_le(report, 56).unwrap_or(0),
    })
}

pub fn ds5_info_items(fw: &Ds5Firmware, serial: &str, is_edge: bool) -> Vec<InfoItem> {
    let mut items = vec![
        InfoItem::new("Serial Number", serial, "hw"),
        InfoItem::new("Color", ds5_color(serial), "hw"),
    ];
    if !is_edge {
        items.push(InfoItem::new("Board Model", ds5_board_model(fw.hwinfo), "hw"));
    }
    items.extend([
        InfoItem::new(
            "FW Build Date",
            format!("{} {}", fw.build_date, fw.build_time),
            "fw",
        ),
        InfoItem::new("FW Type", format!("0x{}", hex16(fw.fwtype)), "fw").extra(),
        InfoItem::new("FW Series", format!("0x{}", hex16(fw.swseries)), "fw").extra(),
        InfoItem::new("HW Model", format!("0x{}", hex32(fw.hwinfo)), "hw").extra(),
        InfoItem::new("FW Version", format!("0x{}", hex32(fw.fwversion)), "fw").extra(),
        InfoItem::new("FW Update", format!("0x{}", hex16(fw.updversion)), "fw").extra(),
        InfoItem::new("FW Update Info", format!("0x{:02X}", fw.unk), "fw").extra(),
        InfoItem::new("SBL FW Version", format!("0x{}", hex32(fw.fwversion1)), "fw").extra(),
        InfoItem::new("Venom FW Version", format!("0x{}", hex32(fw.fwversion2)), "fw").extra(),
        InfoItem::new("Spider FW Version", format!("0x{}", hex32(fw.fwversion3)), "fw").extra(),
    ]);
    items
}

pub fn ds5_build_year(build_date: &str) -> Option<i32> {
    build_date.trim().get(build_date.trim().len().saturating_sub(4)..)?.parse().ok()
}

pub fn ds5_outdated(build_date: &str) -> bool {
    build_date.contains(" 2020") || build_date.contains(" 2021")
}

pub fn decode_system_info(payload: &[u8], decode_text: bool) -> String {
    if decode_text {
        ascii_trim(payload)
    } else {
        hex_bytes(payload)
    }
}

pub fn reverse_pcba(s: &str) -> String {
    reverse_ascii(s)
}

pub fn telemetry_min_update(model: Model) -> u16 {
    if model.is_edge() {
        0x0177
    } else {
        0x0453
    }
}

fn tel_u16(view: &[u8], offset: usize) -> u16 {
    let v = u16_le(view, offset).unwrap_or(0);
    if v == 0xFFFF { 0 } else { v }
}

fn tel_u32(view: &[u8], offset: usize) -> u32 {
    let v = u32_le(view, offset).unwrap_or(0);
    if v == 0xFFFF_FFFF { 0 } else { v }
}

fn tel_u8(view: &[u8], offset: usize) -> u8 {
    let v = view.get(offset).copied().unwrap_or(0);
    if v == 0xFF { 0 } else { v }
}

fn format_duration(total: u32) -> String {
    let days = total / 86400;
    let hours = (total % 86400) / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days}d"));
    }
    if days > 0 || hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if days > 0 || hours > 0 || minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    parts.push(format!("{seconds}s"));
    parts.join(" ")
}

/// `view` is the telemetry block starting at byte 1 of the concatenated pages,
/// matching `new DataView(block.buffer, 1)` in the original JS.
pub fn parse_ds5_telemetry(view: &[u8], edge: bool) -> Vec<InfoItem> {
    if view.len() < 86 {
        return Vec::new();
    }
    let usage = |k: &str, v: String| InfoItem::new(k, v, "usage");
    let error = |k: &str, v: String| InfoItem::new(k, v, "errors");
    let mut items = vec![
        usage("Total Active Time", format_duration(tel_u32(view, 21))),
        usage("Total Charging Time", format_duration(tel_u32(view, 25))),
        usage("Haptics Active Time", format_duration(tel_u32(view, 29))),
        usage(
            "Adaptive Trigger Active Time (L / R)",
            format!(
                "{} / {}",
                format_duration(tel_u32(view, 33)),
                format_duration(tel_u32(view, 37))
            ),
        ),
        usage("Telemetry Record Count", tel_u32(view, 17).to_string()),
        usage("Battery Charge Count", tel_u16(view, 41).to_string()),
        usage("Full Charge Count", tel_u16(view, 60).to_string()),
        usage("Charger Connect Count", tel_u16(view, 55).to_string()),
        usage("USB Connections", tel_u16(view, 66).to_string()),
        usage("Bluetooth Connections", tel_u16(view, 68).to_string()),
        error("Battery Charge Voltage Errors", tel_u8(view, 57).to_string()),
        error("Auth Fail Count", tel_u32(view, 82).to_string()),
    ];
    if !edge && view.len() >= 110 {
        items.push(usage(
            "Left Stick Round Trips (X / Y)",
            format!("{} / {}", tel_u32(view, 86), tel_u32(view, 92)),
        ));
        items.push(usage(
            "Right Stick Round Trips (X / Y)",
            format!("{} / {}", tel_u32(view, 98), tel_u32(view, 104)),
        ));
    }
    items
}

pub fn format_temperature(raw: u16) -> String {
    const BETA: f32 = 3950.0;
    const ADC: f32 = 4096.0;
    if raw as f32 >= ADC {
        return format!("? (raw {raw})");
    }
    let kelvin = 1.0 / (1.0 / 298.15 + ((raw as f32) / (ADC - raw as f32)).ln() / BETA);
    format!("{:.1} °C (raw {raw})", kelvin - 273.15)
}
