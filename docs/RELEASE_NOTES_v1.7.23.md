# Tools3000 v1.7.23 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.23** (compared against **v1.7.22**). This release completes our **12-Dimension Cross-System Compatibility Foundation** alongside **Optical Surface Material Refinements**, **Re-Annotation Privacy & Deduplication Controls**, **Windows Server 2019 & Windows 10 Capture Fixes**, and community fixes **`#541`–`#547`**:

1. **12-Dimension Compatibility Foundation: Cloud/Network Safety, Virtual Desktops, Color/HDR & Full Accessibility**
   - **Cloud Placeholder & Offline Network Drive Protection**: QuickLook, content search, file dialog jump, and clipboard history now safely detect OneDrive/iCloud cloud-only placeholders and unreachable SMB/NAS mapped drives. Previewing a cloud-only file no longer triggers unwanted background downloads, QuickLook displays clear `CLOUD` / `OFFLINE` status badges instead of mislabeling files as `DOCX`, offline network shares fail fast without freezing the UI, and mapped drives remain accessible even when running elevated.
   - **Seamless Multi-Virtual-Desktop Migration**: Summoning any Tools3000 window — including Search, Settings, Translator, QuickLook, To Do (main window, Quick Add, and due reminder toast), Tray Menu, OCR Result, and Clipboard History — now automatically moves reused windows to your active Windows Virtual Desktop instead of leaving them stranded on an older desktop.
   - **Live Wide-Gamut ICC & HDR Resync**: Switching monitor color profiles, toggling HDR/ACM, or dragging windows across wide-gamut displays now dynamically reloads monitor color profiles and resyncs themes across all native windows, while screen capture feeds live HDR state back into the runtime capability engine.
   - **Full-Stack Accessibility (WCAG AAA High Contrast, Text Scaling & Reduced Motion)**: Native overlays (capture/pin toolbars, OCR result window, global toasts, paste queue bar, marquee overlay), GPUI windows, and Slint Clipboard History now uniformly switch to opaque WCAG AAA high-contrast palettes when Windows High Contrast is enabled, cooperate with Windows **Text Size (`TextScaleFactor`)**, automatically reduce motion under system Reduced Motion or Remote Desktop (RDP) sessions (including search bar seasonal accents), and hot-sync immediately on `WM_SETTINGCHANGE` without restart.

2. **Refined 5-Tier Optical Surface Materials & Unified Native Frosted Glass (`#544`)**
   - **Distinct Mica / Mica Alt / Frosted Acrylic Layering**: Recalibrated translucent opacity layering so **Frosted Acrylic** genuinely lets background window light and color softly breathe through while preserving crisp text readability, and widened visual separation between **Mica** and **Mica Alt** with accurate preview swatches and live material mechanism descriptions.
   - **Unified Translucent Glass Across All Native Floating Bars**: Aligned modeless re-annotation toolbars, pin floating bars/context menus/group bars/note captions, recording indicators, scroll-capture control bars, and collage toolbars onto one shared real-blur frosted glass engine.
   - **Honest Windows 10 Material Presentation (`#544`)**: On Windows 10 systems where hardware Mica/Acrylic is unavailable, hardware-only material cards now display cleanly as disabled with a clear **Requires Win11** badge instead of acting like unresponsive buttons.

3. **Re-Annotation Privacy Controls, Clipboard Deletion Sync & Base-Image Policy**
   - **Opt-Out Switch & One-Click Cleanup**: Added **Keep editable layers for annotated screenshots** (on by default) and one-click storage cleanup under **Capture & Recording -> Capture**. Turning it off writes zero unredacted base images to disk; deleting or clearing items in Clipboard History (while respecting pinned items) automatically removes their paired sidecar base images and vector layers.
   - **Same-Base Re-Annotation Clipboard Policy & Single-Pass Watermark Export**: Added a configurable policy when re-annotating the same screenshot — default **Append as new entry**, or **Update existing entry in place** (preserving pin order, notes, and groups). Unified single-pass watermark application eliminates duplicate watermarks and ensures pinning directly from the editor keeps full editable layers.

4. **Windows Server 2019 / Windows 10 Capture Reliability & Community Fixes (`#541`–`#547`)**
   - **Global Search Hang Fix & Configurable Default Scope (`#541`, `#546`)**: Fixed an infinite loop triggered when typing the `|` OR operator in Search; added a **Default Scope on Open** option so you can open directly into all categories or your preferred frequent search mode while strictly preserving on-demand search service startup.
   - **OCR Result Window Controls & 500% Image Zoom/Pan (`#545`)**: Added native minimize / maximize / close window controls (with work-area-safe maximizing) plus a frosted bottom zoom capsule supporting up to 500% cursor-centered zooming and drag panning.
   - **Clipboard History Action Bar Polish (`#543`, @HenryTaoTao)**: Moved the static pinned indicator to the metadata line and reorganized the hover action bar with the destructive Delete button cleanly separated on the far right to prevent accidental clicks.
   - **Windows Server 2019 Popup Clipping & Smooth Windows 10 Toolbar Dragging**: Fixed bottom-right clipping of the capture "More Tools" popup on Windows Server 2019, and added static scene caching plus lightweight direct-draw rendering for smooth toolbar dragging on Windows 10 and software/integrated GPUs.
   - **Keystroke Stats Focus & Changelog Wrapping Fixes (`#542`, `#547`, @AnLazyOtter)**: Fixed pressing Space accidentally toggling switches after clicking in Keystroke Stats, and improved changelog contributor attribution wrapping for long or multi-contributor titles.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.23-Setup.exe` / `Tools3000-v1.7.23-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.23**（以已发布的 **v1.7.22** 为对比基线）。本次版本全面落地 **12 维全域跨系统兼容性地基**，并同步带来 **五档表面材质光学分层与全仓原生毛玻璃统一**、**已标注截图原位再标注隐私开关与同底图策略**、**WinServer 2019 / Win10 截图兼容性能根治** 以及社区重点反馈修复（`#541`–`#547`）：

### 1. 12 维全域兼容性地基：云盘/网络盘防卡死、跨虚拟桌面跟手、广色域/HDR 热重载与全栈无障碍
- **云盘占位符防爆盘 & 离线网络盘零假死**：QuickLook 空格预览、文档内容检索、文件对话框快跳与历史剪贴板全面识别 OneDrive / iCloud 云端占位文件与断开的 SMB/NAS 映射网络盘——预览云端未下载文件绝不静默触发大文件拉取，QuickLook 顶栏准确显示 `CLOUD` / `OFFLINE` 状态徽标与图标（彻底消除误显 `DOCX`）；离线网络盘限时快速熔断不卡 UI；管理员提权模式下也能透明访问映射网络盘。
- **多虚拟桌面无感跟手**：在多个 Windows 虚拟桌面间切换办公时，呼出搜索、设置中心、翻译工作台、QuickLook、待办主窗 / 快速添加 / 到点提醒浮卡、托盘菜单、OCR 识别对照窗与历史剪贴板，均自动平滑迁至当前所在虚拟桌面，彻底告别窗口遗落旧桌面或提醒卡看不见的困扰。
- **广色域 ICC 与 HDR 实时热同步**：热切换显示器色彩配置文件、开关 HDR/ACM 或拖窗跨屏时，全应用界面自动重载当前屏幕色彩配置并即时刷新，截图引擎同步感知并回填 HDR 活跃状态。
- **全栈系统无障碍（WCAG AAA 高对比度 / 系统文本缩放 / 减少动画热同步）**：系统开启高对比度时，GPUI 全窗、历史剪贴板、OCR 结果窗、全局提示 Toast、粘贴队列浮条、框选浮标及全家族截图/贴图工具栏统一自动切换为纯实底高对比配色；历史剪贴板全面协同 Windows「文本大小 (`TextScaleFactor`)」缩放；系统或远程桌面（RDP）开启减少动画时，全仓动效（含搜索栏节日点缀）自动降级为静态呈现，系统切换设置后无需重启即时热生效。

### 2. 五档表面材质光学分层重构与全仓原生毛玻璃视觉统一（`#544`）
- **磨砂亚克力真通透 + 云母层次拉开**：重校五档表面材质的光学阻光分层，大幅解放「磨砂亚克力」实时透视背后窗口的毛玻璃质感并守住清晰可读性，同时拉开「云母轻透」与「深层云母」的视觉层次差，配以诚实小样条与底层机制提示。
- **全仓原生浮层毛玻璃像素级统一**：将非模态二次标注工具栏以及贴图工具栏/右键菜单/分组条/备注条、录屏悬浮条、长截图控制栏、拼图工具栏全部纳入同一套真模糊毛玻璃引擎，消除不同场景工具栏观感割裂。
- **Windows 10 材质诚实提示（`#544`）**：在不支持硬件云母/亚克力的 Windows 10 系统下，对应材质卡片自动置灰并清晰标注「需 Win11」，避免点击无效的误解。

### 3. 已标注截图原位再标注隐私开关、删除联动与同底图策略
- **隐私可控 + 删除联动彻底抹除**：在 `截图与录屏 -> 截图` 新增「保留已标注截图的可编辑图层」开关（默认开启）及一键清理入口；关闭后不再落盘任何未打码原图；在历史剪贴板手动删除图片或清空历史时（严格尊重置顶保留），同步物理抹除对应的原图与矢量图层。
- **同底图再标注策略 + 单一水印管线**：新增同一底图反复编辑时的剪贴板策略（默认追加新记录，可选按底图原位更新以保留置顶、备注与分组不刷屏）；统一导出水印与直点贴图逻辑，根治双水印与贴图后无法二次编辑的问题。

### 4. WinServer 2019 / Win10 截图体验与社区重点问题修复（`#541`–`#547`）
- **全局搜索修复与默认范围设置（`#541`, `#546`）**：彻底根治输入 `|` 或运算符导致的搜索卡死问题；新增「呼出默认范围」设置，支持固定进入全部分类或指定常用搜索类别（严守搜索服务按需启动）。
- **OCR 识别对照窗全面升级（`#545`）**：补齐原生标题栏最小化 / 最大化 / 关闭三连控（支持工作区安全最大化），底部新增微晶图片缩放控制胶囊，支持最高 500% 光标中心缩放与拖拽平移。
- **剪贴板历史按钮防误触排版（`#543`，感谢 @HenryTaoTao）**：将静态置顶标识移至元信息行，重排卡片右上角悬停操作条并将删除按钮独立隔开置右，降低误删风险。
- **WinServer 2019 弹层截断与 Win10 拖动工具栏流畅度修复**：根治 WinServer 2019 下截图「更多工具」弹层右下角裁切；引入拖拽期静态场景缓存与轻量光学直绘，大幅提升 Win10 及核显/软件渲染下拖动工具栏的流畅跟手度。
- **细节修复（`#542`, `#547`，感谢 @AnLazyOtter）**：修复按键统计页鼠标点击开关后按空格键误触发切换的问题；优化更新日志多人或超长致谢名单的自适应折行排版。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.23-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.23-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
