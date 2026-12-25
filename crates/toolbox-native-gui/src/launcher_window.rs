//! Windows actions for the launcher's original frameless title bar.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture},
        WindowsAndMessaging::*,
    },
};
pub fn handle(window: &gpui::Window) -> anyhow::Result<isize> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("Reading launcher window: {error:?}"))?
        .as_raw()
    else {
        anyhow::bail!("Missing Windows launcher handle");
    };
    Ok(raw.hwnd.get())
}
pub fn start_drag(window: &gpui::Window) -> anyhow::Result<()> {
    let hwnd = handle(window)? as HWND;
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
    anyhow::ensure!(
        thread == unsafe { GetCurrentThreadId() } && process == unsafe { GetCurrentProcessId() },
        "Launcher is not owned by this UI thread"
    );
    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        anyhow::ensure!(
            GetCursorPos(&mut point) != 0,
            "Reading cursor position failed"
        );
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        let position = ((point.x as i16 as u16 as u32) | ((point.y as i16 as u16 as u32) << 16))
            as i32 as isize;
        anyhow::ensure!(
            // A caption mouse message is delivered back to GPUI's same mouse
            // handler, which consumes it and posts it again. A system move goes
            // straight to the native move loop without replaying the click.
            PostMessageW(
                hwnd,
                WM_SYSCOMMAND,
                (SC_MOVE | HTCAPTION as u32) as usize,
                position
            ) != 0,
            "Moving launcher failed"
        );
    }
    Ok(())
}
pub fn toggle_maximize(window: &gpui::Window) -> anyhow::Result<()> {
    let hwnd = handle(window)? as HWND;
    unsafe {
        let cmd = if IsZoomed(hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_MAXIMIZE
        };
        ShowWindowAsync(hwnd, cmd);
    }
    Ok(())
}
pub fn choose_color(owner: isize, color: u32) -> anyhow::Result<Option<u32>> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    // The native dialog runs outside the GPUI callback to avoid re-entering a
    // borrowed application while Windows dispatches its modal message loop.
    let mut custom = [0u32; 16];
    let mut dialog: CHOOSECOLORW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
    dialog.hwndOwner = owner as HWND;
    dialog.rgbResult = (color & 0xff) << 16 | (color & 0xff00) | (color >> 16 & 0xff);
    dialog.lpCustColors = custom.as_mut_ptr();
    dialog.Flags = CC_FULLOPEN | CC_RGBINIT;
    if unsafe { ChooseColorW(&mut dialog) } != 0 {
        let value = dialog.rgbResult;
        Ok(Some(
            (value & 0xff) << 16 | (value & 0xff00) | (value >> 16 & 0xff),
        ))
    } else {
        let error = unsafe { CommDlgExtendedError() };
        anyhow::ensure!(error == 0, "Opening color picker failed ({error})");
        Ok(None)
    }
}
