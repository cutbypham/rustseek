#[derive(Debug, Clone)]
pub struct BuiltinCommand {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub badge: &'static str,
    pub settings_uri: Option<&'static str>,
    pub cpl_file: Option<&'static str>,
}

pub const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        id: "clipboard_history",
        title: "Clipboard History",
        subtitle: "Browse and copy recent clipboard items (Alt+P / Ctrl+H)",
        badge: "Clipboard",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "clipboard_lowercase",
        title: "Lowercase Clipboard Text",
        subtitle: "Convert copied text in the clipboard to lowercase",
        badge: "Clipboard",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "hidden_apps",
        title: "Hidden Apps",
        subtitle: "View or restore apps you hid from search",
        badge: "Settings",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "start_with_windows",
        title: "Start with Windows",
        subtitle: "Toggle launching Rustseek automatically on sign-in",
        badge: "Settings",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "toggle_theme",
        title: "Toggle Dark / Light Mode",
        subtitle: "Switch appearance between Light and Dark theme",
        badge: "Theme",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "keyboard_shortcuts",
        title: "Keyboard Shortcuts",
        subtitle: "View all keyboard shortcuts for Rustseek",
        badge: "Help",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "check_updates",
        title: "Check for Updates",
        subtitle: "Check GitHub Releases for a newer version of Rustseek",
        badge: "Update",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_apps",
        title: "Add or Remove Programs",
        subtitle: "Windows Settings · Installed Apps & Uninstall",
        badge: "Windows",
        settings_uri: Some("ms-settings:appsfeatures"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_default_apps",
        title: "Default Apps",
        subtitle: "Windows Settings · Set defaults for file types & apps",
        badge: "Windows",
        settings_uri: Some("ms-settings:defaultapps"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_home",
        title: "Windows Settings",
        subtitle: "Open Windows Settings",
        badge: "Windows",
        settings_uri: Some("ms-settings:"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_display",
        title: "Display Settings",
        subtitle: "Windows Settings · Resolution, scaling & monitors",
        badge: "Windows",
        settings_uri: Some("ms-settings:display"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "display_off",
        title: "Turn Off Display",
        subtitle: "Turn off the monitor immediately (move the mouse or press a key to wake)",
        badge: "Power",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "power_shutdown",
        title: "Shut Down",
        subtitle: "Shut down the PC in 3 seconds (use Cancel Shutdown to abort)",
        badge: "Power",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "power_restart",
        title: "Restart",
        subtitle: "Restart the PC in 3 seconds (use Cancel Shutdown to abort)",
        badge: "Power",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "power_cancel",
        title: "Cancel Shutdown / Restart",
        subtitle: "Abort a pending shutdown or restart",
        badge: "Power",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "restart_explorer",
        title: "Restart Explorer",
        subtitle: "Force-restart Windows Explorer (taskbar & desktop shell)",
        badge: "System",
        settings_uri: None,
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_sound",
        title: "Sound Settings",
        subtitle: "Windows Settings · Audio output & input devices",
        badge: "Windows",
        settings_uri: Some("ms-settings:sound"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_bluetooth",
        title: "Bluetooth & Devices",
        subtitle: "Windows Settings · Pair and manage devices",
        badge: "Windows",
        settings_uri: Some("ms-settings:bluetooth"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_mouse",
        title: "Mouse Settings",
        subtitle: "Windows Settings · Pointer speed, primary button & scrolling",
        badge: "Windows",
        settings_uri: Some("ms-settings:mousetouchpad"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_network",
        title: "Network & Internet",
        subtitle: "Windows Settings · Wi-Fi, Ethernet & VPN",
        badge: "Windows",
        settings_uri: Some("ms-settings:network"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "settings_update",
        title: "Windows Update",
        subtitle: "Windows Settings · Check for system updates",
        badge: "Windows",
        settings_uri: Some("ms-settings:windowsupdate"),
        cpl_file: None,
    },
    BuiltinCommand {
        id: "cpl_control",
        title: "Control Panel",
        subtitle: "Classic Windows Control Panel",
        badge: "Control Panel",
        settings_uri: Some("control.exe"),
        cpl_file: Some("control.exe"),
    },
    BuiltinCommand {
        id: "cpl_sound",
        title: "Change system sounds",
        subtitle: "Control Panel · Playback, recording & sound schemes",
        badge: "Control Panel",
        settings_uri: Some("mmsys.cpl"),
        cpl_file: Some("mmsys.cpl"),
    },
    BuiltinCommand {
        id: "cpl_power",
        title: "Power Options",
        subtitle: "Control Panel · Power plans, sleep & battery settings",
        badge: "Control Panel",
        settings_uri: Some("powercfg.cpl"),
        cpl_file: Some("powercfg.cpl"),
    },
    BuiltinCommand {
        id: "cpl_programs",
        title: "Programs and Features",
        subtitle: "Control Panel · Uninstall or change classic programs",
        badge: "Control Panel",
        settings_uri: Some("appwiz.cpl"),
        cpl_file: Some("appwiz.cpl"),
    },
    BuiltinCommand {
        id: "cpl_network",
        title: "Network Connections",
        subtitle: "Control Panel · Network adapters & properties",
        badge: "Control Panel",
        settings_uri: Some("ncpa.cpl"),
        cpl_file: Some("ncpa.cpl"),
    },
    BuiltinCommand {
        id: "cpl_devmgmt",
        title: "Device Manager",
        subtitle: "Control Panel · Hardware devices & drivers",
        badge: "Control Panel",
        settings_uri: Some("devmgmt.msc"),
        cpl_file: Some("devmgmt.msc"),
    },
    BuiltinCommand {
        id: "cpl_mouse",
        title: "Mouse Properties",
        subtitle: "Control Panel · Pointer speed, buttons & wheel",
        badge: "Control Panel",
        settings_uri: Some("main.cpl"),
        cpl_file: Some("main.cpl"),
    },
    BuiltinCommand {
        id: "cpl_system",
        title: "System Properties",
        subtitle: "Control Panel · Computer name, hardware & environment",
        badge: "Control Panel",
        settings_uri: Some("sysdm.cpl"),
        cpl_file: Some("sysdm.cpl"),
    },
    BuiltinCommand {
        id: "cpl_datetime",
        title: "Date and Time",
        subtitle: "Control Panel · Clock, time zone & sync",
        badge: "Control Panel",
        settings_uri: Some("timedate.cpl"),
        cpl_file: Some("timedate.cpl"),
    },
    BuiltinCommand {
        id: "cpl_region",
        title: "Region & Formats",
        subtitle: "Control Panel · Date, number & location formats",
        badge: "Control Panel",
        settings_uri: Some("intl.cpl"),
        cpl_file: Some("intl.cpl"),
    },
];

pub fn turn_off_display() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SC_MONITORPOWER, SMTO_ABORTIFHUNG,
            WM_SYSCOMMAND,
        };

        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SYSCOMMAND,
                SC_MONITORPOWER as usize,
                2,
                SMTO_ABORTIFHUNG,
                1_000,
                std::ptr::null_mut(),
            );
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Turning off the display is only supported on Windows".to_string())
    }
}

/// Runs `shutdown.exe` with the given flag: `/s` (shut down), `/r` (restart) or `/a` (abort).
/// Shut down / restart use a 3 second delay so an accidental Enter can be cancelled.
pub fn power_action(flag: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let mut cmd = std::process::Command::new("shutdown");
        cmd.arg(flag);
        if flag != "/a" {
            cmd.args(["/t", "3"]);
        }
        cmd.creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to run shutdown {flag}: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = flag;
        Err("Power commands are only supported on Windows".to_string())
    }
}

pub fn restart_explorer() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/IM", "explorer.exe"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| format!("Failed to stop explorer.exe: {e}"))?;

        std::process::Command::new("explorer.exe")
            .spawn()
            .map_err(|e| format!("Failed to start explorer.exe: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Restarting Explorer is only supported on Windows".to_string())
    }
}

pub fn open_settings_uri(uri: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        std::process::Command::new("cmd")
            .args(["/C", "start", "", uri])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to open {uri}: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(format!("Unsupported OS for {uri}"))
    }
}
