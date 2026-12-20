//! Release builds never open the client or engine with a filtered user token.
//! The release packaging manifest requests elevation before this fallback runs.
use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}
fn quote_arg(value: &OsStr) -> Vec<u16> {
    let mut result = vec![b'"' as u16];
    let mut slashes = 0;
    for ch in value.encode_wide() {
        if ch == b'\\' as u16 {
            slashes += 1;
            continue;
        }
        result.extend(std::iter::repeat_n(
            b'\\' as u16,
            if ch == b'"' as u16 {
                slashes * 2 + 1
            } else {
                slashes
            },
        ));
        slashes = 0;
        result.push(ch);
    }
    result.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    result.push(b'"' as u16);
    result
}
/// Whether this process already runs elevated. Checked once; shown in the title bar.
pub fn is_admin() -> bool {
    static ADMIN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ADMIN.get_or_init(|| unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } != 0)
}
pub fn ensure_admin() -> anyhow::Result<bool> {
    if (cfg!(debug_assertions) && !cfg!(feature = "memory-profile")) || cfg!(feature = "ui-verify") {
        return Ok(true);
    }
    use windows_sys::Win32::UI::{
        Shell::{IsUserAnAdmin, ShellExecuteW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    if unsafe { IsUserAnAdmin() } != 0 {
        return Ok(true);
    }
    let exe = wide(std::env::current_exe()?.as_os_str());
    let directory = wide(std::env::current_dir()?.as_os_str());
    let mut parameters = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if !parameters.is_empty() {
            parameters.push(b' ' as u16);
        }
        parameters.extend(quote_arg(&arg));
    }
    parameters.push(0);
    let verb = wide(OsStr::new("runas"));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            parameters.as_ptr(),
            directory.as_ptr(),
            SW_SHOWNORMAL,
        )
    } as isize;
    anyhow::ensure!(
        result > 32,
        "Administrator approval is required to start Rust Toolbox."
    );
    Ok(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relaunch_preserves_spaces_quotes_and_trailing_directory_separators() {
        let quote = |value: &str| String::from_utf16(&quote_arg(OsStr::new(value))).unwrap();
        assert_eq!(quote("--profile"), "\"--profile\"");
        assert_eq!(quote("C:\\Rust Toolbox\\"), "\"C:\\Rust Toolbox\\\\\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
    }
}
