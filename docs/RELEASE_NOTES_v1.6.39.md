# Tools3000 v1.6.39 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.39** (compared against **v1.6.38**). This quick visual polish release refines the screenshot toolbar QR code vector icon for unmistakable clarity at every DPI scale:

1. **Refined Screenshot Toolbar QR Code Vector Icon**
   - Replaced the v1.6.38 icon whose bottom-right strokes could visually merge into a fourth hollow square on compact toolbars with a crisp, instantly recognizable QR geometry: **three optically aligned rounded finder rings with clear centered cores** paired with a **five-dot X-checker data pattern** in the bottom-right quadrant.
   - Verified directly under native Direct2D rendering across Light/Dark themes and 100%~200%+ DPI scaling to stay razor-sharp and optically balanced alongside the OCR, Translate, and Pin toolbar icons.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.39-Setup.exe` / `Tools3000-v1.6.39-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.39**（以已正式发布的 **v1.6.38** 为对比基线）。本版本专精打磨截图工具栏的二维码矢量图标辨识度：

### 1. 截图工具栏「识别二维码」矢量图标精修（一眼辨识、全 DPI 锐利）
- 修正 v1.6.38 中右下角短折线在紧凑工具栏线宽下圆帽首尾贴合、观感接近「四宫格」的问题。
- 升级为高定现代二维码几何方案：**3 枚与相邻图标等高齐平的通透回字定位框（内含清晰内核微方点）+ 右下 5 颗清晰分离的 X 形棋盘点阵**；经 Direct2D 浅色/深色双主题与 100%～200%+ 多档缩放实机像素验证，与左右相邻的「提取文字」「原位翻译」「贴图」图标视觉体量高度统一，一眼即辨。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.39-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.39-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.39-Setup.exe` | `d7146d7fe1ebdd0e5a9945bea31f3397d9da07cf336b72b064419dd7b7fbc7e2` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d7146d7fe1ebdd0e5a9945bea31f3397d9da07cf336b72b064419dd7b7fbc7e2) |
| `Tools3000-v1.6.39-win-x64-portable.zip` | `597e3dfb75115fa0cca08e078b4d00597143e61fb6db0ece40cbb40ad2807a92` | [VirusTotal 查验](https://www.virustotal.com/gui/file/597e3dfb75115fa0cca08e078b4d00597143e61fb6db0ece40cbb40ad2807a92) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.39-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
