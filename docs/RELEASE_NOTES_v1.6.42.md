# Tools3000 v1.6.42 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.42** (compared against **v1.6.41**). This maintenance patch restores maximum legibility for the screenshot shortcut guide overlay and fixes stale gesture action subtitles when customizing mouse gestures:

1. **Restored High-Contrast Screenshot Shortcut Guide**
   - Reverted the pure-alpha translucent shortcut guide styling and opacity slider introduced in `v1.6.41` back to the crisp, high-contrast dark-panel / white-text style with solid keycaps. This eliminates sharp background text bleed-through over dense documents, spreadsheets, and code editors, and avoids lower-contrast dark-on-gray text in light mode.
   - Retained the helpful improvements from the previous update: toggling **Show contextual shortcut hints** off now hides any active hint overlay immediately, and the toggle remains directly searchable via Settings Search.

2. **Fixed Stale Subtitle After Customizing Mouse Gestures + Optional Description Field** *(Thanks to [@jasonz3157](https://github.com/jasonz3157) in [#150](https://github.com/yuan278501381/Tools3000/issues/150))*
   - Editing a preset gesture and changing its action name, hotkey, built-in command, program, Shell, or Lua action now automatically clears the old preset description instead of leaving the previous subtitle stuck underneath the new name.
   - Added a compact optional **Description (Optional)** input right beside **Action Name** in the Gesture Editor so you can write, edit, or clear custom subtitles anytime, while preserving automatic multi-language translation for untouched built-in presets.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.42-Setup.exe` / `Tools3000-v1.6.42-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.42**（以已正式发布的 **v1.6.41** 为对比基线）。本补丁版本聚焦实机可读性与手势编辑体验收口：

### 1. 恢复截图快捷键提示浮窗原版高对比清晰质感
- 回退 `v1.6.41` 引入的纯 Alpha 半透明配色与透明度滑块，恢复原版曜石深底白字 + 实心锐利键帽高对比样式，彻底消除密集文档/表格/代码屏幕下底层文字穿透重叠发脏及浅色灰底黑字辨识度偏低的问题。
- 同步保留了「关闭快捷键提示开关立即隐藏浮窗」与「设置页全局搜索直达该开关」两项细节改进。

### 2. 修复自定义手势后下方说明残留旧文案 + 新增可选动作说明编辑（感谢 [@jasonz3157](https://github.com/jasonz3157) 反馈 [#150](https://github.com/yuan278501381/Tools3000/issues/150)）
- 编辑内置预设手势并修改动作名称、快捷键、内置命令、程序路径、命令行或 Lua 脚本时，若未手动填写说明，现会自动清空原预设的旧说明，不再在手势列表名称下方残留错位旧文案。
- 在手势编辑器顶部与「动作名称」并排新增 **「动作说明（可选）」** 输入框，支持随时自定义或一键清空历史残留说明；仅修改手势轨迹或高级选项时则继续完整保留原预设说明的多语言实时翻译。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.42-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.42-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.42-Setup.exe` | `2326c675606431f1e35661a975b148383f2d448a628d302802137817d0fc5bf7` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2326c675606431f1e35661a975b148383f2d448a628d302802137817d0fc5bf7) |
| `Tools3000-v1.6.42-win-x64-portable.zip` | `8e20cf74a82fb2fe3710fb4c5f3004be5276cf4afa34213e8eb586cae4de85ec` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8e20cf74a82fb2fe3710fb4c5f3004be5276cf4afa34213e8eb586cae4de85ec) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.42-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
