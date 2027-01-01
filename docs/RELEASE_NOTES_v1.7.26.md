# Tools3000 v1.7.26 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.26** (compared against **v1.7.25**). This release completes Tools3000's full transition to a unified native Rust desktop engine and introduces major upgrades across **Instant Screenshot & Annotation**, **Hardware-Accelerated Overlays & Mouse Gestures**, **Overlay Capture Visibility Controls**, **Window Management & Live Workspaces**, **Recording Studio**, **Global File Search**, and **Adaptive Resizable Windows**:

1. **Full Native Engine Overhaul & Instant `F1` Screenshot Launch**
   - **Zero-Copy Hardware Screen Freeze**: Pressing `F1` now freezes the screen directly in GPU memory with warm hardware pipeline reuse, delivering noticeably faster first-frame response while keeping idle memory lean.
   - **Precision Magnifier & Framing Polish**: Dragging a callout magnifier now renders a clean minimal crosshair inside the lens without overlapping aiming boxes and automatically clears it on commit; magnified views accurately reflect all drawn annotations, and both ends of the magnifier can be repositioned freely.
   - **Frameless Freehand Drawing & Independent Tool Memory**: Pencil, highlighter, and freehand mosaic strokes no longer lock inside rectangular bounding boxes; all 16 annotation tools persist their own color, stroke width, and style independently, with high-contrast swatch selection and fluid 144Hz dragging and pin wheel zooming.
   - **Custom Screenshot Toolbar & In-Place Shortcut Editor**: Restored the clean 3-column translucent toolbar customization panel and added an in-place shortcut editor popup that lets you rebind capture/recording hotkeys without dismissing the capture session.

2. **Hardware DirectComposition Overlays & Stress-Proof Mouse Gestures**
   - **Smooth Trails Even Under 100% CPU Load**: Migrated mouse gestures, screen annotator, spotlight, Keycast, recording indicators, shortcut hints, toasts, and pin toolbars onto a unified hardware DirectComposition overlay architecture with lock-free gesture trail streaming and elevated rendering priority, keeping trails responsive under heavy system load.
   - **Complete Built-In Mouse Gesture Presets & Reliable Action Execution**: Restored the full set of 60 built-in gesture actions and presets across browsers and desktop workflows.

3. **Independent Overlay Anti-Capture Visibility Controls**
   - **4 Granular Privacy Toggles in Settings**: Independently control whether third-party screenshot or screen recording apps can capture four overlay categories: **Recording Controls & Border**, **Screen Annotator Toolbar**, **Mouse Gesture Trails & Hotzones**, and **Screenshot Toolbars & Popovers**. Changes apply immediately without restarting, while screen annotator ink strokes always remain visible for presentations.

4. **Window Management & Live Workspace Capture Full Parity**
   - **One-Click Live & Snapshot Workspace Capture**: Clicking Capture Live Workspace or Instant Snapshot now hides the Settings window automatically, frames all monitors with a live capture card, records open apps with real color icons, project folders, and multi-monitor positions, and opens the workspace editor directly upon confirmation.
   - **Complete WindowKit Suite**: Restored 6 built-in split layout templates, full-screen Layout Editor & Layout Hub sync, Workspace Hub & file dialog one-click path jumping, individual app/terminal/desktop shortcut launching, Quick Switch (`Alt+Tab` and same-app switching), `Alt + Drag/Resize`, scroll opacity, drag-right-click snapping, focus/always-on-top dual border previews, and all global Window Management hotkeys.

5. **Recording Studio, Instant Multi-Core Search & Adaptive Resizable Windows**
   - **Built-In Recording Studio**: Stopping a screen recording opens the full post-recording studio with timeline trimming, 49 visual backgrounds, audio-synced multi-format export, and compact GIF size budgeting.
   - **Instant Multi-Core File Search**: Rebuilt file index scanning for zero-allocation parallel matching with deterministic wake-timeout safeguards, keeping repeated searches instant across millions of files.
   - **8-Edge Resizable Adaptive Windows & Reliable Drag-and-Drop**: Clipboard History and other floating native windows now support smooth 8-edge resizing with responsive layouts and reliable cross-app text/image drag-and-drop into browsers, chat clients, and elevated developer tools.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.26-Setup.exe` / `Tools3000-v1.7.26-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.26**（以已发布的 **v1.7.25** 为对比基线）。本次版本完成了全链路纯原生引擎升级，并在 **F1 极速截屏与标注手感**、**高负载跟手鼠标手势与全浮层硬件合成**、**4 类浮层防捕获开关**、**窗口管理与工作区实时捕获**、**录屏演播室**、**百万文件极速检索** 及 **窗口自由缩放与跨应用拖放** 等核心体验上带来全面跃升：

### 1. 全原生引擎跃升与 F1 截屏瞬开、标注细节精修
- **F1 显存零拷贝瞬开**：重构截屏首帧抓图与硬件背板管线，显著缩短按下 `F1` 后的冻屏首帧响应时间，同时保持闲置零显存占用。
- **局部放大镜精修与自由双端定位**：拖拽局部放大镜时去除重叠方框，仅保留克制的镜心微十字准星并在松手后自动消失不入成图；放大区域实时完整包含已绘制的各类标注，支持两端独立自由调整位置。
- **无方框自由画笔与 16 工具独立记忆**：画笔、荧光笔与自由马赛克落笔后不再受矩形方框束缚；16 种标注工具各自独立持久化颜色、线宽与样式，同步提升色块选中辨识度、144Hz 拖拽跟手度与贴图连续滚轮缩放丝滑度。
- **高定自定义工具栏与现场快捷键编辑**：恢复三列轻卡透明自定义截图工具栏，支持在截屏现场直接打开原生快捷键编辑浮窗，不再因点编辑而退出截屏。

### 2. 全浮层 DirectComposition 硬件底座与满载抗压鼠标手势
- **CPU 100% 满载依然顺滑跟手**：将鼠标手势、屏幕标注、聚光灯、按键回显、录屏指示条、快捷键提示卡、轻提示及贴图工具栏统一迁入 DirectComposition 硬件合成底座，并为手势轨迹建立无锁直通流与独立高优渲染管线，在系统高负载下依然流畅不卡顿、不断线。
- **完整手势动作与 60 条预置方案**：全面修复手势动作触发链路并补齐浏览器与系统高频操作的 60 条预置鼠标手势方案。

### 3. 全仓 4 类浮层防捕获可见性独立开关
- **按场景自由掌控是否允许第三方截取**：在设置页新增 4 类浮层防捕获独立配置项——**录屏控制条与边框**、**屏幕标注工具栏**、**鼠标手势轨迹与热区**、**截图工具栏与辅助浮层**，零重启即时热切换；屏幕标注画板笔迹始终保持可见，确保讲解内容完整录入。

### 4. 窗口管理与实时工作区捕获全面补齐
- **一键捕获实时工作区与快照落盘**：点击「捕获实时工作区」或「立即快照捕获」现会自动隐藏设置窗、在全多屏弹出高亮边框与捕获卡片，一键保存当前全部应用、真实图标、项目目录与多屏坐标并直达编辑页。
- **全套窗口管理能力完整落地**：补齐 6 套内置分屏模板、全屏布局编辑器与管理中心双向同步、工作区中枢与文件对话框一键跳转目录、单项启动/打开终端/创建桌面快捷方式、Quick Switch 速切、`Alt + 拖动/缩放`、滚轮调透明度、拖拽右键吸附、焦点与置顶双边框预览及全部窗口管理全局热键。

### 5. 录屏演播室、百万级文件极速搜索与窗口自由缩放
- **完整录屏演播室体验**：结束录屏后自动进入演播室，支持片段裁剪、49 款精美背景合成、有声多格式导出及微信直发 GIF 体积自动预算护栏。
- **百万级索引瞬时检索**：重构多核零分配文件扫描管线并加固索引唤醒超时保护，消除重复搜索卡顿与偶发卡死在唤醒中的现象。
- **剪贴板等浮窗 8 向自由缩放与跨应用拖放**：为历史剪贴板等浮窗补齐原生 8 方向自由拖拽缩放与响应式自适应排版，并修复文本与图片拖入浏览器、微信及高权限开发工具的兼容性。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.26-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.26-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
