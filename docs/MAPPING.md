# Original JS → native Rust mapping

Reference: [dualshock-tools/dualshock-tools.github.io](https://github.com/dualshock-tools/dualshock-tools.github.io) (MIT, Copyright (c) 2024 the_al).

WebHID `sendFeatureReport(id, data)` sends `data` without the report ID. hidapi and this crate include the report ID as byte 0. WebHID `receiveFeatureReport` in Chrome returns a buffer that **includes** the report ID; hidapi does the same. Input reports in the original JS (`oninputreport`) **omit** the report ID; `protocol::input::normalize_input` strips it (and Bluetooth headers) so the original byte offsets still apply.

| Original JS | Native module | Notes |
| --- | --- | --- |
| `js/controllers/controller-factory.js` `getSupportedModels` | `protocol::{SONY_VID, SUPPORTED_PIDS, Model}` | Same VID/PID list |
| `js/controllers/base-controller.js` `alloc_req` | `protocol::feature::alloc_feature` | Pads to USB HID report size |
| `js/controllers/base-controller.js` `sendFeatureReport` / `receiveFeatureReport` | `hid::NativeDevice` | hidapi `send_feature_report` / `get_feature_report` |
| `js/controllers/ds4-controller.js` `getInfo` | `device::Session::read_ds4_info`, `protocol::info::parse_ds4_info_a3` | Feature 0xA3, clone probe 0x81 |
| `js/controllers/ds4-controller.js` `nvsLock` / `nvsUnlock` | `protocol::nvs::ds4_nvs_*` | `[0xA0, 10, 1, 0]` / `[0xA0, 10, 2, 0x3e, 0x71, 0x7f, 0x89]` |
| `js/controllers/ds4-controller.js` `queryNvStatus` | `protocol::nvs::parse_ds4_nv_status` | SET 0x08 `[0xff,0,12]`, GET 0x11 byte 1 |
| `js/controllers/ds4-controller.js` `calibrateSticks*` / `calibrateRange*` | `protocol::calib` + `Session::calibrate_*` | SET 0x90, GET 0x91/0x92, 200 ms delay |
| `js/controllers/ds4-controller.js` `reset` | `protocol::nvs::ds4_reset` | `[0xA0, 4, 1, 0]` |
| `js/controllers/ds4-controller.js` `parseBatteryStatus` | `protocol::input::parse_ds4_battery` | Payload byte 29 |
| `js/controllers/ds4-controller.js` `hwToBoardModel` / `isRare` | `protocol::info::ds4_board_model` | Same HW high-byte table |
| `js/controllers/ds5-controller.js` `_getInfo` | `Session::read_ds5_info`, `parse_ds5_info_20` | Feature 0x20, 64 bytes |
| `js/controllers/ds5-controller.js` `testCommand` / `getSystemInfo` | `Session::test_command` | SET 0x80, poll 0x81 until status 2 |
| `js/controllers/ds5-controller.js` `nvsLock` / `nvsUnlock` | `protocol::nvs::ds5_nvs_*` | Unlock password `101, 50, 64, 12` |
| `js/controllers/ds5-controller.js` `queryNvStatus` | `parse_ds5_nv_status` | `getUint32(1, false)` words `0x03030201` / `0x03030200` / `0x15010100` |
| `js/controllers/ds5-controller.js` `calibrateSticks*` / `calibrateRange*` | `protocol::calib` | SET 0x82, GET 0x83 status words |
| `js/controllers/ds5-controller.js` `detectClone` | `Session::read_ds5_info` | Future build year or missing finetune reply |
| `js/controllers/ds5-controller.js` `getInMemoryModuleData` / `writeFinetuneData` | `protocol::nvs::{ds5_read_finetune, write_finetune, parse_finetune_reply}` | `[12,2]` read, `[12,1,...]` write |
| `js/controllers/ds5-controller.js` `readTelemetry` | `Session::read_telemetry` | Device 0x70, six 56-byte pages |
| `js/controllers/ds5-controller.js` `ds5_color` / `hwToBoardModel` | `protocol::info::{ds5_color, ds5_board_model}` | Serial chars 5–6 |
| `js/controllers/ds5-edge-controller.js` `calibrateSticksEnd` / `calibrateRangeEnd` | `check_center_end` / `check_range_end` | End command sent twice |
| `js/controllers/ds5-edge-controller.js` `flashModules` | `Session::flash_edge_modules` | Unlock modules, NVS, rewrite finetune, lock |
| `js/controllers/vr2-controller.js` | Same DS5 command set | One stick; experimental, as in the original |
| `js/controller-manager.js` `_recordButtonStates` | `protocol::input::parse_input` | Axis formula `(v - 127.5) / 128` |
| `js/controller-manager.js` `_parseTouchPoints` | `protocol::input::parse_input` | DS4 offset 34, DS5 offset 32; 12-bit x/y; active when bit 7 is clear |
| `js/core.js` `update_ds_button_svg` / stick translate / `update_touchpad_circles` | `controller_svg` | Original MIT SVGs; infill highlight, stick offset 25, touch raw range 1920×943 |
| `js/controller-manager.js` `calibrateRangeOnClose` | `range_end_is_benign` | Codes 3/4/5 treated as completed |
| `js/core.js` `continue_connection` USB check | Worker connect path | USB payload 63 bytes / hidapi 64 |
| `js/modals/calib-center-modal.js` | Center calibration wizard | Welcome, four corner steps, sample/store, quick calibrate |
| `js/modals/calib-range-modal.js` | Range calibration wizard | Sampling banner, live sticks, progress, 15 s Done unlock |
| `js/utils.js` `format_mac_from_view` | `protocol::feature::format_mac` | Six bytes reversed |
| `js/controllers/ds4-controller.js` `getSerialNumber` / `getBdAddr` | `service_log::ds4_mac_from_feature_12` | Feature 0x12, `format_mac_from_view(view, 1)` |
| `js/controllers/ds5-controller.js` `getSerialNumber` | `service_log::ds5_serial_from_system_info` | `getSystemInfo(1, 19, 17)` ASCII serial; Edge and VR2 use the same call |
| `js/core.js` `collectCircularityData` | `service_log::collect_circularity` | 48 angular bins, max distance per bin |
| `js/stick-renderer.js` `calculateCircularityError` | `service_log::circularity_error` | RMS of `(val - 1)` for `val > 0.2`, times 100 |
| `js/modals/calib-range-modal.js` fill ratio | `service_log::range_coverage` | Bins with distance `> 0.80`, divided by 48 |

## Intentionally not ported (yet)

- Quick tests (haptics, speaker, mic, lights) and output-report LED/rumble
- Full finetune UI (circularity editor); RAM read/write of the 12 values is present
- Calibration history restore from the original browser `localStorage`. The native app keeps its own append-only service log under Documents.
- Multi-language UI. Original analytics (`the.al` / `ds4_a` / `ds4_l`) are omitted; this app makes no network requests.
- Original web chrome around the calibration modals; the native wizard keeps the same steps and instruction text.
- WebHID / browser connection flow
