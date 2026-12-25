use crate::io_util;
use arboard::{Clipboard, ImageData};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};

const MAX_CLIPBOARD_ITEMS: usize = 30;
const MAX_CLIPBOARD_IMAGES: usize = 10;
const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024; // 24 MiB raw RGBA cap

#[derive(Clone)]
pub enum ClipboardEntry {
    Text(String),
    Image {
        width: usize,
        height: usize,
        fingerprint: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type")]
enum PersistedEntry {
    Text {
        text: String,
    },
    Image {
        width: usize,
        height: usize,
        fingerprint: u64,
    },
}

enum PersistJob {
    SaveImage {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    SaveIndex {
        index_path: PathBuf,
        images_dir: PathBuf,
        json: String,
        active_fps: HashSet<u64>,
    },
}

static CLIP_WRITER: OnceLock<mpsc::Sender<PersistJob>> = OnceLock::new();

fn clip_writer() -> &'static mpsc::Sender<PersistJob> {
    CLIP_WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PersistJob>();
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                match job {
                    PersistJob::SaveImage { path, bytes } => {
                        if let Err(e) = io_util::atomic_write(&path, &bytes) {
                            io_util::log_error("clipboard.save_image", e);
                        }
                    }
                    PersistJob::SaveIndex {
                        index_path,
                        images_dir,
                        json,
                        active_fps,
                    } => {
                        if let Err(e) = io_util::atomic_write(&index_path, json.as_bytes()) {
                            io_util::log_error("clipboard.save_index", e);
                        }
                        if let Ok(entries) = std::fs::read_dir(&images_dir) {
                            for entry in entries.filter_map(Result::ok) {
                                let path = entry.path();
                                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                                    if let Ok(fp) = u64::from_str_radix(stem, 16) {
                                        if !active_fps.contains(&fp) {
                                            let _ = std::fs::remove_file(path);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
        tx
    })
}

pub struct ClipboardHistory {
    clipboard: Option<Clipboard>,
    pub items: VecDeque<ClipboardEntry>,
    last_text: Option<String>,
    last_image_fp: Option<u64>,
    last_seq: Option<u32>,
}

impl ClipboardHistory {
    pub fn new() -> Self {
        let mut history = Self {
            clipboard: Clipboard::new().ok(),
            items: VecDeque::new(),
            last_text: None,
            last_image_fp: None,
            last_seq: None,
        };
        history.load();
        history.poll();
        history
    }

    fn base_dir() -> Option<PathBuf> {
        io_util::data_dir()
    }

    fn index_path() -> Option<PathBuf> {
        Some(Self::base_dir()?.join("clipboard.json"))
    }

    fn images_dir() -> Option<PathBuf> {
        Some(Self::base_dir()?.join("clipboard_images"))
    }

    fn image_file_path(fingerprint: u64) -> Option<PathBuf> {
        Some(Self::images_dir()?.join(format!("{fingerprint:016x}.rgba")))
    }

    fn load(&mut self) {
        let Some(index_path) = Self::index_path() else {
            return;
        };
        let raw = match std::fs::read_to_string(&index_path) {
            Ok(s) => s,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    io_util::log_error("clipboard.load", e);
                }
                return;
            }
        };
        let persisted = match serde_json::from_str::<Vec<PersistedEntry>>(&raw) {
            Ok(p) => p,
            Err(e) => {
                io_util::log_error("clipboard.parse", e);
                return;
            }
        };

        let mut image_count = 0usize;
        for entry in persisted.into_iter().take(MAX_CLIPBOARD_ITEMS) {
            match entry {
                PersistedEntry::Text { text } => {
                    if !text.trim().is_empty() {
                        self.items.push_back(ClipboardEntry::Text(text));
                    }
                }
                PersistedEntry::Image {
                    width,
                    height,
                    fingerprint,
                } => {
                    if image_count >= MAX_CLIPBOARD_IMAGES {
                        continue;
                    }
                    let expected = width.saturating_mul(height).saturating_mul(4) as u64;
                    if expected <= MAX_IMAGE_BYTES as u64
                        && Self::image_file_path(fingerprint)
                            .and_then(|p| std::fs::metadata(p).ok())
                            .is_some_and(|m| m.len() == expected)
                    {
                        image_count += 1;
                        self.items.push_back(ClipboardEntry::Image {
                            width,
                            height,
                            fingerprint,
                        });
                    }
                }
            }
        }
    }

    fn save(&self) {
        let (Some(index_path), Some(images_dir)) = (Self::index_path(), Self::images_dir()) else {
            return;
        };

        let mut active_fps = HashSet::new();
        let mut persisted = Vec::with_capacity(self.items.len());

        for item in &self.items {
            match item {
                ClipboardEntry::Text(text) => persisted.push(PersistedEntry::Text {
                    text: text.clone(),
                }),
                ClipboardEntry::Image {
                    width,
                    height,
                    fingerprint,
                } => {
                    active_fps.insert(*fingerprint);
                    persisted.push(PersistedEntry::Image {
                        width: *width,
                        height: *height,
                        fingerprint: *fingerprint,
                    });
                }
            }
        }

        if let Ok(json) = serde_json::to_string(&persisted) {
            let _ = clip_writer().send(PersistJob::SaveIndex {
                index_path,
                images_dir,
                json,
                active_fps,
            });
        }
    }

    pub fn load_image_bytes(width: usize, height: usize, fingerprint: u64) -> Option<Vec<u8>> {
        let path = Self::image_file_path(fingerprint)?;
        let bytes = std::fs::read(path).ok()?;
        (bytes.len() == width.saturating_mul(height).saturating_mul(4)).then_some(bytes)
    }

    fn queue_save_image_bytes(fingerprint: u64, bytes: Vec<u8>) -> bool {
        let Some(path) = Self::image_file_path(fingerprint) else {
            return false;
        };
        clip_writer()
            .send(PersistJob::SaveImage { path, bytes })
            .is_ok()
    }

    fn enforce_limits(&mut self) {
        let mut img_count = 0usize;
        self.items.retain(|item| match item {
            ClipboardEntry::Image { .. } => {
                img_count += 1;
                img_count <= MAX_CLIPBOARD_IMAGES
            }
            ClipboardEntry::Text(_) => true,
        });
        while self.items.len() > MAX_CLIPBOARD_ITEMS {
            self.items.pop_back();
        }
    }

    /// Polls the system clipboard and records any new text or image entry.
    /// Respects Windows clipboard history exclusion flags (e.g. password managers)
    /// and offloads all disk writes to a background thread.
    pub fn poll(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let seq = unsafe {
                windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
            };
            if self.last_seq == Some(seq) {
                return;
            }
            self.last_seq = Some(seq);

            if win32_clipboard_is_excluded() {
                return;
            }
        }

        let Some(cb) = self.clipboard.as_mut() else {
            return;
        };

        if let Ok(text) = cb.get_text() {
            if !text.trim().is_empty() && self.last_text.as_deref() != Some(text.as_str()) {
                self.last_text = Some(text.clone());
                self.last_image_fp = None;
                self.items
                    .retain(|existing| !matches!(existing, ClipboardEntry::Text(t) if t == &text));
                self.items.push_front(ClipboardEntry::Text(text));
                self.enforce_limits();
                self.save();
                return;
            }
            if !text.trim().is_empty() {
                return;
            }
        }

        if let Ok(img) = cb.get_image() {
            let bytes = img.bytes.into_owned();
            if bytes.len() > MAX_IMAGE_BYTES {
                return;
            }
            let fp = fingerprint_image(img.width, img.height, &bytes);
            if self.last_image_fp != Some(fp) && Self::queue_save_image_bytes(fp, bytes) {
                self.last_image_fp = Some(fp);
                self.last_text = None;
                self.items.retain(|existing| {
                    !matches!(existing, ClipboardEntry::Image { fingerprint, .. } if *fingerprint == fp)
                });
                self.items.push_front(ClipboardEntry::Image {
                    width: img.width,
                    height: img.height,
                    fingerprint: fp,
                });
                self.enforce_limits();
                self.save();
            }
        }
    }

    pub fn get_text(&mut self) -> Result<String, String> {
        let cb = self
            .clipboard
            .as_mut()
            .ok_or_else(|| "Clipboard unavailable".to_string())?;
        cb.get_text()
            .map_err(|_| "Clipboard has no text".to_string())
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), String> {
        let cb = self
            .clipboard
            .as_mut()
            .ok_or_else(|| "Clipboard unavailable".to_string())?;
        cb.set_text(text.to_owned())
            .map_err(|e| format!("Failed to copy to clipboard: {e}"))?;
        self.last_text = Some(text.to_owned());
        self.last_image_fp = None;
        Ok(())
    }

    pub fn set_entry(&mut self, entry: &ClipboardEntry) -> Result<(), String> {
        match entry {
            ClipboardEntry::Text(text) => self.set_text(text),
            ClipboardEntry::Image {
                width,
                height,
                fingerprint,
            } => {
                let bytes = Self::load_image_bytes(*width, *height, *fingerprint)
                    .ok_or_else(|| "Clipboard image is unavailable".to_string())?;
                let cb = self
                    .clipboard
                    .as_mut()
                    .ok_or_else(|| "Clipboard unavailable".to_string())?;
                cb.set_image(ImageData {
                    width: *width,
                    height: *height,
                    bytes: Cow::Owned(bytes),
                })
                .map_err(|e| format!("Failed to copy image: {e}"))?;
                self.last_image_fp = Some(*fingerprint);
                self.last_text = None;
                Ok(())
            }
        }
    }
}

/// Checks Windows standard clipboard privacy formats set by password managers
/// (KeePass, 1Password, Bitwarden, etc.) to avoid persisting secrets in plaintext.
#[cfg(target_os = "windows")]
fn win32_clipboard_is_excluded() -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClipboardFormatW(lpsz_format: *const u16) -> u32;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn OpenClipboard(hwnd_new_owner: *mut std::ffi::c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(u_format: u32) -> *mut std::ffi::c_void;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalUnlock(h_mem: *mut std::ffi::c_void) -> i32;
    }

    fn reg_fmt(name: &str) -> u32 {
        let wide: Vec<u16> = std::ffi::OsStr::new(name)
            .encode_wide()
            .chain(Some(0))
            .collect();
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    static EXCLUDE_FMT: OnceLock<u32> = OnceLock::new();
    static CAN_INCLUDE_FMT: OnceLock<u32> = OnceLock::new();

    let exclude_fmt =
        *EXCLUDE_FMT.get_or_init(|| reg_fmt("ExcludeClipboardContentFromMonitorProcessing"));
    let can_include_fmt =
        *CAN_INCLUDE_FMT.get_or_init(|| reg_fmt("CanIncludeInClipboardHistory"));

    unsafe {
        if exclude_fmt != 0 && IsClipboardFormatAvailable(exclude_fmt) != 0 {
            return true;
        }
        if can_include_fmt != 0 && IsClipboardFormatAvailable(can_include_fmt) != 0 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                let mut disallowed = false;
                let handle = GetClipboardData(can_include_fmt);
                if !handle.is_null() {
                    let ptr = GlobalLock(handle) as *const u32;
                    if !ptr.is_null() {
                        disallowed = *ptr == 0;
                        GlobalUnlock(handle);
                    }
                }
                CloseClipboard();
                if disallowed {
                    return true;
                }
            }
        }
    }
    false
}

/// Deterministic 64-bit FNV-1a fingerprint (stable across Rust compiler versions).
fn fingerprint_image(width: usize, height: usize, bytes: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    let mut mix = |slice: &[u8]| {
        for &b in slice {
            hash ^= b as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    };

    mix(&(width as u64).to_le_bytes());
    mix(&(height as u64).to_le_bytes());
    mix(&(bytes.len() as u64).to_le_bytes());

    let step = (bytes.len() / 4096).max(1);
    for &b in bytes.iter().step_by(step) {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::{fingerprint_image, PersistedEntry};

    #[test]
    fn roundtrips_persisted_entries() {
        let entries = vec![
            PersistedEntry::Text {
                text: "hello world".into(),
            },
            PersistedEntry::Image {
                width: 2,
                height: 2,
                fingerprint: 12345,
            },
        ];
        let json = serde_json::to_string(&entries).unwrap();
        let decoded: Vec<PersistedEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.len(), 2);
    }

    #[test]
    fn image_fingerprint_is_deterministic() {
        let data = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
        let fp1 = fingerprint_image(2, 1, &data);
        let fp2 = fingerprint_image(2, 1, &data);
        assert_eq!(fp1, fp2);
        assert_ne!(fp1, fingerprint_image(1, 2, &data));
    }
}
