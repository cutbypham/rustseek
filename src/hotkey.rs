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

/// Waits briefly for Windows to restore focus to the previous app, then sends `Ctrl + V`.
pub fn paste_ctrl_v() {
    #[cfg(target_os = "windows")]
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(60));
        win32_hook::send_ctrl_v();
    });
}

#[cfg(target_os = "windows")]
mod win32_hook {
    use super::HotkeyEvent;
    use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VK_CONTROL, VK_LWIN, VK_MENU, VK_P, VK_RWIN, VK_V,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    static HOOK_TX: OnceLock<Sender<HotkeyEvent>> = OnceLock::new();
    static WIN_DOWN: AtomicBool = AtomicBool::new(false);
    static OTHER_KEY_PRESSED: AtomicBool = AtomicBool::new(false);
    static WIN_KEY: AtomicU16 = AtomicU16::new(VK_LWIN);
    const INJECTED_TAG: usize = 0x5241_5943;
    const MENU_MASK_KEY: u16 = 0xFF;

    unsafe fn send_menu_mask_key_up() {
        unsafe {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: MENU_MASK_KEY,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: INJECTED_TAG,
                    },
                },
            };
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }

    unsafe fn send_win_and_key_down(win_vk: u16, key_vk: u16) {
        unsafe {
            let inputs = [win_vk, key_vk].map(|vk| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: INJECTED_TAG,
                    },
                },
            });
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
                if kb.dwExtraInfo == INJECTED_TAG {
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
                    let win_down = WIN_DOWN.load(Ordering::SeqCst);
                    if alt_down && !ctrl_down && !win_down {
                        if let Some(tx) = HOOK_TX.get() {
                            let _ = tx.send(HotkeyEvent::OpenClipboard);
                        }
                        return 1;
                    }
                }

                if is_win {
                    if is_down {
                        if !WIN_DOWN.swap(true, Ordering::SeqCst) {
                            WIN_KEY.store(vk, Ordering::SeqCst);
                            OTHER_KEY_PRESSED.store(false, Ordering::SeqCst);
                            send_menu_mask_key_up();
                        }
                        return 1;
                    } else if is_up && WIN_DOWN.swap(false, Ordering::SeqCst) {
                        if !OTHER_KEY_PRESSED.load(Ordering::SeqCst) {
                            if let Some(tx) = HOOK_TX.get() {
                                let _ = tx.send(HotkeyEvent::ToggleLauncher);
                            }
                            return 1;
                        }
                    }
                } else if is_down && WIN_DOWN.load(Ordering::SeqCst) {
                    if !OTHER_KEY_PRESSED.swap(true, Ordering::SeqCst) {
                        send_win_and_key_down(WIN_KEY.load(Ordering::SeqCst), vk);
                        return 1;
                    }
                }
            }
            CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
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

    pub fn run_hook_loop(tx: Sender<HotkeyEvent>) {
        let _ = HOOK_TX.set(tx);
        unsafe {
            let hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), std::ptr::null_mut(), 0);
            if hook.is_null() {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
        }
    }
}
