# VLC Redesign (`vlc-redesign`)

A Windows desktop UI redesign of VLC built with **Rust**, **Slint**, custom **Win32/DWM** frameless window integration, and dynamic **`libvlc.dll`** bindings.

## Download & Run (Prebuilt Windows Build)

1. Download **`vlc-redesign.exe`** from [Releases](https://github.com/k1zenn/vlc/releases).
2. Ensure **64-bit VLC** is installed on Windows (the app loads `libvlc.dll` and its `plugins/` directory automatically).

`libvlc.dll` search order on startup:
1. `VLC_LIB_DIR` environment variable
2. Same directory as `vlc-redesign.exe`
3. `C:\Program Files\VideoLAN\VLC`
4. `C:\Program Files (x86)\VideoLAN\VLC`
5. Default Windows DLL search path (`libvlc.dll`)

## Build from Source

### Prerequisites
- Windows (x64)
- Rust toolchain supporting **Edition 2024** and Cargo
- 64-bit VLC (`libvlc.dll`) for running playback and integration tests

### Commands

```powershell
cargo test
cargo build --release
cargo run --release
```

The compiled binary is output to `target\release\vlc-redesign.exe`.

## Project Structure

- [`Cargo.toml`](Cargo.toml) & [`build.rs`](build.rs) — Standalone `vlc-redesign` crate and Slint build script (`slint` / `slint-build` `1.19`)
- [`src/main.rs`](src/main.rs) — Application state, queue/playlist controls, keyboard shortcuts, toolbar customization, and settings wiring
- [`src/libvlc.rs`](src/libvlc.rs) — Dynamic `libvlc.dll` loader, playback, audio/video adjustments, equalizer, subtitles, snapshots, and recording
- [`src/library.rs`](src/library.rs) — Media library scanning, playlists, bookmarks, and JSON state persistence
- [`src/win32_frame.rs`](src/win32_frame.rs) — Custom Win32 frameless window chrome, fullscreen overlay transitions, and phased video surface cutouts
- [`ui/`](ui/) — Slint UI components, dark/light/accent themes, and multi-language strings (`English`, `Español`, `Français`, `Deutsch`)
