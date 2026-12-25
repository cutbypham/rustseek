#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod calculator;
mod clipboard;
mod commands;
mod hotkey;
mod icons;
mod indexer;
mod io_util;
mod store;
mod updater;
mod watcher;
mod win32_window;

use app::RaycastApp;
use eframe::egui;
use std::sync::Arc;

#[cfg(target_os = "windows")]
struct SingleInstanceGuard {
    handle: *mut std::ffi::c_void,
}

#[cfg(target_os = "windows")]
impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;

        const ERROR_ALREADY_EXISTS: u32 = 183;

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateMutexW(
                attrs: *const std::ffi::c_void,
                initial_owner: i32,
                name: *const u16,
            ) -> *mut std::ffi::c_void;
            fn GetLastError() -> u32;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }

        let name: Vec<u16> = std::ffi::OsStr::new("Local\\RustseekSingleInstance")
            .encode_wide()
            .chain(Some(0))
            .collect();

        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                io_util::log_error("single_instance", format!("CreateMutexW failed: {}", GetLastError()));
                return Some(Self {
                    handle: std::ptr::null_mut(),
                });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
            }
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

fn load_app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/logo_48.rgba").to_vec(),
        width: 48,
        height: 48,
    }
}

fn main() -> eframe::Result<()> {
    #[cfg(target_os = "windows")]
    let _instance_guard = match SingleInstanceGuard::acquire() {
        Some(guard) => guard,
        None => return Ok(()),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rustseek")
            .with_icon(Arc::new(load_app_icon()))
            .with_inner_size([720.0, 460.0])
            .with_min_inner_size([540.0, 320.0])
            .with_decorations(false)
            .with_transparent(false)
            .with_always_on_top()
            .with_resizable(false),
        ..Default::default()
    };

    let res = eframe::run_native(
        "Rustseek",
        options,
        Box::new(|cc| Ok(Box::new(RaycastApp::new(cc, "Win")))),
    );
    hotkey::stop_hotkey_listener();
    res
}
