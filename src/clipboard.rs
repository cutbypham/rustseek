use arboard::{Clipboard, ImageData};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

const MAX_CLIPBOARD_ITEMS: usize = 30;

#[derive(Clone)]
pub enum ClipboardEntry {
    Text(String),
    Image {
        width: usize,
        height: usize,
        bytes: Vec<u8>, // RGBA8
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
        let base = std::env::var("APPDATA")
            .or_else(|_| std::env::var("USERPROFILE"))
            .ok()?;
        Some(PathBuf::from(base).join("raycast-rs"))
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
        let Ok(raw) = std::fs::read_to_string(index_path) else {
            return;
        };
        let Ok(persisted) = serde_json::from_str::<Vec<PersistedEntry>>(&raw) else {
            return;
        };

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
                    if let Some(img_path) = Self::image_file_path(fingerprint) {
                        if let Ok(bytes) = std::fs::read(img_path) {
                            if bytes.len() == width.saturating_mul(height).saturating_mul(4) {
                                self.items.push_back(ClipboardEntry::Image {
                                    width,
                                    height,
                                    bytes,
                                    fingerprint,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    fn save(&self) {
        let Some(index_path) = Self::index_path() else {
            return;
        };
        if let Some(parent) = index_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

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
                    bytes,
                    fingerprint,
                } => {
                    active_fps.insert(*fingerprint);
                    if let Some(img_dir) = Self::images_dir() {
                        let _ = std::fs::create_dir_all(&img_dir);
                    }
                    if let Some(img_path) = Self::image_file_path(*fingerprint) {
                        if !img_path.exists() {
                            let _ = std::fs::write(img_path, bytes);
                        }
                    }
                    persisted.push(PersistedEntry::Image {
                        width: *width,
                        height: *height,
                        fingerprint: *fingerprint,
                    });
                }
            }
        }

        if let Ok(json) = serde_json::to_string(&persisted) {
            let _ = std::fs::write(index_path, json);
        }

        // Remove orphaned image files that were evicted from history.
        if let Some(img_dir) = Self::images_dir() {
            if let Ok(entries) = std::fs::read_dir(img_dir) {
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

    /// Polls the system clipboard and records any new text or image entry.
    /// Uses `GetClipboardSequenceNumber()` on Windows to skip reading when unchanged.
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
                while self.items.len() > MAX_CLIPBOARD_ITEMS {
                    self.items.pop_back();
                }
                self.save();
                return;
            }
            if !text.trim().is_empty() {
                return;
            }
        }

        if let Ok(img) = cb.get_image() {
            let bytes = img.bytes.into_owned();
            let fp = fingerprint_image(img.width, img.height, &bytes);
            if self.last_image_fp != Some(fp) {
                self.last_image_fp = Some(fp);
                self.last_text = None;
                self.items.retain(|existing| {
                    !matches!(existing, ClipboardEntry::Image { fingerprint, .. } if *fingerprint == fp)
                });
                self.items.push_front(ClipboardEntry::Image {
                    width: img.width,
                    height: img.height,
                    bytes,
                    fingerprint: fp,
                });
                while self.items.len() > MAX_CLIPBOARD_ITEMS {
                    self.items.pop_back();
                }
                self.save();
            }
        }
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
                bytes,
                fingerprint,
            } => {
                let cb = self
                    .clipboard
                    .as_mut()
                    .ok_or_else(|| "Clipboard unavailable".to_string())?;
                cb.set_image(ImageData {
                    width: *width,
                    height: *height,
                    bytes: Cow::Borrowed(bytes),
                })
                .map_err(|e| format!("Failed to copy image: {e}"))?;
                self.last_image_fp = Some(*fingerprint);
                self.last_text = None;
                Ok(())
            }
        }
    }
}

fn fingerprint_image(width: usize, height: usize, bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    bytes.len().hash(&mut hasher);
    // Sample up to 4096 bytes evenly so large screenshots hash in microseconds.
    let step = (bytes.len() / 4096).max(1);
    for b in bytes.iter().step_by(step) {
        b.hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::PersistedEntry;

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
}
