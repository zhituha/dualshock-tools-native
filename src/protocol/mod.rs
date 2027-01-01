//! HID protocol encoding and decoding, mirrored from DualShock Tools JS.
//!
//! Feature-report buffers in this crate always include the report ID as byte 0,
//! matching Chrome WebHID `receiveFeatureReport` and hidapi.

pub mod calib;
pub mod crc;
pub mod feature;
pub mod info;
pub mod input;
pub mod nvs;

pub use calib::*;
pub use feature::*;
pub use info::*;
pub use input::*;
pub use nvs::*;
pub use feature::{u16_le, u32_be, u32_le};

pub const SONY_VID: u16 = 0x054C;

pub const PID_DS4_V1: u16 = 0x05C4;
pub const PID_DS4_V2: u16 = 0x09CC;
pub const PID_DS5: u16 = 0x0CE6;
pub const PID_DS5_EDGE: u16 = 0x0DF2;
pub const PID_VR2_LEFT: u16 = 0x0E45;
pub const PID_VR2_RIGHT: u16 = 0x0E46;

pub const SUPPORTED_PIDS: &[u16] = &[
    PID_DS4_V1,
    PID_DS4_V2,
    PID_DS5,
    PID_DS5_EDGE,
    PID_VR2_LEFT,
    PID_VR2_RIGHT,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Ds4,
    Ds5,
    Ds5Edge,
    Vr2Left,
    Vr2Right,
}

impl Model {
    pub fn from_pid(pid: u16) -> Option<Self> {
        match pid {
            PID_DS4_V1 | PID_DS4_V2 => Some(Self::Ds4),
            PID_DS5 => Some(Self::Ds5),
            PID_DS5_EDGE => Some(Self::Ds5Edge),
            PID_VR2_LEFT => Some(Self::Vr2Left),
            PID_VR2_RIGHT => Some(Self::Vr2Right),
            _ => None,
        }
    }

    pub fn display_name(self, pid: u16) -> &'static str {
        match (self, pid) {
            (Self::Ds4, PID_DS4_V1) => "Sony DualShock 4 V1",
            (Self::Ds4, _) => "Sony DualShock 4 V2",
            (Self::Ds5, _) => "Sony DualSense",
            (Self::Ds5Edge, _) => "Sony DualSense Edge",
            (Self::Vr2Left, _) => "VR2 Left Controller",
            (Self::Vr2Right, _) => "VR2 Right Controller",
        }
    }

    pub fn family(self) -> Family {
        match self {
            Self::Ds4 => Family::Ds4,
            Self::Ds5 | Self::Ds5Edge | Self::Vr2Left | Self::Vr2Right => Family::Ds5,
        }
    }

    pub fn stick_count(self) -> usize {
        match self {
            Self::Vr2Left | Self::Vr2Right => 1,
            _ => 2,
        }
    }

    pub fn is_edge(self) -> bool {
        matches!(self, Self::Ds5Edge)
    }

    pub fn is_vr2(self) -> bool {
        matches!(self, Self::Vr2Left | Self::Vr2Right)
    }

    pub fn supports_finetune(self) -> bool {
        matches!(self, Self::Ds5 | Self::Ds5Edge)
    }

    pub fn finetune_max(self) -> u16 {
        match self {
            Self::Ds5Edge => 4095,
            _ => 65535,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Ds4,
    Ds5,
}

pub fn is_supported(vid: u16, pid: u16) -> bool {
    vid == SONY_VID && Model::from_pid(pid).is_some()
}
