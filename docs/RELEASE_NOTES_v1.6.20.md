# Tools3000 v1.6.20 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.20** (compared against **v1.6.19**). This release delivers a comprehensive upgrade to QuickLook preview (adaptive sizing, pinning, sandboxed HTML rendering, and dual-engine crash-isolated Office preview), adds synchronized audio playback to Screen Studio plus GIF progress bar and single-play export options, fixes middle-button mouse gestures and prevents erratic scribbles from falsely triggering screenshots, adds universal Scroll to Top/Bottom built-in commands, and refines dual-monitor tray menu positioning with customizable left-click actions:

1. **Major QuickLook Preview Upgrade: Adaptive Window Sizing, Pinning, Sandboxed HTML & Dual-Engine Office Preview (#72, @Skit1z)**
   - **Content-Aware Adaptive Sizing & Window Controls**: QuickLook now automatically adapts its window dimensions to each file category and actual image/video aspect ratio—eliminating oversized windows on 150%+ DPI screens. Added title-bar **Always on Top (Pin)** (prevents auto-dismiss on focus loss) and **Maximize / Restore** buttons that respect the Windows taskbar work area.
   - **Sandboxed HTML Preview with One-Click Source Toggle**: Local `.html`/`.htm` files now render directly inside a strict security sandbox (no script execution or external network access) with a one-click toolbar toggle to inspect syntax-highlighted source code.
   - **Dual-Track Crash-Isolated Office Preview (Word / Excel / PowerPoint)**: QuickLook can now host your system's native Office / WPS preview handlers inside an isolated worker process so third-party handler quirks never affect Tools3000. Alongside this, the zero-dependency built-in preview engine has been significantly upgraded—supporting Excel date/percentage formatting, merged cells, and real column widths; Word bold/italic styling and inline embedded images; and a PowerPoint slide-deck stage with left-hand thumbnails, tables, and speaker notes.

2. **Screen Studio Synchronized Audio Playback & GIF Progress Bar / Play-Once Options (#76, @yuyanliu1988-sketch; #70, @6dylan6)**
   - **Native Studio Audio Preview & Volume Control (#76, @yuyanliu1988-sketch)**: Screen Studio now plays recorded system/microphone audio in sync with video playback—supporting play/pause, timeline scrubbing, cut-segment skipping, playback speed changes, volume slider, and instant mute (`M` key). Also strengthened encoder diagnostics and portable-build runtime checks.
   - **GIF Bottom Progress Bar & Non-Looping Export (#70, @6dylan6)**: Direct GIF recording and Screen Studio GIF/WebP export now include optional **Bottom Progress Bar** and **Play Once (No Loop)** toggles for clearer product demos and tutorials.

3. **Fixed Middle-Button Mouse Gestures & Hardened Anti-Scribble Recognition (#71, @Dreamboat-Q)**
   - **Middle-Button Gestures & Wheel Combos Restored (#71, @Dreamboat-Q)**: Fixed the issue where enabling middle-button triggers still failed to activate middle-button gestures and middle-button + wheel actions; existing user configurations automatically self-heal on upgrade. Recording a middle-button wheel combo in Settings now auto-enables the corresponding trigger pill and offers quick `Middle + Wheel Up/Down` recording chips.
   - **Scribble & Cancel-Loop False-Trigger Prevention**: Reworked gesture recognition safeguards so erratic scribbling, circling to cancel, or overly complex strokes no longer falsely match standard gestures such as Screenshot (`D-R-D`), while also fixing fast reversal gestures like `U-D-U` (Hard Refresh) and `D-U-D` (Task Manager) being accidentally dropped.

4. **Universal "Scroll to Top / Bottom" Commands, Clean Gesture Captures & Search Window Recording (#74, @wanchayuxia-prog)**
   - **New Built-in Commands (Unbound by Default)**: Added **Scroll to Top** and **Scroll to Bottom** as first-class built-in commands that adapt across browsers, modern editors, File Explorer, and classic desktop apps. They are intentionally left unbound to any default mouse gesture and can be freely assigned in Mouse Gestures, Keyboard Remapper, or Hot Corners.
   - **Zero Gesture Trail Residue in Screenshots & Recordings**: Triggering capture or screen recording via a mouse gesture now clears the gesture trail and HUD capsule cleanly before grabbing the first frame.
   - **Record Tools3000 Instant File Search Window**: Fixed window-picker filtering so Tools3000's Instant File Search window can now be hovered, selected, and recorded normally.

5. **Dual-Monitor Tray Positioning, Third-Party Dock Compatibility & Custom Tray Left-Click (#68, @LiangDongXing-cn)**
   - **Accurate Vertical Dual-Monitor & Top-Dock Placement**: Fixed an issue where right-clicking the tray icon along a vertical dual-monitor boundary or inside top-mounted third-party docks (such as RustFiles) caused the tray menu to jump onto the other monitor.
   - **Customizable Tray Left-Click Action**: Added a **Tray Icon Left-Click Action** setting under `Settings -> General & Appearance` supporting **Double-click to open settings (Default)**, **Single-click to open settings**, or **Single-click to open tray menu**, with improved double-click compatibility for third-party docks.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.20-Setup.exe` / `Tools3000-v1.6.20-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.20**（以已正式发布的 **v1.6.19** 为对比基线）。本版本带来空格快速预览（QuickLook）全面重塑、演播室原声音轨同步回放、GIF 进度条与单次播放选项、中键手势全线修复与防乱画误判、跨应用「回到顶部 / 滚动到底部」内置命令，以及上下双屏与第三方 Dock 托盘定位体验升级：

### 1. 空格快速预览（QuickLook）全面升级：智能自适应尺寸、置顶锁定、HTML 网页直览与双轨 Office 预览（#72, @Skit1z）
- **按内容智能匹配窗口尺寸，告别高分屏满屏巨窗**：预览窗口现根据文件类型与真实图片/视频宽高比精准计算最佳尺寸（小图、音频与文档清爽居中呈现），并在标题栏新增「置顶锁定」（锁定时切出窗口不自动关闭）与「最大化 / 还原」按钮（严格避让系统任务栏）；
- **HTML 网页安全沙箱直览 + 源码一键切换**：空格预览本地 `.html` / `.htm` 文件时默认在严格离线安全沙箱中直接呈现网页渲染效果（禁止脚本执行与外部联网），工具栏一键即可切换查看高亮源码；
- **Word / Excel / PowerPoint 双轨防连坐预览体系**：支持在独立隔离进程中托管本机已安装的 Office / WPS 原生预览组件（外部组件异常绝不影响 Tools3000 主程序）；同时大幅强化零依赖内置离线预览引擎——Excel 支持日期/百分比等数值格式、合并单元格与真实列宽，Word 支持粗斜体样式与原位图文混排，PowerPoint 升级为左侧缩略图导航分页舞台，完整呈现内嵌表格与演讲者备注。

### 2. 演播室原生音轨同步播放 + GIF 底部进度条与单次播放选项（#76, @yuyanliu1988-sketch；#70, @6dylan6）
- **演播室回放同步出声与静音控制（#76, @yuyanliu1988-sketch）**：录屏演播室（导演台）现已接入原生音轨同步播放引擎，完整支持播放/暂停、时间轴拖动定位、删段剪辑自动跳过与倍速同步发声，并提供音量滑块与 `M` 键一键静音；同时加强便携版录屏编码报错诊断与依赖检查，便于快速排查录屏失败原因；
- **GIF 底部进度条与「仅播放一次」开关（#70, @6dylan6）**：直出 GIF 录制与演播室导出 GIF / WebP 均新增「底部进度条」与「不循环（仅播放一次）」选项，演示操作步骤与短视频切片更加直观可控。

### 3. 彻底修复鼠标中键手势/滚轮失效，强化防乱画误判护栏（#71, @Dreamboat-Q）
- **中键手势与中键+滚轮全线恢复（#71, @Dreamboat-Q）**：根治设置页勾选开启中键后，中键划线手势与中键+滚轮动作依然全部不生效的问题，旧版本配置升级后自动同步自愈；在手势规则中录入中键+滚轮动作时会自动点亮对应的中键触发开关，并新增 `中键+上滚` / `中键+下滚` 快捷录制按钮；
- **防乱画与打圈反悔误判护栏**：全面加固手势轨迹识别引擎，连续打圈反悔、来回乱涂或拐点过多的轨迹将被直接作废，彻底告别随手乱画误触发「屏幕截图」等问题；同时修复了 `上-下-上`（强制刷新）与 `下-上-下`（任务管理器）等快速折返手势偶发被误滤的问题。

### 4. 新增跨应用「回到顶部 / 滚动到底部」内置命令，修复手势截图残影与录屏选窗遗漏（#74, @wanchayuxia-prog）
- **新增「回到顶部 / 滚动到底部」一级内置命令（默认不绑定手势）**：智能识别浏览器、现代代码编辑器、资源管理器及传统桌面窗口滚动区实现一键滚顶/滚底；严格不占用任何默认鼠标手势，可在鼠标手势、键盘映射或屏幕触发角中按需自由绑定；
- **消除手势触发截图/录屏画面残影**：通过手势直接启动截图或录屏时，现会在采帧前同步清空手势轨迹与提示胶囊并完成画面刷新，截出的图片与录屏首帧纯净无痕迹；
- **录屏支持框选 Tools3000 全局文件搜索器**：修复录屏选窗模式过滤自身所有窗口导致无法选中并录制文件搜索器的问题。

### 5. 修复上下双屏与顶部 Dock 托盘菜单跨屏跑偏，支持自定义托盘左键点击行为（#68, @LiangDongXing-cn）
- **双屏交界与第三方 Dock 精准落位**：修复上下双屏布局或使用 RustFiles 等顶部第三方 Dock 栏时，右键托盘图标导致托盘菜单越界跳到另一块屏幕的问题；
- **托盘图标左键点击行为自由配置**：在 `设置 -> 常规与外观` 新增「托盘图标左键点击」选项，支持按个人习惯切换「双击打开设置（默认）」、「单击直接打开设置」或「单击弹出托盘菜单」，并内置双击合帧兼容机制，完美适配各类第三方 Dock。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.20-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.20-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.20-Setup.exe` | `96afcf8913ce7a05ec98d09aea33b5ad447a709fff62fdb558d85c578c40f2dd` | [VirusTotal 查验](https://www.virustotal.com/gui/file/96afcf8913ce7a05ec98d09aea33b5ad447a709fff62fdb558d85c578c40f2dd) |
| `Tools3000-v1.6.20-win-x64-portable.zip` | `335273cf0e4058ca228804d523f8b2a7f00533bbb76b7c8ef32ecfac78fd267a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/335273cf0e4058ca228804d523f8b2a7f00533bbb76b7c8ef32ecfac78fd267a) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.20-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
