//! Input report parsing. Offsets match the original JS, which uses WebHID
//! payloads *without* the report ID. hidapi includes the report ID, so
//! `normalize_input` strips USB IDs and Bluetooth headers first.

use super::Model;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Unknown,
    Usb,
    Bluetooth,
}

#[derive(Debug, Clone, Default)]
pub struct Stick {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Battery {
    pub charge_level: u8,
    pub cable_connected: bool,
    pub is_charging: bool,
    pub is_error: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TouchPoint {
    pub active: bool,
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// DualShock / DualSense touchpad raw coordinate range used by the original JS.
pub const TOUCH_RAW_W: u16 = 1920;
pub const TOUCH_RAW_H: u16 = 943;

#[derive(Debug, Clone, Default)]
pub struct InputState {
    pub left: Stick,
    pub right: Stick,
    pub l2: u8,
    pub r2: u8,
    pub buttons: Vec<(String, bool)>,
    pub battery: Battery,
    pub gyro: [f32; 3],
    pub accel: [f32; 3],
    pub touch: [TouchPoint; 2],
    pub l2_stop: u8,
    pub r2_stop: u8,
    pub link: Link,
}

impl InputState {
    pub fn pressed(&self, name: &str) -> bool {
        self.buttons.iter().any(|(n, p)| n == name && *p)
    }

    pub fn touchpad_clicked(&self) -> bool {
        self.pressed("touchpad")
    }
}

#[derive(Clone, Copy)]
struct Btn {
    name: &'static str,
    byte: usize,
    mask: u8,
}

const DS4_BUTTONS: &[Btn] = &[
    Btn { name: "square", byte: 4, mask: 0x10 },
    Btn { name: "cross", byte: 4, mask: 0x20 },
    Btn { name: "circle", byte: 4, mask: 0x40 },
    Btn { name: "triangle", byte: 4, mask: 0x80 },
    Btn { name: "l1", byte: 5, mask: 0x01 },
    Btn { name: "r1", byte: 5, mask: 0x02 },
    Btn { name: "l2", byte: 5, mask: 0x04 },
    Btn { name: "r2", byte: 5, mask: 0x08 },
    Btn { name: "share", byte: 5, mask: 0x10 },
    Btn { name: "options", byte: 5, mask: 0x20 },
    Btn { name: "l3", byte: 5, mask: 0x40 },
    Btn { name: "r3", byte: 5, mask: 0x80 },
    Btn { name: "ps", byte: 6, mask: 0x01 },
    Btn { name: "touchpad", byte: 6, mask: 0x02 },
];

const DS5_BUTTONS: &[Btn] = &[
    Btn { name: "square", byte: 7, mask: 0x10 },
    Btn { name: "cross", byte: 7, mask: 0x20 },
    Btn { name: "circle", byte: 7, mask: 0x40 },
    Btn { name: "triangle", byte: 7, mask: 0x80 },
    Btn { name: "l1", byte: 8, mask: 0x01 },
    Btn { name: "r1", byte: 8, mask: 0x02 },
    Btn { name: "create", byte: 8, mask: 0x10 },
    Btn { name: "options", byte: 8, mask: 0x20 },
    Btn { name: "l3", byte: 8, mask: 0x40 },
    Btn { name: "r3", byte: 8, mask: 0x80 },
    Btn { name: "ps", byte: 9, mask: 0x01 },
    Btn { name: "touchpad", byte: 9, mask: 0x02 },
    Btn { name: "mute", byte: 9, mask: 0x04 },
];

const EDGE_EXTRA: &[Btn] = &[
    Btn { name: "fn_left", byte: 9, mask: 0x10 },
    Btn { name: "fn_right", byte: 9, mask: 0x20 },
    Btn { name: "paddle_left", byte: 9, mask: 0x40 },
    Btn { name: "paddle_right", byte: 9, mask: 0x80 },
];

const VR2_LEFT: &[Btn] = &[
    Btn { name: "square", byte: 7, mask: 0x01 },
    Btn { name: "triangle", byte: 7, mask: 0x08 },
    Btn { name: "l1", byte: 7, mask: 0x10 },
    Btn { name: "l2", byte: 7, mask: 0x40 },
    Btn { name: "create", byte: 8, mask: 0x01 },
    Btn { name: "l3", byte: 8, mask: 0x04 },
];

const VR2_RIGHT: &[Btn] = &[
    Btn { name: "cross", byte: 7, mask: 0x02 },
    Btn { name: "circle", byte: 7, mask: 0x04 },
    Btn { name: "r1", byte: 7, mask: 0x20 },
    Btn { name: "r2", byte: 7, mask: 0x80 },
    Btn { name: "options", byte: 8, mask: 0x02 },
    Btn { name: "r3", byte: 8, mask: 0x08 },
    Btn { name: "ps", byte: 8, mask: 0x10 },
];

fn axis(v: u8) -> f32 {
    ((v as f32 - 127.5) / 128.0 * 100.0).round() / 100.0
}

/// Convert a hidapi input report into the WebHID-style payload used by the original JS.
pub fn normalize_input(model: Model, raw: &[u8]) -> Option<(Link, Vec<u8>)> {
    if raw.is_empty() {
        return None;
    }
    // Already a WebHID USB payload (no report ID).
    if raw.len() == 63 {
        return Some((Link::Usb, raw.to_vec()));
    }
    match (model, raw[0], raw.len()) {
        (_, 0x01, n) if n >= 64 => Some((Link::Usb, raw[1..64].to_vec())),
        (Model::Ds4, 0x11, n) if n >= 78 => Some((Link::Bluetooth, raw[3..66].to_vec())),
        (Model::Ds5 | Model::Ds5Edge, 0x31, n) if n >= 78 => {
            Some((Link::Bluetooth, raw[2..65].to_vec()))
        }
        (Model::Vr2Left | Model::Vr2Right, 0x31, n) if n >= 12 => {
            Some((Link::Bluetooth, raw[2..].to_vec()))
        }
        (_, 0x01, n) if n >= 10 && n < 64 => Some((Link::Bluetooth, raw[1..].to_vec())),
        _ => None,
    }
}

pub fn detect_link_from_len(len: usize) -> Link {
    match len {
        63 | 64 => Link::Usb,
        n if n > 64 => Link::Bluetooth,
        _ => Link::Unknown,
    }
}

fn dpad(hat: u8) -> [bool; 4] {
    [
        hat == 0 || hat == 1 || hat == 7, // up
        hat == 1 || hat == 2 || hat == 3, // right
        hat == 3 || hat == 4 || hat == 5, // down
        hat == 5 || hat == 6 || hat == 7, // left
    ]
}

fn parse_touch(data: &[u8], offset: usize) -> [TouchPoint; 2] {
    let mut points = [TouchPoint::default(), TouchPoint::default()];
    for i in 0..2 {
        let base = offset + i * 4;
        if data.len() < base + 4 {
            break;
        }
        let b0 = data[base];
        let b1 = data[base + 1];
        let b2 = data[base + 2];
        let b3 = data[base + 3];
        points[i] = TouchPoint {
            active: (b0 & 0x80) == 0,
            id: b0 & 0x7F,
            x: (((b2 & 0x0F) as u16) << 8) | b1 as u16,
            y: ((b3 as u16) << 4) | ((b2 >> 4) as u16),
        };
    }
    points
}

fn i16_le(data: &[u8], offset: usize) -> i16 {
    if data.len() < offset + 2 {
        return 0;
    }
    i16::from_le_bytes([data[offset], data[offset + 1]])
}

fn parse_imu(data: &[u8], offset: usize) -> ([f32; 3], [f32; 3]) {
    const GYRO: f32 = 14.31;
    const ACCEL: f32 = 8192.0;
    let gyro = [
        i16_le(data, offset) as f32 / GYRO,
        i16_le(data, offset + 2) as f32 / GYRO,
        i16_le(data, offset + 4) as f32 / GYRO,
    ];
    let accel = [
        i16_le(data, offset + 6) as f32 / ACCEL,
        i16_le(data, offset + 8) as f32 / ACCEL,
        i16_le(data, offset + 10) as f32 / ACCEL,
    ];
    (gyro, accel)
}

pub fn parse_ds4_battery(data: &[u8]) -> Battery {
    if data.len() <= 29 {
        return Battery::default();
    }
    let bat = data[29];
    let bat_data = bat & 0x0f;
    let cable_connected = ((bat >> 4) & 1) == 1;
    let mut charge_level = 0;
    let mut is_charging = false;
    let mut is_error = false;
    if cable_connected {
        if bat_data < 10 {
            charge_level = (bat_data * 10 + 5).min(100);
            is_charging = true;
        } else if bat_data == 10 || bat_data == 11 {
            charge_level = 100;
            is_charging = bat_data == 10;
        } else {
            is_error = true;
        }
    } else {
        charge_level = if bat_data < 10 { bat_data * 10 + 5 } else { 100 };
    }
    Battery {
        charge_level,
        cable_connected,
        is_charging,
        is_error,
    }
}

pub fn parse_ds5_battery(data: &[u8], offset: usize) -> Battery {
    if data.len() <= offset {
        return Battery::default();
    }
    let bat = data[offset];
    let bat_charge = bat & 0x0f;
    let bat_status = bat >> 4;
    let mut battery = Battery::default();
    match bat_status {
        0 => battery.charge_level = (bat_charge * 10 + 5).min(100),
        1 => {
            battery.charge_level = (bat_charge * 10 + 5).min(100);
            battery.is_charging = true;
            battery.cable_connected = true;
        }
        2 => {
            battery.charge_level = 100;
            battery.cable_connected = true;
        }
        15 => {
            battery.charge_level = 0;
            battery.is_charging = true;
            battery.cable_connected = true;
        }
        _ => battery.is_error = true,
    }
    battery
}

fn apply_buttons(data: &[u8], map: &[Btn], buttons: &mut Vec<(String, bool)>) {
    for btn in map {
        let pressed = data.get(btn.byte).map(|b| b & btn.mask != 0).unwrap_or(false);
        buttons.push((btn.name.to_string(), pressed));
    }
}

pub fn parse_input(model: Model, raw: &[u8]) -> Option<InputState> {
    let (link, data) = normalize_input(model, raw)?;
    if data.len() < 10 {
        return None;
    }
    let mut state = InputState {
        link,
        ..InputState::default()
    };

    match model {
        Model::Ds4 => {
            state.left = Stick { x: axis(data[0]), y: axis(data[1]) };
            state.right = Stick { x: axis(data[2]), y: axis(data[3]) };
            state.l2 = *data.get(7).unwrap_or(&0);
            state.r2 = *data.get(8).unwrap_or(&0);
            let hat = dpad(data[4] & 0x0F);
            state.buttons.extend([
                ("up".into(), hat[0]),
                ("right".into(), hat[1]),
                ("down".into(), hat[2]),
                ("left".into(), hat[3]),
            ]);
            apply_buttons(&data, DS4_BUTTONS, &mut state.buttons);
            state.battery = parse_ds4_battery(&data);
            if data.len() >= 24 {
                let (g, a) = parse_imu(&data, 12);
                state.gyro = g;
                state.accel = a;
            }
            if data.len() >= 42 {
                state.touch = parse_touch(&data, 34);
            }
        }
        Model::Ds5 | Model::Ds5Edge => {
            state.left = Stick { x: axis(data[0]), y: axis(data[1]) };
            state.right = Stick { x: axis(data[2]), y: axis(data[3]) };
            state.l2 = data[4];
            state.r2 = data[5];
            let hat = dpad(data[7] & 0x0F);
            state.buttons.extend([
                ("up".into(), hat[0]),
                ("right".into(), hat[1]),
                ("down".into(), hat[2]),
                ("left".into(), hat[3]),
            ]);
            apply_buttons(&data, DS5_BUTTONS, &mut state.buttons);
            if model.is_edge() {
                apply_buttons(&data, EDGE_EXTRA, &mut state.buttons);
                if data.len() > 49 {
                    let trigger = data[49];
                    state.l2_stop = (trigger >> 4) & 3;
                    state.r2_stop = trigger >> 6;
                }
            }
            state.battery = parse_ds5_battery(&data, 52);
            if data.len() >= 27 {
                let (g, a) = parse_imu(&data, 15);
                state.gyro = g;
                state.accel = a;
            }
            if data.len() >= 40 {
                state.touch = parse_touch(&data, 32);
            }
        }
        Model::Vr2Left | Model::Vr2Right => {
            state.left = Stick { x: axis(data[0]), y: axis(data[1]) };
            if model == Model::Vr2Left {
                state.l2 = *data.get(2).unwrap_or(&0);
                apply_buttons(&data, VR2_LEFT, &mut state.buttons);
            } else {
                state.r2 = *data.get(2).unwrap_or(&0);
                apply_buttons(&data, VR2_RIGHT, &mut state.buttons);
            }
            state.battery = parse_ds5_battery(&data, 41);
        }
    }
    Some(state)
}
