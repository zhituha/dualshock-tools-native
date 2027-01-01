//! In-memory HID device used by unit tests.

use crate::hid::HidTransport;
use crate::protocol::feature::usb_feature_len;
use crate::protocol::Model;
use std::collections::HashMap;

pub struct MockDevice {
    pub model: Model,
    features: HashMap<u8, Vec<u8>>,
    pub sent: Vec<Vec<u8>>,
    calib_phase: CalibPhase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalibPhase {
    Idle,
    Center,
    Range,
    CenterDone,
    RangeDone,
}

impl MockDevice {
    pub fn new(model: Model) -> Self {
        let mut features = HashMap::new();
        match model.family() {
            crate::protocol::Family::Ds4 => {
                let mut a3 = vec![0u8; 49];
                a3[0] = 0xA3;
                a3[1..12].copy_from_slice(b"Jul  4 2016");
                features.insert(0xA3, a3);
                let mut r81 = vec![0u8; 7];
                r81[0] = 0x81;
                features.insert(0x81, r81);
                let mut r12 = vec![0u8; 16];
                r12[0] = 0x12;
                // MAC stored reversed in the original formatter (start index 1).
                r12[1..7].copy_from_slice(&[0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
                features.insert(0x12, r12);
                let mut r11 = vec![0u8; 3];
                r11[0] = 0x11;
                r11[1] = 1; // locked
                features.insert(0x11, r11);
                features.insert(0x91, vec![0x91, 0, 0, 0]);
                features.insert(0x92, vec![0x92, 0, 0, 0]);
            }
            crate::protocol::Family::Ds5 => {
                let mut r20 = vec![0u8; 64];
                r20[0] = 0x20;
                r20[1..12].copy_from_slice(b"Jan 29 2024");
                r20[12..20].copy_from_slice(b"02:44:31");
                r20[44] = 0x53;
                r20[45] = 0x04;
                features.insert(0x20, r20);
                let mut r81 = vec![0u8; 64];
                r81[0] = 0x81;
                features.insert(0x81, r81);
                features.insert(0x83, vec![0x83; 64]);
                let mut r09 = vec![0u8; 20];
                r09[0] = 0x09;
                features.insert(0x09, r09);
            }
        }
        Self {
            model,
            features,
            sent: Vec::new(),
            calib_phase: CalibPhase::Idle,
        }
    }

    fn set_reply(&mut self, id: u8, bytes: &[u8]) {
        let len = usb_feature_len(self.model, id).unwrap_or(bytes.len());
        let mut buf = vec![0u8; len];
        let n = bytes.len().min(len);
        buf[..n].copy_from_slice(&bytes[..n]);
        self.features.insert(id, buf);
    }
}

impl HidTransport for MockDevice {
    fn send_feature(&mut self, report: &[u8]) -> Result<(), String> {
        self.sent.push(report.to_vec());
        if report.is_empty() {
            return Err("empty".into());
        }
        match (self.model.family(), report[0]) {
            (crate::protocol::Family::Ds5, 0x82) if report.len() >= 4 => {
                match (report[1], report[3]) {
                    (1, 1) => {
                        self.calib_phase = CalibPhase::Center;
                        self.set_reply(0x83, &[0x83, 0x01, 0x01, 0x01]);
                    }
                    (3, 1) => {
                        self.set_reply(0x83, &[0x83, 0x01, 0x01, 0x01]);
                    }
                    (2, 1) => {
                        self.calib_phase = CalibPhase::CenterDone;
                        if self.model.is_edge() {
                            // First end reply stays 83010101; session sends end twice.
                            if self.features.get(&0x83).map(|r| r[3] == 0x01).unwrap_or(true)
                                && self.sent.iter().filter(|s| s.first() == Some(&0x82) && s.get(1) == Some(&2) && s.get(3) == Some(&1)).count()
                                    == 1
                            {
                                self.set_reply(0x83, &[0x83, 0x01, 0x01, 0x01]);
                            } else {
                                self.set_reply(0x83, &[0x83, 0x01, 0x01, 0x03]);
                            }
                        } else {
                            self.set_reply(0x83, &[0x83, 0x01, 0x01, 0x02]);
                        }
                    }
                    (1, 2) => {
                        self.calib_phase = CalibPhase::Range;
                        self.set_reply(0x83, &[0x83, 0x01, 0x02, 0x01]);
                    }
                    (2, 2) => {
                        self.calib_phase = CalibPhase::RangeDone;
                        if self.model.is_edge() {
                            let ends = self
                                .sent
                                .iter()
                                .filter(|s| {
                                    s.first() == Some(&0x82) && s.get(1) == Some(&2) && s.get(3) == Some(&2)
                                })
                                .count();
                            if ends == 1 {
                                self.set_reply(0x83, &[0x83, 0x01, 0x02, 0x01]);
                            } else {
                                self.set_reply(0x83, &[0x83, 0x01, 0x02, 0x03]);
                            }
                        } else {
                            self.set_reply(0x83, &[0x83, 0x01, 0x02, 0x02]);
                        }
                    }
                    _ => {}
                }
            }
            (crate::protocol::Family::Ds4, 0x90) if report.len() >= 4 => {
                match (report[1], report[3]) {
                    (1, 1) | (3, 1) => {
                        self.set_reply(0x91, &[0x91, 0x01, 0x01, 0x01]);
                        self.set_reply(0x92, &[0x92, 0x01, 0x01, 0xff]);
                    }
                    (2, 1) => {
                        self.set_reply(0x91, &[0x91, 0x01, 0x01, 0x02]);
                        self.set_reply(0x92, &[0x92, 0x01, 0x01, 0x01]);
                    }
                    (1, 2) => {
                        self.set_reply(0x91, &[0x91, 0x01, 0x02, 0x01]);
                        self.set_reply(0x92, &[0x92, 0x01, 0x02, 0xff]);
                    }
                    (2, 2) => {
                        self.set_reply(0x91, &[0x91, 0x01, 0x02, 0x02]);
                        self.set_reply(0x92, &[0x92, 0x01, 0x02, 0x01]);
                    }
                    _ => {}
                }
            }
            (crate::protocol::Family::Ds5, 0x80) if report.len() >= 3 => {
                // Test command echo: [device, action] -> 0x81 [id, device, action, 2, payload]
                let device = report[1];
                let action = report[2];
                let mut reply = vec![0u8; 64];
                reply[0] = 0x81;
                reply[1] = device;
                reply[2] = action;
                reply[3] = 2;
                if device == 1 && action == 19 {
                    reply[4..21].copy_from_slice(b"A12305XXXXXXXXXXX");
                }
                if device == 12 && (action == 2 || action == 4) {
                    reply[1] = 12;
                    reply[2] = action;
                    reply[3] = 2;
                    for i in 0..12 {
                        reply[4 + i * 2] = i as u8;
                    }
                }
                if device == 3 && action == 3 {
                    // locked: getUint32(1, false) == 0x03030201 -> bytes 1..5 = 03 03 02 01
                    reply[1] = 0x03;
                    reply[2] = 0x03;
                    reply[3] = 0x02;
                    reply[4] = 0x01;
                }
                if device == 9 && action == 2 {
                    reply[4..10].copy_from_slice(&[0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
                }
                self.features.insert(0x81, reply);
            }
            (crate::protocol::Family::Ds4, 0x08) => {
                let mut r11 = vec![0u8; 3];
                r11[0] = 0x11;
                r11[1] = 1;
                self.features.insert(0x11, r11);
            }
            _ => {}
        }
        Ok(())
    }

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, String> {
        if let Some(buf) = self.features.get(&report_id) {
            let mut out = buf.clone();
            out.resize(len.max(out.len()), 0);
            out.truncate(len.max(1));
            if out[0] == 0 {
                out[0] = report_id;
            }
            Ok(out)
        } else {
            Err(format!("mock missing report 0x{report_id:02X}"))
        }
    }

    fn sleep_ms(&mut self, _ms: u64) {}
}
