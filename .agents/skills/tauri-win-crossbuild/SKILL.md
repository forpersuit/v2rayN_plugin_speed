---
name: tauri-win-crossbuild
description: Cross-compile Tauri v2 desktop apps from Linux/WSL2 to Windows x86_64-pc-windows-msvc (.exe and NSIS installer) using cargo-xwin, llvm/lld, clang-cl, and makensis. Use when setting up, debugging, or building Tauri v2 Windows bundles on Linux/WSL2.
---

# Tauri v2 Windows Cross-Build (Linux / WSL2 -> MSVC + NSIS)

## Required Toolchain on Ubuntu / WSL2

1. Rust target & runner:
   ```bash
   rustup target add x86_64-pc-windows-msvc
   cargo install --locked cargo-xwin
   ```
2. System packages:
   ```bash
   sudo apt install -y clang lld llvm nsis
   ```
   - `clang` is **mandatory** even for pure-Rust projects: `tauri-build` (`tauri-winres` / `embed-resource`) invokes `cc-rs` -> `clang-cl` to preprocess `.rc` resource scripts.

## Build Commands

- Full Windows `.exe` + NSIS installer:
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  pnpm tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc
  ```
- Portable `.exe` only (fast, skips NSIS bundler):
  ```bash
  pnpm tauri build --no-bundle --runner cargo-xwin --target x86_64-pc-windows-msvc
  ```

## Known Pitfalls & Fixes

1. **`socks5h://` proxy breaks Tauri bundler downloads**:
   - Tauri CLI's downloader (`ureq` + `rustls`) fails with `unexpected-eof` when `HTTPS_PROXY=socks5h://...` is set while fetching `nsis_tauri_utils.zip`.
   - Fix: override proxy env vars to `http://` (e.g., `HTTPS_PROXY=http://127.0.0.1:<mixed-port> HTTP_PROXY=http://127.0.0.1:<mixed-port>`).
2. **`macos-private-api` feature mismatch**:
   - If `tauri.conf.json` sets `"macOSPrivateApi": true` (needed for macOS transparent windows), `src-tauri/Cargo.toml` must include `"macos-private-api"` in `tauri` features, or `cargo test` fails in `build.rs`.
3. **Avoid C SQLite cross-compilation**:
   - For read-only SQLite access, dynamically loading system SQLite via `libloading` (`winsqlite3.dll` on Windows 10/11, `libsqlite3.so.0` on Linux, `/usr/lib/libsqlite3.dylib` on macOS) using `extern "system"` ABI avoids compiling `libsqlite3-sys` C sources and cuts binary size.
   - **Windows DLL priority & init trap**: Always try `"winsqlite3.dll"` (System32) **before** `"sqlite3.dll"`—loading an unrelated `sqlite3.dll` from `PATH` (e.g. MSYS2/Perl/Python on CI runners) can crash with `0xc0000005 STATUS_ACCESS_VIOLATION`. Also call `sqlite3_initialize()` once inside `OnceLock` before concurrent opens, and fall through to the next candidate if symbol resolution fails.
4. **pnpm 11 build script approval**:
   - pnpm 11 ignores `package.json`'s `pnpm.onlyBuiltDependencies`; approve `esbuild` in `pnpm-workspace.yaml` via:
     ```yaml
     allowBuilds:
       esbuild: true
     ```
5. **Stale Windows icon (`resource.lib`) after replacing `icons/icon.ico`**:
   - Cargo does not always re-run `tauri_build::build()` when only icon files change, leaving the previous `resource.lib` linked into the `.exe`.
   - Fix: explicitly emit `println!("cargo:rerun-if-changed=icons/icon.ico");` (and the other icon paths) in `src-tauri/build.rs`.
6. **GitHub Actions multi-platform Release resilience**:
   - Do not leave `publish-release` on default `success()` gating across all OS jobs—if one hosted runner hits capacity limits (e.g. macOS arm64), already-built Windows/Linux binaries will never be published. Use `always() && !cancelled()` with an "at least one build succeeded" check, replace spaces in staged filenames with `-` so `SHA256SUMS.txt` matches GitHub Releases asset names, and keep `workflow_dispatch` with an optional `tag` input for manual backfill.
