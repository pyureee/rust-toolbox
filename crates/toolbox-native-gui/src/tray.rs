use async_channel::{Receiver, Sender};
use std::mem::{size_of, zeroed};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, FindWindowExW, GetCursorPos, GetMessageW, GetWindowThreadProcessId,
    PostMessageW, RegisterClassW, SetForegroundWindow, ShowWindow, TrackPopupMenu,
    TranslateMessage, CW_USEDEFAULT, MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_CLOSE, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

const WM_TRAYICON: u32 = WM_APP + 42;
const CMD_RESTORE: usize = 1001;
const CMD_TOGGLE_VISIBILITY: usize = 1002;
const CMD_QUIT: usize = 1003;
const CMD_TCC_DASHBOARD: usize = 1004;
const CMD_TCC_SETTINGS: usize = 1005;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleVisibility,
    Restore,
    TccDashboard,
    TccSettings,
    Quit,
}
/// Whether the menu offers TCC's windows, as TCC's own icon did.
pub static TCC_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static TRAY_TX: OnceLock<Mutex<Option<Sender<TrayAction>>>> = OnceLock::new();

pub struct TrayController {
    msg_hwnd: isize,
    rx: Receiver<TrayAction>,
}

impl TrayController {
    pub fn spawn() -> Self {
        let (tx, rx) = async_channel::unbounded();
        let tx_cell = TRAY_TX.get_or_init(|| Mutex::new(None));
        *tx_cell.lock().unwrap() = Some(tx);

        let (hwnd_tx, hwnd_rx) = mpsc::channel();

        thread::spawn(move || unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name = to_wide("TeraToolboxTrayMessageWindow");

            let mut wc: WNDCLASSW = zeroed();
            wc.lpfnWndProc = Some(tray_wnd_proc);
            wc.hInstance = hinstance;
            wc.hIcon = crate::app_icon::tray_icon();
            wc.lpszClassName = class_name.as_ptr();
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                0 as HWND,
                0 as _,
                hinstance,
                std::ptr::null(),
            );

            let mut nid: NOTIFYICONDATAW = zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_TRAYICON;
            nid.hIcon = crate::app_icon::tray_icon();
            let tip = to_wide("TERA Toolbox");
            for (dst, src) in nid.szTip.iter_mut().zip(tip.iter()) {
                *dst = *src;
            }
            Shell_NotifyIconW(NIM_ADD, &nid);

            let _ = hwnd_tx.send(hwnd as isize);
            if hwnd.is_null() {
                return;
            }

            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, 0 as HWND, 0, 0) > 0 {
                if msg.message == WM_CLOSE {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(hwnd);
        });

        let msg_hwnd = hwnd_rx.recv().unwrap_or(0);
        Self { msg_hwnd, rx }
    }

    pub fn actions(&self) -> Receiver<TrayAction> {
        self.rx.clone()
    }

    pub fn shutdown(&self) {
        if self.msg_hwnd != 0 {
            unsafe {
                PostMessageW(self.msg_hwnd as HWND, WM_CLOSE, 0, 0);
            }
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAYICON {
        let mouse_msg = (lparam & 0xffff) as u32;
        if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
            send_tray_action(TrayAction::ToggleVisibility);
            return 0;
        } else if mouse_msg == WM_RBUTTONUP {
            let menu = CreatePopupMenu();
            if menu != std::ptr::null_mut() {
                let restore_str = to_wide("Restore TERA Toolbox");
                let toggle_str = to_wide("Hide / Show Window");
                let quit_str = to_wide("Quit TERA Toolbox");
                AppendMenuW(menu, MF_STRING, CMD_RESTORE, restore_str.as_ptr());
                AppendMenuW(menu, MF_STRING, CMD_TOGGLE_VISIBILITY, toggle_str.as_ptr());
                if TCC_ON.load(std::sync::atomic::Ordering::Relaxed) {
                    AppendMenuW(menu, MF_STRING, CMD_TCC_DASHBOARD, to_wide("TCC Dashboard").as_ptr());
                    AppendMenuW(menu, MF_STRING, CMD_TCC_SETTINGS, to_wide("TCC Settings").as_ptr());
                }
                AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_str.as_ptr());

                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                PostMessageW(hwnd, WM_NULL, 0, 0);
                DestroyMenu(menu);

                match cmd as usize {
                    CMD_RESTORE => send_tray_action(TrayAction::Restore),
                    CMD_TOGGLE_VISIBILITY => send_tray_action(TrayAction::ToggleVisibility),
                    CMD_TCC_DASHBOARD => send_tray_action(TrayAction::TccDashboard),
                    CMD_TCC_SETTINGS => send_tray_action(TrayAction::TccSettings),
                    CMD_QUIT => send_tray_action(TrayAction::Quit),
                    _ => {}
                }
            }
            return 0;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn send_tray_action(action: TrayAction) {
    if let Some(lock) = TRAY_TX.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.try_send(action);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn find_main_window_hwnd() -> Option<HWND> {
    unsafe {
        let title = to_wide("TERA Toolbox");
        let mut previous = std::ptr::null_mut();
        loop {
            let hwnd = FindWindowExW(
                std::ptr::null_mut(),
                previous,
                std::ptr::null(),
                title.as_ptr(),
            );
            if hwnd.is_null() {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == std::process::id() {
                return Some(hwnd);
            }
            previous = hwnd;
        }
    }
}

pub fn set_main_window_visible(visible: bool) -> bool {
    let Some(hwnd) = find_main_window_hwnd() else {
        return false;
    };
    unsafe {
        if visible {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
    true
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct ProcessMemoryStats {
    pub private_bytes: u64,
    pub working_set_bytes: u64,
    /// What Task Manager shows as Memory: RAM in use now that no other program shares.
    pub private_working_set_bytes: u64,
}

pub fn current_process_memory() -> ProcessMemoryStats {
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX2 = zeroed();
        let mut read = |size: usize| {
            pmc.cb = size as u32;
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX2 as *mut PROCESS_MEMORY_COUNTERS,
                size as u32,
            ) != 0
        };
        // Older Windows only knows the shorter form, which starts with the same fields.
        let full = read(size_of::<PROCESS_MEMORY_COUNTERS_EX2>());
        if !full && !read(size_of::<PROCESS_MEMORY_COUNTERS_EX>()) {
            return ProcessMemoryStats::default();
        }
        ProcessMemoryStats {
            private_bytes: pmc.PrivateUsage as u64,
            working_set_bytes: pmc.WorkingSetSize as u64,
            private_working_set_bytes: if full {
                pmc.PrivateWorkingSetSize
            } else {
                pmc.WorkingSetSize
            } as u64,
        }
    }
}
