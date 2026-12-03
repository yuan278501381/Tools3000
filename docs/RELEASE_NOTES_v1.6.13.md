# Tools3000 v1.6.13 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.13** (compared against **v1.6.12**). This feature and stability milestone introduces a unified **Keyboard Remapper** (replacing CapsLayer with zero-loss auto-migration), **occlusion-proof WGC Window Recording** with per-app audio isolation, **Listary-style File Dialog Auto-Switch & Direct-Type Search**, an **instant offline Search Calculator**, **Hot Corner Start Menu & custom shortcut actions**, **anti-flicker capture detection**, and major **WebView2 crash self-healing & HDD responsiveness** upgrades:

1. **Unified Keyboard Remapper (Key/Shortcut Remap, Silent CLI/App Launcher & CapsLock Layer)** *(#58, thanks to `@Dreamboat-Q`)*
   - **Four Remapping Workflows in One Clean Workbench**: Evolved the former CapsLayer module into the unified **Keyboard Remapper** (`Settings -> Modules -> Keyboard Remapper`, default OFF with zero hooks; existing CapsLayer configurations migrate automatically on first launch). Supports **Single Key -> Key** (`CapsLock -> Esc`, `Insert -> Delete`), **Single Key -> Shortcut** (`F1 -> Win+Tab`, `Insert -> Ctrl+C`), **Shortcut -> Shortcut** (`Ctrl+Q -> Ctrl+W`, `Win+Alt+V -> Win+Shift+V`), and **Key/Shortcut -> Run Program or CLI Tool** with custom arguments, working directory, **silent no-console-flash execution**, admin option, and a **Test Run** button (e.g., `nircmd.exe changesysvolume -2500`).
   - **Per-App Profiles, Optional CapsLock Layer & Safety Guardrails**: Configure rules globally or override per application, keep or disable the ergonomic `CapsLock + I/J/K/L / Vim / E/S/D/F` navigation layer independently, and rely on built-in OS protection (`Ctrl+Alt+Delete` and `Win+L` are never intercepted) plus nanosecond pass-through for unmapped keys.
2. **Occlusion-Proof Window Recording (WGC), Per-App Audio & Silent Background Mode** *(thanks to Linux.do `@Jin`)*
   - **Record Only the Target Window**: When selecting a window in screen recording, switch cleanly to **Window Record** — the selected window (such as a meeting or browser window) keeps recording smoothly at 60 FPS even when covered by other windows, automatically hides the yellow capture border on supported Windows builds, keeps the audio stream intact if minimized, and gracefully finishes saving if the window closes.
   - **Per-App Audio & Background Send-to-Back**: Toggle **Target Window Audio Only** in the recording menu (Windows 10 20348+ / Windows 11, gracefully falling back to system audio on older builds) so unrelated notification sounds stay out of your recording, and use the floating pill's **Background** button to push the window quietly behind your work instead of minimizing it.
3. **File Dialog Auto-Switch & Direct-Type Inline Search** *(thanks to Linux.do `@calg`)*
   - **Automatic Path Sync (Auto-Switch)**: Switch from a Windows Open/Save dialog to Explorer (or a supported third-party file manager) and switch back — the dialog automatically jumps to that folder without pressing any hotkey, while strictly preserving Save-As filenames and staying clear of installer wizards.
   - **Direct-Type Inline Search**: Start typing letters or numbers directly inside a file dialog's file list to summon inline search with your first character pre-filled (strictly avoiding filename inputs, address bars, `F2` rename, and `Space` QuickLook). An optional opt-in toggle is also available for native Windows Explorer (default OFF), navigating in-place inside Windows 11 tabs.
4. **Search Instant Offline Calculator, Mouse-Only Help & Native System Command Icons** *(thanks to Linux.do `@calg`)*
   - **Instant Offline Calculator**: Type math expressions like `23*5+5` or `(128+64)/4` directly in `Alt + Space` Search to see live results in a non-intrusive banner above regular results (never blocking `*` wildcard or file/content searches); press `Enter` or click to copy.
   - **Zero Hardcoded `F1` & Crisp Native Icons**: Removed the hardcoded `F1` help shortcut inside Search so it never collides with your screenshot hotkey (syntax help now opens cleanly via mouse click), and restored authentic native icons for `.cpl` / `.msc` system commands such as `env`.
5. **Precision Capture Aspect-Ratio Fix & Four-Layer Anti-Flicker Detection** *(thanks to Linux.do `@jiujiula99`, `@calg`)*
   - **Zero Shrink on Release**: Fixed locked aspect-ratio selection shrinking or shifting on mouse release, prevented unwanted highlight overshoot beyond the cursor, cleared sticky aspect-ratio locks between sessions, and made the HUD aspect-ratio badge clickable to unlock back to Free mode.
   - **Smooth Web Element Snapping**: Eliminated rapid box flickering when gliding across narrow gaps between dense web elements by adding asymmetric expansion dwell, fast-sweep velocity throttling, and brief damped transitions.
6. **Hot Corner Enhancements & Diagonal Mouse Gesture Fixes** *(#56, #57, thanks to `@Dreamboat-Q`)*
   - **Hot Corner Start Menu & Custom Shortcuts (#57)**: Added **Show Start Menu** and **Send Custom Shortcut** actions to Hot Corners, with native recording support for system combos such as `Win`, `Win+Tab`, `Win+E`, `Ctrl+Shift+Esc`, and `Alt+Tab`.
   - **Reliable Diagonal Gestures & Persistence (#56)**: Improved diagonal gesture geometry recognition so natural diagonal strokes are no longer misclassified as two-step orthogonal moves, and fixed the **Replace all similar gesture tracks** toggle failing to save when turned off.
7. **WebView2 Crash Self-Healing, HDD Responsiveness, Quick Switch & Scrolling Capture Fixes** *(#53 `@fxzou`, #55 `@KittyBug`, #59 `@xwshan`; thanks to Linux.do `@薛定谔的狗`)*
   - **Automatic Recovery After WebView2 Process Exit (#59)**: All five WebView2 windows (Search, Settings, Tray, Clipboard, QuickLook) now automatically detect browser process termination and rebuild cleanly instead of staying stuck on the loading screen, while eliminating needless HDD disk flushes, redundant Authenticode checks, and disabled-plugin IPC warnings.
   - **Rock-Solid `Alt+Tab` Quick Switch (#53) & Manual Scroll Capture (#55)**: Fixed Windows 11 `Alt+Tab` multi-tap falling back to native switcher or stalling on release, added intelligent game-only auto-mute, and enabled instant physical wheel takeover during scrolling capture without premature "scrolling too fast" aborts.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.13-Setup.exe` / `Tools3000-v1.6.13-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.13**（以已正式发布的 **v1.6.12** 为对比基线）。本版本带来多项高频生产力大升级与深度稳定性修复，涵盖统一键盘映射引擎、独立窗口防遮挡录屏、文件对话框切窗自动同步与直接打字搜索、搜索即时计算器、触发角自定义快捷键，以及截图防闪烁、斜向手势、窗口速切、长截图与机械硬盘/WebView2 自愈等全链路打磨。

### 1. 升级为统一「键盘映射」模块：单键/快捷键改键与无黑框运行外部程序（#58，感谢 `@Dreamboat-Q`）
- **一套工作台覆盖四大改键场景**：将原「Caps 引导改键」全面升级为统一「键盘映射」模块（`设置 -> 功能模块 -> 键盘映射`，默认关闭零钩子；老版本 Caps 引导配置升级后首次启动自动无损迁入）：
  - **单键改单键**：如 `CapsLock -> Esc`、`Insert -> Delete`、`F1 -> F2`；
  - **单键发组合快捷键**：如 `CapsLock -> Ctrl+Shift+Esc`、`F1 -> Win+Tab`、`Insert -> Ctrl+C`；
  - **快捷键改快捷键**：如 `Ctrl+Q -> Ctrl+W`、`Ctrl+Shift+S -> Ctrl+Alt+S`、`Win+Alt+V -> Win+Shift+V`，差量同步修饰键不抖动不卡键；
  - **单键/快捷键带参运行外部程序**：支持浏览可执行文件或脚本、自定义命令行参数与工作目录、默认**静默无黑框运行**（如 `C:\Windows\nircmd.exe` 搭配 `changesysvolume -2500` 调节音量）、可选管理员权限及弹窗内一键「测试运行」即时校验。
- **全局 + 按应用独立配置 + 可选 CapsLock 引导层**：支持按前台软件独立覆盖规则与游戏/远控一键排除；内置独立开关保留熟悉的 `CapsLock + I/J/K/L / Vim / E/S/D/F` 导航预设；永久保护 `Ctrl+Alt+Delete` 与 `Win+L` 不可拦截，日常未映射按键纳秒级直通零感知。

### 2. 独立窗口防遮挡录屏、仅录单应用声音与静默后台模式（感谢 Linux.do `@Jin`）
- **纯净窗口录制（防遮挡不穿帮）**：录屏点选窗口后可一键切换为「窗口录」，即使目标窗口（如腾讯会议、浏览器或文档）被其他软件完全盖住，依然持续 60FPS 纯净录制目标画面且不拍进其他窗口；支持自动隐藏系统采集黄框，目标窗口关闭时自动优雅封尾保存；
- **仅录目标窗口声音**：在录屏更多设置中新增「仅录目标窗口声音」选项（Windows 10 20348+ / Windows 11），精准隔离所录应用的音频，不混入其他聊天或系统提示音（旧版系统自动平滑回退全系统声音）；
- **灵动岛「后台」静默置底与最小化保活**：录制悬浮条新增「后台」按钮，一键将录制窗口静默置底于其他工作窗口之后继续 60FPS 流畅绘制（停止录制自动还原）；即便手动最小化窗口，也保持末帧画面不黑屏、录音 100% 连续不断流。

### 3. 文件对话框「切窗自动同步路径」与直接打字搜索（感谢 Linux.do `@calg`）
- **切窗自动同步路径（Auto-Switch）**：从系统的打开/保存文件对话框切换去资源管理器（或支持的第三方文件管理器）浏览目录，再切回对话框时，免按任何快捷键自动跳转到刚刚查看的文件夹；严格保留另存为文件名、避让软件安装向导，且脱离工具条独立生效；
- **文件对话框直接打字唤起内嵌搜索**：当焦点在对话框文件列表区时，直接敲击字母或数字即可自动带入首字符秒开内嵌极速搜索；智能避让文件名输入框、地址栏、`F2` 重命名与空格快速预览；
- **原生资源管理器直接打字搜索（可选）**：在 `设置 -> 文件对话框助手` 中新增独立可选开关（默认关闭），开启后在 Windows 原生资源管理器文件列表区直接打字即可唤起内嵌搜索，并在 Windows 11 多标签页内原地跳转或高亮定位目标文件。

### 4. 搜索中心新增即时离线计算器、移除写死 `F1` 与修复系统命令原生图标（感谢 Linux.do `@calg`）
- **即时离线计算器**：在 `Alt + Space` 搜索框中直接输入算式（如 `23*5+5`、`(128+64)/4` 等）即可在结果顶部即时展示高精度计算结果卡片，回车或点击一键复制；旁路展示绝不干扰 `*` 模糊通配符、文件检索与文档内容搜索；
- **消除搜索页 `F1` 冲突**：移除搜索界面写死的 `F1` 帮助快捷键，改为点击顶部帮助按钮或空态提示条打开语法指南，彻底避免与截图 `F1` 快捷键打架；
- **恢复系统命令原生图标**：修复搜索 `env` 等 `.cpl` / `.msc` 系统管理工具时显示通用默认图标的问题，准确还原 Windows 系统自带原生图标。

### 5. 截图固定比例松手防缩水与网页密集元素防闪烁优化（感谢 Linux.do `@jiujiula99`、`@calg`）
- **固定比例所见即所得**：修复开启固定比例（如 `1:1`）框选截图松手瞬间选区变小、光标下方多余高亮以及固定比例跨次截图残留锁死的问题；点击顶部尺寸条上的比例徽章即可一键解锁回自由模式；
- **网页密集元素四层防闪烁**：优化鼠标在网页大量紧凑卡片/按钮之间的缝隙快速划过时的自动元素捕捉稳定性，避免缝隙处反复跳回整页大框引发的视觉闪烁，同时保持相邻控件之间 0ms 干脆利落的切换手感。

### 6. 触发角新增系统级动作与斜向鼠标手势识别修复（#56、#57，感谢 `@Dreamboat-Q`）
- **触发角支持「显示开始菜单」与「发送自定义快捷键」（#57）**：可在屏幕四角直接绑定弹出 Windows 开始菜单，或发送任意自定义快捷键组合，原生支持录制并稳定触发 `Win`、`Win+Tab`、`Win+E`、`Ctrl+Shift+Esc`、`Alt+Tab` 等系统组合键；
- **全面修复斜向手势误判与相似轨迹开关保存（#56）**：优化斜向轨迹几何判定，自然划出的斜线手势（如右上、左下等）不再轻易误判为连续两段直角方向；修复取消勾选「替换所有相似手势轨迹」保存后自动恢复勾选的问题。

### 7. WebView2 进程异常自愈、机械硬盘流畅度、窗口速切与长截图修复（#53 `@fxzou`、#55 `@KittyBug`、#59 `@xwshan`；感谢 Linux.do `@薛定谔的狗`）
- **WebView2 崩溃/被强杀后自动无感自愈（#59）**：搜索、设置、托盘、剪贴板与快速预览五大窗口全面接入浏览器进程异常退出监听与自动重建机制，即使后台 WebView2 进程意外退出或被手动结束，再次打开即可自动恢复，不再永久停留在启动加载界面；同步大幅削减闲置落盘、重复验签与禁用模块无用请求，显著改善机械硬盘设备打开托盘菜单与搜索界面的流畅度；
- **窗口速切 (`Alt+Tab`) 与长截图手动滚动稳定性提升（#53、#55）**：根治 Windows 11 下按住 `Alt` 连按 `Tab` 触发系统原生切换或松手卡死的问题，精准识别仅在全屏游戏下自动静默；优化长截图手动滚轮接管体验，放慢滚动可自动续接，不再动辄误报「滚动过快」而中断拼接。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.13-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.13-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.13-Setup.exe` | `a5b6d253051769528516df2242e32aed9c7ff238f29f973552b91db3ddb03081` | [VirusTotal 查验](https://www.virustotal.com/gui/file/a5b6d253051769528516df2242e32aed9c7ff238f29f973552b91db3ddb03081) |
| `Tools3000-v1.6.13-win-x64-portable.zip` | `d4c78e610c413ce3c0fe294d3e6acf40a64cb07daf54ef0f9895409afc424a7a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d4c78e610c413ce3c0fe294d3e6acf40a64cb07daf54ef0f9895409afc424a7a) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.13-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
