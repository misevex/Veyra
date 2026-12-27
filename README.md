<div align="center">

<img src="assets/Veyra-Mono.png" width="100" alt="Veyra logo">

# Veyra

**Your desktop. In motion.**

A native Windows wallpaper manager built in Rust.

[Download Veyra](https://github.com/misevex/Veyra/releases/latest) · [Report an issue](https://github.com/misevex/Veyra/issues)

**By Medlin Team**

</div>

## Features

- Live video and static image wallpapers, with per-monitor configuration.
- Native Windows desktop rendering and hardware-assisted Media Foundation decoding where available.
- Separate wallpaper rendering and user interface; closing the window keeps wallpapers running in the system tray.
- Light and dark themes, a personal wallpaper library, Explore, and playback settings.
- First-run welcome experience with game mode and playback preferences.
- Built-in GitHub Releases update checks, release notes, and verified installer downloads.

## Screenshots

| Dark | Light |
| --- | --- |
| ![Dark library](docs/screenshots/library-dark.png) | ![Light library](docs/screenshots/library-light.png) |

| Welcome | Playback |
| --- | --- |
| ![Welcome game mode](docs/screenshots/welcome-game-mode.png) | ![Welcome playback](docs/screenshots/welcome-playback.png) |

![Settings](docs/screenshots/settings-dark.png)

## Installation

1. Download **Veyra-Setup-1.0.0.exe** from the [latest release](https://github.com/misevex/Veyra/releases/latest).
2. Run the Veyra Setup wizard. Desktop icon and Start with Windows are selected by default on a fresh install.
3. Launch Veyra and choose a wallpaper.

Windows 10/11, x64, with Media Foundation and a compatible graphics driver are recommended. Some Windows N editions require the Media Feature Pack. The installer is per-user; it installs under LocalAppData. The installer is not code-signed, so Windows may show an unknown publisher warning.

Closing the window hides Veyra in the notification area. Use its tray menu to exit and restore the original desktop.

## Updates

Veyra checks the public GitHub Releases feed at launch and periodically afterward. You can manually check in Settings. A newer stable release is offered with notes and an installer; the download is verified against the GitHub release asset SHA-256 digest before installation. Installation requires user action.

## Build from source

Install stable Rust for Windows MSVC and the Visual Studio C++ build tools with a Windows SDK. From PowerShell:

```powershell
cargo test --locked
.\build.ps1 -Run
.\build.ps1 -Setup
```

The release build produces the app and a versioned installer. The first build requires access to crates.io. The optional offline linker is an experimental development path and its executables require a matching Rust runtime DLL; use the standard MSVC path for distribution.

For future versions, update the package version in Cargo.toml and refresh Cargo.lock, then publish a stable GitHub release with a matching tag and asset name (`v1.0.1` / `Veyra-Setup-1.0.1.exe`).

## Credits

Veyra is developed by **Medlin Team**. Source is available for inspection; no additional redistribution license is granted in this repository.
