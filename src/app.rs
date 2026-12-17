use crate::autostart;
use crate::calculator::evaluate_if_math;
use crate::clipboard::{ClipboardEntry, ClipboardHistory};
use crate::commands::{open_settings_uri, power_action, turn_off_display, BUILTIN_COMMANDS};
use crate::hotkey::{paste_ctrl_v, start_hotkey_listener, HotkeyEvent};
use crate::icons::{windows_settings_icon_path, IconCache};
use crate::indexer::{
    discover_apps, launch_path, load_cached_apps, snapshot_running_apps, try_focus_running_app,
    AppEntry, LaunchTarget, RunningApps,
};
use crate::store::{score_with_usage, score_with_usage_and_running, AppStore};
use crate::updater::{
    check_latest_release, download_and_launch_installer, ReleaseInfo, UpdateStatus, CURRENT_VERSION,
};
use eframe::egui::{self, Color32, CornerRadius, Key, RichText, Stroke, TextureHandle, Vec2};
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Search,
    Clipboard,
    HiddenApps,
    Shortcuts,
}

const APP_SHORTCUTS: &[(&str, &str)] = &[
    ("Win", "Toggle launcher open / hidden"),
    ("Alt + P", "Open Clipboard History from anywhere"),
    ("Ctrl + H", "Switch between Search and Clipboard"),
    ("Ctrl + Shift + H", "Hide app in Search / Restore in Hidden Apps"),
    ("Up / Down", "Move selection (also Ctrl+P / Ctrl+N)"),
    ("Alt + J / K", "Move selection up / down"),
    ("Ctrl + 1..9", "Quick-select and run item 1–9"),
    ("Enter", "Open app, copy result, or toggle setting"),
    ("Esc", "Hide launcher (or Back from sub-views)"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyboardAction {
    None,
    Enter,
    Escape,
    HideSelected,
    ToggleClipboard,
}

#[derive(Debug, Clone)]
enum ResultKind {
    Calculator {
        result: String,
    },
    Builtin {
        id: &'static str,
    },
    App {
        path: PathBuf,
        target: Option<LaunchTarget>,
    },
}

#[derive(Debug, Clone)]
struct SearchResult {
    title: String,
    subtitle: String,
    badge: String,
    section: &'static str,
    score: i64,
    kind: ResultKind,
}

enum RowIcon {
    Texture(TextureHandle),
    Glyph {
        text: &'static str,
        bg: Color32,
        fg: Color32,
    },
}

#[derive(Clone, Copy)]
struct ThemePalette {
    surface: Color32,
    surface_container: Color32,
    preview_bg: Color32,
    border: Color32,
    text_primary: Color32,
    text_secondary: Color32,
    selected_bg: Color32,
    selected_border: Color32,
    accent: Color32,
    pill_blue_bg: Color32,
    pill_blue_fg: Color32,
    pill_green_bg: Color32,
    pill_green_fg: Color32,
    pill_red_bg: Color32,
    pill_red_fg: Color32,
    pill_yellow_bg: Color32,
    pill_yellow_fg: Color32,
    pill_neutral_bg: Color32,
    pill_neutral_fg: Color32,
}

impl ThemePalette {
    fn from_dark(dark: bool) -> Self {
        if dark {
            Self {
                surface: Color32::from_rgb(30, 31, 32),
                surface_container: Color32::from_rgb(40, 42, 44),
                preview_bg: Color32::from_rgb(40, 42, 44),
                border: Color32::from_rgb(60, 64, 67),
                text_primary: Color32::from_rgb(232, 234, 237),
                text_secondary: Color32::from_rgb(154, 160, 166),
                selected_bg: Color32::from_rgb(31, 51, 77),
                selected_border: Color32::from_rgb(46, 76, 115),
                accent: Color32::from_rgb(138, 180, 248),
                pill_blue_bg: Color32::from_rgb(31, 51, 77),
                pill_blue_fg: Color32::from_rgb(138, 180, 248),
                pill_green_bg: Color32::from_rgb(27, 56, 38),
                pill_green_fg: Color32::from_rgb(129, 201, 149),
                pill_red_bg: Color32::from_rgb(72, 32, 32),
                pill_red_fg: Color32::from_rgb(242, 139, 130),
                pill_yellow_bg: Color32::from_rgb(66, 52, 23),
                pill_yellow_fg: Color32::from_rgb(253, 214, 99),
                pill_neutral_bg: Color32::from_rgb(48, 50, 54),
                pill_neutral_fg: Color32::from_rgb(189, 193, 198),
            }
        } else {
            Self {
                surface: Color32::from_rgb(255, 255, 255),
                surface_container: Color32::from_rgb(241, 243, 244),
                preview_bg: Color32::from_rgb(248, 249, 250),
                border: Color32::from_rgb(218, 220, 224),
                text_primary: Color32::from_rgb(32, 33, 36),
                text_secondary: Color32::from_rgb(95, 99, 104),
                selected_bg: Color32::from_rgb(232, 240, 254),
                selected_border: Color32::from_rgb(210, 227, 252),
                accent: Color32::from_rgb(26, 115, 232),
                pill_blue_bg: Color32::from_rgb(232, 240, 254),
                pill_blue_fg: Color32::from_rgb(26, 115, 232),
                pill_green_bg: Color32::from_rgb(230, 244, 234),
                pill_green_fg: Color32::from_rgb(19, 115, 51),
                pill_red_bg: Color32::from_rgb(252, 232, 230),
                pill_red_fg: Color32::from_rgb(197, 34, 31),
                pill_yellow_bg: Color32::from_rgb(254, 247, 224),
                pill_yellow_fg: Color32::from_rgb(176, 96, 0),
                pill_neutral_bg: Color32::from_rgb(241, 243, 244),
                pill_neutral_fg: Color32::from_rgb(95, 99, 104),
            }
        }
    }
}

pub struct RaycastApp {
    query: String,
    mode: Mode,
    selected_index: usize,
    apps: Vec<AppEntry>,
    running_apps: RunningApps,
    cached_search_results: Vec<SearchResult>,
    results_dirty: bool,
    shared_apps: Arc<Mutex<Vec<AppEntry>>>,
    apps_updated: Arc<AtomicBool>,
    shared_running_apps: Arc<Mutex<RunningApps>>,
    running_apps_updated: Arc<AtomicBool>,
    refresh_tx: mpsc::Sender<()>,
    store: AppStore,
    icons: IconCache,
    builtin_icon_paths: HashMap<&'static str, PathBuf>,
    clipboard_textures: HashMap<u64, TextureHandle>,
    row_height_estimate: f32,
    matcher: SkimMatcherV2,
    clipboard: ClipboardHistory,
    hwnd: Option<isize>,
    hotkey_label: &'static str,
    focus_requested: Arc<AtomicBool>,
    reset_search_requested: Arc<AtomicBool>,
    open_clipboard_requested: Arc<AtomicBool>,
    focus_search: bool,
    scroll_to_selection: bool,
    last_shown: Instant,
    autostart_enabled: bool,
    status_toast: Option<(String, Instant)>,
    update_status: Arc<Mutex<UpdateStatus>>,
    pending_toast: Arc<Mutex<Option<String>>>,
}

impl RaycastApp {
    pub fn new(cc: &eframe::CreationContext<'_>, hotkey_label: &'static str) -> Self {
        let store = AppStore::load();
        configure_theme_style(&cc.egui_ctx, store.dark_mode);

        let hwnd = extract_win32_hwnd(cc);
        configure_win32_window(hwnd);
        center_win32_window(hwnd);
        force_foreground_win32(hwnd);
        cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        let initial_apps = load_cached_apps();
        let shared_apps = Arc::new(Mutex::new(initial_apps.clone()));
        let apps_updated = Arc::new(AtomicBool::new(false));
        let (refresh_tx, refresh_rx) = mpsc::channel::<()>();

        {
            let shared_clone = Arc::clone(&shared_apps);
            let updated_clone = Arc::clone(&apps_updated);
            let ctx_refresh = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let mut last_scan = Instant::now() - Duration::from_secs(10);
                loop {
                    let signaled = refresh_rx.recv_timeout(Duration::from_secs(30)).is_ok();
                    if signaled && last_scan.elapsed() < Duration::from_secs(3) {
                        continue;
                    }
                    while refresh_rx.try_recv().is_ok() {}
                    let fresh = discover_apps();
                    if let Ok(mut guard) = shared_clone.lock() {
                        *guard = fresh;
                        updated_clone.store(true, Ordering::SeqCst);
                        ctx_refresh.request_repaint();
                    }
                    last_scan = Instant::now();
                }
            });
        }
        let _ = refresh_tx.send(());

        let initial_running = RunningApps::default();
        let shared_running_apps = Arc::new(Mutex::new(initial_running.clone()));
        let running_apps_updated = Arc::new(AtomicBool::new(false));
        let (running_tx, running_rx) = mpsc::channel::<()>();

        {
            let shared_clone = Arc::clone(&shared_running_apps);
            let updated_clone = Arc::clone(&running_apps_updated);
            let ctx_running = cc.egui_ctx.clone();
            let mut last_running = initial_running.clone();
            std::thread::spawn(move || {
                loop {
                    let _ = running_rx.recv_timeout(Duration::from_millis(1500));
                    while running_rx.try_recv().is_ok() {}
                    let fresh = snapshot_running_apps();
                    if fresh != last_running {
                        last_running = fresh.clone();
                        if let Ok(mut guard) = shared_clone.lock() {
                            *guard = fresh;
                            updated_clone.store(true, Ordering::SeqCst);
                            if is_win32_visible(hwnd) {
                                ctx_running.request_repaint();
                            }
                        }
                    }
                }
            });
        }
        let _ = running_tx.send(());

        let focus_requested = Arc::new(AtomicBool::new(true));
        let reset_search_requested = Arc::new(AtomicBool::new(false));
        let open_clipboard_requested = Arc::new(AtomicBool::new(false));

        let ctx_clone = cc.egui_ctx.clone();
        let focus_clone = Arc::clone(&focus_requested);
        let reset_search_clone = Arc::clone(&reset_search_requested);
        let clip_clone = Arc::clone(&open_clipboard_requested);
        let running_on_open = running_tx.clone();
        start_hotkey_listener(move |ev| match ev {
            HotkeyEvent::ToggleLauncher => {
                let _ = running_on_open.send(());
                if !is_win32_visible(hwnd) {
                    reset_search_clone.store(true, Ordering::SeqCst);
                }
                toggle_win32_window(hwnd, &ctx_clone, &focus_clone);
            }
            HotkeyEvent::OpenClipboard => {
                clip_clone.store(true, Ordering::SeqCst);
                show_win32_window(hwnd, &ctx_clone, &focus_clone);
            }
        });

        #[cfg(target_os = "windows")]
        {
            let ctx_clip = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let mut last_seq = unsafe {
                    windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
                loop {
                    std::thread::sleep(Duration::from_millis(600));
                    let seq = unsafe {
                        windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                    };
                    if seq != last_seq {
                        last_seq = seq;
                        ctx_clip.request_repaint();
                    }
                }
            });
        }

        let settings_icon_path = windows_settings_icon_path();
        let windir = std::env::var("WINDIR").ok().map(PathBuf::from);
        let mut builtin_icon_paths = HashMap::new();
        for cmd in BUILTIN_COMMANDS {
            let resolved = cmd
                .cpl_file
                .and_then(|file| windir.as_ref().map(|w| w.join("System32").join(file)))
                .filter(|p| p.exists())
                .or_else(|| settings_icon_path.clone());
            if let Some(p) = resolved {
                builtin_icon_paths.insert(cmd.id, p);
            }
        }

        let update_status = Arc::new(Mutex::new(UpdateStatus::Idle));
        let pending_toast = Arc::new(Mutex::new(None));

        let mut icons = IconCache::new(cc.egui_ctx.clone());
        icons.prewarm(
            initial_apps
                .iter()
                .take(24)
                .map(|a| a.path.clone())
                .chain(builtin_icon_paths.values().cloned()),
        );

        let app = Self {
            query: String::new(),
            mode: Mode::Search,
            selected_index: 0,
            apps: initial_apps,
            running_apps: initial_running,
            cached_search_results: Vec::new(),
            results_dirty: true,
            shared_apps,
            apps_updated,
            shared_running_apps,
            running_apps_updated,
            refresh_tx,
            store,
            icons,
            builtin_icon_paths,
            clipboard_textures: HashMap::new(),
            row_height_estimate: 48.0,
            matcher: SkimMatcherV2::default(),
            clipboard: ClipboardHistory::new(),
            hwnd,
            hotkey_label,
            focus_requested,
            reset_search_requested,
            open_clipboard_requested,
            focus_search: true,
            scroll_to_selection: false,
            last_shown: Instant::now(),
            autostart_enabled: autostart::is_enabled(),
            status_toast: None,
            update_status,
            pending_toast,
        };

        app.start_update_check(&cc.egui_ctx, false);
        app
    }

    fn start_update_check(&self, ctx: &egui::Context, notify_up_to_date: bool) {
        if let Ok(mut st) = self.update_status.lock() {
            if matches!(*st, UpdateStatus::Checking | UpdateStatus::Downloading(_)) {
                return;
            }
            *st = UpdateStatus::Checking;
        }

        let status_arc = Arc::clone(&self.update_status);
        let toast_arc = Arc::clone(&self.pending_toast);
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let result = check_latest_release();
            let (next_status, toast) = match result {
                Ok(Some(info)) => {
                    let msg = format!("Update available: v{}", info.version);
                    (UpdateStatus::Available(info), Some(msg))
                }
                Ok(None) => (
                    UpdateStatus::UpToDate,
                    notify_up_to_date
                        .then(|| format!("Rustseek v{CURRENT_VERSION} is up to date")),
                ),
                Err(err) => (
                    UpdateStatus::Error(err.clone()),
                    notify_up_to_date.then_some(err),
                ),
            };

            if let Ok(mut st) = status_arc.lock() {
                *st = next_status;
            }
            if let Some(msg) = toast {
                if let Ok(mut t) = toast_arc.lock() {
                    *t = Some(msg);
                }
            }
            ctx_clone.request_repaint();
        });
    }

    fn toggle_autostart(&mut self) {
        match autostart::toggle() {
            Ok(enabled) => {
                self.autostart_enabled = enabled;
                self.set_toast(if enabled {
                    "Start with Windows enabled"
                } else {
                    "Start with Windows disabled"
                });
            }
            Err(e) => self.set_toast(e),
        }
    }

    fn trigger_update_action(&mut self, ctx: &egui::Context) {
        let status = self
            .update_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(UpdateStatus::Idle);
        match status {
            UpdateStatus::Available(info) => {
                if info.installer_url.is_some() {
                    self.set_toast(format!("Downloading Rustseek v{}...", info.version));
                    self.start_update_install(ctx, info);
                } else if let Err(e) = open_settings_uri(&info.html_url) {
                    self.set_toast(e);
                } else {
                    self.hide_window(ctx);
                }
            }
            UpdateStatus::Checking | UpdateStatus::Downloading(_) => {
                self.set_toast("Update check already in progress...");
            }
            UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Error(_) => {
                self.set_toast("Checking GitHub Releases...");
                self.start_update_check(ctx, true);
            }
        }
    }

    fn start_update_install(&self, ctx: &egui::Context, info: ReleaseInfo) {
        if let Ok(mut st) = self.update_status.lock() {
            *st = UpdateStatus::Downloading(info.version.clone());
        }

        let status_arc = Arc::clone(&self.update_status);
        let toast_arc = Arc::clone(&self.pending_toast);
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            match download_and_launch_installer(&info) {
                Ok(()) => {
                    std::process::exit(0);
                }
                Err(err) => {
                    if let Ok(mut st) = status_arc.lock() {
                        *st = UpdateStatus::Error(err.clone());
                    }
                    if let Ok(mut t) = toast_arc.lock() {
                        *t = Some(err);
                    }
                    ctx_clone.request_repaint();
                }
            }
        });
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        self.query.clear();
        self.mode = Mode::Search;
        self.selected_index = 0;
        self.scroll_to_selection = true;
        self.clipboard_textures.clear();
        self.results_dirty = true;
        #[cfg(target_os = "windows")]
        if let Some(h) = self.hwnd {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::ShowWindowAsync(
                    h as windows_sys::Win32::Foundation::HWND,
                    windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE,
                );
            }
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn build_search_results(&self) -> Vec<SearchResult> {
        let q = self.query.trim();
        let q_compact: String = q
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        let mut results = Vec::new();

        if let Some(calc_result) = evaluate_if_math(q) {
            results.push(SearchResult {
                title: format!("= {calc_result}"),
                subtitle: format!("Copy result of \"{q}\" to clipboard"),
                badge: "Calculator".into(),
                section: "",
                score: i64::MAX,
                kind: ResultKind::Calculator {
                    result: calc_result,
                },
            });
        }

        for app in &self.apps {
            if self.store.is_hidden(&app.path) {
                continue;
            }
            let (total_usage, query_usage) = self.store.usage_for_key(&app.store_key, q);
            let base_score = if q.is_empty() {
                Some(0)
            } else {
                fuzzy_match_precomputed(&self.matcher, &app.name, &app.acronym_lower, q, &q_compact)
            };
            if let Some(base) = base_score {
                let is_running = self.running_apps.is_app_running(app);
                let badge = if total_usage > 0 {
                    format!("{} · {}x", app.category, total_usage)
                } else {
                    app.category.clone()
                };
                let (section, score) = if q.is_empty() {
                    if is_running {
                        ("Running", 2_000_000 + total_usage as i64)
                    } else if total_usage > 0 {
                        ("Most Used", 1_000_000 + total_usage as i64)
                    } else {
                        ("A–Z", 0)
                    }
                } else {
                    (
                        "",
                        score_with_usage_and_running(base, total_usage, query_usage, is_running),
                    )
                };
                results.push(SearchResult {
                    title: app.name.clone(),
                    subtitle: app.subtitle.clone(),
                    badge,
                    section,
                    score,
                    kind: ResultKind::App {
                        path: app.path.clone(),
                        target: app.target.clone(),
                    },
                });
            }
        }

        for cmd in BUILTIN_COMMANDS {
            let key = AppStore::key_for_builtin(cmd.id);
            let (total_usage, query_usage) = self.store.usage_for_key(&key, q);
            // Title matches rank normally. Subtitle-only matches must be a real substring
            // (not a loose fuzzy subsequence), get no usage boost, and rank below title matches.
            let title_score = if q.is_empty() {
                None
            } else {
                fuzzy_match_with_acronym(&self.matcher, cmd.title, q)
            };
            let subtitle_only = q.is_empty()
                || (title_score.is_none()
                    && cmd
                        .subtitle
                        .to_lowercase()
                        .contains(&q.to_lowercase()));
            let base_score = if q.is_empty() {
                Some(0)
            } else if title_score.is_some() {
                title_score
            } else if subtitle_only {
                Some(1)
            } else {
                None
            };
            if let Some(base) = base_score {
                let (section, score) = if q.is_empty() {
                    if total_usage > 0 {
                        ("Most Used", 1_000_000 + total_usage as i64)
                    } else {
                        ("A–Z", 0)
                    }
                } else if title_score.is_none() {
                    ("", base)
                } else {
                    ("", score_with_usage(base, total_usage, query_usage))
                };
                let (subtitle, badge) = if cmd.id == "start_with_windows" {
                    let state = if self.autostart_enabled {
                        "Enabled"
                    } else {
                        "Disabled"
                    };
                    (
                        format!("{} · Currently {state}", cmd.subtitle),
                        cmd.badge.to_string(),
                    )
                } else if cmd.id == "check_updates" {
                    let status = self
                        .update_status
                        .lock()
                        .map(|s| s.clone())
                        .unwrap_or(UpdateStatus::Idle);
                    match status {
                        UpdateStatus::Idle => (
                            format!("v{CURRENT_VERSION} · Check GitHub Releases for updates"),
                            "Update".to_string(),
                        ),
                        UpdateStatus::Checking => (
                            format!("v{CURRENT_VERSION} · Checking GitHub Releases..."),
                            "Checking".to_string(),
                        ),
                        UpdateStatus::UpToDate => (
                            format!("v{CURRENT_VERSION} · You're on the latest version"),
                            "Up to date".to_string(),
                        ),
                        UpdateStatus::Available(info) => (
                            format!(
                                "Update available: v{} · Press Enter to download & install",
                                info.version
                            ),
                            format!("v{}", info.version),
                        ),
                        UpdateStatus::Downloading(ver) => (
                            format!("Downloading Rustseek v{ver} installer..."),
                            "Updating".to_string(),
                        ),
                        UpdateStatus::Error(err) => (
                            format!("v{CURRENT_VERSION} · {err} (Enter to retry)"),
                            "Retry".to_string(),
                        ),
                    }
                } else {
                    (cmd.subtitle.to_string(), cmd.badge.to_string())
                };
                results.push(SearchResult {
                    title: cmd.title.to_string(),
                    subtitle,
                    badge,
                    section,
                    score,
                    kind: ResultKind::Builtin { id: cmd.id },
                });
            }
        }

        results.sort_by(|a, b| {
            b.score.cmp(&a.score).then_with(|| {
                a.title
                    .bytes()
                    .map(|c| c.to_ascii_lowercase())
                    .cmp(b.title.bytes().map(|c| c.to_ascii_lowercase()))
            })
        });
        if !q.is_empty() {
            results.truncate(40);
        }
        results
    }

    fn build_clipboard_results(&self) -> Vec<ClipboardEntry> {
        let q = self.query.trim();
        self.clipboard
            .items
            .iter()
            .filter(|item| match item {
                ClipboardEntry::Text(t) => {
                    q.is_empty() || self.matcher.fuzzy_match(t, q).is_some()
                }
                ClipboardEntry::Image { width, height, .. } => {
                    if q.is_empty() {
                        true
                    } else {
                        let label = format!("Image {width}x{height}");
                        self.matcher.fuzzy_match(&label, q).is_some()
                    }
                }
            })
            .cloned()
            .collect()
    }

    fn clipboard_image_texture(
        &mut self,
        ctx: &egui::Context,
        width: usize,
        height: usize,
        fingerprint: u64,
    ) -> Option<TextureHandle> {
        if let Some(texture) = self.clipboard_textures.get(&fingerprint) {
            return Some(texture.clone());
        }
        let bytes = ClipboardHistory::load_image_bytes(width, height, fingerprint)?;
        let img = egui::ColorImage::from_rgba_unmultiplied([width, height], &bytes);
        let texture = ctx.load_texture(
            format!("cb_img:{fingerprint}"),
            img,
            egui::TextureOptions::LINEAR,
        );
        self.clipboard_textures.insert(fingerprint, texture.clone());
        Some(texture)
    }

    fn build_hidden_results(&self) -> Vec<AppEntry> {
        let q = self.query.trim();
        self.apps
            .iter()
            .filter(|app| self.store.is_hidden(&app.path))
            .filter(|app| q.is_empty() || self.matcher.fuzzy_match(&app.name, q).is_some())
            .cloned()
            .collect()
    }

    fn execute_search_result(&mut self, result: SearchResult, ctx: &egui::Context) {
        match result.kind {
            ResultKind::Calculator { result: val } => match self.clipboard.set_text(&val) {
                Ok(()) => {
                    self.set_toast(format!("Copied {val}"));
                    self.hide_window(ctx);
                }
                Err(e) => self.set_toast(e),
            },
            ResultKind::Builtin { id } => {
                let key = AppStore::key_for_builtin(id);
                self.store.record_selection(&key, &self.query);
                match id {
                    "clipboard_history" => {
                        self.mode = Mode::Clipboard;
                        self.query.clear();
                        self.selected_index = 0;
                        self.focus_search = true;
                    }
                    "hidden_apps" => {
                        self.mode = Mode::HiddenApps;
                        self.query.clear();
                        self.selected_index = 0;
                        self.focus_search = true;
                    }
                    "reload_apps" => {
                        let _ = self.refresh_tx.send(());
                        self.apps = discover_apps();
                        self.set_toast(format!("Indexed {} apps", self.apps.len()));
                    }
                    "start_with_windows" => self.toggle_autostart(),
                    "toggle_theme" => {
                        let dark = self.store.toggle_dark_mode();
                        configure_theme_style(ctx, dark);
                        self.set_toast(if dark { "Dark mode" } else { "Light mode" });
                    }
                    "keyboard_shortcuts" => {
                        self.mode = Mode::Shortcuts;
                        self.query.clear();
                        self.selected_index = 0;
                        self.focus_search = true;
                    }
                    "check_updates" => {
                        self.trigger_update_action(ctx);
                    }
                    "display_off" => {
                        self.hide_window(ctx);
                        if let Err(e) = turn_off_display() {
                            self.set_toast(e);
                        }
                    }
                    "power_shutdown" | "power_restart" | "power_cancel" => {
                        let (flag, msg) = match id {
                            "power_shutdown" => ("/s", "Shutting down in 10s - run Cancel Shutdown to abort"),
                            "power_restart" => ("/r", "Restarting in 10s - run Cancel Shutdown to abort"),
                            _ => ("/a", "Cancelled pending shutdown / restart"),
                        };
                        match power_action(flag) {
                            Ok(()) => self.set_toast(msg),
                            Err(e) => self.set_toast(e),
                        }
                    }
                    other => {
                        if let Some(cmd) = BUILTIN_COMMANDS.iter().find(|c| c.id == other) {
                            if let Some(uri) = cmd.settings_uri {
                                if let Err(e) = open_settings_uri(uri) {
                                    self.set_toast(e);
                                } else {
                                    self.hide_window(ctx);
                                }
                            }
                        }
                    }
                }
            }
            ResultKind::App { path, target } => {
                let key = AppStore::key_for_path(&path);
                let query_snapshot = self.query.clone();
                let focused = try_focus_running_app(target.as_ref(), &path);
                self.hide_window(ctx);
                self.store.record_selection(&key, &query_snapshot);
                if !focused {
                    let toast_arc = Arc::clone(&self.pending_toast);
                    let ctx_clone = ctx.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = launch_path(&path) {
                            if let Ok(mut t) = toast_arc.lock() {
                                *t = Some(e);
                            }
                            ctx_clone.request_repaint();
                        }
                    });
                }
            }
        }
    }

    fn hide_app_entry(&mut self, path: &std::path::Path, name: &str) {
        self.store.hide_app(path);
        self.results_dirty = true;
        self.set_toast(format!("Hid \"{name}\" from search"));
    }

    /// Reads keyboard input without calling any `ctx.send_viewport_cmd` inside `ctx.input`,
    /// avoiding re-entrant context lock deadlocks on Escape.
    fn read_keyboard_action(&mut self, ctx: &egui::Context, item_count: usize) -> KeyboardAction {
        let mut action = KeyboardAction::None;

        ctx.input(|i| {
            if i.key_pressed(Key::Escape) {
                action = KeyboardAction::Escape;
                return;
            }

            if i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::H) {
                action = KeyboardAction::HideSelected;
                return;
            }

            if i.modifiers.ctrl && i.key_pressed(Key::H) {
                action = KeyboardAction::ToggleClipboard;
                return;
            }

            if item_count > 0 {
                let down = i.key_pressed(Key::ArrowDown)
                    || (i.modifiers.ctrl && i.key_pressed(Key::N))
                    || (i.modifiers.alt && i.key_pressed(Key::K));
                let up = i.key_pressed(Key::ArrowUp)
                    || (i.modifiers.ctrl && i.key_pressed(Key::P))
                    || (i.modifiers.alt && i.key_pressed(Key::J));

                if down {
                    self.selected_index = (self.selected_index + 1) % item_count;
                    self.scroll_to_selection = true;
                }
                if up {
                    self.selected_index = if self.selected_index == 0 {
                        item_count - 1
                    } else {
                        self.selected_index - 1
                    };
                    self.scroll_to_selection = true;
                }
                if i.key_pressed(Key::Enter) {
                    action = KeyboardAction::Enter;
                }

                if i.modifiers.ctrl {
                    let num_keys = [
                        Key::Num1,
                        Key::Num2,
                        Key::Num3,
                        Key::Num4,
                        Key::Num5,
                        Key::Num6,
                        Key::Num7,
                        Key::Num8,
                        Key::Num9,
                    ];
                    for (idx, key) in num_keys.into_iter().enumerate() {
                        if idx < item_count && i.key_pressed(key) {
                            self.selected_index = idx;
                            action = KeyboardAction::Enter;
                            break;
                        }
                    }
                }
            }
        });

        action
    }
}

impl eframe::App for RaycastApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        ThemePalette::from_dark(self.store.dark_mode)
            .surface
            .to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.icons.poll_loaded(&ctx);

        if self.apps_updated.swap(false, Ordering::SeqCst) {
            if let Ok(mut guard) = self.shared_apps.lock() {
                std::mem::swap(&mut self.apps, &mut *guard);
                self.results_dirty = true;
            }
            self.icons
                .prewarm(self.apps.iter().take(24).map(|a| a.path.clone()));
        }
        if self.running_apps_updated.swap(false, Ordering::SeqCst) {
            if let Ok(guard) = self.shared_running_apps.lock() {
                self.running_apps = guard.clone();
                self.results_dirty = true;
            }
        }

        let mut just_opened = false;
        if self.open_clipboard_requested.swap(false, Ordering::SeqCst) {
            self.focus_requested.swap(false, Ordering::SeqCst);
            self.mode = Mode::Clipboard;
            self.query.clear();
            self.selected_index = 0;
            self.scroll_to_selection = true;
            self.focus_search = true;
            self.last_shown = Instant::now();
            just_opened = true;
        } else if self.focus_requested.swap(false, Ordering::SeqCst) {
            if self.reset_search_requested.swap(false, Ordering::SeqCst) {
                self.mode = Mode::Search;
                self.query.clear();
                self.selected_index = 0;
                self.results_dirty = true;
            }
            self.focus_search = true;
            self.selected_index = 0;
            self.scroll_to_selection = true;
            self.last_shown = Instant::now();
            just_opened = true;
        }

        if just_opened {
            if !is_win32_foreground(self.hwnd) {
                ensure_visible_and_focused_win32(self.hwnd);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // Poll clipboard (fast no-op when GetClipboardSequenceNumber() is unchanged).
        self.clipboard.poll();

        // Auto-hide when clicking outside or focusing another window (after a short grace period
        // so opening the window has time to acquire foreground focus). Paint this frame so the
        // swapchain retains the clean reset UI instead of a blank clear_color frame.
        if !just_opened
            && is_win32_visible(self.hwnd)
            && self.last_shown.elapsed() > Duration::from_millis(250)
            && !is_win32_foreground(self.hwnd)
        {
            self.hide_window(&ctx);
        }

        // Clear expired toast and surface any background toast
        let pending_msg = self.pending_toast.lock().ok().and_then(|mut g| g.take());
        if let Some(msg) = pending_msg {
            self.set_toast(msg);
            self.results_dirty = true;
        }
        if let Some((_, at)) = &self.status_toast {
            if at.elapsed() > Duration::from_secs(2) {
                self.status_toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        if self.mode == Mode::Search && self.results_dirty {
            self.cached_search_results = self.build_search_results();
            self.results_dirty = false;
        }
        let clipboard_results = if self.mode == Mode::Clipboard {
            self.build_clipboard_results()
        } else {
            Vec::new()
        };
        let hidden_results = if self.mode == Mode::HiddenApps {
            self.build_hidden_results()
        } else {
            Vec::new()
        };
        let shortcut_results: Vec<(&str, &str)> = if self.mode == Mode::Shortcuts {
            let q = self.query.trim();
            APP_SHORTCUTS
                .iter()
                .copied()
                .filter(|(keys, desc)| {
                    q.is_empty()
                        || self.matcher.fuzzy_match(keys, q).is_some()
                        || self.matcher.fuzzy_match(desc, q).is_some()
                })
                .collect()
        } else {
            Vec::new()
        };

        let item_count = match self.mode {
            Mode::Search => self.cached_search_results.len(),
            Mode::Clipboard => clipboard_results.len(),
            Mode::HiddenApps => hidden_results.len(),
            Mode::Shortcuts => shortcut_results.len(),
        };
        if item_count > 0 && self.selected_index >= item_count {
            self.selected_index = item_count - 1;
        }

        match self.read_keyboard_action(&ctx, item_count) {
            KeyboardAction::Escape => {
                if matches!(self.mode, Mode::HiddenApps | Mode::Shortcuts) {
                    self.mode = Mode::Search;
                    self.query.clear();
                    self.selected_index = 0;
                    self.focus_search = true;
                    self.results_dirty = true;
                } else {
                    self.hide_window(&ctx);
                }
            }
            KeyboardAction::ToggleClipboard => {
                if self.mode == Mode::Clipboard {
                    self.clipboard_textures.clear();
                }
                self.mode = match self.mode {
                    Mode::Clipboard => Mode::Search,
                    _ => Mode::Clipboard,
                };
                self.query.clear();
                self.selected_index = 0;
                self.focus_search = true;
                self.results_dirty = true;
            }
            KeyboardAction::HideSelected => match self.mode {
                Mode::Search => {
                    if let Some(SearchResult {
                        title,
                        kind: ResultKind::App { path, .. },
                        ..
                    }) = self.cached_search_results.get(self.selected_index).cloned()
                    {
                        self.hide_app_entry(&path, &title);
                    }
                }
                Mode::HiddenApps => {
                    if let Some(app) = hidden_results.get(self.selected_index) {
                        self.store.unhide_app(&app.path);
                        self.results_dirty = true;
                        self.set_toast(format!("Restored \"{}\"", app.name));
                    }
                }
                Mode::Shortcuts | Mode::Clipboard => {}
            },
            KeyboardAction::Enter => match self.mode {
                Mode::Search => {
                    if let Some(selected) =
                        self.cached_search_results.get(self.selected_index).cloned()
                    {
                        self.execute_search_result(selected, &ctx);
                        self.results_dirty = true;
                    }
                }
                Mode::Clipboard => {
                    if let Some(entry) = clipboard_results.get(self.selected_index) {
                        match self.clipboard.set_entry(entry) {
                            Ok(()) => {
                                self.hide_window(&ctx);
                                paste_ctrl_v();
                            }
                            Err(e) => self.set_toast(e),
                        }
                    }
                }
                Mode::HiddenApps => {
                    if let Some(app) = hidden_results.get(self.selected_index) {
                        self.store.unhide_app(&app.path);
                        self.set_toast(format!("Restored \"{}\"", app.name));
                    }
                }
                Mode::Shortcuts => {}
            },
            KeyboardAction::None => {}
        }

        let palette = ThemePalette::from_dark(self.store.dark_mode);
        let ctrl_held = ctx.input(|i| i.modifiers.ctrl);

        let panel_frame = egui::Frame::new()
            .fill(palette.surface)
            .stroke(Stroke::new(1.0, palette.border))
            .corner_radius(CornerRadius::ZERO)
            .inner_margin(egui::Margin::same(14));

        egui::CentralPanel::default()
            .frame(panel_frame)
            .show(ui, |ui| {
                // Top search bar (Material 3 surface container)
                egui::Frame::new()
                    .fill(palette.surface_container)
                    .corner_radius(CornerRadius::same(24))
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (prompt_label, pill_bg, pill_fg) = match self.mode {
                                Mode::Search => (
                                    "Search",
                                    palette.pill_blue_bg,
                                    palette.pill_blue_fg,
                                ),
                                Mode::Clipboard => (
                                    "Clipboard",
                                    palette.pill_green_bg,
                                    palette.pill_green_fg,
                                ),
                                Mode::HiddenApps => (
                                    "Hidden",
                                    palette.pill_red_bg,
                                    palette.pill_red_fg,
                                ),
                                Mode::Shortcuts => (
                                    "Shortcuts",
                                    palette.pill_yellow_bg,
                                    palette.pill_yellow_fg,
                                ),
                            };
                            egui::Frame::new()
                                .fill(pill_bg)
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(egui::Margin::symmetric(9, 3))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(prompt_label)
                                            .size(11.5)
                                            .strong()
                                            .color(pill_fg),
                                    );
                                });
                            ui.add_space(6.0);

                            let hint = match self.mode {
                                Mode::Search => "Search apps, Windows Settings, or math (24 * 12)...",
                                Mode::Clipboard => "Filter clipboard text & images...",
                                Mode::HiddenApps => "Filter hidden apps (Enter to restore)...",
                                Mode::Shortcuts => "Filter keyboard shortcuts...",
                            };

                            let edit = egui::TextEdit::singleline(&mut self.query)
                                .hint_text(hint)
                                .font(egui::FontId::proportional(16.5))
                                .frame(egui::Frame::NONE)
                                .text_color(palette.text_primary)
                                .desired_width(ui.available_width() - 62.0);

                            let response = ui.add(edit);
                            if response.changed() {
                                self.selected_index = 0;
                                self.results_dirty = true;
                            }
                            if self.focus_search {
                                response.request_focus();
                                self.focus_search = false;
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                egui::Frame::new()
                                    .fill(palette.surface)
                                    .stroke(Stroke::new(1.0, palette.border))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(7, 2))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(self.hotkey_label)
                                                .size(10.5)
                                                .color(palette.text_secondary),
                                        );
                                    });
                            });
                        });
                    });

                ui.add_space(10.0);

                // Results list (fixed height so footer never jumps or flickers)
                let selected_clipboard_image = if self.mode == Mode::Clipboard {
                    match clipboard_results.get(self.selected_index) {
                        Some(ClipboardEntry::Image {
                            width,
                            height,
                            fingerprint,
                        }) => self
                            .clipboard_image_texture(&ctx, *width, *height, *fingerprint)
                            .map(|texture| (*width, *height, texture)),
                        _ => None,
                    }
                } else {
                    None
                };
                let list_height = (ui.available_height() - 30.0).max(100.0);
                let scroll_now = self.scroll_to_selection;
                self.scroll_to_selection = false;
                let total_w = ui.available_width();
                ui.allocate_ui(Vec2::new(total_w, list_height), |ui| {
                    let mut render_list = |ui: &mut egui::Ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .max_height(list_height)
                            .show(ui, |ui| match self.mode {
                        Mode::Search => {
                            if self.cached_search_results.is_empty() {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("No matching apps")
                                            .color(palette.text_secondary),
                                    );
                                });
                            } else {
                                let mut last_section = "";
                                let mut clicked_item: Option<SearchResult> = None;
                                let mut hide_item: Option<(PathBuf, String)> = None;
                                let row_w = ui.available_width();
                                let cull_rect = ui.clip_rect().expand(120.0);

                                for (idx, item) in self.cached_search_results.iter().enumerate() {
                                    if !item.section.is_empty() && item.section != last_section {
                                        if !last_section.is_empty() {
                                            ui.add_space(6.0);
                                        }
                                        ui.label(
                                            RichText::new(item.section)
                                                .size(11.0)
                                                .strong()
                                                .color(palette.text_secondary),
                                        );
                                        last_section = item.section;
                                    }
                                    let is_selected = idx == self.selected_index;
                                    let est_rect = egui::Rect::from_min_size(
                                        ui.cursor().min,
                                        Vec2::new(row_w, self.row_height_estimate),
                                    );
                                    let must_render = (is_selected && scroll_now)
                                        || cull_rect.intersects(est_rect);
                                    if !must_render {
                                        ui.allocate_exact_size(
                                            Vec2::new(row_w, self.row_height_estimate),
                                            egui::Sense::hover(),
                                        );
                                        continue;
                                    }

                                    let is_app = matches!(item.kind, ResultKind::App { .. });
                                    let icon = match &item.kind {
                                        ResultKind::App { path, .. } => self
                                            .icons
                                            .get_or_load(&ctx, path)
                                            .map(RowIcon::Texture)
                                            .unwrap_or(RowIcon::Glyph {
                                                text: "A",
                                                bg: palette.pill_neutral_bg,
                                                fg: palette.pill_neutral_fg,
                                            }),
                                        ResultKind::Calculator { .. } => RowIcon::Glyph {
                                            text: "=",
                                            bg: palette.pill_yellow_bg,
                                            fg: palette.pill_yellow_fg,
                                        },
                                        ResultKind::Builtin { id } => match *id {
                                            "clipboard_history" => RowIcon::Glyph {
                                                text: "CB",
                                                bg: palette.pill_blue_bg,
                                                fg: palette.pill_blue_fg,
                                            },
                                            "hidden_apps" => RowIcon::Glyph {
                                                text: "H",
                                                bg: palette.pill_red_bg,
                                                fg: palette.pill_red_fg,
                                            },
                                            "reload_apps" => RowIcon::Glyph {
                                                text: "R",
                                                bg: palette.pill_green_bg,
                                                fg: palette.pill_green_fg,
                                            },
                                            "keyboard_shortcuts" => RowIcon::Glyph {
                                                text: "?",
                                                bg: palette.pill_yellow_bg,
                                                fg: palette.pill_yellow_fg,
                                            },
                                            "toggle_theme" => RowIcon::Glyph {
                                                text: "T",
                                                bg: palette.pill_neutral_bg,
                                                fg: palette.pill_neutral_fg,
                                            },
                                            "check_updates" => RowIcon::Glyph {
                                                text: "U",
                                                bg: palette.pill_blue_bg,
                                                fg: palette.pill_blue_fg,
                                            },
                                            _ => self
                                                .builtin_icon_paths
                                                .get(id)
                                                .and_then(|p| self.icons.get_or_load(&ctx, p))
                                                .map(RowIcon::Texture)
                                                .unwrap_or(RowIcon::Glyph {
                                                    text: "S",
                                                    bg: Color32::from_rgb(232, 240, 254),
                                                    fg: Color32::from_rgb(26, 115, 232),
                                                }),
                                        },
                                    };
                                    let quick_num = if ctrl_held && idx < 9 {
                                        Some(idx + 1)
                                    } else {
                                        None
                                    };
                                    let (clicked, hide_clicked, row_h) = render_result_row(
                                        ui,
                                        &palette,
                                        icon,
                                        &item.title,
                                        &item.subtitle,
                                        &item.badge,
                                        is_selected,
                                        is_selected && scroll_now,
                                        quick_num,
                                        is_app,
                                        "Hide",
                                    );
                                    if row_h > 10.0 {
                                        self.row_height_estimate = row_h;
                                    }
                                    if hide_clicked {
                                        if let ResultKind::App { path, .. } = &item.kind {
                                            hide_item = Some((path.clone(), item.title.clone()));
                                        }
                                    } else if clicked {
                                        clicked_item = Some(item.clone());
                                    }
                                }
                                if let Some((path, title)) = hide_item {
                                    self.hide_app_entry(&path, &title);
                                } else if let Some(item) = clicked_item {
                                    self.execute_search_result(item, &ctx);
                                    self.results_dirty = true;
                                }
                            }
                        }
                        Mode::Clipboard => {
                            if clipboard_results.is_empty() {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("Clipboard history is empty")
                                            .color(Color32::from_rgb(113, 113, 122)),
                                    );
                                });
                            } else {
                                for (idx, entry) in clipboard_results.iter().enumerate() {
                                    let is_selected = idx == self.selected_index;
                                    let (icon, preview, subtitle) = match entry {
                                        ClipboardEntry::Text(text) => {
                                            let preview = text
                                                .lines()
                                                .map(str::trim)
                                                .find(|l| !l.is_empty())
                                                .unwrap_or("")
                                                .chars()
                                                .take(72)
                                                .collect::<String>();
                                            let subtitle = format!("{} chars", text.chars().count());
                                            (
                                                RowIcon::Glyph {
                                                    text: "CB",
                                                    bg: Color32::from_rgb(219, 234, 254),
                                                    fg: Color32::from_rgb(37, 99, 235),
                                                },
                                                preview,
                                                subtitle,
                                            )
                                        }
                                        ClipboardEntry::Image {
                                            width,
                                            height,
                                            fingerprint,
                                        } => {
                                            match self.clipboard_image_texture(
                                                &ctx, *width, *height, *fingerprint,
                                            ) {
                                                Some(tex) => (
                                                    RowIcon::Texture(tex),
                                                    format!("Image ({width} x {height})"),
                                                    "Copied image".to_string(),
                                                ),
                                                None => (
                                                    RowIcon::Glyph {
                                                        text: "IMG",
                                                        bg: Color32::from_rgb(230, 244, 234),
                                                        fg: Color32::from_rgb(19, 115, 51),
                                                    },
                                                    format!("Image ({width} x {height})"),
                                                    "Image unavailable".to_string(),
                                                ),
                                            }
                                        }
                                    };
                                    let quick_num = if ctrl_held && idx < 9 {
                                        Some(idx + 1)
                                    } else {
                                        None
                                    };
                                    let (clicked, _, _) = render_result_row(
                                        ui,
                                        &palette,
                                        icon,
                                        &preview,
                                        &subtitle,
                                        "Copy",
                                        is_selected,
                                        is_selected && scroll_now,
                                        quick_num,
                                        false,
                                        "",
                                    );
                                    if clicked && self.clipboard.set_entry(entry).is_ok() {
                                        self.hide_window(&ctx);
                                        paste_ctrl_v();
                                    }
                                }
                            }
                        }
                        Mode::HiddenApps => {
                            if hidden_results.is_empty() {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("No hidden apps")
                                            .color(Color32::from_rgb(113, 113, 122)),
                                    );
                                });
                            } else {
                                for (idx, app) in hidden_results.iter().enumerate() {
                                    let is_selected = idx == self.selected_index;
                                    let icon = self
                                        .icons
                                        .get_or_load(&ctx, &app.path)
                                        .map(RowIcon::Texture)
                                        .unwrap_or(RowIcon::Glyph {
                                            text: "H",
                                            bg: Color32::from_rgb(243, 232, 255),
                                            fg: Color32::from_rgb(126, 34, 206),
                                        });
                                    let quick_num = if ctrl_held && idx < 9 {
                                        Some(idx + 1)
                                    } else {
                                        None
                                    };
                                    let (clicked, _, _) = render_result_row(
                                        ui,
                                        &palette,
                                        icon,
                                        &app.name,
                                        &app.path.display().to_string(),
                                        "Restore",
                                        is_selected,
                                        is_selected && scroll_now,
                                        quick_num,
                                        false,
                                        "",
                                    );
                                    if clicked {
                                        self.store.unhide_app(&app.path);
                                        self.results_dirty = true;
                                        self.set_toast(format!("Restored \"{}\"", app.name));
                                    }
                                }
                            }
                        }
                        Mode::Shortcuts => {
                            if shortcut_results.is_empty() {
                                ui.add_space(24.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new("No matching shortcuts")
                                            .color(Color32::from_rgb(95, 99, 104)),
                                    );
                                });
                            } else {
                                for (idx, (keys, desc)) in shortcut_results.iter().enumerate() {
                                    let is_selected = idx == self.selected_index;
                                    let quick_num = if ctrl_held && idx < 9 {
                                        Some(idx + 1)
                                    } else {
                                        None
                                    };
                                    let _ = render_result_row(
                                        ui,
                                        &palette,
                                        RowIcon::Glyph {
                                            text: "K",
                                            bg: palette.pill_yellow_bg,
                                            fg: palette.pill_yellow_fg,
                                        },
                                        keys,
                                        desc,
                                        "",
                                        is_selected,
                                        is_selected && scroll_now,
                                        quick_num,
                                        false,
                                        "",
                                    );
                                }
                            }
                        }
                            });
                    };

                    if let Some((w, h, tex)) = selected_clipboard_image {
                        let list_w = (total_w * 0.52).floor();
                        let preview_w = (total_w - list_w - 10.0).max(120.0);
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui(Vec2::new(list_w, list_height), |ui| {
                                ui.vertical(|ui| {
                                    render_list(ui);
                                });
                            });
                            ui.add_space(10.0);
                            ui.allocate_ui(Vec2::new(preview_w, list_height), |ui| {
                                egui::Frame::new()
                                    .fill(palette.preview_bg)
                                    .stroke(Stroke::new(1.0, palette.border))
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(egui::Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_min_size(Vec2::new(
                                            preview_w - 22.0,
                                            list_height - 22.0,
                                        ));
                                        ui.vertical_centered(|ui| {
                                            let max_w = (preview_w - 28.0).max(60.0);
                                            let max_h = (list_height - 54.0).max(60.0);
                                            let aspect = w as f32 / h.max(1) as f32;
                                            let mut draw_w = max_w;
                                            let mut draw_h = draw_w / aspect;
                                            if draw_h > max_h {
                                                draw_h = max_h;
                                                draw_w = draw_h * aspect;
                                            }
                                            ui.add_space(((max_h - draw_h) * 0.5).max(0.0));
                                            ui.image((tex.id(), Vec2::new(draw_w, draw_h)));
                                            ui.add_space(6.0);
                                            ui.label(
                                                RichText::new(format!("{w} × {h}"))
                                                    .size(11.0)
                                                    .color(palette.text_secondary),
                                            );
                                        });
                                    });
                            });
                        });
                    } else {
                        render_list(ui);
                    }
                });

                // Footer bar
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if let Some((msg, _)) = &self.status_toast {
                        ui.label(
                            RichText::new(msg)
                                .size(11.5)
                                .strong()
                                .color(palette.pill_green_fg),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let hidden_count = self
                            .apps
                            .iter()
                            .filter(|a| self.store.is_hidden(&a.path))
                            .count();
                        let visible_count = self.apps.len().saturating_sub(hidden_count);
                        ui.label(
                            RichText::new(format!("{visible_count} apps"))
                                .size(11.5)
                                .color(palette.text_secondary),
                        );
                        if hidden_count > 0 {
                            let label = if self.mode == Mode::HiddenApps {
                                "Back".to_string()
                            } else {
                                format!("Hidden ({hidden_count})")
                            };
                            if footer_pill(
                                ui,
                                &label,
                                palette.pill_blue_bg,
                                palette.pill_blue_fg,
                                None,
                            ) {
                                self.mode = if self.mode == Mode::HiddenApps {
                                    Mode::Search
                                } else {
                                    Mode::HiddenApps
                                };
                                self.query.clear();
                                self.selected_index = 0;
                                self.focus_search = true;
                            }
                        }

                        let update_status = self
                            .update_status
                            .lock()
                            .map(|s| s.clone())
                            .unwrap_or(UpdateStatus::Idle);
                        let (upd_label, upd_bg, upd_fg) = match &update_status {
                            UpdateStatus::Available(info) => (
                                format!("Update v{}", info.version),
                                palette.pill_green_bg,
                                palette.pill_green_fg,
                            ),
                            UpdateStatus::Downloading(ver) => (
                                format!("Updating v{ver}..."),
                                palette.pill_blue_bg,
                                palette.pill_blue_fg,
                            ),
                            UpdateStatus::Checking => (
                                "Checking...".to_string(),
                                palette.pill_neutral_bg,
                                palette.pill_neutral_fg,
                            ),
                            UpdateStatus::Error(_) => (
                                "Update (Retry)".to_string(),
                                palette.pill_red_bg,
                                palette.pill_red_fg,
                            ),
                            UpdateStatus::Idle | UpdateStatus::UpToDate => (
                                "Update".to_string(),
                                palette.pill_neutral_bg,
                                palette.pill_neutral_fg,
                            ),
                        };
                        if footer_pill(ui, &upd_label, upd_bg, upd_fg, Some("Check for updates")) {
                            self.trigger_update_action(&ctx);
                        }

                        let (auto_label, auto_bg, auto_fg) = if self.autostart_enabled {
                            (
                                "Autostart: On",
                                palette.pill_green_bg,
                                palette.pill_green_fg,
                            )
                        } else {
                            (
                                "Autostart: Off",
                                palette.pill_neutral_bg,
                                palette.pill_neutral_fg,
                            )
                        };
                        if footer_pill(
                            ui,
                            auto_label,
                            auto_bg,
                            auto_fg,
                            Some("Toggle Start with Windows"),
                        ) {
                            self.toggle_autostart();
                        }

                        let theme_label = if self.store.dark_mode {
                            "Dark"
                        } else {
                            "Light"
                        };
                        if footer_pill(
                            ui,
                            theme_label,
                            palette.pill_neutral_bg,
                            palette.pill_neutral_fg,
                            Some("Toggle Dark / Light mode"),
                        ) {
                            let dark = self.store.toggle_dark_mode();
                            configure_theme_style(&ctx, dark);
                        }

                        let (sc_label, sc_bg, sc_fg) = if self.mode == Mode::Shortcuts {
                            ("Back", palette.pill_blue_bg, palette.pill_blue_fg)
                        } else {
                            (
                                "Shortcuts",
                                palette.pill_neutral_bg,
                                palette.pill_neutral_fg,
                            )
                        };
                        if footer_pill(
                            ui,
                            sc_label,
                            sc_bg,
                            sc_fg,
                            Some("View keyboard shortcuts"),
                        ) {
                            self.mode = if self.mode == Mode::Shortcuts {
                                Mode::Search
                            } else {
                                Mode::Shortcuts
                            };
                            self.query.clear();
                            self.selected_index = 0;
                            self.focus_search = true;
                        }
                    });
                });
            });
    }
}

fn footer_pill(
    ui: &mut egui::Ui,
    label: &str,
    bg: Color32,
    fg: Color32,
    tooltip: Option<&str>,
) -> bool {
    let btn = egui::Button::new(RichText::new(label).size(11.0).color(fg))
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(12));
    let mut resp = ui.add(btn);
    if let Some(tip) = tooltip {
        resp = resp.on_hover_text(tip);
    }
    resp.clicked()
}

fn render_result_row(
    ui: &mut egui::Ui,
    palette: &ThemePalette,
    icon: RowIcon,
    title: &str,
    subtitle: &str,
    _badge: &str,
    selected: bool,
    scroll_into_view: bool,
    quick_num: Option<usize>,
    show_action_button: bool,
    action_label: &str,
) -> (bool, bool, f32) {
    let approx_row_rect =
        egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 44.0));
    let is_hovered = ui.rect_contains_pointer(approx_row_rect);
    if is_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let (bg, border) = if selected {
        (palette.selected_bg, Stroke::new(1.0, palette.selected_border))
    } else if is_hovered {
        (palette.surface_container, Stroke::new(1.0, palette.border))
    } else {
        (Color32::TRANSPARENT, Stroke::NONE)
    };

    let mut action_clicked = false;

    let frame = egui::Frame::new()
        .fill(bg)
        .stroke(border)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(10, 7));

    let response = frame
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                if selected {
                    let (bar, _) =
                        ui.allocate_exact_size(Vec2::new(3.0, 28.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(bar, CornerRadius::same(2), palette.accent);
                    ui.add_space(4.0);
                }

                match icon {
                    RowIcon::Texture(tex) => {
                        ui.image((tex.id(), Vec2::splat(28.0)));
                    }
                    RowIcon::Glyph { text, bg, fg } => {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(8), bg);
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            text,
                            egui::FontId::proportional(11.5),
                            fg,
                        );
                    }
                }
                ui.add_space(8.0);

                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .size(14.0)
                                .strong()
                                .color(palette.text_primary),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(subtitle)
                                .size(11.5)
                                .color(palette.text_secondary),
                        )
                        .truncate(),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(num) = quick_num {
                        egui::Frame::new()
                            .fill(palette.pill_blue_bg)
                            .stroke(Stroke::new(1.0, palette.selected_border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("Ctrl+{num}"))
                                        .size(11.0)
                                        .strong()
                                        .color(palette.pill_blue_fg),
                                );
                            });
                    }
                    if show_action_button && (selected || is_hovered) {
                        let btn = egui::Button::new(
                            RichText::new(action_label)
                                .size(11.0)
                                .color(palette.pill_red_fg),
                        )
                        .fill(palette.pill_red_bg)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(12));
                        if ui.add(btn).clicked() {
                            action_clicked = true;
                        }
                    }
                });
            });
        })
        .response;

    if scroll_into_view {
        response.scroll_to_me(None);
    }

    let interactive = ui.interact(
        response.rect,
        ui.make_persistent_id(format!("{title}:{subtitle}")),
        egui::Sense::click(),
    );
    (interactive.clicked(), action_clicked, response.rect.height())
}

/// Matches `query` against `title` using pre-computed lowercase `acronym_lower` and `q_compact`
/// with zero heap allocations on the search hot path.
fn fuzzy_match_precomputed(
    matcher: &SkimMatcherV2,
    title: &str,
    acronym_lower: &str,
    query: &str,
    q_compact: &str,
) -> Option<i64> {
    let direct = matcher.fuzzy_match(title, query);
    let acronym_score = if !q_compact.is_empty() && acronym_lower.starts_with(q_compact) {
        Some(120 + (q_compact.len() as i64 * 20))
    } else if !q_compact.is_empty() {
        matcher.fuzzy_match(acronym_lower, q_compact)
    } else {
        None
    };

    match (direct, acronym_score) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Matches `query` against `title` using `SkimMatcherV2`, plus an acronym bonus
/// so queries like `"poe 2"` or `"poe2"` match `"Path of Exile 2"` strongly.
#[allow(dead_code)]
fn fuzzy_match_with_acronym(matcher: &SkimMatcherV2, title: &str, query: &str) -> Option<i64> {
    let acronym_lower: String = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter_map(|w| w.chars().next())
        .flat_map(|c| c.to_lowercase())
        .collect();
    let q_compact: String = query
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    fuzzy_match_precomputed(matcher, title, &acronym_lower, query, &q_compact)
}

fn configure_theme_style(ctx: &egui::Context, dark: bool) {
    let palette = ThemePalette::from_dark(dark);
    let theme = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);

    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.window_fill = palette.surface;
    visuals.panel_fill = palette.surface;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text_primary);
    visuals.selection.bg_fill = palette.accent;
    ctx.set_visuals_of(theme, visuals);

    let mut style = (*ctx.style_of(theme)).clone();
    style.spacing.item_spacing = Vec2::new(6.0, 4.0);
    ctx.set_style_of(theme, style);
}

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(handle) = cc.window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                return Some(win32.hwnd.get());
            }
        }
    }
    let _ = cc;
    None
}

fn configure_win32_window(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        let disable: i32 = 1;
        let corner_pref: i32 = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                h as HWND,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                &disable as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                h as HWND,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &corner_pref as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
        return;
    }
    let _ = hwnd;
}

fn center_win32_window(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::{HWND, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, GetWindowRect, SetWindowPos, SM_CXSCREEN, SM_CYSCREEN,
            SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        };
        let hwnd = h as HWND;
        unsafe {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(hwnd, &mut rect) != 0 {
                let win_w = rect.right - rect.left;
                let win_h = rect.bottom - rect.top;
                let screen_w = GetSystemMetrics(SM_CXSCREEN);
                let screen_h = GetSystemMetrics(SM_CYSCREEN);
                let x = (screen_w - win_w) / 2;
                let y = (screen_h - win_h) / 2;
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
        return;
    }
    let _ = hwnd;
}

fn is_win32_visible(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        unsafe {
            return IsWindowVisible(h as HWND) != 0;
        }
    }
    let _ = hwnd;
    true
}

fn ensure_visible_and_focused_win32(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
        unsafe {
            ShowWindow(h as HWND, SW_SHOW);
        }
        force_foreground_win32(Some(h));
        return;
    }
    let _ = hwnd;
}

fn is_win32_foreground(hwnd: Option<isize>) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, IsWindowVisible,
        };
        let hwnd = h as HWND;
        unsafe {
            return IsWindowVisible(hwnd) != 0 && GetForegroundWindow() == hwnd;
        }
    }
    let _ = hwnd;
    true
}

fn force_foreground_win32(hwnd: Option<isize>) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
        };
        let hwnd = h as HWND;
        unsafe {
            let fg = GetForegroundWindow();
            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.is_null() {
                GetWindowThreadProcessId(fg, std::ptr::null_mut())
            } else {
                0
            };
            let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(hwnd);
            if attached {
                AttachThreadInput(cur_tid, fg_tid, 0);
            }
        }
        return;
    }
    let _ = hwnd;
}

fn show_win32_window(hwnd: Option<isize>, ctx: &egui::Context, focus_requested: &AtomicBool) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_SHOW};
        let hwnd = h as HWND;
        focus_requested.store(true, Ordering::SeqCst);
        unsafe {
            center_win32_window(Some(h));
            ShowWindowAsync(hwnd, SW_SHOW);
        }
        ctx.request_repaint();
        force_foreground_win32(Some(h));
        return;
    }
    let _ = (hwnd, ctx, focus_requested);
}

fn toggle_win32_window(hwnd: Option<isize>, ctx: &egui::Context, focus_requested: &AtomicBool) {
    #[cfg(target_os = "windows")]
    if let Some(h) = hwnd {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsWindowVisible, ShowWindowAsync, SW_HIDE,
        };
        let hwnd = h as HWND;
        unsafe {
            if IsWindowVisible(hwnd) != 0 {
                ShowWindowAsync(hwnd, SW_HIDE);
            } else {
                show_win32_window(Some(h), ctx, focus_requested);
            }
        }
        return;
    }
    let _ = (hwnd, ctx, focus_requested);
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match_with_acronym;
    use fuzzy_matcher::skim::SkimMatcherV2;

    #[test]
    fn acronym_matches_poe_2() {
        let matcher = SkimMatcherV2::default();
        assert!(fuzzy_match_with_acronym(&matcher, "Path of Exile 2", "poe 2").is_some());
        assert!(fuzzy_match_with_acronym(&matcher, "Path of Exile 2", "poe2").is_some());
    }
}
