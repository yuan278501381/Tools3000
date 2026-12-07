# Tools3000 v1.6.31 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.31** (compared against **v1.6.30**). This release resolves a series of high-impact community bug reports across Clipboard History, global hotkeys, Screen Recording Studio, Fullscreen Screenshot, QuickLook, and Settings, while delivering major workflow upgrades for Pin Windows, Quick Search, Picasa Viewer, and Keyboard Remapping:

1. **Native Clipboard Reliability & Panel Polish**
   - **Fixed Global Keyboard Hook Interference & Stuck Clipboard Window**: Resolved the root cause where enabling the native Clipboard History module could disrupt keyboard statistics, keystroke overlay (Keycast), standalone `PrintScreen` hotkey recording, and `Esc` dismissal, as well as an issue where opening Clipboard History without focus prevented dragging or closing via `Esc`. Also eliminated redundant low-memory cleanup cycles and added automatic self-healing for the global keyboard hook (thanks to `@g-o-d-v` in `#108` & `#97`).
   - **Faster Clipboard Management**: Added a dedicated top drag zone for comfortable window movement, a one-click **"Clear Unpinned"** button in the header with 3-second two-step confirmation, and inline hover/selected quick action buttons (Copy, Pin image, Pin to top, Delete) right on each history card (thanks to `@Clicktoentertext` in `#102`).
   - **Borderless Maximized App Compatibility**: Fixed an issue where borderless maximized desktop apps (such as PhotoCraft) were misclassified as fullscreen games, blocking Clipboard History and global hotkeys (thanks to `@Clicktoentertext` in `#102`).

2. **Screenshot, Pin Window & Recording Studio Upgrades**
   - **No More Taskbar Pop-Up in Borderless Fullscreen**: Taking screenshots over borderless windowed fullscreen apps/games on Windows 11 no longer triggers the Windows taskbar to pop up (thanks to `@beipuo` in `#109`).
   - **Pin Window Interaction & Productivity Suite**:
     - **Toggle Hide / Show All Pins**: Press the **Hide / Show All Pins** shortcut (or use the right-click menu on any pin) to hide all pinned windows at once and press again to restore them all cleanly, with status toast feedback (thanks to `@fiveiiii` in `#103`).
     - **Drag-First vs. Select-Text-First Mode**: Switch between **Drag-First** (drag anywhere to move without accidentally triggering text selection) and **Text-Selection-First** in `Settings -> Screenshot & Recording`, plus customize which extended buttons (Annotate / OCR / Translate) appear on the pin hover toolbar (thanks to `@fiveiiii` in `#103`).
     - **External Floating Toolbar for Small Pins**: When a pinned image is small, its hover toolbar and OCR text action bar now float outside the pin window cleanly without clipping (thanks to `@guoiaoang` in `#101`).
     - **More Pin & Capture Controls**: Added a toggle to hide/show the pin window border, middle-click to close a pin, mouse middle button binding for screenshot actions (such as Pin), a global **Quick Fullscreen Record** hotkey to start/stop fullscreen recording without the selection frame, an Explorer right-click **"Pin Image to Screen"** context menu option, and snappier window-highlight tracking while capturing (thanks to `@Clicktoentertext` in `#102` and `@guoiaoang` in `#101`).
     - **Pin Bug Fixes**: Fixed selecting OCR text on a pinned image accidentally resizing/shrinking the pin, and fixed clicking **Copy to Clipboard** after re-editing a pinned image having no effect (thanks to `@Clicktoentertext` in `#102`).
   - **Recording Studio Annotation Fixes**: Fixed newly added annotations disappearing when dragged on the preview canvas, and upgraded annotation, watermark, and export filename text inputs to support true click-to-position cursors, drag text selection, and arrow/Home/End editing (thanks to `@MagicCD` in `#107`).

3. **Quick Search, QuickLook & Picasa Viewer Upgrades**
   - **Windows 10/11 Settings Search**: Quick Search now includes **88 offline Windows Settings items** (Display, Sound, Network, Power, Bluetooth, Apps, etc.)—type keywords directly or use the `set:` / `settings:` prefix for instant zero-latency access without waking the file index service (thanks to `@Dreamboat-Q` in `#105`).
   - **Pinned Frequent Searches on Home**: Pin your most-used search keywords, filters, or directories right onto the Quick Search home view with custom names, drag/button reordering, and automatic persistence across restarts (thanks to `@Dreamboat-Q` in `#105`).
   - **Clean `Alt+Space` Toggle in Quick Search**: Pressing `Alt+Space` while Quick Search is open now cleanly closes the search window instead of triggering QuickLook preview (the dedicated QuickLook shortcut inside search is now `Alt+P`, while single `Space` on a selected result remains unchanged) (thanks to `@Dreamboat-Q` in `#105`).
   - **QuickLook Image Preview Overhaul**: Removed oversized empty margins around previewed images, fixed toolbar buttons stealing focus from `Space` and arrow keys, added left/right image navigation with instant background preloading of sibling images, and synchronized image switching directly with Windows Explorer's active file selection (thanks to `@guoiaoang` in `#101`).
   - **Picasa Viewer Instant Launch & Window Modes**: Opens the target image immediately while scanning sibling images in the background; adds selectable default startup mode (**Borderless Overlay** vs. **Standalone Window**) with position/size persistence, a top drag handle to pull an overlay straight into a standalone window, and right-click shortcuts for **Pin to Screen (`P`)** and **Open Viewer Settings** (thanks to `@Clicktoentertext` in `#102`).

4. **Window Management, Keyboard Remapper & Settings UI Fixes**
   - **Always-on-Top Visual Feedback**: Toggling window Always-on-Top (via both WindowKit and built-in commands) now verifies the state and displays clear border/toast feedback (thanks to `@guoiaoang` in `#101`).
   - **External Shortcut Protection in Keyboard Remapper**: Added an **"Only when no modifiers are pressed"** option for single-key remaps and a global **Passthrough Shortcut Whitelist** so external tool shortcuts (such as SnowShot) pass through untouched (thanks to `@guoiaoang` in `#101`).
   - **Settings Sidebar & Modal Interaction Polish**: Fixed Settings sidebar items collapsing vertically when shrinking window height (thanks to `@MagicCD` in `#106`), and fixed dragging to select text inside dialogs (such as Gesture Edit) accidentally dismissing the modal when releasing the mouse outside the backdrop (thanks to `@guoiaoang` in `#101`).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.31-Setup.exe` / `Tools3000-v1.6.31-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.31**（以已正式发布的 **v1.6.30** 为对比基线）。本版本集中响应社区反馈，彻底根治了原生剪贴板键盘钩子冲突与窗体交互、录屏演播室标注、窗口化全屏截图、空格预览与设置页侧边栏等一批高频问题，并带来贴图效率套件、快速搜索扩展、Picasa 看图器秒开与键盘映射透传等全面体验升级：

### 1. 原生剪贴板稳定性根治与高效操作升级
- **彻底修复开启剪贴板模块后的全局按键链路干扰**（感谢 `@g-o-d-v` 在 `#108`、`#97` 的精准定位）：解决开启原生剪贴板模块后可能导致的按键统计停止、按键回显（Keycast）消失、`PrintScreen` 单键无法录制，以及无焦点弹出剪贴板后无法拖拽移动、无法按 `Esc` 关闭的问题；同时消除低内存时的重复清理并加入全局键盘钩子自动自愈机制；
- **剪贴板面板 3 项顺手增强**（感谢 `@Clicktoentertext` 在 `#102` 提出的建议）：顶栏新增舒适专属拖窗热区与**一键清空非置顶记录**（3 秒二次确认防误删）；列表卡片悬停或选中时直接展示行内快捷操作图标条（复制、图片一键贴图、置顶、删除）；
- **无边框最大化桌面应用兼容修复**（感谢 `@Clicktoentertext` 在 `#102` 的反馈）：修正 PhotoCraft 等无边框最大化桌面软件被误判为全屏游戏导致无法呼出剪贴板与全局热键的问题。

### 2. 截图、贴图效率套件与录屏演播室修复
- **Win11 窗口化全屏截图不再唤起任务栏**（感谢 `@beipuo` 在 `#109` 的反馈）：在无边框窗口化全屏应用或游戏上方触发截图时，不再抢断系统全屏会话导致任务栏弹起，截图结束后平稳归还前台焦点；
- **贴图全套交互升级**（感谢 `@fiveiiii` 在 `#103`、`@Clicktoentertext` 在 `#102`、`@guoiaoang` 在 `#101` 的反馈）：
  - **一键隐藏 / 显示全部贴图**：支持反复按同一快捷键（或在任意单张贴图右键菜单操作）在「全部隐藏」与「全部恢复」间无缝切换并弹出状态提示；
  - **贴图拖拽优先 / 划词优先模式 & 悬浮工具栏自定义**：在 `设置 -> 截图与录屏` 中新增贴图交互模式切换（解决文字密集贴图难以拖动的问题）以及悬浮栏扩展按钮（标注 / OCR / 翻译）独立显示开关；
  - **小尺寸贴图外置悬浮工具栏**：小贴图上的悬停工具栏与选字浮岛自动切换至独立无焦点外置浮窗呈现，彻底告别菜单被贴图边界裁切；
  - **贴图描边框开关、中键快捷操作与系统右键贴图**：新增贴图描边框开关、贴图中键快速关闭、截图动作绑定鼠标中键（如中键直接贴图）、跳过取景框直接开始/停止保存的**一键全屏录屏**全局热键、资源管理器图片右键**「将图片贴图」**菜单，并进一步提速截图窗口高亮检测跟手度；
  - **贴图实锤 Bug 修复**：修复贴图后划选 OCR 文本误触发边缘缩放导致贴图缩小，以及贴图二次编辑完成后点击「复制到剪贴板」无响应的问题；
- **录屏演播室标注 2 项问题修复**（感谢 `@MagicCD` 在 `#107` 的反馈）：修复添加标注后在画布拖动瞬间消失的问题；重写演播室标注文字、水印与导出文件名输入框，现已支持鼠标点击精准定位光标、拖选文本与方向键/`Home`/`End` 全套编辑。

### 3. 快速搜索、空格预览与 Picasa 看图器全面提速升级
- **离线直搜 88 项 Windows 10/11 系统设置**（感谢 `@Dreamboat-Q` 在 `#105` 提出的建议）：在快速搜索中直接输入中文、英文或拼音关键词（如「显示」「声音」「网络」「电源」），或使用 `set:` / `settings:` 前缀即可 0 延迟定位并一键打开对应 Windows 系统设置，全程零磁盘唤醒、不打扰搜索索引服务；
- **搜索首页固定常用搜索**（感谢 `@Dreamboat-Q` 在 `#105` 提出的建议）：可将常用关键词、筛选语法或指定目录固定在搜索首页，支持自定义名称、自由拖拽或按钮调整排序，重启后长期持久保留；
- **`Alt+Space` 顺滑关闭搜索窗去冲突**（感谢 `@Dreamboat-Q` 在 `#105` 的反馈）：搜索窗打开状态下再按 `Alt+Space` 现已直接关闭搜索窗，不再误触发快速预览（搜索窗内快捷键预览调整为 `Alt+P`，选中结果单按空格预览保持不变）；
- **空格快速预览（QuickLook）4 项体验重构**（感谢 `@guoiaoang` 在 `#101` 的反馈）：去除图片预览周围超大黑边让画面舒展贴合弹窗；修复顶栏按钮抢焦吞掉空格与方向键并支持左右键切图；打开即后台异步预热同目录图片消除切换等待；上下/左右切换预览图时与 Windows 文件资源管理器选中高亮实时双向同步；
- **Picasa 看图器秒开与双模式升级**（感谢 `@Clicktoentertext` 在 `#102` 提出的建议）：先建窗秒开当前图片、同目录扫描迁至后台异步加载；新增默认启动模式切换（**无边框浮层** / **独立窗口**，独立窗口自动记忆位置与尺寸），浮层顶部新增微晶抓手可直接拖出为独立窗口，右键菜单新增**「贴图到屏幕 (`P`)」**与**「打开看图设置」**。

### 4. 窗口置顶反馈、键盘映射透传与设置界面打磨
- **窗口置顶视觉反馈闭环**（感谢 `@guoiaoang` 在 `#101` 的反馈）：通过 WindowKit 或内置命令切换窗口置顶时，现已统一提供清晰的边框高亮与状态提示反馈；
- **键盘映射避让外部软件快捷键**（感谢 `@guoiaoang` 在 `#101` 的反馈）：单键映射新增**「仅无修饰键时生效」**开关，同时新增全局**透传快捷键白名单**，确保 SnowShot 等其他效率工具的组合快捷键原样放行不被拦截；
- **设置页侧边栏与全站弹窗交互修复**（感谢 `@MagicCD` 在 `#106`、`@guoiaoang` 在 `#101` 的反馈）：修复缩小设置窗口高度时左侧导航项被纵向压缩变窄的布局问题；修复在手势编辑等弹窗内拖选文本到遮罩外松手时误关闭弹窗的问题。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.31-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.31-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.31-Setup.exe` | `b033d2bc79fd5afe0c3ba07e37c072f8aec11099292408277c22c646d343aeaf` | [VirusTotal 查验](https://www.virustotal.com/gui/file/b033d2bc79fd5afe0c3ba07e37c072f8aec11099292408277c22c646d343aeaf) |
| `Tools3000-v1.6.31-win-x64-portable.zip` | `740d4953a54bd0602c60daf2695951d57f4346f72afea00e70b6dba55aa815d6` | [VirusTotal 查验](https://www.virustotal.com/gui/file/740d4953a54bd0602c60daf2695951d57f4346f72afea00e70b6dba55aa815d6) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.31-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
