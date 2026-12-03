# Tools3000 v1.6.12 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.12** (compared against **v1.6.11**). This release keeps the familiar `F3` default for pasting pins while removing every hardcoded `(F3)` label across the app, bringing direct Pin shortcut & per-app exclusion controls into Capture settings, and streamlining hotkey exclusion icons and wording across all 8 languages.

1. **Direct Pin Shortcut Controls & Zero Hardcoded `(F3)` Labels** *(#54, thanks to `@54maxwu`)*
   - **Manage `F3` Pin Directly in Capture Settings**: Added the **Paste Clipboard as Pin** (`Pin Paste`, default `F3`) shortcut recorder, live status badge, and per-app exclusion button at the top of `Settings -> Capture & Recording -> Pin & Region` (alongside a matching per-app exclusion button for Screenshot `F1`), so you can customize, clear, or exclude specific apps such as VS Code right where you expect to find it. Also indexed under Settings search (`F3` / `exclude`).
   - **Dynamic Shortcut Labels Everywhere**: The system tray menu (`Paste as Pin`) and Clipboard floating panel Pin button now track your live `Pin Paste` shortcut in real time — displaying your custom key when rebound and omitting the shortcut suffix cleanly when unbound.
   - **Fixed Shift-Modifier Pin Deduplication**: Fixed an edge case where rebinding `Pin Paste` to a shortcut containing `Shift` (such as `Ctrl+Shift+V` or `Shift+F3`) unintentionally bypassed duplicate-pin protection on every press.
2. **Clearer Per-App Hotkey Exclusion Icon & Wording (8 Languages)**
   - **Intuitive Exclusion Icon (`Ban`) & Plain-Language Labels**: Replaced the shield icon next to shortcuts in `Hotkeys`, `Capture`, and `OCR & Translate` with a crisp `Ban` icon and unified verbose jargon into clear, concise wording (`Exclude apps (avoid conflicts)`, `Disabled in: ...`, `Excluded N`) across all 8 UI languages.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.12-Setup.exe` / `Tools3000-v1.6.12-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.12**（以已正式发布的 **v1.6.11** 为对比基线）。本版本保持贴图默认快捷键为 `F3` 不变，同时彻底消除界面中各处写死的 `(F3)` 提示，将贴图快捷键与按软件排除入口补齐到截图设置页，并统一优化了全站排除冲突应用的图标与直白文案。

### 1. 贴图快捷键入口补齐与全链路消除硬编码 `(F3)`（#54，感谢 `@54maxwu`）
- **贴图设置页直达改键与按软件排除**：在 `设置 -> 截图与录屏 -> 贴图与固定选区` 顶部新增「将剪贴板内容贴图 (`Pin Paste`，默认 `F3`)」快捷键设置行，支持一键自定义、清空解绑或指定在特定软件（如 VS Code）中禁用此快捷键；同步为「截图与标注」的 `F1` 截图行配齐同款排除应用按钮，并接入设置顶部搜索（搜索 `F3` 或 `排除` 即可直达）；
- **托盘菜单与剪贴板按钮实时联动**：系统托盘右键菜单「剪贴板贴图」与剪贴板悬浮窗图片「贴图」按钮不再硬编码写死 `(F3)`，改为实时跟随当前真实快捷键显示（改键后自动显示新快捷键，清空解绑后纯净显示按钮名称）；
- **修复自定义含 `Shift` 组合键时贴图去重失效**：修复将贴图快捷键自定义为含 `Shift` 的组合键（如 `Ctrl+Shift+V`、`Shift+F3`）时，每次触发均误判为强制复制新副本而绕过防重复贴图去重的问题。

### 2. 全站快捷键「排除应用」图标与大白话文案升级（8 国语言）
- **更直观的排除图标与精简提示**：将「快捷键一览」、「截图与录屏」与「OCR 与翻译」中快捷键旁的排除按钮统一更换为更直观的圆圈斜杠排除图标，并将原本冗长生涩的「配置此快捷键按应用自动让位规则」等表述统一精简为 **`排除应用（避免冲突）`**、**`在以下软件中禁用`**、**`排除 N 项`**，同步完成全部 8 国语言润色与对齐。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.12-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.12-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.12-Setup.exe` | `fb01adc0fbcdec72254e86beccf830e6d56d2003ae31895982df60d7e8099331` | [VirusTotal 查验](https://www.virustotal.com/gui/file/fb01adc0fbcdec72254e86beccf830e6d56d2003ae31895982df60d7e8099331) |
| `Tools3000-v1.6.12-win-x64-portable.zip` | `e65b10d41e72bae6008fc201f5bc2e3e21f6780b5a0fe9792ef65573fe6f7ce9` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e65b10d41e72bae6008fc201f5bc2e3e21f6780b5a0fe9792ef65573fe6f7ce9) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.12-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
