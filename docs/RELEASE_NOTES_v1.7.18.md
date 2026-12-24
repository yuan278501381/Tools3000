# Tools3000 v1.7.18 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.18** (compared against **v1.7.17**). This release strengthens desktop reliability with **Out-of-Process Shell/COM Isolation**, **Desktop Pin & Recording Studio Crash Recovery**, and **True Zero-Leak Portable Mode**, while introducing **Mouse Button Remapping, `F13–F24` Extended Keys & Per-App Context Super Panel**, **Text Expander Dynamic Wildcard/Regex & Script Triggers**, **OCR Text-Pane In-Place Translation**, **Draggable Floating Workflow Editor**, **Unified One-Shot Region Actions & `Alt + Left-Drag` Triggers**, and a redesigned **Studio Display Trigger Corners** canvas:

1. **Out-of-Process Shell & COM Isolation (Zero-Idle Crash Containment & Zero CLR Pollution)**
   - **Short-Lived Isolated Shell Workers**: High-risk Windows Shell & COM operations—including third-party Explorer context menus (`IContextMenu`), file property sheets, shell file/program launch fallbacks, shell thumbnail extraction, non-Win32 file icons/properties, and all native file Open/Save dialogs—now run inside on-demand, short-lived isolated worker processes (`0 MB` idle memory) instead of inside the main `Tools3000.exe` process.
   - **No More Cascade Freezes, Crashes, or Third-Party .NET CLR Pollution**: Local `.exe`/`.dll`/`.ico`/`.lnk` icons use a zero-COM Win32 fast path while shell-only icons and properties batch through the short-lived worker, keeping third-party cloud-drive shell extensions and `.NET CLR` runtimes completely out of `Tools3000.exe`. If a buggy third-party shell extension or codec handler hangs or crashes, your open pinned screenshots, active Recording Studio session, clipboard history, and global hotkeys stay 100% unaffected.

2. **Automatic Crash Recovery & Startup Resilience (`#466`)**
   - **Desktop Pin Hot-Checkpoint Recovery**: Even when *Restore pinned images on startup* is turned off, Tools3000 continuously maintains a lightweight `600ms`-debounced hot recovery checkpoint while pins are open. A clean exit wipes it automatically; after an unexpected crash or power loss, your open pins (including notes, markups, and positions) are restored automatically on next launch.
   - **Recording Studio Lossless Project Auto-Save**: Recording Studio automatically saves a lightweight project snapshot (`500ms` debounce, referencing your raw recording with zero video duplication) on every trim, speed change, zoom segment, annotation, subtitle, watermark, backdrop, or export tweak. Closing via Export, Keep Raw, or Discard cleans up the checkpoint; after an unexpected shutdown, your unfinished edits reopen automatically on next startup.
   - **4-Layer Startup, Medium-IL Host & Full-Payload Installer Resilience (`#466` — thanks `@hbzyb`)**: Hardened post-upgrade launch and antivirus-interception diagnostics—`Tools3000_GpuiHost.exe` now fails closed on hosted IPC errors (never opening a fake disconnected Settings window) and transparently forwards accidental direct double-clicks to `Tools3000.exe`; `NativeUiHostClient` enforces same-user SID verification for Medium-IL tokens and automatically falls back to standard launch if a Medium-IL handshake ever fails; the installer now validates **all packaged executables, runtime DLLs (including `libwebp.dll`, `opencv_*.dll`, `av*.dll`, `Tools3000Core.dll`, `Tools3000_ClipboardUi.dll`), and plugins** via a compile-time SSOT manifest before launch, attempts rename-aside evacuation on `ERROR_ACCESS_DENIED`, aborts broken launches, and displays a clear 16-language alert naming the exact quarantined/blocked file(s) during both manual installs and in-app `/SILENT /AUTOUPDATE` upgrades.

3. **True Zero-Leak Portable Mode (`#456`)**
   - **100% Self-Contained in `<AppDir>\data\`**: In portable mode (`portable.flag`), every single runtime artifact—settings, logs, crash dumps, search index & history, pin snapshots, Recording Studio checkpoints, clipboard history, To Do database, UI placement cache, and Window Manager layouts—now lives exclusively inside `<AppDir>\data\` with zero leakage into `C:\Users\...\AppData\Local\Tools3000` or `%APPDATA%\Tools3000`.
   - **Automatic One-Time Migration**: Existing portable installations transparently migrate legacy `AppData` remnants (search index, To Do store, UI cache, Window Manager profiles) into `<AppDir>\data\` on first launch without losing any user data.

4. **Mouse Button Remapping, Multi-App Keyboard Remap Groups (`#470`), `F13–F24` Extended Keys & Per-App Context Super Panel (`#202`, `#442`, `#299`)**
   - **Keyboard Remapper Multi-App Groups & Cross-Profile Rule Reuse (`#470` — thanks `@studentluo`)**: Keyboard remapping profiles now support binding **multiple applications to a single shared group** (e.g., `VS Code + Notepad++ + Cursor`), adding/removing bound apps or renaming groups anytime, copying rules when creating a new group, importing selected rules from another profile, and copying individual rules across profiles—with deterministic priority (*Single-App > Multi-App Group > Global Default*) and zero hot-path overhead.
   - **Native Mouse Button Remapper (`#202`, `#442` — thanks `@xiaomaimainp`)**: Added a dedicated *Mouse Mapping* tab inside *Input Remapper* supporting **Middle Button, Side X1 / X2, and Tilt Wheel Left / Right**, with **Single Click / Double Click / Long Press** triggers, optional native middle-click auto-scroll suppression, per-app whitelist/blacklist rules, and optional hardware VID/PID device filtering for multi-mouse setups (e.g., Logitech MX Master / G HUB).
   - **Full `F13–F24` Extended Function Key Support**: Both *Keyboard Remapper* and global shortcut/workflow recorders now natively recognize and pass through driver-injected `F13–F24` keys from Logitech Options+, G HUB, Razer Synapse, QMK, and VIA keyboards/mice.
   - **Per-App Context Super Panel (`#299`)**: Workflows with an `appWhitelist` matching the active foreground app (such as `Code.exe`, `Figma.exe`, or `Photoshop.exe`) now automatically pin into a dedicated **App-Specific** section at the top of Super Panel—and can be launched with a single mouse button press via the Mouse Remapper.

5. **Text Expander Dynamic Wildcard/Regex Triggers & Script Execution (`#426` — thanks `@EyoungShieh1992`)**
   - **Dynamic Parameterized Triggers**: Alongside classic static abbreviations, Text Expander now supports **Wildcard** (e.g., `date-*` where `*` maps to `args[1]`) and **Regex** (e.g., `date-(\d+)` with capture groups) triggers so a single rule handles unlimited dynamic inputs without creating dozens of duplicate entries.
   - **Embedded Lua 5.5 (`<1ms`) & External Script Backends**: Run built-in Lua 5.5 scripts with zero external runtime overhead (full `date`, `os`, `math`, `string`, `args`, `clipboard`, and `ctx` helpers), or delegate asynchronously to **PowerShell / Python / Node.js / AutoHotkey v2** with configurable timeouts, stdin/env capture variables, and an interactive **Sandbox Tester** directly inside the editor.

6. **Unified One-Shot Release for All Region Actions & Card-Level `Alt + Left-Drag` Workflow Triggers**
   - **Zero Toolbar Pause on Direct Region Actions**: Preset region workflows (*Region OCR & Copy*, *Region OCR & Translate*), **Try Capture** in Settings, standalone Region OCR, and standalone Region Translate all deliver OCR text or translations immediately on mouse release (hold `Alt` during release whenever you want to pause on the toolbar to fine-tune). Also hardened against accidental click-jitter snaps and residual hotkey `Alt` state.
   - **Card-Level Interactive Drag Trigger Recorder**: Every region-capture workflow card (including built-in presets) now offers a **Set Drag** recorder supporting `Alt + Left`, `Ctrl + Left`, `Shift + Left`, `Ctrl + Alt + Left`, `Alt + Right`, `Middle`, and `X1/X2` drags (`12px` click deadzone preserves normal clicking), plus live conflict arbitration with *Window Manager -> Alt-Drag Move/Resize*.

7. **OCR Workbench Text-Pane Translation (`#463`), Draggable Floating Workflow Editor (`#462`), Local-Timezone Backup History (`#461`) & Redesigned Trigger Corners Stage**
   - **OCR Right Text-Pane Translation (`#463`)**: The OCR result window's right text pane now features an inline **Translate / Original** toggle alongside Traditional/Simplified conversion—supporting in-place translation (reusing your active translation engine and target language with instant cache toggling) and seamless copy of the active view.
   - **Floating Draggable Workflow Editor & Gesture Rule Editor Redesign (`#462` — thanks `@EyoungShieh1992`)**: Both the centered draggable Workflow Editor modal (preserving underlying list scroll position) and the Gesture Rule Editor modal have been redesigned into a calm, single-focus causal flow—collapsing templates, step/built-in pickers, and secondary options by default, eliminating dual-scrollbar conflicts and truncated `...` labels while keeping 100% of capabilities one click away.
   - **Local-Timezone Timestamps (`#461` — thanks `@EyoungShieh1992`)**: Backup archive filenames, restore history, cloud sync logs, and feedback history now display in your machine's local timezone instead of UTC (fixing the 8-hour offset for UTC+8 users).
   - **Studio Display Trigger Corners Redesign**: Fixed the top-corner screen bleed in the shared monitor mockup (exact concentric `7.5px` screen radius across Trigger Corners and Window Manager) and replaced detached L-brackets and floating edge sticks with flush concentric corner pockets, flush magnetic edge docks, quiet unbound states, and a refined dual-theme desktop canvas.

8. **Search Service Anti-Preemption, Dual-Lane Content Search, Input Hook Hygiene & Host Resource Slimming**
   - **Cooperative Non-Preemptive Idle Memory Trimming & Single-Flight Live Watch**: Fixed a TOCTOU race where background search-service idle trimming could collide with an active `openViewport` search (causing multi-second stalls and evicting warm working-set pages mid-query). Automatic trimming now cooperatively yields at every heavy checkpoint whenever a user query arrives, and GPUI Live Watch coalesces overlapping background refreshes into a single flight to eliminate 30-second query pile-ups.
   - **Fast/Slow Dual-Lane Content Search & Poison-File Circuit Breaker**: Unfiltered `content:` searches now prioritize fast plain-text/code/lightweight files ahead of heavy COM IFilter/PDF formats, cap heavy-format worker concurrency via a bulkhead so slow legacy `.doc`/PDF files never stall an entire progressive slice, record slow files (`>= 1000ms`) into a bounded mtime-aware session negative cache, and keep active progressive scan plans intact across routine background USN flushes.
   - **Zero-False-Positive Hook Health, Latency Attribution & Clipboard Contention Retry**: Leaving a remote desktop window (`RemoteMaster`) now verifies structural hook/thread health instead of falsely reinstalling `WH_KEYBOARD_LL` after 3 seconds of idle; hook latency diagnostics now separate Tools3000's own callback time from downstream third-party hook chains; `SpotlightOverlay` adds a lock-free keyboard fast path; clipboard read/write helpers retry transient OS clipboard lock contention (`20×10ms` / `16×10ms`) to prevent silent paste drops in workflows.
   - **Lower Background Threads, Zero Zombie Thread Handles, Shared GPU Pipeline & IME Isolation**: Main-host OpenCV runs single-threaded synchronously (`--worker=ocr` and video workers keep full multi-threaded throughput) and screenshot selection QR detection now uses a single lazy serial worker with `200ms` debounce and instant cancellation—eliminating `CONCRT140` thread pools. Consolidated all 32+ Direct2D factory sites onto a single process-wide shared `ID2D1Factory1` + low-power D3D11/DXGI Flip-Model SwapChain pipeline (`SharedGpuContext`), eliminating Windows 11 WDDM per-capture `Event` handle leaks (`0.00/iter`) while capping post-capture private commit; Settings window now reuses its hidden GPUI surface with cold-path working-set trimming and bounded negative icon caching for instant reopen and zero handle growth. Migrated 26 one-shot background thread slots to an auto-reaping primitive (`ReapableThreadSlot`) for zero zombie thread handles, and wired `OcrResultWindow` plus read-only overlays to `WindowImeGuard` so browsing/copying OCR results never pulls third-party IME DLLs into `Tools3000.exe` while keeping inline editing and `Ctrl+F` Chinese input fully intact.

9. **Pin Toolbar Trigger Modes (`#473`), To Do Chinese IME Stability (`#474`) & `Shift+Key` Shortcut Override (`#475`)**
   - **Pin Toolbar Trigger Mode (`#473`)**: Added a 3-way segmented switch in *Settings -> Screen Capture -> Pin Live Text & Behavior*: **On Hover** (default, unchanged), **Click to Toggle** (zero clutter when hovering; left-click canvas to toggle a sticky toolbar without interfering with drag, double-click, or Live Text selection; click outside or press `Esc` to dismiss), and **Always Hidden** (pure image view with full right-click menu, shortcuts, and contextual text-selection bars).
   - **To Do Chinese IME Composition Guard (`#474`)**: Hardened both the To Do main composer and Quick Add popup against Windows 11 TSF / third-party Chinese IME candidate flickering and raw pinyin commits—window-level `Enter`/`Esc` interceptors now yield during active IME composition, dynamic NLP preview layout shifts freeze while composing, popup auto-dismiss whitelists mainstream IME candidate windows, and *Settings -> General -> Run as Administrator* now notes how privilege isolation interacts with hook-based third-party IMEs.
   - **Allow `Shift+Key` Global Hotkeys via Confirmation (`#475`)**: Single `Shift` shortcuts (such as `Shift+V` for Clipboard History) are no longer silently dropped by the hotkey recorder. Pressing `Shift+V` now opens the high-risk confirmation prompt warning that uppercase typing of that key will be intercepted globally, and—once confirmed—persists cleanly across restarts via low-level hook capture without accidentally toggling Chinese/English IME input; bare unmodified typing keys remain blocked with a clear explanation instead of failing silently.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.18-Setup.exe` / `Tools3000-v1.7.18-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.18**（以已正式发布的 **v1.7.17** 为对比基线）。本次版本全面强化底层稳健性与极客定制能力，上线 **外部短命 Shell/COM 隔离**、**贴图与演播室崩溃自动恢复**、**零泄漏真绿色便携模式**、**鼠标按键映射 + `F13–F24` 扩展键 + 应用专属超级面板**、**文本扩展器动态通配/正则与脚本执行**、**OCR 文本区一键译文切换**、**可拖拽居中动作流编辑弹窗**、**全场景框选一步直达与 `Alt + 左键框选` 录制**，并重塑了 **Studio Display 触发角可视化舞台**：

### 1. 外部短命高危 Shell / COM 进程隔离（杜绝三方插件连坐与 .NET CLR 污染，闲置 0 MB 占用）
- **高危外壳操作全面移出主进程**：系统右键菜单（`IContextMenu`）、文件属性弹窗、Shell 兜底启动、外壳缩略图提取、全部原生打开/保存文件对话框，以及需要外壳扩展参与的图标与属性读取，现按需在独立的短命隔离进程中执行，用完立即退出并由系统 100% 回收内存与三方 DLL，闲置期间 **0 MB 额外常驻内存**。
- **主进程纯原生纯净与彻底防连坐**：本地 `.exe`/`.dll`/`.ico`/`.lnk` 图标优先走零 COM 纯 Win32 快路径，杜绝第三方网盘外壳扩展与 `.NET CLR` 运行库被拉入 `Tools3000.exe` 主进程；即便遇到异常的第三方右键菜单扩展或损坏的缩略图解码器导致卡顿/崩溃，桌面上贴着的多张贴图、正在剪辑的录屏演播室、历史剪贴板与全局热键均不会受到任何波及。

### 2. 桌面贴图与录屏演播室崩溃自动恢复 + 启动链路四层加固（`#466`）
- **桌面贴图 600ms 崩溃热保护**：即使关闭了「开机恢复上次贴图」，只要屏幕上存在打开的贴图，后台也会以 `600ms` 轻量防抖持续维护独立崩溃恢复检查点；正常退出时自动清空不留残影，遇到意外闪退或断电后，下次启动自动将所有贴图（含位置、备注与标注）原样恢复。
- **录屏演播室 500ms 无损工程自动存档**：在演播室中进行拆分、变速、自动运镜、标注、字幕、水印、背景与导出参数调整时，每 `500ms` 自动原子保存轻量工程描述文件（仅关联原片路径，不复制大视频）；主动点「导出 / 保留原片 / 不保存退出」会自动清理存档，意外崩溃后下次启动自动拉回未完成的剪辑现场。
- **更新启动、跨账户 UAC 与杀软拦截全量校验加固（`#466` 感谢 `@hbzyb`）**：`Tools3000_GpuiHost.exe` 托管管道断连时严格快速退出不再弹出未连主程序的假设置窗，误直接双击时自动转发启动 `Tools3000.exe`；`NativeUiHostClient` 增加同用户 SID 校验并在 Medium-IL 宿主握手异常时自动降级标准权限重试；安装器升级为**编译期 SSOT 全量必选文件完整性校验**（自动覆盖全部核心可执行文件、`libwebp.dll` / `opencv_*.dll` / `av*.dll` / `Tools3000Core.dll` / `Tools3000_ClipboardUi.dll` 等全部运行库与 `Plugin_*.dll`），遇到 `ERROR_ACCESS_DENIED` 主动尝试原地改名腾位，若任一必选文件被 360/Defender 等安全软件拦截或静默隔离，在手动安装与应用内自动更新场景下均阻断半残启动并单次弹窗精准点名缺失文件。

### 3. 零泄漏真绿色便携模式（`#456`）
- **全模块 100% 收敛至 `<程序目录>\data\`**：便携模式（存在 `portable.flag`）下，所有配置、日志、崩溃转储、搜索索引与历史、贴图快照、录屏工程缓存、剪贴板历史、待办数据库、窗口几何缓存与窗口管理配置全部统一写入 `<程序目录>\data\`，实现 `C:\Users\...\AppData\Local\Tools3000` 与 `%APPDATA%\Tools3000` **零文件残留**。
- **老版本便携目录自动静默迁移**：首次升级启动时自动将此前散落在 `AppData` 中的旧版索引、待办与界面缓存迁移至程序目录 `data\`，零数据丢失、拔走 U 盘即完整带走。

### 4. 鼠标按键映射、键盘映射多应用分组（`#470`）、`F13–F24` 扩展键与「应用专属」超级面板（`#202`、`#442`、`#299`）
- **键盘映射多应用分组与跨方案规则复用（`#470` 感谢 `@studentluo`）**：键盘映射方案现支持**一套规则集同时绑定多个应用进程**（如把 VS Code、Notepad++、Cursor 归入同一「代码编辑器」分组改一处全联动），支持随时增删已绑定应用与重命名分组、新建方案时直接复制已有方案规则、跨方案批量导入或单条复制规则，并严格遵循「单应用专属 > 多应用分组 > 全局默认」优先级（热路径 0 额外开销）。
- **原生鼠标按键映射（`#202` 感谢 `@xiaomaimainp`，`#442`）**：在「键盘与鼠标映射」中新增独立「鼠标映射」页签，原生支持 **鼠标中键、侧键 X1 / X2、左右倾轮**，支持 **单击 / 双击 / 长按** 三种触发方式、按需屏蔽原生中键自动滚动图标、应用黑白名单，以及多鼠标场景下的可选硬件设备（VID/PID）定向过滤。
- **全量支持 `F13–F24` 扩展功能键**：键盘映射引擎与全局快捷键/动作流录制现全面放行罗技 Options+ / G HUB、雷蛇 Synapse、QMK / VIA 等外设驱动注入的 `F13–F24` 键，可自由绑定任意功能或直呼超级面板。
- **应用专属上下文超级面板（`#299`）**：为动作流设置「生效应用白名单」（如 `Code.exe`、`Figma.exe`、`Photoshop.exe` 等）后，在该软件内呼出超级面板时，专属动作会自动置顶归入顶部「应用专属」分组，搭配鼠标中键/侧键映射即可一键呼出当前软件的专属工具栏。

### 5. 文本扩展器动态通配/正则触发与脚本执行（`#426` 感谢 `@EyoungShieh1992`）
- **一条规则覆盖无限动态参数**：除传统固定缩写外，现支持 **通配符触发**（如 `date-*`，`*` 自动捕获为参数）与 **正则表达式触发**（如 `date-(\d+)` 提取分组），输入 `date-3` 即可动态计算 3 天后的日期并原位替换。
- **内置 Lua 5.5 零依赖毫秒执行 + 外部脚本异步桥接**：内嵌 Lua 5.5 引擎（`<1ms` 响应，零外部运行库依赖，内置参数、剪贴板、窗口上下文与日期函数），同时支持异步调用 **PowerShell / Python / Node.js / AutoHotkey v2** 外部脚本并配置超时，编辑器内自带实时沙箱试跑器，写完即可验证输出。

### 6. 全部专项框选「松手一步直达」与卡片级 `Alt + 左键框选` 触发录制
- **全场景零停顿直达**：预设动作流「框选一步识字并复制」「框选一步原位译图」、设置页「框选体验」以及独立截图识字 / 截图翻译热键统一走单意图直达通道——鼠标拉框松手（或单击吸附窗口）即直接输出 OCR 文字或双语译文，松手时按住 `Alt` 仍可停留在工具栏微调；同步加固热键残留 `Alt` 状态与误触单击全屏防抖。
- **卡片级「设拖框」交互录制与智能冲突化解**：所有「框选屏幕触发」动作流卡片（含内置预设，无需先复制）紧邻「设热键」新增「设拖框」实时录制槽，原生支持 `Alt + 左键`、`Ctrl + 左键`、`Shift + 左键`、`Ctrl + Alt + 左键`、`Alt + 右键`、`鼠标中键`、`侧键 X1/X2` 等安全组合（`12px` 轻点死区不破坏 VS Code 多光标或正常点击），并与「窗口管理 · Alt 拖拽」实时冲突检测、一键化解。

### 7. OCR 文本区一键译文切换（`#463`）、动作流悬浮弹窗（`#462`）、本地时区备份时间（`#461`）与触发角舞台精雕
- **OCR 右侧文本区「译文 / 原文」即时切换（`#463`）**：OCR 结果窗口右侧文本区工具栏新增独立「翻译 / 原文」切换按钮（与简繁互转并列），直接复用当前默认翻译引擎与目标语言对识别文本进行异步翻译、本地缓存秒切对照，复制时同步跟随当前显示的原文或译文。
- **动作流与手势新建/编辑弹窗「单焦点因果流」降噪重塑（`#462` 感谢 `@EyoungShieh1992`）**：动作流编辑升级为可拖拽居中悬浮窗（关闭后保留底层列表滚动位），并与「新建/编辑手势规则」弹窗统一采用低认知负荷单列因果流设计——模板、步骤积木与 60 项内置功能选择器默认收起、点选即用即收，彻底消除双滚轴打架、冗余角标与满屏 `...` 截断。
- **备份文件名与历史记录本地时区对齐（`#461` 感谢 `@EyoungShieh1992`）**：修复手动/自动备份压缩包文件名、备份历史、同步日志与反馈历史按 UTC 显示导致东八区相差 8 小时的问题，全链路统一按系统本地时区呈现。
- **Studio Display 触发角舞台重塑与显示器零漏角修复**：修复全站显示器预览外壳的顶角圆角外溢问题（严格对齐 `7.5px` 数学同心内圆角，同步惠及触发角与窗口管理分屏预览）；彻底移除旧版游离 L 折线与悬浮细条，升级为「贴角同心扇面口袋 + 贴边磁吸感应岛」一体化交互，未绑定热区静谧降噪，深浅双主题更通透高级。

### 8. 搜索服务防抢占冷修剪、全文快慢双车道、键钩防误报与宿主线程句柄瘦身
- **搜索服务合作式冷修剪与 Live Watch 单飞合并刷新**：彻底根治后台闲置内存修剪 Watchdog 与活跃搜索之间的 TOCTOU 竞态（不再在用户搜索途中撞锁卡顿 4 秒或半路抽干热页），自动冷修剪在每个重阶段边界均向新到来的用户查询合作式让权；同步修复 GPUI 搜索窗 Live Watch 静默刷新在途叠发问题，根除高变动磁盘下的 30 秒查询车队超时。
- **文档正文全文检索三层快慢车道与毒丸慢文件熔断**：未显式限定重格式时，正文检索优先扫纯文本/代码/轻文档实现冷启动秒出首屏，对重型 PDF/旧版 Office COM IFilter 施加舱壁并发上限防止单份毒丸文件卡死整个并发分片，单文件慢于 `1000ms` 自动记入本会话 `mtime` 感知有界负缓存并输出脱敏诊断日志；后台日常增量 USN 刷新不再误杀客户端正在翻页的渐进候选计划。
- **远控切出零误报键钩自愈、延迟归因拆分与剪贴板撞锁自愈**：离开远控窗口（`RemoteMaster`）改为结构健康与轻量消息泵探针核验，彻底消除每次切出远控超 3 秒即误判死钩并反复重装的日志刷屏；键钩延迟监控彻底拆分为「本程序自身耗时」与「下游三方软件钩子链耗时」；`SpotlightOverlay` 补齐键盘钩子无锁快路径；剪贴板读写全链路加固瞬态锁竞争重试（写 20 次 / 读 16 次），防止动作流与多工具并发操作剪贴板时静默丢写。
- **宿主线程、共享 GPU 渲染管线、内核句柄零泄漏与按需 IME 隔离**：桌面常驻主进程 OpenCV 收敛为单线程同步执行（独立短命 `--worker=ocr` 与视频导出进程保持完整多线程吞吐），截图选区二维码检测改为单一惰性复用串行线程 + `200ms` 选区防抖与即时取消，根除 `CONCRT140` 线程池；全仓 32 处 Direct2D 工厂统一收口至进程级共享低功耗 `SharedGpuContext` + `CaptureRenderer` 现代 DXGI Flip-Model 管线，彻底根治 Windows 11 反复 `D2D1CreateFactory` 导致的逐次截图 `+8 Event` 句柄泄漏与 4K 截图驱动私有提交滞留；设置中心纳入隐藏复用与冷路径工作集修剪（配合进程图标有界负缓存），实现二次秒开与零句柄增长；全仓 26 处一次性后台线程槽位统一收口至自动回收原语 `ReapableThreadSlot`，实现长驻零僵尸线程句柄；为 `OcrResultWindow` 与只读浮层补齐 `WindowImeGuard`，常规识字浏览/复制全程 0 第三方输入法 DLL 注入主进程，同时 100% 保留点击改字与 `Ctrl+F` 查改时的中文输入。

### 9. 贴图工具栏显示时机 3 档开关（`#473`）、待办中文输入法稳定性加固（`#474`）与 `Shift+单键` 二次确认绑定（`#475`）
- **贴图工具栏显示时机 3 档开关（`#473`）**：在「设置 -> 截图与贴图 -> 贴图选字与交互」新增 3 档分段开关——**悬停显示**（默认，保持原体验）、**单击显隐**（鼠标划过贴图完全无遮挡且保留滚轮/快捷键，左键纯短单击画布零延迟展开/收起粘滞工具栏，与拖拽移动、双击及实况选字零冲突，失焦或按 `Esc` 自然收起）以及**始终隐藏**（纯图浏览，右键菜单、快捷键与划字操作条照常可用）。
- **待办（To Do）中文输入法组字稳定加固（`#474`）**：全面加固待办主窗与快速添加窗的中文 IME 组字路径——组字期间窗口级 `Enter`/`Esc` 拦截自动放行不抢键、冻结动态自然语言预览条高度避免输入框坐标跳动导致 Win11 TSF / 第三方输入法候选框闪烁或原始拼音上屏、自动收起看门狗补全主流输入法候选窗白名单，并在「设置 -> 常规 -> 以管理员权限运行」补充提权与 Hook 型第三方输入法的权限交互说明。
- **支持 `Shift+单键` 经高危二次确认强制绑定（`#475`）**：修复录制 `Shift+V` 等纯 `Shift` 组合键时静默无反应的问题——现按下 `Shift+V` 会弹出高危风险确认框明确提醒「全局绑定将拦截大写 `V` 输入，建议改用 `Alt+V` / `Ctrl+Shift+V`」，确认「仍要强制绑定」后即由底层钩子原子接管、重启持久化生效且防误触中英文切换；裸普通输入键保持禁止并给出明确原因提示。

---

## 升级方式

- **应用内一键升级（`v1.7.17` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.18-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.18-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.18-Setup.exe` | `7914c56c0b1f628f82b6e612ed70409139fcfb24fa7b1e23c84983f6bd9ed389` | [VirusTotal 查验](https://www.virustotal.com/gui/file/7914c56c0b1f628f82b6e612ed70409139fcfb24fa7b1e23c84983f6bd9ed389) |
| `Tools3000-v1.7.18-win-x64-portable.zip` | `879bcac24848c658baa2b8f6e82c3594b7a065cc990a4d4ef61d83da7f7393aa` | [VirusTotal 查验](https://www.virustotal.com/gui/file/879bcac24848c658baa2b8f6e82c3594b7a065cc990a4d4ef61d83da7f7393aa) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.18-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.18-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
