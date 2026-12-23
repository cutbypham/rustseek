use crate::io_util;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub path: PathBuf,
    pub category: String,
    pub target: Option<LaunchTarget>,
    #[serde(skip)]
    pub store_key: String,
    #[serde(skip)]
    pub subtitle: String,
    #[serde(skip)]
    pub acronym_lower: String,
}

impl AppEntry {
    pub fn new(
        name: String,
        path: PathBuf,
        category: String,
        target: Option<LaunchTarget>,
    ) -> Self {
        let mut entry = Self {
            name,
            path,
            category,
            target,
            store_key: String::new(),
            subtitle: String::new(),
            acronym_lower: String::new(),
        };
        entry.populate_derived();
        entry
    }

    fn populate_derived(&mut self) {
        self.store_key = self.path.to_string_lossy().to_ascii_lowercase();
        self.subtitle = self.path.display().to_string();
        self.acronym_lower = self
            .name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .filter_map(|w| w.chars().next())
            .flat_map(|c| c.to_lowercase())
            .collect();
    }
}

fn apps_cache_path() -> Option<PathBuf> {
    Some(io_util::data_dir()?.join("apps_cache.json"))
}

pub fn load_cached_apps() -> Vec<AppEntry> {
    let Some(path) = apps_cache_path() else {
        return Vec::new();
    };
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                io_util::log_error("indexer.load_cache", e);
            }
            return Vec::new();
        }
    };
    let mut entries = match serde_json::from_str::<Vec<AppEntry>>(&raw) {
        Ok(e) => e,
        Err(e) => {
            io_util::log_error("indexer.parse_cache", e);
            return Vec::new();
        }
    };
    for e in &mut entries {
        e.populate_derived();
    }
    entries
}

pub fn save_cached_apps(apps: &[AppEntry]) {
    let Some(path) = apps_cache_path() else {
        return;
    };
    match serde_json::to_string(apps) {
        Ok(json) => {
            if let Err(e) = io_util::atomic_write(&path, json.as_bytes()) {
                io_util::log_error("indexer.save_cache", e);
            }
        }
        Err(e) => io_util::log_error("indexer.serialize_cache", e),
    }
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

    if let Ok(public_dir) = std::env::var("PUBLIC") {
        search_roots.push((PathBuf::from(public_dir).join("Desktop"), "Desktop"));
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

            #[cfg(target_os = "windows")]
            let target = resolve_launch_target(path);
            #[cfg(not(target_os = "windows"))]
            let target: Option<LaunchTarget> = None;

            let target_id = target
                .as_ref()
                .and_then(|t| {
                    t.full_path
                        .as_deref()
                        .or(t.package_family.as_deref())
                        .or((!t.file_name.is_empty()).then_some(t.file_name.as_str()))
                })
                .unwrap_or("");
            let dedup_key = format!("{}|{target_id}", name.to_ascii_lowercase());
            if seen_names.insert(dedup_key) {
                entries.push(AppEntry::new(
                    name,
                    path.to_path_buf(),
                    category.to_string(),
                    target,
                ));
            }
        }
    }

    #[cfg(target_os = "windows")]
    discover_packaged_apps(&mut entries, &mut seen_names);

    entries.sort_by(|a, b| {
        a.name
            .bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.name.bytes().map(|c| c.to_ascii_lowercase()))
    });
    save_cached_apps(&entries);
    entries
}

const APPS_FOLDER_PREFIX: &str = r"shell:AppsFolder\";

fn normalize_packaged_app_name(display_name: &str, app_id: &str) -> String {
    let trimmed = display_name.trim();
    if trimmed.eq_ignore_ascii_case("Terminal")
        && app_id
            .to_ascii_lowercase()
            .starts_with("microsoft.windowsterminal_")
    {
        "Windows Terminal".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_packaged_app_target(app_id: &str) -> Option<LaunchTarget> {
    let (pfn, _) = app_id.split_once('!')?;
    if pfn.is_empty() {
        return None;
    }
    Some(LaunchTarget {
        full_path: None,
        file_name: String::new(),
        package_family: Some(pfn.to_ascii_lowercase()),
    })
}

fn extract_windowsapps_package_family(proc_path_lower: &str) -> Option<String> {
    let marker = r"\windowsapps\";
    let idx = proc_path_lower.find(marker)?;
    let rest = &proc_path_lower[idx + marker.len()..];
    let folder = rest.split('\\').next()?;
    let (pkg_name, _) = folder.split_once('_')?;
    let (_, pub_id) = folder.rsplit_once('_')?;
    if pkg_name.is_empty() || pub_id.is_empty() {
        return None;
    }
    Some(format!("{pkg_name}_{pub_id}"))
}

#[cfg(target_os = "windows")]
fn discover_packaged_apps(entries: &mut Vec<AppEntry>, seen_names: &mut HashSet<String>) {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(folder) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::w!("shell:AppsFolder"), None)
        else {
            return;
        };
        let Ok(enumerator) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
        else {
            return;
        };

        let mut slot: [Option<IShellItem>; 1] = [None];
        let mut fetched: u32 = 0;
        while enumerator.Next(&mut slot, Some(&mut fetched)).is_ok() && fetched > 0 {
            let Some(item) = slot[0].take() else {
                continue;
            };

            let Ok(id_pwstr) = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else {
                continue;
            };
            let app_id = id_pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(id_pwstr.0 as *const _));

            // Packaged Store/MSIX apps have an AppUserModelID of the form "<PackageFamilyName>!<AppId>".
            if !app_id.contains('!') {
                continue;
            }

            let Ok(name_pwstr) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let raw_name = name_pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(name_pwstr.0 as *const _));

            let name = normalize_packaged_app_name(&raw_name, &app_id);
            if name.is_empty() || is_noise_shortcut(&name) {
                continue;
            }

            let target = parse_packaged_app_target(&app_id);
            let target_id = target
                .as_ref()
                .and_then(|t| t.package_family.as_deref())
                .unwrap_or(&app_id);
            let dedup_key = format!("{}|{target_id}", name.to_ascii_lowercase());
            if seen_names.insert(dedup_key) {
                entries.push(AppEntry::new(
                    name,
                    PathBuf::from(format!("{APPS_FOLDER_PREFIX}{app_id}")),
                    "Application".to_string(),
                    target,
                ));
            }
        }
    }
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

/// Attempts to focus an already-running window for the given app. Returns `true` if focused.
pub fn try_focus_running_app(cached_target: Option<&LaunchTarget>, path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        let resolved;
        let target = match cached_target {
            Some(t) => Some(t),
            None => {
                resolved = resolve_launch_target(path);
                resolved.as_ref()
            }
        };
        if let Some(t) = target {
            if let Some(hwnd) = find_running_window(t) {
                focus_window_win32(hwnd);
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (cached_target, path);
        false
    }
}

/// Launches an application, or focuses its existing window if it is already running.
#[allow(dead_code)]
pub fn launch_or_focus_app(path: &Path) -> Result<(), String> {
    if try_focus_running_app(None, path) {
        return Ok(());
    }
    launch_path(path)
}

/// Launches a file, shortcut, or `shell:AppsFolder\<AppID>` entry directly via Win32 COM / `ShellExecuteW`.
pub fn launch_path(path: &Path) -> Result<(), String> {
    launch_path_with_elevation(path, false)
}

/// Launches a file or shortcut with administrator elevation (`runas` verb / UAC prompt).
pub fn launch_path_as_admin(path: &Path) -> Result<(), String> {
    launch_path_with_elevation(path, true)
}

fn launch_path_with_elevation(path: &Path, as_admin: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let raw = path.to_string_lossy();
        if raw.len() > APPS_FOLDER_PREFIX.len()
            && raw[..APPS_FOLDER_PREFIX.len()].eq_ignore_ascii_case(APPS_FOLDER_PREFIX)
        {
            if as_admin {
                return Err("Running Store/packaged apps as admin is not supported".to_string());
            }
            let app_id = &raw[APPS_FOLDER_PREFIX.len()..];
            if activate_packaged_app(app_id).is_ok() {
                return Ok(());
            }
            // Fallback to explorer.exe shell:AppsFolder\<AppID>
            let wide_exe: Vec<u16> = std::ffi::OsStr::new("explorer.exe")
                .encode_wide()
                .chain(Some(0))
                .collect();
            let wide_param: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let res = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    wide_exe.as_ptr(),
                    wide_param.as_ptr(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            if (res as isize) <= 32 {
                return Err(format!(
                    "Failed to launch {} (code {})",
                    path.display(),
                    res as isize
                ));
            }
            return Ok(());
        }

        let wide_verb: Option<Vec<u16>> = as_admin.then(|| {
            std::ffi::OsStr::new("runas")
                .encode_wide()
                .chain(Some(0))
                .collect()
        });
        let verb_ptr = wide_verb
            .as_ref()
            .map_or(std::ptr::null(), |v| v.as_ptr());

        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let res = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb_ptr,
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (res as isize) <= 32 {
            let code = res as isize;
            if as_admin && code == 5 {
                return Err("Admin launch cancelled or access denied".to_string());
            }
            let prefix = if as_admin {
                "Failed to launch as admin"
            } else {
                "Failed to launch"
            };
            return Err(format!("{prefix} {} (code {code})", path.display()));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = as_admin;
        Err(format!("Unsupported OS for launching {}", path.display()))
    }
}

#[cfg(target_os = "windows")]
fn activate_packaged_app(app_id: &str) -> Result<(), ()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        ApplicationActivationManager, IApplicationActivationManager, AO_NONE,
    };

    let wide_id: Vec<u16> = std::ffi::OsStr::new(app_id)
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mgr: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL).map_err(|_| ())?;
        mgr.ActivateApplication(
            windows::core::PCWSTR(wide_id.as_ptr()),
            windows::core::PCWSTR::null(),
            AO_NONE,
        )
        .map(|_| ())
        .map_err(|_| ())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchTarget {
    full_path: Option<String>,
    file_name: String,
    package_family: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RunningApps {
    full_paths: HashSet<String>,
    file_names: HashSet<String>,
    package_families: HashSet<String>,
}

impl RunningApps {
    pub fn is_app_running(&self, app: &AppEntry) -> bool {
        let Some(target) = &app.target else {
            return false;
        };
        if let Some(pf) = &target.package_family {
            if self.package_families.contains(pf) {
                return true;
            }
        }
        if let Some(full) = &target.full_path {
            if self.full_paths.contains(full) {
                return true;
            }
            if is_ambiguous_exe_name(&target.file_name) {
                return false;
            }
        }
        !target.file_name.is_empty() && self.file_names.contains(&target.file_name)
    }
}

#[cfg(target_os = "windows")]
unsafe fn query_pid_image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc_handle);
        if ok == 0 || len == 0 {
            return None;
        }
        Some(normalize_win_path(&String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

#[cfg(target_os = "windows")]
unsafe fn query_window_process_path(
    hwnd: windows_sys::Win32::Foundation::HWND,
    own_pid: u32,
) -> Option<(u32, String, bool)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};

    // UTF-16 "Windows.UI.Core.CoreWindow\0"
    const CORE_WINDOW_CLASS: [u16; 27] = [
        b'W' as u16, b'i' as u16, b'n' as u16, b'd' as u16, b'o' as u16, b'w' as u16, b's' as u16,
        b'.' as u16, b'U' as u16, b'I' as u16, b'.' as u16, b'C' as u16, b'o' as u16, b'r' as u16,
        b'e' as u16, b'.' as u16, b'C' as u16, b'o' as u16, b'r' as u16, b'e' as u16, b'W' as u16,
        b'i' as u16, b'n' as u16, b'd' as u16, b'o' as u16, b'w' as u16, 0,
    ];

    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == own_pid {
            return None;
        }

        let proc_path = query_pid_image_path(pid)?;
        if proc_path.ends_with(r"\applicationframehost.exe") {
            let core_hwnd = FindWindowExW(
                hwnd,
                std::ptr::null_mut(),
                CORE_WINDOW_CLASS.as_ptr(),
                std::ptr::null(),
            );
            if !core_hwnd.is_null() {
                let mut child_pid: u32 = 0;
                GetWindowThreadProcessId(core_hwnd, &mut child_pid);
                if child_pid != 0 && child_pid != pid && child_pid != own_pid {
                    if let Some(child_path) = query_pid_image_path(child_pid) {
                        return Some((child_pid, child_path, true));
                    }
                }
            }
            return Some((pid, proc_path, true));
        }

        Some((pid, proc_path, false))
    }
}

/// Captures a lightweight snapshot of processes that currently own a visible top-level window.
pub fn snapshot_running_apps() -> RunningApps {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        };

        struct SnapshotState {
            own_pid: u32,
            seen_pids: HashSet<u32>,
            app_frame_host_pid: Option<u32>,
            running: RunningApps,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            unsafe {
                let state = &mut *(lparam as *mut SnapshotState);

                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }

                let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if (ex_style & WS_EX_TOOLWINDOW) != 0 && (ex_style & WS_EX_APPWINDOW) == 0 {
                    return 1;
                }
                if !GetWindow(hwnd, GW_OWNER).is_null() && (ex_style & WS_EX_APPWINDOW) == 0 {
                    return 1;
                }

                if IsIconic(hwnd) == 0 {
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetWindowRect(hwnd, &mut rect) == 0
                        || (rect.right - rect.left) <= 0
                        || (rect.bottom - rect.top) <= 0
                    {
                        return 1;
                    }
                }

                let mut top_pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, &mut top_pid);
                if top_pid == 0 || top_pid == state.own_pid {
                    return 1;
                }
                if state.app_frame_host_pid != Some(top_pid) && state.seen_pids.contains(&top_pid) {
                    return 1;
                }

                let Some((resolved_pid, proc_path, is_app_frame)) =
                    query_window_process_path(hwnd, state.own_pid)
                else {
                    return 1;
                };

                if is_app_frame {
                    state.app_frame_host_pid = Some(top_pid);
                }
                if !state.seen_pids.insert(resolved_pid) {
                    return 1;
                }

                if let Some(pf) = extract_windowsapps_package_family(&proc_path) {
                    state.running.package_families.insert(pf);
                }
                if let Some(proc_file) = Path::new(&proc_path)
                    .file_name()
                    .and_then(|n| n.to_str())
                {
                    if !proc_file.is_empty() {
                        state.running.file_names.insert(proc_file.to_string());
                    }
                }
                state.running.full_paths.insert(proc_path);

                1
            }
        }

        let mut state = SnapshotState {
            own_pid: std::process::id(),
            seen_pids: HashSet::new(),
            app_frame_host_pid: None,
            running: RunningApps::default(),
        };

        unsafe {
            EnumWindows(Some(enum_proc), &mut state as *mut SnapshotState as LPARAM);
        }

        state.running
    }
    #[cfg(not(target_os = "windows"))]
    {
        RunningApps::default()
    }
}

fn normalize_win_path(p: &str) -> String {
    let trimmed = p.trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    stripped.to_ascii_lowercase()
}

fn is_generic_host_exe(file_name_lower: &str) -> bool {
    matches!(
        file_name_lower,
        "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "mshta.exe"
            | "rundll32.exe"
            | "regsvr32.exe"
            | "msiexec.exe"
            | "conhost.exe"
            | "update.exe"
            | "javaw.exe"
            | "java.exe"
            | "python.exe"
            | "pythonw.exe"
            | "node.exe"
    )
}

fn is_ambiguous_exe_name(file_name_lower: &str) -> bool {
    is_generic_host_exe(file_name_lower)
        || matches!(
            file_name_lower,
            "launcher.exe" | "app.exe" | "main.exe" | "client.exe" | "start.exe" | "electron.exe"
        )
}

fn parse_squirrel_process_start(args: &str) -> Option<String> {
    let mut parts = args.split_whitespace();
    while let Some(part) = parts.next() {
        if part.eq_ignore_ascii_case("--processStart")
            || part.eq_ignore_ascii_case("-processStart")
        {
            if let Some(exe) = parts.next() {
                let cleaned = exe.trim_matches('"').trim();
                if cleaned.to_ascii_lowercase().ends_with(".exe") {
                    return Some(cleaned.to_ascii_lowercase());
                }
            }
        } else if let Some(val) = part.strip_prefix("--processStart=") {
            let cleaned = val.trim_matches('"').trim();
            if cleaned.to_ascii_lowercase().ends_with(".exe") {
                return Some(cleaned.to_ascii_lowercase());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn resolve_launch_target(path: &Path) -> Option<LaunchTarget> {
    let raw = path.to_string_lossy();
    if raw.len() > APPS_FOLDER_PREFIX.len()
        && raw[..APPS_FOLDER_PREFIX.len()].eq_ignore_ascii_case(APPS_FOLDER_PREFIX)
    {
        return parse_packaged_app_target(&raw[APPS_FOLDER_PREFIX.len()..]);
    }

    let ext = path.extension().and_then(|e| e.to_str())?;
    if ext.eq_ignore_ascii_case("exe") {
        let file_name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if is_generic_host_exe(&file_name) {
            return None;
        }
        let full_path = normalize_win_path(&raw);
        let package_family = extract_windowsapps_package_family(&full_path);
        return Some(LaunchTarget {
            full_path: Some(full_path),
            file_name,
            package_family,
        });
    }

    if !ext.eq_ignore_ascii_case("lnk") {
        return None;
    }

    use std::os::windows::ffi::OsStrExt;
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let wide_lnk: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist
            .Load(windows::core::PCWSTR(wide_lnk.as_ptr()), STGM_READ)
            .ok()?;

        let mut target_buf = [0u16; 260];
        if link
            .GetPath(&mut target_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .is_err()
        {
            return None;
        }
        let raw_target = utf16_slice_to_string(&target_buf);
        if raw_target.is_empty() {
            return None;
        }
        let expanded = expand_env_vars(&raw_target);
        let target_path = Path::new(&expanded);
        let file_name = target_path
            .file_name()
            .and_then(|n| n.to_str())?
            .to_ascii_lowercase();

        let mut args_buf = [0u16; 512];
        let args = if link.GetArguments(&mut args_buf).is_ok() {
            utf16_slice_to_string(&args_buf)
        } else {
            String::new()
        };

        if file_name == "update.exe" {
            if let Some(real_exe) = parse_squirrel_process_start(&args) {
                return Some(LaunchTarget {
                    full_path: None,
                    file_name: real_exe,
                    package_family: None,
                });
            }
            return None;
        }

        if is_generic_host_exe(&file_name) && !args.is_empty() {
            return None;
        }

        if !file_name.ends_with(".exe") {
            return None;
        }

        let full_path = normalize_win_path(&expanded);
        let package_family = extract_windowsapps_package_family(&full_path);
        Some(LaunchTarget {
            full_path: Some(full_path),
            file_name,
            package_family,
        })
    }
}

#[cfg(target_os = "windows")]
fn find_running_window(target: &LaunchTarget) -> Option<isize> {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, IsHungAppWindow, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    struct SearchState<'a> {
        target: &'a LaunchTarget,
        own_pid: u32,
        best_hwnd: Option<isize>,
        best_rank: u8, // higher is better: 4 = exact+visible, 3 = exact+minimized, 2 = name+visible, 1 = name+minimized
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
        let state = &mut *(lparam as *mut SearchState<'_>);

        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 && (ex_style & WS_EX_APPWINDOW) == 0 {
            return 1;
        }
        if !GetWindow(hwnd, GW_OWNER).is_null() && (ex_style & WS_EX_APPWINDOW) == 0 {
            return 1;
        }

        let Some((_, proc_path, _)) = query_window_process_path(hwnd, state.own_pid) else {
            return 1;
        };
        let proc_file = Path::new(&proc_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");

        let full_path_match = state
            .target
            .full_path
            .as_deref()
            .is_some_and(|t| t == proc_path);
        let pkg_match = state.target.package_family.as_deref().is_some_and(|pf| {
            extract_windowsapps_package_family(&proc_path).as_deref() == Some(pf)
        });
        let exact_match = full_path_match || pkg_match;
        let name_match = !state.target.file_name.is_empty() && proc_file == state.target.file_name;

        if !exact_match && !name_match {
            return 1;
        }

        if IsHungAppWindow(hwnd) != 0 {
            return 1;
        }

        let is_minimized = IsIconic(hwnd) != 0;
        if !is_minimized {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) == 0
                || (rect.right - rect.left) <= 0
                || (rect.bottom - rect.top) <= 0
            {
                return 1;
            }
        }

        let rank = match (exact_match, is_minimized) {
            (true, false) => 4,
            (true, true) => 3,
            (false, false) => 2,
            (false, true) => 1,
        };

        if rank > state.best_rank {
            state.best_rank = rank;
            state.best_hwnd = Some(hwnd as isize);
            if rank == 4 {
                return 0; // Best possible match in Z-order; stop enumerating.
            }
        }

        1
        }
    }

    let mut state = SearchState {
        target,
        own_pid: std::process::id(),
        best_hwnd: None,
        best_rank: 0,
    };

    unsafe {
        EnumWindows(Some(enum_proc), &mut state as *mut SearchState<'_> as LPARAM);
    }

    state.best_hwnd
}

#[cfg(target_os = "windows")]
fn focus_window_win32(h: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow,
        GetWindowThreadProcessId, IsHungAppWindow, IsIconic, SetForegroundWindow, ShowWindowAsync,
        ASFW_ANY, SW_RESTORE,
    };

    let hwnd = h as HWND;
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);

        if IsIconic(hwnd) != 0 {
            ShowWindowAsync(hwnd, SW_RESTORE);
        }

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() && IsHungAppWindow(fg) == 0 {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let target_tid = if IsHungAppWindow(hwnd) == 0 {
            GetWindowThreadProcessId(hwnd, std::ptr::null_mut())
        } else {
            0
        };

        let attached_fg =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let attached_target = target_tid != 0
            && target_tid != cur_tid
            && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, 1) != 0;

        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached_target {
            AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
}

#[cfg(target_os = "windows")]
fn utf16_slice_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

#[cfg(target_os = "windows")]
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if let Ok(val) = std::env::var(var_name) {
                out.push_str(&val);
            } else {
                out.push('%');
                out.push_str(var_name);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{
        extract_windowsapps_package_family, is_generic_host_exe, normalize_packaged_app_name,
        normalize_win_path, parse_packaged_app_target, parse_squirrel_process_start, AppEntry,
        LaunchTarget, RunningApps,
    };
    use std::path::PathBuf;

    #[test]
    fn extracts_windowsapps_package_family() {
        assert_eq!(
            extract_windowsapps_package_family(
                r"c:\program files\windowsapps\microsoft.windowsterminal_1.25.3131.0_x64__8wekyb3d8bbwe\windowsterminal.exe"
            ),
            Some("microsoft.windowsterminal_8wekyb3d8bbwe".to_string())
        );
        assert_eq!(
            extract_windowsapps_package_family(r"c:\windows\system32\notepad.exe"),
            None
        );
    }

    #[test]
    fn normalizes_windows_terminal_display_name() {
        assert_eq!(
            normalize_packaged_app_name("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            "Windows Terminal"
        );
        assert_eq!(
            normalize_packaged_app_name(
                "WhatsApp",
                "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"
            ),
            "WhatsApp"
        );
    }

    #[test]
    fn parses_squirrel_process_start_args() {
        assert_eq!(
            parse_squirrel_process_start("--processStart Discord.exe"),
            Some("discord.exe".to_string())
        );
        assert_eq!(
            parse_squirrel_process_start(r#"--processStart="Slack.exe" --foo"#),
            Some("slack.exe".to_string())
        );
        assert_eq!(parse_squirrel_process_start("--silent"), None);
    }

    #[test]
    fn normalizes_windows_paths() {
        assert_eq!(
            normalize_win_path(r"\\?\C:\Program Files\App\Foo.EXE "),
            r"c:\program files\app\foo.exe"
        );
    }

    #[test]
    fn identifies_generic_host_executables() {
        assert!(is_generic_host_exe("cmd.exe"));
        assert!(is_generic_host_exe("update.exe"));
        assert!(is_generic_host_exe("python.exe"));
        assert!(!is_generic_host_exe("code.exe"));
    }

    #[test]
    fn matches_running_apps_accurately() {
        let mut running = RunningApps::default();
        running
            .full_paths
            .insert(r"c:\program files\microsoft vs code\code.exe".to_string());
        running.file_names.insert("code.exe".to_string());
        running
            .full_paths
            .insert(r"c:\users\me\appdata\local\discord\app-1.0\discord.exe".to_string());
        running.file_names.insert("discord.exe".to_string());
        running
            .full_paths
            .insert(r"c:\games\gamea\launcher.exe".to_string());
        running.file_names.insert("launcher.exe".to_string());
        running
            .package_families
            .insert("microsoft.windowsterminal_8wekyb3d8bbwe".to_string());

        let vscode = AppEntry::new(
            "Visual Studio Code".into(),
            PathBuf::from(r"C:\ProgramData\...\VS Code.lnk"),
            "Application".into(),
            Some(LaunchTarget {
                full_path: Some(r"c:\program files\microsoft vs code\code.exe".to_string()),
                file_name: "code.exe".to_string(),
                package_family: None,
            }),
        );
        let discord = AppEntry::new(
            "Discord".into(),
            PathBuf::from(r"C:\Users\me\...\Discord.lnk"),
            "Application".into(),
            Some(LaunchTarget {
                full_path: None,
                file_name: "discord.exe".to_string(),
                package_family: None,
            }),
        );
        let other_launcher = AppEntry::new(
            "Game B".into(),
            PathBuf::from(r"C:\Users\me\...\Game B.lnk"),
            "Application".into(),
            Some(LaunchTarget {
                full_path: Some(r"c:\games\gameb\launcher.exe".to_string()),
                file_name: "launcher.exe".to_string(),
                package_family: None,
            }),
        );
        let notepad = AppEntry::new(
            "Notepad".into(),
            PathBuf::from(r"C:\Windows\notepad.exe"),
            "Application".into(),
            Some(LaunchTarget {
                full_path: Some(r"c:\windows\notepad.exe".to_string()),
                file_name: "notepad.exe".to_string(),
                package_family: None,
            }),
        );
        let terminal = AppEntry::new(
            "Windows Terminal".into(),
            PathBuf::from(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            "Application".into(),
            parse_packaged_app_target("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
        );

        assert!(running.is_app_running(&vscode));
        assert!(running.is_app_running(&discord));
        assert!(running.is_app_running(&terminal));
        assert!(!running.is_app_running(&other_launcher));
        assert!(!running.is_app_running(&notepad));
    }
}
