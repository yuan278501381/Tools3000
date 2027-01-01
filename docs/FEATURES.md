# Tools3000 Full Feature Catalog, Live Demos & Replacement Matrix

**English** · [简体中文](i18n/FEATURES.zh-CN.md) · [Back to README](../README.md) · [Interactive Compare Hub](https://tools3000.org/compare.html?lang=en) · [40-Run Hardware Benchmark](BENCHMARK_AND_COMPARISON.md)

> Every capability in Tools3000 runs natively in **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** with zero Electron and zero WebView2 dependencies, and every module toggles independently (`Off = 0 processes, 0 hooks, 0 RAM`).

---

## Table of Contents

- [All 17 Core Modules](#all-17-core-modules)
- [Full Live Feature Demos (15 Animations)](#full-live-feature-demos-15-animations)
- [10 Classic Utilities Replaced & Honest Boundaries](#10-classic-utilities-replaced--honest-boundaries)
- [Full 28-Feature Granular Replacement Matrix](#full-28-feature-granular-replacement-matrix)
- [Default Shortcuts & Local Data Paths](#default-shortcuts--local-data-paths)

---

## All 17 Core Modules

| Module | Core Experience (v1.7.18 Pure Native) |
| :--- | :--- |
| **Instant File Search** | `Alt + Space` (optional `Win + S` takeover) searches millions of NTFS files, **NTFS directory mount-point volumes**, and **SMB/NAS network drives, UNC shares & custom folders** (offline-resilient snapshots with 0 network blocking during queries) in milliseconds, alongside **Quick Launch Hub** (custom multi-level shortcut directories), desktop/UWP apps (`app:`), 37 system commands (`cmd:env`, etc.), offline Chromium bookmarks with real local Favicons (`bm:`/`b:`), customizable Web Search engines, **Explorer Type-to-Search**, and full **Directory Opus 13 Everything 1.4 IPC** compatibility; features **Live Watch**, **3 RAM tiers** (down to 0 MB idle sleep), drag-to-reorder 6 categories, `Space` native GPUI QuickLook preview (Explorer / **Directory Opus 13** / **360 Desktop** / Coodesker), and a 350 KB CLI & read-only AI MCP server (`tools3000-cli.exe`). |
| **Document Content Search** | Prefix `content:` (or switch to on-demand full-text mode) to scan directly inside Word, Excel, PDF, PowerPoint, CAD, and source code with Rust SIMD extractors, highlighted context snippets, zero cloud-placeholder hydration, and one-click line copy. |
| **Persistent Clipboard History** | Press `Alt + V` (or native `Win + V` takeover without triggering the Start menu) for atomic Rust persistent history (5,000-item default retention, survives reboots) with two-tier deduplication, **Clipboard Recycle Bin (soft-delete undo)**, fixed-anchor protection, optional **per-category list density**, real color source app icons, compact Minimal Mode group bar, universal drag-to-paste across browsers/CLI/AI IDEs, zero-focus-loss rename paste, `Shift / Ctrl` ordered merge-paste, HTML/RTF rich text, inline editing, `Alt + 1..9` instant paste, and automatic password-manager exclusion. |
| **Native To Do & Microsoft To Do Sync** | Press `Alt + Shift + D` for a fast native GPUI To Do workspace featuring My Day, Important, Planned, custom lists, steps/subtasks, **dual-engine AI planning & task/step ledger**, due dates with background reminders, compact drawer layout, and lossless Microsoft To Do import/sync. |
| **Multi-Engine Translator Window** | Press `Alt + Shift + T` for a standalone native GPUI translator with free-text input, clipboard auto-listen, concurrent 1–4 engine side-by-side comparison, native **Anthropic Claude** & BYOK LLMs (OpenAI / DeepSeek / Ollama / DeepL), 6 AI prompt presets + custom Glossary, word dictionary cards, offline system TTS, translation history & vocabulary vault (CSV / Anki export), plus opt-in Selection Translate icon and Triple-Space in-place translation. |
| **Action Workflows 2.0 & Per-App Super Panel** | Strongly-typed 4-stage visual workflow builder (draggable floating editor + 1-click starter templates + script stdin templates) and **per-app context Super Panel**: **all region workflows deliver in one shot on mouse release** (hold `Alt` to stop at the markup bar), bind card-level **`Alt + Left-Drag` / modifier+mouse transparent triggers** or dedicated global hotkeys, and test pipelines in a side-by-side **Live Workflow Sandbox** with zero clipboard pollution. |
| **Text Expander** | Type short triggers (e.g. `;date`, `;now`, `;sig`) in any Windows app to expand phrases, 15 dynamic macros (`{{date+Nd}}`, localized `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, clipboard & `{{cursor}}`), **wildcard / regex dynamic triggers**, and **external script / command stdout execution**; supports CJK fullwidth/halfwidth punctuation matching, password-manager auto-pause, Windows clipboard privacy flags, and zero hooks/RAM when off. |
| **Window Manager Suite (Opt-In · 0 RAM Off)** | Standalone Rust + Slint Fluent engine (0 VRAM, 0 process & 0 RAM when off): dual-layer **SnapZones** with proportional 1:1 canvas, 0–9 hotkeys & FancyZones-style mouse-wheel layout switching while dragging; **Workspaces** 4px crimson-frame capture with post-launch placement verification & `.lnk` shortcuts; freely resizable **Quick Switch (`Alt+Tab` & `Alt+``)** with `1–9` jump & search; plus zero-lag focus/always-on-top borders. |
| **Mouse & Keyboard Remapper (Opt-In)** | Visually remap single keys, shortcuts, **mouse buttons & `F13–F24` extended keys**, launch executables/CLI tools silently with custom arguments (with Activate-First support), or hold `CapsLock` for ergonomic home-row navigation (`I/J/K/L`) — with **multi-app remap groups**, OS-safe guardrails, and zero hooks when off. |
| **File Dialog Assistant** | Docks a quick-jump bar (`Ctrl + G` / `Ctrl + Shift + G`) with Listary-style inline folder search directly onto Windows Open / Save As / Folder dialogs, **WPS custom file dialogs**, and WinRAR extraction dialogs, strictly protecting Save-As filenames from overwrite. |
| **File Locksmith (Zero-Resident)** | Inspect which processes lock a stubborn file or folder and release locks cleanly via Explorer right-click (optional `Shift + Right-click`), Search right-click, or the built-in File Locksmith page. Consumes 0 background RAM and auto-cleans its HKCU menu when disabled. |
| **Scrolling Capture 2.0 & Collage Workbench** | Panoramic filmstrip dock supporting **vertical, horizontal & omni-directional backtrack-and-fill**, 4-edge static sidebar/header suppression, live **viewport radar**, zero-switch instant delivery on Confirm/Copy/Pin/Save, crisp 420px HiDPI preview, outer-ear scissor crop handles with 1:1 original-resolution cut-line loupe, 3-speed auto-scroll, disk OOM guard, `Ctrl + Z` undo, plus a native **Collage Workbench** for multi-image layouts. |
| **Precision Capture & Markup** | `F1` smart UI element snapping with HDR tone mapping, dual-theme frosted glass UI, CAD-safe capture, double-click copy while annotating, custom filename templates, dashed optical magnifier, 6 arrow styles (including **Solid & Hollow Tapered Arrows**), Freehand Brush mosaic/blur/AI inpaint, Smart Eraser (50-step Undo/Redo), high-contrast white-on-dark default text, Figma/macOS crisp cursors, smart HUD avoidance, **thin-line (4px/6px), manual slider, minimal frame & Torn Edge Beauty Shells**, and persistent Capture History. |
| **Desktop Pins, Pin Groups & GIF Playback** | `F3` always-on-top pins with 120Hz smooth zoom, **`Alt + Wheel` 1% fine scaling**, **PS-grade borderless mode**, **in-place re-annotation**, 8-way resize, 32 color groups & auto-tile, lossless 4K cold RAM compression, **Pin Recycle Bin (`Shift + F3`)**, **automatic crash recovery (WAL snapshots)**, native OLE drag-out PNG/GIF files, `rgb()`/`hsl()` color swatch pins, in-pin color picker (`C`) & crop (`K`), and native multi-frame **Animated GIF playback**. |
| **50-Language Offline OCR & Vision OCR** | Local PP-OCRv6 auto-detect OCR across 50 languages (with fast cold-start, **slow-GPU auto-demotion**, compute backend & idle residency control, **text-pane 1-click translation**, table Markdown/CSV export, red-stamp removal, and 20-entry OCR history) plus opt-in **Custom OpenAI-Compatible Multimodal Vision OCR** with automatic fallback; paired with **1:1 in-place screenshot translation** (hold `Space` to peek original, double-click blocks to edit, 1-click Copy/Save translated image). |
| **Screen Recorder & Auto-Zoom Studio** | Watermark-free screen recording with keystroke overlay & Studio-style countdown flows straight into the **1px hairline seamless dual-theme Studio** (with **automatic crash recovery**) — critically-damped cursor-follow zoom, 3D tilt, 49 backdrops, audio waveform trimming, offline SRT captions, and one-click export to **MP4**, **Discord/Slack/GitHub compact GIF** (with 1-click GIF pinning), and **animated WebP**. |
| **Global Mouse Gestures, Hot Corners, Presenter & Picasa Viewer** | Multi-button gestures, **bounding-box gesture capture**, full 3-position **Rocker Gestures** (`R+L`, `L+R`, `R+M`) with 4 presets, pause-to-cancel, 33 CAD/3D 0ms bypass, screen-edge wheel, **8-zone multi-monitor Hot Corners & Edges (Studio Display stage)**, `SendText` & fast `t3k.*` Lua scripting; plus `Double-Ctrl` 2.2x live zoom, inline text notes on Live Screen Annotator, native D2D Keycast, Remote Boost, and optional standalone `<2 MB` Rust + Direct2D **Picasa Photo Viewer** (41 formats, **native printing**, `Ctrl+Shift+O` OCR). |

---

## Full Live Feature Demos (15 Animations)

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Millisecond search across files, apps, commands, and real-Favicon bookmarks with Spacebar QuickLook" width="100%" /><br />
      <sub><b>1. Instant Search &amp; Spacebar Preview</b> · Native app icons, real offline bookmark Favicons, Live Watch &amp; archive/font preview</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="50-language offline OCR, Live Text selection, and in-place text editing" width="100%" /><br />
      <sub><b>2. 50-Language Offline OCR &amp; Live Text</b> · Auto-detects EN/CJK/JA/KO/RU/ES/PT locally; select, annotate, or edit in place</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Clean 1:1 in-place screenshot translation with code protection" width="100%" /><br />
      <sub><b>3. In-Place 1:1 Screenshot Translation</b> · Zero-config dual free channels + BYOK LLMs, clean 1:1 overlay, code protection &amp; 0ms toggle</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Screen recording and auto-zoom Studio" width="100%" /><br />
      <sub><b>4. Screen Recorder &amp; Auto-Zoom Studio</b> · Smart cursor-follow zoom, export MP4, Discord/Slack/GitHub compact GIF &amp; animated WebP</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Persistent clipboard history with drag-paste and Shift/Ctrl ordered merge paste" width="100%" /><br />
      <sub><b>5. Persistent Clipboard History (Alt + V)</b> · Survives reboots, color app icons, universal browser/CLI drag-paste &amp; ordered merge paste</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="System-wide Text Expander: instant snippet expansion, dynamic macros, and zero clipboard pollution" width="100%" /><br />
      <sub><b>6. Native Text Expander</b> · Type <code>;date</code> or <code>;sig</code> anywhere for instant expansion with 15 dynamic macros &amp; password-manager guard</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="File Dialog Assistant with Listary-style inline search and jump" width="100%" /><br />
      <sub><b>7. File Dialog Assistant</b> · Listary-style inline folder search in Windows &amp; Tools3000 dialogs without overwriting Save-As names</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="File Locksmith with zero-RAM right-click and tray switch" width="100%" /><br />
      <sub><b>8. File Locksmith</b> · Zero-RAM right-click, dedicated page picker &amp; one-click lock release</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Scrolling capture with live preview and lossless trim" width="100%" /><br />
      <sub><b>9. Scrolling Capture</b> · Auto-scroll seamless stitching with live sidebar preview, 1:1 cut-line loupe &amp; lossless head/tail trim</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Precision screenshot annotation and dashed magnifier" width="100%" /><br />
      <sub><b>10. Precision Screenshot Markup</b> · Smart element snapping, dashed optical magnifier, smart eraser, privacy mosaic &amp; saved region presets</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Grouped desktop pins with quick switching and snap tiling" width="100%" /><br />
      <sub><b>11. Desktop Pins &amp; Pin Groups</b> · F3 always-on-top pins with 32 color groups, 4K lossless RAM compression &amp; one-click tiling</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Full-text document content search with one-click line copy" width="100%" /><br />
      <sub><b>12. Document Content Search</b> · Search inside PDF, Word, Excel, and source code with highlighted context</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Native Window Manager Suite: SnapZones tiling, Workspaces red-frame capture, and Fluent Alt+Tab switcher" width="100%" /><br />
      <sub><b>13. Native Window Manager (Opt-in)</b> · SnapZones magnetic 1:1 tiling, wheel layout switching, Workspaces capture &amp; Fluent Alt+Tab / Alt+`</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Keyboard Remapper unified key/shortcut remapping, silent CLI launcher, and CapsLock leader navigation" width="100%" /><br />
      <sub><b>14. Keyboard Remapper (Opt-in)</b> · Key/shortcut remaps, silent CLI/app launch &amp; CapsLock + IJKL leader with per-app profiles</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Standalone <2 MB Photo Viewer (Rust Picasa Remake)" width="100%" /><br />
      <sub><b>15a. Standalone &lt;2 MB Photo Viewer</b> · Zero-dependency Rust+D2D viewer · 4K crisp, 41 formats (RAW/PSD/AVIF/SVG) &amp; Ctrl+Shift+O OCR</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Double-Ctrl live interactive zoom, spotlight and native Direct2D keystroke overlay" width="100%" /><br />
      <sub><b>15b. Live Presenter Zoom &amp; Keycast (Double Ctrl)</b> · Smooth 2.2x interactive zoom where clicking &amp; typing keep working + spotlight &amp; PPT-safe Keycast</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Global mouse gestures and screen-edge wheel volume control" width="68%" /><br />
      <sub><b>Bonus: Global Mouse Gestures &amp; Rocker Gestures</b> · Pause-to-cancel, 3-position rocker gestures, profile-aware switching &amp; edge wheel</sub>
    </td>
  </tr>
</table>

---

## 10 Classic Utilities Replaced & Honest Boundaries

Dedicated single-purpose tools excel at deep niche workflows. Tools3000 covers 90%+ of everyday desktop tasks inside **one consistent, ad-free, GPL-3.0 open-source pure-native app**, while remaining candid about when to keep a specialized utility:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs Competitors: 3-State Active Workload Memory Lifecycle (T0 -> Peak -> +30s & +60s)" width="100%" />
</p>

<details>
<summary><b>View 8-Category Replacement &amp; Honest Boundary Visual Map</b></summary>
<br />
<img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Tools3000 8-Category Feature Landscape and Honest Boundaries" width="100%" />
</details>

| Classic Utility | Everyday Workflows Covered by Tools3000 | When to Keep the Dedicated Tool |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` / `Win + S` millisecond NTFS + **SMB/NAS/UNC & mount-point** filename search, **Directory Opus 13 Everything 1.4 IPC**, phonetic, `bm:` browser bookmarks, Web Search, Quick Launch Hub, and `content:` full-text document search, plus a 350 KB pure Rust CLI / MCP server — starting strictly on demand | When you need HTTP/ETP network file servers, EFU file lists, full EXIF/hash pre-indexing, or legacy scripts tied to `es.exe` syntax |
| **Ditto / Windows `Win + V` Clipboard** | `Alt + V` / `Win + V` pure Rust atomic persistent clipboard history (5,000 items, survives reboots) with two-tier deduplication, **Recycle Bin undo**, per-category density, `Shift / Ctrl` ordered merge-paste, HTML/RTF rich text, collection groups, inline edit, and `Alt + 1..9` instant paste | When you need real-time LAN P2P clipboard sync (`Friends`) across multiple PCs or ChaiScript automation |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` region capture & markup (thin/torn Beauty Shells), dashed magnifier, **Scrolling Capture 2.0 (omni backtrack)** & **Collage Workbench**, `F3` 120Hz borderless/grouped pins (in-place re-annotation, GIF playback, crash recovery & recycle bin), 1:1 in-place screenshot translation, and 50-language offline OCR + opt-in Vision OCR | When you rely on Snipaste's macOS/Linux cross-platform parity, legacy GUI sub-control snapping, or custom CLI screenshot chains |
| **WGestures / StrokesPlus** | Right-drag, **bounding-box capture** & 3-position rocker gestures, pause-to-cancel, modifier temporary bypass, screen-edge wheel volume, **8-zone multi-monitor Hot Corners**, 33 CAD/3D 0ms bypass, fullscreen game bypass, and `t3k.*` Lua scripting | When you need multi-modal bump/draw friction edges or years of recorded legacy StrokesPlus scripts |
| **ShareX / Screen Studio / FocuSee** | Screen recording, keystroke overlay, seamless dual-theme auto-zoom Studio (**with crash recovery**, waveform trimming & cursor auto-zoom), exporting MP4, Discord/Slack/GitHub compact GIF, and animated WebP — 100% watermark-free | When you need 80+ cloud/S3/FTP/Webhook auto-upload workflows, webcam PiP AI cutout/teleprompter, or hosted video links |
| **Picasa Photo Viewer / FastStone / Windows Photos** | Optional under-2 MB zero-dependency Rust recreation of the classic lightweight Picasa viewer (works completely standalone), with faithful animations plus 4K High-DPI, 41 formats (RAW/PSD/AVIF/HEIC/SVG), **native printing**, lossless flip & built-in OCR | When you need full Google Picasa album catalog management, face recognition, or dedicated batch RAW editing |
| **Listary Dialog Jump / PowerToys File Locksmith** | Listary-style inline folder search in Windows Open/Save, **WPS**, WinRAR & internal dialogs (protecting Save-As filenames) plus **Explorer Type-to-Search**; zero-RAM File Locksmith via Explorer right-click or built-in page | Full Listary external action plugin ecosystem or deep kernel-driver handle forensics |
| **Espanso / Beeftext / AutoHotkey Snippets** | Built-in native Text Expander (zero hooks when off) with immediate/boundary triggers, 15 dynamic macros, **wildcard/regex dynamic triggers**, **external script/command stdout execution**, CJK punctuation matching, password-manager auto-skip, live sandbox, and JSON import/export | Complex interactive YAML form dialogs or Linux/macOS cross-OS config sync |
| **PowerToys FancyZones & Workspaces / AltTab** | Opt-in native Rust + Direct2D/DComp Window Manager inside `Tools3000_Overlay.exe` (0 VRAM, 0 hooks & 0 RAM when off): dual-layer SnapZones with wheel layout switch, verified Workspaces capture with desktop shortcuts, resizable `Alt+Tab` (`1–9` & search) + `Alt+``, focus borders & GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Niche PowerToys system utilities (Mouse Without Borders, Hosts/Env editors) or i3-style dynamic tiling WMs like GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Opt-in visual **Mouse & Keyboard Remapper** (key/mouse/shortcut remap, **`F13–F24`**, silent program+args launcher & `Caps+IJKL` leader) with **multi-app groups**, plus **one-shot `Alt+Drag` Action Workflows** and 0 hooks when off | Full programmatic keyboard macro languages or firmware-level QMK/VIA remapping |

---

## Full 28-Feature Granular Replacement Matrix

> Every one of these 28 capabilities toggles independently (`Off = 0 processes, 0 hooks, 0 RAM`). You can also search and filter interactively in the **[28-Feature Parity Workbench](https://tools3000.org/compare.html?lang=en#atomic)**.

| Domain | Granular Capability | Common Standalone Tools | Tools3000 Implementation & Honest Verdict (Free & GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Search & Preview | **1. Instant Full-Disk & NAS File Search** | Everything / Listary | `Alt+Space` / `Win+S` 3.08M NTFS MFT + **SMB/NAS/UNC & mount-point** live search + **DOpus 13 IPC** (190 MB Commit, 0 MB sleep); keep Everything for HTTP/ETP LAN server, EFU lists, or EXIF pre-indexing |
| Search & Preview | **2. Full-Text Document Search** | Agent Ransack / Everything 1.5 | `content:` Rust SIMD scan inside PDF, Office & code with zero cloud hydration (Direct Replace) |
| Search & Preview | **3. App, Bookmark, Quick Launch & Command Launcher** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` + **Quick Launch Hub** + **Explorer Type-to-Search** + Web Search unified apps, 37 system commands & offline Chromium bookmarks with real Favicons (Direct Replace) |
| Search & Preview | **4. File Dialog `Ctrl+G` Quick Jump** | Listary Pro / QuickSwitch | Jump to active folders (`Ctrl+G`) or search directories inline (`Ctrl+Shift+G`) in Open/Save, **WPS** & WinRAR dialogs without overwriting filenames (Free vs Paywall) |
| Search & Preview | **5. Spacebar QuickLook Preview** | QuickLook / PowerToys Peek | Pure-native GPUI zero-plugin RAW/PSD/CAD/3D/Fonts/ZIP/PDF/Office preview (**Explorer / DOpus 13 / 360 Desktop / Coodesker**); keep QuickLook for `.qlplugin` or TC hooks |
| Search & Preview | **6. 350 KB Local AI MCP Server & CLI** | `es.exe` / Node.js MCP | Zero-dependency Rust binary connecting Claude, Cursor & Windsurf to local files/text while blocking `.ssh`/`.env` (Opt-In) |
| Capture & OCR | **7. Precision Capture & Pinned Regions** | ShareX / Greenshot / Snipaste | `F1` smart UI snap, HDR tone mapping, 8 color formats, dashed magnifier, `Shift+F1` repeat, custom filename templates & pinned region presets (Direct Replace) |
| Capture & OCR | **8. 15 Vector Markups, Beauty Shells & Collage** | Snipaste PRO / ShareX / CleanShot X | Solid & Hollow Tapered Arrows, Smart Eraser, Freehand Brush mosaic/OpenCV erase, thin-line/torn-edge Beauty Shells & **Collage Workbench** free (Free vs Paywall) |
| Capture & OCR | **9. Scrolling Capture 2.0 (Omni Backtrack)** | ShareX / FastStone Capture / Snagit | Panoramic filmstrip dock, **vertical/horizontal/omni backtrack-and-fill**, 4-edge static stripping, live viewport radar, 1:1 cut-line loupe, 3-speed auto + lossless trim (Direct Replace) |
| Capture & OCR | **10. 120Hz Desktop Pins & Crash Recovery** | Snipaste / PowerToys Crop & Lock | `F3` 120Hz zoom, `Alt+Wheel` 1% scale, **borderless mode**, **in-place re-annotation**, GIF pin playback, OLE drag-out, Pin Recycle Bin (`Shift+F3`) & **WAL crash recovery** (Direct Replace) |
| Capture & OCR | **11. 32-Color Pin Groups & Auto-Tile** | Snipaste | Organize pins into 32 color groups with top bar instant toggle & 1-click magnetic tiling (Direct Replace) |
| Capture & OCR | **12. 50-Language Offline OCR & Vision OCR** | PowerToys Text Extractor / Capture2Text | Local PP-OCRv6 (slow-GPU auto-demotion, **text-pane 1-click translate**) + table Markdown/CSV + opt-in Custom Multimodal Vision OCR (Direct Replace) |
| Capture & OCR | **13. 1:1 In-Place, `Alt+X` & Multi-Engine Translate** | DeepL Desktop / Crow Translate / Bob | Standalone GPUI translator (`Alt+Shift+T`, 1–4 engines, Claude/BYOK/Ollama/Glossary/Anki) + 1:1 screenshot overlay & `Alt+X` quick translate (Free vs Paywall) |
| Studio & Presenter | **14. Screen Recorder & Compact GIF/WebP** | ShareX / ScreenToGif / LICEcap | Watermark-free MP4, Discord/Slack/GitHub compact GIF (1-click pin) & WebP; pair ShareX for 80+ auto-upload hosts |
| Studio & Presenter | **15. Auto-Zoom Screen Studio** | FocuSee ($199) / Screen Studio | Critically-damped spring follow, 3D tilt, 49 backdrops, waveform trim, offline SRT & 0 MB VRAM leak; keep FocuSee for webcam PiP AI cutout/hosted links |
| Studio & Presenter | **16. Live Presenter Zoom (`Double Ctrl`) & Spotlight** | Sysinternals ZoomIt / Find My Mouse | Smooth 2.2x live zoom where clicking & typing keep working + spotlight & click ripples preserved in PowerPoint slideshows (Direct Replace) |
| Studio & Presenter | **17. Native Direct2D Keycast OSD** | Keyviz / Carnac | Ultra-light native D2D OSD (vs Keyviz 206 MB WebView2), auto-docks in recording area & PPT-safe; keep Keyviz for 3D mechanical keycaps |
| Gestures & Input | **18. Global Mouse & Rocker Gestures** | WGestures 2 / StrokesPlus.net | Multi-button & 3-position rocker gestures, pause-to-cancel, modifier temporary bypass, edge wheel & 0ms right-click bypass in 33 CAD/3D apps (Free vs Paywall) |
| Gestures & Input | **19. Gesture `t3k.*` Lua Automation Scripting** | StrokesPlus.net / AutoHotkey | Full local Lua scripting engine bound directly to gestures & hot corners for multi-step macros & CLI flows — 100% free (Free vs Paywall) |
| Gestures & Input | **20. Persistent Clipboard History (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Atomic Rust 5,000-item persistence, **Recycle Bin undo**, per-category density, clean `Win+V` takeover, zero-focus-loss rename paste & image OCR; keep Ditto for LAN P2P sync |
| Gestures & Input | **21. Visual Text Expander (Macros / Regex / Scripts)** | Espanso / Beeftext / TextExpander | Visual GUI (zero YAML), 15 dynamic macros, **wildcard/regex triggers & script stdout execution**, live sandbox & password-manager skip; keep Espanso for YAML Forms/cross-OS sync |
| Gestures & Input | **22. Mouse & Keyboard Remapper + Action Workflows (Opt-In)** | AutoHotkey / PowerToys Keyboard | Visual **mouse & keyboard remapping** (**multi-app groups**, `F13–F24`, `Caps+IJKL`), **per-app Super Panel** & **one-shot `Alt+Drag` workflows** with 0 hooks when off (Direct Replace) |
| Window Suite | **23. SnapZones Magnetic Tiling** | PowerToys FancyZones / AquaSnap | Opt-in pure Rust+D2D (0 VRAM, 0 RAM off): dual-layer SnapZones + mouse-wheel layout switching, 30.2 MB exit vs FancyZones 247.1 MB (Direct Replace) |
| Window Suite | **24. Workspaces Snapshot & Quick Hub** | PowerToys Workspaces | Folder & IDE-project aware capture with post-launch placement verification, pinnable quick hub & desktop shortcuts (Direct Replace) |
| Window Suite | **25. Fluent `Alt+Tab` & `Alt+`` Switcher** | AltTab / Window Hopper | Dual-pane DWM live preview, instant search, `1–9` jump, full UWP support & same-app `Alt+`` (Direct Replace) |
| Viewer & System | **26. Standalone `<2 MB` Photo Viewer** | IrfanView / ImageGlass / FastStone / Picasa | Zero-dep Rust+D2D Picasa remake usable standalone — 4K sharpness, 41 formats (RAW/PSD/AVIF/SVG) & `Ctrl+Shift+O` OCR, zero ads (Direct Replace) |
| Viewer & System | **27. Zero-Resident File Locksmith** | LockHunter / PowerToys File Locksmith | 0 idle processes until right-clicked to inspect locking processes and unlock stubborn files cleanly (Direct Replace) |
| Viewer & System | **28. E2E Backup (`.t3kpack`), Native To Do & Remote Guard** | Paid cloud accounts / Microsoft To Do | Account-free `.t3kpack` v2 configurable backup with AES-256-GCM (local/OneDrive/WebDAV/S3), native To Do (`Alt+Shift+D`) + remote stuck-modifier release |

---

## Default Shortcuts & Local Data Paths

All shortcuts can be customized in Settings with real-time conflict detection and high-risk system-key safety guardrails:

| Shortcut | Action |
| :--- | :--- |
| `Alt + Space` | Toggle instant search (supports `app:`, `cmd:`, `bm:`, `content:`, Web Search; `Space` opens native QuickLook) |
| `Alt + V` | Toggle persistent clipboard history (`Shift / Ctrl` ordered merge paste & `Alt + 1..9` instant paste; optional `Win + V` takeover) |
| `F1` / `Shift + F1` | Region screenshot, markup & 1-click translation (`Shift + F1` repeats last region; `R` cycles saved/recent regions) |
| `F3` / `Shift + F3` | Pin clipboard image/text/color always-on-top (`Shift + F3` restores closed pins from Pin Recycle Bin) |
| `Alt + Shift + D` | Toggle standalone native To Do workspace |
| `Alt + Shift + T` | Toggle standalone native Multi-Engine Translator window (`Alt + X` quick selection translate) |
| Double-tap `Ctrl` | Toggle live interactive presenter zoom / cursor spotlight |
| `Ctrl + Alt + Backspace` | Release stuck remote-desktop modifier keys (or double-tap right `Ctrl`) |

### Where to Find Features & Local Data

Full compatibility with install folders and Windows usernames containing Chinese, Japanese, Korean, Cyrillic, Arabic, or accented characters:

| Feature / Resource | UI Entry / Standard Installer Path | Portable Archive Path |
| :--- | :--- | :--- |
| **Configurable Backup (`.t3kpack` v2)** | `System -> General -> Backup & Sync` (local `.t3kpack` export/import, OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV & S3 with optional AES-256-GCM) | Same (credentials protected via Windows DPAPI; pre-restore safety snapshot saved automatically) |
| **Memory Policy Schedule** | `Insights & About -> Memory Policy` (4-tier on-demand suspension, idle unloading & auto-reclamation) | Same |
| **Pin Auto-OCR & Region Manager** | `Productivity -> Capture & Record -> Pin & Fixed Regions` | Same |
| **File Locksmith** | `System -> Modules` / `Productivity -> File Locksmith` / `Tray Menu`; Explorer & Search right-click | Same (HKCU menu only, 0 background RAM, auto-cleaned when disabled) |
| **Search Icons / Live Watch / RAM Tiers** | `Productivity -> File Search` (Icon Style / Live Watch / Service Memory / Category Reorder) | Same (bookmark icons read offline, zero network) |
| **50-Language Offline OCR Packs** | `Productivity -> OCR & Translation` / Pin right-click `OCR Language`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Persistent Clipboard & To Do Data** | `%LOCALAPPDATA%\Tools3000\clipboard\` & `%LOCALAPPDATA%\Tools3000\todo\` | `<app-dir>\data\clipboard\` & `<app-dir>\data\todo\` |
| **Config & Diagnostic Logs** | `%LOCALAPPDATA%\Tools3000\config\config.json` & `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` | `<app-dir>\data\config\` & `<app-dir>\data\logs\` |
| **Standalone CLI & Photo Viewer** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) & `Tools3000_Picasa_Viewer.exe` | `<app-dir>\tools3000-cli.exe` & `Tools3000_Picasa_Viewer.exe` |

---

Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors · Released under the [GNU GPL v3.0](../LICENSE).
