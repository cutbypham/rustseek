# AGENTS.md

## Overview
**Rustseek** is a lightweight, Windows-native Raycast-style application launcher written in Rust using `eframe`/`egui` (`wgpu`) and Win32 APIs, styled with a **Google Material Design 3** light theme.

## Build & Test
```powershell
cargo test
cargo build --release
# Binary output: target/release/rustseek.exe
```

## Architecture
- `src/main.rs`: Entrypoint, `eframe` window configuration (frameless, centered, always-on-top, opaque surface).
- `src/app.rs`: Core `RaycastApp` state machine (`Search`, `Clipboard`, `HiddenApps`, `Shortcuts`), Material Design 3 UI, keyboard navigation, focus-loss auto-hide, and Win32 `HWND` management (`DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_TRANSITIONS_FORCEDISABLED`, `AttachThreadInput` foreground focus).
- `src/hotkey.rs`: Win32 low-level keyboard hook (`WH_KEYBOARD_LL`) for:
  - Bare `Win` key tap -> toggle launcher (injects mask key `0xE8` to suppress the Start Menu while preserving `Win+*` combos).
  - `Alt + P` -> open Clipboard History directly from anywhere.
  - `paste_ctrl_v()` -> sends `Ctrl + V` via `SendInput` after hiding the launcher.
- `src/indexer.rs`: Discovers `.lnk`, `.url`, and `.exe` entries from Windows Start Menu and Desktop.
- `src/icons.rs`: Extracts native Windows icons without shortcut arrow overlays by resolving `.lnk` targets/icon locations (`IShellLinkW`), using `IShellItemImageFactory` (48x48), and falling back to `SHGetFileInfoW`. Also loads native icons for `SystemSettings.exe` and `.cpl`/`.msc` Control Panel applets.
- `src/calculator.rs`: Recursive-descent inline math evaluator (`+ - * / % ^`, parentheses, `sqrt`, `sin`, `cos`, `tan`, `abs`, `ln`, `log10`, `floor`, `ceil`, `round`, `pi`, `e`).
- `src/clipboard.rs`: Polls system clipboard for text and images (`arboard`), deduplicates by text or sampled image fingerprint, persists up to 30 entries to `%APPDATA%\raycast-rs\clipboard.json` and `%APPDATA%\raycast-rs\clipboard_images\*.rgba`.
- `src/store.rs`: Persists app launch counts (for usage-ranked fuzzy search) and hidden apps to `%APPDATA%\raycast-rs\state.json`.
- `src/commands.rs`: Built-in commands, Windows Settings (`ms-settings:*`) deep links, and Control Panel applets (`mmsys.cpl`, `powercfg.cpl`, `appwiz.cpl`, `ncpa.cpl`, `devmgmt.msc`, etc.).
- `src/autostart.rs`: Toggles `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Rustseek`.

## Implementation Notes & Gotchas
- **Never call `ctx.send_viewport_cmd(...)` inside `ctx.input(|i| ...)`**: `ctx.input` holds an internal `egui::Context` lock and will deadlock on `Escape`. Read a `KeyboardAction` enum first and act after `ctx.input` returns.
- **Win32 `ShowWindowAsync` vs `ViewportCommand::Visible`**: `winit`/`eframe` stops pumping `ui()` while hidden via `Visible(false)`, so `HWND` visibility is controlled directly via `ShowWindowAsync` + `force_foreground_win32`.
- **Fixed `ScrollArea` height**: Always wrap `ScrollArea` in `ui.allocate_ui(...)` with `.auto_shrink([false, false])` and only call `scroll_to_me` on keyboard navigation to prevent footer jumping/flicker.

## Ship Workflow (`ship`)
When the user says `ship`:
1. Bump the patch version in `Cargo.toml`.
2. Run `cargo test` (also updates `Cargo.lock`) and `cargo build --release`.
3. Commit all changes, push to `origin/main`, and create + push the `v<version>` tag to trigger the GitHub Actions release build.
4. Update the local install at `%LOCALAPPDATA%\Programs\Rustseek\rustseek.exe` (stop any running `rustseek`, copy `target\release\rustseek.exe`, and relaunch it).
