//! `Rust Toolbox.exe`: installs a downloaded update, then starts the app,
//! `bin\electron.exe --profile <this folder>`. Installing happens here, before
//! the app runs, so none of its files are in use. The new version gets
//! [`START_TIMEOUT`] to open its window; if it quits first, the old files go
//! back and the old version starts. See `toolbox_native::updates`.
#![windows_subsystem = "windows"]
use std::{
    ffi::OsString,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use toolbox_native::updates;

/// This build's version: a staged update installs only if it is newer.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const START_TIMEOUT: Duration = Duration::from_secs(90);
const INCOMPLETE: &str =
    "The release folder is incomplete. Keep Rust Toolbox.exe, bin, data, modules and the JSON settings together.";

fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Rust Toolbox".encode_utf16().chain(Some(0)).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

fn complete(root: &Path) -> bool {
    ["profile.json", "game-client.json", "data/data.json", "bin/electron.exe", "bin/tera-client-interface-64.dll"]
        .iter()
        .all(|path| root.join(path).is_file())
        && root.join("modules").is_dir()
}

fn start(root: &Path, args: &[OsString]) -> std::io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(root.join("bin").join("electron.exe"))
        .arg("--profile")
        .arg(root)
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// Waits for process `pid` to end. False if it still runs after `timeout`.
fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return true; // Already gone.
        }
        let ended = WaitForSingleObject(process, timeout.as_millis() as u32) == WAIT_OBJECT_0;
        CloseHandle(process);
        ended
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let executable = std::env::current_exe()?;
    let root = executable.parent().ok_or("Cannot find Toolbox folder")?.to_path_buf();
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args == ["--check-layout"] {
        return if complete(&root) { Ok(()) } else { Err(INCOMPLETE.into()) };
    }
    // The app's "Restart now" starts this with --after <its process id>.
    if args.first().and_then(|arg| arg.to_str()) == Some("--after") {
        let pid: u32 = args
            .get(1)
            .and_then(|pid| pid.to_str()?.parse().ok())
            .ok_or("--after needs a process id")?;
        args.drain(..2);
        if !wait_for_exit(pid, Duration::from_secs(60)) {
            return Ok(()); // It didn't close; never run two copies.
        }
    }
    // Only one launcher handles updates at a time; a second just starts the app.
    let lock = updates::lock_launcher(&root);
    let mut installed = false;
    if lock.is_some() {
        // An update from last time whose window never opened goes back first.
        if let Err(error) = updates::rollback(&root) {
            show_error(&format!("{error:#}"));
        }
        updates::tidy(&root);
        installed = updates::apply_staged(&root, VERSION).is_some_and(|result| result.installed);
    }
    if !complete(&root) {
        if installed {
            let _ = updates::rollback(&root);
        }
        return Err(INCOMPLETE.into());
    }
    let mut app = start(&root, &args)?;
    if installed {
        let deadline = Instant::now() + START_TIMEOUT;
        while updates::has_pending_install(&root) && Instant::now() < deadline {
            if app.try_wait()?.is_some() {
                // It quit before its window opened: go back and start the old version.
                if updates::has_pending_install(&root) {
                    updates::rollback(&root)?;
                    start(&root, &args)?;
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        // Still unconfirmed after the timeout: the next start rolls it back.
    }
    drop(lock);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        show_error(&error.to_string());
        std::process::exit(1);
    }
}
