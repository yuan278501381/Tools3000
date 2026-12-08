# Tools3000 v1.6.38 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.38** (compared against **v1.6.37**). This focused quality release upgrades the offline QR & barcode recognition engine to industrial-grade reliability, redesigns the screenshot toolbar QR icon, and permanently eliminates the multi-pin toolbar disappearance bug:

1. **Industrial-Grade Offline QR & Barcode Recognition (`ZXing-C++` + 3-Layer Artistic Code Pipeline)**
   - Upgraded the shared offline QR and barcode decoder (used by Screenshot Auto-Scan, Explicit `Ctrl+Q` / Toolbar Scan, and Screen Pins) to **`ZXing-C++`** backed by a 3-layer recognition pipeline:
     - **Automatic Quiet-Zone Padding**: tight zero-margin selections and pinned QR codes (even inset by 1px) receive adaptive light/dark quiet borders before decoding, eliminating flaky 1-pixel sensitivity.
     - **Artistic Dot-Matrix & Center-Logo Enhancement**: automatically bridges rounded dot-matrix modules and center-logo occlusions (such as Chrome's dinosaur QR code, WeChat styled codes, inverted dark-mode codes, and small codes embedded inside 1080p/4K screenshots) in single-digit to tens of milliseconds.
     - **Expanded Multi-Format Support**: decodes QR, Micro QR, rMQR, Data Matrix, Aztec, PDF417, and standard 1D barcodes (EAN-13/8, UPC-A/E, Code 128/39, etc.) completely offline.
   - **Instant `Ctrl+Q` in Window Auto-Detect Mode**: pressing `Ctrl+Q` while hovering over an auto-detected window during screenshot selection now automatically locks the detected window and scans QR codes immediately without needing an extra click first.
2. **Redesigned Screenshot Toolbar QR Icon**
   - Re-crafted the screenshot toolbar QR code vector icon on a 24x24 optical grid with three airy rounded finder rings, subtle glass inner tint, and an asymmetric modern data pattern — staying razor-sharp at 16px on 100%~200%+ DPI displays and visually balanced alongside the OCR and Translate icons.
3. **Multi-Pin Floating Toolbar Handoff Fix**
   - Fixed an issue where moving the cursor back and forth between multiple Screen Pins (side-by-side, tightly adjacent, or stacked/overlapping) could cause the external floating toolbar to disappear on all pins.
   - Rebuilt multi-pin toolbar ownership handoff with atomic previous-owner cleanup, real Z-Order cursor hit testing (`WindowFromPoint`) for stacked pins, cursor-rest handoff rescue when an older pin's grace timer expires, and hover self-healing on mouse movement.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.38-Setup.exe` / `Tools3000-v1.6.38-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.38**（以已正式发布的 **v1.6.37** 为对比基线）。本版本聚焦日常高频痛点，全面升级离线二维码识别内核、重绘截图工具栏二维码图标，并彻底根治多贴图切换时外置工具栏全部消失的问题：

### 1. 离线二维码/条形码识别内核跃升（圆点码、带 Logo 艺术码、紧贴无白边均毫秒必出）
- **升级工业级 `ZXing-C++` 三层级联识别引擎**（截图自动识别、工具栏/快捷键显式扫码、桌面贴图二维码检测全域共用）：
  - **自适应静默边补齐**：对紧贴二维码边缘框选或 0 白边贴图（甚至向内少裁 1 像素）自动按底色补齐标准安全边，彻底根治此前差 1 像素就时灵时不灵的问题；
  - **圆点码与中心 Logo 专项强化**：针对 Chrome 小恐龙圆点二维码、微信/网页液化圆点码、中心带 Logo 遮挡、深色反色码以及高分屏大图中嵌套的小二维码，自动执行形态学圆点桥接与多尺度聚焦，毫秒级稳定解出；
  - **更全离线码制覆盖**：除标准 QR 码外，同步原生离线支持 Micro QR、Data Matrix、Aztec、PDF417 及常见一维商品/工业条形码（EAN-13/8、UPC-A/E、Code 128/39 等）。
- **智能窗口探测态直接按 `Ctrl+Q` 一键扫码**：进入截图界面后，鼠标悬停在目标弹窗/二维码窗口上（尚未左键锁定选区）直接按下 `Ctrl+Q`（或自定义的识别二维码快捷键），即可自动锁定当前探测窗口并立即弹出解码结果浮窗，少按一步、一气呵成。

### 2. 截图工具栏二维码矢量图标全新重绘
- 全新设计高呼吸感现代几何二维码图标：以 3 枚圆润通透的微晶镂空定位框搭配右下非对称现代矢量点阵，彻底消除旧版在 16px 工具栏尺寸下 3 个实心小块糊成黑坨及右下死板方块的问题，与相邻的「提取文字」和「原位翻译」图标视觉体量与笔触完全统一，在 100%～200%+ 全缩放比例下均锐利通透。

### 3. 彻底修复多贴图来回切换时外置工具栏全部消失的问题
- 修复屏幕上同时存在多张贴图（并排、紧邻或上下叠放）时，鼠标从一张贴图移到另一张贴图再移回，偶发出现两张贴图外置工具栏全部消失的问题。
- 重构多贴图外置工具栏移交状态机：切换宿主时原子同步复位旧贴图悬停态、对叠放贴图启用真实窗口层级命中裁决避免底层贴图误拦接管、宽限期结束时自动接力唤醒光标正下方的目标贴图，并补齐鼠标移动自愈护栏，确保多贴图之间高频切换始终跟手顺滑。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.38-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.38-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.38-Setup.exe` | `5219ab675da61e593ff8dc4c0725ecf4ae28caa8cccee6839d779bf7629f432b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/5219ab675da61e593ff8dc4c0725ecf4ae28caa8cccee6839d779bf7629f432b) |
| `Tools3000-v1.6.38-win-x64-portable.zip` | `2e93c85331e10ac13a8e6609216c64faf5ddcbb8417e007602461db83d56ba53` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2e93c85331e10ac13a8e6609216c64faf5ddcbb8417e007602461db83d56ba53) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.38-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
