# Tools3000 v1.6.8 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.8** (compared against **v1.6.7**). This critical stability release fixes a window-management issue that could push the file list inside Windows Open/Save/Select Folder dialogs (such as VS Code's Open Folder dialog) and File Explorer views into the bottom-right corner when **Auto-Center New Windows** or **Remember Last Zone** is enabled.

1. **Fixed File Dialog & Explorer File List Displacement Under Window Manager Auto-Center / Auto-Snap**
   - **Strict Top-Level Window Isolation**: Added a four-layer top-level window guard across event filtering, window metadata inspection, eligibility rules, and the low-level window-positioning barrier. Embedded Win32 child views (such as `SHELLDLL_DefView` inside modern Windows Open/Save/Pick-Folder dialogs and File Explorer panes) are now strictly isolated and can never be misclassified as standalone top-level windows or moved using screen-space coordinates.
   - **Respects System Dialogs & Borderless Popups**: Automatic new-window centering (`centerNewWindows`) and automatic last-zone snapping (`rememberLastZone`) now leave standard system dialogs (`#32770`) and non-resizable borderless popups untouched, while continuing to smoothly center and snap regular top-level application windows (and preserving manual drag-to-zone snapping for all eligible windows).
   - **Enhanced Diagnostics & Regression Guards**: Added window-class details to auto-center/auto-snap diagnostics logs and locked the fix with native Win32 child-window regression tests and live E2E verification.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.8-Setup.exe` / `Tools3000-v1.6.8-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.8**（以已正式发布的 **v1.6.7** 为对比基线）。本版本为关键稳定性修复版，彻底解决了开启窗口管理「新窗口自动居中」或「记住上次分区」时，可能导致 Windows 打开/保存/选择文件夹对话框（如 VS Code 打开文件夹）及资源管理器文件列表错位偏移至右下角的问题。

### 1. 彻底修复窗口管理误移动文件对话框与资源管理器内嵌文件列表的问题
- **四重顶层窗口防线隔离内嵌子视图**：在事件入口、窗口元数据采集、资格判定规则与底层窗口定位写屏障全面加固顶层窗口识别，彻底隔离现代 Windows 文件对话框与资源管理器在打开或切换目录时重建的内嵌文件视图控件，杜绝窗口管理将其误判为独立顶层窗口并施加屏幕居中坐标，导致右侧文件列表被挤至右下角、左上角出现大面积空白；
- **保护系统对话框与轻浮层，零误杀普通应用窗口**：开启「新窗口自动居中」或「记住上次分区」后，系统标准文件/属性对话框与不可缩放的无边框悬浮气泡不再被强行拉偏或拉伸，同时普通应用程序主窗口的自动居中、自动回填上次分区以及手动拖拽入区体验 100% 保持正常；
- **完善可观测日志与永久防回退测试**：为自动居中与自动停靠日志补齐窗口类名追踪信息，并固化原生 Win32 子窗口写屏障单元测试与真机文件对话框端到端回归验证，确保此类问题永不复发。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.8-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.8-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.8-Setup.exe` | `beebf0abbd00f7d39fb01356554537880aebc3e74e9606c04a5ad3b84a0f2056` | [VirusTotal 查验](https://www.virustotal.com/gui/file/beebf0abbd00f7d39fb01356554537880aebc3e74e9606c04a5ad3b84a0f2056) |
| `Tools3000-v1.6.8-win-x64-portable.zip` | `61abfe187564efdbc3a0d4245f5e01fdbe471d08a5a5093e940f64f1a184e3ee` | [VirusTotal 查验](https://www.virustotal.com/gui/file/61abfe187564efdbc3a0d4245f5e01fdbe471d08a5a5093e940f64f1a184e3ee) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.8-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
