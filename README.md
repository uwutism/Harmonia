<p align="center">
  <img src="desktop/ui/assets/harmonia_logo.png" alt="Harmonia Logo" width="128" />
</p>

# Harmonia

**Harmonia** is a cross-platform, self-hosted and local music player suite written in **Rust** and **Slint** (Skia GPU-accelerated UI), paired with a native **Android** host (`NativeActivity`, `MediaSession`, `AudioService`, SAF).

It is distributed across five tailored client editions plus a standalone streaming server—sharing a single core for theming, motion tokens, metadata/artwork handling, search, and sync.

---

## Editions

| Edition | Platform | Role & Highlights |
|---|---|---|
| **Harmonia Desktop Server** | Windows | Full desktop player with an embedded local Harmonia server (`127.0.0.1:8085` + optional Tailscale remote endpoint) — zero separate server window needed. |
| **Harmonia Desktop Client** | Windows | Connect to a standalone or Desktop Server instance over LAN or Tailscale with device pairing, HTTP Range streaming, and full library management. |
| **Harmonia Desktop Lite** | Windows | Standalone offline local music player (`--features lite`). Scans nested local folders directly with zero server, pairing, or network dependencies. |
| **Harmonia Android Full** | Android (`arm64-v8a`) | Connects to your Harmonia server over LAN/Tailscale/Cellular with permanent offline downloads, partial HTTP Range streaming cache, adaptive Wi-Fi/Cellular transcoding quality, storage management, and QR/deep-link pairing. |
| **Harmonia Android Lite** | Android (`arm64-v8a`, `dev.harmonia.android.lite`) | Co-installable standalone local player (`--features lite`) using Android Storage Access Framework (`ACTION_OPEN_DOCUMENT_TREE`) for local music folders, playlists, background `MediaSession` playback, and artwork caching. |
| **Harmonia Server** | Windows / Linux | Headless Axum + SQLite + WebSocket streaming & sync server with FFmpeg MP3 transcoding, UDP/LAN discovery, and X25519/ChaCha20-Poly1305 pairing handoff. |

---

## Key Features

- **Unified Design System & Themes (`shared/src/theme.rs`):**
  - Appearance modes: **Dark** (default), **Light**, and **System** (tracks Windows personalization / Android `UI_MODE_NIGHT_MASK`).
  - Four built-in presets with live switching and Settings preview cards: **Graphite Dark**, **Pure White** (`Crisp`), **Soft Light** (`Soft`), and **Light Glass** (`Glass`), plus custom HSV/RGB/HEX palette tuning with WCAG contrast guards.
- **Cross-Platform Motion & Reduced Motion (`shared/src/motion.rs`):**
  - Centralized reactive transitions (`dur-press`, `dur-state`, `dur-popover`, `dur-dialog`, `dur-screen`, `dur-player-expand`, `dur-artwork`) with **System / On / Off** Reduce Motion support (`SPI_GETCLIENTAREAANIMATION` on Windows, `ANIMATOR_DURATION_SCALE` on Android).
- **Audio & Playback:**
  - Desktop playback via `rodio` + `symphonia` (FLAC, MP3, M4A/AAC, OGG/Vorbis, WAV) with HTTP 206 Range window streaming & bounded disk/artwork caches (`192x192` downscaled covers).
  - Android playback via `HarmoniaAudioService`, `MediaSession`, `AudioFocus`, custom `HarmoniaMediaDataSource`, partial-range temporary streaming cache, permanent `.part`-verified offline downloads, and adaptive Wi-Fi/Cellular quality profiles.
- **Bilingual UI:** Full **Russian** and **English** localization with runtime switching and responsive layouts for long Cyrillic/Latin metadata.

---

## Repository Structure

```text
harmonia/
├── shared/          # Shared Rust core: API models, theme & contrast engine, motion specs, search, pairing, i18n
├── server/          # Axum HTTP/WebSocket server, SQLite migrations, library scanner, FFmpeg transcoding, pairing
│   └── config.example.toml
├── desktop/         # Slint 1.19.1 Skia desktop player (Client, Lite, and Embedded Server feature builds)
│   ├── src/
│   └── ui/
├── android/         # Android Rust cdylib + Kotlin NativeActivity / AudioService / SAF scanner + Slint UI
│   ├── app/
│   ├── src/
│   └── ui/
├── docs/            # Architecture audits, design system specs, and stage verification reports
└── Cargo.toml       # Cargo workspace (server, shared, desktop)
```

---

## Getting Started

### 1. Server Configuration

Copy the example configuration before running the standalone server:

```bash
cp server/config.example.toml server/config.toml
```

Edit `server/config.toml` to point `[paths].music_dir` to your music library directory. Never commit `server/config.toml`, databases (`data/*.db`), or pairing tokens.

### 2. Building & Testing (Rust Workspace)

On Windows, Desktop builds target `x86_64-pc-windows-msvc` with the Skia renderer:

```powershell
# Run shared & server unit tests
cargo +stable-x86_64-pc-windows-msvc test -p harmonia-shared
cargo +stable-x86_64-pc-windows-msvc test -p harmonia --lib

# Run desktop tests across all three editions
cargo +stable-x86_64-pc-windows-msvc test -p harmonia-desktop --bins --tests
cargo +stable-x86_64-pc-windows-msvc test -p harmonia-desktop --features lite --test lite_integration
cargo +stable-x86_64-pc-windows-msvc test -p harmonia-desktop --features embedded-server --test embedded_server_integration

# Build GUI-only Windows release executables (no console window attached)
cargo +stable-x86_64-pc-windows-msvc build --release -p harmonia-desktop
cargo +stable-x86_64-pc-windows-msvc build --release -p harmonia-desktop --features lite
cargo +stable-x86_64-pc-windows-msvc build --release -p harmonia-desktop --features embedded-server

# Build standalone server
cargo +stable-x86_64-pc-windows-msvc build --release -p harmonia
```

Optional runtime flags on Desktop: `--low-ram` / `--software` (software Skia without blur) or `--femtovg`.

### 3. Building & Testing (Android)

Requires JDK 17, Android SDK 34, Android NDK (`26.3.11579264`), `cargo-ndk`, and `aarch64-linux-android` Rust target:

```powershell
# Host Rust unit & Slint structural tests (Full & Lite)
Set-Location android
cargo +stable-x86_64-pc-windows-msvc test --lib --test android_ui_listview_tests
cargo +stable-x86_64-pc-windows-msvc test --features lite --lib --test android_ui_listview_tests --test lite_integration_tests

# Release APKs (arm64-v8a + R8)
. .\scripts\android-env.ps1
gradle :app:assembleFullRelease :app:assembleLiteRelease '-Pharmonia.abis=arm64-v8a' --no-daemon
```

---

## Documentation

- [HARMONIA_DESIGN_SYSTEM.md](desktop/docs/HARMONIA_DESIGN_SYSTEM.md) — Liquid Glass, Light Theme Family, and Centralized Motion specification
- [ANIMATION_AND_LIGHT_THEMES_REPORT.md](docs/ANIMATION_AND_LIGHT_THEMES_REPORT.md) — Cross-platform theme & animation verification report
- [STAGE_5A_DOWNLOADS_REPORT.md](docs/STAGE_5A_DOWNLOADS_REPORT.md) / [STAGE_5B_STREAMING_CACHE_REPORT.md](docs/STAGE_5B_STREAMING_CACHE_REPORT.md) / [STAGE_5C_STREAMING_QUALITY_REPORT.md](docs/STAGE_5C_STREAMING_QUALITY_REPORT.md) / [STAGE_5D_STORAGE_MANAGEMENT_REPORT.md](docs/STAGE_5D_STORAGE_MANAGEMENT_REPORT.md) — Android offline download, range cache, adaptive quality, and storage management reports

---

## License

Harmonia is licensed under the **GNU General Public License v3.0** — see [LICENSE](LICENSE) for the full text.

Built with [Slint](https://slint.dev/) (GPLv3).
