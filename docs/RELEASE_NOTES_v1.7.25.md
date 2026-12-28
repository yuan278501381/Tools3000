# Tools3000 v1.7.25 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.25** (compared against **v1.7.24**). This release focuses on real-world reliability across **CAD QuickLook Previews**, **Screenshot Drag Selection**, **Global Search File/App Launching**, and **Keyboard Statistics** (**`#578`**, **`#579`**, **`#580`**, **`#581`**):

1. **CAD Drawing QuickLook Overhaul & Native CAD Previewer Support (`#581`)**
   - **Modern AutoCAD DWG Embedded Preview Compatibility**: Rebuilt `.dwg` snapshot extraction to support AutoCAD 2004–2026 compressed preview sections, sequential payload layouts across AutoCAD / TArch / ZWCAD variants, WMF and RLE-compressed BMP conversion, plus embedded PNG fallback scanning.
   - **Expanded CAD Format Coverage**: Added QuickLook preview support for `.dwt` (AutoCAD Template), `.dws` (AutoCAD Standards), `.dwf` / `.dwfx` (compressed archive thumbnail extraction), and `.slddrw` (SolidWorks Drawing), alongside existing GPU vector `.dxf` viewing.
   - **More Reliable System Thumbnail & Native Preview Hosting**: Extended the CAD system thumbnail timeout from 2.5s to 5s with automatic 256px retry for legacy CAD Shell extensions, wired Tools3000's isolated preview host to system-registered CAD previewers (`IPreviewHandler` from AutoCAD / DWG TrueView / third-party CAD viewers), and added a clear explanation when a drawing has no embedded thumbnail (such as `THUMBSAVE=0`).

2. **Screenshot Drag Selection Reliability & Anti-`0 × 0` Protection (`#580`)**
   - **Eliminated Stuck `0 × 0` Selection Drags**: Fixed an issue where pressing Space frequently (such as in AutoCAD or QuickLook) could leave a stale Spacebar state in the screenshot overlay, causing drags to pan a `0 × 0` empty point instead of drawing a selection box. Space-to-pan now reads live physical key state and only activates once a real selection area has been drawn.
   - **Capture-Loss Self-Healing & `Alt` Shortcut Harmony**: Hardened drag state cleanup against unexpected focus/capture interruptions or missed mouse-up events, blocked stray `Alt` menu-loop triggers inside the capture overlay, and coordinated with WindowKit so `Alt + Drag` automatically yields during the screenshot freeze window (making `Alt`-based capture shortcuts like `Alt+Z` consistently responsive).

3. **Global Search & Shell Launch Reliability (`#579`, @yanyuku)**
   - **Fixed Silent Launch Failures from Global Search**: Fixed an issue where opening files, folders, or applications from Global Search could occasionally exit silently without launching the target (or drop UAC elevation prompts) due to the short-lived Shell launch worker exiting before asynchronous launch handoff completed.

4. **Accurate Keyboard Statistics for Remapped Keys (`#578`)**
   - **Count Remapped Physical Key Presses**: Keys remapped via Keyboard Remapper are now accurately recorded in Keyboard Statistics when physically pressed, while still preventing remapped output events from being double-counted.

5. **Correct Runtime Architecture Label in the About Page**
   - **Show the Detected Runtime Architecture**: The About page now consumes `cpuArch` from `app.getSystemInfo` and displays the current `Windows x64`, `Windows ARM64`, or `Windows x86` architecture instead of a static dual-architecture capability label.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.25-Setup.exe` / `Tools3000-v1.7.25-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.25**（以已发布的 **v1.7.24** 为对比基线）。本次版本重点解决近期社区高频反馈的 **CAD 图纸预览失败**、**截图框选偶发停在 0×0**、**全局搜索偶发打不开文件或程序** 以及 **键位映射后按键统计漏记** 四大核心问题（**`#578`**、**`#579`**、**`#580`**、**`#581`**）：

### 1. CAD 图纸 QuickLook 预览深度增强与本机预览组件接入（`#581`）
- **全面修复 AutoCAD 2004–2026 `.dwg` 缩略图解析兼容性**：重构 `.dwg` 内嵌预览提取流程，完整支持高版本 AutoCAD 压缩预览页解压、AutoCAD / 天正 / 中望等不同目录偏移与顺序载荷布局、WMF/RLE 位图高清转换及段内 PNG 兜底扫描，大幅提升常见工程图直读预览成功率。
- **扩展常见 CAD 关联格式支持**：在现有 `.dxf` 原生 GPU 矢量缩放与图层查看基础上，新增对 `.dwt`（样板）、`.dws`（标准）、`.dwf` / `.dwfx`（自动提取内置预览图）以及 `.slddrw`（SolidWorks 工程图）的快速预览支持。
- **更稳健的系统缩略图与隔离原生 CAD 预览**：针对 CAD 系统缩略图加载较慢的场景将超时放宽至 5 秒并增加 256px 兼容重试；当本机安装了 AutoCAD / DWG TrueView 或第三方 CAD 预览组件（`IPreviewHandler`）时，自动通过隔离进程承载本机原生预览并支持一键切换；若图纸本身未内嵌缩略图（如 `THUMBSAVE=0`）且无可用预览组件，界面现会清晰说明原因而非误报图像解码失败。

### 2. 截图框选稳定性加固，根治偶发框选不成功与显示 `0 × 0`（`#580`）
- **根治陈旧空格态导致拉框停在 `0 × 0`**：修复在 AutoCAD、空格预览等高频按空格场景后呼出截图时，偶发误判空格键按住并把 `0 × 0` 空点整体平移导致拉不出框的问题；拖框平移现严格校验实时物理空格态，且仅在已拉出有效选区后生效。
- **失捕获自愈与 `Alt` 组合截图防抢键**：加固意外失焦、捕获中断或丢抬起消息时的拖拽状态自愈机制，拦截截图遮罩内的系统菜单误触，并实现截屏冻屏启动瞬间与窗口管理 `Alt + 拖动` 的无锁避让，确保 `Alt+Z` 等 `Alt` 组合截图快捷键手速再快也不打架。

### 3. 修复全局搜索偶发无法打开文件或程序的问题（`#579`，感谢 @yanyuku）
- **解决短命启动工作进程提前退出导致静默打不开**：调整安全隔离的 Shell 启动流程，确保启动请求与系统 UAC 提权交接完整落位后再退出工作进程，修复从全局搜索打开部分程序或文档时偶发无反应的问题。

### 4. 修复键位映射后在按键统计中看不到次数的问题（`#578`）
- **精准记录真实物理按键次数**：将按键统计前置到真实物理源键按压阶段，映射后的按键现可正常计入按键统计与热力图，同时继续严格过滤映射衍生事件，确保绝不重复计数。

### 5. 修正关于与更新页的当前架构显示
- **显示实际运行架构**：关于页现读取 `app.getSystemInfo` 返回的 `cpuArch`，将底部架构胶囊显示为当前的 `Windows x64`、`Windows ARM64` 或 `Windows x86`。未知值会显示“Windows 架构检测中”，技术栈区域的双架构支持说明继续保留。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.25-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.25-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.25-Setup.exe` | `d440129bebd39131d549a6b28dd47239475651a534e2fcc785a0fc072acbdb06` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d440129bebd39131d549a6b28dd47239475651a534e2fcc785a0fc072acbdb06) |
| `Tools3000-v1.7.25-win-x64-portable.zip` | `0c331032cd8e46f1202b73d5a8eb9e0a06328f4911a7a86e6d0ef8aa5fd05665` | [VirusTotal 查验](https://www.virustotal.com/gui/file/0c331032cd8e46f1202b73d5a8eb9e0a06328f4911a7a86e6d0ef8aa5fd05665) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.25-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.25-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
