# Tools3000 v1.7.24 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.24** (compared against **v1.7.23**). This release introduces **GPU-Accelerated 4K HDR Screen Recording**, adds **Configurable Capture & Pin Toolbar Surface Styles (Crisp Solid Default + High-Luminance Frosted Glass)** with upgraded foreground contrast, fixes **External Pin Translation Bars** so small translated pins are never occluded, fixes **XYplorer 28.x Spacebar QuickLook**, slashes **Windows 10 OpenCV CPU OCR Memory Footprint & Retention**, and delivers a broad wave of workflow improvements across recording, pinning, clipboard history, OCR, mouse gestures, key remapping, and QuickLook (**`#536`**, **`#496`**, **`#549`**, **`#557`**, **`#559`–`#561`**, **`#563`**, **`#565`–`#568`**, **`#570`**, **`#571`**, **`#573`**, **`#577`**):

1. **4K HDR Screen Recording GPU Acceleration & Recording Workflow Upgrades (`#536`, @MohannedElfatih; `#565`)**
   - **Full-Speed GPU HDR Tone Mapping & Async Hardware Encoding (`#536`, @MohannedElfatih)**: Replaced CPU per-pixel tone mapping on 4K HDR displays with a lightweight on-demand Direct3D 11 GPU shader paired with an asynchronous 3-slot encoding pipeline and zero-latency NVENC/hardware encoding tuning — eliminating the 10–15 FPS CPU bottleneck on 4K HDR monitors while keeping cold-start overhead at zero.
   - **One-Click Session Studio Toggle on Recording Setup Bar (`#565`)**: Added a compact icon toggle directly on the pre-recording confirmation bar so you can decide per session whether to enter the Recording Studio after stopping (without modifying your global default or widening the active recording capsule).
   - **Auto-Copy Recorded Video File to Clipboard (`#565`)**: Added **Auto-Copy Video File to Clipboard** (`Settings -> Capture & Pin -> Recording`, off by default) to copy the finished MP4/GIF file immediately after direct recording or Studio export for one-step pasting into folders and chat apps.

2. **Crisp Solid Floating Toolbars by Default, Upgraded Anti-Muddy Frosted Glass & Contrast Overhaul**
   - **Configurable Toolbar & Pin Menu Surface (`Settings -> Capture & Pin -> Screenshot`)**: Capture, recording, scroll-capture toolbars, size capsules, and pin menus now default to a **100% opaque pure white / deep obsidian solid surface** for razor-sharp readability over dark code editors and busy windows (automatically matching warm paper when Warm Paper material is selected, and never affecting the main settings window's material).
   - **Upgraded High-Luminance Frosted Glass Option & Zero-Flash Dragging**: Users who prefer frosted floating toolbars can enable **Frosted Glass** in Screenshot settings to get wide-radius diffused blur with luminosity-corridor protection (preventing light glass from turning muddy gray over dark backgrounds or splitting sharply across light/dark window edges), plus zero-layer smooth dragging without frosted flicker.
   - **Sharper Icons & Accessible Accent Contrast**: Upgraded light-mode toolbar/menu icons to high-contrast ink with slightly fuller stroke weight and automatic WCAG contrast protection for selected accent labels across all accent colors.

3. **Pin Windows, OCR Workbench, Win10 OCR Memory Governance & Seamless Text Overlay (`#557`, `#559`, `#566`, `#571`, `#577`)**
   - **Slashed Windows 10 OpenCV CPU OCR Memory Footprint & Fast Reclamation (`#577`)**: Fixed high memory retention (~450 MB) after pinning large screenshots on Windows 10 systems falling back to OpenCV DNN CPU — auxiliary orientation/long-line models are now lazy-loaded on demand, OpenCV activation caches and heap memory are proactively released 2 seconds after recognition completes, automatic idle worker exit tightens from 5 minutes to 30 seconds (preserving user overrides and Win11 DirectML GPU zero-latency warm standby), and large pins (`> 2.0 MP`) now defer automatic background OCR until first hover or explicit text action.
   - **External Pin Translation Control Bar (`#571`)**: Moved the translated pin's language switcher / Original-Translated toggle bar outside the bottom edge of the pin window (smartly avoiding note captions, top toolbars, and screen edges) so small translated pins are never covered.
   - **Smarter Text Pin Drag-Out & Universal Right-Drag Export (`#557`)**: Dragging a text pin into File Explorer or the desktop now drops a clean UTF-8 `.txt` file, while dragging into chat apps, browsers, or text editors transfers plain text directly instead of sending an unwanted `.txt` attachment; all pin windows now also support dragging out directly with the right mouse button (short right-click still opens the context menu immediately).
   - **OCR Cross-Block Duplicate Removal, Row Selection Delete & Clearer Controls (`#559`, `#566`, `#571`)**: Automatically deduplicates overlapping characters split across adjacent detection boxes; clicking a line number in the OCR Workbench now selects the entire row for instant Backspace/Delete removal (or `Ctrl+Shift+K`); top-bar actions in Text view clearly adapt to **Translate Text** / **Pin as Text** without duplicate buttons; renamed the comparison button to **Workbench** and enabled dragging the seamless OCR overlay from capsule blank spaces and window edges.

4. **Clipboard History, Mouse Gestures, Key Remapping, QuickLook & Settings Reliability (`#496`, @whlvv; `#549`, `#560`, `#561`, `#563`, `#567`, `#568`, `#570`)**
   - **Conflict-Free Drag-to-Pin from Clipboard History (`#561`)**: Drag any image or text item straight onto your desktop to pin it via the hover Pin button drag, middle-button drag, or `Alt + Left-Drag` — preserving instant right-click menus with zero mouse-gesture conflict.
   - **Polite Clipboard Keyboard Handoff & Zero-Stuck Hover Preview (`#560`, `#567`)**: Clicking outside, switching apps, or typing in another window automatically yields keyboard navigation so `Enter`, arrow keys, and `Esc` never get hijacked; dragging an image out of Clipboard History reliably dismisses its hover preview window.
   - **Continuous Wheel & Rocker Combos in Mouse Gestures (`#570`)**: Holding the trigger button now lets you alternate seamlessly between wheel gestures and rocker clicks in a single continuous gesture without releasing the mouse button.
   - **Remapped Keys Now Flow Cleanly into Global Hotkeys (`#563`)**: Output keys produced by Keyboard Remapper now trigger global hotkeys (such as remapping `End -> PrtSc` and pressing `Win + End` for `Win + PrtSc`) with built-in loop protection.
   - **Multi-Page PDF/PPTX Page Flipping & XYplorer 28.x Spacebar QuickLook Fix (`#549`, `#573`)**: Side floating arrows now flip pages in multi-page PDF and presentation previews with compact previous/next file buttons in the bottom bar; fixed Spacebar QuickLook failing inside XYplorer 28.x by allowing cross-process `WM_COPYDATA` reply reentry, filtering stale hidden/unfocused caret handles, and expanding XYplorer container class detection with UIA fallback.
   - **Full Capture Preference Persistence, Modal Drag Guard & Clearer Data Directory Hints (`#496`, @whlvv; `#567`, `#568`)**: Persisted all 7 capture tool sub-preferences (including highlighter shape mode, eraser mode, and effect brush mode) across sessions, exposed every backend enum choice in Settings, prevented text drag-selection from accidentally closing modal dialogs, and clarified protected folder rules when migrating the data directory.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.24-Setup.exe` / `Tools3000-v1.7.24-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.24**（以已发布的 **v1.7.23** 为对比基线）。本次版本重点解决 **4K HDR 录屏帧率瓶颈**、重构 **截图标注与贴图浮层纯净高对比质感（默认极净实底 + 可选高明度防脏毛玻璃）**、修复 **小贴图底部翻译条压图**、**XYplorer 28.x 空格快速预览失灵** 与 **Windows 10 贴图 OCR 子进程内存暴涨滞留**，并集中交付了来自社区与用户反馈的十余项高频顺手改进（**`#536`**、**`#496`**、**`#549`**、**`#557`**、**`#559`–`#561`**、**`#563`**、**`#565`–`#568`**、**`#570`**、**`#571`**、**`#573`**、**`#577`**）：

### 1. 4K HDR 满帧 GPU 录屏加速与录屏工作流升级（`#536`，感谢 @MohannedElfatih；`#565`）
- **4K HDR 录屏由 CPU 瓶颈升级为 GPU 硬件满帧流水线（`#536`，感谢 @MohannedElfatih）**：新增按需加载的 Direct3D 11 GPU 色调映射着色器与 3 槽异步编码队列，配合 NVENC 低延迟硬件编码调优，根治 4K HDR 显示器录屏掉至 10–15 FPS 的性能瓶颈，同时保持程序冷启动零额外负载。
- **录屏准备确认条新增「本次进入演播室」单次开关（`#565`）**：在开始录屏前的确认工具栏上新增紧凑场记板图标开关，方便临时决定本次录完是否进入演播室剪辑（仅本次生效、不篡改全局默认配置，且绝不拉宽录制中的悬浮控制胶囊）。
- **录屏完成后自动复制视频文件到剪贴板（`#565`）**：在 `设置 -> 截图与贴图 -> 录屏` 新增「录屏完成自动复制视频文件到剪贴板」开关（默认关闭），开启后无论是直接停录还是演播室导出完成，都能直接 `Ctrl+V` 粘贴 MP4/GIF 文件到文件夹或聊天窗口。

### 2. 截图标注工具栏与贴图菜单质感重构：默认极净纯白实底、可选防脏高明度毛玻璃
- **浮层质感独立可配置（`设置 -> 截图与贴图 -> 截图 -> 选区捕捉与视觉辅助`）**：新增「工具栏与贴图菜单质感」选项（独立于主窗口外观，不改变设置界面的主题与材质）：
  - **纯净实底（默认）**：截图/录屏/长截图工具栏、尺寸胶囊、贴图悬浮条与贴图右键菜单默认采用 100% 不透明极净纯白 / 深曜石实底（主材质为「护眼暖纸」时自动跟随暖纸实底），压在纯黑代码编辑器或深色窗口上零发灰、零透底干扰，同时省去默认抓屏模糊开销；
  - **光学毛玻璃（可选）**：采用大半径深度柔焦与明暗亮度安全走廊重映射——即使浅色毛玻璃压在纯黑背景或横跨明暗窗口交界处，也依然保持洁净雪雾白且不再出现硬边竖线切裂；同步升级拖动工具栏全程零闪烁毛玻璃直绘。
- **全档位图标与强调字对比度提纯**：浅色图标提纯为高对比墨黑并适度增实笔画，贴图右键菜单图标与选中态强调字（如「始终置顶」）接入自动对比度保底，在任意主题色下都清晰锐利。

### 3. 贴图、OCR 工作台、Win10 OCR 内存治理与无痕识字体验打磨（`#557`, `#559`, `#566`, `#571`, `#577`）
- **根治 Windows 10 截图贴图后 OCR 子进程内存暴涨与久占不放（`#577`）**：面向 Win10 自动回退 OpenCV DNN CPU 后端的用户，按需懒加载方向分类与超长行识别模型以压低推理峰值，识别完成后 2 秒即主动释放 OpenCV 内部数百 MB 卷积特征图缓存并向系统归还堆内存，自动模式闲置退场由 5 分钟缩短至 30 秒（完整保留用户自定义常驻时长与 Win11 DirectML GPU 0ms 热启）；同时将贴图后台自动静默 OCR 门槛收紧至 `2.0 MP`，大尺寸贴图改为首次悬停或主动点选识字/翻译时按需启动。
- **已翻译贴图底部切语/对照条外置停靠，彻底 0 压图（`#571`）**：将翻译贴图的语种切换与「原图 / 译图 / 复制 / 重译」控制条移至贴图底边外侧独立悬浮（自动避让备注条、顶部工具栏与屏幕边界，支持跨缝无缝悬停不闪烁），小尺寸翻译贴图不再被遮挡下半截译文。
- **文本贴图双轨智能拖出 & 全类贴图右键拖出（`#557`）**：拖动文本类贴图到桌面或文件夹自动生成 UTF-8 `.txt` 文件，拖进微信、QQ、浏览器或编辑器则智能转为纯文本粘贴，告别误发 `.txt` 附件；同时支持按住右键拖动任意贴图快速拖出（短按右键仍即时弹出右键菜单）。
- **OCR 跨框重叠字去重、点击行号整行删行与交互提纯（`#559`, `#566`, `#571`）**：自动消除相邻检测框边界偶发的重复字符；在 OCR 工作台点击行号即可整行选中并按退格/`Delete`（或 `Ctrl+Shift+K`）快速删行；纯文本页顶栏主按钮自适应显示「翻译文本 / 贴为文本」并移除重复次级按钮；选字悬浮条与无痕浮窗的「对照」更名为更直白的「工作台」，无痕 OCR 浮窗顶部胶囊空白区与窗口四周窄边框带现支持直接拖动移动窗口。

### 4. 剪贴板、鼠标手势、键鼠映射、QuickLook 与设置持久化全面完善（`#496`，感谢 @whlvv；`#549`, `#560`, `#561`, `#563`, `#567`, `#568`, `#570`）
- **历史剪贴板零手势冲突拖出贴图（`#561`）**：新增三种无冲突拖出贴图方式——按住条目悬浮贴图按钮拖出、鼠标中键拖出或 `Alt + 左键` 拖出到桌面松手即贴图，完整保留右键零延迟弹菜单与鼠标手势兼容。
- **剪贴板键盘导航礼貌退让 & 拖图悬停预览防滞留（`#560`, `#567`）**：在窗外点击、切到其他软件或外部打字时自动退让释放 `Enter` / 方向键 / `Esc`，同时保留原生双击与拖放不抢焦；从剪贴板拖出图片时立即收起悬停预览大窗，杜绝预览滞留不消失。
- **鼠标手势同触发键滚轮与摇杆无缝连招（`#570`）**：按住触发键期间无需松手即可在滚轮手势与摇杆点击之间任意连续交替触发。
- **键鼠映射产物顺畅触发全局热键（`#563`）**：修复键位映射输出（如将 `End` 映射为 `PrtSc` 后按 `Win + End` 触发 `Win + PrtSc`）被热键层忽略的问题，并内置防死循环保护。
- **QuickLook 多页 PDF / PPTX 翻页 & 修复 XYplorer 28.x 空格无反应（`#549`, `#573`）**：预览多页 PDF 或演示文稿时，左右两侧大悬浮按钮直接用于上/下一页翻页，并在底部信息栏补齐紧凑的上/下一个文件切换按钮；彻底修复 XYplorer 28.20/28.60 中按空格无法呼出 QuickLook 的问题（解除跨进程 `WM_COPYDATA` 同步回传阻塞、过滤隐藏/非焦点控件残留 Caret 误判、扩展 XYplorer 列表容器识别并完善 UIA 回退）。
- **截图偏好全量持久化、弹窗防拖选误关与受保护目录说明补全（`#496`，感谢 @whlvv；`#567`, `#568`）**：修复荧光笔矩形高亮模式、橡皮擦、特效画笔等 7 类子偏好未跨会话记忆的问题，并全面补齐设置页所有后端档位（含窗口分屏触发模式等）；修复在设置弹窗内拖选文字滑出边框松手导致弹窗误关的问题；完善迁移数据目录遇到系统目录、程序安装目录或用户主目录时的多语种清晰说明。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.24-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.24-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.24-Setup.exe` | `2d308c06e6f5c3ebc0c39b89719a3075fda57bfd466e6d42a843ced73eb26b50` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2d308c06e6f5c3ebc0c39b89719a3075fda57bfd466e6d42a843ced73eb26b50) |
| `Tools3000-v1.7.24-win-x64-portable.zip` | `89511fcc1b66a569a3c736e7193e9d8e5f036a9085cce13c6b78269adb68ca11` | [VirusTotal 查验](https://www.virustotal.com/gui/file/89511fcc1b66a569a3c736e7193e9d8e5f036a9085cce13c6b78269adb68ca11) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.24-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.24-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
