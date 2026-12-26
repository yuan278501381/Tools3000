# Tools3000 v1.7.23 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.23** (compared against **v1.7.22**). This release delivers our **12-Dimension Cross-System Compatibility Foundation**, fixes a critical ultra-small recording crash and recovery loop (**`#556`**, @xxf1113), refines **5-Tier Optical Surface Materials & Unified Native Frosted Glass**, adds **Re-Annotation Privacy & Base-Image Controls**, and resolves community reports **`#541`–`#547`** & **`#551`–`#555`**:

1. **Critical Stability Fix: Ultra-Small Recording Studio Crash & Crash-Loop Circuit Breaker (`#556`, @xxf1113)**
   - **Fixed `0xc0000374` Heap Corruption on Unaligned/Ultra-Flat Recordings**: Introduced a 64-byte row-aligned, 128-byte tail-padded `libswscale` pipeline (`SafeSwsScale`) across all recording, preview, thumbnail, and studio export paths, alongside boundary clamping for ultra-flat canvases (such as `394x64`), eliminating heap overruns on arbitrary non-16-aligned dimensions.
   - **Poison-Pill Recovery Circuit Breaker**: Recording studio crash recovery now tracks recovery attempts atomically before opening a recovered session. If the same session crashes twice consecutively during startup recovery, Tools3000 automatically quarantines the faulty session file while preserving your original raw MP4 recording untouched and notifies you via toast — preventing infinite startup crash loops.

2. **12-Dimension Compatibility Foundation: Cloud/Network Safety, Virtual Desktops, Color/HDR & Full Accessibility**
   - **Cloud Placeholder & Offline Network Drive Protection**: QuickLook, content search, file dialog jump, and clipboard history safely detect OneDrive/iCloud cloud-only placeholders and unreachable SMB/NAS mapped drives. Previewing cloud-only files never triggers unwanted background downloads, QuickLook displays clear `CLOUD` / `OFFLINE` status badges instead of mislabeling files as `DOCX`, offline shares fail fast without freezing the UI, and mapped drives remain accessible when running elevated.
   - **Seamless Multi-Virtual-Desktop Migration**: Summoning Search, Settings, Translator, QuickLook, To Do (main window, Quick Add, and due reminder toast), Tray Menu, OCR Result, or Clipboard History automatically moves reused windows to your active Windows Virtual Desktop.
   - **Live Wide-Gamut ICC & HDR Resync**: Switching monitor color profiles, toggling HDR/ACM, or moving windows across wide-gamut displays dynamically reloads color profiles and resyncs themes across all native windows, while screen capture feeds live HDR state back into the runtime capability engine.
   - **Full-Stack Accessibility (WCAG AAA High Contrast, Text Scaling & Reduced Motion)**: Native overlays (capture/pin toolbars, OCR result window, global toasts, paste queue bar, marquee overlay), GPUI windows, and Slint Clipboard History uniformly switch to opaque WCAG AAA high-contrast palettes under Windows High Contrast, cooperate with Windows **Text Size (`TextScaleFactor`)**, automatically reduce motion under system Reduced Motion or Remote Desktop (RDP) sessions (including search bar seasonal accents), and hot-sync immediately on `WM_SETTINGCHANGE`.

3. **Capture, Annotation, Translation & Feedback UX Improvements (`#551`–`#555`)**
   - **Per-Tool Fill Style Memory (`#551`, @AnLazyOtter)**: Fill mode and border/fill styling are now remembered independently per shape tool (**Number** defaults to solid fill; **Rectangle** and **Ellipse** default to outline) and never bleed across tools.
   - **Reliable Arrow-Key Selection Nudging After `Ctrl + Arrow` (`#554`)**: Shielded modal capture sessions from Spotlight / Double-Ctrl hook interference, added real-time modifier state healing against dropped `KEYUP` events, and enabled safe modal focus recovery so continuous arrow-key nudging never locks up.
   - **Translator Workbench Reverse Target Language & Clean Capture Tooltip (`#552`)**: When source language is set to Auto-Detect in the standalone Translator Workbench and input matches your primary target language, Tools3000 now automatically translates into your configured **Secondary Target Language** (with live reverse-translation badges on result cards); removed the outdated hover direction hint from the capture toolbar's Scrolling Capture button.
   - **Clipboard Popup Size Respect & Preset Protection (`#553`)**: Changing **Popup Width / Height** in Settings now immediately overrides stale per-pane widths across all placement modes; temporary manual resizing no longer overwrites your configured preset dimensions in `Fixed`, `Follow Cursor`, or `Center` modes (only `Remember Last Position` persists interactive resize automatically).
   - **Unified Capture-Translate Overlay Shortcuts & Feedback Image Lightbox (`#555`)**: The in-place capture translation overlay now inherits your Pin Window close gesture (double-click or middle-click close) and responds to your configured capture **Pin to Screen** shortcut (with live shortcut tooltips); clicking any attached screenshot in the Feedback dialog now opens an in-dialog Lightbox preview with multi-image navigation and `Esc`-first dismissal.

4. **Refined 5-Tier Optical Surface Materials, Unified Frosted Glass & Re-Annotation Privacy (`#544`)**
   - **Distinct Mica / Mica Alt / Frosted Acrylic Layering & Unified Native Glass**: Recalibrated translucent opacity layering for crisp, airy Frosted Acrylic and distinct Mica vs. Mica Alt depth; aligned all native floating toolbars (capture, modeless re-annotation, pin bars/menus, recording, scroll capture, collage) onto one real-blur frosted glass engine. On Windows 10, hardware-only material cards now display cleanly as disabled with a **Requires Win11** badge (`#544`).
   - **Re-Annotation Privacy Controls & Same-Base Clipboard Policy**: Added **Keep editable layers for annotated screenshots** (on by default) with one-click storage cleanup and automatic sidecar purge on clipboard deletion, plus configurable same-base re-annotation policy (**Append as new entry** or **Update existing entry in place**) and unified single-pass watermark export.

5. **Windows Server 2019 / Windows 10 Capture Reliability & Community Fixes (`#541`–`#547`)**
   - **Global Search OR-Operator Hang Fix & Configurable Default Scope (`#541`, `#546`)**: Fixed an infinite loop when typing `|` in Search; added a **Default Scope on Open** option while preserving on-demand search service startup.
   - **OCR Result Window Controls & 500% Image Zoom/Pan (`#545`)**: Added native minimize / maximize / close window controls and a frosted bottom zoom capsule supporting up to 500% cursor-centered zooming and drag panning.
   - **Clipboard Action Bar Polish (`#543`, @HenryTaoTao), Keystroke Stats Focus (`#542`) & Changelog Wrapping (`#547`, @AnLazyOtter)**: Moved static pin indicator to the metadata line with Delete safely separated on the far right; fixed Space accidentally toggling switches in Keystroke Stats; improved multi-contributor changelog title wrapping.
   - **Windows Server 2019 Popup Clipping & Smooth Windows 10 Toolbar Dragging**: Fixed bottom-right clipping of the capture "More Tools" popup on Windows Server 2019 and added static scene caching + lightweight direct-draw rendering for smooth toolbar dragging on Windows 10 and software GPUs.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.23-Setup.exe` / `Tools3000-v1.7.23-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.23**（以已发布的 **v1.7.22** 为对比基线）。本次版本全面落地 **12 维全域跨系统兼容性地基**，紧急根治极小区域录屏演播室堆损坏与恢复死循环崩溃（**`#556`**，感谢 @xxf1113），同步带来 **五档表面材质光学分层与全仓原生毛玻璃统一**、**原位再标注隐私开关与同底图策略**、**WinServer 2019 / Win10 截图兼容性能优化**，以及社区重点反馈修复 **`#541`–`#547`** 与 **`#551`–`#555`**：

### 1. P0 稳定性根治：极小/极扁区域录屏演播室崩溃与恢复死循环熔断（`#556`，感谢 @xxf1113）
- **彻底修复非 16 对齐/极小尺寸录屏触发的 `0xc0000374` 堆损坏崩溃**：在全仓所有录屏编码、缩略图探测、高分帧预览与演播室合成导出路径统一接入 64 字节行对齐 + 128 字节尾部安全垫 `SafeSwsScale`，同步加固极扁画布（如 `394x64`）下的圆角、阴影与标注边界钳制，根除任意奇葩分辨率下的堆越界。
- **演播室崩溃恢复「毒丸熔断器」**：自动恢复会话打开前同步原子记录恢复尝试次数；若同一会话连续 2 次在启动恢复期崩溃，下次启动将自动将该异常恢复文件隔离至 `studio_recovery/quarantine/` 并弹出温和提示，**100% 完整保留你的原始 MP4 录屏文件**，彻底杜绝因异常恢复文件导致主程序永久闪退打不开的死循环。

### 2. 12 维全域兼容性地基：云盘/网络盘防卡死、跨虚拟桌面跟手、广色域/HDR 热重载与全栈无障碍
- **云盘占位符防爆盘 & 离线网络盘零假死**：QuickLook 空格预览、文档内容检索、文件对话框快跳与历史剪贴板全面识别 OneDrive / iCloud 云端占位文件与断开的 SMB/NAS 映射网络盘——预览云端文件绝不静默触发大文件拉取，QuickLook 顶栏准确显示 `CLOUD` / `OFFLINE` 语义徽标（不再误显 `DOCX`）；离线网络盘限时快速熔断不卡界面；管理员模式下同样透明兼容映射网络盘。
- **多虚拟桌面无感跟手**：在多个 Windows 虚拟桌面间切换办公时，呼出搜索、设置中心、翻译工作台、QuickLook、待办主窗 / 快速添加 / 到点提醒浮卡、托盘菜单、OCR 对照窗与历史剪贴板，均自动平滑迁至当前虚拟桌面。
- **广色域 ICC 与 HDR 实时热同步**：热切换显示器色彩配置文件、开关 HDR/ACM 或拖窗跨屏时，全应用窗口自动重载屏幕色彩配置并即时刷新，截图引擎同步感知回填 HDR 活跃状态。
- **全栈系统无障碍（WCAG AAA 高对比度 / 系统文本缩放 / 减少动画热同步）**：系统开启高对比度时，GPUI 全窗、历史剪贴板、OCR 结果窗、全局提示 Toast、粘贴队列浮条、框选浮标与全家族截图/贴图工具栏统一自动切入纯实底高对比配色；历史剪贴板协同 Windows「文本大小 (`TextScaleFactor`)」缩放；系统或远程桌面（RDP）开启减少动画时全仓动效（含搜索栏节日点缀）自动降级为静态呈现，系统切换后无需重启即时热同步。

### 3. 截图、标注、翻译、剪贴板与反馈体验全面修复（`#551`–`#555`）
- **截图标注填充状态按图形工具独立记忆（`#551`，感谢 @AnLazyOtter）**：序号、矩形、椭圆等图形工具各自独立记忆与持久化填充开关与边框/填充样式（**序号默认实心填充**，**矩形与椭圆默认空心描边**），彻底杜绝序号开启填充后切回矩形连带变成实心块。
- **彻底修复截图按 `Ctrl + 方向键` 后方向键微调失灵（`#554`）**：模态截图期间全面屏蔽聚光灯与双击 Ctrl 全局钩子防止抢焦，引入基于实时硬件键态的修饰键防粘滞自愈与纯模态失焦自愈守卫，连续 `方向键 -> Ctrl+方向键 -> 方向键` 像素微调始终稳健可控。
- **独立翻译工作台「反向互译第二语言」生效 & 长截图悬停提示精简（`#552`）**：在独立翻译工作台源语为「自动检测」且输入内容与第一目标语言一致时，自动触发设置中配置的「反向互译第二语言」（如中文自动译为英语，并在顶部与译文卡片呈现清晰反向互译徽标）；同步删除截图主工具栏长截图按钮上已过期的「悬停可选 纵向 / 横向 / 全向」提示词。
- **历史剪贴板弹出宽高设置即时生效且不再被临时缩放篡改（`#553`）**：修复设置页修改「面板弹出宽度 / 高度」被历史栏位宽度吞掉的问题（如固定坐标 `650 x 590` 修改即生效）；明确位置策略语义——仅「记住上次位置」模式自动持久化拖拽后的宽高，「固定坐标 / 跟随光标 / 屏幕居中」下临时拖边缩放仅本次有效，下次呼出严格回归你在设置页设定的标准尺寸。
- **截图原位翻译浮层交互统一 & 反馈图片点击放大预览（`#555`）**：截图原位翻译结果浮层现自动继承「贴图」的关闭方式配置（支持双击关闭 / 中键关闭 / 默认右键关闭），并统一响应你在截图设置中自定义的「转为贴图」快捷键（按钮与悬停提示同步展示按键）；在设置 -> 反馈弹窗中点击任意已上传图片缩略图即可打开窗内大图预览（支持多图左右切换，按 `Esc` 优先关闭大图不误关表单）。

### 4. 五档表面材质光学分层重构、全仓毛玻璃统一与原位再标注隐私治理（`#544`）
- **磨砂亚克力真通透 + 全仓原生浮层毛玻璃像素级统一**：重校五档表面材质的光学阻光分层，大幅解放「磨砂亚克力」透视背后窗口的通透质感并拉开「云母轻透」与「深层云母」层次差；将非模态二次标注、贴图浮条/右键菜单/分组条/备注条、录屏悬浮条、长截图控制栏、拼图工具栏全部统一至同一真模糊毛玻璃引擎；Windows 10 下不支持硬件材质的选项自动置灰并清晰标注「需 Win11」（`#544`）。
- **已标注截图原位再标注隐私开关、删除联动与同底图策略**：新增「保留已标注截图的可编辑图层」开关（默认开启）与一键清理入口，在历史剪贴板删除/清空图片时（遵守置顶保留）自动物理抹除对应未打码原图与图层；新增同底图剪贴板策略（追加新记录 / 按底图原位更新）与单一水印导出管线。

### 5. WinServer 2019 / Win10 截图体验与社区重点问题修复（`#541`–`#547`）
- **全局搜索修复与默认范围（`#541`, `#546`）**：彻底根治输入 `|` 或运算符导致的搜索卡死；新增「呼出默认范围」设置（严守搜索服务按需启动）。
- **OCR 对照窗三连控与 500% 缩放平移（`#545`）**：补齐原生最小化 / 最大化 / 关闭按钮与底部微晶缩放胶囊，支持最高 500% 光标中心缩放与拖拽平移。
- **剪贴板按钮防误触排版（`#543`，感谢 @HenryTaoTao）、按键统计焦点修复（`#542`）与更新日志折行优化（`#547`，感谢 @AnLazyOtter）**：静置置顶标识归位元信息行并将删除按钮独立隔开置右；修复按键统计点击开关后空格误切；优化多人致谢标题自适应折行。
- **WinServer 2019 弹层截断与 Win10 拖动工具栏流畅度修复**：消除 WinServer 2019 下「更多工具」弹层右下角裁切；引入拖拽期静态场景缓存与轻量光学直绘，大幅提升 Win10 与软件/核显环境下拖动工具栏的流畅跟手度。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.23-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.23-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.23-Setup.exe` | `bdf59d4996e487ef68ab1bd952482aee0217161c8a65ab426199949f4c085b87` | [VirusTotal 查验](https://www.virustotal.com/gui/file/bdf59d4996e487ef68ab1bd952482aee0217161c8a65ab426199949f4c085b87) |
| `Tools3000-v1.7.23-win-x64-portable.zip` | `6a1d91fc9ab9a985dce92d65e0432e77f46ee7ad543c58ec249b052471a4500b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/6a1d91fc9ab9a985dce92d65e0432e77f46ee7ad543c58ec249b052471a4500b) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.23-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.23-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
