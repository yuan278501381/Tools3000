# Contributing to Tools3000

Thank you for your interest in contributing to **Tools3000**! Whether you are fixing a bug, proposing a feature, improving performance, or refining one of our 16 UI languages, contributions from both human developers and AI-assisted workflows are warmly welcome.

> 中文开发者请同时参阅 [开发者指南 (docs/DEVELOPER.md)](../docs/DEVELOPER.md)。

---

## Architecture Overview

Tools3000 is a 100% pure-Rust (Rust 2024, 50 Workspace Crates, 7 native executables) Windows desktop productivity suite built with zero Electron, zero WebView2, and zero C++/CMake/Slint runtime overhead:

- **Core Host & Control Microkernel (`crates/t3k-app/`, `Tools3000.exe`)**: Low-level input hooks (`t3k-hooks`), global hotkeys, three-button/rocker mouse gestures (`t3k-gesture`), Action Workflows 2.0 (`t3k-actions`), Text Expander (`t3k-text-expander`), Mouse & Keyboard Remapper (`t3k-remapper`), encrypted `.t3kpack` backup (`t3k-backup`), Ed25519 update verification (`t3k-update`), and IPC routing (`t3k-ipc`, `t3k-protocol`).
- **Native GPUI 0.3 Desktop UI Host (`src/ui_gpui/`, `Tools3000_GpuiHost.exe`)**: Direct3D 11 GPU-accelerated least-privilege Medium-IL multi-window UI host for Settings, Instant Search, QuickLook, Tray Control Center, Super Panel, To Do (`src/ui_shared/todo_engine/`), and standalone Multi-Engine Translator.
- **Native Direct2D/DComp Overlay & Window Manager Host (`crates/t3k-overlay-host/`, `Tools3000_Overlay.exe`)**: Hardware-accelerated overlays for screenshot & markup (`t3k-capture-grab`, `t3k-capture-markup`), scrolling capture & collage (`t3k-capture-scroll`), 120Hz pins (`t3k-capture-pin`), screen recorder & auto-zoom Studio (`t3k-capture-record`), Keycast, presenter zoom/spotlight (`t3k-overlays`), File Dialog assistant (`t3k-dialog`), and opt-in Window Manager (`crates/t3k-window-manager/`).
- **Short-Lived Worker & On-Demand Search Service**:
  - `crates/t3k-media-worker/` (`Tools3000_Worker.exe`): Out-of-process isolated worker for offline PP-OCRv6 (`t3k-ocr`), FFmpeg video export, and Shell/COM operations (0 MB RAM when idle).
  - `crates/t3k-service/` + `src/service/rust_content/` (`Tools3000_Service.exe`): `DEMAND_START` NTFS MFT/USN & SMB/NAS indexing service with SIMD full-text document search.
- **Standalone Rust Engines & Utilities**:
  - `src/clipboard/rust_clipboard/`: Crash-safe atomic persistent clipboard storage engine;
  - `src/keyboard_remapper/rust_engine/`: Low-latency keyboard remapping & CapsLayer engine;
  - `src/cli/` (`tools3000-cli.exe`): ~350 KB CLI & read-only Model Context Protocol (`stdio` MCP) server;
  - `src/viewer/` (`Tools3000_Picasa_Viewer.exe`): <2 MB standalone Rust + Direct2D Picasa-style photo viewer.

---

## Prerequisites (Windows 10 / 11, x64 or ARM64)

1. **Rust stable toolchain (`1.95+` via `rustup`)** + MSVC Windows build tools (`x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc`)
2. **Node.js >= 20** (for repository-wide 16 static quality gates, Cloudflare Worker tests, and CAT-TIA runner)
3. **PowerShell 7 (`pwsh`)**

---

## Building & Running Tests

### 1. Full Local Build & End-to-End Verification
```powershell
pwsh -NoProfile -File .\deploy.ps1 -Configuration Release
```
This orchestrates the 16 static quality gates, all 50 Rust Workspace crates & 7 native executables, unit tests, and OS-level end-to-end verification gates.

### 2. Repository-Wide Static Gates, Node Suites & Version Check
```powershell
pwsh -NoProfile -File .\scripts\verify-version.ps1
node scripts/gates/run-static-gates.mjs
node --test tests/cat-tia/*.test.mjs scripts/**/*.test.mjs infra/update-worker/test/*.test.mjs
```

### 3. Rust Workspace Tests & Linting (Unified 50-Crate Workspace)
```powershell
cargo test --workspace
cargo clippy --all-targets -- -D warnings
cargo test -p tools3000_cli
cargo build --release -p tools3000_cli
```

---

## Engineering & Quality Standards

1. **Cross-Architecture Portability**: Native Rust code must support both `x64` and `ARM64` (`#[cfg(target_arch = "x86_64")]` / `#[cfg(target_arch = "aarch64")]` guards for architecture-specific intrinsics).
2. **Unicode Path Safety**: Always use UTF-8 / UTF-16 safe path conversions (`t3k-system::paths`, wide Win32 `*W` APIs) so non-ASCII Windows usernames and installation paths work across all system codepages.
3. **16-Language Localization Parity**: Every user-facing string must be added across all 16 locale files in `i18n/locales/` and pass `node scripts/gates/run-static-gates.mjs`.
4. **Zero Native Emoji in UI & Logs**: Use crisp Lucide vector SVG icons in UI components and structured ASCII status tags (`[OK]`, `[INFO]`, `[WARN]`, `[ERROR]`) in console/log output.
5. **Regression Tests Required**: Every bug fix or core logic change must include a corresponding Rust `cargo test` or Node/CAT-TIA (`tests/cat-tia/engine.test.mjs`) case.

---

## Submitting a Pull Request

1. Fork the repository and create a topic branch from `main`.
2. Ensure `node scripts/gates/run-static-gates.mjs`, `pwsh -File ./scripts/verify-version.ps1`, and relevant native C++ / Rust tests pass cleanly.
3. Open a Pull Request describing **what user problem it solves** and **how it was verified**.

By contributing to Tools3000, you agree that your contributions will be licensed under the [GPL-3.0 License](../LICENSE) with the [Windows System & Runtime Linking Exception](../LICENSE-EXCEPTION.md).
