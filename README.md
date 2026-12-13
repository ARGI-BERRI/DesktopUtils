# DesktopUtils

[![CI](https://github.com/ARGI-BERRI/DesktopUtils/actions/workflows/ci.yml/badge.svg)](https://github.com/ARGI-BERRI/DesktopUtils/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/ARGI-BERRI/DesktopUtils)](https://github.com/ARGI-BERRI/DesktopUtils/releases/latest)
[![License](https://img.shields.io/github/license/ARGI-BERRI/DesktopUtils)](LICENSE)

Lightweight Windows desktop utilities written in pure Rust and Win32 APIs, designed for minimal CPU, RAM, and 0-VRAM overhead as lightweight alternatives to heavier suites like PowerToys.

## Features

| Executable | Description | Mode |
| :--- | :--- | :--- |
| `DisplayController.exe` | Controls external monitor brightness and contrast via DDC/CI | System tray + CLI |
| `LightSwitcher.exe` | Switches Windows Light and Dark modes on a schedule or hotkey | System tray + CLI |
| `SpecialCharsComposer.exe` | Inputs diacritical marks and special symbols using a Compose key | System tray |
| `NoRoundedCorners.exe` | Disables Windows 11 rounded window corners via DWM | System tray |

---

## Apps

### `DisplayController.exe`

Controls external monitors' brightness and contrast over the DDC/CI interface.
Left-click the system tray icon to open the lightweight GDI slider flyout, or configure global hotkeys and profiles in `DisplayController.toml`.

CLI usage:

```powershell
DisplayController.exe list
DisplayController.exe set --brightness 40 --contrast 70
DisplayController.exe set --monitor 0 --brightness +10
DisplayController.exe profile night
```

### `LightSwitcher.exe`

Switches Windows Light and Dark themes on a schedule or via a configurable global hotkey (`Win+Ctrl+Shift+L` by default).

- `mode = "fixed"`: Switch at fixed local times (`light_time` / `dark_time`).
- `mode = "solar"`: Calculate daily sunrise and sunset times from `latitude` and `longitude` using the NOAA solar equations.

You can also integrate `LightSwitcher.exe` with `DisplayController.exe` by running external hook commands after each theme change:

```toml
on_light_cmd = ["DisplayController.exe", "profile", "day"]
on_dark_cmd  = ["DisplayController.exe", "profile", "night"]
```

CLI usage:

```powershell
LightSwitcher.exe status
LightSwitcher.exe toggle
LightSwitcher.exe light
LightSwitcher.exe dark
```

### `SpecialCharsComposer.exe`

Lets you type characters with diacritical marks and typographic symbols (`ç`, `ł`, `š`, `č`, `ß`, `æ`, `€`, `—`, `–`, `→`, etc.) using a Compose key sequence—inspired by WinCompose, but built as a minimal standalone binary.

- Default Compose key is `Right Alt` (`ralt`). It can be changed from the tray menu or `SpecialCharsComposer.toml` (e.g. `rctrl`, `caps`, `apps`, `muhenkan`, `henkan`, `f13`–`f24`).
- Automatically loads `%USERPROFILE%\.XCompose` if present, or a custom file specified via `extra_rules_path`.

### `NoRoundedCorners.exe`

Disables (or restores) rounded window corners on Windows 11 using `DwmSetWindowAttribute`. Toggle active state by left-clicking the tray icon, and configure exclusions (`exclude_classes`, `exclude_processes`) in `NoRoundedCorners.toml`.

- Because it uses the public DWM API without injecting into `dwm.exe`, some custom-drawn or system windows may retain their default corners.

---

## Configuration

Each executable loads `<app>.toml` in the following priority order (auto-generating a default config file on first launch):

1. **Portable mode**: `<exe_dir>\<app>.toml` (used if the file already exists next to the executable)
2. **Standard mode**: `%APPDATA%\DesktopUtils\<app>.toml`

Right-click any tray icon and select **Open Config** to edit its TOML file, then **Reload Config** (or **Reload Rules & Config**) to apply changes without restarting.

---

## Download

Pre-built Windows x86_64 binaries (`DesktopUtils-v*-x86_64-windows.zip`, standalone `.exe` executables, and `SHA256SUMS.txt`) are published on the [GitHub Releases](https://github.com/ARGI-BERRI/DesktopUtils/releases/latest) page.

---

## Building

Requires a Rust toolchain (`rustc` / `cargo`) and the Windows SDK (`rc.exe` is invoked by `build.rs` to embed icons and version metadata).

```powershell
cargo test --workspace
cargo build --workspace --release
```

Copy the built binaries from `target\release\*.exe` to any folder you like. To launch utilities automatically at sign-in, place shortcuts to the desired executables in `shell:startup` (`Win + R` → `shell:startup`).

---

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
