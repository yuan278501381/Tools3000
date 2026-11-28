# Tools3000 v1.5.8 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.5.8** (compared against **v1.5.7**). This release delivers **Project-Aware Workspaces & a resizable, pinnable Native Workspace Hub**, **System `Win+V` Hotkey Takeover & Zero-Focus-Loss Clipboard Rename Paste/Drag**, a **Unified Third-Party File Manager Strategy Engine**, **Content Search v2 with Clean Scope Chips**, **Exclusive Beauty Shell Modes & Win10 Offline OCR Failover**, and **Full UWP Support in Quick Switch (`Alt+Tab`)**:

1. **Project-Aware Workspaces, Quick Folders Fusion & Native Workspace Hub** `(#40, @mrzhengjun-cmyk)`
   - **Folder & IDE Project Recognition**: Workspace capture and launch now accurately identify exact Windows Explorer folder paths as well as specific VS Code / JetBrains / Terminal projects (displayed cleanly as `<Folder Name>` or `<IDE> · <Project>`) without cross-matching windows.
   - **Manual Authoring & Single-Item Launch**: Create workspaces manually, add folders or apps directly, and launch any single entry independently (open directly, open in terminal, or copy path).
   - **Native Resizable & Pinnable Workspace Hub**: Launch the ultra-lightweight native Workspace Hub via a customizable global shortcut (unbound by default, managed in `Hotkeys Overview`). Features full standard window controls—title-bar drag, double-click maximize/restore, 8-way native resizing with remembered window size, and **Always-on-Top Pin (`Ctrl+P`)**. Clicking any item to open keeps the hub open with live feedback so you can launch multiple folders/projects in one go, and automatically jumps the active file Open/Save dialog when invoked inside one.
2. **`Win+V` System Hotkey Takeover & Zero-Focus-Loss Clipboard Rename Paste / Drag** `(#43, @QQueng)`
   - **Record & Take Over `Win+` System Hotkeys**: Bind `Win+V`, `Win+E`, `Win+Shift+S`, and other reserved `Win+` combos directly in the shortcut recorder while cleanly suppressing accidental Start Menu popups (kernel-protected `Win+L` and `Ctrl+Alt+Del` remain safely untouched).
   - **Zero-Focus-Loss Inline Renaming (Double-Click & Drag-to-Drop)**: Opening Clipboard History while renaming a file on the Windows Desktop, File Explorer, third-party file managers, VS Code (`F2`), or Excel no longer dismisses the rename input box. Double-clicking an entry, pressing `Enter`/`Alt+1..9`, or dragging text straight into the active rename box seamlessly fills and replaces the filename in place without losing focus; clicking the clipboard search/edit box switches into typing focus on demand.
3. **Unified Third-Party File Manager Support (Fixes "Class Not Registered")** `(#42, @QQueng)`
   - **No More System Error Popups**: Eliminates the "Class not registered" error dialog when opening/revealing folders with third-party default file managers (Arke, Files, OneCommander, Directory Opus, Total Commander, XYplorer, Q-Dir, Double Commander) even while Tools3000 runs elevated.
   - **Centralized File Manager Settings**: Configure your preferred file manager under `General -> Default File Manager` (also accessible directly from `File Search`) with Auto-Detect, 9 built-in detected presets, or custom executable + `{path}` / `{dir}` / `{name}` argument templates across Search, Workspaces, Capture, and Tray.
4. **Content Search v2 & Zero-Noise Scope Chips**
   - **Smarter Ranking & Adaptive Speed**: 4-tier relevance ranking (exact phrase and word-boundary matches first), smart pruning of noisy build/cache/rolling-log folders, zero-hydration skipping of OneDrive/iCloud cloud-only placeholders, HDD/SSD adaptive concurrency, and full support for full-width Chinese prefixes (`文档内容：`, `内容：`, `doc：`).
   - **Clean Inline Scope Chips**: Switching category tabs (Documents, Images, Video, Audio, Archives, Code) now renders a crisp removable scope chip inside the search bar instead of injecting long `ext:...` strings, complete with live scan progress and non-blocking pause/resume.
5. **Capture Beauty Shell Overhaul, Zero-Jump Toolbars, Win10 Offline OCR Failover & Studio Polish** `(#39, @mrzhengjun)`
   - **Zero-Overlap Small Selections & Steady Toolbars**: Side corner controls smartly dodge toolbars on tiny selections, and switching drawing tools or Beauty Shell modes keeps the primary toolbar rock-steady with zero jumping.
   - **Exclusive Beauty Shell Modes**: Cleanly separated into **Canvas Backdrop** (default **Sunrise Coral** theme + smart proportional padding) and **macOS Window** (zero extra backdrop, auto light/dark title bar), fixing blank dropdown buttons and exposing all 8 themes consistently.
   - **Win10 Offline OCR Self-Test & 3-Tier Failover**: Automatically probes inference health and fails over cleanly (`DirectML GPU -> WinML CPU -> OpenCV CPU`) on incompatible Windows 10 drivers.
   - **Subtle Engine Attribution, Studio Polish & Reliable Feedback Bundles**: Added subtle low-noise provider/engine attribution across Quick Translate, Pin Translate, and OCR windows; switched Studio default backdrop to **Champagne Gold** with a redesigned crystal-orb recording countdown; and ensured in-app feedback copies `.zip` diagnostics cleanly with a separate screenshot copy button.
6. **Quick Switch (`Alt+Tab`) UWP Compatibility & Unified Hotkeys Overview** `(#41, @zmj159809)`
   - Fixed switching into and out of built-in Windows UWP apps (Settings, Calculator, Clock), restored minimized UWP visibility on the current virtual desktop, and rendered crisp transparent icons for UWP apps.
   - Unified **Cursor Spotlight** and **Open Workspace Hub** into `Hotkeys Overview` with 100% non-breaking compatibility for existing users.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.5.8-Setup.exe` / `Tools3000-v1.5.8-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.5.8**。本版本以已正式发布的 **v1.5.7** 为对比基线，带来**工作区项目精准识别与可缩放/置顶原生工作区快捷面板**、**剪贴板 `Win+V` 热键接管与重命名零失焦双击/拖放直填**、**全域第三方文件管理器适配（根治「没有注册类」）**、**全文内容搜索 v2 与零噪音分类胶囊**、**截图美化外壳互斥重构与 Win10 离线 OCR 三级容灾**，以及 **窗口速切全面兼容 UWP 系统应用**：

### 1. 工作区全栈进化 × 快捷文件夹融合 & 原生可缩放工作区面板（#40, @mrzhengjun-cmyk）
- **文件夹与 IDE 项目精准识别**：捕获与启动工作区现可精准识别资源管理器当前真实路径，以及 VS Code 家族、JetBrains IDE 与终端的具体项目目录（清晰展示为「文件夹名」或「IDE · 项目名」），多开同类窗口互不串窗；
- **手动编辑与单项独立直开**：除一键捕获桌面外，支持手动新建工作区、手动添加文件夹与应用；列表及详情页中任意条目均支持单独点击打开、在终端打开或复制路径；
- **原生工作区快捷面板（支持标准窗口交互与连续多开）**：
  - 支持在「快捷键总览」自由配置呼出热键（出厂默认留空不打扰），呼出瞬间支持拼音检索、`1-9` 秒开，并在文件打开/保存对话框场景下自动原地跳转目录；
  - 完整配备标准 Windows 窗口功能：标题栏拖动移窗、双击标题栏最大化/还原、**8 向边缘/四角自由缩放**（自动记住缩放后的窗口尺寸）以及 **置顶锁定（`Pin` / `Ctrl+P`）**；
  - **点击每一行启动不再强行关闭面板**：常规模式下点选某行「打开」「终端」或「复制路径」后，面板保持开启并显示轻量启动反馈，方便您一次呼出连续定位并打开多个目录或项目；未置顶时点击外部窗口或按 `Esc` 即可优雅收起，闲置后自动释放渲染缓冲保持极低内存占用；
- **文件对话框助手深度融合**：文件对话框悬浮条与快捷文件夹视图自动聚合工作区常用目录，无需开启文件搜索即可独立使用，严格遵守搜索服务按需启动原则。

### 2. 剪贴板 `Win+V` 等系统保留热键接管 & 重命名零失焦双击/拖放直填（#43, @QQueng）
- **支持录制并接管 `Win+V` 等系统热键**：现可在快捷键录入框中直接按下并绑定 `Win+V`、`Win+E`、`Win+Shift+S` 等组合键，触发后自动抑制松开 `Win` 键误弹开始菜单（内核保护的 `Win+L` 锁屏键与 `Ctrl+Alt+Del` 自动安全放行）；
- **重命名场景零失焦 + 双击/拖放直接填入**：
  - 在 Windows 桌面、资源管理器、第三方文件管理器、VS Code (`F2`) 或 Excel 单元格重命名期间呼出剪贴板，原重命名输入框与原文件名全选状态**全程不失焦、不消失**；
  - 彻底解决桌面与资源管理器重命名格子里无法填入文本的问题：现在无论是**双击条目**、键盘上下选后按 `Enter` / `Alt+1..9`，还是**直接把文本从剪贴板拖入正在重命名的格子**，都会零失焦、原地无缝替换填入；需要搜索历史或内联编辑条目时，点击搜索/编辑框即按需切入输入焦点。

### 3. 全域第三方文件管理器策略引擎，根治「没有注册类」弹窗（#42, @QQueng）
- 彻底修复将 Arke、Files、OneCommander、Directory Opus、Total Commander、XYplorer、Q-Dir、Double Commander 等第三方工具设为系统默认资源管理器后，在搜索结果或工作区定位文件夹时弹出「没有注册类」系统报错框的问题；
- 在 `设置 -> 通用设置 -> 默认文件管理器`（文件搜索页提供直达跳转入口）提供统一策略配置：
  - **自动识别**：智能读取系统默认管理器配置，自动绕开受损 COM 并在管理员权限下安全降权静默拉起；
  - **主流预设**：自动探测本机已安装的 9 款主流文件管理器一键切换；
  - **自定义命令行**：支持手动指定任意 `.exe` 与 `{path}` / `{dir}` / `{name}` 参数模板，并支持一键测试定位。

### 4. 全文内容搜索 v2 与零噪音语义分类作用域胶囊
- **全文检索速度与准度双飞跃**：采用 4 级相关性分级排序（连续短语与全词边界优先置顶，自动降低滚动日志与依赖缓存噪音），智能识别 HDD/SSD 硬件特性自适应并发，自动跳过 OneDrive / iCloud 仅在线云占位文件零触发下载，原生兼容全角中文前缀（如 `文档内容：`、`内容：`、`doc：`）；
- **零噪音内嵌分类胶囊**：点击文档、图片、视频、音频、压缩包或代码分类标签时，不再往搜索框填充冗长 `ext:...` 后缀串，改为清爽的语义作用域胶囊（按 `Backspace` 一键卸载），并新增实时扫描进度条与非阻断软暂停/续扫。

### 5. 截图美化外壳互斥升级、工具栏零跳动、Win10 离线 OCR 三级容灾与演播室打磨（#39, @mrzhengjun）
- **小选区零遮挡与工具栏稳态零跳动**：截取极小区域时外侧圆角/控制微钮自动四级智能避让不挡工具栏；同一选区内切换任意绘图工具或美化外壳，主工具栏位置稳如磐石零跳动；
- **美化外壳二选一互斥重构**：清晰区分为「画布衬底（大图推荐，默认全新珊瑚落日主题 + 智能按画幅比例留白）」与「macOS 窗口（小图推荐，无多余彩色大底、顶边自动明暗自适应红黄绿交通灯）」，同步修复下拉按钮空白并补齐全部 8 套主题；
- **Win10 离线 OCR 自检与三级自动容灾**：新增启动闭环探针自检，遇到不兼容驱动或异常零检出时自动平滑熔断降级（DirectML GPU -> WinML CPU -> OpenCV CPU），确保 Win10/无独显环境稳定识字；
- **翻译与 OCR 引擎低噪微署名**：在划词翻译浮窗、贴图译图底栏、OCR 结果窗与贴图实景选字中，以克制低噪样式呈现实际使用的引擎/供应商来源（多源自动折叠，悬停展开完整明细）；
- **演播室与反馈体验打磨**：演播室默认背景焕新为「香槟晨露」，全新升级 60FPS 光学晶球录屏倒计时；应用内问题反馈优化剪贴板单 `.zip` 附件防丢失并新增独立「单独复制截图」按钮。

### 6. 窗口速切器 (`Alt+Tab`) 兼容系统 UWP 应用 & 快捷键总览统一收编（#41, @zmj159809）
- 修复开启窗口速切全局接管后，在 Windows「设置」「计算器」「时钟」等内置 UWP 应用上切入/切出失效与最小化窗口丢失的问题，并升级 UWP/MSIX 透明高清彩色图标提取（修复时钟图标白底蓝窗）；
- 将「光标聚光灯聚焦」与「呼出工作区快捷面板」统一收编至「快捷键总览」，支持自由改键且 100% 零破坏保留老用户原有快捷键设置。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、剪贴板历史、工作区配置与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.5.8-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.5.8-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.5.8-Setup.exe` | `64addf445cf952d91aa6d86d45f95855ab8ab39ed150c2b36fad668cb6edcf0f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/64addf445cf952d91aa6d86d45f95855ab8ab39ed150c2b36fad668cb6edcf0f) |
| `Tools3000-v1.5.8-win-x64-portable.zip` | `e6d9d750154ea3dd803039d8ad22293fc6d20f4e8283977906e101e2719e566d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e6d9d750154ea3dd803039d8ad22293fc6d20f4e8283977906e101e2719e566d) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.5.8-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
