use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = cc.window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                return Some(win32.hwnd.get());
            }
        }
    }
    let _ = cc;
    None
}

pub fn configure_win32_window(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        let disable: i32 = 1;
        let corner_pref: i32 = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                h as HWND,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                &disable as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                h as HWND,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &corner_pref as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
        return;
    }
    let _ = hwnd;
}

/// Centers the launcher window on the monitor currently containing the mouse cursor
/// (falling back to the primary monitor if monitor info is unavailable).
pub fn center_win32_window(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, GetWindowRect, SetWindowPos, SM_CXSCREEN, SM_CYSCREEN,
            SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        };

        #[repr(C)]
        struct MonitorInfo {
            cb_size: u32,
            rc_monitor: RECT,
            rc_work: RECT,
            dw_flags: u32,
        }

        const MONITOR_DEFAULTTONEAREST: u32 = 2;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(lp_point: *mut POINT) -> i32;
            fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> *mut std::ffi::c_void;
            fn GetMonitorInfoW(h_monitor: *mut std::ffi::c_void, lpmi: *mut MonitorInfo) -> i32;
        }

        let hwnd = h as HWND;
        unsafe {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) != 0 {
                let win_w = rect.right - rect.left;
                let win_h = rect.bottom - rect.top;

                let mut work = RECT {
                    left: 0,
                    top: 0,
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                };

                let mut pt = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut pt) != 0 {
                    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                    if !hmon.is_null() {
                        let mut mi = MonitorInfo {
                            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                            rc_monitor: RECT {
                                left: 0,
                                top: 0,
                                right: 0,
                                bottom: 0,
                            },
                            rc_work: RECT {
                                left: 0,
                                top: 0,
                                right: 0,
                                bottom: 0,
                            },
                            dw_flags: 0,
                        };
                        if GetMonitorInfoW(hmon, &mut mi) != 0 {
                            work = mi.rc_work;
                        }
                    }
                }

                let area_w = work.right - work.left;
                let area_h = work.bottom - work.top;
                let x = work.left + (area_w - win_w) / 2;
                let y = work.top + (area_h - win_h) / 2;
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
        return;
    }
    let _ = hwnd;
}

pub fn is_win32_visible(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        unsafe {
            return IsWindowVisible(h as HWND) != 0;
        }
    }
    let _ = hwnd;
    true
}

pub fn ensure_visible_and_focused_win32(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
        unsafe {
            ShowWindow(h as HWND, SW_SHOW);
        }
        force_foreground_win32(Some(h));
        return;
    }
    let _ = hwnd;
}

pub fn is_win32_foreground(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, IsWindowVisible,
        };
        let hwnd = h as HWND;
        unsafe {
            return IsWindowVisible(hwnd) != 0 && GetForegroundWindow() == hwnd;
        }
    }
    let _ = hwnd;
    true
}

pub fn force_foreground_win32(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
        };
        let hwnd = h as HWND;
        unsafe {
            let fg = GetForegroundWindow();
            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.is_null() {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            } else {
                0
            };
            let attached =
                fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
            if attached {
                AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
        return;
    }
    let _ = hwnd;
}

pub fn show_win32_window(hwnd: Option<isize>, ctx: &egui::Context, focus_requested: &AtomicBool) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_SHOW};
        let hwnd = h as HWND;
        focus_requested.store(true, Ordering::SeqCst);
        unsafe {
            center_win32_window(Some(h));
            ShowWindowAsync(hwnd, SW_SHOW);
        }
        ctx.request_repaint();
        force_foreground_win32(Some(h));
        return;
    }
    let _ = (hwnd, ctx, focus_requested);
}

pub fn toggle_win32_window(
    hwnd: Option<isize>,
    ctx: &egui::Context,
    focus_requested: &AtomicBool,
) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsWindowVisible, ShowWindowAsync, SW_HIDE,
        };
        let hwnd = h as HWND;
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                ShowWindowAsync(hwnd, SW_HIDE);
            } else {
                show_win32_window(Some(h), ctx, focus_requested);
            }
        }
        return;
    }
    let _ = (hwnd, ctx, focus_requested);
}
