# Tools3000 v1.6.30 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.30** (compared against **v1.6.29**). This release replaces the legacy browser-based Clipboard History popup with a brand-new native desktop engine, cutting memory overhead and startup latency while delivering smoother visual clarity and hardware-adaptive loading across Windows 10, Windows 11, and mechanical hard drives (HDDs):

1. **Brand-New Native Clipboard History Engine (Zero WebView2 Overhead)**
   - **Faster & Lighter Than Ever**: Clipboard History (`Alt+V`) now runs on a dedicated native desktop UI engine with **zero background browser processes**, dropping popup invocation to ~16 ms on warm opens and reducing memory usage to a fraction of the legacy implementation—while completely removing the legacy browser-based popup code.
   - **Full Feature Continuity & Crisp High-DPI Vector Rendering**: Preserves all existing workflows—focus-preserving instant paste, `Alt+1..9` / `Alt+Shift+1..9` quick paste, drag-and-drop into any app, rich text (HTML/RTF) preservation, custom groups, inline text editing, multi-select merge paste, and Paste Queue—rendered with crisp high-DPI vector icons, Source Han Sans typography, adaptive Dark/Light themes, 6 accent colors, and all 16 UI languages (including Arabic RTL and custom language packs).

2. **Six Everyday Productivity Enhancements in Clipboard History**
   - **Virtualized 5,000-Item History**: Effortlessly browse up to 5,000 clipboard entries with smooth 60–120 FPS scrolling, lifting the previous 120-item list cap.
   - **Resizable Split Preview Pane**: Drag the center divider to customize the list-to-detail width ratio; your layout is saved automatically.
   - **One-Click Color Format Copy**: Click any color entry's `HEX`, `RGB`, or `HSL` pill in the detail pane to copy it instantly with subtle toast feedback.
   - **Structured File List Preview**: File entries display structured cards showing file availability, one-click folder reveal (compatible with third-party file managers), and quick path copy.
   - **Enhanced Paste Queue Controls**: Added step-back and reorder controls directly in the Paste Queue bar alongside sequential paste and Auto-Fill Tab.
   - **Direct Image Actions & Card Context Menu**: Right-click any card for instant actions, or open copied images directly in the built-in image viewer, pin them (`F3`), run offline OCR / in-place translation, or save as PNG.

3. **Hardware-Adaptive Loading & Smooth Experience on HDD, Windows 10 & Windows 11**
   - **Non-Blocking Startup & Two-Stage Instant List**: Opening Clipboard History never stalls global hotkeys, mouse gestures, or tray interactions—even on slower mechanical hard drives (HDDs) or right after Windows startup. The first screen of entries appears immediately while remaining history, thumbnails, and file availability load cleanly in the background at low disk I/O priority.
   - **Smart Device-Tiered Caching & Zero-Flash Chrome**: Automatically adapts pre-warming, thumbnail retention, and memory cleanup to your RAM size, drive type (SSD vs. HDD, including dual-drive setups), and Windows version—eliminating white/black first-frame flashes and resize corner artifacts on Windows 10, while keeping disabled features at zero disk and memory footprint.
   - **Reliable Image Copy/Paste & Window Placement**: Eliminated intermittent lag during image copy/paste, refined drag-and-drop and cursor responsiveness, and ensured fixed window bounds remain pixel-accurate across mixed-DPI monitors and reopen cycles.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.30-Setup.exe` / `Tools3000-v1.6.30-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.30**（以已正式发布的 **v1.6.29** 为对比基线）。本版本将剪贴板历史悬浮面板（`Alt+V`）全面重构为全新原生桌面引擎并彻底移出旧版浏览器壳实现，带来更快的呼出速度、更低的资源占用、更清晰的高分屏矢量质感，以及针对机械硬盘（HDD）与 Windows 10/11 设备的全链路分级无卡顿体验：

### 1. 全新原生剪贴板历史引擎（彻底告别 WebView2，更快更轻）
- **零浏览器子进程、极速响应**：剪贴板历史悬浮面板改为纯原生桌面引擎渲染，呼出前零常驻负担，热呼出仅约 **16ms**，内存占用降至旧版的零头，并彻底移除了旧版浏览器悬浮窗实现；
- **全功能无损延续 + 全球 16 语种高清呈现**：完整保留原有全部高频操作——无抢焦即点即贴、`Alt+1..9` / `Alt+Shift+1..9` 数字直贴、直接拖拽到任意窗口/微信/文档、HTML/RTF 富文本留存、自定义收藏分组、纯文本内联编辑、Ctrl/Shift 多选合并粘贴与粘贴队列，并全面支持深浅主题、6 色动态主题色、高分屏锐利矢量图标、思源黑体与全部 16 种界面语言（含阿拉伯语 RTL 镜像与自定义语言包）。

### 2. 剪贴板历史 6 项高频体验升级
- **最高 5,000 条真虚拟化流畅滚动**：打破旧版 120 条渲染上限，数千条历史记录依然流畅滚动不卡顿；
- **左右分栏自由拖拽**：拖动列表与详情之间的分割线即可自定义宽度比例并自动记忆；
- **色值一键复制**：颜色条目的 `HEX` / `RGB` / `HSL` 色值卡片支持一键点击复制并弹出轻提示；
- **文件条目结构化预览**：右侧清晰列出每个文件名称、目录与存在状态，支持一键打开所在文件夹（兼容主流第三方文件管理器）或复制路径；
- **更完整的粘贴队列控制**：面板内直接支持队列上一步回退、顺序微调、顺次粘贴与自动填表；
- **卡片右键快捷菜单与看图直达**：支持卡片右键快捷操作、一键调用内置看图器打开、贴图（`F3`）、离线 OCR、原位翻译及另存为 PNG。

### 3. 面向机械硬盘（HDD）、Windows 10 与 Windows 11 的全链路分级流畅体验
- **永不卡顿的非阻塞加载与两阶段秒出**：无论是刚开机还是机械硬盘高负载场景，按 `Alt+V` 都绝不会阻塞鼠标手势、托盘或其他快捷键响应；首屏条目毫秒直出，其余历史、图片缩略图与文件状态检查均在后台低磁盘 I/O 优先级渐进补全（快速滚过旧图片自动跳过，优先加载当前屏幕所见内容）；
- **按设备硬件智能分级保活，关闭即零占用**：自动识别内存容量、系统/安装/数据盘介质（覆盖 C 盘固态 + D 盘机械盘双盘机型）及 Windows 10/11 环境，分级调节开机错峰预读、大图秒清与缩略图保活时长；若在设置中关闭剪贴板历史，启动期间保持零读盘、零预热、零后台占用；
- **Windows 10/11 视觉零闪屏 + 图片复制粘贴与固定位置体验全面打磨**：消除 Windows 10 慢机深色模式冷启瞬间白闪/黑框及拖拽缩放圆角残影；优化图片复制、粘贴与拖拽流畅度，确保「固定位置与大小」模式在多屏混合缩放及反复开关后始终精准不漂移。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.30-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.30-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
