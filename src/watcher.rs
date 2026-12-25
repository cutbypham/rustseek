use std::path::PathBuf;
use std::sync::mpsc::Sender;

/// Returns the standard Windows Start Menu and Desktop directories that Rustseek indexes.
pub fn watched_app_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(program_data) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(app_data) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(app_data).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(user_profile).join("Desktop"));
    }
    if let Ok(public_dir) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public_dir).join("Desktop"));
    }
    dirs.into_iter().filter(|d| d.exists()).collect()
}

/// Starts a background kernel event-driven watcher (`ReadDirectoryChangesW`) on the
/// Start Menu and Desktop folders. Blocks at 0% CPU until a file/shortcut changes,
/// then coalesces bursts with a 500ms trailing debounce (capped at 2s max wait).
pub fn start_app_dir_watcher(tx: Sender<()>) {
    #[cfg(target_os = "windows")]
    std::thread::spawn(move || {
        win32_watch::run_watcher(watched_app_dirs(), tx);
    });

    #[cfg(not(target_os = "windows"))]
    {
        let _ = tx;
    }
}

#[cfg(target_os = "windows")]
mod win32_watch {
    use crate::io_util;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};

    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

    const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0000_0001;
    const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x0000_0002;
    const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0000_0008;
    const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0000_0010;
    const FILE_NOTIFY_CHANGE_CREATION: u32 = 0x0000_0040;
    const NOTIFY_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;

    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const WAIT_FAILED: u32 = 0xFFFF_FFFF;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const ERROR_IO_PENDING: u32 = 997;

    const DEBOUNCE_TRAILING: Duration = Duration::from_millis(500);
    const DEBOUNCE_MAX_WAIT: Duration = Duration::from_secs(2);
    const WATCH_BUF_BYTES: usize = 16 * 1024;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;

        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;

        fn ResetEvent(h_event: Handle) -> i32;

        fn ReadDirectoryChangesW(
            h_directory: Handle,
            lp_buffer: *mut c_void,
            n_buffer_length: u32,
            b_watch_subtree: i32,
            dw_notify_filter: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut Overlapped,
            lp_completion_routine: *const c_void,
        ) -> i32;

        fn WaitForMultipleObjects(
            n_count: u32,
            lp_handles: *const Handle,
            b_wait_all: i32,
            dw_milliseconds: u32,
        ) -> u32;

        fn GetOverlappedResult(
            h_file: Handle,
            lp_overlapped: *mut Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;

        fn CancelIo(h_file: Handle) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    struct WatchSlot {
        handle: Handle,
        event: Handle,
        overlapped: Box<Overlapped>,
        buffer: Box<[u8; WATCH_BUF_BYTES]>,
    }

    impl WatchSlot {
        fn open(dir: &Path) -> Option<Self> {
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
            unsafe {
                let handle = CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    null_mut(),
                );
                if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                    return None;
                }
                let event = CreateEventW(null(), 1, 0, null());
                if event.is_null() {
                    CloseHandle(handle);
                    return None;
                }
                let overlapped = Box::new(Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    offset_high: 0,
                    h_event: event,
                });
                let buffer = Box::new([0u8; WATCH_BUF_BYTES]);
                let mut slot = Self {
                    handle,
                    event,
                    overlapped,
                    buffer,
                };
                if !slot.arm() {
                    return None;
                }
                Some(slot)
            }
        }

        fn arm(&mut self) -> bool {
            unsafe {
                ResetEvent(self.event);
                self.overlapped.internal = 0;
                self.overlapped.internal_high = 0;
                self.overlapped.offset = 0;
                self.overlapped.offset_high = 0;
                self.overlapped.h_event = self.event;
                let mut bytes: u32 = 0;
                let ok = ReadDirectoryChangesW(
                    self.handle,
                    self.buffer.as_mut_ptr() as *mut c_void,
                    WATCH_BUF_BYTES as u32,
                    1,
                    NOTIFY_FILTER,
                    &mut bytes,
                    self.overlapped.as_mut(),
                    null(),
                );
                if ok == 0 {
                    let err = GetLastError();
                    if err != ERROR_IO_PENDING {
                        return false;
                    }
                }
                true
            }
        }
    }

    impl Drop for WatchSlot {
        fn drop(&mut self) {
            unsafe {
                CancelIo(self.handle);
                CloseHandle(self.event);
                CloseHandle(self.handle);
            }
        }
    }

    pub fn run_watcher(dirs: Vec<PathBuf>, tx: Sender<()>) {
        let mut slots: Vec<WatchSlot> = dirs
            .iter()
            .filter_map(|d| WatchSlot::open(d))
            .collect();

        if slots.is_empty() {
            io_util::log_error("watcher", "No watchable Start Menu / Desktop directories found");
            return;
        }

        let mut events: Vec<Handle> = slots.iter().map(|s| s.event).collect();
        let mut burst_start: Option<Instant> = None;
        let mut deadline: Option<Instant> = None;

        loop {
            let timeout_ms = match deadline {
                Some(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now());
                    rem.as_millis().min(u32::MAX as u128) as u32
                }
                None => INFINITE,
            };

            let wait_res = unsafe {
                WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, timeout_ms)
            };

            if wait_res == WAIT_FAILED {
                io_util::log_error(
                    "watcher",
                    format!("WaitForMultipleObjects failed: {}", unsafe { GetLastError() }),
                );
                break;
            }

            if wait_res == WAIT_TIMEOUT {
                burst_start = None;
                deadline = None;
                if tx.send(()).is_err() {
                    break;
                }
                continue;
            }

            let idx = (wait_res - WAIT_OBJECT_0) as usize;
            if idx < slots.len() {
                let mut transferred: u32 = 0;
                unsafe {
                    let _ = GetOverlappedResult(
                        slots[idx].handle,
                        slots[idx].overlapped.as_mut(),
                        &mut transferred,
                        0,
                    );
                }
                if !slots[idx].arm() {
                    slots.remove(idx);
                    events.remove(idx);
                    if slots.is_empty() {
                        break;
                    }
                }
                let now = Instant::now();
                let start = *burst_start.get_or_insert(now);
                let max_dl = start + DEBOUNCE_MAX_WAIT;
                let trailing_dl = now + DEBOUNCE_TRAILING;
                deadline = Some(trailing_dl.min(max_dl));
            }
        }
    }
}
