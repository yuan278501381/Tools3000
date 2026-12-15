# Contributing to Tools3000

Thank you for your interest in contributing to **Tools3000**! Whether you are fixing a bug, proposing a feature, improving performance, or refining one of our 16 UI languages, contributions from both human developers and AI-assisted workflows are warmly welcome.

> 中文开发者请同时参阅 [开发者指南 (docs/DEVELOPER.md)](../docs/DEVELOPER.md)。

---

## Architecture Overview

Tools3000 is a 100% native Windows desktop productivity suite built with zero Electron and zero WebView2 overhead:

- **Native C++20 Microkernel & Plugins (`src/`, `CMakeLists.txt`)**: Low-level input hooks, Direct2D / DirectComposition hardware-accelerated overlays, screen capture / auto-zoom studio recorder, offline PP-OCR & 1:1 in-place translation, File Dialog enhancer, File Locksmith, and Text Expander.
- **Native Rust UI & High-Performance Crates**:
  - `src/ui_gpui/` & `src/ui_shared/`: Direct3D 11 GPU-accelerated GPUI 0.3.0 native multi-window UI host (`Tools3000_GpuiHost.exe`) for Settings, Search, Tray Control Center, and QuickLook;
  - `src/window_kit/` & `src/clipboard_ui/`: Native Rust + Slint Fluent Window Manager (`Tools3000_WindowKit.exe`) and Persistent Clipboard UI (`Tools3000_ClipboardUi.dll`);
  - `src/service/rust_content/`: SIMD multi-format full-text document search engine;
  - `src/clipboard/rust_clipboard/`: Crash-safe persistent clipboard storage engine;
  - `src/cli/`: Zero-dependency ~350 KB CLI & Model Context Protocol (`stdio` MCP) server;
  - `src/viewer/`: <2 MB standalone Rust + Direct2D Picasa-style photo viewer (`Tools3000_Picasa_Viewer.exe`).

---

## Prerequisites (Windows 10 / 11, x64 or ARM64)

1. **Visual Studio 2022 / Build Tools** (Desktop development with C++, C++20, Windows 10/11 SDK)
2. **CMake >= 3.25** & **vcpkg**
3. **Rust stable toolchain** (`rustup`)
4. **Node.js >= 20** (for repository-wide static quality gates and CAT-TIA runner)
5. **PowerShell 7 (`pwsh`)**

You can bootstrap local build tools via `pwsh ./scripts/setup_local_build_tools.ps1`.

---

## Building & Running Tests

### 1. Full Local Build & End-to-End Verification
```powershell
pwsh -NoProfile -File .\deploy.ps1 -Configuration Release
```
This orchestrates the static quality gates, Rust GPUI host & crates, C++ native binaries, unit tests, and OS-level end-to-end verification gates.

### 2. Repository-Wide Static Gates & Version Check (Fast, Cross-Platform)
```powershell
pwsh -NoProfile -File .\scripts\verify-version.ps1
node scripts/gates/run-static-gates.mjs
```

### 3. Rust Native UI, CLI & MCP Server
```powershell
cargo test --manifest-path src/ui_shared/Cargo.toml
cargo test --manifest-path src/ui_gpui/Cargo.toml
cargo test --manifest-path src/cli/Cargo.toml
cargo build --release --manifest-path src/cli/Cargo.toml
```

---

## Engineering & Quality Standards

1. **Cross-Architecture Portability**: Native code must support both `x64` and `ARM64` (`#ifdef _M_X64` / `#ifdef _M_ARM64` guards for architecture-specific intrinsics).
2. **Unicode Path Safety**: Always use `WinUtils::pathToUtf8()` / `utf8ToPath()` and wide Win32 APIs (`*W`) so non-ASCII Windows usernames and installation paths work across all system codepages.
3. **16-Language Localization Parity**: Every user-facing string must be added across all 16 locale files in `i18n/locales/` and pass `node scripts/gates/run-static-gates.mjs`.
4. **Zero Native Emoji in UI & Logs**: Use crisp Lucide vector SVG icons in UI components and structured ASCII status tags (`[OK]`, `[INFO]`, `[WARN]`, `[ERROR]`) in console/log output.
5. **Regression Tests Required**: Every bug fix or core logic change must include a corresponding C++ GoogleTest (`tests/unit/`), Rust `cargo test`, or CAT-TIA (`tests/cat-tia/engine.test.mjs`) case.

---

## Submitting a Pull Request

1. Fork the repository and create a topic branch from `main`.
2. Ensure `node scripts/gates/run-static-gates.mjs`, `pwsh -File ./scripts/verify-version.ps1`, and relevant native C++ / Rust tests pass cleanly.
3. Open a Pull Request describing **what user problem it solves** and **how it was verified**.

By contributing to Tools3000, you agree that your contributions will be licensed under the [GPL-3.0 License](../LICENSE) with the [Windows System & Runtime Linking Exception](../LICENSE-EXCEPTION.md).
