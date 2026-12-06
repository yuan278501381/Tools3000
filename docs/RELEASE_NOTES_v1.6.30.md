# Tools3000 v1.6.30 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.30** (compared against **v1.6.29**). This release introduces a brand-new native desktop engine for Clipboard History (`Alt+V`) with hardware-adaptive zero-stall loading across Windows 10, Windows 11, and mechanical hard drives (HDDs), alongside five community-driven workflow upgrades across the system tray, global hotkeys, mouse gestures, and QuickLook preview:

1. **Brand-New Native Clipboard History Engine (Zero WebView2 Overhead)**
   - **Faster & Lighter Than Ever**: Clipboard History (`Alt+V`) now runs on a dedicated native desktop UI engine with **zero background browser processes**, cutting warm opens to ~16 ms and drastically lowering memory footprint—while completely removing the legacy browser-based popup implementation.
   - **Refined Visual Polish & Full Feature Continuity**: Preserves every existing workflow—focus-preserving instant paste, `Alt+1..9` / `Alt+Shift+1..9` quick paste, drag-and-drop into any app, rich text (HTML/RTF) preservation, custom groups, inline text editing, multi-select merge paste, and Paste Queue—enhanced with layered concentric input focus rings, clean card/scrollbar spacing, a tidy single-row default footer, crisp high-DPI Lucide vector icons, Source Han Sans typography, Dark/Light themes, 6 accent colors, and all 16 UI languages (including Arabic RTL and custom language packs).

2. **Six Everyday Productivity Upgrades in Clipboard History**
   - **Virtualized 5,000-Item History**: Browse up to 5,000 entries smoothly at 60–120 FPS, lifting the previous 120-item list limit.
   - **Resizable Split Preview Pane**: Drag the center divider to customize the list-to-detail ratio with automatic persistence.
   - **One-Click Color Format Copy**: Click any color entry's `HEX`, `RGB`, or `HSL` badge in the detail pane to copy immediately.
   - **Structured File List Preview**: Displays each file's name, parent folder, and availability status with one-click folder reveal and path copy.
   - **Enhanced Paste Queue Controls**: Added step-back and reorder controls alongside sequential paste and Auto-Fill Tab.
   - **Direct Image Actions & Context Menu**: Right-click cards for quick actions, or open copied images in the built-in viewer, pin (`F3`), run offline OCR / in-place translation, or save as PNG.

3. **Hardware-Adaptive Loading Across HDD, Windows 10 & Windows 11**
   - **Zero-Stall Non-Blocking Loading**: Pressing `Alt+V` right after startup or on mechanical hard drives never stalls mouse gestures, tray interactions, or other hotkeys. First-screen entries appear immediately while remaining history, thumbnails, and file checks load progressively at low disk I/O priority.
   - **Device-Tiered Caching & Crisp First-Frame Rendering**: Automatically adapts pre-warming, thumbnail retention, and cleanup budgets to RAM capacity, drive type (SSD vs. HDD), and Windows 10/11 chrome—with zero cold-start glitches, zero white/black flashes, and zero background footprint when Clipboard History is disabled.

4. **Five Community-Driven Efficiency Upgrades**
   - **Custom Left-Click Action for the System Tray Icon** (`Settings -> General -> System Tray Icon Left-Click`): Added a new **"Single-Click to Trigger Feature"** mode—defaulting to **Region Screenshot** (Snipaste-style instant capture) and customizable to Screen Recording, OCR, Pin Paste, Clipboard History, Quick Search, In-Place Translation, or Pause/Resume Mouse Gestures—while keeping right-click for the tray menu and middle-click for quick settings access (thanks to `@yecolor` in `#99`).
   - **CMD / PowerShell Command Actions for Mouse Gestures**: Mouse gestures now support executing **CMD**, **PowerShell**, or **PowerShell 7 (`pwsh`)** commands with optional Windows Terminal integration, automatic current-window/folder working directory resolution (`{{dir}}`, `{{file}}`, `{{title}}`, `{{exe}}`, `{{clipboard}}` template variables), and hidden/auto-close/keep-open window modes (thanks to `@yami1772` in `#98`).
   - **`PrintScreen` & Solo Function Key Hotkey Recording**: The Hotkey Recorder now captures `PrintScreen` (solo or with modifiers) as well as system-intercepted standalone keys (`F1–F24`, `Pause`, `ScrollLock`, media keys) without triggering the Windows Snipping Tool on key release, and recognizes `PrtSc`/`PrtScr` aliases (thanks to `@g-o-d-v` in `#97`).
   - **Targeted "Minimize to System Tray" Gesture & Searchable Built-in Command Picker**: Fixed gesture-triggered **Minimize to System Tray** to always target the window under the gesture start point rather than the wrong foreground window, and upgraded the built-in command selector to a grouped, searchable picker built for future command expansion (thanks to `@xkonglong` in `#90`).
   - **QuickLook Space Preview for Total Commander & Coodesker**: Spacebar QuickLook preview now detects selected files in **Total Commander** and **Coodesker** (both standalone windows and desktop boxes), with individual per-adapter toggles right under the QuickLook card in `Settings -> Modules` (thanks to `@FengAiLing2016` in `#72`).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.30-Setup.exe` / `Tools3000-v1.6.30-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.30**（以已正式发布的 **v1.6.29** 为对比基线）。本版本将剪贴板历史悬浮面板（`Alt+V`）全面重构为全新原生桌面引擎并彻底移出旧版浏览器壳实现，带来面向机械硬盘（HDD）与 Windows 10/11 的全链路分级流畅体验，同时集中落地了 5 项来自社区反馈的高频效率升级：

### 1. 全新原生剪贴板历史引擎（告别 WebView2，更快、更轻、更精致）
- **零浏览器子进程、极速响应**：剪贴板历史悬浮面板改由纯原生桌面引擎驱动，未呼出前零常驻负担，热呼出仅约 **16ms**，内存占用降至旧版的零头，并彻底移出旧版浏览器悬浮窗实现；
- **精致桌面交互质感 + 16 语种高清呈现**：完整延续无抢焦即点即贴、`Alt+1..9` / `Alt+Shift+1..9` 快捷直贴、直接拖拽到任意窗口/聊天/文档、HTML/RTF 富文本留存、自定义收藏分组、纯文本内联编辑、Ctrl/Shift 多选合并粘贴与粘贴队列；配套双层同心焦点环与柔光动效、独立分组确认按钮、清爽单行底栏与卡片滚动条独立间距，并支持深浅主题、6 色动态主题色、高分屏矢量图标、思源黑体与全 16 语种（含阿拉伯语 RTL 镜像与自定义语言包）。

### 2. 剪贴板历史 6 项高频体验升级
- **最高 5,000 条真虚拟化流畅滚动**：打破旧版 120 条渲染上限，数千条历史记录依然流畅滚动不卡顿；
- **左右分栏自由拖拽**：拖动列表与详情之间的分割线即可自定义宽度比例并自动记忆；
- **色值一键复制**：颜色条目的 `HEX` / `RGB` / `HSL` 色值胶囊支持一键点击复制并弹出轻提示；
- **文件条目结构化预览**：右侧清晰展示每个文件名称、目录与存在状态，支持一键定位打开所在文件夹（兼容主流第三方文件管理器）或批量复制路径；
- **更完整的粘贴队列控制**：面板内直接支持队列上一步回退、顺序微调、顺次粘贴与自动填表；
- **卡片右键快捷菜单与看图直达**：支持卡片右键快捷操作、一键调用内置看图器打开、贴图（`F3`）、离线 OCR、原位翻译及另存为 PNG。

### 3. 面向机械硬盘（HDD）、Windows 10 与 Windows 11 的全链路分级流畅体验
- **永不卡顿的非阻塞加载与两阶段秒出**：无论是刚启动还是机械硬盘高负载场景，按 `Alt+V` 都绝不会阻塞鼠标手势、托盘或其他快捷键响应；首屏条目毫秒直出，其余历史、图片缩略图与文件状态均在后台低磁盘 I/O 优先级渐进补全；
- **按硬件智能分级保活，关闭即零占用**：自动识别内存容量、系统/安装/数据盘介质（覆盖 C 盘固态 + D 盘机械盘双盘机型）及 Windows 10/11 环境，分级调节开机错峰预读、大图秒清与缩略图保活时长；若在设置中关闭剪贴板历史，启动期间保持零读盘、零预热、零后台占用；
- **首帧零闪屏与固定位置精准记忆**：优化冷启首帧渲染一致性、图片复制粘贴与拖拽流畅度，确保「固定位置与大小」模式在多屏混合缩放及反复开关后始终精准不漂移。

### 4. 五项社区共创高频效率升级
- **系统托盘左键单击一键直达自定义功能**（感谢 `@yecolor` 在 `#99` 提出的建议）：在 `设置 -> 常规 -> 托盘图标左键点击` 中新增**「单击打开功能」**模式，默认点击即直接进入**区域截图**（类 Snipaste 顺手体验），也可自由设为屏幕录制、OCR 识字、贴图、剪贴板历史、快速搜索、原位翻译或暂停/恢复鼠标手势；右键仍呼出托盘控制舱，中键可直开设置页；
- **鼠标手势新增「执行命令行（CMD / PowerShell）」动作**（感谢 `@yami1772` 在 `#98` 提出的建议）：编辑手势动作时可直接选择执行 `CMD`、`PowerShell` 或 `PowerShell 7 (pwsh)` 命令，支持可选 Windows Terminal 运行、自动继承当前活动窗口/文件夹工作路径、使用 `{{dir}}` / `{{file}}` / `{{title}}` / `{{exe}}` / `{{clipboard}}` 上下文模板变量，以及静默后台、执行后关闭或保留终端窗口三种模式；
- **快捷键录制器全面支持 `PrintScreen` 与独立功能键**（感谢 `@g-o-d-v` 在 `#97` 提供的详尽复现与精准定位）：现在可直接录制单独的 `PrintScreen`（及任意修饰组合键）和 `F1–F24`、`Pause`、`ScrollLock`、媒体键等易被系统截胡的单功能键，松键时不再误唤系统自带截图工具，并补齐 `PrtSc`/`PrtScr` 别名解析；
- **手势「最小化到系统托盘」精准作用于手势落点窗口 + 内置命令选择器升级**（感谢 `@xkonglong` 在 `#90` 提出的建议）：修复手势触发「最小化到系统托盘」时可能作用到错误窗口的问题，确保精准收纳手势起手处目标窗口；同时将内置命令下拉框升级为支持关键词搜索与分类分组的现代选择器，便于快速定位命令；
- **空格快速预览（QuickLook）适配 Total Commander 与 Coodesker（酷呆桌面）**（感谢 `@FengAiLing2016` 在 `#72` 提供的反馈）：在 Total Commander 与酷呆桌面（含独立窗口与桌面整理盒子）中选中文件按空格即可直接呼出快速预览，并在 `设置 -> 功能模块` 空格快速预览卡片下提供各第三方软件适配独立开关。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.30-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.30-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.30-Setup.exe` | `862d7557253181201453f827c6c9a2bbbffef9f4eb107a260037a5a9be9427ee` | [VirusTotal 查验](https://www.virustotal.com/gui/file/862d7557253181201453f827c6c9a2bbbffef9f4eb107a260037a5a9be9427ee) |
| `Tools3000-v1.6.30-win-x64-portable.zip` | `77934f8c43b59bbddc94de9e2567ef7fc04815f2cc15264b8be440c4305f89ab` | [VirusTotal 查验](https://www.virustotal.com/gui/file/77934f8c43b59bbddc94de9e2567ef7fc04815f2cc15264b8be440c4305f89ab) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.30-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
