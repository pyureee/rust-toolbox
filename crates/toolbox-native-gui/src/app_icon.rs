//! Shared embedded icon for Explorer, the taskbar, GPUI windows, and the tray.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::OnceLock;
use windows_sys::Win32::{
    Foundation::HINSTANCE, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};
const RESOURCE_ID: usize = 101;
struct Icons {
    small: isize,
    large: isize,
}
static ICONS: OnceLock<Icons> = OnceLock::new();
fn icons() -> &'static Icons {
    ICONS.get_or_init(|| unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let load = |size, flags| {
            LoadImageW(
                module as HINSTANCE,
                RESOURCE_ID as *const u16,
                IMAGE_ICON,
                size,
                size,
                flags,
            ) as isize
        };
        Icons {
            // The taskbar drew the 16 px small icon at its own size inside its
            // 24 px button (Windows 11, 100% scaling), so the gear looked tiny
            // next to other apps. The launcher draws its own title bar, so the
            // small icon is only seen there: load it at the taskbar's size
            // (1.5x the system small icon, which follows display scaling).
            // A non-standard size must not be LR_SHARED; it lives for the process.
            small: load(GetSystemMetrics(SM_CXSMICON) * 3 / 2, 0),
            large: load(GetSystemMetrics(SM_CXICON), LR_SHARED),
        }
    })
}
pub fn tray_icon() -> HICON {
    let icon = icons().large as HICON;
    if icon.is_null() {
        unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) }
    } else {
        icon
    }
}
pub fn apply(window: &gpui::Window) -> anyhow::Result<()> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("Reading app icon window: {error:?}"))?
        .as_raw()
    else {
        anyhow::bail!("Missing Windows app icon handle");
    };
    let hwnd = raw.hwnd.get() as _;
    let icons = icons();
    anyhow::ensure!(
        icons.small != 0 && icons.large != 0,
        "Embedded Toolbox icon is missing"
    );
    unsafe {
        // GPUI windows share a process-local class. Future settings/meter
        // windows inherit these icons, while the launcher gets both explicitly.
        SetClassLongPtrW(hwnd, GCLP_HICON, icons.large);
        SetClassLongPtrW(hwnd, GCLP_HICONSM, icons.small);
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icons.large);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icons.small);
    }
    Ok(())
}
#[cfg(feature = "ui-verify")]
pub fn verify(window: &gpui::Window, output: &std::path::Path) -> anyhow::Result<()> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("Reading icon verification window: {error:?}"))?
        .as_raw()
    else {
        anyhow::bail!("Missing Windows handle")
    };
    let hwnd = raw.hwnd.get() as _;
    let small = unsafe { SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) };
    let large = unsafe { SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0) };
    anyhow::ensure!(small != 0 && large != 0, "Window icons were not set");
    let small_px = icon_width(small);
    let large_px = icon_width(large);
    let taskbar_px = unsafe { GetSystemMetrics(SM_CXSMICON) } * 3 / 2;
    anyhow::ensure!(
        small_px == taskbar_px,
        "Small window icon is {small_px} px; the taskbar needs {taskbar_px} px"
    );
    std::fs::write(
        output.with_extension("icon.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "embedded_icon":icons().small != 0 && icons().large != 0,"window_small_icon":small != 0,"window_large_icon":large != 0,
            "small_icon_px":small_px,"large_icon_px":large_px
        }))?,
    )?;
    Ok(())
}
/// Width in pixels of an icon handle's color bitmap (0 if unreadable).
#[cfg(feature = "ui-verify")]
fn icon_width(icon: isize) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon as HICON, &mut info) == 0 {
            return 0;
        }
        let mut bitmap: BITMAP = std::mem::zeroed();
        let read = GetObjectW(
            info.hbmColor as _,
            std::mem::size_of::<BITMAP>() as i32,
            (&mut bitmap as *mut BITMAP).cast(),
        );
        DeleteObject(info.hbmColor as _);
        DeleteObject(info.hbmMask as _);
        if read == 0 { 0 } else { bitmap.bmWidth }
    }
}
