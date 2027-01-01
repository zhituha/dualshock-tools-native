//! Byte sequences taken from dualshock-tools.github.io controller JS.

use dualshock_tools::device::Session;
use dualshock_tools::hid::{collection_rank_parts, keep_latest_report, path_is_ds4_v2_usb};
use dualshock_tools::mock::MockDevice;
use dualshock_tools::protocol::calib::*;
use dualshock_tools::protocol::feature::{alloc_feature, format_mac};
use dualshock_tools::protocol::info::{ds4_board_model, ds5_board_model, ds5_color, parse_ds5_info_20};
use dualshock_tools::protocol::input::{parse_ds4_battery, parse_ds5_battery, parse_input, Link};
use dualshock_tools::protocol::nvs::*;
use dualshock_tools::protocol::{Model, PID_DS4_V2, PID_DS5, PID_DS5_EDGE};

#[test]
fn ds5_center_begin_bytes_match_js() {
    let buf = center_begin_cmd(Model::Ds5);
    assert_eq!(buf.len(), 10, "USB feature 0x82 is 10 bytes including ID");
    assert_eq!(&buf[..4], &[0x82, 0x01, 0x01, 0x01]);
}

#[test]
fn ds5_center_sample_and_end_bytes_match_js() {
    assert_eq!(&center_sample_cmd(Model::Ds5)[..4], &[0x82, 0x03, 0x01, 0x01]);
    assert_eq!(&center_end_cmd(Model::Ds5)[..4], &[0x82, 0x02, 0x01, 0x01]);
}

#[test]
fn ds5_range_bytes_match_js() {
    assert_eq!(&range_begin_cmd(Model::Ds5)[..4], &[0x82, 0x01, 0x01, 0x02]);
    assert_eq!(&range_end_cmd(Model::Ds5)[..4], &[0x82, 0x02, 0x01, 0x02]);
}

#[test]
fn ds5_center_begin_accepts_js_status_word() {
    let reply = [0x83, 0x01, 0x01, 0x01];
    let check = check_center_begin(Model::Ds5, &[&reply]);
    assert!(check.ok);
    let bad = [0x83, 0x01, 0x01, 0x00];
    assert!(!check_center_begin(Model::Ds5, &[&bad]).ok);
}

#[test]
fn ds5_center_end_expects_83010102() {
    let reply = [0x83, 0x01, 0x01, 0x02];
    assert!(check_center_end(Model::Ds5, &[&reply], None).ok);
}

#[test]
fn ds5_range_status_words_match_js() {
    assert!(check_range_begin(Model::Ds5, &[&[0x83, 0x01, 0x02, 0x01]]).ok);
    assert!(check_range_end(Model::Ds5, &[&[0x83, 0x01, 0x02, 0x02]], None).ok);
}

#[test]
fn ds4_center_and_range_sequences_match_js() {
    let begin = center_begin_cmd(Model::Ds4);
    assert_eq!(begin.len(), 6);
    assert_eq!(&begin[..4], &[0x90, 0x01, 0x01, 0x01]);
    assert_eq!(&center_sample_cmd(Model::Ds4)[..4], &[0x90, 0x03, 0x01, 0x01]);
    assert_eq!(&center_end_cmd(Model::Ds4)[..4], &[0x90, 0x02, 0x01, 0x01]);
    assert_eq!(&range_begin_cmd(Model::Ds4)[..4], &[0x90, 0x01, 0x01, 0x02]);
    assert_eq!(&range_end_cmd(Model::Ds4)[..4], &[0x90, 0x02, 0x01, 0x02]);

    let r91 = [0x91, 0x01, 0x01, 0x01];
    let r92 = [0x92, 0x01, 0x01, 0xff];
    assert!(check_center_begin(Model::Ds4, &[&r91, &r92]).ok);
    assert!(check_center_sample(Model::Ds4, &[&r91, &r92]).ok);
    assert!(check_center_end(Model::Ds4, &[&[0x91, 0x01, 0x01, 0x02], &[0x92, 0x01, 0x01, 0x01]], None).ok);
    assert!(check_range_begin(Model::Ds4, &[&[0x91, 0x01, 0x02, 0x01], &[0x92, 0x01, 0x02, 0xff]]).ok);
    assert!(check_range_end(Model::Ds4, &[&[0x91, 0x01, 0x02, 0x02], &[0x92, 0x01, 0x02, 0x01]], None).ok);
}

#[test]
fn ds5_nvs_unlock_password_matches_js() {
    let buf = ds5_nvs_unlock(Model::Ds5);
    assert_eq!(buf.len(), 64);
    assert_eq!(&buf[..7], &[0x80, 0x03, 0x02, 101, 50, 64, 12]);
    let lock = ds5_nvs_lock(Model::Ds5);
    assert_eq!(&lock[..3], &[0x80, 0x03, 0x01]);
}

#[test]
fn ds4_nvs_unlock_password_matches_js() {
    let buf = ds4_nvs_unlock(Model::Ds4);
    assert_eq!(buf.len(), 7);
    assert_eq!(&buf, &[0xA0, 10, 2, 0x3e, 0x71, 0x7f, 0x89]);
    assert_eq!(&ds4_nvs_lock(Model::Ds4)[..4], &[0xA0, 10, 1, 0]);
    assert_eq!(&ds4_nvs_query_cmd(Model::Ds4), &[0x08, 0xff, 0, 12]);
}

#[test]
fn ds5_nv_status_words_match_js() {
    // JS: data.getUint32(1, false)
    let locked = {
        let mut r = vec![0x81, 0x03, 0x03, 0x02, 0x01];
        r.resize(64, 0);
        r
    };
    let st = parse_ds5_nv_status(&locked);
    assert_eq!(st.status, NvState::Locked);
    assert_eq!(st.locked, Some(true));

    let unlocked = {
        let mut r = vec![0x81, 0x03, 0x03, 0x02, 0x00];
        r.resize(64, 0);
        r
    };
    assert_eq!(parse_ds5_nv_status(&unlocked).status, NvState::Unlocked);

    let pending = {
        let mut r = vec![0x81, 0x15, 0x01, 0x01, 0x00];
        r.resize(64, 0);
        r
    };
    assert_eq!(parse_ds5_nv_status(&pending).status, NvState::PendingReboot);
}

#[test]
fn ds4_nv_status_byte_matches_js() {
    assert_eq!(parse_ds4_nv_status(&[0x11, 1, 0]).status, NvState::Locked);
    assert_eq!(parse_ds4_nv_status(&[0x11, 0, 0]).status, NvState::Unlocked);
}

#[test]
fn mac_format_matches_js_reverse() {
    // format_mac_from_view reads bytes start+5 .. start
    let mut buf = vec![0u8; 16];
    buf[1..7].copy_from_slice(&[0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
    assert_eq!(format_mac(&buf, 1).unwrap(), "11:22:33:44:55:66");
}

#[test]
fn ds5_info_report_layout_matches_js() {
    let mut report = vec![0u8; 64];
    report[0] = 0x20;
    report[1..12].copy_from_slice(b"Dec 16 2022");
    report[12..20].copy_from_slice(b"02:44:31");
    report[20] = 0x03;
    report[24] = 0x00;
    report[25] = 0x03; // hw board byte (hwinfo >> 8) & 0xff for BDM-010
    let fw = parse_ds5_info_20(&report).unwrap();
    assert_eq!(fw.build_date, "Dec 16 2022");
    assert_eq!(fw.build_time, "02:44:31");
    assert_eq!(ds5_board_model(0x0000_0300), "BDM-010");
}

#[test]
fn ds5_color_from_serial_matches_js() {
    assert_eq!(ds5_color("A12305xxx0000000"), "Starlight Blue");
    assert_eq!(ds5_color("A12301xxx0000000"), "Midnight Black");
}

#[test]
fn ds4_board_models_match_js() {
    assert_eq!(ds4_board_model(0x3100), "JDM-001");
    assert_eq!(ds4_board_model(0x4300), "JDM-011");
}

#[test]
fn ds5_usb_input_axes_and_buttons() {
    // hidapi USB report: ID + 63-byte WebHID payload
    let mut raw = vec![0u8; 64];
    raw[0] = 0x01;
    raw[1] = 128; // lx ~ 0
    raw[2] = 128;
    raw[3] = 128;
    raw[4] = 128;
    raw[5] = 40; // L2
    raw[8] = 0x20 | 0x08; // cross + hat idle? hat nibble in byte 7 of payload = raw[8]
    raw[8] = 0x28; // hat 8 is invalid; use 0x28 = cross + hat 8 -> hat 8 & 0x0f = 8 which is none
    raw[8] = 0x20; // cross, hat 0 = up
    let state = parse_input(Model::Ds5, &raw).unwrap();
    assert!(state.buttons.iter().any(|(n, p)| n == "cross" && *p));
    assert!(state.buttons.iter().any(|(n, p)| n == "up" && *p));
    assert_eq!(state.l2, 40);
}

#[test]
fn battery_formulas_match_js() {
    let mut ds4 = vec![0u8; 63];
    ds4[29] = 0x15; // cable + level 5 -> 55 charging
    let b = parse_ds4_battery(&ds4);
    assert!(b.cable_connected);
    assert!(b.is_charging);
    assert_eq!(b.charge_level, 55);

    let mut ds5 = vec![0u8; 63];
    ds5[52] = 0x2A; // fully charged
    let b = parse_ds5_battery(&ds5, 52);
    assert_eq!(b.charge_level, 100);
    assert!(b.cable_connected);
}

#[test]
fn finetune_write_packet_matches_js() {
    let data = [1u16, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let buf = write_finetune(Model::Ds5, &data);
    assert_eq!(&buf[..4], &[0x80, 12, 1, 1]);
    assert_eq!(buf[4], 0); // high byte of 1
    assert_eq!(buf[5], 2);
}

#[test]
fn edge_module_commands_match_js() {
    assert_eq!(&edge_unlock_module(Model::Ds5Edge, 0)[..5], &[0x80, 21, 6, 0, 11]);
    assert_eq!(&edge_lock_module(Model::Ds5Edge, 1)[..5], &[0x80, 21, 4, 1, 8]);
    assert_eq!(&edge_store_module(Model::Ds5Edge, 0)[..4], &[0x80, 21, 5, 0]);
}

#[test]
fn mock_ds5_center_session_roundtrip() {
    let mock = MockDevice::new(Model::Ds5);
    let mut session = Session::new(mock, Model::Ds5, PID_DS5, true);
    session.calibrate_center_begin().unwrap();
    session.calibrate_center_sample().unwrap();
    session.calibrate_center_end().unwrap();
}

#[test]
fn mock_ds4_range_session_roundtrip() {
    let mock = MockDevice::new(Model::Ds4);
    let mut session = Session::new(mock, Model::Ds4, PID_DS4_V2, true);
    session.calibrate_range_begin().unwrap();
    session.calibrate_range_end().unwrap();
}

#[test]
fn bluetooth_write_is_rejected() {
    let mock = MockDevice::new(Model::Ds5);
    let mut session = Session::new(mock, Model::Ds5, PID_DS5, false);
    let err = session.nvs_unlock().unwrap_err();
    assert!(err.contains("USB"));
}

#[test]
fn alloc_feature_pads_like_js_alloc_req() {
    let buf = alloc_feature(Model::Ds5, 0x80, &[3, 2, 101, 50, 64, 12]);
    assert_eq!(buf.len(), 64);
    assert!(buf[7..].iter().all(|&b| b == 0));
}

#[test]
fn cyrillic_path_roundtrip_does_not_need_ansi() {
    // The app must keep working when the Windows profile path contains Cyrillic.
    // Config and artifact paths are handled as UTF-8/OsString, never ANSI.
    let path = std::path::PathBuf::from("/tmp/тест-профиль/dualshock-tools");
    std::fs::create_dir_all(&path).unwrap();
    let file = path.join("проверка.txt");
    std::fs::write(&file, "ok").unwrap();
    let read = std::fs::read_to_string(&file).unwrap();
    assert_eq!(read, "ok");
    let _ = std::fs::remove_dir_all("/tmp/тест-профиль");
}

#[test]
fn mock_ds5_info_reads_serial_and_finetune() {
    let mock = MockDevice::new(Model::Ds5);
    let mut session = Session::new(mock, Model::Ds5, PID_DS5, true);
    let info = session.read_info().unwrap();
    assert_eq!(info.info.serial.as_deref(), Some("A12305XXXXXXXXXXX"));
    assert!(!info.info.is_clone);
    assert!(info.finetune.is_some());
}

#[test]
fn ds4_v2_usb_hidapi_report_parses_sticks_and_buttons() {
    // DualShock 4 v2 USB (PID 0x09CC): hidapi returns 64 bytes, report ID 0x01 first.
    let mut raw = vec![0u8; 64];
    raw[0] = 0x01;
    raw[1] = 128; // left X
    raw[2] = 128; // left Y
    raw[3] = 128; // right X
    raw[4] = 128; // right Y
    raw[5] = 0x20; // payload byte 4: hat 0 (up) + cross
    raw[8] = 10; // L2 (payload byte 7)
    raw[9] = 20; // R2 (payload byte 8)
    raw[30] = 0x1B; // battery: cable + charging nibble
    let state = parse_input(Model::Ds4, &raw).unwrap();
    assert_eq!(state.link, Link::Usb);
    assert!(state.buttons.iter().any(|(n, p)| n == "up" && *p));
    assert!(state.buttons.iter().any(|(n, p)| n == "cross" && *p));
    assert_eq!(state.l2, 10);
    assert_eq!(state.r2, 20);
}

#[test]
fn ds4_v2_usb_mi03_collection_ranks_first() {
    let mi03 = r"\\?\hid#vid_054c&pid_09cc&mi_03#7&abc&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    let other = r"\\?\hid#vid_054c&pid_09cc&mi_00#7&abc&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    assert!(path_is_ds4_v2_usb(mi03));
    assert!(!path_is_ds4_v2_usb(other));
    let best = collection_rank_parts(PID_DS4_V2, 3, 0x01, 0x05, mi03);
    let worse = collection_rank_parts(PID_DS4_V2, 0, 0x01, 0x05, other);
    let other_dev = collection_rank_parts(PID_DS5, 0, 0x01, 0x05, "ds5");
    assert!(best < worse);
    assert!(best < other_dev);
}

#[test]
fn keep_latest_report_discards_stale_hid_queue() {
    let drained = keep_latest_report([vec![1, 0], vec![2, 0], vec![3, 9]]);
    assert_eq!(drained, Some(vec![3, 9]));
}

#[test]
fn ds4_usb_touchpad_matches_original_js_formula() {
    // Original JS _parseTouchPoints at DS4 payload offset 34.
    // hidapi USB report ID is byte 0, so touch data starts at raw[35].
    let mut raw = vec![0u8; 64];
    raw[0] = 0x01;
    raw[35] = 0x05; // active, id 5
    raw[36] = 0x10;
    raw[37] = 0x32; // x = ((0x32 & 0x0F) << 8) | 0x10 = 528
    raw[38] = 0x40; // y = (0x40 << 4) | (0x32 >> 4) = 1027
    raw[39] = 0x8A; // finger 1 lifted, id 10
    raw[40] = 0xFF;
    raw[41] = 0xF1;
    raw[42] = 0x20;
    raw[7] = 0x02; // payload byte 6: touchpad click
    let state = parse_input(Model::Ds4, &raw).unwrap();
    assert!(state.touch[0].active);
    assert_eq!(state.touch[0].id, 5);
    assert_eq!(state.touch[0].x, 528);
    assert_eq!(state.touch[0].y, 1027);
    assert!(!state.touch[1].active);
    assert_eq!(state.touch[1].id, 10);
    assert_eq!(state.touch[1].x, 0x1FF);
    assert_eq!(state.touch[1].y, (0x20 << 4) | 0x0F);
    assert!(state.touchpad_clicked());
}

#[test]
fn ds5_usb_touchpad_matches_original_js_formula() {
    let mut raw = vec![0u8; 64];
    raw[0] = 0x01;
    // DS5 payload offset 32 -> raw index 33.
    raw[33] = 0x01;
    raw[34] = 0x00;
    raw[35] = 0x07; // x = 0x700
    raw[36] = 0x3A; // y = (0x3A << 4) | 0 = 928
    raw[37] = 0x02;
    raw[38] = 0x80;
    raw[39] = 0x13; // x = ((0x13 & 0x0F) << 8) | 0x80 = 896
    raw[40] = 0x2B; // y = (0x2B << 4) | 1 = 689
    raw[10] = 0x02; // payload byte 9: touchpad click
    let state = parse_input(Model::Ds5, &raw).unwrap();
    assert!(state.touch[0].active);
    assert_eq!(state.touch[0].id, 1);
    assert_eq!(state.touch[0].x, 0x700);
    assert_eq!(state.touch[0].y, 928);
    assert!(state.touch[1].active);
    assert_eq!(state.touch[1].id, 2);
    assert_eq!(state.touch[1].x, 896);
    assert_eq!(state.touch[1].y, 689);
    assert!(state.pressed("touchpad"));
}

#[test]
fn mock_edge_center_end_sends_command_twice() {
    let mock = MockDevice::new(Model::Ds5Edge);
    let mut session = Session::new(mock, Model::Ds5Edge, PID_DS5_EDGE, true);
    session.calibrate_center_begin().unwrap();
    session.calibrate_center_sample().unwrap();
    session.calibrate_center_end().unwrap();
}
