<p align="center">
  <img src="assets/logo.png" width="128" alt="wictop icon">
</p>

<h1 align="center">wictop</h1>

<p align="center">
  <a href="https://github.com/andyhap/wictop/releases/latest"><img src="https://img.shields.io/github/v/release/andyhap/wictop?label=version" alt="Latest version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/built%20with-Rust-orange?logo=rust" alt="Built with Rust">
  <img src="https://img.shields.io/badge/UI-Win32%20%2B%20Direct2D-555" alt="Win32 and Direct2D">
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4" alt="Windows 11 x64">
</p>

<p align="center">English · <a href="README.id.md">Bahasa Indonesia</a></p>

A lightweight menu bar and notch/island for Windows 11, inspired by the look of macOS. It is written in Rust
on Win32, Direct2D and DirectComposition, with no WebView. One small process draws a bar along the top edge
that reserves its space as an AppBar, with a notch/island in the middle.

## Features

- Menu bar: logo, active app name, the app's menu titles, input language, volume, battery, Wi-Fi, clock.
- Notch/island: music (SMTC), HUDs, notifications, and a panel with Timer, Clipboard, Shelf, System and lyrics tabs.
- Three glass looks: Classic, Clear, Frosted.
- Status panels: Wi-Fi, Bluetooth, an editable Control Center, Weather, Notification Center, Sound, Battery, Focus.
- Built-in Settings window (Direct2D) that applies changes live.

## Install

Download `wictop-setup.exe` from [GitHub Releases](https://github.com/andyhap/wictop/releases) and run it.
The installer is not code-signed, so SmartScreen may warn: choose **More info** > **Run anyway**.
It installs for the current user only and needs no admin rights ([docs/installer.md](docs/installer.md)).

## Requirements

Windows 11 (x64). To build it yourself: from WSL/Linux with nix (see `build.sh`), or on Windows with rustup
(target `x86_64-pc-windows-gnu`; MSVC is not supported yet).

## Build and run

    ./build.sh                                        # release build: target/x86_64-pc-windows-gnu/release/wictop.exe
    ./build.sh clippy --release --all-targets -- -D warnings
    ./build.sh test --release
    cargo build --release                             # native on Windows (gnu target)

Without the installer, copy `wictop.exe` to a permanent folder and run it. Commands:

    wictop                    # start
    wictop --quit             # ask the running instance to exit
    wictop --autostart on|off # run at sign-in (HKCU\...\Run, no admin)
    wictop --autostart high   # high-priority startup (scheduled task at sign-in, no admin)

## Config

`config.toml` is created next to the exe (or in `%APPDATA%\wictop` when the exe folder is not writable). Every
key is optional. Changes made in Settings apply immediately; after editing the file by hand, use logo > wictop >
"Reload Config".

```toml
[bar]
height = 30

[appearance]
look = "clear"      # "classic" | "clear" | "frosted"

[pill]
style = "island"    # "notch" | "island" | "notification"
```

Full reference: [docs/config.md](docs/config.md).

## Behavior

- The bar registers as an `ABE_TOP` AppBar on each monitor and unregisters on every exit path. The bottom taskbar is left alone.
- Single instance (named mutex).
- Idle-friendly: event-driven, no render loop. Timers run only while something is moving.
- Fullscreen: the notch and bar step aside only for real fullscreen apps on the primary monitor.
- Windows whose top edge ends up behind the bar are moved down (`[bar] keep_windows_below`, can be turned off).

## Documentation

The technical docs are in Indonesian. Index: [docs/README.md](docs/README.md). Feature guide:
[docs/fitur.md](docs/fitur.md). Architecture: [docs/arsitektur.md](docs/arsitektur.md). Development:
[docs/pengembangan.md](docs/pengembangan.md). Known limits: [docs/batasan.md](docs/batasan.md).

## License

MIT, see [LICENSE](LICENSE).

wictop is an independent project and is not affiliated with or endorsed by Apple or Microsoft. macOS and Windows are trademarks of their respective owners.
