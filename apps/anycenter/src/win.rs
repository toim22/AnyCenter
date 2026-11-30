//! Win32 helpers that work while egui is not drawing (window hidden in the tray).

/// Find this process's main window and bring it to the front.
#[cfg(windows)]
pub fn show_main_window() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow,
        SW_RESTORE, SW_SHOW,
    };

    unsafe extern "system" fn find(hwnd: HWND, lparam: LPARAM) -> i32 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            return 1;
        }
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if title.starts_with(anycenter_catalog::LAUNCHER_NAME) {
            *(lparam as *mut HWND) = hwnd;
            return 0;
        }
        1
    }

    unsafe {
        let mut found: HWND = std::ptr::null_mut();
        EnumWindows(Some(find), &mut found as *mut HWND as LPARAM);
        if found.is_null() {
            return;
        }
        ShowWindow(found, SW_SHOW);
        if IsIconic(found) != 0 {
            ShowWindow(found, SW_RESTORE);
        }
        SetForegroundWindow(found);
    }
}

#[cfg(not(windows))]
pub fn show_main_window() {}
