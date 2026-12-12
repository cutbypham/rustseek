#[cfg(target_os = "windows")]
mod win32 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "Rustseek";

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(Some(0))
            .collect()
    }

    pub fn is_enabled() -> bool {
        let subkey = to_wide(RUN_KEY);
        let value = to_wide(VALUE_NAME);
        unsafe {
            let mut hkey = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
                != ERROR_SUCCESS
            {
                return false;
            }
            let status = RegQueryValueExW(
                hkey,
                value.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            RegCloseKey(hkey);
            status == ERROR_SUCCESS
        }
    }

    pub fn set_enabled(enable: bool) -> Result<(), String> {
        let subkey = to_wide(RUN_KEY);
        let value = to_wide(VALUE_NAME);
        unsafe {
            let mut hkey = std::ptr::null_mut();
            let open_status =
                RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey);
            if open_status != ERROR_SUCCESS {
                return Err(format!("Registry open failed (code {open_status})"));
            }

            let result = if enable {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Failed to locate executable: {e}"))?;
                let quoted = format!("\"{}\"", exe.display());
                let wide_data = to_wide(&quoted);
                let byte_len = (wide_data.len() * std::mem::size_of::<u16>()) as u32;
                let status = RegSetValueExW(
                    hkey,
                    value.as_ptr(),
                    0,
                    REG_SZ,
                    wide_data.as_ptr() as *const u8,
                    byte_len,
                );
                if status == ERROR_SUCCESS {
                    Ok(())
                } else {
                    Err(format!("Failed to write startup entry (code {status})"))
                }
            } else {
                let status = RegDeleteValueW(hkey, value.as_ptr());
                if status == ERROR_SUCCESS {
                    Ok(())
                } else {
                    Err(format!("Failed to remove startup entry (code {status})"))
                }
            };

            RegCloseKey(hkey);
            result
        }
    }
}

pub fn is_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        win32::is_enabled()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn toggle() -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        let next = !win32::is_enabled();
        win32::set_enabled(next)?;
        Ok(next)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Unsupported OS".into())
    }
}
