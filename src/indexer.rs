use std::collections::HashSet;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub name: String,
    pub path: PathBuf,
    pub category: String,
    pub target: Option<LaunchTarget>,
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
                #[cfg(target_os = "windows")]
                let target = resolve_launch_target(path);
                #[cfg(not(target_os = "windows"))]
                let target = None;
                entries.push(AppEntry {
                    name,
                    path: path.to_path_buf(),
                    category: category.to_string(),
                    target,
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

/// Launches an application, or focuses its existing window if it is already running.
pub fn launch_or_focus_app(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if let Some(target) = resolve_launch_target(path) {
            if let Some(hwnd) = find_running_window(&target) {
                focus_window_win32(hwnd);
                return Ok(());
            }
        }
    }
    launch_path(path)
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchTarget {
    full_path: Option<String>,
    file_name: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RunningApps {
    full_paths: HashSet<String>,
    file_names: HashSet<String>,
}

impl RunningApps {
    pub fn is_app_running(&self, app: &AppEntry) -> bool {
        let Some(target) = &app.target else {
            return false;
        };
        if let Some(full) = &target.full_path {
            if self.full_paths.contains(full) {
                return true;
            }
            if is_ambiguous_exe_name(&target.file_name) {
                return false;
            }
        }
        self.file_names.contains(&target.file_name)
    }
}

/// Captures a lightweight snapshot of processes that currently own a visible top-level window.
pub fn snapshot_running_apps() -> RunningApps {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        };

        struct SnapshotState {
            own_pid: u32,
            seen_pids: HashSet<u32>,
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

                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == 0 || pid == state.own_pid || !state.seen_pids.insert(pid) {
                    return 1;
                }

                let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if proc_handle.is_null() {
                    return 1;
                }

                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len);
                CloseHandle(proc_handle);

                if ok == 0 || len == 0 {
                    return 1;
                }

                let proc_path = normalize_win_path(&String::from_utf16_lossy(&buf[..len as usize]));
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
    let ext = path.extension().and_then(|e| e.to_str())?;
    if ext.eq_ignore_ascii_case("exe") {
        let file_name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if is_generic_host_exe(&file_name) {
            return None;
        }
        return Some(LaunchTarget {
            full_path: Some(normalize_win_path(&path.to_string_lossy())),
            file_name,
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

        Some(LaunchTarget {
            full_path: Some(normalize_win_path(&expanded)),
            file_name,
        })
    }
}

#[cfg(target_os = "windows")]
fn find_running_window(target: &LaunchTarget) -> Option<isize> {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
        IsHungAppWindow, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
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

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == state.own_pid {
            return 1;
        }

        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_handle.is_null() {
            return 1;
        }

        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc_handle);

        if ok == 0 || len == 0 {
            return 1;
        }

        let proc_path = normalize_win_path(&String::from_utf16_lossy(&buf[..len as usize]));
        let proc_file = Path::new(&proc_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");

        let exact_match = state
            .target
            .full_path
            .as_deref()
            .is_some_and(|t| t == proc_path);
        let name_match = proc_file == state.target.file_name;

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
        is_generic_host_exe, normalize_win_path, parse_squirrel_process_start, AppEntry,
        LaunchTarget, RunningApps,
    };
    use std::path::PathBuf;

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

        let vscode = AppEntry {
            name: "Visual Studio Code".into(),
            path: PathBuf::from(r"C:\ProgramData\...\VS Code.lnk"),
            category: "Application".into(),
            target: Some(LaunchTarget {
                full_path: Some(r"c:\program files\microsoft vs code\code.exe".to_string()),
                file_name: "code.exe".to_string(),
            }),
        };
        let discord = AppEntry {
            name: "Discord".into(),
            path: PathBuf::from(r"C:\Users\me\...\Discord.lnk"),
            category: "Application".into(),
            target: Some(LaunchTarget {
                full_path: None,
                file_name: "discord.exe".to_string(),
            }),
        };
        let other_launcher = AppEntry {
            name: "Game B".into(),
            path: PathBuf::from(r"C:\Users\me\...\Game B.lnk"),
            category: "Application".into(),
            target: Some(LaunchTarget {
                full_path: Some(r"c:\games\gameb\launcher.exe".to_string()),
                file_name: "launcher.exe".to_string(),
            }),
        };
        let notepad = AppEntry {
            name: "Notepad".into(),
            path: PathBuf::from(r"C:\Windows\notepad.exe"),
            category: "Application".into(),
            target: Some(LaunchTarget {
                full_path: Some(r"c:\windows\notepad.exe".to_string()),
                file_name: "notepad.exe".to_string(),
            }),
        };

        assert!(running.is_app_running(&vscode));
        assert!(running.is_app_running(&discord));
        assert!(!running.is_app_running(&other_launcher));
        assert!(!running.is_app_running(&notepad));
    }
}
