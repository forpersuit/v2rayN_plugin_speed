# v2rayN Speed Widget

[![CI](https://github.com/forpersuit/v2rayN_plugin_speed/actions/workflows/ci.yml/badge.svg)](https://github.com/forpersuit/v2rayN_plugin_speed/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/forpersuit/v2rayN_plugin_speed?include_prereleases)](https://github.com/forpersuit/v2rayN_plugin_speed/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A lightweight cross-platform desktop floating widget (Tauri v2 + Rust) that displays live telemetry from [v2rayN](https://github.com/2dust/v2rayN):

- **Dual-channel real-time speed**: Separate **Proxy** and **Direct** upload/download throughput with a dual-line sparkline chart (Xray/v2fly exposes native split counters; sing-box/mihomo Clash `/traffic` reports proxy/mixed traffic and explicitly marks Direct as unavailable).
- **Per-channel traffic statistics**: Tracks **Proxy**, **Direct**, and **Total** (`Proxy + Direct`) upload, download, and combined volume across **Today / Total / Session** scopes.
- **Active node info**: Displays the currently selected node name, protocol badge, and connection status in real time, syncing automatically when you switch nodes in v2rayN.
- **English by default with optional Chinese**: Both the widget UI and system tray menu default to English, with one-click switching to Chinese (`EN / 中文`) inside Settings.
- **Portable single-file Windows executable**: Builds by default as a standalone `.exe` (no installer required; relies on WebView2 and `winsqlite3.dll` built into Windows 10/11).
- **Polished floating desktop UX**: Borderless translucent rounded card, always-on-top, position locking, compact dual-channel bar / expanded card toggle, dark/light themes, opacity slider, system tray integration, and saved window position. Uses `WS_EX_TOOLWINDOW` on Windows to stay out of the taskbar and Alt+Tab switcher.

## How It Works (Passive Zero-Modification Integration)

No changes to official v2rayN binaries or source code are required:

1. **Auto-discovery**: Locates the v2rayN data directory automatically (portable sibling folder, Windows `%LocalAppData%\v2rayN`, Linux `~/.local/share/v2rayN`, macOS `~/Library/Application Support/v2rayN`), with override support via the `V2RAYN_DATA_DIR` environment variable or the Settings drawer.
2. **Config watching**: Watches `guiConfigs/guiNConfig.json` and `binConfigs/config.json` (prioritizing `configPre.json` in TUN mode) to react immediately to node switches and active monitor endpoints.
3. **Read-only SQLite lookup**: Dynamically loads the system SQLite library (`winsqlite3.dll` / `libsqlite3.so.0` / `libsqlite3.dylib`) at runtime to query `ProfileItem` and `ServerStatItem` in read-only mode—zero C cross-compilation dependencies.
4. **Local core telemetry**:
   - **Xray / v2fly**: Polls `http://127.0.0.1:<StatePort>/debug/vars`
   - **sing-box / mihomo**: Subscribes to `ws://127.0.0.1:<StatePort2>/traffic`

> **Note**: When using Xray, make sure **Enable statistics** or **Display real-time speed** is turned on in v2rayN settings so that Xray exposes its local metrics endpoint.

## Development & Build

### 1. Install frontend dependencies

```bash
pnpm install
```

### 2. Local development preview

```bash
pnpm tauri dev
```

### 3. Run typecheck, build, and tests

```bash
pnpm build
cd src-tauri && cargo test
```

### 4. Cross-compile standalone Windows `.exe` from Linux / WSL2

Prerequisites: `rustup target add x86_64-pc-windows-msvc`, `cargo-xwin`, `clang` (provides `clang-cl`), `lld`, and `llvm` (plus `nsis` only if you want the optional installer).

```bash
# Default: standalone portable .exe (offline, no installer needed)
pnpm tauri:build:win

# Optional: build Windows NSIS installer bundle
pnpm tauri:build:win:nsis
```

> **Proxy note**: Only the optional `tauri:build:win:nsis` command downloads `nsis_tauri_utils.zip` from GitHub. If your shell uses `HTTPS_PROXY=socks5h://...`, Tauri CLI's downloader may fail; switch it to your local mixed HTTP proxy port (e.g. `HTTPS_PROXY=http://127.0.0.1:10828`). The default standalone `.exe` build runs completely offline.

Build outputs:
- Standalone portable `.exe`: `src-tauri/target/x86_64-pc-windows-msvc/release/v2rayn-speed-widget.exe`
- Optional NSIS installer: `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`

## Releases & CI

- **CI** (`.github/workflows/ci.yml`): Runs frontend typecheck/build and Rust unit/integration tests across Ubuntu and Windows on every push and pull request.
- **Release** (`.github/workflows/release.yml`): Pushing a version tag (e.g. `git tag v0.1.0 && git push origin v0.1.0`) builds Windows (`.exe` + NSIS) and Linux (`.deb` + `.AppImage`) artifacts with `SHA256SUMS.txt` and publishes a GitHub Release (macOS `.dmg` is opt-in via manual `workflow_dispatch`).

## License

Released under the [MIT License](LICENSE).
