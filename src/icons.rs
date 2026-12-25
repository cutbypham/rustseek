use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

const MAX_CACHED_ICONS: usize = 256;

struct CachedIcon {
    texture: Option<TextureHandle>,
    mtime: Option<SystemTime>,
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

pub struct IconCache {
    textures: HashMap<PathBuf, CachedIcon>,
    order: VecDeque<PathBuf>,
    pending: HashSet<PathBuf>,
    req_tx: mpsc::Sender<PathBuf>,
    res_rx: mpsc::Receiver<(PathBuf, Option<ColorImage>, Option<SystemTime>)>,
}

impl IconCache {
    pub fn new(ctx: egui::Context) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, Option<ColorImage>, Option<SystemTime>)>();

        std::thread::spawn(move || {
            #[cfg(target_os = "windows")]
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                );
            }

            while let Ok(first) = req_rx.recv() {
                let mut batch = Vec::with_capacity(8);
                batch.push(first);
                while batch.len() < 8 {
                    match req_rx.try_recv() {
                        Ok(next) => batch.push(next),
                        Err(_) => break,
                    }
                }
                for path in batch {
                    let mtime = file_mtime(&path);
                    let img = extract_icon_image(&path);
                    if res_tx.send((path, img, mtime)).is_err() {
                        return;
                    }
                }
                ctx.request_repaint();
            }
        });

        Self {
            textures: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
            req_tx,
            res_rx,
        }
    }

    pub fn poll_loaded(&mut self, ctx: &egui::Context) {
        while let Ok((path, opt_img, mtime)) = self.res_rx.try_recv() {
            self.pending.remove(&path);
            let texture = opt_img.map(|img| {
                ctx.load_texture(
                    format!("icon:{}", path.display()),
                    img,
                    TextureOptions::LINEAR,
                )
            });
            if !self.textures.contains_key(&path) {
                self.order.push_back(path.clone());
            }
            self.textures.insert(path, CachedIcon { texture, mtime });
            while self.textures.len() > MAX_CACHED_ICONS {
                if let Some(evicted) = self.order.pop_front() {
                    self.textures.remove(&evicted);
                } else {
                    break;
                }
            }
        }
    }

    pub fn get_or_load(&mut self, _ctx: &egui::Context, path: &Path) -> Option<TextureHandle> {
        if let Some(cached) = self.textures.get(path) {
            return cached.texture.clone();
        }
        if self.pending.insert(path.to_path_buf()) {
            let _ = self.req_tx.send(path.to_path_buf());
        }
        None
    }

    pub fn prewarm(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths {
            if !self.textures.contains_key(&p) && self.pending.insert(p.clone()) {
                let _ = self.req_tx.send(p);
            }
        }
    }

    /// Drops icons whose file is no longer in `live_paths` or whose modification
    /// timestamp changed since extraction, so only updated apps re-extract icons.
    pub fn invalidate_changed(&mut self, live_paths: &HashSet<PathBuf>) {
        let stale: Vec<PathBuf> = self
            .textures
            .iter()
            .filter_map(|(path, entry)| {
                if !live_paths.contains(path) {
                    return Some(path.clone());
                }
                let current_mtime = file_mtime(path);
                if current_mtime != entry.mtime {
                    return Some(path.clone());
                }
                None
            })
            .collect();
        if stale.is_empty() {
            return;
        }
        let stale_set: HashSet<&PathBuf> = stale.iter().collect();
        self.order.retain(|p| !stale_set.contains(p));
        for p in &stale {
            self.textures.remove(p);
            self.pending.remove(p);
        }
    }
}

pub fn windows_settings_icon_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Ok(windir) = std::env::var("WINDIR") {
        let p = PathBuf::from(windir)
            .join("ImmersiveControlPanel")
            .join("SystemSettings.exe");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn extract_icon_image(path: &Path) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CLSCTX_INPROC_SERVER, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

    const APPS_FOLDER_PREFIX: &str = r"shell:AppsFolder\";
    let raw = path.to_string_lossy();
    if raw.len() > APPS_FOLDER_PREFIX.len()
        && raw[..APPS_FOLDER_PREFIX.len()].eq_ignore_ascii_case(APPS_FOLDER_PREFIX)
    {
        return extract_via_apps_folder(&raw[APPS_FOLDER_PREFIX.len()..]);
    }

    let is_lnk = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));

    if is_lnk {
        let wide_lnk: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            if let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
            {
                if let Ok(persist) = link.cast::<IPersistFile>() {
                    if persist
                        .Load(windows::core::PCWSTR(wide_lnk.as_ptr()), STGM_READ)
                        .is_ok()
                    {
                        // 1. Check custom icon location on the shortcut (e.g. .ico or .exe + index).
                        let mut icon_buf = [0u16; 260];
                        let mut icon_idx: i32 = 0;
                        if link.GetIconLocation(&mut icon_buf, &mut icon_idx).is_ok() {
                            let icon_path = utf16_slice_to_string(&icon_buf);
                            if !icon_path.is_empty() {
                                let expanded = expand_env_vars(&icon_path);
                                if Path::new(&expanded).exists() {
                                    if let Some(img) = extract_from_icon_location(&expanded, icon_idx)
                                    {
                                        return Some(img);
                                    }
                                }
                            }
                        }

                        // 2. Otherwise resolve the target .exe/.file so SHGetFileInfoW has NO shortcut arrow.
                        let mut target_buf = [0u16; 260];
                        if link
                            .GetPath(&mut target_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                            .is_ok()
                        {
                            let target_path = utf16_slice_to_string(&target_buf);
                            if !target_path.is_empty() {
                                let expanded = expand_env_vars(&target_path);
                                let target = Path::new(&expanded);
                                if target.exists() {
                                    if let Some(img) = extract_via_shell_image_factory(target)
                                        .or_else(|| extract_via_shgetfileinfo(target))
                                    {
                                        return Some(img);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback for .exe, .url, or UWP/Store shortcuts: try ShellItemImageFactory (clean high-res)
    // then SHGetFileInfoW.
    extract_via_shell_image_factory(path).or_else(|| extract_via_shgetfileinfo(path))
}

#[cfg(target_os = "windows")]
fn extract_from_icon_location(icon_path: &str, icon_index: i32) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

    let wide: Vec<u16> = std::ffi::OsStr::new(icon_path)
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        let mut large: HICON = std::ptr::null_mut();
        let count = ExtractIconExW(wide.as_ptr(), icon_index, &mut large, std::ptr::null_mut(), 1);
        if count > 0 && !large.is_null() {
            let img = hicon_to_color_image(large);
            DestroyIcon(large);
            return img;
        }
    }
    None
}

#[cfg(target_os = "windows")]
unsafe fn factory_to_color_image(
    factory: &windows::Win32::UI::Shell::IShellItemImageFactory,
) -> Option<ColorImage> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
    use windows::Win32::UI::Shell::{SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};

    unsafe {
        let hbm = factory
            .GetImage(
                SIZE { cx: 48, cy: 48 },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .or_else(|_| factory.GetImage(SIZE { cx: 48, cy: 48 }, SIIGBF_BIGGERSIZEOK))
            .ok()?;
        let img = hbitmap_to_color_image(hbm.0 as windows_sys::Win32::Graphics::Gdi::HBITMAP);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        img
    }
}

#[cfg(target_os = "windows")]
fn extract_via_apps_folder(app_id: &str) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{
        FOLDERID_AppsFolder, IShellItemImageFactory, KNOWN_FOLDER_FLAG,
        SHCreateItemInKnownFolder,
    };

    let wide_id: Vec<u16> = std::ffi::OsStr::new(app_id)
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemInKnownFolder(
            &FOLDERID_AppsFolder,
            KNOWN_FOLDER_FLAG(0),
            windows::core::PCWSTR(wide_id.as_ptr()),
        )
        .ok()?;
        factory_to_color_image(&factory)
    }
}

#[cfg(target_os = "windows")]
fn extract_via_shell_image_factory(path: &Path) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName};

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(windows::core::PCWSTR(wide.as_ptr()), None).ok()?;
        factory_to_color_image(&factory)
    }
}

#[cfg(target_os = "windows")]
fn extract_via_shgetfileinfo(path: &Path) -> Option<ColorImage> {
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut shfi: SHFILEINFOW = zeroed();
        let res = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut shfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let img = hicon_to_color_image(shfi.hIcon);
        DestroyIcon(shfi.hIcon);
        img
    }
}

#[cfg(target_os = "windows")]
unsafe fn hicon_to_color_image(
    hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<ColorImage> {
    use std::mem::zeroed;
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    unsafe {
        let mut icon_info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut icon_info) == 0 {
            return None;
        }

        let img = if !icon_info.hbmColor.is_null() {
            hbitmap_to_color_image(icon_info.hbmColor)
        } else {
            None
        };

        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor as _);
        }
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask as _);
        }
        img
    }
}

#[cfg(target_os = "windows")]
unsafe fn hbitmap_to_color_image(
    hbitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
) -> Option<ColorImage> {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    if hbitmap.is_null() {
        return None;
    }

    unsafe {
        let mut bmp: BITMAP = zeroed();
        if GetObjectW(
            hbitmap as _,
            size_of::<BITMAP>() as i32,
            &mut bmp as *mut _ as *mut _,
        ) <= 0
            || bmp.bmWidth <= 0
            || bmp.bmHeight <= 0
        {
            return None;
        }

        let width = bmp.bmWidth as usize;
        let height = bmp.bmHeight as usize;

        let screen_dc = GetDC(std::ptr::null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bmp.bmWidth,
            biHeight: -bmp.bmHeight, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };

        let mut pixels = vec![0u8; width * height * 4];
        let lines = GetDIBits(
            mem_dc,
            hbitmap,
            0,
            bmp.bmHeight as u32,
            pixels.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);

        if lines <= 0 {
            return None;
        }

        let mut all_alpha_zero = true;
        for chunk in pixels.chunks_exact_mut(4) {
            chunk.swap(0, 2); // BGRA -> RGBA
            if chunk[3] != 0 {
                all_alpha_zero = false;
            }
        }
        if all_alpha_zero {
            for chunk in pixels.chunks_exact_mut(4) {
                chunk[3] = 255;
            }
        }

        Some(ColorImage::from_rgba_unmultiplied([width, height], &pixels))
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

#[cfg(not(target_os = "windows"))]
fn extract_icon_image(_path: &Path) -> Option<ColorImage> {
    None
}
