# DualShock Tools for Windows (native)

Native Windows x64 desktop reimplementation of [DualShock Tools](https://github.com/dualshock-tools/dualshock-tools.github.io) ([live site](https://dualshock-tools.github.io/)). It talks to Sony controllers through **hidapi**, not WebHID, a browser, WebView, or Electron.

This project is MIT licensed. The HID command sequences, guards, and report layouts are derived from DualShock Tools, Copyright (c) 2024 the_al. See [LICENSE](LICENSE) and [docs/MAPPING.md](docs/MAPPING.md).

**This tool can permanently change controller flash.** Calibration without replacing worn sticks can make drift worse. Keep the battery connected and the USB cable seated. A disconnect during a permanent save can brick the controller.

## Supported devices

VID `0x054C` with:

| PID | Device |
| --- | --- |
| `0x05C4` | DualShock 4 v1 |
| `0x09CC` | DualShock 4 v2 |
| `0x0CE6` | DualSense |
| `0x0DF2` | DualSense Edge |
| `0x0E45` / `0x0E46` | PS VR2 left / right (experimental, as in the original) |

USB is required for info feature reports that the original uses, and for every write. The original web app currently refuses Bluetooth (`reportLen != 63`). This app can show a Bluetooth live view when Windows exposes full reports, but calibration and NVS writes stay USB-only.

Only official controllers are supported. Clone detection follows the original heuristics and disables calibration.

## What to test first on real hardware

Start with **read-only** features:

1. Plug the controller in over USB. Run `dualshock-tools.exe`. Press **Refresh**, then **Connect**.
2. Confirm the device name, USB link, battery, and **Live input** sticks/buttons.
3. Open **Controller info** and check firmware date, serial (DualSense), board model, NVS status.
4. Only after that, try center/range calibration. Those writes stay in RAM until **Save changes permanently**. Unplug to undo RAM changes.
5. Permanent save, NVS unlock, finetune write, and reboot all require an explicit confirmation dialog.

If Windows blocks HID access, close Steam / DSX / other tools that hold the controller.

The executable does not use ANSI file APIs. A Windows user profile path with Cyrillic characters is supported.

## Feature status

### Implemented

| Feature | Device writes? |
| --- | --- |
| Device detection (VID/PID, gamepad HID collection) | Read-only |
| USB connect, live sticks, buttons, triggers, battery, IMU | Read-only |
| Bluetooth live view when full reports are available | Read-only |
| DualShock 4 / DualSense / Edge / VR2 info and firmware fields | Read-only |
| NVS status query | Read-only (sends a query command) |
| DualSense usage telemetry when firmware is new enough | Read-only |
| Stick center calibration (step and quick) | Writes RAM |
| Stick range calibration | Writes RAM |
| DualSense finetune 12-value read/write | Read, then RAM write |
| Save permanently (NVS unlock + lock; Edge module sequence) | **Permanent flash write** |
| NVS lock / unlock, controller reset | Write |
| Confirmation dialogs before calibration start, NVS unlock, finetune, reset, permanent save | UI guard |

### Not yet implemented

- Quick-test suite (rumble, adaptive triggers, speaker, microphone, lights)
- Full DualSense finetune editor (circularity / directional sliders)
- Calibration history restore
- Output reports (LED, rumble) except as needed later
- Translations and the original web UI chrome
- Permanent-save progress modal for Edge (the sequence itself is implemented)

## Build

### Windows x64 release (from Linux, as used for the delivered artifact)

```bash
sudo apt-get install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
./scripts/build-windows.sh
```

The script writes `dist/dualshock-tools.exe`.

Manual equivalent:

```bash
cargo build --release --target x86_64-pc-windows-gnu
```

### Native Windows

Install Rust and Visual Studio Build Tools, then:

```bat
cargo build --release
```

### Tests (any host)

```bash
cargo test
```

Unit tests check report encoding/decoding against byte sequences from the original JS. They do not need a controller.

## Safety model

- Read-only screens never send calibration or NVS unlock commands.
- Calibration begin/sample/end use the same feature reports and status-word checks as the original JS.
- Permanent save uses the original `flash()` sequence: NVS unlock, then NVS lock. DualSense Edge uses the original module unlock / store / lock sequence.
- Writes are refused on Bluetooth, on clones, and on outdated DualSense firmware, matching the original disable bits.
- Permanent writes require a checkbox confirmation.

## Artifact

Release build output: `dist/dualshock-tools.exe` (Windows x64).
