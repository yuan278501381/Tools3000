# Tools3000 v1.6.35 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.35** (compared against **v1.6.34**). This release introduces a clean-canvas architecture for **Screen Pins** so re-capturing a pinned image with any screenshot tool stays completely free of unwanted border frames and floating UI overlap:

1. **Screen Pins: 100% Clean Canvas & Zero-Pollution Re-Capture**
   - **Pure Unobstructed Image Canvas**: Removed the in-canvas top-right hover toolbar, top-left group button, and inset focus border from pinned image surfaces — pinned spreadsheets, code blocks, and dense documents stay 100% visible down to the very first row of text.
   - **Unified External Companion Toolbar (Capture-Friendly by Design)**: Across both compact and large pins, the hover toolbar and compact group switcher are now cleanly docked **outside** the pin window (intelligently preferring above, flipping below, or docking along the outer right/left edge for tall vertical pins so it never covers image content). The external bar remains capturable on purpose: normal region selection or window snapping captures a spotless pin image, while dragging a wider selection box still lets you include the toolbar whenever creating tutorials or feedback screenshots.
   - **Outer Capture-Excluded Focus Halo**: Unfocused pins rely on a subtle native drop shadow to separate from underlying windows. When focused, hovered, or in click-through mode, a crisp outer accent border frames the pin **outside** its pixel edges and automatically hides itself from screen capture across WeChat, QQ, Windows Snipping Tool, and Tools3000 (on Windows 10 2004+ / Windows 11, with automatic pre-capture clearing fallback on earlier systems).
   - **Refined Hover Micro-Interactions**: Seamless hover bridging between the pin and its external toolbar prevents accidental flicker; hovering buttons displays a clean dark frosted-glass shortcut tooltip directed away from the image without shifting the toolbar; selecting OCR text on large pins keeps the external top toolbar accessible alongside the selection pill.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.35-Setup.exe` / `Tools3000-v1.6.35-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.35**（以已正式发布的 **v1.6.34** 为对比基线）。本版本对 **屏幕贴图** 的边界视觉与悬浮控件布局进行了彻底重构，根治对贴图进行二次截图时边框与顶部控件被一并截入画面、遮挡首行内容的痛点：

### 1. 屏幕贴图全面升级「纯净画布 + 外置工具栏 + 截屏隐身外边框」
- **100% 纯净原图画布，零挡字、零像素侵占**：彻底移除原先压在贴图内部的右上角悬浮工具栏、左上角分组圆钮以及向图片内缩绘制的蓝色/深色聚焦边框；密集表格、财务科目表、代码片段的第一行标题与四周边沿从此完整清晰、零控件遮挡；
- **全尺寸统一外置伴随工具栏（日常纯净、需要时仍可截入）**：
  - 无论小贴图还是大贴图，顶部工具栏与分组快捷入口（合入工具栏最左侧，已分组时以精致彩色圆点徽章展示）均统一停靠在贴图**外侧**的独立无焦点微晶浮条中；
  - 智能四向避让屏幕边界：默认停靠贴图正上方，顶部空间不足自动翻至正下方，超长竖图上下均顶满屏幕时自动外靠右侧或左侧顶沿，全程零遮挡图片；
  - 刻意保留外置工具栏的可截屏特性：使用微信、QQ、系统截图或 Tools3000 框选贴图本体或自动吸附贴图窗口时，天然 0 控件污染；制作演示图或问题反馈需要把工具栏一并截进画面时，拉大框选即可完整截出；
- **聚焦/悬停外扩幽灵边框（屏幕清晰醒目、截屏自动隐身）**：
  - 贴图未聚焦时依靠柔和外部投影自然区分层次，画布边缘干净利落；
  - 贴图聚焦、鼠标悬停或处于鼠标穿透态时，高亮提示边框绘制在贴图**外缘之外**（0 像素侵占图片），并在 Windows 10 2004+ / Windows 11 上自动对所有截屏工具隐身（老版本系统截屏前自动净空兜底），无论使用微信 `Alt+A`、QQ 截图、系统截图还是 Tools3000 二次截图，都不会再把蓝色边框截进图里；
- **更细腻的悬停与选字协同体验**：
  - 贴图与外置工具栏之间配备四向无缝悬停过渡走廊，鼠标移向工具栏零闪烁；按钮悬停快捷键提示朝远离贴图方向展开且主面板稳固不抖动；大贴图开启 OCR 划词选中文字后，顶部外置工具栏仍保持可用，随时一键切换状态或复制保存。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.35-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.35-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.35-Setup.exe` | `ea1feadc6d225c5a9dff89b374f1a9d720ac8ac444d7b2ba07147a9061e7b916` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ea1feadc6d225c5a9dff89b374f1a9d720ac8ac444d7b2ba07147a9061e7b916) |
| `Tools3000-v1.6.35-win-x64-portable.zip` | `194c303cd16e5fa43d0f71c2b2c1bdc6bce3aca702d6c2eb3b8b2bab9350c83c` | [VirusTotal 查验](https://www.virustotal.com/gui/file/194c303cd16e5fa43d0f71c2b2c1bdc6bce3aca702d6c2eb3b8b2bab9350c83c) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.35-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
