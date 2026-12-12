use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub name: String,
    pub path: PathBuf,
    pub category: String,
}

/// Scans standard Windows Start Menu directories and Desktop for `.lnk`, `.url`, and `.exe` entries.
pub fn discover_apps() -> Vec<AppEntry> {
    let mut entries = Vec::new();
    let mut seen_names = HashSet::new();

    let mut search_roots: Vec<(PathBuf, &str)> = Vec::new();

    if let Ok(program_data) = std::env::var("ProgramData") {
        search_roots.push((
            PathBuf::from(program_data).join("Microsoft\\Windows\\Start Menu\\Programs"),
            "Application",
        ));
    }

    if let Ok(app_data) = std::env::var("APPDATA") {
        search_roots.push((
            PathBuf::from(app_data).join("Microsoft\\Windows\\Start Menu\\Programs"),
            "Application",
        ));
    }

    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        search_roots.push((PathBuf::from(user_profile).join("Desktop"), "Desktop"));
    }

    for (root, category) in search_roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext_lower = ext.to_ascii_lowercase();
            if ext_lower != "lnk" && ext_lower != "url" && ext_lower != "exe" {
                continue;
            }

            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = stem.trim().to_string();
            if name.is_empty() || is_noise_shortcut(&name) {
                continue;
            }

            let dedup_key = name.to_ascii_lowercase();
            if seen_names.insert(dedup_key) {
                entries.push(AppEntry {
                    name,
                    path: path.to_path_buf(),
                    category: category.to_string(),
                });
            }
        }
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries
}

/// Filters out common uninstaller / help / readme shortcuts that clutter launchers.
fn is_noise_shortcut(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("uninstall")
        || lower.contains("readme")
        || lower.starts_with("help ")
        || lower == "help"
        || lower.contains("release notes")
}

/// Launches a file or shortcut using the Windows shell (`cmd /C start "" <path>`).
pub fn launch_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to launch {}: {e}", path.display()))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(format!("Unsupported OS for launching {}", path.display()))
    }
}
