# Rustseek

> A Windows launcher in Rust. Like Raycast, except it won't let you open Notepad until you prove you own it.

## TL;DR
- **App Search**: Fuzzy search ranked by how often you actually open things, plus native taskbar/Start Menu icons.
- **Hide Noise**: Hide apps you never want to see again (`Ctrl+Shift+H`), or restore them later.
- **Clipboard History**: Saves text & images across restarts, with image previews and auto `Ctrl+V` paste (`Alt+P`).
- **Inline Calculator**: Type `24 * 12` or `sqrt(144)` and press `Enter` to copy.
- **Windows Settings & Control Panel**: Jump straight to Add or Remove Programs, Mouse Settings, Power Options, Sound, etc.
- **Light & Dark Mode**: Material 3 Light/Dark themes (`Toggle Dark / Light Mode`).
- **Zero-effort Updates**: Background app refresh + built-in GitHub Releases updater.

## Shortcuts
| Key | Action |
| --- | --- |
| `Win` | Toggle Rustseek |
| `Alt + P` | Open Clipboard History |
| `Ctrl + 1..9` | Quick-select & run item 1–9 (hold `Ctrl` to peek numbers) |
| `Ctrl + Shift + H` | Hide app / Restore in Hidden Apps |
| `Ctrl + H` | Switch between Search and Clipboard |
| `Esc` | Hide launcher |

## Build
```powershell
cargo test
cargo build --release
```

MIT License.
