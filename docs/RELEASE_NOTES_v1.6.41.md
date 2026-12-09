# Tools3000 v1.6.41 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.41** (compared against **v1.6.40**). This release integrates two outstanding community Pull Requests and resolves four community-reported issues covering screenshot HUD clarity, optional shutter sound feedback, virtual machine / remote desktop gesture compatibility, multi-process app presets, and clipboard instant search focus:

1. **Translucent Screenshot Shortcut Hints & Opacity Slider** *(Community PR [#143](https://github.com/yuan278501381/Tools3000/pull/143) by [@Lxcardoza993](https://github.com/Lxcardoza993))*
   - The screenshot shortcut guide overlay now uses a clean translucent frosted appearance (`46%` opacity by default) with crisp text outlines so underlying screen content remains visible instead of being blocked.
   - Moving the cursor over the guide automatically fades it out of the way, and you can fine-tune its opacity from `15%` to `90%` under `Settings -> Capture & Recording -> Screenshot -> Shortcut Hint Opacity` (or turn the guide off entirely).

2. **Optional Screenshot Shutter Sound Feedback (Off by Default)** *(Community PR [#124](https://github.com/yuan278501381/Tools3000/pull/124) by [@SamC1832js](https://github.com/SamC1832js))*
   - Added crisp camera shutter audio feedback for screenshot actions under `Settings -> Capture & Recording -> Screenshot -> Screenshot Feedback Sound` (disabled by default to keep the experience silent out of the box).
   - Once enabled, independently toggle cues for **Pin**, **Copy**, **Save**, and **Quick Save**, with single-delivery deduplication so combined "Save & Copy" actions play a clean single shutter cue without double-triggering.

3. **Out-of-the-Box Mouse Gestures in Virtual Machines & Remote Desktops** *(Thanks to [@7746351](https://github.com/7746351) in [#141](https://github.com/yuan278501381/Tools3000/issues/141))*
   - Tools3000 now automatically detects virtualized guest environments (**VMware**, **VirtualBox**, **Hyper-V**, **QEMU/KVM**, **Parallels**, **Xen**) and **Windows Remote Desktop (RDP)** sessions so mouse gestures work out of the box inside VMs without falsely triggering on physical Windows PCs running WSL2/VBS.
   - Added a **VM / Remote Desktop Mouse Compatibility** selector under `Settings -> Mouse Gestures` with three modes: **Auto-detect VM / RDP (Recommended)**, **Always allow** (ideal for remote control tools such as ToDesk / Sunlogin / Parsec on physical hosts), and **Physical mouse only (Strict)** — while always blocking Tools3000's own synthetic mouse events to prevent input loops.

4. **Comfortable App Picker Layout & Multi-Process Browser / Office Presets** *(Thanks to [@420024](https://github.com/420024) in [#144](https://github.com/yuan278501381/Tools3000/issues/144) and [#145](https://github.com/yuan278501381/Tools3000/issues/145))*
   - Fixed the issue where the preset app grid inside the "Add Do Not Disturb / Target Application" dialog could collapse into a tiny squeezed strip; enlarged the dialog and grid height for effortless browsing.
   - Gesture app rules now natively support semicolon- or comma-separated multi-process matching (e.g. `360ChromeX.exe;360chrome.exe`), and built-in presets have been upgraded for **360 Extreme Browser** (both 64-bit & 32-bit), **360 Safe Browser** (`360se.exe`, newly added), **WeChat** (`Weixin.exe;WeChat.exe`), and **WPS Office** (`wps.exe;et.exe;wpp.exe`).

5. **Clipboard History: Optional Auto-Focus Search Box on Open (Off by Default)** *(Thanks to [@Paulwww47](https://github.com/Paulwww47) in [#146](https://github.com/yuan278501381/Tools3000/issues/146))*
   - Added **Auto-focus search box on show** under `Settings -> Clipboard History -> Window Behavior` (disabled by default to preserve non-intrusive background focus).
   - When enabled, summoning Clipboard History immediately activates the window and focuses the search bar so you can start typing keywords right away.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.41-Setup.exe` / `Tools3000-v1.6.41-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.41**（以已正式发布的 **v1.6.40** 为对比基线）。本版本合入 2 项来自社区开发者的优质 Pull Request，并集中解决 4 项社区反馈的实际痛点：

### 1. 截图快捷键提示浮窗半透明重构与透明度自由调节（感谢 [@Lxcardoza993](https://github.com/Lxcardoza993) 贡献 PR [#143](https://github.com/yuan278501381/Tools3000/pull/143)）
- **告别遮挡画面的不透明色块**：截图快捷键指引浮窗全面升级为清爽通透的半透明磨砂样式（默认不透明度 `46%`），配合清晰文字外描边确保底层画面与按键提示同时清晰可辨。
- **悬停智能淡化 + 自由微调**：鼠标滑过提示浮窗时自动进一步淡化让路；前往 `设置 -> 截图与录屏 -> 截图 -> 快捷键提示透明度`，可在 `15% ~ 90%` 间自由拖动微调（亦可随时完全关闭提示浮窗）。

### 2. 新增可选截图快门音效反馈（默认关闭）（感谢 [@SamC1832js](https://github.com/SamC1832js) 贡献 PR [#124](https://github.com/yuan278501381/Tools3000/pull/124)）
- **克制安静、按需开启**：新增截图完成快门音效开关（位于 `设置 -> 截图与录屏 -> 截图 -> 截图操作提示音`，**默认关闭**以保持安静克制体验）。
- **分场景精细控制与单次去重**：开启主开关后，可按需独立控制 **贴图**、**复制**、**保存**、**快速保存** 四个场景的提示音；同时对「保存并复制」等组合交付自动去重，杜绝单次截图连续响两声。

### 3. 虚拟机与远程桌面鼠标手势开箱即用兼容（感谢 [@7746351](https://github.com/7746351) 反馈 [#141](https://github.com/yuan278501381/Tools3000/issues/141)）
- **自动识别主流虚拟机与 RDP 远程桌面**：在 **VMware**、**VirtualBox**、**Hyper-V**、**QEMU/KVM**、**Parallels**、**Xen** 虚拟机及 Windows 远程桌面会话中自动放行转发鼠标事件，开箱即可流畅使用全部鼠标手势，同时精准区分开启了 WSL2 / 内核隔离的物理机避免误判。
- **新增三档策略自由切换**：前往 `设置 -> 鼠标手势 -> 虚拟机 / 远程桌面鼠标输入兼容`，支持在 **自动检测虚拟机 / 远程桌面（推荐）**、**始终兼容（适用虚拟机与 ToDesk / 向日葵等第三方远控）**、**仅物理硬件鼠标（严格）** 之间自由选择，并在所有模式下严格屏蔽 Tools3000 自身模拟事件防止自环。

### 4. 修复添加禁用程序弹窗预设区压扁 + 升级多进程常用软件预设（感谢 [@420024](https://github.com/420024) 反馈 [#144](https://github.com/yuan278501381/Tools3000/issues/144) 与 [#145](https://github.com/yuan278501381/Tools3000/issues/145)）
- **修复弹窗列表被压扁成细缝**：修复「添加禁用程序 / 作用目标」弹窗中常用软件网格区被纵向压缩过小的问题，放宽弹窗宽度与列表可视区域高度，选择应用一目了然。
- **原生多进程匹配与预设全面升级**：手势应用规则现原生支持以分号或逗号分隔的多进程名匹配；常用软件预设同步升级 **360 极速浏览器**（同时覆盖 64 位 `360ChromeX.exe` 与 32 位 `360chrome.exe`）、新增 **360 安全浏览器**（`360se.exe`），并将 **微信**（`Weixin.exe;WeChat.exe`）与 **WPS Office**（`wps.exe;et.exe;wpp.exe`）升级为一键多进程覆盖。

### 5. 剪贴板历史支持「唤起时自动聚焦搜索框」（默认关闭）（感谢 [@Paulwww47](https://github.com/Paulwww47) 反馈 [#146](https://github.com/yuan278501381/Tools3000/issues/146)）
- 前往 `设置 -> 剪贴板历史 -> 窗口交互`，新增 **「唤起时自动聚焦搜索框」** 开关（**默认关闭**，维持不抢占原窗口焦点的无打扰体验）。
- 开启后，快捷键唤起剪贴板历史时立即激活窗口并将输入光标置入搜索框，可直接打字筛选历史记录。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.41-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.41-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.41-Setup.exe` | `de51f1d420c360d5ba4108d86e663436057048be51d1c01d3c967a23afacd628` | [VirusTotal 查验](https://www.virustotal.com/gui/file/de51f1d420c360d5ba4108d86e663436057048be51d1c01d3c967a23afacd628) |
| `Tools3000-v1.6.41-win-x64-portable.zip` | `c7466798d9935c87fd6ecb314557064406996f7e523f2f69242e1d9a935fafdc` | [VirusTotal 查验](https://www.virustotal.com/gui/file/c7466798d9935c87fd6ecb314557064406996f7e523f2f69242e1d9a935fafdc) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.41-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
