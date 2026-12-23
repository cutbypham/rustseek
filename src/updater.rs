use crate::io_util;
use serde::Deserialize;
use std::fs::File;
use std::io::{Read, Write};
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
    pub checksums_url: Option<String>,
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

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent()
}

pub fn check_latest_release() -> Result<Option<ReleaseInfo>, String> {
    let response = http_agent()
        .get(LATEST_API_URL)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| {
            let msg = e.to_string();
            io_util::log_error("updater.check", &msg);
            if msg.contains("403") || msg.to_ascii_lowercase().contains("rate limit") {
                "GitHub API rate limit reached — try again later".to_string()
            } else {
                format!("Update check failed: {msg}")
            }
        })?;

    let release: GitHubRelease = serde_json::from_reader(response.into_body().into_reader())
        .map_err(|e| {
            io_util::log_error("updater.parse", &e);
            format!("Failed to parse release info: {e}")
        })?;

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

    let checksums_asset = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower == "sha256sums.txt" || lower.ends_with(".sha256")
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
        checksums_url: checksums_asset.map(|a| a.browser_download_url.clone()),
    }))
}

fn parse_expected_sha256(checksums_text: &str, target_file: &str) -> Option<String> {
    let target_lower = target_file.to_ascii_lowercase();
    for line in checksums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(name) = parts.next() {
            let clean_name = name.trim_start_matches('*').to_ascii_lowercase();
            if clean_name == target_lower || clean_name.ends_with(&format!("/{target_lower}")) {
                return Some(hash.to_ascii_lowercase());
            }
        }
    }
    None
}

fn fetch_expected_sha256(checksums_url: &str, installer_name: &str) -> Result<Option<String>, String> {
    let response = http_agent()
        .get(checksums_url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Failed to fetch SHA-256 checksums: {e}"))?;
    let mut text = String::new();
    response
        .into_body()
        .into_reader()
        .read_to_string(&mut text)
        .map_err(|e| format!("Failed to read SHA-256 checksums: {e}"))?;
    Ok(parse_expected_sha256(&text, installer_name))
}

pub fn download_and_launch_installer(info: &ReleaseInfo) -> Result<(), String> {
    let url = info
        .installer_url
        .as_deref()
        .ok_or_else(|| "No Windows installer asset found on release".to_string())?;
    let asset_name = info
        .installer_name
        .as_deref()
        .unwrap_or("rustseek-setup.exe");

    let expected_hash = if let Some(cs_url) = info.checksums_url.as_deref() {
        fetch_expected_sha256(cs_url, asset_name)?
    } else {
        None
    };

    let pid = std::process::id();
    let safe_ver: String = info
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let part_path = std::env::temp_dir().join(format!("rustseek-setup-{safe_ver}-{pid}.exe.part"));
    let dest_path = std::env::temp_dir().join(format!("rustseek-setup-{safe_ver}-{pid}.exe"));

    let response = http_agent()
        .get(url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| {
            io_util::log_error("updater.download", &e);
            format!("Failed to download installer: {e}")
        })?;

    let mut reader = response.into_body().into_reader();
    let mut out = File::create(&part_path)
        .map_err(|e| format!("Failed to create temp installer: {e}"))?;

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("Failed to read installer stream: {e}")
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| {
            let _ = std::fs::remove_file(&part_path);
            format!("Failed to write installer: {e}")
        })?;
    }
    out.sync_all().map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("Failed to flush installer: {e}")
    })?;
    drop(out);

    let actual_hash = hasher.finalize_hex();
    if let Some(expected) = expected_hash {
        if actual_hash != expected {
            let _ = std::fs::remove_file(&part_path);
            let err = format!(
                "Installer checksum mismatch (expected {expected}, got {actual_hash})"
            );
            io_util::log_error("updater.checksum", &err);
            return Err(err);
        }
    }

    std::fs::rename(&part_path, &dest_path).map_err(|e| {
        let _ = std::fs::remove_file(&part_path);
        format!("Failed to finalize temp installer: {e}")
    })?;

    Command::new(&dest_path)
        .arg("/SILENT")
        .spawn()
        .map_err(|e| {
            io_util::log_error("updater.spawn", &e);
            format!("Failed to launch installer: {e}")
        })?;

    Ok(())
}

/// Minimal zero-dependency SHA-256 implementation (FIPS 180-4).
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        let pad_zeroes = if self.buf_len <= 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let zeroes = [0u8; 64];
        let mut rem = pad_zeroes;
        while rem > 0 {
            let chunk = rem.min(64);
            self.update(&zeroes[..chunk]);
            rem -= chunk;
        }
        self.update(&bit_len.to_be_bytes());

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(out, "{word:08x}");
        }
        out
    }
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
    fn computes_standard_sha256_vectors() {
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            h.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let h_empty = Sha256::new();
        assert_eq!(
            h_empty.finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn parses_sha256sums_lines() {
        let sums = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  rustseek-setup-v0.2.0-x86_64.exe\n";
        assert_eq!(
            parse_expected_sha256(sums, "rustseek-setup-v0.2.0-x86_64.exe"),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into())
        );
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
