//! Startup diagnostics: log file, panic hook, Windows SEH fallback, --debug console.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static DEBUG: AtomicBool = AtomicBool::new(false);
static SMOKE: AtomicBool = AtomicBool::new(false);
static SUPPRESS_DIALOG: AtomicBool = AtomicBool::new(false);
static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static HOOKS_INSTALLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Default)]
pub struct Args {
    pub debug: bool,
    pub smoke_test: bool,
    pub help: bool,
}

pub fn parse_args<I, S>(args: I) -> Args
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = Args::default();
    for arg in args {
        match arg.as_ref() {
            "--debug" | "-d" => out.debug = true,
            "--smoke-test" => out.smoke_test = true,
            "--help" | "-h" => out.help = true,
            _ => {}
        }
    }
    out
}

pub fn help_text() -> &'static str {
    "DualShock Tools\n\
     \n\
     Usage:\n\
       dualshock-tools.exe [--debug] [--smoke-test]\n\
     \n\
       --debug        Open a console and write verbose startup logs\n\
       --smoke-test   Init renderer + hidapi, enumerate devices, then exit\n"
}

pub fn init(args: &Args) {
    DEBUG.store(args.debug || args.smoke_test, Ordering::SeqCst);
    SMOKE.store(args.smoke_test, Ordering::SeqCst);
    if args.debug || args.help {
        attach_console();
    }
    let path = resolve_log_path();
    if let Ok(mut slot) = LOG_PATH.lock() {
        *slot = Some(path.clone());
    }
    let _ = write_line(&format!(
        "=== DualShock Tools start pid={} debug={} smoke={} ===",
        std::process::id(),
        args.debug,
        args.smoke_test
    ));
    stage("diagnostics initialized");
    info(&format!("log file: {}", path.display()));
    if let Ok(exe) = std::env::current_exe() {
        info(&format!("exe: {}", exe.display()));
    }
    install_hooks();
}

pub fn is_debug() -> bool {
    DEBUG.load(Ordering::SeqCst)
}

pub fn is_smoke() -> bool {
    SMOKE.load(Ordering::SeqCst)
}

pub fn log_path() -> Option<PathBuf> {
    LOG_PATH.lock().ok().and_then(|g| g.clone())
}

pub fn stage(msg: &str) {
    info(&format!("stage: {msg}"));
}

pub fn info(msg: &str) {
    let _ = write_line(&format!("INFO  {msg}"));
    if is_debug() {
        eprintln!("{msg}");
        log::info!("{msg}");
    }
}

pub fn error(msg: &str) {
    let _ = write_line(&format!("ERROR {msg}"));
    eprintln!("{msg}");
    log::error!("{msg}");
}

pub fn fatal(msg: &str) -> ! {
    error(msg);
    show_error_box(msg);
    std::process::exit(1);
}

pub fn set_suppress_dialog(suppress: bool) {
    SUPPRESS_DIALOG.store(suppress, Ordering::SeqCst);
}

pub fn show_error_box(msg: &str) {
    if SUPPRESS_DIALOG.load(Ordering::SeqCst) || (is_smoke() && !DEBUG.load(Ordering::SeqCst)) {
        // Smoke tests still write the log; skip a blocking dialog on CI.
        return;
    }
    platform_message_box("DualShock Tools", msg);
}

/// Candidate log locations: next to the exe, then %LOCALAPPDATA%\DualShockTools.
pub fn log_path_candidates(exe_dir: Option<&Path>, local_app_data: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = exe_dir {
        out.push(dir.join("dualshock-tools.log"));
    }
    if let Some(dir) = local_app_data {
        out.push(dir.join("DualShockTools").join("dualshock-tools.log"));
    }
    out
}

pub fn first_writable_log_path(candidates: &[PathBuf]) -> Option<PathBuf> {
    for path in candidates {
        if let Some(parent) = path.parent() {
            if fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        if OpenOptions::new().create(true).append(true).open(path).is_ok() {
            return Some(path.clone());
        }
    }
    None
}

fn resolve_log_path() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let local = local_app_data_dir();
    let candidates = log_path_candidates(exe_dir.as_deref(), local.as_deref());
    first_writable_log_path(&candidates).unwrap_or_else(|| {
        std::env::temp_dir().join("dualshock-tools.log")
    })
}

fn local_app_data_dir() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(v));
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
}

fn write_line(msg: &str) -> std::io::Result<()> {
    let path = log_path().unwrap_or_else(|| std::env::temp_dir().join("dualshock-tools.log"));
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    writeln!(file, "{ts} {msg}")?;
    file.flush()
}

fn install_hooks() {
    if HOOKS_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::panic::set_hook(Box::new(|info| {
        let mut msg = format!("panic: {info}");
        let bt = std::backtrace::Backtrace::force_capture();
        msg.push_str("\n\n");
        msg.push_str(&bt.to_string());
        error(&msg);
        show_error_box(&format!(
            "DualShock Tools crashed.\n\n{info}\n\nDetails were written to the log file."
        ));
    }));
    install_seh_fallback();
}

#[cfg(not(windows))]
fn attach_console() {}

#[cfg(not(windows))]
fn platform_message_box(_title: &str, _msg: &str) {}

#[cfg(not(windows))]
fn install_seh_fallback() {}

#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        AllocConsole, AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            let _ = AllocConsole();
        }
        let conout: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        let handle = CreateFileW(
            conout.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle != INVALID_HANDLE_VALUE {
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
            let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
        }
    }
}

#[cfg(windows)]
fn platform_message_box(title: &str, msg: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let msg_w: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
fn install_seh_fallback() {
    use windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter;
    unsafe {
        SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
    }
}

#[cfg(windows)]
unsafe extern "system" fn unhandled_exception_filter(
    info: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS,
) -> i32 {
    // EXCEPTION_EXECUTE_HANDLER
    const EXECUTE_HANDLER: i32 = 1;
    let mut code = 0u32;
    let mut addr = 0usize;
    if !info.is_null() {
        let rec = (*info).ExceptionRecord;
        if !rec.is_null() {
            code = (*rec).ExceptionCode as u32;
            addr = (*rec).ExceptionAddress as usize;
        }
    }
    let msg = format!(
        "unhandled Windows exception code=0x{code:08X} address=0x{addr:016X}"
    );
    let _ = write_line(&format!("ERROR {msg}"));
    platform_message_box(
        "DualShock Tools",
        &format!(
            "DualShock Tools crashed with a Windows exception.\n\n{msg}\n\nDetails were written to the log file."
        ),
    );
    EXECUTE_HANDLER
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_debug_and_smoke_flags() {
        let args = parse_args(["dualshock-tools", "--debug", "--smoke-test"]);
        assert!(args.debug);
        assert!(args.smoke_test);
        assert!(!args.help);
    }

    #[test]
    fn log_candidates_prefer_exe_dir_then_local_app_data() {
        let exe = PathBuf::from("/tmp/тест-профиль/Downloads");
        let local = PathBuf::from("/tmp/тест-профиль/AppData/Local");
        let c = log_path_candidates(Some(&exe), Some(&local));
        assert_eq!(c[0], exe.join("dualshock-tools.log"));
        assert_eq!(
            c[1],
            local.join("DualShockTools").join("dualshock-tools.log")
        );
    }

    #[test]
    fn first_writable_log_path_accepts_cyrillic_directory() {
        let dir = std::env::temp_dir().join("тест-dualshock-log");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let candidates = vec![dir.join("dualshock-tools.log")];
        let chosen = first_writable_log_path(&candidates).unwrap();
        assert_eq!(chosen, candidates[0]);
        let _ = fs::remove_dir_all(&dir);
    }
}
