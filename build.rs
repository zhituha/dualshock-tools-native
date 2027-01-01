//! Embed Windows version information from Cargo.toml into the executable.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let quad = version_quad(&version);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("dualshock-tools.rc");
    let res_path = out_dir.join("dualshock-tools.res");
    let manifest_path = out_dir.join("dualshock-tools.manifest");

    fs::write(
        &manifest_path,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#,
    )
    .expect("write dpi manifest");

    let rc = format!(
        r#"1 VERSIONINFO
FILEVERSION {fv0},{fv1},{fv2},{fv3}
PRODUCTVERSION {fv0},{fv1},{fv2},{fv3}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "DualShock Tools native Windows port"
            VALUE "FileDescription", "Native Windows desktop reimplementation of DualShock Tools for Sony controllers"
            VALUE "FileVersion", "{version}.0"
            VALUE "InternalName", "dualshock-tools"
            VALUE "LegalCopyright", "Copyright (c) 2024 the_al; Copyright (c) 2026 DualShock Tools native Windows port contributors. MIT License."
            VALUE "OriginalFilename", "dualshock-tools.exe"
            VALUE "ProductName", "DualShock Tools"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
1 RT_MANIFEST "{manifest}"
"#,
        fv0 = quad[0],
        fv1 = quad[1],
        fv2 = quad[2],
        fv3 = quad[3],
        version = version,
        manifest = manifest_path.display().to_string().replace('\\', "/"),
    );
    fs::write(&rc_path, rc).expect("write version resource");
    compile_resource(&rc_path, &res_path);
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn version_quad(version: &str) -> [u16; 4] {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut parts = core.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
    [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ]
}

fn compile_resource(rc_path: &Path, res_path: &Path) {
    let candidates = resource_compilers();
    let mut errors = Vec::new();
    for compiler in candidates {
        let status = if compiler.ends_with("llvm-rc") || compiler.ends_with("llvm-rc.exe") {
            Command::new(&compiler)
                .arg(format!("/fo{}", res_path.display()))
                .arg(rc_path)
                .status()
        } else if compiler.contains("windres") {
            Command::new(&compiler)
                .args(["-O", "coff", "-o"])
                .arg(res_path)
                .arg(rc_path)
                .status()
        } else {
            Command::new(&compiler)
                .arg("/nologo")
                .arg(format!("/fo{}", res_path.display()))
                .arg(rc_path)
                .status()
        };
        match status {
            Ok(status) if status.success() && res_path.exists() => return,
            Ok(status) => errors.push(format!("{compiler} exited with {status}")),
            Err(err) => errors.push(format!("{compiler}: {err}")),
        }
    }
    panic!(
        "Could not compile the Windows version resource. Tried: {}",
        errors.join("; ")
    );
}

fn resource_compilers() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(explicit) = env::var("RC") {
        out.push(explicit);
    }
    for name in ["rc.exe", "rc", "llvm-rc", "llvm-rc.exe", "windres", "llvm-windres"] {
        out.push(name.to_string());
    }
    if let Ok(kits) = env::var("WindowsSdkVerBinPath") {
        out.push(Path::new(&kits).join("x64").join("rc.exe").display().to_string());
    }
    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries.filter_map(|entry| entry.ok().map(|e| e.path())).collect();
        versions.sort();
        for version_dir in versions.into_iter().rev() {
            let candidate = version_dir.join("x64").join("rc.exe");
            if candidate.is_file() {
                out.push(candidate.display().to_string());
            }
        }
    }
    out
}
