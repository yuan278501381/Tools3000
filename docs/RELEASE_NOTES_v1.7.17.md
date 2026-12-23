# Tools3000 v1.7.17 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.17** (compared against **v1.7.16**). This release delivers a **Least-Privilege Medium-IL GPUI UI Architecture** restoring native drag-and-drop even in elevated mode, **One-Shot Region Workflows**, **Latency-Aware OCR GPU Auto-Demotion & Residency Controls**, **Custom Multi-Level Shortcut Directories**, **WPS Custom File Dialog Assistant**, **Directory Opus 13 & 360 Desktop QuickLook Preview**, **Super Panel SSOT & External Script Stdin Templates**, and comprehensive reliability and UI craft upgrades across Capture, Clipboard, Translation, and Settings:

1. **Least-Privilege Medium-IL GPUI Host & Native Drag-and-Drop Restoration**
   - **Native Drag-and-Drop Under Admin Mode**: When `Tools3000.exe` runs elevated, the pure-UI `Tools3000_GpuiHost.exe` now launches at standard **Medium IL** via the interactive shell token over a hardened Named Pipe channel with explicit foreground-window handoff—restoring full native OLE drag-and-drop across Search Quick Launch, To Do attachments, and Settings without UIPI blocks, plus a gentle duplicate-drop notice when an item is already pinned.

2. **One-Shot Region Workflows, Double-Click Copy While Annotating (`#449`), Spatial Gesture Capture (`#445`) & CAD Safe Capture (`#448`)**
   - **One-Shot Region Workflows**: Interactive region-capture workflows (such as Region OCR, Region Translate, or custom screen-region pipelines) now run immediately upon mouse release (or single-click window snap) without pausing on the capture toolbar or polluting the clipboard with an intermediate raw screenshot. Hold `Alt` on release whenever you want to stay on the toolbar to annotate first.
   - **Double-Click Copy & Exit While Annotating (`#449`)**: Drag-drawn annotation tools (rectangle, ellipse, line, arrow, brush, mosaic, etc.) now support double-clicking empty canvas areas or hollow shape interiors to copy and finish immediately—atomically removing any accidental first-click micro-stroke—while click-stamp tools (text, step counter, spotlight, magnifier) remain guarded. Configurable via `Settings -> Capture -> Double-click copies while annotating`.
   - **Gesture Spatial Bounds Capture (`#445`)**: Added two optional gesture builtin commands (`Screenshot from Gesture Bounds` and `Silent OCR & Copy from Gesture Bounds`) that capture the exact screen bounding box swept by your mouse gesture.
   - **Industrial CAD/3D Safe Capture & Unclean-Shutdown Diagnostics (`#448`)**: Automatically detects legacy industrial CAD/3D DCC windows (such as CAXA 2021) and downgrades window probing to geometry-only safe mode (bypassing invasive UIA/MSAA queries); added previous-session unclean-shutdown tail breadcrumbs (`crashes/last_unclean_tail.log`) and redacted local Windows Event Log WER `1000/1001` summaries to feedback diagnostics.

3. **OCR Cold-Start Speedup, Slow-GPU Auto-Demotion, Compute Backend & Worker Idle Residency (`#454`)**
   - **Fast Failover & Slow-GPU Auto-Demotion**: Tightened OCR cold-start timeout to `30s` with single-timeout CPU fallback and added latency-aware slow-DirectML GPU auto-demotion (cached in `OcrProbeCache`) so sluggish integrated/older GPUs automatically switch to fast CPU inference instead of stalling single-line recognition.
   - **Explicit Compute & Residency Controls**: Added **OCR Compute Backend** (`Auto / GPU / CPU`) and **OCR Worker Idle Lifetime** (`Auto`, `Session Resident` with soft memory trim, or custom `1–1440` minutes) under `Settings -> OCR & Translate`.

4. **Custom Multi-Level Shortcut Directories (`#452`, thanks `@qianginfo`) & WPS Custom File Dialog Assistant (`#446`)**
   - **Custom Shortcut Directories (`#452`)**: Added `Settings -> File Search -> Custom Shortcut Directories` supporting up to 32 custom directories (recursive up to 6 levels, max 2,048 `.lnk`/`.url` shortcuts), indexed offline with full Launcher-First priority and zero waking of the background MFT search service.
   - **WPS Office Custom File Dialog Assistant (`#446`)**: Decoupled File Dialog Assistant host discovery with a dedicated WPS Office custom open/save dialog adapter featuring 3-layer false-positive guards, bounded UIA navigation, quick folder ribbon, and inline search.

5. **Clipboard Fixed Anchor Protection (`#453`) & Optional Per-Category List Density (`#450`)**
   - **Strict Fixed-Position Isolation (`#453`)**: Physically separated `Fixed Position` (`fixedX/Y`) from `Remember Last Position` (`lastX/Y`); dragging the clipboard window in Fixed mode never overwrites your configured anchor coordinates.
   - **Optional Per-Category Density Memory (`#450`)**: Added an opt-in setting (`Settings -> Clipboard -> Remember list density per category`, off by default) so each tab (`All / Pinned / Text / Image / Files / Color`) can keep its own Comfortable/Standard/Compact density, paired with a non-blocking one-time inline micro-guide on first density switch and a one-click reset button in Settings.

6. **QuickLook Support for Directory Opus 13 & 360 Desktop Assistant (`#333`, thanks `@iverjun`)**
   - Added Space-bar quick preview adapters for **Directory Opus 13** (using official `dopusrt.exe /info <xml>,listsel` at Medium IL with UIA fallback) and **360 Desktop Assistant** (3-tier zero-clipboard selection detection), each individually toggleable under `Settings -> Modules -> QuickLook`.

7. **Super Panel SSOT & Script Stdin Templates (`#404`, thanks `@EyoungShieh1992`), Translate Channel Persistence (`#447`) & Settings Craft (`#451`, thanks `@LiangDongXing-cn`)**
   - **Super Panel SSOT & Workflow Scripting (`#404`)**: Deduplicated 6 redundant `preset.*` items from the Super Panel builtin catalog (converging to 16 canonical builtins with trigger-scene badges), prevented empty visibility sets from falling back to disabled workflows, enforced `enabled: false` hard filtering, enabled Base64/URL tools for all selected text, replaced fixed `Sleep(50)` with bounded foreground-window readiness checks (`220ms`), and added ready-to-run stdin templates for **PowerShell (UTF-8)**, **Python**, **Node.js**, and **AutoHotkey v2**.
   - **Translation Channel Persistence (`#447`)**: Unified backend `activeProfileId` as the single source of truth so switching translation providers persists reliably without bouncing back, and removed the conflicting legacy bottom 3-scene panel.
   - **Form Control Alignment & Quiet Precision Badges (`#451`)**: Standardized every Settings input, textarea, and button onto unified height and baseline primitives (enforced by a permanent static source-tree gate) and refined scene/status tags across Workflows and Settings into clean full-pill capsules while keeping physical keycaps and code badges crisp.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.17-Setup.exe` / `Tools3000-v1.7.17-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.17**（以已正式发布的 **v1.7.16** 为对比基线）。本次版本重点推出 **最小权限 Medium-IL 纯原生 UI 架构（彻底恢复管理员模式下全局原生拖拽）**、**框选类动作流松手一步直达**、**OCR 慢 GPU 自动降级与进程常驻控制**、**搜索自定义多级快捷方式目录**、**WPS 自定义文件对话框助手**、**Directory Opus 13 与 360 桌面助手空格预览**、**超级面板内置项单一事实源与 4 语言脚本模板**，并对截图、剪贴板、翻译与设置页控件体系进行了全面精修：

### 1. 最小权限 Medium-IL GPUI 宿主架构，彻底恢复全局原生拖放
- **管理员提权态 100% 恢复原生拖入体验**：当 `Tools3000.exe` 以管理员身份运行时，纯界面宿主 `Tools3000_GpuiHost.exe` 现自动通过交互 Shell 令牌降权至标准 **Medium IL** 运行，经受保护的命名管道与安全前台焦点交接协议与内核通信；从此无论搜索「快速启动」拖入快捷方式/目录、待办拖入附件还是设置页拖入备份包均原生显示 `+` 号并即拖即加，重复拖入时自动给出温和去重提示。

### 2. 框选动作流松手一步直达、标注态双击复制（`#449`）、手势包围盒截图（`#445`）与 CAD 安全护航（`#448`）
- **框选类动作流松手即执行**：通过快捷键或面板触发交互式框选动作流（如「框选 OCR -> 翻译 -> 写入剪贴板」）时，鼠标拉框松手（或单击吸附窗口）即直接启动后续识别/翻译/复制管线，不再停留在截图工具栏步骤，也不会用原始截图污染剪贴板；如需临时二次标注，松手时按住 `Alt` 键即可停留在工具栏微调。
- **截图标注中支持双击空白/空心区直接复制完成（`#449`）**：使用拖拽绘制类标注工具（矩形、椭圆、直线、箭头、画笔、马赛克等）时，双击空白区域或空心图形内部可直接复制并结束截图，同时原子撤回首次点击误产生的微痕；点击盖章类工具（文字、序号、聚光灯、放大镜）保持原位编辑防误触；可在 `设置 -> 截图与录屏 -> 标注工具激活时双击空白区直接复制完成` 随时开关。
- **鼠标手势空间包围盒截图（`#445`）**：新增 2 项可选内置命令——「手势框选区域截图」与「手势框选区域静默 OCR 并复制」，可直接以鼠标手势划过的最小包围盒作为截图/识字区域。
- **工业 CAD / 3D 软件安全截图与异常退出诊断（`#448`）**：自动识别 CAXA 2021 等传统工业 CAD / 3D 软件窗口并降级为纯几何安全探测模式（跳过易触发旧版视口崩溃的 UIA/MSAA 探针）；同步新增异常退出前尾部面包屑日志（`crashes/last_unclean_tail.log`）与只读脱敏版 Windows 事件日志 WER `1000/1001` 摘要，大幅提升疑难崩溃排障效率。

### 3. OCR 冷启加速、慢 GPU 自动降级、计算后端与工作进程驻留策略（`#454`）
- **告别数十秒卡顿与隐形慢卡陷阱**：将 OCR 冷启动超时收紧至 `30s` 且单次超时即安全回退 CPU；新增基于真实推理耗时的慢 DirectML GPU 自动降级探测并持久化至 `OcrProbeCache`，老旧核显/慢速显卡不再拖慢单行识字。
- **精细化后端与驻留配置**：`设置 -> 文本识别与翻译` 新增 **计算后端**（`自动 / GPU 加速 / 纯 CPU`）与 **OCR 工作进程空闲回收时长**（`自动`、`本次会话常驻` 搭配柔化内存修剪，或自定义 `1~1440` 分钟）。

### 4. 搜索自定义多级快捷方式目录（`#452`，感谢 `@qianginfo`）与 WPS 自定义文件对话框助手（`#446`）
- **自定义快捷方式目录索引（`#452`）**：`设置 -> 文件搜索` 新增「自定义快捷方式目录」管理卡片，支持最多 32 个目录、最大 6 层子目录递归与最多 2,048 个 `.lnk`/`.url` 快捷方式；离线索引零唤醒后台 MFT 服务，并享受与系统开始菜单同等的 Launcher-First 置顶优先权。
- **WPS Office 自定义文件对话框助手（`#446`）**：架构级解耦文件对话框宿主识别，原生适配 WPS Office 自定义打开/保存弹窗，内建三层防误判护栏、有界 UIA 导航、快捷路径条与内联检索。

### 5. 剪贴板固定坐标防覆写（`#453`）与可选按分类独立记忆列表密度（`#450`）
- **固定坐标与记住上次位置彻底解耦（`#453`）**：将 `固定位置`（`fixedX/Y`）与 `记住上次位置`（`lastX/Y`）物理隔离，固定模式下临时拖动窗口绝不再覆盖你在设置中保存的固定坐标。
- **可选按分类记忆各自列表密度（`#450`）**：`设置 -> 剪贴板历史` 新增「按分类独立记忆列表密度」开关（默认关闭保持全局统一）；开启后「全部 / 置顶 / 文本 / 图片 / 文件 / 颜色」6 大分类可各自记住舒适/标准/紧凑视图；首次在剪贴板中切换密度时顶部将展示一次非阻塞微引导条一键选择，设置页亦支持一键重置各分类密度。

### 6. QuickLook 空格快速预览新增 Directory Opus 13 与 360 桌面助手适配（`#333`，感谢 `@iverjun`）
- 新增 **Directory Opus 13**（经 Medium-IL 官方 `dopusrt.exe /info <xml>,listsel` 零干扰读取选中项并配 UIA 兜底）与 **360 桌面助手**（三层零剪贴板污染选中项探针）空格预览适配器，均可在 `设置 -> 功能模块 -> 空格快速预览 (QuickLook)` 中独立启停。

### 7. 超级面板单一事实源与脚本模板（`#404`，感谢 `@EyoungShieh1992`）、翻译渠道持久化（`#447`）与全站表单/胶囊精修（`#451`，感谢 `@LiangDongXing-cn`）
- **超级面板与动作流脚本升级（`#404`）**：清理超级面板内置目录中 6 项重复 `preset.*` 条目，统一收敛为 16 项纯净内置动作并标注 6 类触发场景；修复清空显示项后误回退显示已禁用动作流的问题；严格过滤 `enabled: false` 动作流；放开 Base64/URL 编解码覆盖任意选中文本；将固定 `Sleep(50)` 替换为 `220ms` 有界前台窗口就绪等待；动作流脚本编辑器内置 **PowerShell (UTF-8)**、**Python**、**Node.js** 与 **AHK v2** 四套开箱即用标准输入模板。
- **翻译渠道切换防回弹（`#447`）**：以 C++ 后端 `activeProfileId` 为唯一事实源统一持久化对齐，彻底解决切换翻译渠道后自动跳回原渠道的问题，并移除相互冲突的旧版底部三场景工作台。
- **全站表单基线统一与克制精雕胶囊体系（`#451`）**：将全站 130+ 处表单输入框、多行文本框与按钮统一收口至标准高宽与垂直居中原语，并在测试中落地永久静态源码门禁杜绝裸控件回退；同步将动作流卡片与全站设置页的触发场景/状态标签升级为圆润柔和的全胶囊样式，物理按键键帽与等宽代码徽章继续保持利落圆角矩形以便一眼区分。

---

## 升级方式

- **应用内一键升级（`v1.7.16` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.17-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.17-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.17-Setup.exe` | `c66c56beed411de0c4f008a8899698b40405964d375f2ef2eea5ee5d07809849` | [VirusTotal 查验](https://www.virustotal.com/gui/file/c66c56beed411de0c4f008a8899698b40405964d375f2ef2eea5ee5d07809849) |
| `Tools3000-v1.7.17-win-x64-portable.zip` | `82c1e36ed74407aef50fec8e23afa25448b5bf7a3699fefb71a8cbe4c02aa643` | [VirusTotal 查验](https://www.virustotal.com/gui/file/82c1e36ed74407aef50fec8e23afa25448b5bf7a3699fefb71a8cbe4c02aa643) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.17-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.17-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
