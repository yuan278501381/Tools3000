# Tools3000 v1.7.12 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.12** (compared against **v1.7.11**). This release introduces non-modal in-place Desktop Pin re-annotation, an upgraded 4-mode Scrolling & 2D Omnidirectional Capture engine, 8-zone multi-monitor Screen Hot Corners & Edges, a native Direct2D Collage Workbench, per-engine concurrent Multi-Engine Translator Workbench, Two-Stage Lazy Search Service Activation with a categorized Quick Launch hub and file-type exclusion rules, dual-engine AI planning with a Task/Step Ledger for To Do, instant post-capture actions, in-app status tracking for login-free feedback, sharper 96 DPI (1080p @ 100%) CJK font rendering with ClearType subpixel antialiasing, Picasa Viewer slideshow & filmstrip refinements, and a community-contributed 2x2 Window Manager Grid upgrade:

1. **Screenshot, In-Place Pin Re-Annotation, 4-Mode Scrolling Capture & Native Collage Workbench (`#155`, `#383`, `#348`, `#162`, `#370`, `#377`)**
   - **Modeless Pin Re-Annotation Reusing Full F1 Toolbar, Modern Note Dialog & Below-Pin Caption (`#155`, thanks `@KittyBug`)**: Re-annotating a Desktop Pin now reuses the complete F1 Capture annotation toolbar, style popovers, font picker, and `MarkupEngine` on a transparent per-pixel-alpha canvas with zero screen dim and zero desktop freeze—clicking outside the pin passes straight through to other windows freely, and `Alt + Left-Drag` pans the pin live. Redesigned the pin note editor with a Direct2D frosted-glass dialog (keycap hints, clear button, confirm pill, zero bar overlap, instant focus) and moved active pin notes into a dedicated frosted caption capsule cleanly anchored below the pin.
   - **4-Mode Scrolling & 2D Omnidirectional Capture Engine (`#383`, thanks `@DarkDance007`)**: Fixed manual scrolling capture producing zero frames when auto-scroll was disabled; decoupled horizontal scrolling capture from the `Ctrl` collage modifier (`Alt + Click` for horizontal, `Shift + Click` for 2D omnidirectional, or pick directly from the toolbar hover menu); rebuilt the 2D pan-stitching engine to ignore sticky headers, floating buttons, and cursor overlays with automatic re-anchor recovery.
   - **Native Direct2D Collage Workbench & 120FPS Smooth Dragging**: Holding `Ctrl` during capture opens a frosted-glass collage bar and dedicated **Collage Workbench** supporting vertical, horizontal, and custom-grid layouts with 120FPS direct-canvas card dragging, 8px magnetic alignment guides, gap/padding/background controls, and one-click handoff into full annotation editing; desktop pins can also be merged directly into a collage.
   - **Instant Post-Capture Actions & Capture Stability (`#348`, `#370`, `#162`, `#377`, thanks `@chengzige7813`, `@sky9639`, `@holt22003`)**: Added optional post-drag immediate actions (**Pin Immediately** and **Copy & Exit Immediately**); fixed Windows 11 Start Menu focus blocking the capture overlay (`#370`) and hardened `F1` region-drag state recovery; eliminated the stray rectangular box after freehand highlighter/brush strokes; added configurable **Save Filename Templates**; aligned capture HUD text with system DPI scaling; unified shortcut conflict detection via a scoped `ShortcutScopeArbiter` so in-capture shortcuts (e.g. `F3`) no longer falsely collide with global hotkeys.

2. **File Search Quick Launch Hub, Two-Stage Lazy Service, Exclusion Filters & Explorer Type-to-Search (`#342`, `#215`, `#181`, `#278`)**
   - **Two-Stage Lazy Search Service Activation**: When Search is set to the **Quick Launch** home view or both Files & Folders search categories are turned off, opening Search responds in 0ms without launching `Tools3000_Service.exe` in the background. The indexing service starts strictly on demand when you switch to a file tab, enter explicit file syntax (`ext:`, `content:`, `folder:`, etc.), or click the clickable **"File index standby · Start on demand"** pill in the footer.
   - **Categorized Pinned Items, Elevated Drag-and-Drop & Polished Modals (`#342`, `#215`, thanks `@whlvv` & `@fenraoA`)**: Added a customizable **Pinned Items** section on the Search home view supporting local apps, `.lnk` shortcuts, folders, and URLs with custom trigger keywords, UIPI-safe drag-and-drop pinning even when running elevated (with live drop-zone highlight), custom categories with drag-to-classify & custom ordering, frequency sorting, right-click "Pin to Quick Launch" from results, and redesigned Add Item / New Category dialogs.
   - **Exclude Specific Files & Extensions (`#181`, thanks `@david830311`)**: Added file/extension exclusion rules (e.g. `*.tmp`, `*.log`, `*.pdb`, `Thumbs.db`) alongside 7 one-click noise preset chips inside `Search Settings -> Indexing & Exclusions`.
   - **Explorer Type-to-Search (Opt-in, Off by Default) (`#278`)**: Preserves Windows File Explorer's native first-letter jump-to-file behavior out of the box (while hotkey-invoked Search still auto-scopes to the active Explorer folder). Users who prefer Listary-style typing directly inside a folder list can opt in anytime via `Search Settings -> Resource Manager Direct Type-to-Search`.

3. **8-Zone Multi-Monitor Hot Corners & Edges & Concurrent Multi-Engine Translator (`#359`, `#360`, `#382`, `#385`)**
   - **8-Zone Hot Corners & Edges with Focus-Safe Rim (`#359`, `#360`, thanks `@whalev`)**: Expanded Hot Corners into 4 corners + 4 screen edges supporting 6 interaction triggers (Dwell, Left/Right/Middle Click, Wheel Up/Down), per-monitor tri-state configuration (Inherit / Override / Disable), and a focus-safe luminous rim strip that never activates underlying fullscreen windows or steals focus from foreground apps.
   - **Independent Translator Workbench Reliability & Concurrent Results (`#382`, `#385`, thanks `@17351590701` & `@xfmujie`)**: Fixed custom and configured translation engines resetting back to the default 3 engines (Index / Edge / Google) when editing text or triggering translation; upgraded multi-engine translation to independent per-engine concurrent streaming so fast engines render immediately without waiting for slow ones, with per-card one-click retry.
   - **Translator/OCR Result Window Geometry Memory (thanks `@ShineLinQ`)**: Fixed result window jumping when switching between Overlay / Side-by-Side / Text tabs and added optional cross-monitor DIP size persistence.

4. **Clipboard History, Desktop Pins & Picasa Image Viewer Refinements**
   - **Flicker-Free Virtualized List, Instant `F2` Note & Dynamic Viewport Image Preview**: Rebuilt Clipboard History around a flicker-free virtual slot pool so fast scrolling never flashes top rows; pressing `F2` right after `Alt+V` now opens the custom note editor with zero delay; hovering over image items dynamically sizes the preview to the available monitor viewport; opening images respects the Windows default image viewer first (falling back to Picasa Viewer only when no default is registered).
   - **Unified Pin & Clipboard Custom Notes**: Added inline custom notes for both Desktop Pins and Clipboard History items with automatic sync—saving a noted pin automatically uses its note as the filename.
   - **Picasa Image Viewer Polish**: Refined small-window-to-fullscreen slideshow transitions with exact client-center compensation and optical cross-dissolve, balanced the bottom control bar symmetrically with the centered active filmstrip frame, and tightened hit-testing accuracy.

5. **To Do Dual-Engine AI Planning, Task/Step Ledger & Layout Upgrades (`#287`)**
   - **Dual-Engine AI & Task/Step Activity Ledger (`#287`, thanks `@7746351`)**: Added 0ms offline natural-language parsing alongside shared LLM task breakdown, plus a structured **Task & Step Ledger** for tracking progress, anomalies, blockers, and AI agent handoffs (`t3k todo report`).
   - **Resizable Three-Pane Layout, Scrollable Detail Pane & Contextual Group Creation**: Added smooth draggable splitters on both left and right pane borders, added a dedicated vertical scrollbar to the right detail pane, fixed import-panel clipping, made "New Group" insert directly below the selected sidebar item instead of jumping to the top, carved a non-overlapping left scrollbar gutter, and removed the duplicate bottom import button.

6. **Window Manager PR, Cinema Zoom Markup, 96 DPI Font Sharpness & Login-Free Feedback Tracking (`#371`, `#164`, `#379`)**
   - **Community PR: 2x2 Built-in Grid Layout (`#371`, thanks `@LiangDongXing-cn`)**: Upgraded the built-in `Grid` layout to a 2x2 four-quadrant grid with automatic migration from legacy 1x3 configurations, protected built-in layouts from accidental renaming, and automatically selected the first zone when switching layout previews.
   - **Cinema Zoom Quick Circle Annotation & Screen Annotator Link (`#164`, thanks `@twtytei`)**: While zoomed in with Mouse Cinema Zoom, hold `Alt + Left-Drag` to draw transient highlight circles directly on the magnified view, with seamless handoff to Screen Annotator.
   - **Crisp 1080p @ 100% Font Rendering (`#379`, thanks `@gxxc`)**: Automatically prioritizes native TrueType-hinted system CJK fonts (`Microsoft YaHei UI` / `Microsoft JhengHei UI`) on 96 DPI (`<= 105%` effective scale) displays while keeping `Noto Sans SC` on HiDPI screens, and switches Solid/Warm opaque materials to `WindowBackgroundAppearance::Opaque` to unlock full DirectWrite ClearType 3x horizontal subpixel antialiasing without flicker.
   - **In-App Tracking for Login-Free Feedback**: Added a **"My Feedback"** tab inside the Feedback dialog (backed by a zero-PII status endpoint) so login-free users can track issue status, view maintainer replies directly inside Tools3000, and receive a subtle unread indicator dot on the sidebar Feedback button.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.12-Setup.exe` / `Tools3000-v1.7.12-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.12**（以已正式发布的 **v1.7.11** 为对比基线）。本次版本带来贴图原地非模态二次标注、长截图全 4 模式与 2D 全向拼接引擎、8 热区多屏屏幕触发角与贴边、原生 Direct2D 拼图工作台、独立翻译工作台逐引擎并发快显、搜索服务「两级惰性唤醒」与快捷启动台分类固定、待办双引擎 AI 协同与任务/步骤级记账本、免登录反馈应用内追踪与未读提示、96 DPI 低分屏中文字体锐度与 ClearType 次像素解锁、剪贴板防闪虚拟池与动态大视口预览、Picasa 看图器精调，以及社区贡献的窗口管理内置 2x2 四宫格升级：

### 1. 截屏、贴图原地二次标注、全 4 模式长截图与原生拼图工作台（`#155`、`#383`、`#348`、`#162`、`#370`、`#377`）
- **贴图非模态二次标注复用完整 F1 工具栏、现代微晶备注弹窗与正下方字幕胶囊（`#155`，感谢 `@KittyBug`）**：桌面贴图进入二次标注时直接 100% 复用 F1 截屏全套标注工具栏、样式微面板、字体选择与 `MarkupEngine`，底层采用逐像素透明分层画布、零全屏暗幕且不冻结桌面——鼠标点击外部区域可原生穿透照常操作其他任意窗口，按住 `Alt + 左键` 可随时拖移贴图；贴图备注输入弹窗重塑为 Direct2D 现代微晶玻璃风格（圆角焦点凹槽、键帽提示、一键清空与主色确认胶囊，打开时自动藏浮条零遮挡并即时获焦打字），已保存的备注优雅移至贴图正下方独立微晶字幕条展示，不再撑宽顶部工具栏。
- **长截图全 4 模式修复与 2D 全向拼接引擎重写（`#383`，感谢 `@DarkDance007`）**：根治关闭自动起滚后手动长截图 0 帧的缺陷；解除横向长截图与拼图 `Ctrl` 键的冲突（支持 `Alt + 点击` 横向长截图、`Shift + 点击` 2D 全向截图，并可在工具栏长截图按钮悬停下拉直选全部模式）；重写 2D 全向拼接引擎，原生免疫固定吸顶栏、悬浮按钮与鼠标光标干扰，大幅滚动丢帧后自动重锚续接。
- **原生 Direct2D 拼图工作台与 120FPS 丝滑磁吸拖拽**：截图时按住 `Ctrl` 连续采集多张画面后，提供现代毛玻璃拼图控制条并可一键进入独立 **拼图工作台**，支持纵向、横向与自定义网格排布、120FPS 直通画布拖拽卡片与 8px 磁吸对齐参考线、间距/留白/背景色调节及一键转入完整标注编辑或置顶贴图；多张桌面贴图亦支持直接合并进入拼图。
- **松手即时动作、开始菜单破带与截屏稳定性全面加固（`#348`、`#370`、`#162`、`#377`，感谢 `@chengzige7813`、`@sky9639`、`@holt22003`）**：截图设置新增 **「截图松手后立即贴图」** 与 **「截图松手后立即复制并退出」** 开关；修复 Windows 11 开始菜单展开态按快捷键截屏无选区框（`#370`）并加固 `F1` 连续呼出时鼠标拉选区状态机；根治画笔/荧光笔手绘结束后偶现多余矩形框的异常；新增自定义 **截图/长截图/贴图另存为文件名模板**；统一全仓高分屏 DPI 缩放使截屏底部 HUD 字号与 `?` 帮助面板保持清晰一致；重构作用域快捷键冲突仲裁矩阵（`ShortcutScopeArbiter`），解决截屏内局部动作快捷键（如 `F3`）被误判与全局快捷键冲突的问题。

### 2. 文件搜索两级惰性唤醒、快捷启动台、排除文件类型与资源管理器直搜（`#342`、`#215`、`#181`、`#278`）
- **搜索服务「两级惰性唤醒」零打扰策略**：当未输入首页设为「快捷启动页」或关闭「文件夹 + 文件」检索类别时，呼出搜索窗口与常规启动器检索 0ms 本地直出，绝不预拉起后台 `Tools3000_Service.exe` 文件索引服务；当你切至文件分类标签、输入 `ext:` / `content:` / `folder:` 等文件语法，或点击底栏 **「文件索引待机 · 按需启动」** 胶囊时再瞬间按需唤醒。
- **快捷启动台「常用固定项」、提权拖入与视觉焕新弹窗（`#342`、`#215`，感谢 `@whlvv`、`@fenraoA`）**：搜索空输入页新增 **「常用固定项」** 区域（与常用搜索/最近历史并列并支持自由拖动调序），支持固定本地应用、`.lnk` 快捷方式、目录与网址；支持在管理员提权状态下照常从桌面/资源管理器直接拖入 `.exe`/`.lnk`/文件夹（附带幽灵拖放目标高亮），支持搜索结果右键一键固定、设置专属直达关键词、自定义分类拖拽归类/排序与使用频次置前，并全新重塑「添加本地启动项」与「新建固定项分类」弹窗视觉。
- **排除指定文件与扩展名（`#181`，感谢 `@david830311`）**：在 `搜索设置 -> 索引与排除` 新增 **「排除指定文件与扩展名」** 规则栏（支持通配符与扩展名，如 `*.tmp`、`*.log`、`*.pdb`、`Thumbs.db`），并附带 7 枚常用开发/系统噪音一键预设胶囊。
- **资源管理器内直接打字直唤当前目录搜索（默认关闭，按需开启）（`#278`）**：默认关闭以 100% 保留 Windows 资源管理器原生的首字母定位文件体验（按搜索热键仍会自动锁定当前资源管理器目录）；偏好在文件列表直接敲字母直唤搜索的用户，可在 `搜索设置` 或 `主设置 -> 搜索` 中一键开启。

### 3. 8 热区多屏屏幕触发角与贴边、独立翻译工作台并发快显（`#359`、`#360`、`#382`、`#385`）
- **屏幕触发角与贴边 8 热区 × 6 交互 × 多屏分设（`#359`、`#360`，感谢 `@whalev`）**：扩展覆盖 4 个屏幕角落与 4 条屏幕贴边共 8 处热区，支持停留、左键/右键/中键点击、滚轮上/下共 6 种交互模态与多显示器独立三态配置（跟随全局 / 独立定制 / 禁用）；底层采用无焦点微光边缘承接条，既彻底避免触发时误激活背后全屏窗口（`#359`），也不会抢走当前前景小窗的输入焦点。
- **独立翻译工作台自定义引擎生效修复与逐引擎并发快显（`#382`、`#385`，感谢 `@17351590701`、`@xfmujie`）**：彻底修复在独立翻译窗口编辑文字触发翻译或保存配置后，自定义翻译引擎被强制还原为默认三家（Index / Edge / Google）的缺陷；多引擎翻译升级为逐引擎独立并发请求与流式上屏，响应快的引擎立即呈现、互不拖慢，失败引擎支持单卡一键单独重试。
- **翻译/OCR 结果窗原地锁位与跨屏尺寸记忆（感谢 `@ShineLinQ`）**：修复在「原位」「对照」「文本」三个标签间切换时窗口漂移或尺寸跳变的问题，并新增 **记忆翻译/OCR 结果窗自定义尺寸** 选项（支持跨不同 DPI 显示器按逻辑尺寸精准还原）。

### 4. 剪贴板历史、桌面贴图与 Picasa 图片查看器体验飞跃
- **剪贴板防闪虚拟池、`Alt+V` 后 `F2` 零延迟备注与动态大视口预览**：底层切换至无闪动虚拟插槽池，彻底根治列表快速上下滚动时顶部条目闪烁；`Alt + V` 呼出历史剪贴板后选中条目直接按 `F2` 即可毫秒级弹出备注框，不再卡顿延迟；悬停预览图片按当前屏幕剩余视口空间动态计算最大清晰尺寸；双击/外部打开图片优先尊重 Windows 系统默认看图程序，仅在无默认关联时回退 Picasa 看图器。
- **桌面贴图与剪贴板统一自定义备注**：支持为贴图与剪贴板条目编写自定义备注并保持双向联动，保存带备注的贴图时自动按备注内容生成文件名。
- **Picasa 看图器幻灯片过渡与胶片底栏精调**：优化小窗口直接切入全屏幻灯片时的中心坐标补偿与 `1.05s` 双场景光学叠化（慢解码大图就绪后再启动叠化，避免吞掉动画时间）；对称校准底部左右控制键宽度、当前选中相框与中央播放键的居中层级及悬停命中精度。

### 5. 待办清单双引擎 AI 规划、任务/步骤记账本与三栏布局增强（`#287`）
- **离线 NLP + 大模型双引擎与 AI 协同记账本（`#287`，感谢 `@7746351`）**：支持 0ms 离线自然语言快速建任务与共享大模型智能拆解规划；新增面向任务级与步骤级的 **来龙去脉/进度/异常待定记账本**，便于记录执行轨迹与后续接轨 AI Agent 异步汇报（同步提供 `t3k todo report` 命令行汇报接口）。
- **双分割线拉伸、右栏独立滚动与就地建组**：待办窗口左侧清单栏与右侧详情栏边界均支持鼠标自由拖拽调整宽度并自动记忆；右侧任务详情区新增防挤压垂直滚动条并修复导入面板裁切；点击「新建分组」改为在当前选中清单条目正下方就地建组而非跳回顶部；左侧长列表预留独立滚动条安全走廊，移除与顶栏重复的底部导入按钮。

### 6. 窗口管理社区 PR、演示放大画圈、96 DPI 字体锐度与免登录反馈追踪（`#371`、`#164`、`#379`）
- **窗口管理内置 Grid 升级为 2x2 四宫格（PR `#371`，感谢社区贡献者 `@LiangDongXing-cn`）**：内置 `Grid` 布局升级为更实用的 2x2 四宫格并自动兼容迁移旧版 1x3 配置；禁止对内置布局误重命名；切换布局方案时预览区自动默认选中第一块区域。
- **鼠标演示电影放大支持 `Alt+左键` 瞬态画圈标记（`#164`，感谢 `@twtytei`）**：在电影级放大镜演示状态下，直接按住 `Alt + 鼠标左键` 即可在放大画面上顺滑画圈标注重点，并与屏幕画图无缝协同。
- **96 DPI（1080p @ 100%）中文字体清晰度与 ClearType 3x 次像素解锁（`#379`，感谢 `@gxxc`）**：在 1080p @ 100% 等效缩放 `<= 105%` 的低分屏上自动优先使用内置微软 TrueType 栅格微调（Hinting）的系统字体（`Microsoft YaHei UI` / `Microsoft JhengHei UI`），高分屏继续保持现代 `Noto Sans SC` 视觉质感；同时为「纯净瓷纸」「护眼暖纸」不透明实底材质启用 GPUI `WindowBackgroundAppearance::Opaque` 窗口外观，彻底解锁 DirectWrite ClearType 水平次像素抗锯齿。
- **免登录一键直提应用内进度追踪与未读提醒**：在 `问题反馈` 弹窗新增 **「我的反馈」** 页签，免登录直提后本地自动记录工单编号并通过零隐私边缘网关同步最新状态与作者回复摘要；有新动态时侧边栏「反馈」按钮将亮起克制的未读提示小圆点，无需注册 GitHub 账号也能完整闭环沟通。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.12-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.12-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.12-Setup.exe` | `59f08b857088b9d883dc6988ad5c2ce429041f1547ef6ea0e4a1d15301014e8f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/59f08b857088b9d883dc6988ad5c2ce429041f1547ef6ea0e4a1d15301014e8f) |
| `Tools3000-v1.7.12-win-x64-portable.zip` | `37ad88f1ad4442f9c0621aa4aa0d421fcf67637fc6709617b49d10db9e4d3153` | [VirusTotal 查验](https://www.virustotal.com/gui/file/37ad88f1ad4442f9c0621aa4aa0d421fcf67637fc6709617b49d10db9e4d3153) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.12-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.12-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
