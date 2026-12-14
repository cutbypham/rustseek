use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppStore {
    pub usage_counts: HashMap<String, u32>,
    #[serde(default)]
    pub query_usage: HashMap<String, u32>,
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

    pub fn save_async(&self) {
        let Some(path) = Self::state_path() else {
            return;
        };
        let Ok(json) = serde_json::to_string_pretty(self) else {
            return;
        };
        std::thread::spawn(move || {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, json);
        });
    }

    pub fn key_for_path(path: &std::path::Path) -> String {
        path.to_string_lossy().to_ascii_lowercase()
    }

    pub fn key_for_builtin(id: &str) -> String {
        format!("builtin:{id}")
    }

    fn query_item_key(query: &str, item_key: &str) -> String {
        format!("{}::{item_key}", query.trim().to_ascii_lowercase())
    }

    pub fn usage_for_key(&self, item_key: &str, query: &str) -> (u32, u32) {
        let total = self.usage_counts.get(item_key).copied().unwrap_or(0);
        let q = query.trim();
        let by_query = if q.is_empty() {
            0
        } else {
            self.query_usage
                .get(&Self::query_item_key(q, item_key))
                .copied()
                .unwrap_or(0)
        };
        (total, by_query)
    }

    pub fn record_selection(&mut self, item_key: &str, query: &str) {
        *self.usage_counts.entry(item_key.to_string()).or_insert(0) += 1;
        let q = query.trim();
        if !q.is_empty() {
            let qk = Self::query_item_key(q, item_key);
            *self.query_usage.entry(qk).or_insert(0) += 1;
        }
        self.save_async();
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

pub const RUNNING_SCORE_BOOST: i64 = 400;

/// Computes a popularity-boosted fuzzy score using both overall launch count
/// and query-specific selection count.
pub fn score_with_usage(fuzzy_score: i64, total_usage: u32, query_usage: u32) -> i64 {
    let total_boost = (total_usage as i64 * 15).min(180);
    let query_boost = (query_usage as i64 * 45).min(360);
    fuzzy_score + total_boost + query_boost
}

/// Adds a running-application boost on top of `score_with_usage` so currently open apps
/// rank higher when searching.
pub fn score_with_usage_and_running(
    fuzzy_score: i64,
    total_usage: u32,
    query_usage: u32,
    is_running: bool,
) -> i64 {
    let running_boost = if is_running { RUNNING_SCORE_BOOST } else { 0 };
    score_with_usage(fuzzy_score, total_usage, query_usage) + running_boost
}

#[cfg(test)]
mod tests {
    use super::{score_with_usage, score_with_usage_and_running, AppStore};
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
        assert!(score_with_usage(50, 5, 0) > score_with_usage(50, 0, 0));
        assert!(score_with_usage(50, 1, 2) > score_with_usage(50, 3, 0));
        assert_eq!(score_with_usage(50, 100, 100), 590);
    }

    #[test]
    fn boosts_running_apps_higher() {
        assert!(
            score_with_usage_and_running(50, 0, 0, true)
                > score_with_usage_and_running(50, 5, 2, false)
        );
        assert!(
            score_with_usage_and_running(80, 1, 0, true)
                > score_with_usage_and_running(50, 0, 0, true)
        );
    }
}
