//! Open the system file manager with an exported report selected.

use std::path::{Path, PathBuf};

pub fn explorer_select_params(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

pub fn show_in_folder(path: &Path) -> Result<(), String> {
    let path = canonicalize_if_possible(path);
    if !path.exists() {
        return Err(format!("File not found: {}", path.display()));
    }
    platform_show_in_folder(&path)
}

fn canonicalize_if_possible(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(windows)]
fn platform_show_in_folder(path: &Path) -> Result<(), String> {
    if show_with_shell_items(path).is_ok() {
        return Ok(());
    }
    show_with_explorer_select(path)
}

#[cfg(windows)]
fn show_with_shell_items(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let pidl = ILCreateFromPathW(wide.as_ptr());
        if pidl.is_null() {
            return Err("ILCreateFromPathW failed".into());
        }
        let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
        ILFree(pidl as *const _);
        if hr < 0 {
            return Err(format!("SHOpenFolderAndSelectItems failed: 0x{hr:08X}"));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn show_with_explorer_select(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let operation = wide("open");
    let file = wide("explorer.exe");
    let params: Vec<u16> = std::ffi::OsStr::new(&explorer_select_params(path))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) <= 32 {
        return Err(format!(
            "Explorer could not select {}: code {}",
            path.display(),
            result as isize
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn platform_show_in_folder(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path);
    std::process::Command::new("xdg-open")
        .arg(parent)
        .spawn()
        .map_err(|e| format!("Cannot open {}: {e}", parent.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn explorer_select_quotes_paths_with_spaces_and_cyrillic() {
        let path = Path::new(r"C:\Users\Еугене\Documents\DualShock Tools\reports\11-22-33-44-55-66.pdf");
        let params = explorer_select_params(path);
        assert!(params.starts_with("/select,\""));
        assert!(params.ends_with('"'));
        assert!(params.contains(r"C:\Users\Еугене\Documents\DualShock Tools\reports\11-22-33-44-55-66.pdf"));
        assert!(params.contains(' '));
    }
}
