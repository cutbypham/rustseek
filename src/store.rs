use crate::io_util;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, OnceLock};

const MAX_QUERY_USAGE_ENTRIES: usize = 500;

static STATE_WRITER: OnceLock<mpsc::Sender<(PathBuf, String)>> = OnceLock::new();

fn state_writer() -> &'static mpsc::Sender<(PathBuf, String)> {
    STATE_WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok(mut latest) = rx.recv() {
                // Coalesce rapid updates and only persist the newest snapshot.
                while let Ok(next) = rx.try_recv() {
                    latest = next;
                }
                let (path, json) = latest;
                if let Err(e) = io_util::atomic_write(&path, json.as_bytes()) {
                    io_util::log_error("store.save_async", e);
                }
            }
        });
        tx
    })
}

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
        Some(io_util::data_dir()?.join("state.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::state_path() else {
            return Self::default();
        };
        let contents = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    io_util::log_error("store.load", e);
                }
                return Self::default();
            }
        };
        match serde_json::from_str(&contents) {
            Ok(store) => store,
            Err(e) => {
                io_util::log_error("store.parse", e);
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::state_path() else {
            return;
        };
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                if let Err(e) = io_util::atomic_write(&path, json.as_bytes()) {
                    io_util::log_error("store.save", e);
                }
            }
            Err(e) => io_util::log_error("store.serialize", e),
        }
    }

    pub fn save_async(&self) {
        let Some(path) = Self::state_path() else {
            return;
        };
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                let _ = state_writer().send((path, json));
            }
            Err(e) => io_util::log_error("store.serialize", e),
        }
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

    fn prune_query_usage(&mut self) {
        if self.query_usage.len() <= MAX_QUERY_USAGE_ENTRIES {
            return;
        }
        let mut entries: Vec<(String, u32)> = self
            .query_usage
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        entries.truncate(MAX_QUERY_USAGE_ENTRIES);
        self.query_usage = entries.into_iter().collect();
    }

    pub fn record_selection(&mut self, item_key: &str, query: &str) {
        *self.usage_counts.entry(item_key.to_string()).or_insert(0) += 1;
        let q = query.trim();
        if !q.is_empty() {
            let qk = Self::query_item_key(q, item_key);
            *self.query_usage.entry(qk).or_insert(0) += 1;
            self.prune_query_usage();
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
        self.save_async();
    }

    pub fn unhide_app(&mut self, path: &std::path::Path) {
        let key = Self::key_for_path(path);
        self.hidden_apps.remove(&key);
        self.save_async();
    }

    pub fn toggle_dark_mode(&mut self) -> bool {
        self.dark_mode = !self.dark_mode;
        self.save_async();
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
    use super::{score_with_usage, score_with_usage_and_running, AppStore, MAX_QUERY_USAGE_ENTRIES};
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
    fn prunes_query_usage_when_over_limit() {
        let mut store = AppStore::default();
        for i in 0..(MAX_QUERY_USAGE_ENTRIES + 50) {
            store.query_usage.insert(format!("q{i}::app"), (i as u32) + 1);
        }
        store.prune_query_usage();
        assert_eq!(store.query_usage.len(), MAX_QUERY_USAGE_ENTRIES);
        assert!(store.query_usage.contains_key(&format!("q{}::app", MAX_QUERY_USAGE_ENTRIES + 49)));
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
