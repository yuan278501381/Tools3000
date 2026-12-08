# Tools3000 v1.6.37 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.37** (compared against **v1.6.36**). This release introduces dual-state floating borders with 3 selectable visual styles for Screen Pins, fixes small-pin context-menu overlap at the OS Z-Order level, adds explicit QR code scanning in the screenshot toolbar, and resolves six high-impact community requests and bug reports:

1. **Screen Pins: Dual-State External Floating Border (3 Styles) & Zero Context-Menu Overlap**
   - Every visible pin now carries its own external ghost frame that remains **100% hardware-hidden** from all screenshot and recording tools (`WDA_EXCLUDEFROMCAPTURE`): at rest, a subtle 360-degree floating shadow and fine hairline make white-on-white or dark-on-dark pins effortless to distinguish; on hover or focus, a refined accent/group outer glow smoothly illuminates.
   - Added **Pin Border Visual Style** under `Capture & Recording -> Pin & Region` with 3 instant-preview options: **Floating Shadow + Focus Glow (Recommended)**, **Always-On Soft Accent Glow**, and **Pure Floating Shadow**.
   - Permanently eliminated the Z-Order overlap issue where small pins' borders or external toolbars could cover their own right-click context menu or submenus.
2. **Screenshot Toolbar: Explicit "Scan QR Code" Button, `Ctrl+Q` Shortcut & Multi-Code Result Panel** (Thanks `@ghoustghoust` #135)
   - Added a dedicated **Scan QR Code** button right next to OCR and In-Place Translate on the main screenshot toolbar, paired with a customizable default shortcut **`Ctrl+Q`** (shown in the top-left shortcut hints and customizable under both `Capture & Recording` and `Keyboard Shortcuts`).
   - Clicking the button or pressing `Ctrl+Q` scans the active selection offline at full resolution (with automatic upscaling and contrast enhancement fallback for tiny or low-contrast codes) and opens a crisp multi-code result panel with per-code **Copy** and safe URL **Open** buttons (closes the overlay automatically after an action, or hold `Ctrl` while clicking to keep annotating). When no QR code is found, a lightweight toast appears without interrupting your screenshot.
3. **Mouse Gestures: Screen-Edge Middle-Click Trigger (4 Edges + Modifiers)** (Thanks `@Paulwww47` #133)
   - Added **Middle Click** triggers along all four screen edges (**Top / Bottom / Left / Right Screen Edge + Middle Click**), with optional `Ctrl`/`Alt`/`Shift`/`Win` modifiers and quick presets in the gesture editor.
   - Each edge middle-click switch defaults to **Off** to avoid accidental triggers, automatically enables when you create or enable a matching gesture, coexists cleanly with edge swipes and edge wheel scrolling, and respects taskbar middle-click protection.
4. **Fullscreen & Borderless Game Do-Not-Disturb Overhaul + Global DND Process Blacklist** (Thanks `@zhujun3912` #134)
   - Hardened fullscreen and borderless-window detection so anti-cheat-protected and borderless fullscreen games (such as *League of Legends*) reliably trigger Do-Not-Disturb without being blocked by process handle restrictions.
   - Surfaced the **Global Do-Not-Disturb Process Blacklist** directly inside `General -> Fullscreen Do-Not-Disturb` (shared and live-synced with the `Keyboard Shortcuts` exclusion list), supporting `.exe` and `.bin` process names as well as picking from running apps. Any listed foreground process automatically pauses Tools3000 global hotkeys, mouse gestures, keyboard remapping, WindowKit, and global overlays, and restores them the moment you switch away.
5. **Keyboard Remapper: Clean Single-Key Output When Remapping Modifier Shortcuts** (Thanks `@GH-HYL` #136)
   - Fixed an issue where remapping a modifier shortcut to a plain single key (such as `Ctrl+H -> Left`) leaked the held source modifier into the target app (producing `Ctrl+Left` instead of `Left`). Holding `Ctrl` and tapping or repeating `H`/`J`/`K`/`L` now delivers pure single keys with zero stuck modifiers.
   - Also resolved six related modifier edge cases across right-side modifiers (`Right Ctrl/Alt/Shift/Win`), repeatable text output, and built-in commands (such as closing tabs/windows, switching virtual desktops, media/volume keys, delete/backspace, and quick search/translate).
6. **WindowKit: Prevent Quick Switch Overlap During Fullscreen Game `Alt+Tab`** (Thanks `@agm129134-bit` #137)
   - Fixed a race condition where pressing `Alt+Tab` inside a fullscreen game opened the native Windows task switcher, and pressing `Tab` again while keeping `Alt` held caused Tools3000 Quick Switch to appear mid-switch on top of the system switcher. Native `Alt+Tab` sessions now pass through smoothly until `Alt` is released, while normal desktop switching continues seamlessly afterward.
7. **File Search: Strictly Honor "Match Full Path" for Multi-Word Queries & Smarter Filename Ranking** (Thanks `@FanNengHu` #122)
   - Fixed an issue where turning **Match Full Path by Default** off still matched parent folder names on multi-word space-separated queries (such as `chrome exe`). Multi-word queries now match filenames strictly unless **Match Full Path** is enabled or you explicitly use a path separator, `path:`, or `parent:`.
   - Upgraded multi-word and single-word filename ranking so exact and full-filename hits (such as `chrome.exe` when searching `chrome exe` or `chrome`) consistently rise to the top even when full-path matching is enabled.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.37-Setup.exe` / `Tools3000-v1.6.37-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.37**（以已正式发布的 **v1.6.36** 为对比基线）。本版本为屏幕贴图带来了全新双态外扩幽灵光环与菜单层级根治，并在截图工具栏新增显式二维码识别，同时集中落地了 6 项来自社区的高频需求与痛点修复：

### 1. 屏幕贴图全新双态外扩幽灵光环（3 档样式可选）与小图右键菜单零遮挡
- **每张贴图独立清晰边界，截屏始终 100% 隐身**：升级为每张可见贴图独立常驻外扩幽灵光环——静置查看时呈现细腻的 360° 悬浮光学柔影与 1px 淡微光（白底贴白底、黑底贴黑底也能一眼分辨），悬停或聚焦时平滑点亮主题/分组外发光；全程启用硬件级截屏隐身，任何截图/录屏工具截取贴图本体依旧 100% 纯净无边框、无阴影污染。
- **3 档视觉风格自由切换**：在 `截图录屏 -> 贴图与区域 -> 贴图边框视觉风格` 中可随时切换 **悬浮柔影 + 聚焦发光（推荐）**、**常驻柔和主题外发光**、**纯立体悬浮阴影**，修改即时生效。
- **彻底解决小图右键菜单被遮挡**：重构外扩光环与外置工具栏的窗口层级锚定，无论贴图缩得多小，右键菜单与子菜单永远稳居最上层，彻底告别被发光边框或工具栏盖住的问题。

### 2. 截图工具栏新增「识别二维码」显式按钮、快捷键 `Ctrl+Q` 与多码结果浮窗（感谢 `@ghoustghoust` #135 反馈）
- 在截图主工具栏（`提取文字` 与 `原位翻译` 旁）新增独立显式 **「识别二维码」** 按钮，并配备默认快捷键 **`Ctrl+Q`**（同步显示于截图左上角快捷键提示面板，支持在 `截图录屏 -> 截图界面操作快捷键` 与 `快捷键一览` 中自由修改或解绑）。
- 点击按钮或按下 `Ctrl+Q` 后离线高清解码当前选区内全部二维码（对小尺寸或低对比度二维码自动增强重扫），并弹出原生多码微晶结果浮窗：逐条提供一键 **「复制」** 与网页安全链接一键 **「打开」**；默认操作后自动退出截图，按住 `Ctrl` 点击则可保留截图框继续标注或贴图。若当前选区未检出二维码，则弹出轻量提示且绝不打断截图。

### 3. 鼠标手势新增「屏幕四边缘中键单击」触发方式（感谢 `@Paulwww47` #133 反馈）
- 新增 **屏幕上边缘 / 屏幕底边缘 / 屏幕左边缘 / 屏幕右边缘 + 中键单击** 四项独立触发方式，支持自由组合 `Ctrl`、`Alt`、`Shift`、`Win` 修饰键，在手势编辑器与画布中支持贴边轻点中键直接录制或一键选用「中键单击」预设。
- 四条边缘中键单击默认关闭以防日常误触，可在 `鼠标手势 -> 触发方式` 按需独立开启；新建或启用对应手势时会自动联动启用对应边缘开关。与边缘滑动、边缘滚轮完全兼容共存零串台，并继续保护任务栏原生中键行为。

### 4. 全屏/无边框游戏免打扰深度加固，通用设置新增全域免打扰进程黑名单（感谢 `@zhujun3912` #134 反馈）
- 升级全屏与无边框游戏检测引擎，妥善兼容无边框全屏窗口及受反作弊保护的游戏进程（如《英雄联盟 League of Legends》等），修复游戏内免打扰失效导致热键或手势误触发的问题。
- 在 `通用设置 -> 全屏免打扰` 直接新增 **「全域免打扰进程黑名单」**（与 `快捷键一览` 的全局黑名单共用同一份配置、双向实时同步），支持 `.exe`、`.bin` 进程名与「从运行中选取」一键加入；命中黑名单的进程处于前台时，自动统一暂停全局快捷键、鼠标手势、键盘映射、窗口增强与全局浮层，切回桌面立即自动恢复。

### 5. 键盘映射修复「快捷键映射为单键」时修饰键残留串键问题（感谢 `@GH-HYL` #136 反馈）
- 彻底修复将组合快捷键映射为纯单键（如 `Ctrl+H -> Left`）时目标窗口仍收到 `Ctrl+Left` 的问题：按住 `Ctrl` 单按或长按连发 `H`/`J`/`K`/`L` 均输出纯净的方向键，松键后精准恢复物理修饰键状态，杜绝卡键与连发失效。
- 同步根治同源修饰键边界问题：覆盖右侧修饰键（右 Ctrl/Alt/Shift/Win）精准释放、长按连发文本输出、以及映射至「关闭窗口 / 关闭或恢复标签页 / 切换虚拟桌面 / 媒体音量 / 删除退格 / 快捷搜索翻译」等内置命令时的修饰键隔离。

### 6. 窗口管理修复全屏游戏下 `Alt+Tab` 切换中途与系统原生切换器重叠（感谢 `@agm129134-bit` #137 反馈）
- 修复在全屏游戏免打扰期间按 `Alt+Tab` 呼出 Windows 原生任务切换器后，继续按住 `Alt` 再按 `Tab` 挑选窗口时，Tools3000 快速窗口切换器在中途接管并与系统切换器重叠的问题。
- 现在由系统接管的单次 `Alt+Tab` 会话会完整透传直至松开 `Alt`，回到普通桌面窗口后快速切换功能立即无缝恢复。

### 7. 文件搜索修复关闭「默认匹配完整路径」后多词查询仍匹配目录名，并强化文件名优先排序（感谢 `@FanNengHu` #122 反馈）
- 修复关闭 `默认匹配完整路径` 时，搜索空格分隔多词（如 `chrome exe`）仍会匹配父目录名称的问题——现在多词查询严格仅在文件名内匹配，仅当显式开启完整路径匹配或主动输入路径分隔符、`path:`/`parent:` 修饰符时才跨目录匹配。
- 同步优化多词与单词文件名匹配排序：即便开启「默认匹配完整路径」，搜索 `chrome exe` 或 `chrome` 时，`chrome.exe` 等精确或全词命中文件名的目标都会稳定置顶，不再被仅靠父目录名拼凑命中的文件挤到后面。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.37-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.37-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.37-Setup.exe` | `7bdfc3ed1c3318fd719f1d919ef8e892f130b491d7d512d31f083426947c2dfa` | [VirusTotal 查验](https://www.virustotal.com/gui/file/7bdfc3ed1c3318fd719f1d919ef8e892f130b491d7d512d31f083426947c2dfa) |
| `Tools3000-v1.6.37-win-x64-portable.zip` | `35e8af28f01d99fb2d49213cd93c07762ed10afec0e299a12386a0d70d4b13ef` | [VirusTotal 查验](https://www.virustotal.com/gui/file/35e8af28f01d99fb2d49213cd93c07762ed10afec0e299a12386a0d70d4b13ef) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.37-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
