//! Keeps TCC's copy of GPUI apart from the app's.
//!
//! GPUI has a hidden window for its messages, and registers the kind of that window for the whole
//! program. The app was first, so Windows would give the messages of TCC's one to the app's GPUI.
//! With the manifest in this DLL (`windows.manifest`), the kind gets a name of its own while TCC's is made.
use anyhow::{ensure, Context as _, Result};
use windows_sys::Win32::{
    Foundation::{HMODULE, INVALID_HANDLE_VALUE},
    System::{ApplicationInstallationAndServicing::*, LibraryLoader::*},
    UI::WindowsAndMessaging::{GetClassInfoW, WNDCLASSW},
};

/// GPUI for the thread that calls this.
pub fn application() -> Result<gpui::Application> {
    let _names = Names::own()?;
    let mut known: WNDCLASSW = unsafe { std::mem::zeroed() };
    let taken = unsafe { GetClassInfoW(std::ptr::null_mut(), windows_sys::w!("Zed::PlatformWindow"), &mut known) } != 0;
    // It stays registered after TCC's windows ended, and then it is still the right one.
    ensure!(!taken || module(known.lpfnWndProc.map_or(0, |run| run as usize)) == own_module(), "Windows didn't keep them apart from Toolbox's");
    Ok(gpui_platform::application())
}

fn module(address: usize) -> HMODULE {
    let mut module = std::ptr::null_mut();
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, address as *const u16, &mut module) };
    module
}
fn own_module() -> HMODULE { module(application as *const () as usize) }

// Not in `windows-sys`.
const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x8;
const ACTCTX_FLAG_HMODULE_VALID: u32 = 0x80;

/// The names of the manifest, for this thread, until it is dropped.
struct Names { context: windows_sys::Win32::Foundation::HANDLE, cookie: usize }
impl Names {
    fn own() -> Result<Self> {
        let mut wanted: ACTCTXW = unsafe { std::mem::zeroed() };
        wanted.cbSize = size_of::<ACTCTXW>() as u32;
        wanted.dwFlags = ACTCTX_FLAG_HMODULE_VALID | ACTCTX_FLAG_RESOURCE_NAME_VALID;
        wanted.hModule = own_module();
        wanted.lpResourceName = 100 as *const u16;
        let context = unsafe { CreateActCtxW(&wanted) };
        if context == INVALID_HANDLE_VALUE { return Err(std::io::Error::last_os_error()).context("Reading the manifest"); }
        let mut names = Self { context, cookie: 0 };
        if unsafe { ActivateActCtx(context, &mut names.cookie) } == 0 { return Err(std::io::Error::last_os_error()).context("Using the manifest"); }
        Ok(names)
    }
}
impl Drop for Names {
    fn drop(&mut self) {
        unsafe {
            if self.cookie != 0 { DeactivateActCtx(0, self.cookie); }
            ReleaseActCtx(self.context);
        }
    }
}
