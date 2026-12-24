use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    ToggleLauncher,
    OpenClipboard,
}

/// Starts a background Win32 low-level keyboard hook listening for:
/// - Bare `Win` tap -> `HotkeyEvent::ToggleLauncher`
/// - `Alt + P` -> `HotkeyEvent::OpenClipboard`
pub fn start_hotkey_listener<F>(mut on_event: F)
where
    F: FnMut(HotkeyEvent) + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<HotkeyEvent>();

    // Worker thread that runs the callback without blocking the keyboard hook.
    std::thread::spawn(move || {
        while let Ok(ev) = rx.recv() {
            on_event(ev);
        }
    });

    #[cfg(target_os = "windows")]
    std::thread::spawn(move || {
        win32_hook::run_hook_loop(tx);
    });
}

/// Signals the Win32 keyboard hook message loop to exit cleanly and unhook.
pub fn stop_hotkey_listener() {
    #[cfg(target_os = "windows")]
    win32_hook::stop_hook_loop();
}

/// Waits for Windows to restore focus away from `launcher_hwnd` (up to 350ms),
/// then sends `Ctrl + V`.
pub fn paste_ctrl_v(launcher_hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    std::thread::spawn(move || {
        win32_hook::wait_for_focus_restore(launcher_hwnd);
        win32_hook::send_ctrl_v();
    });
    #[cfg(not(target_os = "windows"))]
    {
        let _ = launcher_hwnd;
    }
}

#[cfg(target_os = "windows")]
mod win32_hook {
    use super::HotkeyEvent;
    use crate::io_util;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VK_CONTROL, VK_LWIN, VK_MENU, VK_P, VK_RWIN, VK_SHIFT, VK_V,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, SetWindowsHookExW,
        TranslateMessage, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL,
        WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    static HOOK_TX: OnceLock<Sender<HotkeyEvent>> = OnceLock::new();
    static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static WIN_DOWN: AtomicBool = AtomicBool::new(false);
    static OTHER_KEY_PRESSED: AtomicBool = AtomicBool::new(false);
    const INJECTED_TAG: usize = 0x5241_5943;
    const LLKHF_INJECTED: u32 = 0x10;
    const MENU_MASK_KEY: u16 = 0xE8;
    const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    const WM_QUIT: u32 = 0x0012;

    /// Suppresses the Windows Start Menu on a bare `Win` tap by atomically injecting
    /// a dummy unassigned key (`0xE8`) down+up immediately before releasing `win_vk`.
    unsafe fn release_win_with_mask(win_vk: u16) {
        let key_event = |vk: u16, flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: INJECTED_TAG,
                },
            },
        };
        let inputs = [
            key_event(MENU_MASK_KEY, 0),
            key_event(MENU_MASK_KEY, KEYEVENTF_KEYUP),
            key_event(win_vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY),
        ];
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }

    unsafe extern "system" fn keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if code == HC_ACTION as i32 {
                let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
                // Ignore all synthetic key events (ours and other remappers like RustSpace)
                // so we only react to physical keypresses.
                if kb.dwExtraInfo == INJECTED_TAG || (kb.flags & LLKHF_INJECTED) != 0 {
                    return CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam);
                }

                let msg = wparam as u32;
                let vk = kb.vkCode as u16;
                let is_win = vk == VK_LWIN || vk == VK_RWIN;
                let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
                let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

                if is_down && vk == VK_P {
                    let alt_down = GetAsyncKeyState(VK_MENU as i32) < 0;
                    let ctrl_down = GetAsyncKeyState(VK_CONTROL as i32) < 0;
                    let win_down = GetAsyncKeyState(VK_LWIN as i32) < 0
                        || GetAsyncKeyState(VK_RWIN as i32) < 0;
                    if alt_down && !ctrl_down && !win_down {
                        if let Some(tx) = HOOK_TX.get() {
                            let _ = tx.send(HotkeyEvent::OpenClipboard);
                        }
                        return 1;
                    }
                }

                if is_win {
                    if is_down {
                        // Let `Win` down pass through natively so all `Win + *` and
                        // `Win + Ctrl + *` shortcuts work without synthetic re-injection.
                        let already_down = GetAsyncKeyState(vk as i32) < 0;
                        if !WIN_DOWN.swap(true, Ordering::SeqCst) || !already_down {
                            let mod_held = GetAsyncKeyState(VK_CONTROL as i32) < 0
                                || GetAsyncKeyState(VK_MENU as i32) < 0
                                || GetAsyncKeyState(VK_SHIFT as i32) < 0;
                            OTHER_KEY_PRESSED.store(mod_held, Ordering::SeqCst);
                        }
                    } else if is_up && WIN_DOWN.swap(false, Ordering::SeqCst) {
                        if !OTHER_KEY_PRESSED.swap(false, Ordering::SeqCst) {
                            if let Some(tx) = HOOK_TX.get() {
                                let _ = tx.send(HotkeyEvent::ToggleLauncher);
                            }
                            release_win_with_mask(vk);
                            return 1;
                        }
                    }
                } else if is_down && WIN_DOWN.load(Ordering::SeqCst) {
                    OTHER_KEY_PRESSED.store(true, Ordering::SeqCst);
                }
            }
            CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
        }
    }

    pub fn wait_for_focus_restore(launcher_hwnd: Option<isize>) {
        let start = Instant::now();
        let timeout = Duration::from_millis(350);
        let launcher = launcher_hwnd.map(|h| h as HWND);

        while start.elapsed() < timeout {
            let fg = unsafe { GetForegroundWindow() };
            let restored = !fg.is_null() && launcher.map_or(true, |lh| fg != lh);
            if restored {
                std::thread::sleep(Duration::from_millis(25));
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn send_ctrl_v() {
        unsafe {
            let key_event = |vk: u16, flags: u32| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: INJECTED_TAG,
                    },
                },
            };
            let inputs = [
                key_event(VK_CONTROL, 0),
                key_event(VK_V, 0),
                key_event(VK_V, KEYEVENTF_KEYUP),
                key_event(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }

    pub fn stop_hook_loop() {
        let tid = HOOK_THREAD_ID.swap(0, Ordering::SeqCst);
        if tid == 0 {
            return;
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn PostThreadMessageW(
                id_thread: u32,
                msg: u32,
                wparam: WPARAM,
                lparam: LPARAM,
            ) -> i32;
        }
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
        }
    }

    pub fn run_hook_loop(tx: Sender<HotkeyEvent>) {
        let _ = HOOK_TX.set(tx);
        unsafe {
            HOOK_THREAD_ID.store(GetCurrentThreadId(), Ordering::SeqCst);
            let hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), std::ptr::null_mut(), 0);
            if hook.is_null() {
                HOOK_THREAD_ID.store(0, Ordering::SeqCst);
                io_util::log_error("hotkey", "SetWindowsHookExW failed");
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
            HOOK_THREAD_ID.store(0, Ordering::SeqCst);
        }
    }
}
