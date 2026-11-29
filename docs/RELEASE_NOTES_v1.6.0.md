# Tools3000 v1.6.0 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.0** (compared against **v1.5.8**). This release introduces **8-Way Proportional Edge & Corner Drag-Resize for Pinned Screenshots**, **Rock-Solid Double-Tap `Ctrl`/`Alt` Foreground Activation & Unified Grab Cursors**, **4-Layer Upgrade Config Protection & Hot Backup Recovery**, **Full-Spectrum Document/IDE Workspaces Restoration**, **10-Language Pin Translation Target Selector**, and the **Official `tools3000.org` Website, Resilient Zero-PII Update Gateway & 40-Run Isolated Hardware Benchmark Hub**:

1. **Pinned Screenshot Edge/Corner Drag-Resize, 10-Language Translate Target & `Ctrl+T` Crash Fix** `(#44, @AaronCaiii)`
   - **8-Way Proportional Drag-Resize**: Beyond mouse-wheel zooming, drag any of the 4 edges or 4 corners of a pinned screenshot to resize proportionally (opposite corner or opposite-edge midpoint stays anchored). Renders smoothly during live dragging, snaps back to crisp high-quality sharpening on release, and restores the original size immediately if you press `Esc` mid-drag.
   - **Fixed `Ctrl+T` Pin Crash**: Resolved an assertion crash when pinning selections whose source image was stored as pre-encoded PNG or backing file.
   - **Pin Translation Target Language Menu**: Choose `Smart Auto` or any of 10 standard target languages directly under the pin right-click menu (`OCR & In-Place Translate -> Target Language`). Your selection persists across sessions and immediately translates or re-translates without snapping back to system language.
2. **Reliable Double-Tap `Ctrl` Search Foreground, Steady Double-Tap `Alt` & Unified Grab Cursors** `(thanks LINUX DO @wei_gao)`
   - **Fixes Double-Tap `Ctrl` Opening Search Behind Other Windows**: Resolved an intermittent Windows foreground-lock issue where invoking Quick Search via double-tap `Ctrl` (or `Shift`/`Alt`) while using a browser could flash the taskbar icon while opening Search underneath active windows. Every invocation now reliably raises Search to the front with cursor focus ready.
   - **Fixes Alternating Double-Tap `Alt` Failures**: Opening and closing the Workspaces panel via repeated double-tap `Alt` now stays 100% consistent without triggering system menu focus theft.
   - **Unified High-DPI Grab Cursors**: All draggable floating surfaces (Workspaces Hub, Fluent `Alt+Tab` Quick Switch, SnapZones Layout Manager, and QuickLook header) now display crisp open/closed grab hand cursors.
3. **4-Layer Upgrade Configuration Protection & Portable Self-Migration** `(thanks LINUX DO @wei_gao)`
   - **Automatic Hot Backup & Self-Healing**: Every saved configuration maintains an atomic `config.json.bak` hot backup. If `config.json` is ever missing, zero-byte, or truncated during an update or power loss, Tools3000 automatically restores your custom hotkeys and module switches seamlessly on startup.
   - **Dual-Lock Overwrite Upgrade Guard**: Installer and host app coordinate to detect existing installations and mature user configurations, guaranteeing standard overwrite upgrades never reset your enabled modules or custom shortcuts.
   - **Consistent Portable Mode (`portable.flag`)**: Portable builds now uniformly recognize `portable.flag`, store settings under `data\config\`, and non-destructively migrate existing user configurations on first launch.
4. **Full-Spectrum Document / IDE Workspaces & Consistent Naming**
   - **Document & Editor Restoration**: Workspaces capture and restore now cover Windows 11 Store Notepad tabs, Classic Notepad, Typora, Office / WPS documents, PDF viewers, Sublime Text, VS Code / JetBrains IDEs, Windows Terminal, and File Explorer folders, automatically upgrading legacy saved entries so Notepad no longer reopens blank.
   - **Consistent Feature Naming Across All Locales**: Unified feature names and Hotkeys Overview entries cleanly across all 8 languages (`SnapZones` / `Workspaces` in English; unified Chinese labels `磁吸分屏` and `工作区快照`).
5. **Official `tools3000.org` Site, Rate-Limit-Free Zero-PII Update Gateway & 40-Run Benchmark Hub**
   - **Resilient Update Gateway (`https://api.tools3000.org`)**: Eliminates GitHub API 403 rate-limit errors during in-app update checks via an open-source Cloudflare Worker cache with multi-tier direct fallback and strict official GitHub download URL verification. Zero IP storage, zero device IDs, and an opt-out toggle right in `Settings -> General`.
   - **Interactive Benchmark & Comparison Hub (`https://tools3000.org/compare.html`)**: Launched the official domain and 40-run isolated Windows 11 hardware benchmark center (11 utilities across 8 workflows, head-to-head live chronological memory timeline waveform, and interactive Tray Tax Calculator).
   - **Refreshed About Page**: Added product origin pillars, a collapsible author note drawer, direct entry to the interactive benchmark hub, and the minimalist closing line *"A complex world, a calm tray."*

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.0-Setup.exe` / `Tools3000-v1.6.0-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.0**。本版本以已正式发布的 **v1.5.8** 为对比基线，带来**贴图四边/四角等比缩放与 10 语种翻译目标选择**、**双击 `Ctrl` 搜索置前与双击 `Alt` 稳态双修复**、**升级配置防重置 4 重加固**、**全谱系文档/IDE 工作区快照还原**，以及**正式官网 `tools3000.org`、零隐私抗限流更新网关与 40 组实机内存对比中心**：

### 1. 置顶贴图四边/四角等比缩放、10 语种原位翻译选择 & 修复 `Ctrl+T` 闪退（#44, @AaronCaiii）
- **贴图四边与四角自由等比缩放**：置顶贴图在保留滚轮缩放的同时，现可直接拖动四条边和四个角等比缩放（拖角锁定对角、拖边锁定对边中点），拖动期间丝滑流畅、松手自动恢复高清锐化，拖动中按 `Esc` 可立即取消并还原原尺寸；
- **修复截图选区按 `Ctrl+T` 置顶偶发闪退**：修复特定构建下截图历史记录处理空原图矩阵引发的置顶闪退问题；
- **贴图右键新增「翻译目标语种」级联子菜单**：在贴图右键「文字识别与原位翻译」下可直接切换「智能自动」或 10 国常用目标语种并持久化保存，选定后立即按目标语种翻译或重译，不再反向跳变。

### 2. 根治双击 `Ctrl` 搜索偶发沉底、双击 `Alt` 交替失效 & 统一高清抓手光标（感谢 LINUX DO @wei_gao）
- **彻底解决双击 `Ctrl` 呼出快速搜索偶发沉底**：修复将快速搜索设为双击 `Ctrl`（或双击 `Shift` / `Alt`）后，在浏览器等外部软件活跃期间再次呼出时窗口沉在所有窗口下方、任务栏亮起却未置顶的问题，现每次呼出稳定置顶并自动聚焦搜索框；
- **彻底解决双击 `Alt` 呼出工作区交替失效**：修复连续双击 `Alt` 开关工作区快照面板时偶发“成功一次后紧接着失败一次”与误触系统菜单抢焦点的问题；
- **全系浮窗统一高清抓手光标**：工作区快照面板、增强 `Alt+Tab` 窗口速切、磁吸分屏布局管理器与空格预览顶栏等可拖动区域统一呈现高分屏矢量抓手光标（悬停张开抓手、按住握紧抓手），交互反馈一目了然。

### 3. 升级与重启配置防重置 4 重加固 & 便携版无损兼容（感谢 LINUX DO @wei_gao）
- **配置文件热备与损坏自动自愈**：每次配置落盘自动同步维护热备快照 `config.json.bak`，若在更新或异常断电中遇到配置文件缺失、0 字节或截断损坏，重启时自动无感恢复全部自定义快捷键与功能开关；
- **覆盖升级双锁防误覆写**：安装程序与主程序协同识别既有安装与成熟用户配置，常规覆盖升级绝不再将老用户的模块开关或热键重置回默认；
- **绿色便携版统一识别与无损迁移**：便携包统一识别 `portable.flag` 并在程序目录 `data\config\` 下收敛存储，老便携用户升级时自动无损复制迁移原有配置，避免换目录或升级丢失设置。

### 4. 全谱系文档/IDE 工作区快照还原 & 全系称谓统一
- **全谱系文档与项目工作区还原**：工作区捕获与还原现全面覆盖 Win11 商店版记事本标签页、经典记事本、Typora、Office / WPS 文档、PDF、Sublime Text、VS Code / JetBrains IDE、Windows Terminal 与资源管理器文件夹，并自动自愈升级存量旧工作区（告别还原时只打开空白记事本）；
- **全系中文称谓统一**：设置页、搜索索引、原生浮窗标题与快捷键总览中的中文称谓统一规范为 **`磁吸分屏`** 与 **`工作区快照`**（英文版保持 `SnapZones` / `Workspaces`），快捷键总览明确展示「打开 SnapZones（磁吸分屏）」与「打开 Workspaces（工作区快照）」。

### 5. `tools3000.org` 官网正式上线、零隐私抗限流更新网关与 40 组实机对比中心
- **抗限流高速检查更新网关**：全新上线开源边缘缓存更新网关 `https://api.tools3000.org`，彻底摆脱未登录直连 GitHub API 60 次/小时 403 限流；客户端内置多级容灾直连与官方下载域名强校验，零 IP 存储、零设备 ID，并可在 `设置 -> 通用设置` 随时关闭匿名计数；
- **官方主页与 40 组实机物理隔离对比中心**：正式启用 `https://tools3000.org` 与交互式对比中心 `https://tools3000.org/compare.html`（收录 11 款工具 / 40 组双口径物理隔离实测，提供同轴实时时间线内存呼吸波形与可勾选的托盘税算账器）；
- **「关于」页质感升级**：新增三栏产品缘起与社区共创理念、可折叠作者自述抽屉、实机内存对比直通卡，以及底部极简终章落款「世事纷繁，托盘清净。」。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.0-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.0-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.0-Setup.exe` | `e929d81a541ee7123eddd200a1bbf948d7d415ded7f67f701ed8c05ed11bbf27` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e929d81a541ee7123eddd200a1bbf948d7d415ded7f67f701ed8c05ed11bbf27) |
| `Tools3000-v1.6.0-win-x64-portable.zip` | `80b2efa41c4c9489c575e1d47c19b0a575bf01e9ddf3c68459b6406ecfeb0df7` | [VirusTotal 查验](https://www.virustotal.com/gui/file/80b2efa41c4c9489c575e1d47c19b0a575bf01e9ddf3c68459b6406ecfeb0df7) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.0-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
