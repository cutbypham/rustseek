use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AppStore {
    pub usage_counts: HashMap<String, u32>,
    pub hidden_apps: HashSet<String>,
    #[serde(default)]
    pub dark_mode: bool,
}

impl AppStore {
    fn state_path() -> Option<PathBuf> {
        let base = std::env::var("APPDATA")
            .or_else(|_| std::env::var("USERPROFILE"))
            .ok()?;
        Some(PathBuf::from(base).join("raycast-rs").join("state.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::state_path() else {
            return Self::default();
        };
        let Ok(contents) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&contents).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::state_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn key_for_path(path: &std::path::Path) -> String {
        path.to_string_lossy().to_ascii_lowercase()
    }

    pub fn usage_for(&self, path: &std::path::Path) -> u32 {
        let key = Self::key_for_path(path);
        self.usage_counts.get(&key).copied().unwrap_or(0)
    }

    pub fn record_launch(&mut self, path: &std::path::Path) {
        let key = Self::key_for_path(path);
        *self.usage_counts.entry(key).or_insert(0) += 1;
        self.save();
    }

    pub fn is_hidden(&self, path: &std::path::Path) -> bool {
        let key = Self::key_for_path(path);
        self.hidden_apps.contains(&key)
    }

    pub fn hide_app(&mut self, path: &std::path::Path) {
        let key = Self::key_for_path(path);
        self.hidden_apps.insert(key);
        self.save();
    }

    pub fn unhide_app(&mut self, path: &std::path::Path) {
        let key = Self::key_for_path(path);
        self.hidden_apps.remove(&key);
        self.save();
    }

    pub fn toggle_dark_mode(&mut self) -> bool {
        self.dark_mode = !self.dark_mode;
        self.save();
        self.dark_mode
    }
}

/// Computes a usage-boosted fuzzy score so frequently used apps rank higher.
pub fn score_with_usage(fuzzy_score: i64, usage_count: u32) -> i64 {
    // Cap usage boost at +120 so exact/strong fuzzy matches still stay relevant,
    // while commonly used apps rise to the top among similar matches.
    let boost = (usage_count as i64 * 12).min(120);
    fuzzy_score + boost
}

#[cfg(test)]
mod tests {
    use super::{score_with_usage, AppStore};
    use std::path::Path;

    #[test]
    fn hides_and_unhides_apps() {
        let mut store = AppStore::default();
        let p = Path::new("C:\\Apps\\Noise.lnk");
        assert!(!store.is_hidden(p));
        store.hidden_apps.insert(AppStore::key_for_path(p));
        assert!(store.is_hidden(p));
        store.hidden_apps.remove(&AppStore::key_for_path(p));
        assert!(!store.is_hidden(p));
    }

    #[test]
    fn boosts_score_by_usage() {
        assert!(score_with_usage(50, 5) > score_with_usage(50, 0));
        assert_eq!(score_with_usage(50, 100), 170);
    }
}
