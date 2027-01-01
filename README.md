# DualShock Tools for Windows (native)

Native Windows x64 desktop app for reading and calibrating Sony DualShock 4, DualSense, DualSense Edge, and PS VR2 controllers. It is a reimplementation of [DualShock Tools](https://github.com/dualshock-tools/dualshock-tools.github.io) ([live site](https://dualshock-tools.github.io/)) that talks to the controller through **hidapi**. It does not use a browser, WebHID, WebView, or Electron.

> **This project is vibe-coded.** It was written with AI coding agents under human direction. The author tested it on a DualShock 4 v2 over USB. Use it at your own risk.

**This tool can permanently change controller flash.** Calibration without replacing worn sticks can make drift worse. Keep the battery connected and the USB cable seated. A disconnect during a permanent save can brick the controller.

This project is MIT licensed. HID command sequences, guards, and report layouts are derived from DualShock Tools, Copyright (c) 2024 the_al. See [LICENSE](LICENSE) and [docs/MAPPING.md](docs/MAPPING.md).

## Download

Download the latest Windows x64 build from [GitHub Releases](https://github.com/zhituha/dualshock-tools-native/releases):

- `dualshock-tools-native-vX.Y.Z-x64.exe`
- `dualshock-tools-native-vX.Y.Z-x64.exe.sha256`

Check the checksum before running the exe:

```bat
certutil -hashfile dualshock-tools-native-v0.5.0-x64.exe SHA256
```

Compare the printed hash with the `.sha256` file. The window title and **About** show the same version as the release tag.

## Screenshots

Live input with the DualShock 4 drawing:

![Live input](docs/screenshots/live-input.png)

Calibration cards, with the arrow to permanent save:

![Calibration tab](docs/screenshots/calibration.png)

Center-calibration wizard:

![Center calibration wizard](docs/screenshots/calibration-wizard.png)

Local service history, PDF report export, and Show in folder:

![History tab](docs/screenshots/history.png)

## Features

### Read-only

These screens do not write calibration or NVS data:

| Feature | Notes |
| --- | --- |
| Device detection | VID/PID and gamepad HID collection |
| USB connect and live input | Sticks, buttons, triggers, battery, IMU |
| Controller drawing | DualShock 4 / DualSense / Edge, with live buttons, sticks, triggers, and touch circles |
| Touchpad | Finger active state, id, coordinates, and click |
| Bluetooth live view | Only when Windows exposes full reports |
| Controller info | Firmware, board, serial or Bluetooth address, clone heuristics |
| NVS status query | Sends a query command; does not unlock or write flash |
| DualSense usage telemetry | When firmware is new enough |
| Local service log and History | Connects and calibrations stay in `Documents\DualShock Tools\`. **Export report** writes a PDF; **Show in folder** selects it in Explorer |

### Writes to the controller

These actions change controller state. Calibration writes RAM first. Permanent save writes flash.

| Feature | What it writes |
| --- | --- |
| Stick center calibration | RAM, until you save permanently |
| Stick range calibration | RAM, until you save permanently |
| DualSense finetune write | RAM |
| Save permanently | **Flash.** NVS unlock + lock; Edge uses the module sequence |
| NVS lock / unlock | Controller NVS lock state |
| Controller reset | Reboots the controller |

Warnings:

- Calibration and every write need USB. Bluetooth live view is read-only.
- Writes are refused on clones and on outdated DualSense firmware.
- Permanent save, NVS unlock, finetune write, and reboot require a confirmation checkbox.
- Unplug the controller to undo RAM calibration. Flash writes cannot be undone by unplugging.
- Close Steam, DSX, and other tools that hold the controller if Windows blocks HID access.

### Not yet implemented

- Quick-test suite (rumble, adaptive triggers, speaker, microphone, lights)
- Full DualSense finetune editor (circularity / directional sliders)
- Calibration history restore from the original browser `localStorage`
- Output reports (LED, rumble) except as needed later
- Translations and the original web UI chrome
- Permanent-save progress modal for Edge (the sequence itself is implemented)

## Supported devices

VID `0x054C` with:

| PID | Device |
| --- | --- |
| `0x05C4` | DualShock 4 v1 |
| `0x09CC` | DualShock 4 v2 |
| `0x0CE6` | DualSense |
| `0x0DF2` | DualSense Edge |
| `0x0E45` / `0x0E46` | PS VR2 left / right (experimental, as in the original) |

USB is required for the info feature reports the original uses, and for every write. The original web app currently refuses Bluetooth (`reportLen != 63`).

Only official controllers are supported. Clone detection follows the original heuristics and disables calibration.

## First checks on real hardware

1. Plug the controller in over USB. Run the exe. Press **Refresh**, then **Connect**.
2. Confirm the device name, USB link, battery, controller drawing, touchpad, and **Live input**.
3. Open **Controller info** and check firmware date, serial or Bluetooth address, board model, and NVS status.
4. Open **History** after a connect. The service log records identity, and a later calibration adds before/after stick measurements. **Export report** writes a printable A4 PDF. **Show in folder** opens that file in Explorer. **Export HTML** is still available as a secondary copy.
5. The service log is `Documents\DualShock Tools\service-log.jsonl`. Each line includes a SHA-256 hash of the previous line. If that chain is broken, the app shows a warning and does not append further records.
6. Only after the read-only checks, try center or range calibration. Click the **Stick center** or **Stick range** card. The arrow under those cards points to **Save changes permanently**.
7. Permanent save, NVS unlock, finetune write, and reboot all require an explicit confirmation dialog.

The executable does not use ANSI file APIs. A Windows user profile path with Cyrillic characters is supported.

The app does not contact any server. Original DualShock Tools analytics (`the.al`) were not ported.

## If the window does not open

Run from a terminal:

```bat
dualshock-tools-native-v0.5.0-x64.exe --debug
```

`--debug` opens a console with startup logs. A log file is also written next to the exe, or to `%LOCALAPPDATA%\DualShockTools\dualshock-tools.log` if that folder is not writable. Crashes show a message box and the same log.

`--smoke-test` initializes the renderer and hidapi, enumerates controllers, then exits.

The first delivered GNU/MinGW build could crash on startup with `0xC0000005` because of a HIGHLOW relocation onto a thread-local displacement. Current releases are MSVC x64 builds.

## Build

### Windows x64 release (MSVC)

On Windows, install Rust and Visual Studio Build Tools, then:

```bat
cargo build --release --locked --target x86_64-pc-windows-msvc
target\x86_64-pc-windows-msvc\release\dualshock-tools.exe --smoke-test
```

From Linux, the delivered artifact is produced with cargo-xwin:

```bash
cargo install cargo-xwin
./scripts/build-windows.sh
```

The script writes `dist/dualshock-tools.exe`.

Do not ship a `x86_64-pc-windows-gnu` build made with Rust 1.101 and MinGW binutils older than 2.44.

### Tests

```bash
cargo test --locked
```

Unit tests check report encoding/decoding against byte sequences from the original JS. They do not need a controller.

Push and pull-request CI builds the MSVC exe on `windows-latest`, runs the tests and `--smoke-test`, and uploads the exe as a workflow artifact.

## Cut a release

1. Set `version` in `Cargo.toml` to the new semantic version, for example `0.5.1`.
2. Move the finished notes from `[Unreleased]` into a new `## [0.5.1] - YYYY-MM-DD` section in [CHANGELOG.md](CHANGELOG.md).
3. Commit those two files.
4. Tag the commit with the same version, prefixed by `v`:

```bash
git tag v0.5.1
git push origin v0.5.1
```

The release workflow runs on that tag. It checks that the tag matches `Cargo.toml`, builds the MSVC x64 exe, runs tests and `--smoke-test`, and creates a GitHub Release with:

- `dualshock-tools-native-v0.5.1-x64.exe`
- the SHA-256 checksum file
- release notes taken from that CHANGELOG section

## Safety model

- Read-only screens never send calibration or NVS unlock commands.
- Calibration begin/sample/end use the same feature reports and status-word checks as the original JS.
- Permanent save uses the original `flash()` sequence: NVS unlock, then NVS lock. DualSense Edge uses the original module unlock / store / lock sequence.
- Writes are refused on Bluetooth, on clones, and on outdated DualSense firmware, matching the original disable bits.
- Permanent writes require a checkbox confirmation.

## License and attribution

This project is MIT licensed. See [LICENSE](LICENSE).

It reimplements [dualshock-tools/dualshock-tools.github.io](https://github.com/dualshock-tools/dualshock-tools.github.io), Copyright (c) 2024 the_al, also MIT licensed. The native port keeps that attribution. Report-layout notes are in [docs/MAPPING.md](docs/MAPPING.md).
