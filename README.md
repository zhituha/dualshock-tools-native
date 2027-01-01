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
2. Confirm the device name, USB link, battery, the controller drawing, touchpad fingers, and **Live input** sticks/buttons. Live input should follow the controller immediately. The window follows the Windows light or dark theme, and warning text stays dark on a light background. The window opens sized for the current monitor, including 1366x768 and 1920x1080 at 100%, 125%, and 150% scaling. If a panel is taller than the window, a scrollbar stays visible; nothing is clipped without one.
3. Open **Controller info** and check firmware date, serial (DualSense), board model, NVS status. Open **History** after a connect: the local service log records the controller identity, and a later calibration adds before/after stick measurements. **Export report** writes a readable HTML file for that controller.
4. The service log lives in `Documents\DualShock Tools\service-log.jsonl`. Each line includes a SHA-256 hash of the previous line. If that chain is broken, the app shows a warning and does not append further records.
5. Only after that, try center/range calibration. Click anywhere on the **Stick center** or **Stick range** card to open that wizard. The arrow under those cards points to **Save changes permanently**, which is the next step after calibrating. Each wizard shows the current step, live sticks, target markers, and progress. Advance with **Continue**, Space, Enter, or the controller Cross button. Release Cross before the next step. Cross is ignored while a sample is being stored, and during range sampling until **Done** unlocks. Those writes stay in RAM until **Save changes permanently**. Unplug to undo RAM changes.
6. Permanent save, NVS unlock, finetune write, and reboot all require an explicit confirmation dialog.

If Windows blocks HID access, close Steam / DSX / other tools that hold the controller.

The executable does not use ANSI file APIs. A Windows user profile path with Cyrillic characters is supported.

The app does not contact any server. Original DualShock Tools analytics (`the.al`) were not ported.

## Previous GNU build crash

The first delivered `dualshock-tools.exe` (6,178,816 bytes, PE timestamp `0x6b37e0a3`) was a Rust 1.101 `x86_64-pc-windows-gnu` build linked with MinGW binutils 2.41. On Windows 11 it exited immediately with `0xC0000005` at fault offset `0x18203`. That offset is inside the Rust `main` entry, where LTO inlined thread-local startup. The crashing instruction is a TLS field load, and the PE relocation table applied a HIGHLOW fixup to that instruction's displacement. Under ASLR the displacement was rewritten and the process died before a window appeared. The Cyrillic Downloads path, hidapi, and the GPU renderer are not involved: the fault happens before those stages.

The replacement artifact is an MSVC x64 build. Its relocation table contains DIR64 entries only.

### If the window does not open

Run from a terminal:

```bat
dualshock-tools.exe --debug
```

`--debug` opens a console with startup logs. A log file is also written next to the exe, or to `%LOCALAPPDATA%\DualShockTools\dualshock-tools.log` if that folder is not writable. Crashes show a message box and the same log.

`--smoke-test` initializes the renderer and hidapi, enumerates controllers, then exits.

## Feature status

### Implemented

| Feature | Device writes? |
| --- | --- |
| Device detection (VID/PID, gamepad HID collection) | Read-only |
| USB connect, live sticks, buttons, triggers, battery, IMU | Read-only |
| DualShock 4 / DualSense / Edge controller drawing with live buttons, sticks, triggers, and touch circles | Read-only |
| Touchpad fingers (active, id, coordinates) and touchpad click | Read-only |
| Bluetooth live view when full reports are available | Read-only |
| DualShock 4 / DualSense / Edge / VR2 info and firmware fields | Read-only |
| NVS status query | Read-only (sends a query command) |
| DualSense usage telemetry when firmware is new enough | Read-only |
| Stick center calibration wizard (four steps, plus quick) | Writes RAM |
| Stick range calibration wizard with live sticks and progress | Writes RAM |
| DualSense finetune 12-value read/write | Read, then RAM write |
| Save permanently (NVS unlock + lock; Edge module sequence) | **Permanent flash write** |
| NVS lock / unlock, controller reset | Write |
| Confirmation dialogs before calibration start, NVS unlock, finetune, reset, permanent save | UI guard |
| Local controller service log, History tab, hash-chain check, and HTML report export | Local files only |

### Not yet implemented

- Quick-test suite (rumble, adaptive triggers, speaker, microphone, lights)
- Full DualSense finetune editor (circularity / directional sliders)
- Calibration history restore from the original browser `localStorage`
- Output reports (LED, rumble) except as needed later
- Translations and the original web UI chrome
- Permanent-save progress modal for Edge (the sequence itself is implemented)

## Build

### Windows x64 release (MSVC, preferred)

On Windows, install Rust and Visual Studio Build Tools, then:

```bat
cargo build --release --target x86_64-pc-windows-msvc
target\x86_64-pc-windows-msvc\release\dualshock-tools.exe --smoke-test
```

From Linux, the delivered artifact is produced with cargo-xwin:

```bash
cargo install cargo-xwin
./scripts/build-windows.sh
```

The script writes `dist/dualshock-tools.exe`.

Do not ship a `x86_64-pc-windows-gnu` build made with Rust 1.101 and MinGW binutils older than 2.44. That combination can emit a HIGHLOW relocation onto a thread-local displacement; Windows ASLR then corrupts the instruction and the process dies with `0xC0000005` before a window appears.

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

Release build output: `dist/dualshock-tools.exe` (Windows x64, MSVC).
