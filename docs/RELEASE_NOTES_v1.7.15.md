# Tools3000 v1.7.15 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.15** (compared against **v1.7.14**). This stability, precision, and UX overhaul release resolves high-impact real-world crashes and daily workflow pain points across multi-monitor WindowKit switching, Picasa Viewer printing, Directory Opus 13.19 subfolder search, in-place image translation layouts, Scrolling Capture stitching & floating controls, To Do & GPUI form ergonomics, Clipboard Pin interaction safety, Gesture CloseTab fallback policy, and standalone Backup & Sync navigation—while introducing a **non-intrusive First-Run Contextual Micro-Guide system** and a **4-layer Anti-Cascading & Anti-Blocking quality gate** across the release pipeline:

1. **Multi-Monitor WindowKit Crash Fix & Full-Crate Zero-Panic Clamp Hardening (`#430`)**
   - **No More Dual-Monitor Switcher Crashes or Freezes**: Fixed a fatal `f32::clamp(0.10, 0.08)` panic triggered when switching or previewing minimized windows on secondary monitors, corrected minimized window monitor attribution via `GetWindowPlacement` normal bounds before normalizing coordinates, and replaced dynamic `.clamp()` expressions across `window_kit` with finite, inversion-safe math primitives.

2. **Picasa Viewer Native Printing Reliability Fix (`#423`, thanks `@420024`)**
   - **Eliminated "Windows cannot find this picture" Errors**: Properly hosted the Windows Photo Printing Wizard (`photowiz.dll`) asynchronous COM STA lifetime using `SHSetInstanceExplorer` and a live STA RPC message pump so the marshaled `IDataObject` never disconnects prematurely. Added true file-header magic sniffing (catching disguised extensions such as WebP saved as `.jpg`), automatic safe short-path PNG materialization for long paths / UNC / special characters (`#%?`) / OneDrive cloud placeholders, and self-loop protection for shell `print` verbs.

3. **Non-Intrusive Contextual Micro-Guide System (First-Run Screenshot & Search Home)**
   - **First-Run `F1` Capture Micro-Crystal Capsule**: On your first regular screenshot, a non-blocking Direct2D glass bar at the top center lets you tune **Element Snap** (`Standard` vs `Fine`) and **After Select** (`Annotate` / `Copy` / `Direct OCR` / `Direct Translate`) live with zero modal interruption, auto-graduating after 3 uses or one click on **Got it**.
   - **First-Run Search Home Preference Bar**: Instantly preview and switch between **Quick Start Page** (with clear **Quick Launch** drag-and-drop apps/shortcuts/files + **Saved Searches** sections), **All Files**, and **Recent Searches** directly inside the Search window without stealing search box focus. Reset all first-run tips anytime from `Settings -> Guide`.

4. **Directory Opus 13.19 Subfolder In-Folder Search Fix (`#408`, thanks `@EyoungShieh1992`)**
   - **Subfolders Work Just Like Drive Roots**: Fixed elevated Tools3000 -> medium-integrity `dopus.exe` UIPI communication by launching `dopusrt.exe` with an aligned non-elevated user token, upgraded DOpus 13 XML parsing for `tab_state="1"/"2"` and dual-pane `active_tab="2"` plus nested `<lister>` tags, and wired full UIA breadcrumb assembly with dual-pane title disambiguation and Bidi control-character stripping.

5. **In-Place Image Translation List & Changelog Layout Rebuild (`#428`, thanks `@HenryTaoTao`)**
   - **Zero Collapsed Commit Lists or Blue Pill Ghosting**: Added standalone left-margin bullet guards, structured line-head/tail segmentation (ISO dates, timestamps, Conventional Commits, `[Tag]` badges, short `key: value` rows, PR/Commit refs), and inline trailing badge absorption so 13-row changelogs stay 13 crisp individual rows with spotless background erasure.

6. **Smart Screenshot Snap Granularity, Pin Text-Box Clipboard Insertion & Action Workflows Polish (`#403`, `#422`, `#404`, thanks `@its-lis`, `@0xseven7`, `@EyoungShieh1992`)**
   - **User-Friendly Default Snap Granularity (`#403`)**: Browser and app UI auto-detection now defaults to **Standard Blocks** (skipping tiny sub-pixel fragments for everyday users while keeping **Fine Controls** and scroll-wheel drill-down one click away), backed by 40ms hover hysteresis debounce and wheel-locked hierarchy stability.
   - **Paste Clipboard History Directly Inside Pin/Capture Text Annotations (`#422`)**: Opening Clipboard History while typing in a Pin or Capture text box now bypasses capture hotkey suspension, floats topmost above the overlay, inserts selected text directly at your caret (or replaces the selection), and restores your blinking caret cleanly on `Esc`.
   - **Action Workflows & Super Panel Upgrade (`#404`)**: Replaced generic "silent translate failed" toasts with exact Lua/external script error & exit-code reporting (including Windows PowerShell 5.1 `$LASTEXITCODE` propagation), added validated **Custom Interpreter Path** support, built-in inline **Test Script** dry-runs on unsaved drafts, workflow **Categories**, and **Super Panel Built-in Visibility** toggles + multi-level category filtering.

7. **Translation UTF-8 Safety, Installer Shortcut Deduplication, Elevated Drag-and-Drop, Hover Stability & 4-Layer Anti-Blocking Pipeline Gates (`#425`, `#429`, `#424`, `#421`)**
   - **Translation Settings UTF-8 Isolation (`#425`)**: Fixed multi-byte UTF-8 truncation in `maskApiKeyForUi` (`type_error.316`) that prevented saving custom translation services, guarded accidental masked-key overwrites, and isolated corrupt profile entries so one bad record never resets the page.
   - **Idempotent Single Desktop Shortcut Across Upgrades (`#429`)**: Deduplicated shortcuts across user desktop (including OneDrive redirection) and public desktop while respecting user-deleted icons during silent auto-updates.
   - **Elevated UIPI Drag-and-Drop Across To Do & Settings (`#424`)**: Enabled dragging local files from standard-privilege Explorer/Arke directly into elevated To Do (attaching to selected tasks or quick-creating a task) and Settings drop zones.
   - **Zero-Reflow Stats Chart Hover, Studio Glass Hot Corners Stage & Clipboard Pinned Reordering (`#421`, `#81`, thanks `@idesign2018`)**: Eliminated vertical jitter when hovering the 7-day trend chart in Stats Studio (plus two similar hover reflows found across GPUI views); redesigned the Hot Corners monitor stage into a floating aluminum-glass display with aurora desktop ambience, pure geometric glowing corner/edge rails, and truncation-free outer callout pills; added full custom reordering for multiple pinned clipboard entries across all three density modes (Comfortable / Standard / Compact) via left-side drag grip handles, context menu (**Move to Top / Move Up / Move Down**), and `Alt+Up`/`Alt+Down`/`Alt+Home` shortcuts with persistent V4 snapshot order; and enforced **0px spatial invariance** on Comfortable cards (hovering the blue Pin morphs in-place into Unpin while expanding inline actions leftward, preventing accidental clicks on Delete, and eliminating truncation in the preview footer).
   - **Open Public Stats 2.0 & Zero-PII Fine-Grained Insights (`catalogRev=6`, `Slot 4 v2`)**: Expanded zero-PII steady-state insights with 19 lock-free boolean monthly activity codes (13 core tool true-usage counterparts plus AI Inpaint, Beauty Frame, Pin Live Text, Everything IPC Bridge, Super Panel, and Auto Backup) and 2 low-entropy preference dimensions (Screenshot Element Snap Granularity `std/fine/off` and UI Surface Material `mica/acrylic/solid`), while redesigning `tools3000.org/stats.html` with smooth SVG area curves, interactive Donut charts, Enablement vs. Real Monthly Usage dual-track comparisons, and in-progress day/week badges (eliminating false red intraday drop warnings).
   - **4-Layer Anti-Cascading & Anti-Blocking Release Gates**: Added static hook/blocking/clamp/UTF-8 resilience scanning (`check-resilience.mjs`), cross-domain poison-pill isolation contracts, real Win32 hung-window anti-blocking tests (eliminating a blocking `GetWindowTextW` call in `NativeSuperPanelHost`), and a live Win32 UI Heartbeat Watchdog inside the packaged smoke gate.

8. **Scrolling Capture UX Overhaul, 4-Edge Static-Margin Detection & Zero-Flicker Crop (`#434`, thanks `@its-lis`)**
   - **Direct 1-Click Entry & Compact Pure-Icon Floating Bar**: Removed the pre-entry 4-item dropdown—clicking Scrolling Capture now enters **Vertical Manual-Ready** mode immediately with a sleek single-row icon bar (`W × H` live counter, 3-way **Vertical / Horizontal / Omni** switcher, independent **Auto-Scroll** toggle supporting Vertical downward and Dual-Channel Horizontal rightward auto-scroll, plus `Annotate / OCR / Pin / Save / Cancel / Finish` and `···` speed menu; all shortcuts tucked cleanly into hover tooltips).
   - **Horizontal / Omni Static-Margin Handling, Overlay Performance & Watermark Registration Improvements (`#434`)**: Improved static frozen-column, header, sidebar, and scrollbar handling in Horizontal and 2D Omni modes with bounded 8-step `Ctrl+Z` undo, upgraded multi-peak cross-power-spectrum registration for semi-transparent desktop watermarks, and shrunk the overlay to a minimal-bounding-box lock-free window to eliminate 4K repaint and Z-order contention stalls (complex layouts and edge-case panning remain under ongoing refinement).
   - **Unified Dock Aesthetics & Zero-Flicker 4-Edge 1:1 Cut Loupe**: Removed the redundant 2×2 button grid from the right filmstrip dock, hid `0px` crop badges, added Light/Dark theme-adaptive translucent glass Cut Loupe with zero text-occluding pills and locked cross-axis anti-flicker, upgraded the capture perimeter to viewfinder corner brackets, and enabled 4-edge trimming (`Shift` fine drag + arrow-key 1px nudge) across Vertical, Horizontal, and Omni modes.

9. **To Do Layout Breathing Room, Gesture CloseTab Policy, Standalone Backup & Sync Page & Live-Canvas Screenshot History Recall (`#432`, `#435`, `#437`, thanks `@LiangDongXing-cn`, `@GH-HYL`, `@woniu2020-byte`)**
   - **To Do & GPUI Form/Sidebar Overhaul (`#432`)**: Fixed Taffy scroll-container `flex-shrink` crushing when 48+ lists are imported into To Do, upgraded the bottom task composer into a substantial Floating Glass Task Composer, and unified `T3kButton` / `t3k_input` vertical centering across To Do and Settings.
   - **Mouse Gesture CloseTab Fallback Policy (`#435`)**: Kept safe `Ctrl+W` passthrough as the default while adding a one-click **Smart Close (Close Non-Tabbed Windows)** policy option under `Settings -> Mouse Gestures` for users who prefer closing single-window apps with their CloseTab gesture.
   - **Dedicated `Backup & Sync` Top-Level Settings Page**: Promoted local `.t3kpack` migration, 3-channel cloud sync (Sync Folder / WebDAV / S3-R2-OSS), E2EE, snapshots, and drag-and-drop bundle preview out of General into a standalone **Backup & Sync** page under System Settings with a live status hero strip.
   - **Live Editable Screenshot History Recall (`#437`, `,` / `.` / `/`)**: Upgraded `F1` screenshot history recall from a static read-only preview into a full live editable canvas (`OverlayState::Selected`)—pressing `,` / `.` / `/` immediately loads historical screenshots with the complete F1 toolbar, annotation tools, bounds-clamped 8-handle inward cropping, OCR, in-place translation, QR scan, Pin, Save, and Copy (`Enter` / `Ctrl+C` / `Ctrl+T` / `Ctrl+O` / `Ctrl+S`), paired with an interactive top-center glass recall capsule (`< | History Recall N / N | > | Live Screen`), lossless full-resolution delivery for oversized scroll captures, and zero-recapture return to the frozen desktop via `/`, `Esc`, right-click, or the capsule button.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.15-Setup.exe` / `Tools3000-v1.7.15-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.15**（以已正式发布的 **v1.7.14** 为对比基线）。本次版本聚焦**高频实机崩溃与日常痛点彻底根治**、**滚动长截图全景交互与画质重塑**、**通用上下文微引导体系**以及**发版流水线 4 层防连坐与防阻塞质量门禁**，全面覆盖多屏窗口切换、Picasa 看图器打印、Directory Opus 13.19 子目录搜索、截屏原位译图排版、长截图冻结窗格拼接与零闪烁裁切、待办清单与表单布局、剪贴板置顶防误删、手势关闭标签策略与独立「备份与同步」页面：

### 1. 双屏窗口管理切换必崩根治与全仓防崩溃加固（`#430`）
- **根治双屏最小化窗口切换崩溃与卡顿**：修复副屏最小化窗口因坐标归一边界反转触发 `f32::clamp(0.10, 0.08)` 导致 `WindowKit` 进程崩溃熔断的问题；改为先提取 `GetWindowPlacement` 真实还原矩形再匹配归属显示器，并对 `src/window_kit/` 全仓动态 `clamp` 统一升级为有限值零 panic 安全原语。

### 2. Picasa 极速看图器打印彻底修复（`#423`，感谢 `@420024`）
- **告别「Windows 无法找到此图片。请检查此位置，然后重试。」**：实证定位并彻底修复 Windows 原生照片打印向导（`photowiz.dll`）异步线程跨 STA 访问已销毁代理的根因——补齐 `SHSetInstanceExplorer` 进程引用托管与 COM STA 消息泵；同步叠加文件头魔数校验（自动识别伪装扩展名，如 `.jpg` 实为 WebP）、超长路径/UNC/特殊字符（`#%?`）/云盘占位文件自动安全短路径 PNG 物化，以及 Shell `print` 动词自回环拦截。

### 3. 全新非阻断上下文微引导底座与首批 2 大高频场景
- **首次 `F1` 截图顶部微晶引导胶囊**：普通截图首次触发时在屏幕顶部中央非阻断浮现微晶玻璃胶囊（0 抢焦、自适应深浅主题/高 DPI/全 16 语种），支持一键即时切换**元素吸附**（`标准区块` / `精细控件`）与**框选松手后动作**（`截图标注` / `截图并复制` / `直接 OCR` / `直接翻译`）；点「知道了」永久关闭，正常使用 3 次后自动静默毕业。
- **搜索首页启动态微引导条与清晰命名体系**：首次呼出搜索时原地提供 **`快捷启动页`** / **`全部文件`** / **`最近搜索`** 所见即所得实时切换，全程保持搜索框输入焦点不打断敲键；同步将启动页两大区块清晰梳理为 **`快速启动`**（明确引导支持直接拖入软件、快捷方式、文件或文件夹）与 **`常用搜索`**，彻底消除命名歧义；在 `设置 -> 引导` 弹窗可随时一键重置全部首次微引导。

### 4. Directory Opus 13.19 子目录文件夹内搜索全线打通（`#408`，感谢 `@EyoungShieh1992`）
- **盘符根与深层子目录同样稳准**：根治高权限 Tools3000 调标准权限 `dopus.exe` 时 `dopusrt.exe /info` 被 Windows UIPI 拦截的底层问题（自动对齐非提权令牌运行）；完整兼容 DOpus 13 官方 XML 的 `tab_state="1"/"2"`、双栏右窗 `active_tab="2"` 与嵌套 `<lister>` 结构，并补齐 UIA 面包屑组装、双栏标题消歧与 Bidi 隐形控制符清洗兜底。

### 5. 截屏原位译图列表与更新日志排版重建（`#428`，感谢 `@HenryTaoTao`）
- **告别 Commit/列表粘连成团与行尾蓝底残影**：引入左侧孤立圆点守卫、ISO 日期 / 时间戳 / Conventional Commits / `[Tag]` 标签 / `key: value` 短键值结构化分段守卫，以及行尾 PR/Commit Hash 超链接小块吸收与完整擦净机制，13 条更新日志逐条精准独立成段、背景擦除干净无叠字。

### 6. 浏览器智能吸附粒度分级、贴图标注调用剪贴板与动作流追评闭环（`#403`、`#422`、`#404`，感谢 `@its-lis`、`@0xseven7`、`@EyoungShieh1992`）
- **照顾日常用户的智能吸附粒度（`#403`）**：新增「元素探测粒度」设置，默认采用 **`标准区块`**（自动过滤极小碎控件、稳停在完整卡片/输入框/内容区块，避免非前端用户频繁被小控件干扰），同时保留 **`精细控件`** 模式与滚轮随时上下钻，并新增 40ms 滞回防抖与滚轮层级锁定。
- **贴图/截图标注文字框内直接唤出剪贴板历史（`#422`）**：在贴图二次编辑或截图文字标注输入态下精细放行剪贴板历史快捷键，窗口置顶弹出于覆盖层之上，点选条目原地插入光标或替换选区，按 `Esc` 仅关闭剪贴板并保留当前闪烁光标与标注状态。
- **动作流脚本报错透传、自定义解释器、内联试跑与超级面板分类显隐（`#404`）**：告别脚本失败误报「静默翻译失败」，精准透传 Lua/外部脚本错误、`stderr` 与真实退出码（修复 Windows PowerShell 5.1 退出码透传）；新增经安全校验的「自定义解释器路径」与编辑器未保存草稿一键「测试脚本」；新增动作流自定义分组、超级面板 22 项内置项显隐开关及顶部多级分类与 `Tab` 速切。

### 7. 翻译凭据防连坐、桌面图标去重、管理员拖放、悬停零抖动与 4 层防连坐/防阻塞发版门禁（`#425`、`#429`、`#424`、`#421`）
- **翻译服务配置 UTF-8 防截断连坐（`#425`）**：修复 `maskApiKeyForUi` 按字节截断劈断中文/全角/掩码点触发 `type_error.316` 导致整页设置无法保存退回默认 3 勾的缺陷，并加固坏槽位隔离与防误覆盖真实密钥守卫。
- **跨双桌面快捷方式去重与静默更新幂等（`#429`）**：安装与更新时跨用户桌面（含 OneDrive 重定向）与公共桌面自动去重，原地刷新现有图标并尊重用户已删除桌面图标的选择，彻底杜绝升级出现双图标。
- **管理员权限下 To Do 与设置中心无缝拖放文件（`#424`）**：全面接入 UIPI 拖放穿透桥，管理员态运行 Tools3000 也可直接从普通权限资源管理器/Arke 拖拽文件挂载至待办任务（未选中任务时自动建任务挂载）及设置页各拖放区。
- **剪贴板多条置顶自定义上下排序与防误删空间不变性（`#81`，感谢 `@idesign2018`）**：全面支持多条置顶内容自由调序与持久化保存（V4 快照无缝兼容旧数据），再次粘贴/复用置顶条目绝不打乱已排顺序；提供**三重零遮挡交互**（最左侧独立 6 点拖拽排序把手 + 右键菜单移至最顶/上移/下移 + 无焦点零蜂鸣 `Alt+↑/↓/Home`）；同步重塑舒适卡片悬停交互，确保鼠标移至蓝色置顶图钉时原地 0px 零位移切换为「取消置顶」、操作条向左展开并保留行内删除（彻底杜绝手快点偏误删），清理未置顶卡片右侧歧义把手并修复预览底栏窄宽截断。
- **数据统计趋势图零抖动 & 触发角现代悬浮玻璃显示器舞台（`#421`）**：锁定统计页趋势图头部与 X 轴定高消除悬停跳动并修复全仓审计检出的 2 处同类抖动；同步将「触发角」显示器模拟器全面重塑为**悬浮星光钛银/深空石墨窄边玻璃屏 + 极光氛围桌面 + 屏内纯几何发光折角与贴边光轨 + 屏外四向无截断标注胶囊**，彻底告别厚黑框、T 字灰杠与角内省略号截断。
- **零隐私公开数据统计 2.0 五端升级与 `stats.html` 2.0 全面重构**：在严守零 PII、零设备 ID、零频次、四槽物理脱钩与可抓包审计红线的前提下，将 Slot 3 稳态目录升级至 `catalogRev=6`（新增 19 项纳秒去重/无锁纯布尔月活，补齐核心工具真实月活与 AI 无痕擦除、美化外壳、贴图实况选字、Everything 协议桥、超级面板与自动备份），Slot 4 升级至 8 项低熵枚举（补齐框选后 `ocr`/`translate`、搜索启动页 `recent`，新增**截图元素探测粒度 `std/fine/off`** 与**界面材质 `mica/acrylic/solid`**）；同步重构公开看板 [tools3000.org/stats.html](https://tools3000.org/stats.html)（消灭进行中时段假红跌与空白月活沙漠，升级纯 SVG 平滑面积曲线、环形图 Donut、「启用率 vs 真实月活」双轨对照与底部抓包审计实验室）。
- **4 层「防连坐 & 防阻塞」质量门禁接入发版流水线**：新增第 9 重并发静态门禁 `check-resilience.mjs`（钩子热路径零阻塞、跨进程 `SendMessageW` / `INFINITE` 等待棘轮、Rust 浮点安全 `clamp` 守卫、锁内外部回调 ABBA 防死锁、UTF-8 防连坐守护）、跨端毒丸隔离合约单测、真实 Win32 假死窗口抗阻塞实测（已顺手根治超级面板抓取标题的 `GetWindowTextW` 阻塞隐患），并在本地与云端发版实机冒烟中植入 Win32 UI 消息泵心跳看门狗。

### 8. 滚动长截图交互与视觉重塑、静态边栏识别改进与零闪烁四边裁切（`#434`，感谢 `@its-lis`）
- **一步直入 + 极简纯图标单行悬浮控制栏**：取消截图工具栏长截图前置 4 项下拉菜单，点击即直入「纵向 · 手动就绪态」；全新设计极简纯图标控制栏（清理表面快捷键键帽与双行冗长状态字，快捷键全收进悬停 Tooltip），内置 **`纵向 / 横向 / 全向`** 3 选 1 方向切换胶囊、独立 **`自动滚动`** 矢量图标开关（默认关闭；纵向自动下滚、横向双通道 `HWHEEL` + `Shift+Wheel` 自动右滚、全向自动优雅置灰提示），以及标注 / OCR / 贴图 / 保存 / 取消 / 完成复制与 `···` 速度菜单。
- **横向/全向静态边栏识别、4K 性能减负与水印配准改进（`#434`）**：改进 Excel / WPS 等固定边栏、表头与滚动条场景下的拼接分离与最多 8 步 `Ctrl+Z` 撤回；升级多峰互功率谱相位相关与非背景静态层掩膜以提升半透明桌面水印场景的帧捕捉稳定性；同步将长截图边框窗收缩为紧贴选区的最小包围盒、钩子热路径无锁化，大幅降低 4K 重绘与置顶层竞争卡顿（复杂滚动与极限手滑拼接场景将在后续版本持续打磨）。
- **右侧胶片舱降噪 + 零闪烁四边 1:1 裁切放大带**：移除右侧胶片舱底部重复的 2×2 大按钮区（统一收口至底部单一控制栏，预览面积更大）、未裁切时隐藏 `0px` 徽章；根治 1:1 裁切放大带 3 重闪烁根因（拖拽期锁定跨轴锚点、缓存窗口/画刷、防低清图闪切），跟随明暗主题渲染微晶玻璃外框、移除遮挡文字的红绿标签、采用 1px 标尺刀锋裁切线，截选框升级取景器角标，并打通纵向/横向/全向四边实时裁切与 `Shift` 精细拖拽 / 方向键逐像素微调。

### 9. 待办清单与表单布局全面升级、鼠标手势关闭标签页策略、独立「备份与同步」一级页面与截图历史活画布回溯（`#432`、`#435`、`#437`，感谢 `@LiangDongXing-cn`、`@GH-HYL`、`@woniu2020-byte`）
- **待办清单与 GPUI 表单/侧栏布局重塑（`#432`）**：根治 Taffy 滚动容器子项 `flex-shrink` 压扁通病（导入 48+ 清单时左上角智能清单始终保持饱满呼吸感），将待办底部 `+ 添加任务` 栏升级为高质感悬浮玻璃录入舱，统一全站 `T3kButton` 与 `t3k_input` 垂直居中对齐与组件高度。
- **鼠标手势「关闭标签页」可切换策略（`#435`）**：默认保持安全稳妥的 `仅关闭标签页 (Ctrl+W)`，同时在 `设置 -> 鼠标手势 -> 防误触与兼容` 新增 **`智能关闭（非多标签直关窗口）`** 选项，精准识别现代多标签应用，满足不同操作习惯。
- **「备份与同步」升级为独立一级设置页**：将本地 `.t3kpack` 迁移包导入导出、三通道云端同步（同步盘 / WebDAV / S3·R2·OSS）、AES-256-GCM 端到端加密、云端快照与整页拖拽预检还原从「通用设置」中正式独立为左侧 `系统设置` 下的 **`备份与同步`** 一级工作台（顶部配齐实时状态与数据目录速览条，通用设置同步减负 40%）。
- **截图覆盖层历史回溯（`,` / `.` / `/`）升级为全功能活画布（`#437`）**：彻底告别旧版回放历史截图时“无工具栏、十字光标卡死、所有编辑/复制快捷键被屏蔽”的只读死胡同；在 `F1` 截屏态按 `,` / `.` / `/` 调出历史截图后直接进入真实可编辑选区态，完整开放全套标注、8 控点边界内二次裁切、美化外壳、OCR、原位翻译、扫码、贴图、另存与复制（`Enter` / `Ctrl+C` / `Ctrl+T` / `Ctrl+O` / `Ctrl+S` 全放行），配套顶部中央微晶玻璃回溯条（`< | 历史回溯 N / N | > | 返回实时截屏`）、超屏长图未裁未标直出 100% 无损原分辨率，以及按 `/`、`Esc`、右键或点按钮零重捕瞬间还原实时桌面。

---

## 升级方式

- **应用内一键升级（`v1.7.14` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.15-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.15-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.15-Setup.exe` | `12a029329bd24e773441477ac6bb33304dd9d0fa4459fba20ca0281b9b39aa5a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/12a029329bd24e773441477ac6bb33304dd9d0fa4459fba20ca0281b9b39aa5a) |
| `Tools3000-v1.7.15-win-x64-portable.zip` | `3e14316a2d09b4b036766bd6d7e2fcc184ba2569f0a4463df9aad59da67267b1` | [VirusTotal 查验](https://www.virustotal.com/gui/file/3e14316a2d09b4b036766bd6d7e2fcc184ba2569f0a4463df9aad59da67267b1) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.15-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.15-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
