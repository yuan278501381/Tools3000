# Tools3000 v1.6.1 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.1** (compared against **v1.6.0**). This release introduces **Paste Queue (Sequential Clipboard & Auto-Tab Form Fill)** with a **Zero-Focus Native Glass Progress Capsule**, refreshes the **GitHub Brand Visuals & Adaptive Dark/Light README Header**, and improves **Update Gateway Analytics Breakdown Accuracy**:

1. **Paste Queue: Copy Multiple Fields Once, Paste in Order Anywhere**
   - **Record & Enqueue Continuously (`Alt+Shift+Q`)**: Start Paste Queue recording, copy multiple snippets, images, or files in sequence with normal `Ctrl+C`, and stop recording by pressing `Alt+Shift+Q` again or clicking the red `REC` badge on the floating capsule.
   - **Zero-Conflict Sequential Paste (`Alt+Q`)**: Press `Alt+Q` to paste the next queued item in order while keeping normal `Ctrl+V` untouched for everyday use. Prefer using `Ctrl+V` for sequential pasting? Enable optional temporary `Ctrl+V` takeover in `Settings -> Clipboard` (auto-restores on `Esc` or when the queue finishes).
   - **Auto-Tab Multi-Field Form Fill (`Esc` Emergency Stop)**: Click the Tab-fill button on the capsule or queue drawer to automatically paste each item and advance across form fields with `Tab` — press `Esc` at any time to halt immediately.
   - **Split Multi-Line Text & Loop Mode**: Split copied multi-line text directly into individual queued items with one click, reorder or skip entries inside the Clipboard History queue drawer, and toggle Loop Mode for repetitive templates.
   - **Zero-Focus Native Floating Capsule**: Lightweight native progress capsule displays live progress (`REC N` / `i/N`) and next-item preview, supports free dragging and direct button clicks (`Paste Next`, `Tab Auto-Fill / Stop`, `Skip`, `Close & Clear`, and clickable `REC` stop) without ever stealing cursor focus from your active editor or browser form.
2. **Refreshed Repository Visual Identity & Adaptive Dark/Light README Headers**
   - Updated the `1280x640` repository preview banner with the 40-run isolated hardware benchmark comparison and upgraded all 8 language READMEs with an adaptive Dark/Light `<picture>` hero header (preserving the crisp native taskbar & tray icon unchanged).
3. **Zero-PII Update Gateway Analytics Accuracy Fix**
   - Separated Operating System and CPU Architecture breakdowns into independent percentage groups on the open-source Cloudflare Worker stats dashboard so each dimension sums accurately to 100%.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.1-Setup.exe` / `Tools3000-v1.6.1-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.1**。本版本以已正式发布的 **v1.6.0** 为对比基线，正式带来高呼声效率特性 **「粘贴队列（Paste Queue / 顺序接力粘贴）」** 与 **零抢焦点原生微晶进度胶囊**，同步焕新 **项目门面宣传图与 8 语种深/浅自适应 README 横幅**，并修正开源更新统计看板的占比计算精度：

### 1. 全新「粘贴队列（Paste Queue）」：批量复制一次装弹，按序接力粘贴与自动填表
- **连续录制一键装弹（`Alt+Shift+Q`）**：按下 `Alt+Shift+Q` 开启队列录制后，照常连续 `Ctrl+C` 复制多段文本、图片或文件即可自动依次入队；再次按下 `Alt+Shift+Q` 或直接点击胶囊左侧红色 `REC` 徽章即可停止录制并保留当前队列；
- **独立热键按序粘贴（`Alt+Q`），不打扰日常 `Ctrl+V`**：在目标输入框连按 `Alt+Q` 即可按装弹顺序逐条贴出并自动推进下一条，同时 `Ctrl+V` 仍保持系统原生粘贴互不干扰；如需习惯性用 `Ctrl+V` 连贴，也可在 `设置 -> 剪贴板` 开启「队列活跃时临时接管 `Ctrl+V`」（贴完或按 `Esc` 自动恢复普通粘贴）；
- **Tab 连续自动填表（`Esc` 随时急停）**：光标定位到表格或网页首个输入框后，点击胶囊或剪贴板面板上的「Tab 连填」按钮即可自动完成「粘贴 -> Tab 跳格 -> 粘贴下一条」全流程，期间随时按 `Esc` 立即停止；
- **按行一键拆条、可视化调序与循环模式**：支持把多行清单一键拆分为独立队列条目，在剪贴板面板的队列抽屉中直观查看进度、拖拽/上下移调整顺序、跳过或删除单条，并可开启「循环模式」应对高频重复填报；
- **零抢焦点原生微晶进度胶囊**：内置超轻原生悬浮进度胶囊，实时展示当前进度（`REC N` / `i/N`）与下一条内容预览，支持自由拖拽位置及直接点击「粘贴下一条 / Tab 连填 / 跳过 / 关闭清空 / 点击 REC 停录」，全程绝不抢走浏览器、Excel 或编辑器的输入光标焦点。

### 2. 项目门面视觉升级与 8 语种深/浅自适应 README 横幅
- 全新升级项目 `1280x640` 宣传封面（融入 40 组实机物理隔离内存对比数据与微晶搜索视窗），并为全部 8 国语言 README 接入随深色/浅色主题自动切换的顶部横幅（软件本体与系统托盘图标保持现有清晰样式不变）。

### 3. 更新网关统计看板分组占比修正
- 修复开源 Cloudflare Worker 匿名活跃统计看板中「操作系统」与「CPU 架构」混在同一个分母下计算百分比的问题，现按两个独立分组分别精确汇总至 100%。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.1-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.1-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.1-Setup.exe` | `c71f9e5614af1387995fb46b9a42d55ddac6fac31369e3c80963c8fa02beec47` | [VirusTotal 查验](https://www.virustotal.com/gui/file/c71f9e5614af1387995fb46b9a42d55ddac6fac31369e3c80963c8fa02beec47) |
| `Tools3000-v1.6.1-win-x64-portable.zip` | `9cf17820b02a1e3a536f724c701fffa6db06f505183e34f42f6bff86801db57c` | [VirusTotal 查验](https://www.virustotal.com/gui/file/9cf17820b02a1e3a536f724c701fffa6db06f505183e34f42f6bff86801db57c) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.1-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
