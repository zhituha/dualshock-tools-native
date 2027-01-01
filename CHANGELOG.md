# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.0] - 2027-01-01

### Added

- History **Export report** writes a printable A4 PDF with controller identity, session timeline, calibration before/after measurements, RAM-only versus permanent-save status, hash-chain verification, generation date, and app version. Report text is English/Latin and uses a built-in PDF font.
- After an export, **Show in folder** opens the file manager with the report selected. The same action is offered in the export confirmation dialog. Paths with spaces and Cyrillic characters, such as `C:\Users\Еугене`, are handled with Unicode Windows APIs.

### Changed

- The default History report is PDF. HTML export remains available as a secondary option.
- Added [BUILD.md](BUILD.md) with Windows, Linux, and macOS build-from-source notes. Official releases remain Windows-only.
- The Windows UI uses embedded Inter by default. Settings can switch the UI font to System (Segoe UI), which prefers Segoe UI Variable Text, then Segoe UI, then embedded Inter. A saved font choice is kept. A compact footer control sets UI scale from 90% to 150%, with Ctrl+Plus, Ctrl+Minus, and Ctrl+0 shortcuts. Font and scale are saved in `Documents\DualShock Tools\settings.json`.
- The Windows executable now declares Per-Monitor V2 DPI awareness in its application manifest.

## [0.5.0] - 2027-01-01

First versioned Windows release of the native DualShock Tools desktop app.

### Added

- Native Windows x64 desktop app (MSVC) using hidapi, with no browser, WebView, or Electron.
- Support for Sony VID `0x054C` controllers: DualShock 4 v1/v2, DualSense, DualSense Edge, and experimental PS VR2 left/right.
- Read-only live input: sticks, buttons, triggers, battery, IMU, controller drawing, and touchpad fingers.
- Controller info, firmware/board fields, clone heuristics, and NVS status query.
- Stick center and stick range calibration wizards that write RAM first, with Space, Enter, and Cross to advance.
- Permanent save, NVS lock/unlock, DualSense finetune write, and controller reset, each behind an explicit confirmation.
- Local append-only service log under Documents, with controller identity, calibration before/after measurements, SHA-256 hash chain, History tab, and HTML report export.
- Startup diagnostics: `--debug`, `--smoke-test`, crash log, and renderer fallback.
- Window title and About dialog show the Cargo.toml version. The Windows executable carries FileVersion and ProductVersion resources.

### Changed

- Release builds use the MSVC toolchain. The earlier GNU/MinGW build could crash on startup under ASLR.
- Live input drains stale HID reports so the on-screen controller follows the device immediately.
- Light-theme warning text, solid scrollbars, and clickable calibration cards.

### Security

- Original DualShock Tools analytics were not ported. The app makes no network requests.
- Writes stay USB-only and are refused on clones and outdated DualSense firmware, matching the original guards.
- A disconnect during a permanent save can brick the controller. Calibration without replacing worn sticks can make drift worse.

[Unreleased]: https://github.com/zhituha/dualshock-tools-native/compare/v0.6.0...HEAD
[0.6.0]: https://github.com/zhituha/dualshock-tools-native/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/zhituha/dualshock-tools-native/releases/tag/v0.5.0
