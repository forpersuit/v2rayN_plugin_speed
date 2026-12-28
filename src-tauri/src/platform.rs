use tauri::WebviewWindow;

/// Apply platform-specific floating widget refinements.
/// On Windows, enforce `WS_EX_TOOLWINDOW` so the widget never clutters Alt+Tab or taskbar.
pub fn configure_floating_window(window: &WebviewWindow) {
    let _ = window.set_skip_taskbar(true);

    #[cfg(target_os = "windows")]
    {
        apply_windows_toolwindow(window);
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_toolwindow(window: &WebviewWindow) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    if let Ok(hwnd) = window.hwnd() {
        let raw_hwnd = hwnd.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let ex_style = GetWindowLongPtrW(raw_hwnd, GWL_EXSTYLE);
            let updated = (ex_style | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            if updated != ex_style {
                SetWindowLongPtrW(raw_hwnd, GWL_EXSTYLE, updated);
                SetWindowPos(
                    raw_hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}
