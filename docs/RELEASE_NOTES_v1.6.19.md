# Tools3000 v1.6.19 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.19** (compared against **v1.6.17**). This release fixes disappearing capture toolbars on mixed-DPI multi-monitor setups, brings all 47 built-in commands directly into Keyboard Remapper with full fault isolation and fixes the double-Esc screenshot exit issue, and adds non-intrusive active-folder scoping to Instant File Search:

1. **Fixed Disappearing Capture Toolbar on Mixed-DPI Multi-Monitor Setups (#69, @gzx19990101)**
   - **Per-Monitor Viewport Layout**: Capture primary/secondary toolbars, side action buttons, submenus, style popovers, size menus, and tooltips are now strictly constrained to the physical monitor containing the selection instead of the combined virtual desktop bounding box—eliminating the issue where toolbars could be pushed into L-shaped dead zones between monitors of different resolutions/DPIs (such as 2880x1800 @ 200% paired with 1920x1080 @ 100%).
   - **Eliminated Shortcut-Hint False Avoidance & Cross-Monitor DPI Jitter**: Shortcut hint avoidance now checks coordinates relative to the active monitor only, and moving the mouse across a different-DPI secondary screen after locking a selection no longer triggers unexpected DPI scale jumps.

2. **All 47 Built-in Commands in Keyboard Remapper + Single-Key Esc Smart Guard + Double-Esc Capture Fix (#68, @LiangDongXing-cn)**
   - **Unified Built-in Command Support**: Single Keys, Shortcuts, and CapsLock Layer rules (both Global and Per-App profiles) can now trigger any of Tools3000's 47 built-in commands—including Minimize Window, Minimize to Tray, Always on Top, Maximize/Restore, Active App Volume, Screen Brightness, Screenshot, Instant Search, and all Window Manager actions.
   - **Smart Menu & Capture Protection for Plain `Esc`**: When plain `Esc` is mapped to a window management command (such as Minimize Window) and a context/dropdown menu is open, pressing `Esc` closes the menu first instead of minimizing the window. Additionally, fixed the bug where Keyboard Remapper intercepted the first `Esc` during screenshot capture.
   - **Zero-Cascade Module Isolation**: Built-in commands now run independently of the Mouse Gesture plugin with strict per-command fault isolation and desktop/taskbar shell protection—disabling Mouse Gestures will never break Keyboard Remapper commands, and any individual command failure will never crash the app.

3. **Active-Folder Scoping for Instant File Search Without Modifying Windows Context Menus (#67, @gavin2581)**
   - **Optional Dedicated Shortcut ("Search in Current Folder")**: Configure an optional shortcut in `Settings -> Search -> Hotkey & Trigger` (unassigned by default) to summon search already scoped to the active tab/folder of File Explorer (including Windows 11 multi-tab Explorer) or supported third-party file managers (Total Commander, Directory Opus, XYplorer, Q-Dir, Files, OneCommander), without modifying Windows right-click menus.
   - **Optional Auto-Scope Toggle**: Added an opt-in switch **"Auto-Scope to Active Explorer Folder"** (off by default to preserve classic global search habits). When enabled, opening global search while a file manager is focused automatically scopes to its active folder; opening search from any other app stays full-disk.
   - **One-Key Scope Capsule & Relative Paths**: Active folder scopes appear as a clean capsule in the search header—click `×` or press `Backspace` to return to full-disk search immediately. Matching file paths display concise relative paths (such as `.\` or `.\src`) while preserving full path tooltips and all file actions.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.19-Setup.exe` / `Tools3000-v1.6.19-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.19**（以已正式发布的 **v1.6.17** 为对比基线）。本版本重点修复双屏不等高/混合 DPI 下截图工具栏消失的问题、将全部 47 项内置命令融入键盘映射并修复截图双按 `Esc` 才能退出的问题，以及为全局秒搜带来零侵入的活动文件夹范围搜索能力：

### 1. 修复双屏不等高与混合 DPI 下截图工具栏消失（#69, @gzx19990101）
- **按当前物理显示器边界精准排布**：截图主/副工具栏、选区侧边快捷圆钮、展开子菜单、样式浮层、尺寸菜单与悬停气泡现全部以选区所属物理显示器的真实可见边界为准，彻底杜绝不等高双屏（如 `2880x1800 @ 200%` 搭配 `1920x1080 @ 100%`）下工具栏掉入虚拟桌面 L 型盲区而凭空消失的问题；
- **消除提示卡跨屏误避让与 DPI 抖动**：快捷键提示卡避让判定改为相对当前显示器局部象限计算，不再把主屏右下角提示卡误判为左下角；锁定截图选区后鼠标划过异构缩放比例副屏不再误触缩放跳变。

### 2. 键盘映射全面融入 47 项内置命令，支持单键 `Esc` 最小化与智能防误触（#68, @LiangDongXing-cn）
- **全能内置命令自由绑定**：在 `设置 -> 键盘映射` 的单键映射、快捷键映射与 CapsLock 引导层（含全局与分应用规则）中，新增「内置命令」输出类型，可直接绑定全部 47 项实用命令——包括最小化当前窗口、最小化到系统托盘、窗口置顶、最大化/还原、当前应用音量调节、屏幕亮度调节、屏幕截图、全局秒搜及全部窗口分屏与工作区动作；
- **单键 `Esc` 右键菜单优先透传 + 根治截图双按 `Esc` 问题**：当单键 `Esc` 绑定到窗口管理内置命令（如「最小化当前窗口」）时，如果前台正展开右键或下拉菜单，按 `Esc` 会优先关闭菜单而不会误最小化窗口；同时修复了截图浮层激活期间键盘映射拦截第一下 `Esc` 导致需连按两下才能退出截图的问题；
- **全链路模块故障隔离（零连坐）**：内置命令总线完全独立于鼠标手势插件运行，关闭鼠标手势插件不影响键盘映射正常执行任意内置命令；内置命令执行自带系统桌面/任务栏保护与独立异常隔离，单个命令或外部窗口异常绝不影响软件整体稳定运行。

### 3. 秒搜新增当前活动文件夹范围限定，不侵入 Windows 原生右键菜单（#67, @gavin2581）
- **可选独立快捷键「在当前文件夹中搜索」**：可在 `设置 -> 文件搜索 -> 热键与触发` 中按需设置专属快捷键（默认留空）。在 Windows 资源管理器（精准识别 Win11 多标签当前激活页）或 Total Commander、Directory Opus、XYplorer、Q-Dir、Files、OneCommander 等第三方文件管理器前台按下时，直接限定到当前目录呼出秒搜，全程不改动系统右键菜单；
- **可选「呼出秒搜时自动限定到当前活动文件夹」开关**：默认关闭，不打扰原有全盘秒搜习惯；开启后，在文件管理器窗口前台呼出全局秒搜会自动锁定当前目录，在其他应用窗口呼出则自动保持全盘搜索；
- **一键清除作用域胶囊与清爽相对路径**：目录限定激活时，搜索栏左侧将展示当前文件夹胶囊（悬停显示完整路径），点击 `×` 或在空搜索框按退格键即可一键回归全盘搜索；结果路径列自动以简洁相对路径（如 `.\`、`.\subdir`）展示，同时保留完整绝对路径提示与全部打开、定位、拖拽功能。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.19-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.19-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.19-Setup.exe` | `8627d485e9fac3578d60798395b3cb9b6c0eeeed92083b83dfc7a9224881e59d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8627d485e9fac3578d60798395b3cb9b6c0eeeed92083b83dfc7a9224881e59d) |
| `Tools3000-v1.6.19-win-x64-portable.zip` | `ff87e48f39bcb2545aef9dc20ee45b47accf0ad4fe5ecdc1b623cd5353815479` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ff87e48f39bcb2545aef9dc20ee45b47accf0ad4fe5ecdc1b623cd5353815479) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.19-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
