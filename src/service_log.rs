//! Local append-only controller service log.
//!
//! Records stay in the user's Documents folder. Each JSON line carries a SHA-256
//! hash of the previous record so a later edit breaks the chain.

use crate::protocol::feature::format_mac;
use crate::protocol::info::{decode_system_info, DeviceInfo};
use crate::protocol::Model;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const LOG_FILE: &str = "service-log.jsonl";
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
pub const CIRCULARITY_BINS: usize = 48;
/// Original range modal counts a bin as filled when the stick distance exceeds this.
pub const RANGE_THRESHOLD: f32 = 0.80;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ControllerIdentity {
    pub id: String,
    pub id_kind: String,
    pub model: String,
    pub pid: String,
    pub firmware: String,
    pub board: String,
    pub connection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StickSample {
    pub x: f32,
    pub y: f32,
    pub offset: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StickMeasurement {
    pub left_center: StickSample,
    pub right_center: Option<StickSample>,
    pub left_circularity_error: Option<f32>,
    pub right_circularity_error: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_range_coverage: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_range_coverage: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogRecord {
    pub kind: String,
    pub utc: String,
    pub local: String,
    pub identity: ControllerIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<StickMeasurement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<StickMeasurement>,
    pub prev_sha256: String,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct ChainStatus {
    pub ok: bool,
    pub records: usize,
    pub warning: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ControllerSummary {
    pub identity: ControllerIdentity,
    pub first_seen: String,
    pub last_seen: String,
    pub sessions: usize,
    pub calibrations: usize,
}

pub struct ServiceLog {
    path: PathBuf,
    records: Vec<LogRecord>,
    chain: ChainStatus,
}

impl ServiceLog {
    pub fn open(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let path = dir.join(LOG_FILE);
        let (records, chain) = load_and_verify(&path)?;
        Ok(Self {
            path,
            records,
            chain,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn chain(&self) -> &ChainStatus {
        &self.chain
    }

    pub fn records(&self) -> &[LogRecord] {
        &self.records
    }

    pub fn append(&mut self, mut record: LogRecord) -> Result<(), String> {
        if !self.chain.ok {
            return Err(self
                .chain
                .warning
                .clone()
                .unwrap_or_else(|| "Service log hash chain is broken; refusing to append.".into()));
        }
        let prev = self
            .records
            .last()
            .map(|r| r.sha256.clone())
            .unwrap_or_else(|| GENESIS_HASH.to_string());
        record.prev_sha256 = prev;
        record.sha256.clear();
        record.sha256 = hash_record(&record)?;
        let line = serde_json::to_string(&record).map_err(|e| e.to_string())?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("Cannot append service log: {e}"))?;
        writeln!(file, "{line}").map_err(|e| format!("Cannot write service log: {e}"))?;
        file.flush().map_err(|e| format!("Cannot flush service log: {e}"))?;
        self.records.push(record);
        if self.chain.ok {
            self.chain.records = self.records.len();
        }
        Ok(())
    }

    pub fn summaries(&self) -> Vec<ControllerSummary> {
        let mut out: Vec<ControllerSummary> = Vec::new();
        for record in &self.records {
            if let Some(existing) = out.iter_mut().find(|s| s.identity.id == record.identity.id) {
                existing.last_seen = record.local.clone();
                existing.identity = record.identity.clone();
                if record.kind == "connect" {
                    existing.sessions += 1;
                }
                if record.kind == "calibration" {
                    existing.calibrations += 1;
                }
            } else {
                out.push(ControllerSummary {
                    identity: record.identity.clone(),
                    first_seen: record.local.clone(),
                    last_seen: record.local.clone(),
                    sessions: usize::from(record.kind == "connect"),
                    calibrations: usize::from(record.kind == "calibration"),
                });
            }
        }
        out
    }

    pub fn timeline(&self, id: &str) -> Vec<&LogRecord> {
        self.records
            .iter()
            .filter(|r| r.identity.id == id)
            .collect()
    }

    pub fn export_html(&self, id: &str, dest: &Path) -> Result<(), String> {
        let rows = self.timeline(id);
        if rows.is_empty() {
            return Err("No history for that controller.".into());
        }
        let summary = self
            .summaries()
            .into_iter()
            .find(|s| s.identity.id == id)
            .ok_or_else(|| "No history for that controller.".to_string())?;
        let mut html = String::new();
        html.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>DualShock Tools service report</title>");
        html.push_str("<style>body{font-family:Segoe UI,sans-serif;margin:24px;color:#111}table{border-collapse:collapse;width:100%}td,th{border:1px solid #ccc;padding:6px;text-align:left}h1{font-size:22px}</style></head><body>");
        html.push_str("<h1>Controller service report</h1>");
        html.push_str("<p>This report was generated locally by DualShock Tools. It is a readable copy of the service log.</p>");
        html.push_str(&format!(
            "<p><strong>Identity:</strong> {}<br><strong>Model:</strong> {} ({})<br><strong>Firmware:</strong> {}<br><strong>Board:</strong> {}<br><strong>First seen:</strong> {}<br><strong>Last seen:</strong> {}<br><strong>Sessions:</strong> {}<br><strong>Calibrations:</strong> {}</p>",
            esc(&summary.identity.id),
            esc(&summary.identity.model),
            esc(&summary.identity.pid),
            esc(&summary.identity.firmware),
            esc(&summary.identity.board),
            esc(&summary.first_seen),
            esc(&summary.last_seen),
            summary.sessions,
            summary.calibrations
        ));
        if !self.chain.ok {
            html.push_str("<p><strong>Warning:</strong> the service log hash chain is broken. This export may not match the original records.</p>");
        }
        html.push_str("<table><tr><th>Local time</th><th>UTC</th><th>Event</th><th>Details</th></tr>");
        for record in rows {
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&record.local),
                esc(&record.utc),
                esc(&record.kind),
                esc(&record_detail(record))
            ));
        }
        html.push_str("</table></body></html>");
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(dest, html).map_err(|e| format!("Cannot write report: {e}"))
    }
}

pub fn documents_dir() -> Result<PathBuf, String> {
    if let Some(override_dir) = std::env::var_os("DUALSHOCK_TOOLS_DOCUMENTS") {
        return Ok(PathBuf::from(override_dir));
    }
    platform_documents_dir()
}

pub fn service_dir() -> Result<PathBuf, String> {
    Ok(documents_dir()?.join("DualShock Tools"))
}

pub fn ds4_mac_from_feature_12(report: &[u8]) -> Option<String> {
    // hidapi and Chrome both include the report ID, matching getBdAddr(): format_mac_from_view(view, 1).
    format_mac(report, 1)
}

pub fn ds5_serial_from_system_info(payload: &[u8]) -> String {
    decode_system_info(payload, true)
}

pub fn identity_from_info(
    model: Model,
    pid: u16,
    usb: bool,
    info: &DeviceInfo,
) -> ControllerIdentity {
    let id_kind = if model == Model::Ds4 {
        "bluetooth_mac"
    } else {
        "serial"
    };
    let id = info
        .serial
        .clone()
        .filter(|s| !s.is_empty() && s != "error")
        .unwrap_or_else(|| format!("unknown-{:04X}", pid));
    ControllerIdentity {
        id,
        id_kind: id_kind.into(),
        model: model.display_name(pid).into(),
        pid: format!("0x{pid:04X}"),
        firmware: item(info, "Build Date")
            .or_else(|| item(info, "FW Build Date"))
            .unwrap_or_else(|| "unknown".into()),
        board: item(info, "Board Model")
            .or_else(|| item(info, "HW Version"))
            .or_else(|| item(info, "HW Model"))
            .unwrap_or_else(|| "unknown".into()),
        connection: if usb { "USB" } else { "Bluetooth" }.into(),
    }
}

pub fn stick_sample(x: f32, y: f32) -> StickSample {
    StickSample {
        x,
        y,
        offset: (x * x + y * y).sqrt(),
    }
}

pub fn collect_circularity(bins: &mut [f32; CIRCULARITY_BINS], x: f32, y: f32) {
    let distance = (x * x + y * y).sqrt();
    let angle_index = ((y.atan2(x) * CIRCULARITY_BINS as f32 / 2.0 / std::f32::consts::PI).round()
        as i32
        + CIRCULARITY_BINS as i32)
        .rem_euclid(CIRCULARITY_BINS as i32) as usize;
    bins[angle_index] = bins[angle_index].max(distance);
}

/// Same formula as `calculateCircularityError` in the original stick renderer.
/// Fraction of the 48 angular bins whose max distance exceeds 0.80, as in the original range modal.
pub fn range_coverage(data: &[f32]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let filled = data.iter().filter(|v| **v > RANGE_THRESHOLD).count();
    filled as f32 / data.len() as f32
}

/// Same formula as `calculateCircularityError` in the original stick renderer.
pub fn circularity_error(data: &[f32]) -> f32 {
    let mut sum = 0.0;
    let mut count = 0usize;
    for val in data {
        if *val > 0.2 {
            let d = *val - 1.0;
            sum += d * d;
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f32).sqrt() * 100.0
    }
}

pub fn measurement(
    left: (f32, f32),
    right: Option<(f32, f32)>,
    left_bins: &[f32; CIRCULARITY_BINS],
    right_bins: &[f32; CIRCULARITY_BINS],
) -> StickMeasurement {
    let left_seen = left_bins.iter().any(|v| *v > 0.2);
    let right_seen = right_bins.iter().any(|v| *v > 0.2);
    StickMeasurement {
        left_center: stick_sample(left.0, left.1),
        right_center: right.map(|(x, y)| stick_sample(x, y)),
        left_circularity_error: left_seen.then(|| circularity_error(left_bins)),
        right_circularity_error: right.and(right_seen.then(|| circularity_error(right_bins))),
        left_range_coverage: left_seen.then(|| range_coverage(left_bins)),
        right_range_coverage: right.and(right_seen.then(|| range_coverage(right_bins))),
    }
}

pub fn now_stamps() -> (String, String) {
    (utc_stamp(), local_stamp())
}

pub fn blank_record(kind: &str, identity: ControllerIdentity) -> LogRecord {
    let (utc, local) = now_stamps();
    LogRecord {
        kind: kind.into(),
        utc,
        local,
        identity,
        calibration: None,
        storage: None,
        result: None,
        error: None,
        before: None,
        after: None,
        prev_sha256: String::new(),
        sha256: String::new(),
    }
}

fn item(info: &DeviceInfo, key: &str) -> Option<String> {
    info.items
        .iter()
        .find(|i| i.key == key)
        .map(|i| i.value.clone())
}

pub(crate) fn record_detail(record: &LogRecord) -> String {
    let mut parts = vec![format!("connection {}", record.identity.connection)];
    if let Some(cal) = &record.calibration {
        parts.push(format!("calibration {cal}"));
    }
    if let Some(storage) = &record.storage {
        parts.push(format!("storage {storage}"));
    }
    if let Some(result) = &record.result {
        parts.push(format!("result {result}"));
    }
    if let Some(error) = &record.error {
        parts.push(format!("error {error}"));
    }
    if let Some(before) = &record.before {
        parts.push(format!("before {}", measurement_text(before)));
    }
    if let Some(after) = &record.after {
        parts.push(format!("after {}", measurement_text(after)));
    }
    parts.join("; ")
}

pub(crate) fn measurement_text(m: &StickMeasurement) -> String {
    let mut text = format!(
        "L center {:+.3},{:+.3} offset {:.3}",
        m.left_center.x, m.left_center.y, m.left_center.offset
    );
    if let Some(r) = &m.right_center {
        text.push_str(&format!(
            "; R center {:+.3},{:+.3} offset {:.3}",
            r.x, r.y, r.offset
        ));
    }
    if let Some(err) = m.left_circularity_error {
        text.push_str(&format!("; L circularity {err:.2}%"));
    }
    if let Some(err) = m.right_circularity_error {
        text.push_str(&format!("; R circularity {err:.2}%"));
    }
    if let Some(cov) = m.left_range_coverage {
        text.push_str(&format!("; L range coverage {:.0}%", cov * 100.0));
    }
    if let Some(cov) = m.right_range_coverage {
        text.push_str(&format!("; R range coverage {:.0}%", cov * 100.0));
    }
    text
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn load_and_verify(path: &Path) -> Result<(Vec<LogRecord>, ChainStatus), String> {
    if !path.exists() {
        return Ok((
            Vec::new(),
            ChainStatus {
                ok: true,
                records: 0,
                warning: None,
            },
        ));
    }
    let file = fs::File::open(path).map_err(|e| format!("Cannot read service log: {e}"))?;
    let mut records = Vec::new();
    let mut prev = GENESIS_HASH.to_string();
    let mut warning = None;
    for (idx, line) in BufReader::new(file).lines().enumerate() {
        let line = line.map_err(|e| format!("Cannot read service log: {e}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let record: LogRecord = match serde_json::from_str(&line) {
            Ok(record) => record,
            Err(e) => {
                warning = Some(format!(
                    "Service log hash chain is broken at line {}: {e}",
                    idx + 1
                ));
                break;
            }
        };
        let expected = hash_record(&record)?;
        if record.prev_sha256 != prev || record.sha256 != expected {
            if warning.is_none() {
                warning = Some(format!(
                    "Service log hash chain is broken at line {}. The file was changed after it was written.",
                    idx + 1
                ));
            }
            prev = record.sha256.clone();
            records.push(record);
            continue;
        }
        prev = record.sha256.clone();
        records.push(record);
    }
    let ok = warning.is_none();
    let count = records.len();
    Ok((
        records,
        ChainStatus {
            ok,
            records: count,
            warning,
        },
    ))
}

fn hash_record(record: &LogRecord) -> Result<String, String> {
    let mut copy = record.clone();
    copy.sha256.clear();
    let bytes = serde_json::to_vec(&copy).map_err(|e| e.to_string())?;
    Ok(hex_sha256(&bytes))
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix(secs, 0)
}

fn format_unix(secs: u64, offset_secs: i32) -> String {
    let local = secs as i64 + offset_secs as i64;
    let days = local.div_euclid(86400);
    let tod = local.rem_euclid(86400) as u64;
    let (year, month, day) = civil_from_days(days);
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    let sign = if offset_secs >= 0 { '+' } else { '-' };
    let off = offset_secs.unsigned_abs();
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}{sign}{:02}:{:02}",
        off / 3600,
        (off % 3600) / 60
    )
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

#[cfg(windows)]
fn local_stamp() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut st = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    let offset = local_offset_seconds();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
        st.wYear,
        st.wMonth,
        st.wDay,
        st.wHour,
        st.wMinute,
        st.wSecond,
        offset_suffix(offset)
    )
}

#[cfg(not(windows))]
fn local_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix(secs, local_offset_seconds())
}

#[cfg(windows)]
fn offset_suffix(offset_secs: i32) -> String {
    let sign = if offset_secs >= 0 { '+' } else { '-' };
    let off = offset_secs.unsigned_abs();
    format!("{sign}{:02}:{:02}", off / 3600, (off % 3600) / 60)
}

#[cfg(windows)]
fn local_offset_seconds() -> i32 {
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    let zero = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let mut local = zero;
    let mut utc = zero;
    unsafe {
        GetLocalTime(&mut local);
        GetSystemTime(&mut utc);
    }
    let local_s = hms(local);
    let utc_s = hms(utc);
    let mut diff = local_s - utc_s;
    if diff > 14 * 3600 {
        diff -= 24 * 3600;
    } else if diff < -14 * 3600 {
        diff += 24 * 3600;
    }
    diff
}

#[cfg(windows)]
fn hms(st: windows_sys::Win32::Foundation::SYSTEMTIME) -> i32 {
    st.wHour as i32 * 3600 + st.wMinute as i32 * 60 + st.wSecond as i32
}

#[cfg(not(windows))]
fn local_offset_seconds() -> i32 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    let t = secs as libc::time_t;
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm.tm_gmtoff as i32
}

#[cfg(windows)]
fn platform_documents_dir() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
    unsafe {
        let mut path_ptr = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut path_ptr);
        if hr < 0 || path_ptr.is_null() {
            return Err(format!("SHGetKnownFolderPath(Documents) failed: 0x{hr:08X}"));
        }
        let mut len = 0usize;
        while *path_ptr.add(len) != 0 {
            len += 1;
        }
        let wide = std::slice::from_raw_parts(path_ptr, len);
        let path = PathBuf::from(std::ffi::OsString::from_wide(wide));
        CoTaskMemFree(path_ptr as *const _);
        Ok(path)
    }
}

#[cfg(not(windows))]
fn platform_documents_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_string())?;
    Ok(PathBuf::from(home).join("Documents"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::info::{DeviceInfo, InfoItem};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dst-log-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_identity() -> ControllerIdentity {
        ControllerIdentity {
            id: "11:22:33:44:55:66".into(),
            id_kind: "bluetooth_mac".into(),
            model: "Sony DualShock 4 V2".into(),
            pid: "0x09CC".into(),
            firmware: "May 1 2019".into(),
            board: "JDM-055".into(),
            connection: "USB".into(),
        }
    }

    #[test]
    fn append_builds_a_verifiable_hash_chain() {
        let dir = temp_dir("chain");
        let mut log = ServiceLog::open(&dir).unwrap();
        log.append(blank_record("connect", sample_identity())).unwrap();
        let mut second = blank_record("calibration", sample_identity());
        second.calibration = Some("center".into());
        second.storage = Some("ram".into());
        second.result = Some("ok".into());
        log.append(second).unwrap();
        let reopened = ServiceLog::open(&dir).unwrap();
        assert!(reopened.chain().ok, "{:?}", reopened.chain().warning);
        assert_eq!(reopened.records().len(), 2);
        assert_eq!(reopened.records()[1].prev_sha256, reopened.records()[0].sha256);
        let summary = &reopened.summaries()[0];
        assert_eq!(summary.sessions, 1);
        assert_eq!(summary.calibrations, 1);
    }

    #[test]
    fn edited_record_breaks_the_chain() {
        let dir = temp_dir("tamper");
        let mut log = ServiceLog::open(&dir).unwrap();
        log.append(blank_record("connect", sample_identity())).unwrap();
        let path = dir.join(LOG_FILE);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("JDM-055", "JDM-000")).unwrap();
        let reopened = ServiceLog::open(&dir).unwrap();
        assert!(!reopened.chain().ok);
        assert!(reopened.chain().warning.as_deref().unwrap().contains("broken"));
    }

    #[test]
    fn log_roundtrip_works_in_a_cyrillic_directory() {
        let dir = temp_dir("журнал");
        let mut log = ServiceLog::open(&dir).unwrap();
        log.append(blank_record("connect", sample_identity())).unwrap();
        let reopened = ServiceLog::open(&dir).unwrap();
        assert!(reopened.chain().ok);
        assert_eq!(reopened.records()[0].identity.id, "11:22:33:44:55:66");
    }

    #[test]
    fn ds4_mac_matches_original_feature_report_layout() {
        // Report ID at byte 0, MAC bytes stored least-significant first, same as getBdAddr().
        let mut report = vec![0u8; 16];
        report[0] = 0x12;
        // Bytes with A-F so the original uppercase hex formatting is visible.
        report[1..7].copy_from_slice(&[0xEF, 0xCD, 0xAB, 0x89, 0x67, 0x45]);
        assert_eq!(
            ds4_mac_from_feature_12(&report).unwrap(),
            "45:67:89:AB:CD:EF"
        );
        let mut info = DeviceInfo::default();
        info.serial = ds4_mac_from_feature_12(&report);
        info.items.push(InfoItem::new("Build Date", "May  1 2019", "fw"));
        info.items.push(InfoItem::new("Board Model", "JDM-055", "hw"));
        let id = identity_from_info(Model::Ds4, 0x09CC, true, &info);
        assert_eq!(id.id_kind, "bluetooth_mac");
        assert_eq!(id.id, "45:67:89:AB:CD:EF");
        assert_eq!(id.model, "Sony DualShock 4 V2");
        assert_eq!(id.pid, "0x09CC");
        assert_eq!(id.connection, "USB");
    }

    #[test]
    fn ds5_serial_matches_original_system_info_text() {
        let payload = b"AK7A1B2C3D4E5F6G\0\0";
        assert_eq!(ds5_serial_from_system_info(payload), "AK7A1B2C3D4E5F6G");
        let mut info = DeviceInfo::default();
        info.serial = Some("AK7A1B2C3D4E5F6G".into());
        info.items
            .push(InfoItem::new("FW Build Date", "Dec 16 2022 02:44:31", "fw"));
        info.items.push(InfoItem::new("Board Model", "BDM-010", "hw"));
        let id = identity_from_info(Model::Ds5, 0x0CE6, true, &info);
        assert_eq!(id.id_kind, "serial");
        assert_eq!(id.id, "AK7A1B2C3D4E5F6G");
        assert_eq!(id.firmware, "Dec 16 2022 02:44:31");
        assert_eq!(id.board, "BDM-010");
        assert_eq!(id.connection, "USB");
    }

    #[test]
    fn circularity_error_matches_original_formula() {
        let mut bins = [0.0f32; CIRCULARITY_BINS];
        // Distances of 1.1 and 0.9 around the rim: RMS deviation 0.1 => 10%.
        for (i, slot) in bins.iter_mut().enumerate() {
            *slot = if i % 2 == 0 { 1.1 } else { 0.9 };
        }
        let err = circularity_error(&bins);
        assert!((err - 10.0).abs() < 0.001, "{err}");
        // Values at or below 0.2 are ignored, matching the original.
        let mut sparse = [0.0f32; CIRCULARITY_BINS];
        sparse[0] = 0.2;
        sparse[1] = 1.0;
        assert_eq!(circularity_error(&sparse), 0.0);
    }

    #[test]
    fn circularity_bin_index_matches_original_rounding() {
        let mut bins = [0.0f32; CIRCULARITY_BINS];
        collect_circularity(&mut bins, 1.0, 0.0);
        assert!((bins[0] - 1.0).abs() < 0.0001);
        collect_circularity(&mut bins, 0.0, 1.0);
        assert!((bins[12] - 1.0).abs() < 0.0001);
    }

    #[test]
    fn range_coverage_matches_original_threshold() {
        let mut bins = [0.0f32; CIRCULARITY_BINS];
        bins[0] = 0.80;
        bins[1] = 0.81;
        bins[2] = 1.0;
        // Original modal counts bins strictly greater than 0.80.
        assert!((range_coverage(&bins) - (2.0 / 48.0)).abs() < 0.0001);
    }

    #[test]
    fn broken_chain_refuses_further_appends() {
        let dir = temp_dir("refuse");
        let mut log = ServiceLog::open(&dir).unwrap();
        log.append(blank_record("connect", sample_identity())).unwrap();
        let path = dir.join(LOG_FILE);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("USB", "BT")).unwrap();
        let mut reopened = ServiceLog::open(&dir).unwrap();
        assert!(!reopened.chain().ok);
        let err = reopened
            .append(blank_record("connect", sample_identity()))
            .unwrap_err();
        assert!(err.contains("broken"));
    }

    #[test]
    fn export_writes_a_readable_html_report() {
        let dir = temp_dir("export");
        let mut log = ServiceLog::open(&dir).unwrap();
        log.append(blank_record("connect", sample_identity())).unwrap();
        let dest = dir.join("report.html");
        log.export_html("11:22:33:44:55:66", &dest).unwrap();
        let html = fs::read_to_string(dest).unwrap();
        assert!(html.contains("Controller service report"));
        assert!(html.contains("11:22:33:44:55:66"));
        assert!(html.contains("JDM-055"));
    }
}
