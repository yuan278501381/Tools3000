# Tools3000 v1.6.40 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.40** (compared against **v1.6.39**). Driven directly by community feedback, this release eliminates blurry font rendering on systems with incomplete local Noto / Source Han fonts, completely decouples OCR & screenshot translation from desktop pinned screenshots with a brand-new In-Place OCR Workbench & Ephemeral Translate Overlay, and upgrades Quick Search transparency, one-click system MFT service installation, and optional Everything 1.4 IPC compatibility:

1. **Crisp Interface Fonts Everywhere & One-Click System Font Option** *(Thanks to [@goodidea-creator](https://github.com/goodidea-creator) in [#138](https://github.com/yuan278501381/Tools3000/issues/138))*
   - Isolated Tools3000's built-in crisp Noto Sans SC font across Settings, Quick Search, Clipboard History, and native floating overlays so that ultra-thin, incomplete, or unhinted locally installed Noto / Source Han Sans fonts can no longer hijack rendering and make UI text look blurry or washed out.
   - Added an **Interface Font** selector under `Settings -> General -> Interface & Language`, letting you switch instantly between **Built-in Noto Sans SC (Recommended)** and **System Default (Microsoft YaHei UI)** without restarting.

2. **Decoupled In-Place OCR Workbench & Ephemeral Screenshot Translation (No More Forced Auto-Pin)** *(Thanks to [@7746351](https://github.com/7746351) in [#139](https://github.com/yuan278501381/Tools3000/issues/139) and [@LFT135](https://github.com/LFT135) in [#118](https://github.com/yuan278501381/Tools3000/issues/118))*
   - **Screenshot OCR now opens an independent In-Place Workbench by default (no automatic desktop pin)**: select, drag-select, or double-click text right at its original visual position on the screenshot, switch freely between **In-Place** (both **Original Background** and **Clean Layout** 1:1 spatial coordinate view), **Side-by-Side Split**, and **Plain Text**, copy detected tables for Excel with one click, trigger in-window translation (`Tab` for instant original/translated toggle), or promote to a persistent desktop pin with zero re-recognition.
   - **Screenshot Translation now opens a lightweight Ephemeral Overlay by default**: floats cleanly in place completely separate from your pinned screenshots, supports `Tab` instant original/translated toggle, language switching, copying translated text, one-click promote to desktop pin or workbench, and `Esc` instant dismiss with memory release.
   - Full freedom in settings: customize the default presentation mode independently under `Settings -> OCR & Translate -> After Recognition & Pin Live Text` and `In-Place Translation`, while keeping all existing Live Text & in-place translation capabilities on pinned screenshots intact.

3. **Transparent Search Engine Status, Portable One-Click System MFT Service & Everything 1.4 IPC Compatibility** *(Thanks to [@zhzhm2000](https://github.com/zhzhm2000) in [#140](https://github.com/yuan278501381/Tools3000/issues/140))*
   - **Honest backend status display**: `Settings -> File Search -> Service & Index` now clearly distinguishes between **MFT + USN Real-Time Engine (System Service · Built-in)**, **Standard User Directory Walk (Portable Fallback)**, and hybrid modes, so you always know exactly which indexing engine is active.
   - **One-Click System MFT Service for Portable Users**: portable users running under standard Windows accounts can now click **Install System MFT Service (One-Time UAC)** to register the on-demand system service once, unlocking millisecond NTFS MFT + USN indexing with zero-UAC wakeups for standard users afterward.
   - **Optional Everything 1.4 IPC Compatibility Bridge**: available under `Settings -> File Search -> CLI & AI Agent (MCP)` (off by default). Enables third-party file managers such as **Directory Opus** and **Total Commander** to query Tools3000's built-in search directly, automatically yields if native Everything is running, and strictly honors on-demand startup (`DEMAND_START`) until an external query actually arrives.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.40-Setup.exe` / `Tools3000-v1.6.40-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.40**（以已正式发布的 **v1.6.39** 为对比基线）。本版本集中响应社区 4 项高价值反馈，根治特定电脑界面字体发虚模糊问题，将文字识别（OCR）与截图翻译彻底解耦于贴图池并升级全新独立原位工作台，同时全面增强快速搜索后端透明度、便携版一键升级 MFT 服务与 Everything IPC 生态兼容：

### 1. 全链路界面字体防劫持 + 新增「界面字体」一键切换（感谢 [@goodidea-creator](https://github.com/goodidea-creator) 反馈 [#138](https://github.com/yuan278501381/Tools3000/issues/138)）
- **根治本机残缺字体导致的界面发虚模糊**：将设置中心、快速搜索、剪贴板历史与原生悬浮界面全面隔离至 Tools3000 随附的清晰思源黑体字重，彻底杜绝用户电脑中自行安装的极细/残缺/无微调版思源黑体（Source Han / Noto Sans）劫持程序渲染导致界面文字发淡、发虚、难以辨认的问题。
- **新增「界面字体」切换开关**：前往 `设置 -> 通用设置 -> 界面与语言 -> 界面字体`，可一键在 **内置思源黑体（推荐）** 与 **系统默认字体（微软雅黑）** 间实时切换，无需重启，全窗口与原生浮层同步生效。

### 2. 全新独立「原位 OCR 工作台」与「原地无痕译图浮层」，彻底解耦贴图（感谢 [@7746351](https://github.com/7746351) 反馈 [#139](https://github.com/yuan278501381/Tools3000/issues/139)、[@LFT135](https://github.com/LFT135) 反馈 [#118](https://github.com/yuan278501381/Tools3000/issues/118)）
- **文字识别默认打开独立原位工作台，不再强制自动贴图**：
  - 支持 **原位 / 对照 / 文本** 三视图无缝切换；原位视图同时提供 **「底图模式」**（原图上直接点选/框选/双击复制文字）与 **「版面模式」**（去除背景干扰，按原图真实坐标 1:1 还原清晰可划选文字版面）；
  - 识别到表格时自动出现 **「复制表格」** 按钮（可直接粘贴进 Excel）；支持窗内一键原位翻译（`Tab` 瞬切原文/译图）、二维码一键识别，以及需要常驻参照时 **零重算一键「转为贴图」**。
- **截图翻译默认打开「原地无痕浮层」，完全独立于贴图池**：
  - 不进入桌面贴图管理池，不影响现有贴图的批量隐藏/分组/关闭；底部精巧悬浮胶囊条支持 `Tab` 瞬切原文/译文、一键切换目标语种、复制译文、转入工作台或一键转为桌面贴图，按下 `Esc` 秒散并自动回收内存。
- **呈现方式全自由配置，既有贴图能力 100% 保留**：
  - 可在 `设置 -> 文字识别与翻译` 中分别自由指定「截图识字后呈现方式」（原位工作台 / 原地无痕浮层 / 原地贴图 / 静默复制）与「截图翻译后呈现方式」（原地无痕浮层 / 原位工作台 / 原地贴图）；常规贴图窗口自带的实景划字（Live Text）与原位翻译能力全部完整保留。

### 3. 快速搜索后端透明化、便携一键装 MFT 服务与 Everything IPC 兼容桥（感谢 [@zhzhm2000](https://github.com/zhzhm2000) 反馈 [#140](https://github.com/yuan278501381/Tools3000/issues/140)）
- **引擎运行状态诚实区分**：`设置 -> 文件搜索 -> 服务与索引` 现已明确区分显示 **「MFT + USN 实时引擎（系统服务 · 独立自研）」**、**「标准用户目录遍历模式（便携回退 · 免提权）」** 及混合状态，不再将回退遍历笼统标示为 MFT 引擎。
- **便携版支持一键注册系统 MFT 搜索服务（仅需提权一次）**：绿色便携版在标准用户权限下可直接在状态卡片点击 **「安装系统 MFT 搜索服务（仅需提权一次）」**，一次授权后即可让标准用户长期免 UAC 唤醒毫秒级 NTFS MFT + USN 实时索引。
- **可选「Everything 1.4 IPC 兼容桥」（默认关闭）**：位于 `设置 -> 文件搜索 -> CLI 与外部接口 (MCP)`。开启后可让 **Directory Opus、Total Commander** 等支持 Everything SDK 的第三方文件管理器直接对接 Tools3000 内置搜索引擎；若本机正在运行原生 Everything 将自动礼貌避让，且严格遵循按需启动契约，仅在收到真实外部查询时才唤醒搜索服务。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.40-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.40-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.40-Setup.exe` | `0c5c445518ed7ea93e869b77ab450826a6cf748961de0fa1c740b4cab2d16fc6` | [VirusTotal 查验](https://www.virustotal.com/gui/file/0c5c445518ed7ea93e869b77ab450826a6cf748961de0fa1c740b4cab2d16fc6) |
| `Tools3000-v1.6.40-win-x64-portable.zip` | `64f2f9e405ce63a482b0fe3a825dabf5b9ed5652adf3ac8ec1b33864ba19d164` | [VirusTotal 查验](https://www.virustotal.com/gui/file/64f2f9e405ce63a482b0fe3a825dabf5b9ed5652adf3ac8ec1b33864ba19d164) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.40-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
