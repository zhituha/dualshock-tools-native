//! Stick center and range calibration command sequences from the original JS.

use super::feature::{alloc_feature, u32_be};
use super::{Family, Model};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibKind {
    Center,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalibCheck {
    pub ok: bool,
    pub code: Option<u32>,
    pub d1: Option<u32>,
    pub d2: Option<u32>,
    pub message: String,
}

impl CalibCheck {
    fn ok() -> Self {
        Self {
            ok: true,
            code: None,
            d1: None,
            d2: None,
            message: String::new(),
        }
    }

    fn fail(code: u32, d1: Option<u32>, d2: Option<u32>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            code: Some(code),
            d1,
            d2,
            message: message.into(),
        }
    }
}

pub fn center_begin_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => alloc_feature(model, 0x90, &[1, 1, 1]),
        Family::Ds5 => alloc_feature(model, 0x82, &[1, 1, 1]),
    }
}

pub fn center_sample_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => alloc_feature(model, 0x90, &[3, 1, 1]),
        Family::Ds5 => alloc_feature(model, 0x82, &[3, 1, 1]),
    }
}

pub fn center_end_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => alloc_feature(model, 0x90, &[2, 1, 1]),
        Family::Ds5 => alloc_feature(model, 0x82, &[2, 1, 1]),
    }
}

pub fn range_begin_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => alloc_feature(model, 0x90, &[1, 1, 2]),
        Family::Ds5 => alloc_feature(model, 0x82, &[1, 1, 2]),
    }
}

pub fn range_end_cmd(model: Model) -> Vec<u8> {
    match model.family() {
        Family::Ds4 => alloc_feature(model, 0x90, &[2, 1, 2]),
        Family::Ds5 => alloc_feature(model, 0x82, &[2, 1, 2]),
    }
}

pub fn calib_status_ids(model: Model) -> &'static [u8] {
    match model.family() {
        Family::Ds4 => &[0x91, 0x92],
        Family::Ds5 => &[0x83],
    }
}

fn ds4_pair(r91: &[u8], r92: &[u8]) -> (Option<u32>, Option<u32>) {
    let d1 = if r91.len() == 4 { u32_be(r91, 0) } else { None };
    let d2 = if r92.len() == 4 { u32_be(r92, 0) } else { None };
    (d1, d2)
}

pub fn check_center_begin(model: Model, replies: &[&[u8]]) -> CalibCheck {
    match model.family() {
        Family::Ds4 => {
            let (d1, d2) = ds4_pair(replies[0], replies[1]);
            if d1 == Some(0x9101_0101) && d2 == Some(0x9201_01ff) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(
                    1,
                    d1,
                    d2,
                    format!("Stick center calibration begin failed: {d1:?}, {d2:?}"),
                )
            }
        }
        Family::Ds5 => {
            let d1 = u32_be(replies[0], 0);
            if d1 == Some(0x8301_0101) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(
                    1,
                    d1,
                    None,
                    format!("Stick center calibration begin failed: {d1:?}"),
                )
            }
        }
    }
}

pub fn check_center_sample(model: Model, replies: &[&[u8]]) -> CalibCheck {
    match model.family() {
        Family::Ds4 => {
            let d1 = u32_be(replies[0], 0);
            let d2 = u32_be(replies[1], 0);
            if d1 == Some(0x9101_0101) && d2 == Some(0x9201_01ff) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(2, d1, d2, "Stick center calibration sample failed")
            }
        }
        Family::Ds5 => {
            let d1 = u32_be(replies[0], 0);
            if d1 == Some(0x8301_0101) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(2, d1, None, "Stick center calibration sample failed")
            }
        }
    }
}

pub fn check_center_end(model: Model, replies: &[&[u8]], edge_second: Option<&[u8]>) -> CalibCheck {
    if model.is_edge() {
        let d1 = u32_be(replies[0], 0);
        if d1 != Some(0x8301_0101) {
            return CalibCheck::fail(4, d1, None, "Stick center calibration end failed (edge first)");
        }
        let second = edge_second.and_then(|r| u32_be(r, 0));
        if second == Some(0x8301_0103) || second == Some(0x8301_0312) {
            CalibCheck::ok()
        } else {
            CalibCheck::fail(5, second, None, "Stick center calibration end failed (edge second)")
        }
    } else {
        match model.family() {
            Family::Ds4 => {
                let d1 = u32_be(replies[0], 0);
                let d2 = u32_be(replies[1], 0);
                if d1 == Some(0x9101_0102) && d2 == Some(0x9201_0101) {
                    CalibCheck::ok()
                } else {
                    CalibCheck::fail(3, d1, d2, "Stick center calibration end failed")
                }
            }
            Family::Ds5 => {
                let d1 = u32_be(replies[0], 0);
                if d1 == Some(0x8301_0102) {
                    CalibCheck::ok()
                } else {
                    CalibCheck::fail(3, d1, None, "Stick center calibration end failed")
                }
            }
        }
    }
}

pub fn check_range_begin(model: Model, replies: &[&[u8]]) -> CalibCheck {
    match model.family() {
        Family::Ds4 => {
            let (d1, d2) = ds4_pair(replies[0], replies[1]);
            if d1 == Some(0x9101_0201) && d2 == Some(0x9201_02ff) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(
                    1,
                    d1,
                    d2,
                    format!("Stick range calibration begin failed: {d1:?}, {d2:?}"),
                )
            }
        }
        Family::Ds5 => {
            let d1 = u32_be(replies[0], 0);
            if d1 == Some(0x8301_0201) {
                CalibCheck::ok()
            } else {
                CalibCheck::fail(1, d1, None, "Stick range calibration begin failed")
            }
        }
    }
}

pub fn check_range_end(model: Model, replies: &[&[u8]], edge_second: Option<&[u8]>) -> CalibCheck {
    if model.is_edge() {
        let d1 = u32_be(replies[0], 0);
        if d1 != Some(0x8301_0201) {
            return CalibCheck::fail(4, d1, None, "Stick range calibration end failed (edge first)");
        }
        let second = edge_second.and_then(|r| u32_be(r, 0));
        if second == Some(0x8301_0203) {
            CalibCheck::ok()
        } else {
            CalibCheck::fail(5, second, None, "Stick range calibration end failed (edge second)")
        }
    } else {
        match model.family() {
            Family::Ds4 => {
                let d1 = u32_be(replies[0], 0);
                let d2 = u32_be(replies[1], 0);
                if d1 == Some(0x9101_0202) && d2 == Some(0x9201_0201) {
                    CalibCheck::ok()
                } else {
                    CalibCheck::fail(3, d1, d2, "Stick range calibration end failed")
                }
            }
            Family::Ds5 => {
                let d1 = u32_be(replies[0], 0);
                if d1 == Some(0x8301_0202) {
                    CalibCheck::ok()
                } else {
                    CalibCheck::fail(3, d1, None, "Stick range calibration end failed")
                }
            }
        }
    }
}

/// Original range-end treats codes 3/4/5 as a completed calibration.
pub fn range_end_is_benign(code: Option<u32>) -> bool {
    matches!(code, Some(3) | Some(4) | Some(5))
}
