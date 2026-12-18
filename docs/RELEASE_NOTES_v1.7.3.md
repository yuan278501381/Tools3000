# Tools3000 v1.7.3 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.3** (compared against **v1.7.2**). This targeted hotfix release resolves three high-priority regressions introduced in `v1.7.2` across screen capture toolbar interaction, application-wide GPUI button & typography scaling, and floating popup height alignment:

1. **Screen Capture Toolbar Click Reliability Fix (High-Polling-Rate Mice & Terminal Actions)**
   - **Strict In-Order Mouse Queue Coalescing**: Fixed a regression where `WM_MOUSEMOVE` coalescing could peek past a queued `WM_LBUTTONUP`, pull a post-release `WM_MOUSEMOVE` (`MK_LBUTTON == 0`), and prematurely cancel toolbar button presses — causing single clicks on toolbar icons to intermittently fail, require repeated clicks, or never fire on terminal actions (Confirm, Cancel, Save, Copy, Pin, OCR, Translate, Scroll Capture, Record).
   - **Overlay Capture Preservation & Unified Toolbar Scale**: Button press-and-release handling now only releases temporary captures it explicitly acquired (never breaking the overlay's persistent capture), aligns release slop, shape dropdown hit zones, and hover-menu safe corridors with `toolbarLayoutScale`, preserves 100% of hover-to-expand submenu behavior, and hardens `RecordingIndicator` against queued `WM_LBUTTONUP` cancellation.

2. **Application-Wide Button Proportion & Unified GPUI Scaling (All 9 Windows & 60+ Views)**
   - **Canonical `rem_size` Alignment**: Fixed `scaled_rem_size_px()` drifting to `16px * ui_scale` instead of matching `theme.font_size` (`13px * ui_scale`), which previously inflated buttons, inputs, switches, and tooltips by +31% across Settings, To Do, Quick Add, Reminders, Translator, QuickLook, Command Palette, Tray, and SuperPanel.
   - **Cohesive Button & View Scaling**: Locked `T3kButton` and all direct `Button` controls to canonical `fpx(TYPE_BODY / TYPE_CAPTION)` typography and `spx(...)` dimensions, and upgraded all 60+ GPUI views (`1,300+` text/line-height/chip/sidebar dimensions) to scale harmoniously together at every scale preset (`Auto` and `90%`–`150%`).

3. **Zero Empty Bottom Gap in System Tray Menu & Floating Popups**
   - **Synchronized Content & Frame Scaling**: Upgraded internal row heights, paddings, switches, and icons across the **System Tray Menu**, **SuperPanel**, **To Do Quick Add**, and **To Do Reminder Card** to scale in lockstep with their scaled window frames — eliminating the ~50–60px empty gap above the tray footer on HiDPI displays and automatically re-fitting tray height whenever UI scale changes.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.3-Setup.exe` / `Tools3000-v1.7.3-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.3**（以已正式发布的 **v1.7.2** 为对比基线）。本次热修版本从底层架构彻底根治 `v1.7.2` 上线后实机暴露的三项高优回归问题：

### 1. 彻底根治截图工具栏图标点击无反应 / 需多点几下 / 终结图标点不动
- **高回报率鼠标严格保序合并**：修复 `WM_MOUSEMOVE` 队列合并时越过排在前面的 `WM_LBUTTONUP` 提前抽走松手后移动消息（`MK_LBUTTON == 0`）、进而误杀 `pressedToolbarButton` 按压态导致单击被吞的 P0 缺陷；同步修复连点终结按钮（确认、取消、保存、复制、贴图、OCR、翻译、长截图、录屏）被 `WM_LBUTTONDBLCLK` 丢弃的问题，现全工具栏 20+ 图标与二级子菜单均 100% 一点即应。
- **保留常驻捕获与悬停自动展开**：按压态仅释放本次临时申请的鼠标捕获，绝不破坏截图覆盖层的常驻捕获；松手容差、形状下拉小三角及悬停二级菜单安全走廊统一对齐 `toolbarLayoutScale`，100% 完整保留「鼠标悬停自动展开二级菜单」优化；同步加固录屏悬浮控制条的待派发 `WM_LBUTTONUP` 防误杀保护。

### 2. 全面修复全软件按钮偏大不协调问题（覆盖全部 9 个 GPUI 窗口与 60+ 视图）
- **校准全局 `rem_size` 单一事实源**：修复 `v1.7.2` 将窗口 `rem_size` 误设为 `16px × 缩放倍率`（打破 `gpui-component` 与 `theme.font_size = 13px × 缩放倍率` 同源契约）导致全软件按钮、输入框、开关与悬浮提示气泡凭空放大 +31% 的缺陷；
- **全站 9 窗同比例协同缩放**：`T3kButton` 与全站所有独立按钮统一锁定标准字阶与紧凑/标准双档图标比例，同步将全仓 60+ 个 GPUI 视图（设置中心全部 24 页、弹窗、命令面板、待办清单主窗/极速添加/提醒卡、独立翻译窗、QuickLook、托盘与超级面板）的正文、行高、芯片、侧栏与按钮尺寸全面接入动态缩放，任何缩放档位下均比例协调、零违和。

### 3. 根治托盘右键菜单底部大片空白及同类浮窗高度失配
- **内外严格同源缩放零留白**：全面将托盘右键菜单（顶栏、Bento 模块控制舱、快捷动作行、贴图与分组管理区、底栏）以及超级面板、待办极速添加框与提醒卡片的内部行高、间距、开关与图标统一接入动态缩放，并监听 UI 缩放变更自动贴底重算高度，彻底消除高分屏下托盘菜单底部约 50~60px 的多余空白带。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.3-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.3-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.3-Setup.exe` | `642449fcf27621b689311ac60eaace7fa5d05268fa9a1d21204f68f4d5001752` | [VirusTotal 查验](https://www.virustotal.com/gui/file/642449fcf27621b689311ac60eaace7fa5d05268fa9a1d21204f68f4d5001752) |
| `Tools3000-v1.7.3-win-x64-portable.zip` | `a49e517f919ca1b63705550ca84460a95d445e60d8f1cc19f6d53932e57646c6` | [VirusTotal 查验](https://www.virustotal.com/gui/file/a49e517f919ca1b63705550ca84460a95d445e60d8f1cc19f6d53932e57646c6) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.3-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
