# Tools3000 v1.7.2 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.2** (compared against **v1.7.1**). This major polish and reliability update introduces an application-wide High-DPI & Windows Scaling architecture across all 4 native rendering stacks, resolves high-priority gaming hotkey, screen recording, screenshot clipboard paste, live-text OCR, search index upgrade, UWP Pinyin search, Text Expander built-in function, and To Do workflow issues, and enforces standard Press-then-Release button interaction across every native overlay:

1. **Application-Wide High-DPI & Windows Scaling Architecture + Enhanced Command Palette** *(Thanks to [@studentluo](https://github.com/studentluo) in [#289](https://github.com/yuan278501381/Tools3000/issues/289))*
   - **Unified Global Interface Scale (`/general/uiScale`)**: Added a unified **Global Interface Scale** setting (`Auto (HiDPI Smart)` / `90%`–`150%`) plus live `Ctrl+=` / `Ctrl+-` / `Ctrl+0` shortcuts across all 4 rendering stacks — GPUI (all 9 windows including the `Alt+Space` Command Palette and Quick Add), Slint Clipboard History, WindowKit overlays, and C++ Direct2D/Win32 overlays (capture toolbars, pin bars, recording bar, quick translate popup, Keycast, Toast, File Locksmith, and Screen Annotator toolbar).
   - **Smart Windows Scaling & Accessibility Alignment**: `Auto` mode evaluates effective logical viewport size (`physical / OS_DPI`), high-PPI laptop metrics, and Windows Accessibility **Text Size** (`TextScaleFactor`, gently capped at `1.30x`) — comfortably boosting 2.5K laptops (`1.08x`), 2K@100% / 4K@150% (`1.12x`), and 4K@100% (`1.18x`) while keeping 4K@200% (`1.00x`) and 1080p (`1.00x`) from ever over-scaling, paired with strict monitor work-area clamping and pixel-snapped `>= 12px` typography.
   - **1:1 Capture Pixel Isolation**: Screen capture canvas bitmaps, selection coordinates, magnifier sampling, and 100% desktop pins strictly remain locked to 1:1 physical pixels unaffected by UI zoom.

2. **Press-then-Release Button Interaction Across All Native Overlays** *(Thanks to [@0o-0](https://github.com/0o-0) in [#206](https://github.com/yuan278501381/Tools3000/issues/206))*
   - Audited all native windows and fixed every overlay that previously triggered close/action buttons on left-button press instead of release: **Quick Translate Popup**, **Screen Capture Toolbars & Submenus** (while 100% preserving hover-to-expand submenus), **Recording Indicator Bar**, **Studio Preview Window**, **Pin Embedded Translate Bar**, and **File Locksmith Window**. Dragging out before releasing now cleanly cancels accidental clicks and eliminates click-through onto background apps.

3. **Gaming Screenshot Hotkeys, Screen Recording Deadlock Fix & Screenshot Clipboard / Toolbar Improvements** *(Thanks to [@sky9639](https://github.com/sky9639) in [#290](https://github.com/yuan278501381/Tools3000/issues/290), [@zilin183](https://github.com/zilin183) in [#282](https://github.com/yuan278501381/Tools3000/issues/282), in-app reporter in [#283](https://github.com/yuan278501381/Tools3000/issues/283), and community feedback from Yostarcc, 月落孤鸿, and Jsir Hsu)*
   - **Tiered Fullscreen & Windowed Game Hotkey Support**: Under Smart Do Not Disturb mode, bordered windowed games now only suspend bare single keys while keeping all modifier-chord shortcuts active, and fullscreen games continue to allow modifier-chord capture/recording/pin shortcuts. Disabling `Auto-Bypass Fullscreen` for capture now genuinely exempts all 13 capture-family hotkeys (including bare `F1`/`F3`) in real time.
   - **Screen Recording Countdown Stall & Silent-Exit Fix (`#283`)**: Added COM/Media Foundation RAII initialization inside the isolated recording worker, tightened hardware/MFT probe timeouts (`6s` worker / `2.5s` per-MFT candidate), enforced direct software fallback (`libx264` / `libopenh264` / `mpeg4` / `libvpx-vp9`, including `libx264` fallback for H.265) to prevent double deadlocks, cleared countdown residue at zero, and ensured clear localized failure Toasts in both countdown and instant modes.
   - **Reliable Screenshot Clipboard Paste & Optional `CF_HDROP`**: Copying screenshots now defaults to pure standard image formats (`PNG` + `CF_BITMAP` + `CF_DIB` + `CF_DIBV5`) without attaching temporary `CF_HDROP` file drops (now an opt-in setting `Also Copy as Image File`), eliminating paste failures in chat apps and web editors; clipboard lock failures now surface honest retry Toasts instead of false success notifications.
   - **Zero Implicit Pin OCR on `Alt` Hover & On-Toolbar Instant Customization**: Disabling `Live Text Selection on Pins` now strictly blocks `Alt`-key hover/click from silently spawning the OCR worker or loading models; capture toolbars now support **middle-click any button to hide**, **middle-click drag grip to restore all**, and **right-click anywhere on the toolbar** for an instant customize menu (`Hide this button` / `Restore all` / `Customize toolbar...`).

4. **Upgrade-Safe File Search Index, UWP Full-Pinyin Search & Text Expander Built-In Functions** *(Thanks to [@Nelda-D](https://github.com/Nelda-D) in [#281](https://github.com/yuan278501381/Tools3000/issues/281), in-app reporter in [#285](https://github.com/yuan278501381/Tools3000/issues/285), and community feedback from Jsir Hsu)*
   - **Zero Unnecessary Full-Disk Re-Scan on App Upgrades**: Extended installer service graceful-stop wait from `1.5s` to `10s` (exiting immediately once stopped) so shutdown snapshots flush cleanly, raised incremental USN replay ceilings (`256 MiB` SSD / `512 MiB` HDD), and decoupled small startup USN catch-ups from full-database rewrites to eliminate post-upgrade disk I/O spikes.
   - **Windows Apps (UWP) Full Pinyin, Polyphone & Mixed-Syllable Search (`#281`)**: Added full-pinyin, polyphone, and mixed-syllable matching for UWP/Windows Store apps (e.g., typing `shizhong` matches「时钟」and `windows anquan` matches「Windows 安全中心」).
   - **Text Expander Atomic Date Parts & Built-In Functions (`#285`)**: Added 11 atomic date/time tokens (`{{year}}`, `{{year2}}`, `{{month}}`, `{{month_num}}`, `{{day}}`, `{{day_num}}`, `{{hour}}`, `{{minute}}`, `{{second}}`, `{{quarter}}`, `{{week}}` ISO-8601), custom format functions (`{{date:FORMAT}}`, `{{date±Nd:FORMAT}}`), and single-pass clipboard case transforms (`{{upper:clipboard}}`, `{{lower:clipboard}}`, `{{upper:clipboard_trim}}`, `{{lower:clipboard_trim}}`) with live editor preview and one-click insertion chips.

5. **To Do: Sticky Focus Fix, Standalone Quick Add Popup, Auto-Focus & Late-Night Reminder Input** *(Thanks to [@Toum1n](https://github.com/Toum1n) in [#279](https://github.com/yuan278501381/Tools3000/issues/279) & [#284](https://github.com/yuan278501381/Tools3000/issues/284), and in-app reporter in [#280](https://github.com/yuan278501381/Tools3000/issues/280))*
   - **Sticky Input Focus Eliminated (`#284`)**: Clicking tasks, smart views, lists, checkboxes, or empty list areas now cleanly returns root focus so `Delete`, `Ctrl+T`, `Ctrl+V`, and `F2` work reliably; pressing `Esc` inside an active text input now releases input focus first before closing drawers on the next press.
   - **Standalone Lightweight Quick Add Popup (`#279`)**: The **Quick Add Task** hotkey (`focusQuickAdd`) now launches a dedicated, centered microcrystal floating entry bar (`Enter` to save & dismiss, `Shift+Enter` for rapid batch entry, quick switches for target list / Due Today / Important / Open Full To Do) instead of pulling up the full window.
   - **Auto-Focus on Open & Direct Late-Night Reminder Editing (`#280`)**: Opening To Do now focuses the quick-add input automatically for immediate keyboard or voice typing; custom reminders now support direct `YYYY-MM-DD` / `HH:MM` keyboard entry (including compact `2230` and fullwidth `22：30`), lift the legacy `21:00` cap, and add `22:00` / `23:00` quick presets.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.2-Setup.exe` / `Tools3000-v1.7.2-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.2**（以已正式发布的 **v1.7.1** 为对比基线）。本次版本从底层架构统一重构了**全软件高分屏与 Windows 缩放自适应体系**，全面排查并根治了**全仓原生浮层关闭按钮未松手即关窗**问题，同时一次性闭环解决社区与 GitHub 集中反馈的游戏截图热键、录屏卡死、截图粘贴兼容性、贴图误触 OCR、更新后全盘重建索引、UWP 拼音全拼搜索、文本扩展器内置函数与待办清单极速录入体验等全部高优问题：

### 1. 架构级全栈统一高分屏 + Windows 缩放自适应与命令面板增强（感谢 [@studentluo](https://github.com/studentluo) [#289](https://github.com/yuan278501381/Tools3000/issues/289)）
- **统一「全局界面缩放比例」联动全软件 4 套渲染引擎**：在设置中心新增 **全局界面缩放比例**（`智能高分屏自适应` / `90%`～`150%`），并支持 `Ctrl+=` / `Ctrl+-` / `Ctrl+0` 随时步进缩放并实时广播刷新——全面贯通 **GPUI 全部 9 个窗口**（重点放大舒展 `Alt+Space` 命令面板搜索框与行高）、**Slint 剪贴板历史与悬停预览**、**WindowKit 窗口管理浮层**以及 **C++ Direct2D/Win32 全部悬浮 UI**（截图工具栏、贴图控制条、录屏条、划词翻译浮窗、按键回显、Toast、文件占用解锁窗与屏幕画笔工具栏）。
- **科学适配 Windows 缩放与系统辅助功能「文本大小」**：`智能高分屏自适应` 基于**有效逻辑工作区（物理分辨率 / Windows 缩放）+ 高 PPI 笔记本特征 + Windows 系统「文本大小 (`TextScaleFactor`)」** 综合裁决——2.5K@150% 笔记本自动给 `1.08x` 舒适增益，2K@100% / 4K@150% 自动 `1.12x`，4K@100% 自动 `1.18x`，而 **4K@200% 与 1080p 各档位保持 `1.00x` 严防过度放大**，且全窗强制执行显示器工作区安全钳位与整数像素 `>= 12px` 字号底线。
- **业务像素与 UI 像素物理隔离**：截图底图、选区尺寸坐标、放大镜采样网格与桌面 1:1 原图贴图严格锁死在物理像素，绝不受界面缩放干扰。

### 2. 全仓原生窗口「按下记录、松手触发」交互红线根治（感谢 [@0o-0](https://github.com/0o-0) [#206](https://github.com/yuan278501381/Tools3000/issues/206)）
- 全面审计全仓全部原生浮层与窗口，一次性根治 **划词翻译浮窗、截图主/副工具栏与子菜单、录屏悬浮控制条、美化工作室预览窗、贴图内嵌翻译条、文件占用解锁窗** 共 6 处按下左键未松开即关闭或执行按钮的问题（同时 100% 完整保留截图工具栏「鼠标悬停自动展开二级菜单」极速优化）；
- 现在点错关闭按钮时按住拖出按钮外松手即可反悔取消，同时彻底消除关闭瞬间 `WM_LBUTTONUP` 穿透误触底层软件的问题。

### 3. 游戏截图热键分级放行、录屏死锁根治、截图剪贴板兼容性与工具栏就地定制（感谢 [@sky9639](https://github.com/sky9639) [#290](https://github.com/yuan278501381/Tools3000/issues/290)、[@zilin183](https://github.com/zilin183) [#282](https://github.com/yuan278501381/Tools3000/issues/282)、应用内反馈 [#283](https://github.com/yuan278501381/Tools3000/issues/283) 及社区用户 Yostarcc、月落孤鸿、Jsir Hsu）
- **游戏窗口化 / 全屏截图热键不再误杀**：智能全屏免打扰模式下，**带边框窗口化游戏**（如魔兽世界等窗口模式）仅挂起裸单键，全部带修饰键组合热键保持可用；**真全屏游戏**同样放行带修饰键的截图/录屏/贴图族快捷键；关闭截图页「全屏应用自动避让」开关后，全套 13 项截图族热键（含裸 `F1` / `F3`）实时生效不再沦为假开关。
- **录屏倒数卡 1 秒 / 不倒数界面消失根治**：为隔离编码子进程补齐 COM/Media Foundation 初始化，将硬件/MFT 探测收紧为短超时熔断（子进程 6 秒 / 单 MFT 候选 2.5 秒），降级进程内直切软编（并补齐 H.265 降级 `libx264` 兜底）杜绝二次死锁；倒数结束实时清零并确保失败时无论是否倒数都弹出清晰的本地化错误提示。
- **截图粘贴不上修复与可选 `CF_HDROP` 开关**：截图复制默认采用纯净标准位图与 PNG 格式（不再默认混写临时 `CF_HDROP` 文件句柄导致部分聊天软件/浏览器走错文件附件分支），需要直接粘贴成文件到桌面/文件夹的用户可在「截图与标注 -> 保存与输出策略」中按需开启；剪贴板被外部软件锁定时改为诚实报错提示而非假成功 Toast。
- **贴图关闭自动 OCR 彻底零模型偷载 & 截图工具栏就地自定义**：关闭「贴图原位实况文本选字」后，按住 `Alt` 路过或点击贴图绝不再隐式拉起 OCR 进程加载数百 MB 模型；截图工具栏新增**中键点击任意按钮即刻隐藏**、**中键点击左侧拖拽柄一键恢复全部**与**右键工具栏弹出就地定制菜单**（隐藏此按钮 / 恢复全部 / 自定义工具栏...）。

### 4. 搜索索引升级防全盘重扫、Windows 应用全拼搜索与文本扩展器内置函数（感谢 [@Nelda-D](https://github.com/Nelda-D) [#281](https://github.com/yuan278501381/Tools3000/issues/281)、应用内反馈 [#285](https://github.com/yuan278501381/Tools3000/issues/285) 及社区用户 Jsir Hsu）
- **版本更新后免全盘重建索引**：安装包停服优雅等待窗口由 `1.5 秒` 放宽至 `10 秒`（停止即刻返回，确保停机快照与 USN 游标完整落盘），放宽增量 USN 回放上限（SSD `256 MiB` / HDD `512 MiB`）并解耦小幅增量追平与全库重写，彻底消除升级后硬盘狂读狂写。
- **「Windows 应用」支持拼音全拼、多音字与音节混合搜索**：修复系统内置 UWP 应用仅能简拼无法全拼搜索的问题（如输入 `shizhong` 秒出「时钟」、`windows anquan` 命中「Windows 安全中心」，同步支持常见多音字匹配）。
- **文本扩展器新增原子日期片段与内置格式函数**：新增 `{{year}}` / `{{year2}}` / `{{month}}` / `{{month_num}}` / `{{day}}` / `{{day_num}}` / `{{hour}}` / `{{minute}}` / `{{second}}` / `{{quarter}}` / ISO 周数 `{{week}}` 共 11 枚原子片段，支持自定义日期格式函数 `{{date:YYYY年MM月DD日}}` / `{{date+7d:YYYY/MM/DD}}` 与剪贴板大小写函数 `{{upper:clipboard}}` / `{{lower:clipboard}}`（单遍展开免疫递归注入），工作台同步提供分类芯片一键插入与实时展开预览。

### 5. 待办清单（To Do）：焦点粘滞根治、独立极速录入浮窗、自动聚焦与深夜提醒编辑（感谢 [@Toum1n](https://github.com/Toum1n) [#279](https://github.com/yuan278501381/Tools3000/issues/279) / [#284](https://github.com/yuan278501381/Tools3000/issues/284)、应用内反馈 [#280](https://github.com/yuan278501381/Tools3000/issues/280)）
- **彻底解决输入框焦点粘滞**：点击选中任务、左侧智能视图/清单、空白区或完成重命名后立即释放输入焦点归还主窗，使 `Delete`、`Ctrl+T`、`Ctrl+V`、`F2` 快捷键 100% 灵敏生效；输入框获焦态按第一下 `Esc` 仅退出输入态，不误关详情抽屉。
- **真正独立的「极速添加待办」悬浮录入框**：按下「极速添加一条待办」快捷键不再拉起完整待办主窗，改为在光标所在屏幕黄金高度居中弹出轻盈微晶单行录入浮窗——呼出即聚焦，`Enter` 原子写入并自动收起不打断工作流，`Shift+Enter` 支持灵感连续录入，底部一行直切换目标清单 / 今日截止 / 重要星标 / 打开完整待办。
- **呼出主窗自动聚焦 & 提醒时间自由输入解除 21:00 上限**：打开待办主窗默认自动聚焦顶部添加任务框（支持键盘盲打与语音直接录入）；自定义提醒弹窗支持直接键盘编辑 `YYYY-MM-DD` 与 `HH:MM`（兼容 `2230`、全角 `22：30`），彻底解除原 21:00 硬上限并补齐 `22:00` / `23:00` 加班常用胶囊。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.2-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.2-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.2-Setup.exe` | `de7165df7673311560e309f473fa6f851619a336700d9d626cd9a6fee16f350d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/de7165df7673311560e309f473fa6f851619a336700d9d626cd9a6fee16f350d) |
| `Tools3000-v1.7.2-win-x64-portable.zip` | `296039d3d1a6b4147d7fb427a1fd242ba0c6f486383626324730d9a375198b4e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/296039d3d1a6b4147d7fb427a1fd242ba0c6f486383626324730d9a375198b4e) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.2-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
