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
