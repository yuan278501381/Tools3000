# Tools3000 v1.6.2 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.2** (compared against **v1.6.1**). This release introduces **Active App Independent Volume Control**, fixes **Text Expander Clipboard Preservation** and **Paste Queue Capsule / Hold-to-Repeat Paste**, unifies **High-DPI Grab Cursors across 5 Core Windows**, aligns **SnapZones & Workspaces Default Hotkeys with PowerToys**, and refreshes **Privacy Controls & Onboarding**:

1. **Active App Independent Volume Control (#46, @louisdwu)**
   - Independently adjust volume up/down or mute/unmute the active foreground application without changing system master volume or other apps.
   - Works reliably across multi-process Chromium/Electron browsers (Chrome, Edge, VS Code, music apps), UWP apps, and active audio output devices; scrolling up while muted automatically unmutes and displays a focus-free native OSD with the app name and live percentage.
   - Available everywhere in one go: **Screen Edge Wheel / Slide** (pre-seeded as disabled-by-default Right-Edge presets mirroring Left-Edge Brightness for 1-click activation), **Hot Corners**, **Mouse Gestures**, and **3 Optional Global Shortcuts**.
2. **Lossless Clipboard Preservation for Text Expander (#47, @tongyoufang)**
   - Fixed an issue where triggering Text Expander snippets overwrote the previous clipboard contents.
   - Your original plain text, screenshots/images, copied file lists, rich HTML/RTF content, and password-manager private entries are now preserved losslessly across repeated expansions without polluting Clipboard History — and if you manually press `Ctrl+C` mid-expansion, your new copy is never overwritten.
3. **Paste Queue Capsule Click & Hold-Modifier Rapid Repeat Fix + Full Shortcut Controls**
   - Fixed a button-click regression on the floating Paste Queue glass capsule where `REC`, `Paste Next`, `Tab Auto-Fill`, `Skip`, and `Close` failed to respond.
   - Holding down the modifier key (e.g., holding `Alt` and tapping `Q` repeatedly) now smoothly pastes queued items back-to-back with zero leaked letters and zero menu-bar activation.
   - Exposed all 3 Paste Queue shortcuts (`Paste Next`, `Toggle Copy Recording`, and optional `Tab Auto-Fill`) in `Settings -> Clipboard` and `Shortcuts Overview`, complete with a 3-step quick-start guide.
4. **High-DPI Vector Grab Cursors Across 5 Core Windows**
   - Unified crisp anti-aliased open-hand (`grab`) and closed-hand (`grabbing`) drag cursors across the **Main Settings Window**, **Instant Search**, **Clipboard History**, **Quick Translate Popup**, and **Paste Queue Capsule** at 100%–200%+ DPI scaling on both Light and Dark themes.
5. **Privacy Toggle Transparency, PowerToys Default Hotkeys & Refreshed Onboarding**
   - Elevated the anonymous update statistics opt-out toggle into a standalone top-level **Privacy & Data Transparency** section in `Settings -> General` (independent of auto-update settings).
   - Aligned default **Workspaces Quick Hub** shortcut to `Win + Ctrl + ~` (matching PowerToys Workspaces alongside `Win + Shift + ~` for SnapZones, while preserving existing users' custom shortcuts untouched).
   - Upgraded the Onboarding guide with **SnapZones**, **Workspaces**, **Paste Queue**, **Scrolling Capture**, and **Lua Scripting** highlights, refined card priority, and toned down copy across all 8 languages.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.2-Setup.exe` / `Tools3000-v1.6.2-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.2**。本版本以已正式发布的 **v1.6.1** 为对比基线，正式带来高呼声特性 **「当前应用独立音量调节」**，根治 **文本扩展器覆盖原剪贴板** 与 **粘贴队列按钮/按住连贴** 问题，为 **5 大核心窗口统一高分屏抓手光标**，并将 **分屏/工作区默认热键与隐私/引导体验** 全面打磨升级：

### 1. 当前应用独立音量调节 (#46, @louisdwu)
- **前台应用独立调音与静音**：无需打开系统音量合成器，直接独立调高、调低或静音当前正在使用的前台应用音量，不影响系统主音量和其他软件；
- **全形态应用兼容与实时 OSD**：精准聚合 Chrome / Edge / Electron 等多进程浏览器及 UWP 应用的音频会话，支持多音频输出设备；静音状态下向上调音自动解除静音，并弹出零抢焦点原生 OSD 实时显示应用名与音量百分比；
- **四大入口一次打通**：同步支持 **屏幕边缘滚轮/左滑**（鼠标手势底部已预置默认关闭的「右边缘滚轮调音 / 右边缘左滑静音」三件套，与左边缘调亮度形成「左亮右音」对称，一键拨开即用）、**屏幕触发角**、**自定义鼠标手势** 以及 **快捷键一览中的 3 条可选全局热键**。

### 2. 文本扩展器无损保留原剪贴板 (#47, @tongyoufang)
- **展开短语不再覆盖原剪贴板**：彻底修复连续触发展开文本扩展短语后，`Ctrl+V` 贴出的内容被替换为短语的问题；
- **全格式无损且零历史污染**：无论是普通文字、截图图片、复制的文件列表、网页富文本还是密码管理器敏感条目，在连续多轮展开短语后均完整无损还原，且不会把展开的短语写进剪贴板历史；若在展开瞬间用户手动执行了新的 `Ctrl+C`，系统也会智能让路绝不覆盖新复制的内容。

### 3. 粘贴队列悬浮胶囊修复、按住修饰键连射与快捷键全开放
- **修复悬浮胶囊按钮点击无响应**：恢复胶囊上 `REC` 停录、立即粘贴、Tab 自动连填、跳过与关闭按钮的灵敏响应，并增强无焦点自由拖拽手感；
- **支持按住修饰键丝滑连贴**：修复按住 `Alt` 不放连敲 `Q` 时第 2 次起漏出字母 `q` 的问题，现可按住 `Alt` 连续敲击 `Q` 高速顺序粘贴，零漏字、不触发菜单栏；
- **开放全部 3 条快捷键与三步上手指引**：在 `设置 -> 剪贴板历史` 与 `快捷键一览` 中全面开放「粘贴下一条」「连复制录制」「一键 Tab 连填表单」3 条热键配置（置空仍常驻列表便于随时重配），并在粘贴队列卡片顶部增补三步速览指引。

### 4. 5 大核心窗口统一高分屏矢量抓手光标
- 为 **主菜单（设置窗）**、**文件搜索**、**历史剪贴板**、**划词翻译弹窗** 与 **粘贴队列悬浮胶囊** 统一接入高清抗锯齿矢量抓手光标：悬停可移动区域显示张开手形，拖动全程锁定握紧手形不闪回系统箭头，适配 100%~200%+ 混合高分屏与深浅主题。

### 5. 隐私开关前置透明化、PowerToys 默认热键对齐与新手向导焕新
- **顶层独立「隐私与数据透明」开关**：在 `设置 -> 通用设置` 顶部独立开放匿名更新统计开关，不再受「自动检查更新」开关置灰牵制，且支持设置搜索直达；
- **分屏与工作区初始热键对齐 PowerToys**：`工作区快照 · 快捷面板` 默认快捷键升级为 `Win + Ctrl + ~`（与 `磁吸分屏 · 布局管理` 默认 `Win + Shift + ~`、窗口置顶 `Ctrl + Win + T` 一起全面对齐 Windows PowerToys 习惯；老用户既有自定义配置 100% 无损保留，未按下前仍保持零后台驻留）；
- **新手向导与全软件文案优化**：新手向导全面纳入磁吸分屏、工作区快照、粘贴队列、长截图与手势 Lua 脚本扩展指引，优化卡片优先级并去除 8 国语言中的浮夸/生硬字眼，整体风格更低调务实。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.2-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.2-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.2-Setup.exe` | `35c68e9bcc48425d8f36a54b3d130b101d05384cb6a096e2614a33166c49da53` | [VirusTotal 查验](https://www.virustotal.com/gui/file/35c68e9bcc48425d8f36a54b3d130b101d05384cb6a096e2614a33166c49da53) |
| `Tools3000-v1.6.2-win-x64-portable.zip` | `d915014feabac5c6b6aaa8555575dd191b0b2795d53f7f6677e3b6a7ba9beef5` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d915014feabac5c6b6aaa8555575dd191b0b2795d53f7f6677e3b6a7ba9beef5) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.2-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
