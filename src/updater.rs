use serde::Deserialize;
use std::fs::File;
use std::io;
use std::process::Command;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_API_URL: &str = "https://api.github.com/repos/cutbypham/rustseek/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub html_url: String,
    pub installer_url: Option<String>,
    pub installer_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading(String),
    Error(String),
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn user_agent() -> String {
    format!("rustseek/{CURRENT_VERSION}")
}

pub fn check_latest_release() -> Result<Option<ReleaseInfo>, String> {
    let response = ureq::get(LATEST_API_URL)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Update check failed: {e}"))?;

    let release: GitHubRelease = serde_json::from_reader(response.into_body().into_reader())
        .map_err(|e| format!("Failed to parse release info: {e}"))?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    if !is_newer_version(CURRENT_VERSION, &release.tag_name) {
        return Ok(None);
    }

    let installer_asset = release
        .assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".exe") && lower.contains("setup")
        })
        .or_else(|| {
            release
                .assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        });

    let version = release
        .tag_name
        .trim_start_matches(['v', 'V'])
        .to_string();

    Ok(Some(ReleaseInfo {
        version,
        tag_name: release.tag_name,
        html_url: release.html_url,
        installer_url: installer_asset.map(|a| a.browser_download_url.clone()),
        installer_name: installer_asset.map(|a| a.name.clone()),
    }))
}

pub fn download_and_launch_installer(info: &ReleaseInfo) -> Result<(), String> {
    let url = info
        .installer_url
        .as_deref()
        .ok_or_else(|| "No Windows installer asset found on release".to_string())?;
    let file_name = info
        .installer_name
        .as_deref()
        .unwrap_or("rustseek-setup.exe");

    let dest = std::env::temp_dir().join(file_name);

    let response = ureq::get(url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Failed to download installer: {e}"))?;

    let mut reader = response.into_body().into_reader();
    let mut out =
        File::create(&dest).map_err(|e| format!("Failed to create temp installer: {e}"))?;
    io::copy(&mut reader, &mut out)
        .map_err(|e| format!("Failed to save installer: {e}"))?;
    drop(out);

    Command::new(&dest)
        .arg("/SILENT")
        .spawn()
        .map_err(|e| format!("Failed to launch installer: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "1.0.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn parses_github_release_json() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/cutbypham/rustseek/releases/tag/v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "rustseek-portable-v0.2.0-x86_64.zip",
                    "browser_download_url": "https://example.com/portable.zip"
                },
                {
                    "name": "rustseek-setup-v0.2.0-x86_64.exe",
                    "browser_download_url": "https://example.com/setup.exe"
                }
            ]
        }"#;

        let parsed: GitHubRelease = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.tag_name, "v0.2.0");
        assert_eq!(parsed.assets.len(), 2);
    }
}
