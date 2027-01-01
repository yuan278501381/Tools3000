<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Lightweight, 100% pure-native all-in-one desktop productivity suite for Windows — built with C++20 & Rust (GPUI 0.3 / Slint / Direct2D), zero Electron and zero WebView2**

**English** · [简体中文](docs/i18n/README.zh-CN.md) · [繁體中文](docs/i18n/README.zh-TW.md) · [日本語](docs/i18n/README.ja.md) · [한국어](docs/i18n/README.ko.md) · [Русский](docs/i18n/README.ru.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Español](docs/i18n/README.es.md)<br />
[Deutsch](docs/i18n/README.de.md) · [Français](docs/i18n/README.fr.md) · [Polski](docs/i18n/README.pl.md) · [Türkçe](docs/i18n/README.tr.md) · [Tiếng Việt](docs/i18n/README.vi.md) · [Italiano](docs/i18n/README.it.md) · [Bahasa Indonesia](docs/i18n/README.id.md) · [العربية](docs/i18n/README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download--install)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download--install)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](LICENSE)

**[Official Website](https://tools3000.org/)** · **[Compare & Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Download Latest](#download--install)** · **[Full Feature Catalog (28 Tools & 15 Demos)](docs/FEATURES.md)** · **[FAQ](#frequently-asked-questions-faq)** · [Privacy](docs/PRIVACY.md) · [Developer Guide](docs/DEVELOPER.md)

</div>

<br />

Tools3000 unifies **instant NTFS & SMB/NAS/UNC file, app, command, bookmark, Web search & Quick Launch Hub (plus Directory Opus 13 Everything IPC, Explorer Type-to-Search, CLI & local AI MCP), full-text document search, native QuickLook preview (Explorer / DOpus 13 / 360 Desktop), persistent clipboard history with Recycle Bin, native To Do with AI planning, standalone multi-engine Translator, Action Workflows 2.0 & per-app Super Panel (with one-shot region release & `Alt + Left-Drag` triggers), Text Expander with wildcard/regex & script execution, opt-in Window Manager (SnapZones / Workspaces / Fluent Alt+Tab), Mouse & Keyboard Remapper (with multi-app groups & `F13–F24`), File Dialog jump (including WPS), zero-resident File Locksmith, Scrolling Capture 2.0 (bidirectional/omni backtrack-and-fill) & Collage Workbench, precision markup & 120Hz pins (with GIF playback & in-place re-annotation), 50-language offline OCR & 1:1 in-place translation, auto-zoom screen Studio, global mouse/rocker gestures & 8-zone multi-monitor Hot Corners, and an optional `<2 MB` standalone Rust Picasa photo viewer** into one cohesive native Windows suite. Built 100% natively on **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** with **zero Electron and zero WebView2 runtime overhead**, least-privilege Medium-IL UI hosting, out-of-process Shell/COM crash isolation, automatic pin/Studio crash recovery, true zero-leak Portable Mode, 16-language UI (including Arabic RTL), and full `x64` / `ARM64` & multi-session Windows Server support.

> **Quick Install** — Download **[Setup `.exe` / Portable `.zip` (Latest Release)](https://github.com/yuan278501381/Tools3000/releases/latest)**, or install via **Scoop** (`winget install Yy1.Tools3000` manifest included in [`packaging/winget/`](packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## At a Glance

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tools3000 Core Capabilities Overview" width="100%" />
</p>

## Core Highlights & Live Demos

| Domain | Included Pure-Native Capabilities (Every Module Toggles Independently) |
| :--- | :--- |
| **Search & Preview** | `Alt + Space` / `Win + S` Everything-grade NTFS + **SMB/NAS/UNC & mount-point** search, **Directory Opus 13 IPC**, Quick Launch Hub, Explorer Type-to-Search, `content:` Rust SIMD full-text scan, offline real-Favicon bookmarks, `Space` native GPUI QuickLook (Explorer / DOpus 13 / 360 Desktop), `Ctrl + G` File Dialog jump (incl. WPS) & 350 KB local AI MCP CLI |
| **Capture, Pins & Studio** | `F1` smart snap markup (Solid & Hollow Tapered Arrows, Smart Eraser, thin-line/torn-edge Beauty Shells, frosted glass UI), **Scrolling Capture 2.0** (vertical/horizontal/omni backtrack-and-fill + viewport radar) & **Collage Workbench**, `F3` 120Hz borderless/grouped pins (in-place re-annotation, `Alt+Wheel` 1% zoom, GIF playback, crash recovery & `Shift+F3` recycle bin), seamless watermark-free auto-zoom Studio (MP4 / GIF / WebP) |
| **OCR & Translation** | 50-language local PP-OCRv6 offline OCR (slow-GPU auto-demotion, table Markdown/CSV, text-pane 1-click translate & opt-in Multimodal Vision OCR), clean 1:1 in-place screenshot translation, plus standalone multi-engine GPUI Translator (`Alt + Shift + T`: Claude / BYOK / Ollama / Glossary / Anki) |
| **Workflows, Clipboard & Input** | **Action Workflows 2.0** & **per-app Super Panel** (one-shot region release, `Alt + Left-Drag` transparent triggers & live sandbox), `Alt + V` / `Win + V` 5,000-item Rust clipboard (Recycle Bin & per-category density), native To Do (`Alt + Shift + D`, AI planning & MS To Do sync), **Text Expander** (15 macros, wildcard/regex & script execution), global mouse/rocker gestures, **8-zone Hot Corners**, **Mouse & Keyboard Remapper** (multi-app groups & `F13–F24`) |
| **Windows, Resilience & Viewer** | Opt-in Rust + Slint Window Manager (SnapZones + wheel layout switch, verified Workspaces, Fluent `Alt+Tab` / `Alt+`` — 0 RAM off), **Medium-IL UI + out-of-process Shell/COM isolation + true Portable Mode**, zero-resident File Locksmith, `Double-Ctrl` 2.2x live presenter zoom & Keycast, `<2 MB` standalone Rust Picasa Viewer (with native printing) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Instant search and Spacebar QuickLook preview" width="100%" /><br />
      <sub><b>Instant Search &amp; Native QuickLook</b> · Files, apps, offline bookmarks &amp; Web Search</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="50-language offline OCR and Live Text" width="100%" /><br />
      <sub><b>50-Language Offline OCR &amp; Live Text</b> · Select, annotate, table CSV &amp; Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Clean 1:1 in-place screenshot translation" width="100%" /><br />
      <sub><b>1:1 In-Place &amp; Multi-Engine Translate</b> · Code-safe overlay + standalone GPUI window</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Screen recorder and auto-zoom Studio" width="100%" /><br />
      <sub><b>Screen Recorder &amp; Auto-Zoom Studio</b> · Spring follow-zoom, MP4, compact GIF &amp; WebP</sub>
    </td>
  </tr>
</table>

> **Explore the Complete Showcase**: View **all 15 animated live demos, all 17 module details, default shortcuts, local data paths, and the full 28-feature granular replacement matrix** in **[docs/FEATURES.md](docs/FEATURES.md)**.

<details>
<summary><b>Quick Summary: 10 Classic Utilities Replaced &amp; Honest Boundaries</b> (Full 28-item matrix in docs/FEATURES.md)</summary>
<br />

| Classic Utility | Covered by Tools3000 (GPL-3.0) | When to Keep the Dedicated Tool |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC & mount-point** indexing, **Directory Opus 13 IPC**, phonetic, `bm:`, `content:` & 350 KB MCP (`DEMAND_START`) | HTTP/ETP LAN server, EFU file lists, or EXIF/hash pre-indexing |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5,000-item Rust history, **Recycle Bin undo**, merge-paste, groups, per-category density & zero-focus rename paste | LAN P2P Friends sync or ChaiScript hooks |
| **Snipaste / PixPin** | `F1` markup (thin/torn Beauty Shells), **Scrolling Capture 2.0 (omni backtrack)**, **Collage Workbench**, `F3` 120Hz borderless/grouped pins (in-place re-edit, GIF, crash recovery), 50-lang OCR & 1:1 translate | macOS/Linux parity, OCR-to-Word/LaTeX, or custom CLI capture chains |
| **WGestures / StrokesPlus** | Right-drag, **bounding-box capture** & 3-position rocker gestures, 33 CAD/3D 0ms bypass, **8-zone Hot Corners**, edge wheel & `t3k.*` Lua | Multi-modal bump/draw friction edges |
| **ShareX / FocuSee** | Watermark-free recording, Keycast & seamless auto-zoom Studio with **crash recovery** (MP4 / GIF / WebP) | 80+ auto-upload hosts, webcam PiP AI cutout/teleprompter, or cloud video links |
| **Picasa / FastStone** | Optional `<2 MB` standalone Rust+D2D viewer (41 formats, 4K HiDPI, **native printing**, `Ctrl+Shift+O` OCR) | Full album catalog management, face recognition, or batch RAW editing |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` Open/Save, **WPS** & WinRAR dialog jump, **Explorer Type-to-Search** & Quick Launch Hub; zero-RAM File Locksmith | Full Listary external plugin ecosystem or kernel-driver handle forensics |
| **Espanso / AHK Snippets** | Visual GUI Text Expander (15 macros, **wildcard/regex triggers & script stdout execution**, CJK punctuation match, password-manager skip) | Interactive YAML Forms or cross-OS Linux/macOS config sync |
| **PowerToys (Windowing/Peek)** | Opt-in Rust+Slint SnapZones (wheel switch), verified Workspaces, Fluent `Alt+Tab` & GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Niche PowerToys ops tools (MWB, Hosts/Env) or i3-style tiling WMs |
| **AutoHotkey / CapsLock+** | Opt-in visual **Mouse & Keyboard Remapper** (**multi-app groups**, `F13–F24`, `Caps+IJKL` leader) & **one-shot `Alt+Drag` workflows** (0 hooks off) | Full programmatic macro languages or QMK/VIA firmware remapping |

</details>

---

## Real-World Benchmarks

One native C++20 + Rust microkernel vs 8 separate utilities — measured across **40 isolated Windows 11 hardware runs** on **3.08M real NTFS files** with full Private WS, Private Commit, and GPU VRAM disclosure:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **v1.7.0 Pure-Native Architecture Note**: The 40 isolated runs above are preserved verbatim from our **v1.5.7 / v1.6.x** hardware audit (when Tools3000 still used a managed WebView2 host) — we never fabricate unmeasured numbers. In **v1.7.0**, all WebView2 / Edge runtimes have been physically removed in favor of pure native **Rust GPUI 0.3 + Slint + Direct2D**, completely eliminating the historical ~312 MB hidden WebView2 commit footprint and 155s teardown wait. Explore interactively at **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)** or audit the **[Full 40-Run Hardware Report](docs/BENCHMARK_AND_COMPARISON.md)**.

---

## Download & Install

- **Scoop (Recommended — true portable mode with settings persisted in `data/` across upgrades)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Official `Yy1.Tools3000` manifests live in [`packaging/winget/`](packaging/winget/) (`winget validate` verified on every release; once merged into `microsoft/winget-pkgs`, run `winget install Yy1.Tools3000`).
- **GitHub Releases ([Latest Stable](https://github.com/yuan278501381/Tools3000/releases/latest)) & Official Mainland China Mirror ([CNB Releases](https://cnb.cool/yuan278501381/Tools3000/-/releases))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Standard installer with component selection, auto-start, and seamless upgrades (automatically cleans legacy WebView2 files).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Extract-and-run portable archive storing all data in `data/`, with in-app hot updates via `Settings -> About`.
  - `SHA256SUMS.txt` — Cryptographic checksums for every artifact.
  - **Pre-release / Beta Channel**: Early test builds are published as GitHub Pre-releases (`vX.Y.Z-beta.N`) and can be opted into inside `Settings -> About -> Update Channel` without disturbing stable users.

> **System Requirements**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; native `x64` & `ARM64` source support (GitHub Releases ships prebuilt `x64`; ARM64 devices can build natively via the [Developer Guide](docs/DEVELOPER.md) or run `x64`). **100% pure native C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — zero Electron and zero WebView2 runtime required.** Ships with 16 UI languages (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) auto-matching your Windows locale.

### Security Verification & Trust

Full audit policy in **[SECURITY.md](.github/SECURITY.md)**:

1. **Official Channels & SHA-256**: Download only from **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[CNB China Mirror](https://cnb.cool/yuan278501381/Tools3000/-/releases)**, **[tools3000.org](https://tools3000.org/)**, or **Scoop**, and verify via `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` against `SHA256SUMS.txt` (signed by `SHA256SUMS.txt.sig`).
2. **VirusTotal & SPDX SBOM**: Every artifact's SHA-256 can be inspected publicly on **[VirusTotal](https://www.virustotal.com/)**, and every release includes `SBOM.spdx.json` and `THIRD_PARTY_NOTICES.txt`.
3. **Code Signing Policy (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Publicly signed releases are built transparently on GitHub-hosted Actions runners ([`.github/workflows/release.yml`](.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). While fresh releases build SmartScreen reputation, verify `SHA256SUMS.txt` and click **More info -> Run anyway**, or build from source.
4. **Anti-Malware Comment Policy**: Maintainers will **never** ask you in Issues or Discussions to press `Win+R` or run an external PowerShell one-liner (`irm ... | iex`). Any such comment is automated malware spam — never run it and report it immediately.

---

## Frequently Asked Questions (FAQ)

### 1. With so many built-in features, will they bog each other down, bloat RAM, or crash the whole app together?
No. Tools3000 is engineered around **strict modular isolation and zero-idle overhead**:
- **Off means zero cost**: Every module has an independent toggle. Disabled modules spawn **0 processes, 0 hooks, and 0 MB RAM** (for example, Window Manager / `Tools3000_WindowKit.exe` is completely off by default with zero running processes until you opt in).
- **Process isolation, crash containment & WAL recovery**: Heavy or high-risk subsystems are physically decoupled from the core `Tools3000.exe` microkernel — UI surfaces run in least-privilege Medium-IL `Tools3000_GpuiHost.exe` (preserving global drag-and-drop even when core runs elevated), window management in `Tools3000_WindowKit.exe`, NTFS/SMB indexing in `Tools3000_Service.exe`, and high-risk third-party Shell/COM calls plus OCR / recording / encoding jobs run in isolated short-lived workers (0 MB when idle) that can never freeze or take down the core app. Desktop pins and Screen Studio persist crash-recovery snapshots so work survives unexpected exits.
- **Pure-native zero-WebView2, Ed25519 updates & cold-path trimming**: Since v1.7.0, there is zero Electron and zero WebView2 runtime; official Ed25519 manifest signatures verify in-app updates, portable mode stays 100% zero-leak inside `data/`, and cold-path `trimWorkingSet` reclamation returns idle physical memory to Windows after heavy tasks complete.

### 2. Why does Tools3000 recommend running as Administrator? Can I use it without admin privileges?
Yes — most everyday features work fine under standard user privileges. Elevation is only needed for two specific Windows security boundaries:
1. **NTFS MFT / USN instant indexing**: Direct MFT reading requires elevated volume access, which Tools3000 already decouples into the strictly on-demand (`DEMAND_START`) **`Tools3000_SearchService`** Windows service — it never starts at Windows boot and launches only when you explicitly invoke Search.
2. **Windows UIPI (User Interface Privilege Isolation)**: Windows blocks standard-privilege processes from sending input or intercepting gestures/hotkeys over elevated windows (such as Task Manager, elevated terminals, or admin IDEs). Running Tools3000 elevated allows mouse gestures, global hotkeys, keyboard remapping, and File Locksmith handle inspection/unlocking to work seamlessly over elevated apps. Without elevation, everything else works normally except actions targeting elevated windows.

### 3. Does Tools3000 modify my Windows system configuration or registry? What exactly does it touch?
Tools3000 follows a strict non-invasive policy: it **never writes to `C:\Windows\Fonts`, never injects DLLs into `explorer.exe`, and never modifies Group Policy or `hosts`**. The **Portable ZIP makes zero writes to `HKLM`**.
- **Runtime user-level writes (`HKCU` only, all opt-in and auto-cleaned when disabled)**: optional startup `HKCU\...\Run`, pure static-command Explorer context menus for File Locksmith (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) and Right-Click Pin Image (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), and optional Picasa Viewer file associations/preferences.
- **Standard Installer only**: registers standard Windows Add/Remove Programs uninstall metadata, the on-demand `Tools3000_SearchService` (`DEMAND_START`), and an optional auto-start Scheduled Task. Disabling any feature or uninstalling cleanly restores and removes its entries.

### 4. How do I back up or migrate all my settings, gestures, To Do lists, and clipboard history to a new PC?
Open **`Settings -> System -> General -> Backup & Sync`** to use the unified **`.t3kpack` v2** configurable backup format (backward-compatible with legacy `.t3kbak` snapshots):
- **Granular selection**: Choose which modules to include (general config, shortcuts, mouse gestures & Lua scripts, Text Expander, To Do lists, Window Manager layouts/Workspaces, etc.) and filter persistent clipboard history finely by **Text / Color / Image / File**.
- **Flexible destinations & E2E encryption**: Export/import a single local `.t3kpack` file, sync via local cloud folders (OneDrive, Google Drive, Dropbox, iCloud, Nutstore), or connect your own **WebDAV** or **S3-compatible** storage with optional local **AES-256-GCM** end-to-end encryption. Credentials are sealed with Windows DPAPI, and every restore automatically saves a local pre-restore safety snapshot first.

### 5. What network requests does Tools3000 make, and can it run 100% offline?
Core capabilities (file/content search, clipboard, To Do, offline OCR, markup, recording, gestures, viewer) work **100% offline with zero accounts, zero ads, zero IP logs, and zero device IDs/UUIDs**. Nothing from your files, clipboard, screenshots, or keystrokes is ever uploaded. Optional update checks use our open-source [`api.tools3000.org`](infra/update-worker/) edge gateway with three physically decoupled low-entropy integer-counter slots; you can inspect your exact verbatim requests live and turn off anonymous counters in one click inside **`Settings -> System -> General -> Privacy & Data Transparency`**, or disable automatic update checks for 100% zero outbound traffic. Full field-by-field audit in **[PRIVACY.md](docs/PRIVACY.md)**.

---

## Feedback, Story & Open-Source Credits

<details>
<summary><b>Why I Built Tools3000</b> — Replacing a crowded tray of single-purpose tools with one cohesive native suite</summary>
<br />
After ten years with Everything and bouncing across Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys, and Picasa, I grew tired of tray clutter, conflicting hooks, adware viewers, and Electron bloat. Built and dogfooded daily from scratch in C++20 + Rust, Tools3000 is now the only productivity utility left in my own system tray. Bug reports and Pull Requests (human or AI-assisted) are always warmly welcome.
</details>

- **Feedback & Co-Creation**: Click **`Give Feedback`** in the bottom-left of Settings for dual-channel reporting (**GitHub Issue** or **No-Login Instant Submit**) with 10-rule automatic local privacy redaction and `Ctrl+V` multi-image attachments, or open a **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Support & Sponsorship**: Tools3000 is 100% free, GPL-3.0 open-source, ad-free, and offline-first. If it saves you time every day, you can optionally help cover domains, infrastructure, and AI dev costs on **[Afdian](https://ifdian.net/a/tools3000)** (supports WeChat Pay, Alipay, international cards & PayPal).
- **Acknowledgments**: Free code signing by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Built with **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**, and inspired by **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Documentation & License**: **[Full Features](docs/FEATURES.md)** · **[Developer Guide](docs/DEVELOPER.md)** · **[Pure-Native Architecture](docs/ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](docs/PRIVACY.md)** · **[SECURITY.md](.github/SECURITY.md)** · **[CONTRIBUTING.md](.github/CONTRIBUTING.md)** · Released under **[GNU GPL v3.0](LICENSE)** (with [Windows System Linking Exception](LICENSE-EXCEPTION.md)).

<p align="center">
  <a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
      <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" width="76%" />
    </picture>
  </a>
</p>

`Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
