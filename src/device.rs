//! Connected-controller session: info, NVS, calibration, finetune.

use crate::hid::HidTransport;
use crate::protocol::calib::*;
use crate::protocol::feature::{alloc_feature, format_mac, usb_feature_len};
use crate::protocol::info::*;
use crate::protocol::nvs::*;
use crate::protocol::{Family, Model};

pub struct Session<T: HidTransport> {
    pub transport: T,
    pub model: Model,
    pub pid: u16,
    pub usb: bool,
}

#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub info: DeviceInfo,
    pub nv: Option<NvStatus>,
    pub finetune: Option<[u16; 12]>,
}

impl<T: HidTransport> Session<T> {
    pub fn new(transport: T, model: Model, pid: u16, usb: bool) -> Self {
        Self {
            transport,
            model,
            pid,
            usb,
        }
    }

    fn flen(&self, id: u8) -> usize {
        usb_feature_len(self.model, id).unwrap_or(64)
    }

    fn send(&mut self, report: &[u8]) -> Result<(), String> {
        self.transport.send_feature(report)
    }

    fn get(&mut self, id: u8) -> Result<Vec<u8>, String> {
        self.transport.get_feature(id, self.flen(id))
    }

    fn sleep(&mut self, ms: u64) {
        self.transport.sleep_ms(ms);
    }

    pub fn require_usb_for_write(&self) -> Result<(), String> {
        if self.usb {
            Ok(())
        } else {
            Err("Calibration and NVS writes require a USB cable. The original DualShock Tools web app also refuses Bluetooth.".into())
        }
    }

    pub fn read_info(&mut self) -> Result<SessionInfo, String> {
        match self.model.family() {
            Family::Ds4 => self.read_ds4_info(),
            Family::Ds5 => self.read_ds5_info(),
        }
    }

    fn read_ds4_info(&mut self) -> Result<SessionInfo, String> {
        let report = self.get(0xA3)?;
        let (mut info, hw_minor) = parse_ds4_info_a3(&report)?;
        let mut is_clone = report.len() != 49;
        if !is_clone {
            match self.transport.get_feature(0x81, self.flen(0x81)) {
                Ok(_) => {
                    info.items.push(InfoItem::new("Device Type", "original", "hw"));
                }
                Err(_) => {
                    is_clone = true;
                    info.items
                        .push(InfoItem::new("Device Type", "clone", "hw").danger());
                }
            }
        } else {
            info.items
                .push(InfoItem::new("Device Type", "clone", "hw").danger());
        }
        info.is_clone = is_clone;
        if is_clone {
            info.disable_bits |= 1;
        }
        if !is_clone {
            if let Ok(mac) = self.get(0x12) {
                if let Some(addr) = format_mac(&mac, 1) {
                    info.items
                        .push(InfoItem::new("Board Model", ds4_board_model(hw_minor), "hw"));
                    info.items.push(InfoItem::new("Bluetooth Address", addr, "hw"));
                    info.serial = Some(info.items.last().unwrap().value.clone());
                }
            }
        }
        let nv = if is_clone {
            None
        } else {
            self.query_nv().ok()
        };
        Ok(SessionInfo {
            info,
            nv,
            finetune: None,
        })
    }

    fn test_command(&mut self, device: u8, action: u8, length: usize) -> Result<Option<Vec<u8>>, String> {
        let cmd = alloc_feature(self.model, 0x80, &[device, action]);
        self.send(&cmd)?;
        for _ in 0..5 {
            let view = self.get(0x81)?;
            if view.len() >= 4 && view[1] == device && view[2] == action && view[3] == 2 {
                let end = (4 + length).min(view.len());
                return Ok(Some(view[4..end].to_vec()));
            }
            self.sleep(10);
        }
        Ok(None)
    }

    fn system_info(&mut self, base: u8, num: u8, length: usize, decode: bool) -> String {
        match self.test_command(base, num, length) {
            Ok(Some(data)) => decode_system_info(&data, decode),
            _ => "error".into(),
        }
    }

    fn read_ds5_info(&mut self) -> Result<SessionInfo, String> {
        let report = self.get(0x20)?;
        let fw = parse_ds5_info_20(&report)?;
        let serial = self.system_info(1, 19, 17, true);
        let mut items = ds5_info_items(&fw, &serial, self.model.is_edge());
        items.push(InfoItem::new("MCU Unique ID", self.system_info(1, 9, 9, false), "hw").extra());
        items.push(InfoItem::new(
            "PCBA ID",
            reverse_pcba(&self.system_info(1, 17, 14, true)),
            "hw",
        ).extra());
        items.push(InfoItem::new("Barcode", self.system_info(1, 24, 23, true), "battery").extra());

        let mut info = DeviceInfo {
            serial: if serial == "error" { None } else { Some(serial.clone()) },
            items,
            ..DeviceInfo::default()
        };

        if ds5_outdated(&fw.build_date) {
            info.outdated_firmware = true;
            info.disable_bits |= 2;
        }

        let mut clone_reason = None;
        if let Some(year) = ds5_build_year(&fw.build_date) {
            if year > current_year() {
                clone_reason = Some("build_date");
            }
        }
        let finetune = if !self.model.is_vr2() {
            self.read_finetune().ok().flatten()
        } else {
            None
        };
        if clone_reason.is_none() && !self.model.is_vr2() && finetune.is_none() {
            clone_reason = Some("finetune");
        }
        if let Some(reason) = clone_reason {
            info.is_clone = true;
            info.disable_bits |= 1;
            info.items
                .push(InfoItem::new("Device Type", format!("clone ({reason})"), "hw").danger());
        } else {
            info.items.push(InfoItem::new("Device Type", "original", "hw"));
        }

        if let Ok(bd) = self.ds5_bd_addr() {
            info.items
                .push(InfoItem::new("Bluetooth Address", bd, "hw").extra());
        }

        if self.model.is_edge() {
            if let Ok(barcodes) = self.edge_barcodes() {
                info.items
                    .push(InfoItem::new("Left Module Barcode", barcodes.0, "fw"));
                info.items
                    .push(InfoItem::new("Right Module Barcode", barcodes.1, "fw"));
            }
        }

        let nv = self.query_nv().ok();
        if nv.as_ref().map(|n| n.status == NvState::PendingReboot).unwrap_or(false) {
            info.pending_reboot = true;
        }

        if !info.is_clone && fw.updversion >= telemetry_min_update(self.model) {
            if let Ok(stats) = self.read_telemetry() {
                info.items.extend(stats);
            }
        }

        Ok(SessionInfo {
            info,
            nv,
            finetune,
        })
    }

    fn ds5_bd_addr(&mut self) -> Result<String, String> {
        let cmd = alloc_feature(self.model, 0x80, &[9, 2]);
        self.send(&cmd)?;
        let data = self.get(0x81)?;
        format_mac(&data, 4).ok_or_else(|| "short BD_ADDR report".into())
    }

    fn edge_barcodes(&mut self) -> Result<(String, String), String> {
        self.send(&edge_barcode_cmd(self.model, 0))?;
        self.sleep(100);
        let r = self.get(0x81)?;
        let right = if r.len() >= 38 {
            crate::protocol::feature::ascii_trim(&r[21..38])
        } else {
            "Unknown".into()
        };
        self.send(&edge_barcode_cmd(self.model, 1))?;
        self.sleep(100);
        let l = self.get(0x81)?;
        let left = if l.len() >= 38 {
            crate::protocol::feature::ascii_trim(&l[21..38])
        } else {
            "Unknown".into()
        };
        Ok((left, right))
    }

    pub fn query_nv(&mut self) -> Result<NvStatus, String> {
        match self.model.family() {
            Family::Ds4 => {
                self.send(&ds4_nvs_query_cmd(self.model))?;
                let data = self.get(0x11)?;
                Ok(parse_ds4_nv_status(&data))
            }
            Family::Ds5 => {
                self.send(&ds5_nvs_query_cmd(self.model))?;
                let data = self.get(0x81)?;
                Ok(parse_ds5_nv_status(&data))
            }
        }
    }

    pub fn nvs_unlock(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&nvs_unlock_cmd(self.model))?;
        if self.model.family() == Family::Ds5 {
            let _ = self.get(0x81);
        }
        Ok(())
    }

    pub fn nvs_lock(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&nvs_lock_cmd(self.model))?;
        if self.model.family() == Family::Ds5 {
            let _ = self.get(0x81);
        }
        Ok(())
    }

    pub fn reset(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        // Original swallows reset errors.
        let _ = self.send(&reset_cmd(self.model));
        Ok(())
    }

    /// Permanent save: unlock NVS then lock, matching `flash()` in the original.
    /// DualSense Edge uses the module unlock/store/lock sequence.
    pub fn save_permanent(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        if self.model.is_edge() {
            return self.flash_edge_modules();
        }
        self.nvs_unlock()?;
        self.nvs_lock()?;
        Ok(())
    }

    fn wait_until_written(&mut self, expected: &[u8]) -> Result<bool, String> {
        for _ in 0..10 {
            let data = self.get(0x81)?;
            let ok = expected
                .iter()
                .enumerate()
                .all(|(i, b)| data.get(1 + i) == Some(b));
            if ok {
                return Ok(true);
            }
            self.sleep(50);
        }
        Ok(false)
    }

    fn flash_edge_modules(&mut self) -> Result<(), String> {
        self.sleep(100);
        self.send(&edge_unlock_module(self.model, 0))?;
        self.sleep(200);
        if !self.wait_until_written(&[21, 6, 2])? {
            return Err("Cannot unlock left module".into());
        }
        self.send(&edge_unlock_module(self.model, 1))?;
        self.sleep(200);
        if !self.wait_until_written(&[21, 6, 2])? {
            return Err("Cannot unlock right module".into());
        }
        self.nvs_unlock()?;
        self.sleep(50);
        let data = self
            .read_finetune()?
            .ok_or_else(|| "Could not read the stick finetune data".to_string())?;
        self.sleep(50);
        self.send(&write_finetune(self.model, &data))?;
        self.sleep(100);
        self.send(&edge_lock_module(self.model, 0))?;
        self.sleep(200);
        if !self.wait_until_written(&[21, 4, 2])? {
            return Err("Cannot lock left module".into());
        }
        self.send(&edge_lock_module(self.model, 1))?;
        self.sleep(200);
        if !self.wait_until_written(&[21, 4, 2])? {
            return Err("Cannot lock right module".into());
        }
        self.sleep(100);
        self.nvs_lock()?;
        self.sleep(250);
        Ok(())
    }

    fn read_status(&mut self) -> Result<Vec<Vec<u8>>, String> {
        let mut replies = Vec::new();
        for id in calib_status_ids(self.model) {
            replies.push(self.get(*id)?);
        }
        Ok(replies)
    }

    pub fn calibrate_center_begin(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&center_begin_cmd(self.model))?;
        if self.model.family() == Family::Ds4 {
            self.sleep(200);
        }
        let replies = self.read_status()?;
        let refs: Vec<&[u8]> = replies.iter().map(|v| v.as_slice()).collect();
        let check = check_center_begin(self.model, &refs);
        if check.ok {
            Ok(())
        } else {
            Err(check.message)
        }
    }

    pub fn calibrate_center_sample(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&center_sample_cmd(self.model))?;
        if self.model.family() == Family::Ds4 {
            self.sleep(200);
        }
        let replies = self.read_status()?;
        let refs: Vec<&[u8]> = replies.iter().map(|v| v.as_slice()).collect();
        let check = check_center_sample(self.model, &refs);
        if check.ok {
            Ok(())
        } else {
            Err(check.message)
        }
    }

    pub fn calibrate_center_end(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&center_end_cmd(self.model))?;
        if self.model.family() == Family::Ds4 {
            self.sleep(200);
        }
        let replies = self.read_status()?;
        let refs: Vec<&[u8]> = replies.iter().map(|v| v.as_slice()).collect();
        let second = if self.model.is_edge() {
            self.send(&center_end_cmd(self.model))?;
            Some(self.get(0x83)?)
        } else {
            None
        };
        let check = check_center_end(self.model, &refs, second.as_deref());
        if check.ok {
            Ok(())
        } else {
            Err(check.message)
        }
    }

    pub fn calibrate_range_begin(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&range_begin_cmd(self.model))?;
        if self.model.family() == Family::Ds4 {
            self.sleep(200);
        }
        let replies = self.read_status()?;
        let refs: Vec<&[u8]> = replies.iter().map(|v| v.as_slice()).collect();
        let check = check_range_begin(self.model, &refs);
        if check.ok {
            Ok(())
        } else {
            Err(check.message)
        }
    }

    pub fn calibrate_range_end(&mut self) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&range_end_cmd(self.model))?;
        if self.model.family() == Family::Ds4 {
            self.sleep(200);
        }
        let replies = self.read_status()?;
        let refs: Vec<&[u8]> = replies.iter().map(|v| v.as_slice()).collect();
        let second = if self.model.is_edge() {
            self.send(&range_end_cmd(self.model))?;
            Some(self.get(0x83)?)
        } else {
            None
        };
        let check = check_range_end(self.model, &refs, second.as_deref());
        if check.ok || range_end_is_benign(check.code) {
            Ok(())
        } else {
            Err(check.message)
        }
    }

    pub fn quick_center_calibrate(&mut self) -> Result<(), String> {
        self.calibrate_center_begin()?;
        for _ in 0..5 {
            self.sleep(100);
            self.calibrate_center_sample()?;
        }
        self.calibrate_center_end()
    }

    pub fn read_finetune(&mut self) -> Result<Option<[u16; 12]>, String> {
        if !self.model.supports_finetune() && !self.model.is_vr2() {
            return Ok(None);
        }
        let cmd = if self.model.is_edge() {
            edge_read_finetune(self.model)
        } else {
            ds5_read_finetune(self.model)
        };
        self.send(&cmd)?;
        self.sleep(100);
        let data = self.get(0x81)?;
        Ok(parse_finetune_reply(&data))
    }

    pub fn write_finetune_values(&mut self, data: &[u16; 12]) -> Result<(), String> {
        self.require_usb_for_write()?;
        self.send(&write_finetune(self.model, data))
    }

    fn read_telemetry(&mut self) -> Result<Vec<InfoItem>, String> {
        let cmd = alloc_feature(self.model, 0x80, &[0x70, 1]);
        self.send(&cmd)?;
        let mut block = vec![0u8; 6 * 56];
        let mut page = 0;
        for _ in 0..24 {
            if page >= 6 {
                break;
            }
            let view = self.get(0x81)?;
            if view.len() >= 60 && view[1] == 0x70 && view[2] == 1 && (view[3] == 2 || view[3] == 3) {
                let dest = page * 56;
                block[dest..dest + 56].copy_from_slice(&view[4..60]);
                page += 1;
                if view[3] == 2 {
                    break;
                }
            } else {
                self.sleep(10);
            }
        }
        if page != 6 {
            return Ok(Vec::new());
        }
        Ok(parse_ds5_telemetry(&block[1..], self.model.is_edge()))
    }

    /// Ask a Bluetooth controller to emit full input reports.
    pub fn enable_full_bt_reports(&mut self) -> Result<(), String> {
        match self.model.family() {
            Family::Ds4 => {
                let _ = self.transport.get_feature(0x12, self.flen(0x12));
                let _ = self.transport.get_feature(0x02, 37);
            }
            Family::Ds5 => {
                let _ = self.transport.get_feature(0x05, self.flen(0x05));
            }
        }
        Ok(())
    }
}

fn current_year() -> i32 {
    // Civil year from Unix time, sufficient for the original "future build date" clone check.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs / 86400;
    let mut year = 1970;
    let mut remaining = days;
    loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let ydays = if leap { 366 } else { 365 };
        if remaining < ydays {
            break;
        }
        remaining -= ydays;
        year += 1;
    }
    year
}
