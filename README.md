<div align="center">

<img src="docs/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Lightweight, native all-in-one desktop productivity suite for Windows — built with C++20 & Rust (GPUI)**

**English** · [简体中文](docs/i18n/README.zh-CN.md) · [繁體中文](docs/i18n/README.zh-TW.md) · [日本語](docs/i18n/README.ja.md) · [한국어](docs/i18n/README.ko.md) · [Русский](docs/i18n/README.ru.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Español](docs/i18n/README.es.md)<br />
[Deutsch](docs/i18n/README.de.md) · [Français](docs/i18n/README.fr.md) · [Polski](docs/i18n/README.pl.md) · [Türkçe](docs/i18n/README.tr.md) · [Tiếng Việt](docs/i18n/README.vi.md) · [Italiano](docs/i18n/README.it.md) · [Bahasa Indonesia](docs/i18n/README.id.md) · [العربية](docs/i18n/README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download--install)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download--install)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](LICENSE)

**[Official Website](https://tools3000.org/)** · **[Compare & Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Download Latest](#download--install)** · [At a Glance](#at-a-glance) · [Live Demos](#live-feature-demos) · [Security & Trust](#security-verification--trust) · [Why Tools3000](#why-i-built-tools3000) · [What It Replaces](#what-it-replaces) · [Contribute](#feedback--co-creation) · [Developer Guide](docs/DEVELOPER.md)

</div>

<br />

Tools3000 unifies everyday **file, app, system-command & real-Favicon browser bookmark search (with Live Watch, 3 RAM tiers & CLI / MCP), document content search, persistent clipboard history, native Text Expander, native Window Manager (SnapZones, Workspaces & Fluent Alt+Tab), Keyboard Remapper, inline File Dialog search, File Locksmith, scrolling capture, precision markup, grouped desktop pins, 16-language UI, 50-language local offline OCR & optional 1:1 in-place translation (online or BYOK / local Ollama), screen recording with auto-zoom Studio (exporting MP4, Discord/Slack/GitHub-ready compact GIF, and animated WebP), global mouse gestures, encrypted config backup, and a Rust Picasa photo viewer** into one native Windows app. Core features run 100% locally with full support for non-English install folders and Windows usernames, keep the resident main host around **2–6 MB** (**~7.6 MB** full default process tree, with optional 0 MB idle search sleep), and support personal PCs (`x64` & `ARM64`) as well as concurrent multi-user Windows Server desktops.

> **Quick Install** — Grab **[Installer `.exe` / Portable `.zip` (Latest Release)](https://github.com/yuan278501381/Tools3000/releases/latest)**, or install via **Scoop** (`winget install Yy1.Tools3000` PR `#487469` pending merge):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## At a Glance

<p align="center">
  <img src="docs/images/en-US/feature_bento_overview.png" alt="Tools3000 Fifteen Core Capabilities Overview" width="100%" />
</p>

---

## Real-World Benchmarks

One native C++20 + Rust microkernel vs 8 separate utilities — measured across **40 isolated Windows 11 hardware runs** on **3.08M real NTFS files** with full Private WS, Private Commit, and GPU VRAM disclosure:

<p align="center">
  <img src="docs/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark & Live Timeline" width="100%" />
</p>

> **Explore Interactively**: Open **[Compare All 11 Tools & Calculate Stack RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=en)**, jump to the **[8-Track Active Peak Comparison & Replacement Matrix](#what-it-replaces)**, or audit the **[Full 40-Run Hardware Report](docs/BENCHMARK_AND_COMPARISON.md)**.

---

## Live Feature Demos

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/search_demo.webp" alt="Millisecond search across files, apps, commands, and real-Favicon bookmarks with Spacebar QuickLook" width="100%" /><br />
      <sub><b>Instant Search &amp; Spacebar Preview</b> · Native app icons, real offline bookmark Favicons, Live Watch &amp; archive/font preview</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/ocr_live_text_demo.webp" alt="50-language offline OCR, Live Text selection, and in-place text editing" width="100%" /><br />
      <sub><b>50-Language Offline OCR &amp; Live Text</b> · Auto-detects EN/CJK/JA/KO/RU/ES/PT locally; select, annotate, or edit in place</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/translate_demo.webp" alt="Clean 1:1 in-place screenshot translation with code protection" width="100%" /><br />
      <sub><b>In-Place 1:1 Screenshot Translation</b> · Zero-config dual free channels + BYOK LLMs, clean 1:1 overlay, code protection &amp; 0ms toggle</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/screen_recording_demo.webp" alt="Screen recording and auto-zoom Studio" width="100%" /><br />
      <sub><b>Screen Recorder &amp; Auto-Zoom Studio</b> · Smart cursor-follow zoom, export MP4, Discord/Slack/GitHub compact GIF &amp; animated WebP</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/clipboard_demo.webp" alt="Persistent clipboard history with drag-paste and Shift/Ctrl ordered merge paste" width="100%" /><br />
      <sub><b>Persistent Clipboard History (Alt + V)</b> · Survives reboots, color app icons, universal browser/CLI drag-paste &amp; ordered merge paste</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/text_expander_demo.webp" alt="System-wide Text Expander: instant snippet expansion, dynamic macros, and zero clipboard pollution" width="100%" /><br />
      <sub><b>Native Text Expander</b> · Type <code>;date</code> or <code>;sig</code> anywhere for instant expansion with 15 dynamic macros &amp; password-manager guard</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>View 9 more live demos</b> — File Dialog Inline Search, File Locksmith, Scrolling Capture, Precision Markup, 120Hz Pin Groups, Document Full-Text Search &amp; Global Mouse Gestures, Native Window Manager &amp; Keyboard Remapper</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/dialog_enhancer_demo.webp" alt="File Dialog Assistant with Listary-style inline search and jump" width="100%" /><br />
      <sub><b>File Dialog Assistant</b> · Listary-style inline folder search in Windows &amp; Tools3000 dialogs without overwriting Save-As names</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/file_locksmith_demo.webp" alt="File Locksmith with zero-RAM right-click and tray switch" width="100%" /><br />
      <sub><b>File Locksmith</b> · Zero-RAM right-click, dedicated page picker &amp; one-click lock release</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/scroll_capture_demo.webp" alt="Scrolling capture with live preview and lossless trim" width="100%" /><br />
      <sub><b>Scrolling Capture</b> · Auto-scroll seamless stitching with live sidebar preview and lossless head/tail trim</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/capture_markup_demo.webp" alt="Precision screenshot annotation and dashed magnifier" width="100%" /><br />
      <sub><b>Precision Screenshot Markup</b> · Smart element snapping, dashed optical magnifier, privacy mosaic &amp; saved region presets</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/pin_groups_demo.webp" alt="Grouped desktop pins with quick switching and snap tiling" width="100%" /><br />
      <sub><b>Desktop Pins &amp; Pin Groups</b> · F3 always-on-top pins with color groups, 4K lossless RAM compression &amp; one-click tiling</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/content_search_demo.webp" alt="Full-text document content search with one-click line copy" width="100%" /><br />
      <sub><b>Document Content Search</b> · Search inside PDF, Word, Excel, and source code with highlighted context</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="docs/images/en-US/mouse_gesture_demo.webp" alt="Global mouse gestures and screen-edge wheel volume control" width="68%" /><br />
      <sub><b>Global Mouse Gestures</b> · Pause-to-cancel on by default, profile-aware window switching, instant trigger &amp; edge wheel</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/window_manager_demo.webp" alt="Native Window Manager Suite: SnapZones tiling, Workspaces red-frame capture, and Fluent Alt+Tab switcher" width="100%" /><br />
      <sub><b>Native Window Manager (Opt-in)</b> · SnapZones magnetic 1:1 tiling, 4px red-frame Workspaces capture &amp; Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM when off)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/caps_layer_demo.webp" alt="Keyboard Remapper unified key/shortcut remapping, silent CLI launcher, and CapsLock leader navigation" width="100%" /><br />
      <sub><b>Keyboard Remapper (Opt-in)</b> · Key/shortcut remaps, silent CLI/app launch &amp; CapsLock + IJKL leader with per-app profiles (0 hooks when off)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/picasa_viewer_demo.webp" alt="Standalone &lt;2 MB Photo Viewer (Rust Picasa Remake)" width="100%" /><br />
      <sub><b>Standalone &lt;2 MB Photo Viewer</b> · Zero-dependency Rust+D2D viewer vs IrfanView/ImageGlass · 4K crisp &amp; 41 formats (RAW/PSD/AVIF/SVG), zero ads</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="docs/images/en-US/presenter_zoom_demo.webp" alt="Double-Ctrl live interactive zoom, spotlight and native Direct2D keystroke overlay" width="100%" /><br />
      <sub><b>Live Presenter Zoom &amp; Keycast (Double Ctrl)</b> · Smooth 2.2x interactive zoom where clicking &amp; typing keep working + spotlight &amp; PPT-safe D2D Keycast</sub>
    </td>
  </tr>
</table>
</details>

| Module | Core Experience |
| :--- | :--- |
| **Instant File Search** | `Alt + Space` searches millions of files in ms alongside desktop/UWP apps (`app:`), 37 system tools (`cmd:env`, etc.), and Chrome/Edge/Brave/Vivaldi bookmarks (`bm:`/`b:`, showing real site icons completely offline); features **Live Watch** updates, **3 RAM tiers** (down to 0 MB idle sleep), Open Count tracking, draggable category tabs, `Space` QuickLook (Office, PDF, code, CAD, PSD, 3D, ZIP/7Z/RAR archives, TTF/OTF fonts & media preview), and a lightweight 350 KB CLI & MCP tool `tools3000-cli.exe`. |
| **Document Content Search** | Prefix `content:` to search directly inside Word, Excel, PDF, PowerPoint, CAD, and source code with highlighted snippets and one-click line copy. |
| **Persistent Clipboard History** | Press `Alt + V` (with tray menu access and quick tray toggle) for clipboard history that survives reboots; shows real color source app icons & friendly names, supports universal drag-to-paste across modern web browsers, CLI terminals, borderless apps & AI IDEs, `Shift / Ctrl` ordered merge-paste & batch delete, HTML/RTF rich text, collection groups, inline editing, `Alt + 1..9` instant paste, color swatches, 1-click hide-pinned in other categories, and sensitive-app exclusion. |
| **Text Expander** | Type short triggers (e.g. `;date`, `;now`, `;sig`) in any Windows app to expand full phrases and 15 dynamic macros (date offsets `{{date+Nd}}`, localized `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, clipboard & `{{cursor}}` placement); includes automatic CJK fullwidth/halfwidth trigger compatibility, optional delimiter retention, live preview, password-manager auto-pause, Windows privacy markers (zero history / `Win + V` pollution), and zero hooks/RAM when off. |
| **Window Manager Suite (Opt-in · 0 RAM Off)** | Standalone Rust + Slint Fluent engine (zero WebView2, zero GPU VRAM; completely off by default with 0 process &amp; 0 RAM until opted in): dual-layer **SnapZones** with proportional magnetic 1:1 canvas &amp; 0–9 hotkeys, **Workspaces** 4px crimson-frame desktop capture + `.lnk` shortcuts, freely resizable **Quick Switch (`Alt+Tab` &amp; standalone `Alt+``)** with `1–9` jump &amp; search, plus zero-lag focus/always-on-top borders. |
| **Keyboard Remapper (Opt-in)** | Remap single keys, shortcuts, launch executables/CLI tools silently with custom arguments, or hold `CapsLock` for ergonomic home-row arrows (`I/J/K/L`) and editing — with per-app profiles, OS-safe guardrails, and zero hooks when off. |
| **File Dialog Assistant** | Docks a quick-jump bar with Listary-style inline folder search directly onto Windows Open / Save As / Folder dialogs (including Tools3000's own dialogs), strictly protecting Save-As filenames from overwrite. |
| **File Locksmith** | Find out what is locking a stubborn file and unlock it safely — via Explorer right-click (optional `Shift + Right-click`), Search right-click, or the built-in File Locksmith page. Uses zero background RAM, leaves system files untouched, and cleans up its menu automatically when disabled. |
| **Scrolling Capture** | Auto-scroll seamless stitching for web pages, documents, and chats with live side preview, lossless head/tail trim, and in-place annotation. |
| **Precision Screenshot Markup** | `F1` snaps directly to windows and UI elements with pixel color picker, default dashed optical magnifier, 6 arrow styles, self-healing step badges, mosaic, sharing frames, decoupled auto-copy / auto-save finish actions, plus `Shift + F1` / `R` to reuse saved & recent capture regions. |
| **Desktop Pins & Pin Groups** | `F3` pins screenshots or clipboard content always-on-top with 120Hz GPU smooth zoom, opacity, click-through, color groups, and one-click snap-tiling; includes lossless cold compression & GPU texture unloading so even dozens of 4K or scrolling pins stay lightweight, with configurable auto Live Text recognition. |
| **50-Language Offline OCR & In-Place Translation** | Pure local auto-detect OCR across 50 languages (auto-detecting Latin/CJK/Japanese plus on-demand Korean, Cyrillic, Arabic, and Thai packs — on-demand lightweight language packs plus right-click per-image language switch); select/copy, highlight/underline, edit in place, extract tables/QR codes; plus **clean 1:1 in-place screenshot translation** (free dual channels + BYOK LLMs) with code protection and 0ms toggle. |
| **Screen Recorder & Auto-Zoom Studio** | Screen recording with keystroke overlay flows directly into Studio — automatic click-focus zoom, curated wallpapers, audio waveform timeline, and one-click export to **MP4**, **Discord / Slack / GitHub-ready compact GIF**, and **animated WebP**. |
| **Global Mouse Gestures** | Right-drag to switch tabs, navigate back, or close windows; pause-to-cancel enabled by default, smart app window switching without duplicate launches (even across Chrome profiles), instant trigger without releasing, screen-edge wheel volume/brightness, 8-second easter egg, fullscreen game bypass, and Lua scripting. |
| **Presenter, Remote Boost & Feedback** | Crisp keystroke OSD and double-`Ctrl` spotlight; remote desktop (`mstsc`, RustDesk, ToDesk) hotkey passthrough and one-key stuck-modifier recovery; built-in sidebar **Feedback** button with automatic local privacy redaction before exporting diagnostics. |
| **Picasa Photo Viewer (Rust Recreation · Optional)** | Lightweight Picasa-style image viewer recreated in Rust + Direct2D (**viewer only, not the full Google Picasa suite**). **Under 2 MB as a zero-dependency standalone executable** that works both inside Tools3000 and completely standalone on any Windows PC. Unchecked by default in the installer; enabling automatically associates all 41 supported image formats with classic Polaroid icons and a native dark/light Direct2D format manager. Alongside faithful cursor-anchored damped zoom, filmstrip wave, smooth close, and cross-dissolve slideshow animations, it **adds modern capabilities the original lacked**: native 4K High-DPI (100%–250%+) crispness, 60–240Hz VSync rendering, WebP / AVIF / HEIC / SVG / QOI / DDS / camera RAW decoding, animated GIF/WebP/APNG frame scrubbing, lossless horizontal/vertical flip, and 16-language UI. |

---

## Download & Install

### Option 1: Package Managers (Recommended)

- **Scoop (Available now — runs in true portable mode with settings persisted in `data/` across upgrades)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Official schema manifests included)**: Manifests for `Yy1.Tools3000` in [`packaging/winget/`](packaging/winget/) are automatically generated and verified with `winget validate` on every release. Once merged into `microsoft/winget-pkgs`, install directly via `winget install Yy1.Tools3000` (or validate locally with `winget install -m packaging/winget`).

### Option 2: Direct Download from GitHub Releases

Grab the latest release from **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Standard Installer (`Tools3000-vX.Y.Z-Setup.exe`)** — Recommended for daily use, with optional components, auto-start, and smooth in-place upgrades.
- **Portable Archive (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Extract and run with all config and data kept in the local folder, supporting one-click in-place hot updates inside `Settings -> About`.
- **Checksums (`SHA256SUMS.txt`)** — SHA-256 verification hashes for every release artifact.

> **System Requirements**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, with native `x64` and `ARM64` source & build support (GitHub Releases currently ships prebuilt `x64` installer and portable packages; ARM64 devices can build natively via the [Developer Guide](docs/DEVELOPER.md) or run the `x64` build directly). Built 100% natively in C++20 + Rust (GPUI 0.3.0 / Slint / Direct2D) with **zero Electron and zero WebView2 runtime dependencies**. The app UI natively supports 16 languages (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`), automatically following your Windows display language by default.

### Security Verification & Trust

Tools3000 is built for complete zero-black-box transparency (full details in **[SECURITY.md](.github/SECURITY.md)**):

1. **Official Distribution & SHA-256 Verification**: Download only from official channels (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/)**, or **Scoop** — avoid third-party repacked mirrors/cloud drives) and verify against `SHA256SUMS.txt` in PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **VirusTotal Public Inspection**: Paste any artifact's SHA-256 into **[VirusTotal](https://www.virustotal.com/)** (or open the direct hash links in Release notes) to inspect multi-engine scan results publicly.
3. **Code Signing Policy (SignPath Foundation)**:
   - Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
   - **Build Provenance**: Publicly signed releases are built transparently from this repository's source code on GitHub-hosted Actions runners ([`.github/workflows/release.yml`](.github/workflows/release.yml)).
   - **Team Roles**:
     - **Committers and reviewers**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Approvers**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Privacy Policy**: See **[PRIVACY.md](docs/PRIVACY.md)** — core features run strictly locally with zero PII, zero device IDs, and zero behavioral tracking; all optional outbound requests (update checks, user-triggered translation/OCR model downloads, optional WebDAV/S3 sync) are fully documented and can be disabled in Settings for 100% offline operation.
   - *SmartScreen Notice*: While the SignPath production certificate rollout is completing or immediately after a fresh release before SmartScreen reputation accumulates, Windows may show an "Unknown publisher" prompt. Verify `SHA256SUMS.txt` and VirusTotal, then click **More info -> Run anyway**, or build from source via the **[Developer Guide](docs/DEVELOPER.md)**.
4. **Embedded SPDX SBOM**: Both the installer and portable archive ship with `SBOM.spdx.json` and `THIRD_PARTY_NOTICES.txt` documenting every dependency and license.
5. **Anti-Malware Comment Policy (No PowerShell One-Liners)**: Tools3000 maintainers will **never** ask you in GitHub Issue or Discussion comments to press `Win+R` or run an external PowerShell one-liner (such as `irm ... | iex` or obfuscated "clear UI cache" commands). Any such comment is automated malware spam — do **not** run it and report it immediately.

---

## Why I Built Tools3000

I have been a heavy **Everything** user for over ten years. For screenshots and desktop pins, I bounced across **Greenshot**, **FastStone Capture**, **ShareX**, and **Snipaste** as I needed element snapping, scrolling capture, magnifier callouts, and fast offline OCR. For clipboard history and snippets I ran **Ditto** and **AutoHotkey**, for mouse gestures I went from **WGestures** to **StrokesPlus**, and I cycled through plenty of screen recorders along the way — even giving Microsoft **PowerToys** a serious try in between, yet it still missed several daily essentials, leaving me back with a crowded row of separate background apps.

Image viewers were another long-standing frustration: third-party freeware viewers were increasingly packed with pop-up ads or heavy frameworks, and after Google discontinued **Picasa**, I tried **FastStone Image Viewer** and even **Void Image Viewer** (from the Everything author) — yet none felt quite as fluid and effortless as classic Picasa on modern 4K displays. While building Tools3000, I decided to recreate the lightweight Picasa Photo Viewer in Rust + Direct3D 11 (under 2 MB, zero external dependencies, usable completely standalone) and fill in the modern formats (AVIF, HEIC, WebP, SVG, RAW) and High-DPI capabilities the classic original never had.

One day I looked at the row of icons sitting in my Windows system tray and thought: **what if all of these lived in a single native app without Electron bloat?** On top of tray clutter and conflicting global hooks, small daily annoyances kept nagging at me — built-in Windows OCR struggled on mixed-language technical screenshots, and my gesture tool occasionally left stuck overlay artifacts on screen until restarted. With modern tooling making ambitious solo systems projects practical, I rolled up my sleeves and built **Tools3000** as one cohesive C++20 + Rust suite.

To be completely transparent with new users: I have been **dogfooding Tools3000 daily for 4 months**, progressively adding features and fixing issues as they came up. Early on I kept the old apps running as fallbacks whenever something broke; **today, my system tray is finally clean — Tools3000 is the only one left running.**

Of course, real-world Windows setups are endlessly varied and new edge cases will inevitably appear. In the AI era, improving open-source tools together is easier than ever — whether you **[open an issue](https://github.com/yuan278501381/Tools3000/issues)** to report a bug or **co-create via Pull Requests**, your feedback and contributions are warmly welcome.

---

## What It Replaces

Dedicated single-purpose tools each excel at deep niche workflows. Tools3000 is built to cover 90%+ of everyday desktop tasks inside **one consistent, ad-free, GPL-3.0 open-source native app**, while staying honest about where specialized tools still shine:

<p align="center">
  <img src="docs/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs Competitors: 3-State Active Workload Memory Lifecycle (T0 -> Peak -> +30s & +60s)" width="100%" />
</p>

> **Explore Interactively**: Open the **[11-App Comparison Hub & Stack RAM Calculator](https://tools3000.org/compare.html?lang=en)** (supports Private WS / Commit dual metrics, 1v1 head-to-head duels, and one-click filtering for competitor unique edges), or read the **[Full Hardware Benchmark & 11-App Matrix Report](docs/BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>View 8-Category Replacement & Honest Boundary Visual Map</b></summary>
> <br />
> <img src="docs/images/compare/feature-landscape-en.svg" alt="Tools3000 8-Category Feature Landscape and Honest Boundaries" width="100%" />
> </details>

| Classic Utility | Everyday Workflows Covered by Tools3000 | When to Keep the Dedicated Tool |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` millisecond NTFS filename, phonetic, `bm:` browser bookmarks, and `content:` full-text document search, plus a 350 KB pure Rust CLI / MCP server — starting strictly on demand | When you need HTTP/ETP network file servers, full EXIF/media property column indexing, or legacy scripts tied to `es.exe` syntax |
| **Ditto / Windows `Win + V` Clipboard** | `Alt + V` pure Rust atomic persistent clipboard history (survives reboots) with `Shift / Ctrl` ordered merge-paste & batch delete, HTML/RTF rich text, custom groups, inline edit, and `Alt + 1..9` instant paste | When you need real-time LAN clipboard sync across multiple PCs or cloud-synced clipboard roaming |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` region capture & markup, dashed magnifier, scrolling capture, `F3` 120Hz grouped desktop pins (lossless 4K RAM cap), 1:1 in-place screenshot translation, and fast 16-language UI, 50-language local offline OCR with in-place text editing (for translation & demo redaction) | When you rely on Snipaste's ultra-specialized legacy GUI element snapping or custom CLI screenshot chains |
| **WGestures / StrokesPlus** | Right-drag gestures for tabs/back/close, instant trigger without release, screen-edge wheel volume, hot corners, fullscreen game bypass, and Lua scripting | When you need multi-button chord gestures (e.g., left-hold + right-gesture), intricate window-region conditions, or years of recorded macros |
| **ShareX / Screen Studio** | Screen recording, keystroke overlay, instant auto-zoom Studio (waveform trimming & cursor auto-zoom), exporting MP4, Discord/Slack/GitHub compact GIF, and animated WebP | When you need 80+ cloud/S3/FTP/Webhook auto-upload workflows or heavily customized FFmpeg post-capture pipelines |
| **Picasa Photo Viewer / FastStone / Windows Photos** | Optional under-2 MB zero-dependency Rust recreation of the classic lightweight Picasa viewer (also works completely standalone), bringing faithful animations plus 4K High-DPI, WebP/AVIF/HEIC/SVG/RAW, and lossless flip | When you need full Google Picasa album catalog management, face recognition, or dedicated batch RAW editing |
| **Listary Dialog Jump / PowerToys File Locksmith** | Listary-style inline folder search in Windows Open/Save and internal dialogs (protecting Save-As filenames); zero-RAM File Locksmith via Explorer right-click or built-in page | Full Listary custom launcher action workflows or deep kernel handle forensics |
| **Espanso / Beeftext / AutoHotkey Snippets** | Built-in native Text Expander (ready out of the box, zero hooks when off) with immediate/boundary triggers, date/clipboard/cursor macros, password-manager auto-skip, live sandbox, and JSON import/export | Complex YAML form dialogs, shell-command dynamic output, or cross-platform Linux/macOS config sync |
| **PowerToys FancyZones & Workspaces / AltTab** | Opt-in native Rust + Slint Fluent Window Manager (0 VRAM, 0 RAM when off): dual-layer SnapZones + magnetic 1:1 canvas, red-frame Workspaces capture with desktop shortcuts, freely resizable `Alt+Tab` (`1–9` &amp; search) + standalone `Alt+``, and zero-lag pin/focus borders | Complex PowerToys ecosystem utilities beyond windowing, or deep tiling-WM scripting like GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Opt-in visual Keyboard Remapper (key/shortcut remap, silent program+args launcher &amp; `Caps+IJKL` leader) with per-app profiles (0 hooks when off) | Full programmatic keyboard macro languages or firmware-level QMK/VIA remapping |


<details>
<summary><b>Expand Full 28-Feature Granular Replacement Matrix &amp; Honest Boundaries (Click to view)</b></summary>
<br />

> Every one of these 28 capabilities toggles independently (off = 0 processes, 0 hooks, 0 RAM). You can also search and filter interactively in the **[28-Feature Parity Workbench](https://tools3000.org/compare.html?lang=en#atomic)**.

| Domain | Granular Capability | Common Standalone Tools | Tools3000 Implementation &amp; Honest Verdict (Free &amp; GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Search &amp; Preview | **1. Instant Full-Disk File Search** | Everything / Listary | `Alt+Space` 3.08M NTFS MFT live search (190 MB Commit, 0 MB sleep); keep Everything for HTTP/ETP LAN server or non-NTFS drives |
| Search &amp; Preview | **2. Full-Text Document Search** | Agent Ransack / Everything 1.5 | `content:` Rust SIMD scan inside PDF, Office &amp; code with zero cloud hydration (Direct Replace) |
| Search &amp; Preview | **3. App, Bookmark &amp; Command Launcher** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` unified apps, 37 system commands &amp; offline Chromium bookmarks with real Favicons (Direct Replace) |
| Search &amp; Preview | **4. File Dialog `Ctrl+G` Quick Jump** | Listary Pro / QuickSwitch | Jump to active folders (`Ctrl+G`) or search directories inline (`Ctrl+Shift+G`) in Open/Save dialogs without overwriting filenames (Free vs Paywall) |
| Search &amp; Preview | **5. Spacebar QuickLook Preview** | QuickLook / PowerToys Peek | Zero-plugin RAW/PSD/CAD/3D/Fonts/ZIP/PDF, exits to 14.5 MB (42.8x leaner than Peek); keep QuickLook for `.qlplugin` or DOpus/TC hooks |
| Search &amp; Preview | **6. 350 KB Local AI MCP Server &amp; CLI** | `es.exe` / Node.js MCP | Zero-dependency Rust binary connecting Claude, Cursor &amp; Windsurf to local files/text while blocking `.ssh`/`.env` (Opt-In) |
| Capture &amp; OCR | **7. Precision Capture &amp; Pinned Regions** | ShareX / Greenshot / Snipaste | `F1` smart UI snap, 8 color formats, dashed magnifier, `Shift+F1` repeat &amp; pinned region presets (Direct Replace) |
| Capture &amp; OCR | **8. 15 Vector Markups &amp; Beauty Frames** | Snipaste PRO / ShareX / CleanShot X | 6 arrow styles, auto-healing steps, OpenCV erase, in-place text edit &amp; Canvas/macOS window frames free (Free vs Paywall) |
| Capture &amp; OCR | **9. Scrolling Long Screenshot** | ShareX / FastStone Capture / Snagit | Auto + manual stitching, sticky-header stripping, disk OOM guard &amp; lossless top/bottom trim (Direct Replace) |
| Capture &amp; OCR | **10. 120Hz Desktop Pins &amp; 8-Way Resize** | Snipaste / PowerToys Crop &amp; Lock | `F3` 120Hz zoom + 8-way edge/corner resize, click-through ghost mode, -94% 4K cold RAM &amp; Live Text (Direct Replace) |
| Capture &amp; OCR | **11. 32-Color Pin Groups &amp; Auto-Tile** | Snipaste | Organize pins into 32 color groups with top bar instant toggle &amp; 1-click magnetic tiling (Direct Replace) |
| Capture &amp; OCR | **12. 50-Language Offline OCR** | PowerToys Text Extractor / Capture2Text | Local PP-OCRv6 (GPU/CPU 3-tier failover) + table rebuild free; keep specialist tools for OCR-to-Word or LaTeX math |
| Capture &amp; OCR | **13. 1:1 In-Place &amp; `Alt+X` Quick Translate** | DeepL Desktop / Crow Translate | Key-free dual channels + BYOK (OpenAI/DeepSeek/Ollama/DeepL), clean 1:1 overlay with code protection &amp; zero-WebView `Alt+X` (Free vs Paywall) |
| Studio &amp; Presenter | **14. Screen Recorder &amp; Compact GIF/WebP** | ShareX / ScreenToGif / LICEcap | Watermark-free MP4, Discord/Slack/GitHub-ready compact GIF &amp; WebP (exits at 5.1–10.5 MB); pair ShareX for 80+ auto-upload hosts |
| Studio &amp; Presenter | **15. Auto-Zoom Screen Studio** | FocuSee ($199) / Screen Studio | Critically-damped spring follow, 3D tilt, 49 backdrops, waveform trim, offline SRT &amp; 0 MB VRAM leak; keep FocuSee for webcam PiP AI cutout/hosted links |
| Studio &amp; Presenter | **16. Live Presenter Zoom (`Double Ctrl`) &amp; Spotlight** | Sysinternals ZoomIt / Find My Mouse | Smooth 2.2x live zoom where clicking &amp; typing keep working + spotlight &amp; click ripples preserved in PowerPoint slideshows (Direct Replace) |
| Studio &amp; Presenter | **17. Native Direct2D Keycast OSD** | Keyviz / Carnac | Ultra-light native D2D OSD (vs Keyviz 206 MB WebView2), auto-docks in recording area &amp; PPT-safe; keep Keyviz for 3D mechanical keycaps |
| Gestures &amp; Input | **18. Global Mouse Gestures &amp; Edge Wheel** | WGestures 2 / StrokesPlus.net | Multi-button gestures, pause-to-cancel, screen-edge wheel volume/brightness &amp; 0ms right-click bypass in 33 CAD/3D apps (Free vs Paywall) |
| Gestures &amp; Input | **19. Gesture Lua Automation Scripting** | StrokesPlus.net / AutoHotkey | Full local Lua scripting engine bound directly to gestures for multi-step macros &amp; CLI flows — 100% free (Free vs Paywall) |
| Gestures &amp; Input | **20. Persistent Clipboard History (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Atomic Rust persistence, clean `Win+V` takeover, zero-focus-loss rename paste, drag-paste &amp; image OCR; keep Ditto for LAN P2P Friends sync |
| Gestures &amp; Input | **21. Visual Text Expander (15 Macros)** | Espanso / Beeftext / TextExpander | Visual GUI (zero YAML), 15 dynamic macros, live sandbox &amp; password-manager skip; keep Espanso for Forms/Shell stdout/regex |
| Gestures &amp; Input | **22. Keyboard Remapper &amp; CapsLock Layer (Opt-In)** | AutoHotkey / PowerToys Keyboard | Visual key/shortcut remapping, silent CLI/app launcher &amp; `Caps+IJKL` leader with per-app profiles and 0 hooks when off (Direct Replace) |
| Window Suite | **23. SnapZones Magnetic Tiling** | PowerToys FancyZones / AquaSnap | Opt-in Rust+Slint (0 VRAM, 0 RAM off): dual-layer SnapZones, 30.2 MB exit vs FancyZones 247.1 MB (8.2x leaner) (Direct Replace) |
| Window Suite | **24. Workspaces Snapshot &amp; Quick Hub** | PowerToys Workspaces | Folder &amp; IDE-project aware capture, pinnable quick hub &amp; desktop shortcuts, 17.0 MB exit (14.5x leaner) (Direct Replace) |
| Window Suite | **25. Fluent `Alt+Tab` &amp; `Alt+`` Switcher** | AltTab / Window Hopper | Dual-pane DWM live preview, instant search, `1–9` jump, full UWP support &amp; same-app `Alt+`` (Direct Replace) |
| Viewer &amp; System | **26. Standalone `<2 MB` Photo Viewer** | IrfanView / ImageGlass / FastStone / Picasa | Zero-dep Rust+D2D Picasa remake usable standalone — 4K sharpness &amp; 41 formats (RAW/PSD/AVIF/SVG), zero ads (Direct Replace) |
| Viewer &amp; System | **27. Zero-Resident File Locksmith** | LockHunter / PowerToys File Locksmith | 0 idle processes until right-clicked to inspect locking processes and unlock stubborn files cleanly (Direct Replace) |
| Viewer &amp; System | **28. E2E Cloud Sync &amp; Remote Key Guard** | Paid cloud accounts / dotfiles | Account-free AES-256-GCM config/Lua sync (OneDrive/WebDAV/S3) + 1-key remote-desktop stuck modifier release |

</details>
---

## Default Shortcuts & Key Paths

All shortcuts can be customized in Settings with real-time conflict detection:

| Shortcut | Action |
| :--- | :--- |
| `Alt + Space` | Toggle instant search (supports `app:`, `cmd:`, `bm:`, `content:`; `Space` on a result opens instant preview) |
| `Alt + V` | Toggle persistent clipboard history (`Shift / Ctrl` ordered merge paste & `Alt + 1..9` instant paste; also in the tray menu) |
| `F1` / `Shift + F1` | Region screenshot, annotation & 1-click translation (`Shift + F1` repeats last region; `R` cycles saved/recent regions) |
| `F3` | Pin clipboard image or text always-on-top |
| Double-tap `Ctrl` | Toggle cursor spotlight |
| `Ctrl + Alt + Backspace` | Release stuck remote-desktop modifier keys (or double-tap right `Ctrl`) |

### Where to Find Features & Local Data

Full compatibility with install folders and Windows usernames containing Chinese, Japanese, Korean, Cyrillic, or accented characters:

| Feature / Resource | UI Entry / Standard Installer Path | Portable Archive Path |
| :--- | :--- | :--- |
| **Cloud & Sync-Folder Backup** | `System -> General -> Cloud & Sync Folder Backup` (OneDrive/Google Drive/Dropbox/iCloud/Nutstore auto-detect, WebDAV & S3 with optional AES-256-GCM E2E encryption) | Same (local credentials protected via Windows DPAPI; pre-restore safety snapshot saved automatically) |
| **Memory Policy Schedule** | `Insights & About -> Memory Policy` (read-only 10-rule schedule of on-demand suspension, idle unloading & auto-reclamation) | Same |
| **Pin Auto-OCR & Region Manager** | `Productivity -> Capture & Record -> Pin & Fixed Regions` (`Auto-Recognize Text When Pinning` toggle & pinned capture regions) | Same |
| **File Locksmith** | `System -> Modules` / `Productivity -> File Locksmith` / `Tray Control Center`; also via Explorer & Search right-click | Same (user-level menu only, zero background RAM, auto-cleaned when disabled) |
| **Search Icons / Live Watch / RAM Tiers** | `Productivity -> File Search` (Icon Style / Live Watch / Service Memory); Live toggle also in Search status bar | Same (bookmark icons read locally offline, zero network) |
| **50-Language Offline OCR Packs** | `Productivity -> OCR & Translation` / Pin right-click `OCR Language`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Persistent Clipboard Data** | Toggled in Tray Control Center; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Config & Diagnostic Logs** | `%LOCALAPPDATA%\Tools3000\config\config.json` & `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (sidebar **Feedback** auto-redacts usernames, IPs, emails & tokens locally) | `<app-dir>\data\config\` & `<app-dir>\data\logs\` |
| **Standalone CLI & Photo Viewer** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) & `Tools3000_Picasa_Viewer.exe` (standalone viewer) | `<app-dir>\tools3000-cli.exe` & `Tools3000_Picasa_Viewer.exe` |

---

## Privacy & Network Transparency

- **Local-First, Core Features Offline**: File indexing, full-text search, persistent clipboard history, offline OCR, annotations, and input stats run strictly on your machine — even offline. Outbound connections occur only for configurable update checks or features you explicitly trigger (translation, on-demand OCR pack downloads, optional WebDAV/S3 cloud sync).
- **Zero Personal Data, No Tracking, No Accounts**: No ads, no sign-in walls, **no IP logs, no device IDs/UUIDs, no cookies, and no behavioral/clickstream telemetry**. None of your files, filenames, clipboard items, OCR text, or keystrokes are ever uploaded.
- **Transparent Open-Source Update Gateway (3 Decoupled Low-Entropy Slots, Live-Inspectable In-App)**: To avoid anonymous GitHub API `403` rate limits while understanding real-world environments without device fingerprinting, update checks use our open-source [`api.tools3000.org`](infra/update-worker/) gateway with 3 physically decoupled opt-out `GET` requests (storing only single-dimension integer counts in D1, zero IP/ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Inspect your exact verbatim requests live or turn all counters off in 1 click inside **`Settings -> System -> General -> Privacy & Data Transparency`** (sends only parameter-free `GET /v1/latest` and 0 `/v1/env` or `/v1/mod` traffic), or disable auto update checks for 100% zero outbound traffic. Full field-by-field audit in **[PRIVACY.md](docs/PRIVACY.md)**.
- **Lightweight by Default**: Every module toggles independently, and the search service launches strictly on demand (`DEMAND_START`) to keep idle footprint minimal.
---

## Feedback & Co-Creation

- **Report a Bug**: The fastest way is inside the app — click **`Give Feedback`** in the bottom-left of the Settings sidebar (or **`Settings -> About -> Give Feedback`**). You can paste screenshots with `Ctrl + V`, and Tools3000 locally redacts usernames, emails, IPs, and tokens before exporting a diagnostic bundle (with the latest 1000 log lines) or pre-filling a GitHub Issue. You can also submit directly via the **[Bug Report template](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Share Ideas**: Propose features via **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** or join **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Co-Create**: Pull Requests (human or AI-assisted) are warmly welcome — see the **[Developer Guide](docs/DEVELOPER.md)** and **[Packaging Guide](packaging/README.md)**.

---

## Star History

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Acknowledgments

Tools3000 stands on the shoulders of remarkable open-source communities and projects:

- **Code Signing**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
- **Core Open-Source Libraries**: **[FFmpeg](https://ffmpeg.org/)** (with `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** & **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, and **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (full license texts and SBOM ship in every release as `THIRD_PARTY_NOTICES.txt` and `SBOM.spdx.json`).
- **Open AI Models (Optional On-Demand Downloads)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) & **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) for 16-language UI, 50-language local offline OCR, and **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) for optional smart inpainting.
- **Open-Source Inspirations**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) for interaction ideas behind the resizable dual-pane Quick Switch (`Alt+Tab`).

---

## Documentation & License

- **Development, Privacy & Security**: Contribution guide in **[CONTRIBUTING.md](.github/CONTRIBUTING.md)**; build & architecture in **[Developer Guide](docs/DEVELOPER.md)**; privacy & network transparency policy in **[PRIVACY.md](docs/PRIVACY.md)**; security policy in **[SECURITY.md](.github/SECURITY.md)**; release history on **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Code Signing**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
- **Acceptable Use**: Built-in text editing and image cleanup features are intended solely for legitimate documentation, translation, and demo privacy redaction — never for forging records, chats, financial statements, official documents, or removing third-party copyright watermarks (see **[SECURITY.md](.github/SECURITY.md)**).
- **License**: Released under the **[GNU GPL v3.0](LICENSE)** (with [Windows System & Runtime Linking Exception](LICENSE-EXCEPTION.md)).
- **Copyright**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
