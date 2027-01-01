# Build from source

Official GitHub Releases are **Windows x64 only**. Linux and macOS builds are community/untested: they can compile and may run, but they are not part of the supported release.

The crate requires Rust 1.85 or newer. Install [rustup](https://rustup.rs/) first.

```bash
git clone https://github.com/zhituha/dualshock-tools-native.git
cd dualshock-tools-native
```

## Windows (MSVC)

This is the supported build.

1. Install [Rust](https://rustup.rs/) and [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload (MSVC toolchain and Windows SDK).
2. Add the MSVC target and build:

```bat
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked --target x86_64-pc-windows-msvc
```

The executable lands at:

```text
target\x86_64-pc-windows-msvc\release\dualshock-tools.exe
```

If the default host toolchain is already `stable-x86_64-pc-windows-msvc`, `cargo build --release --locked` also works and writes `target\release\dualshock-tools.exe`.

Run the smoke test:

```bat
target\x86_64-pc-windows-msvc\release\dualshock-tools.exe --smoke-test
```

`--smoke-test` initializes the renderer and hidapi, enumerates controllers, then exits.

Do not ship a `x86_64-pc-windows-gnu` build made with Rust 1.101 and MinGW binutils older than 2.44. That combination can crash on startup under ASLR.

From Linux, the same MSVC artifact can be cross-built with cargo-xwin:

```bash
cargo install cargo-xwin
./scripts/build-windows.sh
```

That script writes `dist/dualshock-tools.exe`.

## Linux

Linux builds are community/untested. Official releases do not include a Linux binary.

This crate uses hidapi's hidraw backend (`linux-static-hidraw`), so a system `libhidapi` is not required. You still need udev development files and the usual egui/eframe GUI libraries.

Debian/Ubuntu:

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential pkg-config libudev-dev \
  libxkbcommon-dev libxkbcommon-x11-0 \
  libwayland-dev libx11-dev libxcb1-dev libxcursor-dev libxi-dev libxrandr-dev \
  libgl1-mesa-dev
```

If you disable the hidraw backend and link the system hidapi instead, also install `libhidapi-dev` (or `libhidapi-hidraw0` / `libhidapi-libusb0` at runtime).

Build and smoke-test:

```bash
cargo build --release --locked
./target/release/dualshock-tools --smoke-test
```

The binary lands at `target/release/dualshock-tools`.

### udev rules for Sony controllers

Without a udev rule, hidraw nodes for VID `054c` are often root-only. Create `/etc/udev/rules.d/70-dualshock-tools.rules`:

```udev
# Sony DualShock 4 / DualSense / DualSense Edge / PS VR2 (VID 054c)
KERNEL=="hidraw*", ATTRS{idVendor}=="054c", MODE="0660", GROUP="plugdev", TAG+="uaccess"
```

Reload the rules and replug the controller:

```bash
sudo udevadm control --reload-rules
sudo udevadm trigger
```

If your user is not in `plugdev`, add the account and log out and back in:

```bash
sudo usermod -aG plugdev "$USER"
```

`TAG+="uaccess"` grants the active local seat access even without `plugdev`.

## macOS

macOS builds are community/untested. Official releases do not include a macOS binary.

1. Install the Xcode Command Line Tools:

```bash
xcode-select --install
```

2. Install Rust with rustup, then build:

```bash
cargo build --release --locked
./target/release/dualshock-tools --smoke-test
```

The binary lands at `target/release/dualshock-tools`.

Gatekeeper will block this unsigned binary if it was downloaded or copied from another machine. Allow it with **System Settings → Privacy & Security → Open Anyway**, or from Terminal:

```bash
xattr -d com.apple.quarantine ./target/release/dualshock-tools
```

A locally built binary that never received a quarantine attribute can usually be run directly.

## Tests

```bash
cargo test --locked
```

Unit tests check report encoding and decoding. They do not need a controller.
