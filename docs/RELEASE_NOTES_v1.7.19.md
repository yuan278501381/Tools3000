# Tools3000 v1.7.19 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.19** (compared against **v1.7.18**). This release delivers a ground-up **Multi-Monitor Hardware-Accelerated Capture Overlay**, **Smart Folded Pin Thumbnails with Hover Quick-Peek & Smooth Dragging**, **One-Click Capture Aspect Ratio Presets**, **To Do Sidebar & Master-Detail Context Polish**, **Picasa All-Weather Obsidian Caption Pill**, and targeted fixes for **CPU Offline OCR**, **`Win+V` Shortcut Recording**, **Browser Universal Mouse Gestures**, **QuickLook Long-Line Word Wrap & Horizontal Scroll**, **Save As Live Filename Template Editor**, and **Web Video Card Detection Anti-Flicker**:

1. **Multi-Monitor Capture Smoothness & Per-Display Hardware Flip Engine (`#484`)**
   - **Per-Monitor Independent DirectFlip Overlays**: Replaced the single giant layered virtual-desktop overlay with independent hardware-accelerated flip-model swapchains per physical display—eliminating compositor bottlenecks on dual/triple or mixed horizontal/vertical high-DPI setups.
   - **Zero-Dead-Void Freeze, Pre-Baked GPU Backdrop & Dirty-Monitor Rendering**: Screen freeze now captures only real physical display areas (skipping unused virtual-desktop voids), pre-bakes the dimmed backdrop and loupe grid on GPU once per session, skips untouched secondary displays during cursor movement, and adapts frame pacing to the active monitor's refresh rate.

2. **Smart Folded Pin Thumbnails, Hover Quick-Peek & Seamless Dragging (`#471`)**
   - **Content-Aware Adaptive Thumbnail**: Folded desktop pins now default to **Smart Full Thumbnail (Recommended)**—automatically framing full images cleanly with adaptive card proportions, trimming excessive solid/transparent margins, or centering salient regions on ultra-tall/ultra-wide captures without hiding what each pin is. You can switch anytime between **Smart Full Thumbnail**, **Full Image (No Crop)**, and **Corner Crop (Snipaste Style)** under *Settings -> Screen Capture -> Pin Live Text & Behavior*.
   - **Click-Through Hover Quick-Peek, Reliable Dragging & Single-`Esc` Direct Close**: Hovering briefly (~0.35s) over any folded pin floats a crisp, click-through full-image preview card beside it without stealing focus; dragging folded pins now works seamlessly across all toolbar trigger modes (`Hover`, `Click`, `Never`) with clear move cursor affordance, zero-drift unfold when untouched, and automatic screen-bound clamping after moving. In `Click` toolbar mode, pressing `Esc` after clicking a pin now closes it directly in one press (matching `Hover` mode; only true modal sub-states like text selection consume `Esc`).

3. **One-Click Capture Aspect Ratio Presets (`#478`)**
   - **Dual Quick-Pick Entries**: Both the selection top **Size Pill** (via a clickable ratio badge) and a customizable **Aspect Ratio** button on the capture toolbar now open a shared frosted-glass **Aspect Ratio Preset Popover** with **11 presets** (`Free`, `1:1`, `4:3`, `3:2`, `16:9`, `16:10`, `21:9`, `1.618:1`, `9:16`, `3:4`, `2:3`) plus one-click **Swap Orientation**—immediately reshaping active selections around their center within screen bounds.

4. **Unified Save As Filename Template Inheritance & Live Editor (`#483`)**
   - **Consistent Naming Across Quick Save & Save As**: Leaving the **Save As Filename Template** blank (now the default, with one-time automatic migration of the legacy hardcoded default) automatically inherits your custom **Quick Save Filename Template** across region capture, pinned images, scrolling capture, collage, in-place translation, and capture history—expanding `{app}`, `{title}`, `{w}`, and `{h}` tokens identically.
   - **Live Template Editor in Settings**: Upgraded the Save As template setting into an instant-save editor with 8 clickable token chips (`{w}`, `{h}`, `{app}`, `{title}`, etc.), real-time live preview with an *"Inherits quick-save rule"* badge, and a one-click *"Follow quick-save"* reset button.

5. **To Do Breathing-Room Sidebar & Master-Detail Consistency**
   - **Wider, Airier Navigation Sidebar**: Expanded the default To Do sidebar width and item spacing so longer list names and counts read cleanly without visual crowding, while smoothly upgrading saved layouts for existing users.
   - **Context-Scoped Task Detail Pane**: Switching lists or smart views—or when the selected task leaves the current view due to filtering, moving, or deletion—now automatically flushes unsaved edits and closes the right-hand detail pane so the detail view always matches the active list.

6. **Picasa Photo Viewer All-Weather Obsidian Caption Pill**
   - **High-Contrast Readability on Both Light & Dark Photos**: Replaced bare white text over light photos with an all-weather obsidian micro-glass caption pill (plus unified zoom badge, toast, drag handle, and compass HUD) and extension-preserving smart filename truncation—keeping filenames, resolutions, and index numbers crisp on pure white and pure black backgrounds alike.

7. **Offline CPU OCR Reliability Fix & Automatic OpenCV DNN Fallback (`#477` — thanks `@holt22003`)**
   - **Fixed Silent Empty Results on CPU-Only / Server / RDP Machines**: Resolved a regression introduced in v1.7.10 where Windows ML CPU sessions closed model weights immediately upon creation, causing offline PP-OCR to silently return zero text regions (`0 quads`) without logging a warning.
   - **Semantic Canary Self-Check & Seamless Fallback**: Upgraded startup self-checks to verify real session reuse and output probability map health, with a zero-false-positive runtime guard that automatically falls back to OpenCV DNN if a WinML CPU session ever returns degenerate all-zero output.

8. **Reliable `Win+V` Shortcut Recording & Reserved-Key Guard (`#482` — thanks `@LiangDongXing-cn`)**
   - **No More `Win+0xE8` Corruption**: Hardened the low-level hotkey recorder, serializer, IPC handler, and Settings UI to filter out Windows reserved/unassigned virtual keys (`0xE8`, `0xFC`, `0xFF`, etc.) and internal menu-suppression pulses—so recording `Win+V` (or `Win+S` / `Win+Shift+S`) cleanly saves and takes over `Win+V` without popping up the Windows Clipboard panel or leaking mask keys.

9. **Global Hotkey Namespace Cleanup & Mainstream App Conflict Advisory**
   - **Conflict-Free Default Hotkeys for Screen Recording & OCR**: Moved the default global shortcuts for **Record / Stop** (`Ctrl+Shift+R` -> **`Alt+Shift+R`**) and **OCR Capture** (`Ctrl+Shift+O` -> **`Alt+Shift+O`**) out of the browser/IDE `Ctrl+Shift+<letter>` zone—preventing accidental screen recording triggers when hard-reloading browsers (including third-party mouse gestures such as inverted-V), replacing across files in IDEs, opening bookmarks, jumping to symbols in VS Code, or rotating/OCR-ing inside Picasa Viewer. Existing user custom bindings are preserved untouched.
   - **Mainstream App Conflict Advisory & One-Click Safe Rebind**: Added an intelligent conflict advisory engine in *Settings -> Shortcuts*, individual shortcut rows, and the *Per-Shortcut App Exclusions* modal (now also including one-click browser quick-presets) for 10 common browser/IDE `Ctrl+Shift+*` chords—automatically exempting session-only shortcuts (such as `Record Pause`) and offering a collision-free one-click switch to a recommended safe shortcut.

10. **Browser Universal Mouse Gesture Profile Fix (`#481`)**
   - **Automatic Routing Across 22 Mainstream Browsers**: Fixed an issue where rules configured under *Mouse Gesture -> Browser Universal* did not activate in Chrome, Edge, Firefox, Brave, Opera, Vivaldi, Arc, 360/QQ/Quark, and other mainstream browsers.
   - **Deterministic Priority & Safe Migration**: Explicit per-app disable rules and dedicated single-browser profiles continue to take precedence over *Browser Universal*, while legacy out-of-the-box `D-R = Paste` overrides are cleanly retired so existing users keep their global `D-R` (Close Tab) workflow intact.

11. **QuickLook Long-Line Word Wrap & Five-Way Horizontal Scrolling (`#479` — thanks `@17351590701`)**
    - **Working Soft Word Wrap & Plain-Text Default**: Fixed an issue where clicking **Word Wrap** on long-line `.txt` files had no effect and truncated lines. Plain text, logs, and Markdown files (`.txt`, `.log`, `.md`) now open with Word Wrap enabled by default, using lossless soft-wrapping with aligned line numbers, preserved syntax/`Ctrl+F` highlighting across wrapped segments, and viewport virtualization up to 200,000 visual rows.
    - **Smooth Horizontal Scrolling When Unwrapped**: Turning off Word Wrap now unlocks full horizontal scrolling via a persistent horizontal scrollbar, `Shift + Mouse Wheel`, touchpad horizontal gestures, `Left/Right` arrow keys, and click-and-drag panning.

12. **Web Video Card & Browser Element Detection Anti-Flicker, Frozen-Frame Edge Snap & Full-Window Edge Magnet (`#476` — thanks `@0o-0`; `#488`)**
    - **Zero-Flicker Chrome/Electron Stability & Frozen-Frame Edge Alignment (`#476`)**: Added a 4 DIP in-box spatial deadzone, frozen-screen quantized point-hit LRU cache, and 150ms nested-layer hysteresis filter—and further eliminated the 55ms coarse-fallback race condition, partial-DFS timeout cache poisoning, and Standard-mode coarse-sync interior false-frame-snap on frameless Chrome/Electron panes, excluded secondary per-monitor overlays across the detection pipeline, and added sub-millisecond frozen-frame visual edge snapping so dynamic web cards (e.g., Bilibili, Discourse, Electron apps) stay rock-steady and pixel-aligned without jumping or offsetting.
    - **Window-Frame Edge Magnet Band with Schmitt-Trigger Hysteresis & Thin-Border Outer Slop (`#488`)**: Added a 10 DIP enter / 16 DIP exit Schmitt-trigger inner edge magnet band (plus 4 DIP outer shadow slop) and preserved the true `WindowFrame` anchor against full-bleed XAML bridges so hovering along the outer rim of modern Windows 11 File Explorer (`CabinetWClass`) and frameless apps reliably snaps to the full outer window frame in **Standard** mode without boundary flicker.

13. **Capture First-Run Top Guide Contrast Fix (`#489` — thanks `@ChangJumJum`)**
    - **Adaptive Theme Accent & WCAG Text Contrast**: Fixed an issue where active buttons on the top first-run capture guide rendered as invisible white-on-white in Light theme (caused by sampling the white selection border brush instead of the cached UI accent color), and added WCAG 2.1 luminance-adaptive foreground selection so labels stay sharp under any accent color.

14. **Zero-False-Positive Selection Translate Icon Gate (`#487`)**
    - **Four-Layer Zero-Clipboard Real Text Selection Probe**: Rebuilt the floating selection-translate icon trigger to verify real non-empty text selection via non-blocking `WM_NCHITTEST`, file-manager list exclusions, `EM_GETSEL` / UI Automation `TextPattern::GetSelection()`, `IDC_IBEAM` cursor heuristics, and a 110ms window/title drift guard—eliminating spurious popups when double-clicking folders, scanned PDFs, or blank canvas areas.

15. **OCR ASCII Code Homoglyph Correction & Narrow-Line Preprocessing (`#491` — thanks `@Yafine`)**
    - **Ink-Baseline `-` vs `_` Restoration & Border-Safe Padding**: Added a context-anchored homoglyph corrector for ASCII alphanumeric identifiers (such as `F-PYFZ01C24_4` misread by Windows OCR as `F一PYFZ01C24—4`) that uses source-image ink baseline geometry (with gridline subtraction) to distinguish `-` from `_` and normalizes digit-flanked fullwidth punctuation with zero false positives on natural Chinese text, paired with interior-color constant padding and up to 3.0x upscaling for ultra-narrow single-line table captures.

16. **Auto-Fit Oversized Pins to Screen & Per-Pin Border Override (`#493`, `#492`)**
    - **Source-Aware Screen Auto-Fit (Lossless Full Resolution)**: Clipboard images, local image files, collages, and history pins larger than 85% of the current monitor's work area now automatically scale to fit comfortably on screen (with anti-squash readable width/height guards for ultra-tall/ultra-wide scrolling captures and a transient percentage HUD)—while in-place region capture pins strictly remain `1:1` pixel-accurate and underlying image data stays 100% lossless for zoom, `1:1` reset, copy, save, and OCR. Toggleable anytime under *Settings -> Screen Capture -> Pin Live Text & Behavior*, paired with a new **Fit to Screen** action in the pin context menu.
    - **Per-Pin Border Override Under Borderless Default (`#492`)**: Even when global pin border style is set to **None (Borderless)**, right-clicking an individual pin and enabling its border now highlights that specific pin with a clean Soft Glow border instead of being blocked.

17. **Opt-In Zero-DLL Explorer Context Menus with Smart Auto-Grouping (`#492`)**
    - **7 Per-Module Shell Actions (All Off by Default)**: Added clean, per-user HKCU (`0` UAC, `0` Shell Extension DLL injection) Explorer right-click toggles inside each respective module's own settings page: **Search with Tools3000** (folders, directory background, and drives), **Pin Image to Screen**, **OCR Extract Text**, **Open with Picasa Viewer**, **QuickLook Preview**, **Add to Dialog Favorites**, and **Inspect File Locks**—all disabled by default for zero system clutter and cleanly removed on disable or uninstall.
    - **Smart Anti-Bloat Cascading Submenu**: When only one action is enabled for a target type (e.g., folder search), it appears cleanly as a single top-level item; as soon as two or more actions share the same target (e.g., Pin + OCR + Picasa on images), they automatically fold into a single `Tools3000 >` cascading submenu.

18. **QuickLook Space Preview Inside Windows Open/Save File Dialogs (`#313` — thanks `@MagicCD`)**
    - **Native `#32770` File & Folder Picker Support (Enabled by Default)**: Pressing `Space` on a focused file or folder inside standard Windows Open, Save As, and Select Folder dialogs (`#32770`) now opens QuickLook instantly without polluting the clipboard, supports arrow-key live switching, consumes `Space`/`Esc` cleanly without accidentally dismissing the host dialog, and stays strictly guarded so typing spaces in the filename/address/search boxes or inline renaming is never interrupted. Configurable via the new **File Dialog** chip under *Settings -> Modules -> QuickLook*.

19. **Live Two-Way Settings Sync Across Native Overlays & Site-Wide Terminology Alignment**
    - **Instant Settings Sync for F1 Guide & Native Overlays**: Changes made inside native overlays—such as the `F1` capture guide (now also including the **Pin to Screen** post-selection option), recording toolbar, pin context menus, beauty-shell sliders, OCR, and translation popups—now push targeted domain invalidation events directly to the Settings window so active pages update live and inactive cached pages never serve stale state.
    - **Consistent Module & Action Terminology Across All 16 Locales**: Standardized module names and action labels across the sidebar, Modules page, search/pin menus, Picasa Viewer, and all 16 language packs—including **Key & Mouse Remap**, **Pin to Screen** (retiring legacy *"Pin to Desktop"* wording), **Text Expander**, **Instant Search**, **Clipboard History**, **Spotlight & Mouse FX**, **Picasa Viewer**, **Remote Boost**, **Dialog Enhancer**, and **Hot Corners & Edges**—while preserving legacy keyword aliases for seamless `Ctrl+K` search compatibility.

20. **CinemaZoom Zero-Offset Mouse Click & Window Drag Alignment (`#494` — thanks `@Leozgu`)**
    - **Dual-Track Magnification Input & Synchronized Cursor Pipeline**: Fixed an issue where clicking buttons or dragging window titlebars while zoomed (`1.25x`–`4.0x`) registered at unmagnified coordinates. CinemaZoom now drives OS-native `MagSetInputTransform` whenever `UIAccess` is granted, and on standard & portable builds automatically hides the unaligned hardware cursor (`MagShowSystemCursor`) while rendering a crisp, 1:1 DPI-matched synchronized virtual cursor (with high-contrast two-pass monochrome/I-Beam outline extraction, zoom-compensated halo scaling, and triple crash-safe cursor restoration) directly inside the magnified desktop space—aligning pointer, halo, clicks, and titlebar drags to `0.0px` offset.

21. **Custom Data Directory & Safe Two-Phase Cold Migration for Standard Installs (`#496`)**
    - **Move User Data Off `C:` Safely**: Standard installed builds can now change their user data directory (config, clipboard history, To Do database, screenshots, offline AI models, and logs) directly under *Settings -> General -> Runtime & Data Directory* (`HKCU\Software\Tools3000\DataDir`), while Portable builds remain 100% isolated inside their own `data/` folder.
    - **Six-Point Pre-Flight Safety & Crash-Safe Cold Worker**: Validates target paths against UNC shares, drive roots, system directories, nested/parent overlap, write permissions, and free disk space; detects existing Tools3000 data to offer one-click **Adopt Existing Data** (ideal after OS reinstall) or **Create Subfolder & Migrate**; performs cold migration after exiting active SQLite WAL locks with byte-level verification, atomic pointer switch, whitelist-only source cleanup (never touching user personal files), and offline-drive fallback without wiping your configured path.

22. **Keep Clipboard Open While Pinning Multiple Items & Smart Side Cascade (`#472`)**
    - **Independent "Hide After Pin to Screen" Toggle**: Added a dedicated *Hide After Pin to Screen* setting under *Settings -> Clipboard History -> Behavior* (enabled by default, independent from *Hide After Paste*). Turning it off lets you pin multiple historical images or text snippets to the screen in a row without reopening the clipboard panel.
    - **Zero-Focus-Steal Placement & Clipboard-Avoiding Cascade**: When keeping the clipboard open during pinning, newly created pins launch without stealing focus (`SW_SHOWNOACTIVATE`) or triggering auto-hide on blur, automatically appear beside the open clipboard panel on the side with more free space, and fan out along a clean 6-step DPI-aware diagonal cascade so consecutive pins never overlap.

23. **Site-Wide UI/UX Simplification, Editorial Release Notes & Dual-Persona Instant Search**
    - **Cleaner Settings Architecture & 248px Breathing Sidebar**: New installs default to **Standard** mode with **Performance & Memory** cleanly reserved for **Advanced** mode (still reachable anytime via `Ctrl+K`). Widened the Settings sidebar to `248px` with calmer muted inactive icons and an inset active pill; automatically upgraded 7+ choice walls (OCR/Translate languages, default search category) into compact single-line dropdowns; collapsed repetitive per-row dependency badges into one subtle group notice; split *Spotlight & Mouse FX* into 3 focused tabs, added one-click Keycast style presets, and converted *Release Notes* into a magazine-grade single-release Master-Detail view (`720px` max reading measure, category-grouped sections, neutral inline code chips).
    - **Dual-Persona Instant Search & Customizable Category Tabs**: Filtered `$*` NTFS internal metadata (`$RmMetadata`, `$TxfLog`, `$Tops`, etc.) out of empty-query file lists by default; introduced a first-run two-choice style card pairing **Launcher First (uTools/Raycast style)** and **All Files First (Everything style)**; kept *Favorites*, *History*, *Preview*, *Pin*, and *Settings* one click away at the top while letting users hide unused category tabs; slimmed the Search Settings drawer (compact single-line Web Engines, collapsed Full-Text Formats, and fixed top scroll clipping & button truncation).
    - **Mini-Desktop Gesture Stage, 3×3 Quick Reference & Focused Action Forms**: Unified the gesture preview canvas and practice sandbox into a modern mini-desktop dual-mode stage, redesigned the quick reference into a balanced 3×3 grid with zero CJK widow wraps, and reorganized the Gesture Editor's *Launch App*, *Shell Command*, and *Lua Script* panels with command/code-first layouts and collapsible runtime/permission bars.

24. **Instant Real-Time In-App Feedback Progress Refresh (`#497`)**
    - **Bypass Stale Edge Cache on Manual Refresh**: Clicking **Refresh Progress** inside *Feedback -> My Feedback* now requests a live refresh (`fresh=1` / `no-cache`) and verifies snapshot freshness—automatically falling back to direct GitHub public API lookup if a stale edge cache is encountered—so new maintainer replies and closed (`not_planned` / `completed`) status updates appear immediately with clear sync feedback.

25. **Instant Windows Shutdown & Sign-Out Reliability Across All Processes (`#498`)**
    - **Two-Stage OS Shutdown Handshake & Sub-300ms Fast-Shutdown Lane**: Added full `WM_QUERYENDSESSION` / `WM_ENDSESSION` handling and deterministic shutdown priority ordering across the host, GPUI UI host, Slint clipboard panel, WindowKit, Picasa Viewer, and Search Service—immediately detaching low-level keyboard/mouse hooks without thread-join stalls, flushing local configuration, stats, and pin sessions atomically, skipping slow network cloud backup and SCM waits during OS shutdown (while keeping manual tray exit unchanged), and marking clean shutdown so Windows never hangs on a black screen during shutdown or restart.

26. **Full-Site Window Right/Bottom Edge Clipping & Titlebar Overflow Fix (Win11 & Windows Server / RDP)**
    - **Automatic SwapChain Re-Sync & Drift-Free Window Geometry**: Eliminated an issue where restoring from minimize, reconnecting over Windows Server RDP, or reopening remembered windows could leave the right/bottom edge and Close button (`×`) clipped or cause windows to grow slightly on reopen. All 5 primary windows (*Settings*, *Search*, *To Do*, *QuickLook*, *Translator*) now automatically reconcile their hardware swapchains with the true client area, unify outer/client window placement coordinates across 100%–200% DPI, enforce safe titlebar width budgets so native window controls are never pushed off-screen, and feature crisp, unclipped 3D keycap rendering across shortcut and gesture tables.
    - **Accurate Global Search (`Ctrl+K`) & Modified-Only Settings Hydration**: Searching settings globally (e.g., *Watermark*) or toggling *Modified Only* now lazily loads every matching domain's live state on demand (without waking the Search Service), ensuring switches always reflect true backend values and stay live-synced.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.19-Setup.exe` / `Tools3000-v1.7.19-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.19**（以已正式发布的 **v1.7.18** 为对比基线）。本次版本全面重塑了 **多显示器截屏硬件加速流畅度**、**贴图折叠智能缩略图与丝滑拖拽**、**截图选区比例快速选择**、**To Do 侧栏呼吸感与详情一致性**、**Picasa 看图器全天候黑曜石微晶文件名胶囊**，并集中修复了 **CPU 离线 OCR 无结果**、**`Win+V` 录制变 `Win+0xE8`**、**浏览器通用手势不生效**、**QuickLook 长文本折行与横滚**、**另存为自定义命名继承与实时编辑器** 及 **视频网站卡片识别闪烁** 等高频问题：

### 1. 多显示器截屏流畅度底层重构与每屏独立硬件加速（`#484`）
- **每显示器独立原生硬件翻转视口**：废除跨屏单张巨型分层窗口，为每块物理显示器分配独立无分层硬件翻转（DirectFlip）交换链，彻底解除双屏、三屏及横竖异构高分屏下截图移动光标、拖拽选区与缩放放大镜时的卡顿瓶颈。
- **零死区物理屏切片抓屏与按屏脏区域重绘**：冻屏抓拍按真实物理显示器切片，跳过多屏异构排布产生的巨型空白死区；暗化遮罩与放大镜网格在 GPU 侧一次性预烘焙，光标所在屏之外的静止副屏 0 重复绘制，帧节拍随当前屏刷新率自适应调度。

### 2. 贴图折叠内容感知智能缩略图、悬停轻预览与折叠态丝滑拖拽（`#471`）
- **智能完整缩略（默认推荐）**：贴图折叠后不再只裁切局部一角导致多张贴图难以分辨，默认升级为自适应比例圆角卡片，常规图完整清晰展示并自动裁去大面积纯色/透明留白，超长图/超宽图自动聚焦主体内容；亦可在「设置 -> 截图与贴图 -> 贴图选字与交互」随时切换为 **完整原图（零裁切）** 或 **局部一角（Snipaste 风格）**。
- **悬停轻预览、全模式折叠拖拽与单击模式一次 `Esc` 直关**：鼠标停留在折叠缩略图上片刻（约 0.35 秒）即在旁侧浮出不抢焦点、可点透的高清完整预览卡片；彻底打通折叠态在「鼠标滑过 / 单击显示 / 不显示」全部工具栏触发模式下的拖拽移动体验，补充四向移动光标提示、未移动原位零漂移展开与跨屏移动后四边防越界展开；同时优化「单击显示工具栏」模式下非模态工具栏不再拦截 `Esc`，选中贴图后按 1 下 `Esc` 即可直接关闭（仅选字高亮/选字模式等真模态消耗首击 `Esc`）。

### 3. 截图选区比例预设快速选择（`#478`）
- **尺寸胶囊 + 主工具栏双入口一键直选**：点击选区顶部尺寸胶囊右侧的「比例」微晶角标，或点击截图主工具栏新增的「选区比例」按钮（支持在工具栏自定义中自由排序/显隐），即可弹出原生微晶玻璃 **11 档比例预设气泡**（`自由比例`、`1:1`、`4:3`、`3:2`、`16:9`、`16:10`、`21:9`、`1.618:1`、`9:16`、`3:4`、`2:3`）及 **一键横竖互换**，选中后立即以选区中心锚定重算并在屏幕边界内自动防越界。

### 4. 统一「另存为」继承用户自定义命名与实时模板编辑器（`#483`）
- **快速保存与另存为命名规则一处生效**：将「另存为文件名模板」默认值统一改为空字符串（留空自动沿用快速保存自定义模板，并为历史版本已写入旧默认值 `Tools3000_{datetime}` 的用户执行一次性无损迁移），截屏选区、贴图、长截图、拼图、原位翻译与截图历史另存为全入口一致展开 `{app}`、`{title}`、`{w}`、`{h}` 等全部模板占位符。
- **设置页实时模板编辑卡片**：将「另存为文件名模板」升级为与快速保存一致的实时编辑体验，支持 280ms 防抖自动保存、8 枚一键插入变量标签、实时预览（含「沿用自动保存规则」联动角标）及一键「跟随自动保存」复位。

### 5. To Do 侧栏呼吸感优化与列表/详情上下文一致性
- **更宽敞舒适的左侧导航栏**：适度加宽 To Do 左侧列表栏默认宽度与内边距留白，让中文长清单名与任务计数清晰舒展不再拥挤，并平滑升级老用户已持久化布局。
- **切换列表同步收起右侧详情栏**：在右侧查看任务详情期间，切换左侧任意清单或智能视图（或当前任务因搜索过滤、删除、移动离开当前列表）时，系统将自动安全保存未提交草稿并即时收起右侧详情面板，杜绝左侧清单与右侧任务详情错位。

### 6. Picasa 看图器全天候黑曜石微晶文件名胶囊
- **亮暗照片全场景清晰可读**：针对浅色/纯白照片底部裸白文件名难以辨认的痛点，将底部文件名、分辨率与序号信息栏（及缩放徽章、提示气泡、拖拽手柄、罗盘 HUD）统一升级为高对比度黑曜石微晶玻璃胶囊，配合保留扩展名的居中智能省略算法，无论纯白高亮图还是深色暗景图均锐利清晰。

### 7. 无显卡 / 远程桌面环境 CPU 离线 OCR 彻底修复与自动兜底（`#477` 感谢 `@holt22003`）
- **修复 WinML CPU 后端静默提示「未识别文字」**：根治自 v1.7.10 起在无 DirectML GPU、Windows Server 或 RDP 远程会话下，CPU 推理会话创建后提前释放模型权重导致复取会话失败、静默返回 0 区域的问题。
- **语义自检探针与零误杀自动回退**：升级自检探针校验真实会话复取与输出概率图分布健康度，并在运行时对异常全零/退化输出自动无缝降级至 OpenCV DNN CPU 引擎（对真实纯白/纯黑空白图零误判）。

### 8. 修复 `Win+V` 快捷键录制存成 `Win+0xE8` 导致接管半失效（`#482` 感谢 `@LiangDongXing-cn`）
- **全链路屏蔽保留虚键与内部掩码**：在底层键盘钩子录制态、快捷键解析序列化、IPC 落盘与设置页录制器建立 4 重防线，彻底拦截 Windows 未分配保留虚键（`0xE8`、`0xFC`、`0xFF` 等）及内部开始菜单抑制脉冲；现录制 `Win+V`（及 `Win+S`、`Win+Shift+S`）不会误弹系统面板、不会写入 `0xE8` 脏值，且保存后稳定接管。

### 9. 全局热键命名空间治理：录屏 / OCR 默认键撤离浏览器与 IDE 冲突区 + 冲突预警一键换键
- **默认录屏与 OCR 热键迁入无冲突领地**：将默认常驻全局快捷键 **「录制 / 停止」**（`Ctrl+Shift+R` -> **`Alt+Shift+R`**）与 **「截屏文字识别 OCR」**（`Ctrl+Shift+O` -> **`Alt+Shift+O`**）迁出浏览器/IDE 高频 `Ctrl+Shift+<字母>` 黄金领地，彻底避免在浏览器按 `Ctrl+Shift+R` 强制刷新（含第三方鼠标手势画「倒V」触发强制刷新）、IDE 全局替换/符号跳转、浏览器书签管理及 Picasa 看图器内逆时针旋转时被误截胡唤起录屏或 OCR；老用户已保存的自定义键位绝不静默篡改，录屏进行中提示亦动态显示真实快捷键。
- **主流应用快捷键冲突预警与一键安全换键**：在「设置 -> 快捷键中心」、各子页快捷键设置行及「单热键应用避让」弹窗（新增常用浏览器一键勾选）中，对 10 组主流浏览器/IDE 高频常驻 `Ctrl+Shift+*` 组合提供温和冲突预警（自动豁免「仅会话生效」热键），并支持防二次内部碰撞的 **一键改用推荐安全键**。

### 10. 修复鼠标手势「浏览器通用」在 Chrome / Edge 中无法生效（`#481`）
- **打通 22 款主流浏览器自动路由**：修复「鼠标手势 -> 浏览器通用」配置集缺少进程匹配路由导致单独设置（如中键单击关闭标签页）在 Chrome、Edge、Firefox 等浏览器不生效的问题，完整覆盖 Chrome / Edge / Firefox / Brave / Opera / Vivaldi / Arc / Zen / 360 / QQ / 夸克等 22 款主流浏览器。
- **严格分层优先级与习惯保护**：用户单独为某款浏览器设置的「禁用/免打扰」或「单应用专属规则」始终优先于「浏览器通用」；同时自动清理旧出厂残留的 `D-R = 粘贴` 覆写，保护老用户在浏览器内继续沿用全局 `D-R` 关闭标签页习惯。

### 11. 修复 QuickLook 空格预览长行 TXT 自动换行失效与无法横向滚动（`#479` 感谢 `@17351590701`）
- **真软折行引擎与纯文本默认折行**：彻底修复超长文本行点击「自动换行」无响应及右侧内容截断的问题；`.txt`、`.log`、`.md` 等纯文本与文档文件首次空格预览默认开启自动换行，支持行号对齐、跨折行边界无损词法与 `Ctrl+F` 搜索高亮，以及最高 20 万视觉行流畅虚拟滚动。
- **关闭折行后五通道丝滑横滚**：关闭自动换行查看代码或日志时，完整支持 **底部水平滚动条拖拽**、**`Shift + 鼠标滚轮`**、**触控板横向滑动**、**键盘左右方向键** 以及 **正文左键拖拽平移**，切换折行时自动锚定当前阅读行不跳位。

### 12. 截图浏览器/卡片抗闪烁、冻屏边缘对齐与窗口外缘磁性吸附（`#476` 感谢 `@0o-0`；`#488`）
- **浏览器/Electron 零闪烁防线与冻屏微距边缘校准（`#476`）**：在截图智能元素识别链路中引入 4 DIP 框内空间死区、冻屏会话 `4x4 px` 量化点命中 LRU 缓存与 150ms 多层级迟滞抗抖状态机，并彻底根治 Chrome / Electron 深层页面中 55ms 整窗兜底定时器抢跑、DFS 超时残缺容器毒化缓存以及标准区块模式下无边框 Electron 内容区同步层误判整窗吸附导致的闪烁；同步完善多屏副屏覆盖层全链路自排除，并新增冻屏像素微距边缘对齐守卫，让 B 站视频卡片、论坛列表与现代 Electron 应用选框稳如磐石且像素贴边不偏移。
- **窗口外缘 10/16 DIP 施密特滞回磁性整窗带与极薄边框宽容（`#488`）**：修复在「标准区块」模式下对 Win11 资源管理器等现代铺满容器窗口难以选中最外层整窗框的问题；保护真实 `WindowFrame` 锚点不被 XAML 桥接容器吞噬，并采用 `10 DIP` 进入 / `16 DIP` 退出的施密特滞回带（配 4 DIP 外扩阴影宽容），光标贴近窗口四边外缘即稳稳吸附最外层整窗且在边缘微移绝不反复跳闪，同时保留滚轮下钻子控件与「精细控件」模式隔离。

### 13. 修复浅色主题下截图顶部微引导胶囊按钮「白底白字」看不见文字（`#489` 感谢 `@ChangJumJum`）
- **主题强调色解耦与 WCAG 自适应文字对比度**：修复首次按 `F1` 截图顶部引导胶囊误取纯白选区边框画刷导致两个选中按钮在浅色主题下白底白字隐身的问题，改用缓存主题强调色并引入 WCAG 2.1 相对亮度前景色自适应防线，确保任意主题色下文字均锐利清晰。

### 14. 重塑「划词自动浮现小翻译图标」为四层零剪贴板污染真实选区门控（`#487`）
- **彻底消灭双击文件夹与扫描版 PDF 误弹**：废除盲目响应左键双击/拖拽弹窗逻辑，建立非阻塞 `WM_NCHITTEST` 非客户区过滤、文件管理器列表区排除、`EM_GETSEL` / UI Automation `TextPattern::GetSelection()` 零剪贴板污染真选区探针、`IDC_IBEAM` 工字光标启发式以及 110ms 切窗/标题漂移消抖四层门控，双击打开文件夹、双击扫描版 PDF 图片或拖拽滚动条均不再误弹无效图标。

### 15. 系统 OCR 编码串符号同形纠偏与超窄单行小字预处理增强（`#491` 感谢 `@Yafine`）
- **原图墨迹基线实证精准区分 `-` 与 `_`**：针对 Windows 系统 OCR 将 Excel 小字编码串中的 `-` 误识为汉字 `一`、`_` 误识为中文破折号 `—`（如 `F-PYFZ01C24_4` 误识为 `F一PYFZ01C24—4`），新增基于原图像素墨迹纵坐标与表格边框线剥离的物理实证纠偏引擎，同步规范纯数字夹击的全角句号/冒号/逗号，并对正常中文自然语言保持 100% 零误杀。
- **窄行底色留白防边框拉伸**：将超窄表格单行截图留白由 `BORDER_REPLICATE` 升级为自适应内部纯底色 `BORDER_CONSTANT` 并放宽超矮小字条上采样至 2.5x~3.0x，防止单元格 1px 底边框被拉伸干扰识别。

### 16. 超大贴图自动适配屏幕与无边框模式单张独立开边（`#493`、`#492`）
- **按来源分流的无损自动适配（默认开启）**：粘贴剪贴板 4K/超屏大图、右键本地图片贴图、拼图或历史贴图超出当前屏幕工作区 85% 时，自动按比例舒适缩放展示（针对超长滚动图/超宽图内置最小可读尺寸防压扁保护，并浮现缩放百分比 HUD）；本机区域截图原地贴图始终保持 `1:1` 原始像素，底层原图 100% 无损保留供放大、`1:1` 复位、复制、保存与 OCR 使用。支持在「设置 -> 截图与录屏 -> 贴图与固定选区」随时开关，并在贴图右键菜单同步新增一键 **「适配屏幕」**。
- **全局无边框下单张贴图右键强制开边闭环（`#492`）**：即使全局贴图边框风格设为「无边框」，右键单张贴图点击开启边框也可直接以柔和微光点亮该张边框，不再弹提示拦截。

### 17. 七大模块低侵入资源管理器右键菜单与智能自动折叠（`#492`）
- **全部默认关闭、纯当前用户 HKCU 零 DLL 注入**：在各模块专属设置页按需提供 7 项资源管理器右键开关——文件夹/空白处/盘符 **「使用 Tools3000 搜索」**（自动锁定目录作用域，严守索引服务按需启动）、图片 **「贴图到屏幕」**、**「OCR 识别图片文字」**、**「用 Picasa 看图器打开」**、任意文件/目录 **「QuickLook 快速预览」**、文件夹 **「添加到对话框常用收藏」** 与 **「检查并解除文件占用」**；默认全部不开启、0 管理员提权、0 `explorer.exe` 外壳 DLL 注入、关闭或卸载 100% 彻底清理。
- **智能自动折叠防菜单膨胀**：同一右键对象仅启用 1 项时直接一级平铺零多余层级（如只开文件夹搜索即单行直达）；同一对象同时启用 ≥2 项（如图片同时开启贴图 + OCR + Picasa）自动收拢进单一 `Tools3000 >` 静态级联子菜单，保持系统右键菜单极度清爽。

### 18. QuickLook 空格快速预览原生支持 Windows 文件/文件夹选择对话框（`#313` 感谢 `@MagicCD`）
- **覆盖打开 / 另存为 / 选择文件夹对话框（默认开启）**：在浏览器上传下载、VS Code/Office 打开或另存为弹出的 `#32770` 系统对话框文件列表区中，选中文件或文件夹按 `Space` 即可零剪贴板污染瞬间弹出 QuickLook 预览，支持方向键实时切换预览、再按 `Space` / `Esc` 精准仅关预览窗绝不误关对话框，并严格放行文件名输入框、地址栏、搜索框与内联重命名的空格输入（支持在「设置 -> 功能模块 -> 空格快速预览」的「文件选择对话框」芯片中随时开关）。

### 19. 全仓原生浮层配置实时双向同步设置页与全站 16 语种术语统一
- **原生浮层改动秒级同步设置中心**：打通 `F1` 截图顶部引导胶囊（同步补齐「屏幕贴图」选区后动作选项）、录屏参数悬浮栏、贴图右键菜单、美化外壳滑块、OCR 与翻译等 9 类原生浮层到设置页的按域精准失效推送——当前停留页即刻刷新最新状态，非当前页自动淘汰旧缓存，彻底告别改完浮层后设置页状态滞后。
- **全站模块名与操作术语单一事实源对齐**：统一侧边栏、功能模块页、右键/预览入口、Picasa 看图器与全部 16 语种词典中的核心命名——包括 **「键鼠映射」**、**「屏幕贴图」**（清零历史「贴到桌面 / Pin to Desktop」分歧）、**「快捷短语」**、**「全局搜索」**、**「历史剪贴板」**、**「聚光灯与鼠标特效」**、**「Picasa 看图器」**、**「远程控制增强」**、**「对话框助手」** 及 **「触发角与贴边」** 等，同时保留全部旧称检索别名确保 `Ctrl+K` 搜索 100% 兼容。

### 20. 修复电影放大（CinemaZoom）放大状态下鼠标点击与窗口拖拽错位（`#494` 感谢 `@Leozgu`）
- **双轨输入与同步虚拟光标架构**：彻底修复在 `1.25x`～`4.0x` 电影放大状态下点击按钮落点偏移、窗口标题栏无法拖动的问题。引擎优先启用 Windows 原生 `MagSetInputTransform`（具备 `UIAccess` 时无缝接管）；在普通安装版与绿色便携版下自动调用 `MagShowSystemCursor` 隐藏错位硬件光标，并在放大坐标系内实时渲染 1:1 高清同步系统光标（支持箭头/工字/手型/调整大小全形态镜像、黑白双底反色高对比描边、伴随光环防膨胀比例补偿及退出/崩溃三重系统光标还原保障），确保所见光标、光环、点击与标题栏拖拽 0 像素误差完全重合。

### 21. 标准安装版自定义数据目录与两阶段安全冷迁移（`#496`）
- **告别 C 盘数据锁死，全端单一事实源联动**：标准安装版支持在「设置 -> 常规设置 -> 运行环境与数据目录」中自由更改或恢复默认数据目录（统一由 `HKCU\Software\Tools3000\DataDir` 引导，覆盖 C++ 主核、GPUI 界面、CLI 工具与安装包升级卸载；便携版严格 100% 隔离于自身 `data/` 目录不受影响）。
- **六重前置安全体检与原子冷迁移**：迁移前自动拦截网络共享路径、盘符根目录、系统受保护目录、父子嵌套重叠、不可写目录与空间不足风险；检测到目标目录已有 Tools3000 数据时支持一键 **「直接接管已有数据（重装系统秒恢复）」** 或 **「新建子目录并搬迁当前数据」**；在主进程释放 SQLite WAL 句柄后由独立冷迁移进程执行全量复制、关键文件字节级校验、注册表原子切换与纯白名单源目录清理（绝不误删用户私人文件），外置盘离线时安全回退默认目录且保留原配置指针。

### 22. 历史剪贴板独立「贴图后自动关闭」开关与连续贴图避让级联（`#472`）
- **连续贴图对照不打断**：在「设置 -> 历史剪贴板 -> 常规与行为」中新增独立于「粘贴完成后自动关闭」的 **「贴图到屏幕后自动关闭面板」**（默认开启）；关闭后可连续把多条历史图片或文本贴到屏幕对照，不再需要反复按 `Alt+V` 重新呼出剪贴板。
- **零抢焦弹出与旁侧智能级联排版**：保持剪贴板打开连续贴图时，新贴图自动以不抢焦点方式（`SW_SHOWNOACTIVATE`）生成并启用防失焦误关宽限保护，优先避开剪贴板窗口摆放在屏幕水平净空更大一侧，并按 6 步 DPI 自适应对角阶梯错开，确保连续多张贴图清晰可见互不遮挡。

### 23. 全站 UI/UX 系统化减负重塑、杂志风更新日志与双人群全局搜索
- **设置中心呼吸感与渐进披露全面升级**：新装默认「标准」档位，「性能与内存」菜单收归「高级」模式（仍支持 `Ctrl+K` 穿透直达）；左侧导航栏加宽至 `248px` 并采用内缩圆角选中胶囊与低噪图标；全站 7 项以上多选芯片墙（OCR 17 语种、翻译 16 目标语、默认搜索分类等）自动升级为紧凑单行下拉器；统一消灭触发角与窗口管理中 25+ 枚重复「需先启用 XXX」灰色胶囊；聚光灯与鼠标特效拆为 3 个清晰子页签，按键回显新增 4 套一键风格预设，并默认收折内存策略白皮书、开源技术栈、历史选区、粘贴队列与开发者 CLI/MCP 配置。
- **双人群全局搜索与可自定义分类标签**：空输入默认自动屏蔽 `$RmMetadata`、`$TxfLog` 等 `$*` NTFS 系统元数据；新增首次「启动器优先（类似 uTools/Raycast）」与「全盘文件优先（类似 Everything）」二选一风格卡；保留顶栏「收藏 / 历史 / 预览 / 置顶 / 设置」一级直达，支持用户自定义隐藏用不到的分类标签；搜索设置抽屉保留全部 5 个页签但全面瘦身（修复顶部 `输入 content:` 裁切与按钮截断、网页引擎改单行紧凑列表、全文格式默认全折叠）。
- **杂志风更新日志与鼠标手势微缩桌面舞台**：将版本更新日志重铸为纯净主从单版本杂志画布（0 套娃框、`720px` 黄金行宽、按新功能/体验改进/问题修复分组消灭满屏绿色标签、中性等宽内联键帽）；鼠标手势预览与试画合二为一升级为微缩桌面双态舞台，速查指南重构为 3×3 满格九宫格消除孤字换行，同步整理手势编辑器中「启动应用 / 终端命令 / Lua 脚本」三大面板为主角置顶 + 可折叠环境/权限布局。

### 24. 修复「我的反馈 -> 刷新进度」受边缘缓存影响延迟同步（`#497`）
- **手动刷新 0 秒实时拉取**：点击「我的反馈」中的 **「刷新进度」** 现自动携带实时绕缓存标识（`&fresh=1` / `no-cache`）并校验响应时间戳新鲜度，遇边缘旧缓存自动无缝直连 GitHub 获取实时状态，使作者最新回复与「未计划 / 已修复」关闭状态立即可见，并附带清晰的同步完成提示。

### 25. 全进程 Windows 关机/注销零阻塞快车道（`#498`）
- **两阶段关机握手与 <300ms 极速退场**：为 Tools3000 主控进程、GPUI 界面宿主、Slint 历史剪贴板、WindowKit、Picasa 看图器与搜索服务全面补齐 `WM_QUERYENDSESSION` / `WM_ENDSESSION` 协同协议与分层关机次序——收到系统关机/注销通知时毫秒放行、零阻塞原子摘除全局底层键鼠钩子、同步完成本地配置/统计/贴图会话落盘并标记干净退场，同时自动跳过易在断网期卡死的退出联网云备份与 SCM 轮询（用户手动点托盘退出保持原云备份行为不变），彻底杜绝系统关机黑屏卡死。

### 26. 全站五大窗口右底裁切根治、顶栏防挤出与全局设置搜索实时对齐（Win11 & Windows Server / RDP）
- **彻底解决窗口右侧关闭按钮显示不全与重开偏移**：针对窗口最小化恢复、Windows Server 远程桌面 (RDP) 重连或反复关窗重开后出现的右侧/底部画面裁切（关闭按钮仅显示一半、滚动条被切）及窗体悄悄变大的问题，在底层实现硬件交换链尺寸自动追平、100%～200% DPI 外框/客户区统一落位坐标，并为设置中心、全局搜索、To Do、QuickLook 与独立翻译工作台全部 5 个主窗统一顶栏安全宽度预算与窄窗自适应收折，从数学上杜绝原生三键被挤出屏幕；同时统一手势规则表与各键帽区域的 3D 拟物键帽质感、消除底部键壁裁切。
- **全局设置搜索 (`Ctrl+K`) 与「仅看已修改」真实状态实时同步**：在设置中心全局搜索任意项（如「水印」）或开启「仅看已修改」时自动按需拉取真实后端配置（严守搜索服务按需启动绝不误唤醒），补齐前后端配置同步前缀、修复点击波纹与演播室主题强调色联动，确保每一个开关状态与实际运行行为 100% 一致。

---

## 升级方式

- **应用内一键升级（`v1.7.18` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.19-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.19-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.19-Setup.exe` | `f6ca3660358f11936352399c897752c69054e56693c2d79f148e3e74cc104e0e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/f6ca3660358f11936352399c897752c69054e56693c2d79f148e3e74cc104e0e) |
| `Tools3000-v1.7.19-win-x64-portable.zip` | `39d06100dc2e507d891e59e6cc5f2b53d5b5568fed1c4a1056d24d848db8621d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/39d06100dc2e507d891e59e6cc5f2b53d5b5568fed1c4a1056d24d848db8621d) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.19-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
