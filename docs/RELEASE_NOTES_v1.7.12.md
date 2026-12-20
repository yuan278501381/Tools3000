# Tools3000 v1.7.12 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.12** (compared against **v1.7.11**). This release introduces a native Direct2D Collage Workbench, a categorized Quick Launch "Pinned Items" hub and file-type exclusion rules for File Search, dual-engine AI planning with a Task/Step Ledger for To Do, instant post-capture actions, in-app status tracking for login-free feedback, sharper 96 DPI (1080p @ 100%) CJK font rendering with ClearType subpixel antialiasing, Picasa Viewer slideshow & filmstrip refinements, and a community-contributed 2x2 Window Manager Grid upgrade:

1. **Screenshot, Native Collage Workbench & Capture Workflow Upgrades (`#348`, `#162`, `#370`, `#377`)**
   - **Native Direct2D Collage Workbench & Pin Merge**: Holding `Ctrl` during capture to collect multiple shots now opens a frosted-glass collage control bar and dedicated **Collage Workbench** supporting vertical, horizontal, and custom-grid layouts with gap/padding/background controls, direct drag-to-reorder, and one-click handoff into full annotation editing; desktop pins can also be merged directly into a collage.
   - **Instant Post-Capture Actions (`#348`, thanks `@chengzige7813`)**: Added optional post-drag immediate actions—**Pin Immediately on Release** and **Copy & Exit Immediately on Release**—so rapid capture workflows require zero extra clicks.
   - **Freehand Highlighter Fix, Filename Templates & Capture Quick Wins (`#162`, `#377`, thanks `@holt22003`)**: Fixed freehand highlighter/brush leaving a stray rectangular selection box after drawing; added configurable **Save Filename Templates** (`{prefix}`, `{date}`, `{time}`, `{w}x{h}`, `{note}`, etc.); refined scrolling capture first-step trigger, keyboard panning, and live watermark controls; aligned capture HUD text with system DPI scaling; unified shortcut conflict detection via a scoped `ShortcutScopeArbiter` so in-capture shortcuts (e.g. `F3`) no longer falsely collide with global hotkeys.
   - **Windows 11 Start Menu Capture Focus Fix (`#370`, thanks `@sky9639`)**: Pressing the screenshot hotkey while the Windows 11 Start Menu is open now reliably breaks above the elevated shell band so the capture overlay and selection frame appear immediately on the first try.

2. **File Search Quick Launch Hub, Exclusion Filters & Explorer Type-to-Search (`#342`, `#215`, `#181`, `#278`)**
   - **Categorized Pinned Items & Quick Launch Hub (`#342`, `#215`, thanks `@whlvv` & `@fenraoA`)**: Added a customizable **Pinned Items** section on the Search home view supporting local apps, `.lnk` shortcuts, folders, and URLs with custom trigger keywords, drag-and-drop external pinning, custom categories with drag-to-classify & custom ordering, and usage-frequency sorting—plus right-click "Pin to Quick Launch" directly from search results.
   - **Exclude Specific Files & Extensions (`#181`, thanks `@david830311`)**: Added file/extension exclusion rules (e.g. `*.tmp`, `*.log`, `*.pdb`, `Thumbs.db`) alongside 7 one-click noise preset chips inside `Search Settings -> Indexing & Exclusions`.
   - **Explorer Type-to-Search (`#278`)**: Typing directly inside a Windows File Explorer folder list can now instantly summon Tools3000 Search pre-scoped to that active folder.

3. **Clipboard History, Desktop Pins & Picasa Image Viewer Refinements**
   - **Flicker-Free Virtualized List & Dynamic Viewport Image Preview**: Rebuilt Clipboard History's list rendering around a flicker-free virtual slot pool so fast scrolling never flashes top rows; hovering over image items now dynamically sizes the preview window to the available monitor viewport instead of a cramped fixed box; opening images respects the Windows default image viewer first (falling back to Picasa Viewer only when no default is registered).
   - **Unified Pin & Clipboard Custom Notes**: Added inline custom notes for both Desktop Pins and Clipboard History items with automatic sync—saving a noted pin automatically uses its note as the filename.
   - **Picasa Image Viewer Polish**: Refined small-window-to-fullscreen slideshow transitions with exact client-center compensation and optical cross-dissolve (waiting for slow-decoding images before starting crossfade), balanced the bottom control bar symmetrically with the centered active filmstrip frame, and tightened hit-testing accuracy.

4. **To Do Dual-Engine AI Planning, Task/Step Ledger & Layout Upgrades (`#287`)**
   - **Dual-Engine AI & Task/Step Activity Ledger (`#287`, thanks `@7746351`)**: Added 0ms offline natural-language parsing alongside shared LLM task breakdown, plus a structured **Task & Step Ledger** designed for tracking progress, anomalies, blockers, and AI agent handoffs (including `t3k todo report` CLI reporting).
   - **Resizable Three-Pane Layout & Clean Scrollbars**: Added smooth draggable splitters on both left and right pane borders, carved a dedicated non-overlapping scrollbar gutter for the sidebar list, and removed the duplicate bottom import button.

5. **Window Manager, Cinema Zoom Markup, Edge Gestures & Translator Window Memory (`#371`, `#164`, `#359`)**
   - **Community PR: 2x2 Built-in Grid Layout (`#371`, thanks `@LiangDongXing-cn`)**: Upgraded the built-in `Grid` layout to a 2x2 four-quadrant grid with automatic migration from legacy 1x3 configurations, protected built-in layouts from accidental renaming, and automatically selected the first zone when switching layout previews.
   - **Cinema Zoom Quick Circle Annotation & Screen Annotator Link (`#164`, thanks `@twtytei`)**: While zoomed in with Mouse Cinema Zoom, hold `Alt + Left-Drag` to draw transient highlight circles directly on the magnified view, with seamless handoff to Screen Annotator.
   - **Edge Gestures & Translator/OCR Result Window Stability (`#359`, thanks `@whalev` & `@ShineLinQ`)**: Prevented edge gestures from inadvertently activating background fullscreen windows (`#359`); fixed Translator/OCR result window jumping when switching between Overlay / Side-by-Side / Text tabs and added optional cross-monitor DIP size persistence so your preferred window size is remembered.

6. **96 DPI Font Sharpness, ClearType Unlock & Login-Free Feedback Tracking (`#379`)**
   - **Crisp 1080p @ 100% Font Rendering (`#379`, thanks `@gxxc`)**: Automatically prioritizes native TrueType-hinted system CJK fonts (`Microsoft YaHei UI` / `Microsoft JhengHei UI`) on 96 DPI (`<= 105%` effective scale) displays while keeping `Noto Sans SC` on HiDPI screens, and switches Solid/Warm opaque window materials to `WindowBackgroundAppearance::Opaque` to unlock full DirectWrite ClearType 3x horizontal subpixel antialiasing without flicker on live material switching.
   - **In-App Tracking for Login-Free Feedback**: Added a **"My Feedback"** tab inside the Feedback dialog (backed by a zero-PII status endpoint) so users who submit login-free issues can track open/closed status, view maintainer replies directly inside Tools3000, and get notified via a subtle unread dot on the sidebar Feedback button.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.12-Setup.exe` / `Tools3000-v1.7.12-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.12**（以已正式发布的 **v1.7.11** 为对比基线）。本次版本带来原生 Direct2D 拼图工作台、搜索快捷启动台分类固定与文件类型排除、待办清单双引擎 AI 拆解与任务/步骤级记账本、免登录反馈应用内进度与作者回复追踪、96 DPI 低分屏中文字体锐度与 ClearType 次像素解锁、剪贴板防闪虚拟池与动态大视口预览、Picasa 看图器幻灯片与胶片底栏精调，以及来自社区贡献的窗口管理内置 2x2 四宫格升级：

### 1. 截屏、原生拼图工作台与标注工作流全面升级（`#348`、`#162`、`#370`、`#377`）
- **原生 Direct2D 拼图工作台与贴图合并拼图**：截图时按住 `Ctrl` 连续采集多张画面后，提供现代毛玻璃拼图控制条并可一键进入独立 **拼图工作台**，支持纵向、横向与自定义网格排布、间距/留白/背景色调节及拖拽换位，拼完可一键转入完整标注编辑或置顶贴图；多张桌面贴图亦支持直接合并进入拼图。
- **松手即时动作选项（`#348`，感谢 `@chengzige7813`）**：截图设置新增 **「截图松手后立即贴图」** 与 **「截图松手后立即复制并退出」** 开关，满足高频零多余点击的极速截图流。
- **自由路径荧光笔修正、文件命名模板与体验快赢（`#162`、`#377`，感谢 `@holt22003`）**：根治画笔/荧光笔手绘结束后偶现多余矩形框的异常；新增自定义 **截图/长截图/贴图另存为文件名模板**（支持日期、时间、宽高、自定义备注等变量）；优化长截图起滚响应、键盘微调与现场水印体验；统一全仓高分屏 DPI 缩放使截屏底部 HUD 字号与 `?` 帮助面板保持清晰一致；重构作用域快捷键冲突仲裁矩阵（`ShortcutScopeArbiter`），解决截屏内局部动作快捷键（如 `F3`）被误判与全局快捷键冲突的问题。
- **修复 Win11 开始菜单展开态按快捷键截屏无选区框（`#370`，感谢 `@sky9639`）**：鼠标位于 Windows 11 开始菜单内按下截图快捷键时，底层主动突破系统高优先级壳层带并可靠接管前台焦点，首次按键即可直接拉起截图选区，不再需要先按 `Esc` 重试。

### 2. 文件搜索快捷启动台、排除文件类型与资源管理器直搜（`#342`、`#215`、`#181`、`#278`）
- **快捷启动台「常用固定项」与自定义分类排序（`#342`、`#215`，感谢 `@whlvv`、`@fenraoA`）**：搜索空输入页新增 **「常用固定项」** 区域，与常用搜索/最近历史并列且支持自由拖动调序；支持固定本地应用、`.lnk` 快捷方式、目录与网址，支持从外部直接拖入、搜索结果右键一键固定、设置专属唤醒关键词，并支持用户自由创建自定义分类、拖拽归类、分类排序与按使用频次智能置前。
- **排除指定文件与扩展名（`#181`，感谢 `@david830311`）**：在 `搜索设置 -> 索引与排除` 新增 **「排除指定文件与扩展名」** 规则栏（支持通配符与扩展名，如 `*.tmp`、`*.log`、`*.pdb`、`Thumbs.db`），并附带 7 枚常用开发/系统噪音一键预设胶囊。
- **资源管理器内直接打字直唤当前目录搜索（`#278`）**：在 Windows 资源管理器文件列表中直接键入字符时，可按需一键直唤 Tools3000 搜索并自动限定在当前所在文件夹路径内实时筛选。

### 3. 剪贴板历史、桌面贴图与 Picasa 图片查看器体验飞跃
- **剪贴板历史彻底防闪动与动态视口超大原图预览**：底层切换至无闪动虚拟插槽池（路线 B），彻底根治列表快速上下滚动时顶部条目闪烁；悬停预览图片时改为按当前屏幕剩余视口空间动态计算最大清晰尺寸，彻底告别小窗看不清细节；双击/外部打开图片优先尊重 Windows 系统默认看图程序，仅在无默认关联时回退 Picasa 看图器。
- **桌面贴图与剪贴板统一自定义备注**：支持为贴图与剪贴板条目编写自定义备注并保持双向联动，保存带备注的贴图时自动按备注内容生成文件名。
- **Picasa 看图器幻灯片过渡与胶片底栏精调**：优化小窗口直接切入全屏幻灯片时的中心坐标补偿与 `1.05s` 双场景光学叠化（慢解码大图就绪后再启动叠化，避免吞掉动画时间）；对称校准底部左右控制键宽度、当前选中相框与中央播放键的居中层级及悬停命中精度。

### 4. 待办清单双引擎 AI 规划、任务/步骤记账本与三栏布局增强（`#287`）
- **离线 NLP + 大模型双引擎与 AI 协同记账本（`#287`，感谢 `@7746351`）**：支持 0ms 离线自然语言快速建任务与共享大模型智能拆解规划；新增面向任务级与步骤级的 **来龙去脉/进度/异常待定记账本**，便于记录执行轨迹与后续接轨 AI Agent 异步汇报（同步提供 `t3k todo report` 命令行汇报接口）。
- **双分割线自由拉伸与防遮挡滚动条走廊**：待办窗口左侧清单栏与右侧详情栏边界均支持鼠标自由拖拽调整宽度并自动记忆；为左侧长列表预留独立滚动条安全走廊彻底避免遮挡右侧计数徽章，并移除与顶栏重复的底部导入按钮。

### 5. 窗口管理社区 PR、演示放大画圈、边缘手势与翻译结果窗锁位（`#371`、`#164`、`#359`）
- **窗口管理内置 Grid 升级为 2x2 四宫格（PR `#371`，感谢社区贡献者 `@LiangDongXing-cn`）**：内置 `Grid` 布局升级为更实用的 2x2 四宫格并自动兼容迁移旧版 1x3 配置；禁止对内置布局误重命名；切换布局方案时预览区自动默认选中第一块区域。
- **鼠标演示电影放大支持 `Alt+左键` 瞬态画圈标记（`#164`，感谢 `@twtytei`）**：在电影级放大镜演示状态下，直接按住 `Alt + 鼠标左键` 即可在放大画面上顺滑画圈标注重点，并与屏幕画图无缝协同。
- **边缘手势防抢焦与翻译/OCR 结果窗体验修复（`#359`，感谢 `@whalev`、`@ShineLinQ`）**：修复触发边缘手势时误激活背后全屏窗口的问题（`#359`）；修复翻译/OCR 结果窗在「原位」「对照」「文本」三个标签间切换时窗口漂移或尺寸跳变的问题，并新增 **记忆翻译/OCR 结果窗自定义尺寸** 选项（支持跨不同 DPI 显示器按逻辑尺寸精准还原）。

### 6. 96 DPI 低分屏字体锐度修复与免登录反馈应用内追踪（`#379`）
- **96 DPI（1080p @ 100%）中文字体清晰度与 ClearType 3x 次像素解锁（`#379`，感谢 `@gxxc`）**：在 1080p @ 100% 等效缩放 `<= 105%` 的低分屏上自动切换优先使用内置微软 TrueType 栅格微调（Hinting）的系统字体（`Microsoft YaHei UI` / `Microsoft JhengHei UI`），高分屏继续保持饱满现代的 `Noto Sans SC` 视觉质感；同时为「纯净瓷纸」「护眼暖纸」两档不透明实底材质启用 GPUI `WindowBackgroundAppearance::Opaque` 窗口外观，彻底解锁 DirectWrite ClearType 水平次像素抗锯齿，并在「实底 <-> 半透材质」实时切换时保持零闪烁平滑过渡。
- **免登录一键直提应用内进度追踪与作者回复回显**：在 `问题反馈` 弹窗新增 **「我的反馈」** 页签，免登录直提后本地自动记录工单编号并通过零隐私采集边缘网关同步最新状态（处理中 / 已解决关闭）与作者最新回复摘要；有新动态时侧边栏「反馈」按钮将亮起克制的未读提示小圆点，无需注册 GitHub 账号也能完整闭环沟通。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.12-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.12-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
