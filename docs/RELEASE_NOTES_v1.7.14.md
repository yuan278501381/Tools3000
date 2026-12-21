# Tools3000 v1.7.14 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.14** (compared against **v1.7.13**). This release focuses on real-world stability and power-user productivity across Screen Recording Studio, Screenshot & Pin workflows, File Manager deep integration (Directory Opus & RustyFiles), Mouse Gestures, Action Workflows scripting, and Keyboard Remapper macros:

1. **Screen Recording Studio White-Screen Deadlock & Memory Spike Fix (`#405`, thanks `@TsaiQuinn`)**
   - **D3D11/DXGI Device Loss Recovery & Safe Memory Ceiling**: Added automatic swap-chain and D3D11/D2D1 resource rebuild on `DXGI_ERROR_DEVICE_REMOVED` / `DXGI_ERROR_DEVICE_RESET` and capped studio frame-decoder memory allocation, eliminating white-screen hangs and multi-gigabyte memory spikes after stopping recordings.
   - **Reliable Close Confirmation Escape Path**: Hardened Studio preview closing and Esc handling so recordings can always be safely saved or dismissed without freezing the window.

2. **Screenshot Watermark SSOT, True Hollow Number Badges, Multi-Layer UI Snapping & Pin 1% Zoom Polish (`#402`, `#403`, `#393`, thanks `@DarkDance007`, `@its-lis`, `@hbzyb`)**
   - **Watermark Toggle & Hollow Number Badge Fix (`#402`)**: Unified `/capture/watermarkEnabled` as the single source of truth (automatically cleaning up legacy mis-keyed settings), rendered hollow number badges with true transparent cutouts instead of opaque white backgrounds, and added a live ghost cursor preview inside screenshot selections.
   - **Browser & Nested UI Element Auto-Snapping (`#403`)**: Rebuilt hierarchical window element detection so browsers and multi-layer desktop apps snap reliably to inner controls and smoothly climb parent containers via mouse wheel.
   - **Zero-Focus-Steal Pin `Alt + Wheel` 1% Fine Zoom (`#393`)**: Refactored Desktop Pin 1% fine scaling to read physical modifier keys asynchronously without stealing foreground focus, eliminated the `float32` 102% step-lock bug across the full `10%–500%` range, and kept WindowKit `Alt + Wheel` opacity hooks cleanly out of the way.

3. **Directory Opus & RustyFiles Active Folder Detection + Search Path Double-Click (`#408`, `#412`, `#291`, thanks `@EyoungShieh1992`, `@Zhou-YuanHang` & in-app feedback)**
   - **Directory Opus In-Folder Search (`#408`)**: Pressing `Alt + Space` while Directory Opus (`dopus.lister`) is in the foreground now accurately locks search scope to the active lister folder.
   - **RustyFiles 4-Channel Non-Blocking Folder Detection (`#412`)**: Added native support for RustyFiles (Rust/GPUI) across both Dialog Enhancer (`Ctrl + G`, auto-switch, quick ribbon) and in-folder Search via 4-channel resolution (window title path -> `RUSTYFILES_CONFIG_DIR` / AppData incremental session/TOML cache with multi-tab title disambiguation -> bounded UIA breadcrumb assembly -> GlobalAtom/CWD fallback).
   - **Double-Click Search "Folder" Column to Reveal & Highlight (`#291`)**: Double-clicking the Folder/Path column in Search results now opens File Explorer directly to the parent directory with the target file selected and highlighted.

4. **Mouse Gestures Power Pack: Global Inheritance, One-Step Silent OCR & `$1` Freeform Shapes (`#291`, thanks in-app feedback)**
   - **Global Inheritance + Per-App Override & Explicit Block**: App-specific gesture profiles now automatically inherit all global gestures by default, prioritize app-specific overrides, and honor explicit per-gesture disables without falling back to global actions, with visual inheritance badges in Settings.
   - **One-Step Region OCR & Copy (`#59`)**: Exposed `One-Step Region OCR & Copy` directly in the built-in command picker (for Mouse Gestures, Hot Corners, and Keyboard Remapper) to select a region and copy recognized text silently to the clipboard in a single motion.
   - **`$1` Geometric & Custom Freeform Shape Library**: Opened the 32-point `$1` shape recognizer to the Settings UI with 6 built-in geometric presets (`Circle`, `Square`, `Triangle`, `Check`, `Z`, `Alpha`) plus an interactive drawing pad to record and bind your own custom shapes.

5. **Zero-Bloat Action Workflow Scripting & Keyboard Remapper Macros (`#404`, `#384`, `#115`, thanks `@EyoungShieh1992`, `@studentluo`, `@flyerhe-max`)**
   - **Case Converters, Inline Lua 5.5 & Silent External Script Pipeline (`#404`)**: Added 5 identifier case transform steps (`camelCase`, `snake_case`, `PascalCase`, `kebab-case`, `CONSTANT_CASE`), an inline Lua 5.5 sandbox step editor, and a silent (`CREATE_NO_WINDOW`) UTF-8 external script pipeline that automatically discovers locally installed `pwsh`, `powershell`, `node`, `python`, or `ahk` without bundling third-party runtimes—complete with Job Object timeout protection and temp-file fallback.
   - **Multiline Templates, Multi-Step Key Macros & Direct Workflow Binding (`#384`, `#115`)**: Upgraded Keyboard Remapper to support multiline text templates (`{{date}}`, `{{time}}`, `{{datetime}}`) pasted via lossless clipboard snapshot restoration, multi-step macro sequences (`text`, `delay`, `key`, `combo`), and direct shortcut binding to any Action Workflow.

6. **Settings Global Search Navigation Fix & Live Stats Alignment**
   - **Instant Sidebar Exit from Settings Global Search**: Fixed a bug where clicking any left-sidebar category while in Settings global search mode failed to leave search results because the search input entity wrote its stale query back on the next frame; clicking a sidebar item now clears the search box and navigates immediately.
   - **Public Stats Page Version Alignment**: Improved version distribution aggregation so newly released versions are reflected accurately on `tools3000.org/stats.html`.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.14-Setup.exe` / `Tools3000-v1.7.14-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.14**（以已正式发布的 **v1.7.13** 为对比基线）。本次版本重点根治了录屏演播室白屏与内存异常、截图水印与多层吸附、贴图 1% 精细缩放细节，并大幅增强了 Directory Opus / RustyFiles 深度联动、鼠标手势、动作流脚本化与键盘映射宏能力：

### 1. 录屏演播室白屏死锁与异常内存暴涨根治（`#405`，感谢 `@TsaiQuinn`）
- **DXGI 设备丢失自愈与内存上限护栏**：为录屏演播室补齐 `DXGI_ERROR_DEVICE_REMOVED` / `DXGI_ERROR_DEVICE_RESET` 自动重建链路并严控帧解码缓存上限，彻底根治录屏结束后偶发白屏无响应与数 GB 内存飙升问题。
- **关闭确认逃生门加固**：完善演播室关闭弹窗与 `Esc` 退出链路，确保随时可无损保存底片或安全退出不卡死。

### 2. 截图水印开关、空心透明序号、浏览器多层 UI 吸附与贴图 1% 精细缩放打磨（`#402`、`#403`、`#393`，感谢 `@DarkDance007`、`@its-lis`、`@hbzyb`）
- **水印单一事实源与真正镂空空心序号（`#402`）**：统一收敛 `/capture/watermarkEnabled` 开关并自动清扫历史错键残留；修复空心序号内部误绘实心白底的问题，还原真正透明镂空效果，并在选区绘制阶段补齐幽灵光标预览。
- **浏览器与多层嵌套容器 UI 自动吸附重构（`#403`）**：重构层级窗口元素探测策略，在浏览器与现代多层桌面应用中精准吸附内层控件，并支持滚轮平滑按层级向上切换父容器。
- **桌面贴图 `Alt + 滚轮` 1% 零抢焦精细缩放（`#393`）**：彻底去除非焦点悬停缩放时的焦点抢夺，改用跨进程异步物理修饰键读取与原地单帧直通渲染，修复 `float32` 精度在 `102%` 处的步进卡死并确保 WindowKit 透明度钩子精准避让贴图。

### 3. Directory Opus 与 RustyFiles 活动目录探测及搜索路径双击定位（`#408`、`#412`、`#291`，感谢 `@EyoungShieh1992`、`@Zhou-YuanHang` 及应用内反馈用户）
- **Directory Opus 文件夹内搜索（`#408`）**：当 Directory Opus（`dopus.lister`）处于前台时按下搜索快捷键，自动精准锁定当前激活面板目录作为搜索作用域。
- **RustyFiles 4 通道无阻塞活动目录探测（`#412`）**：全面打通 RustyFiles（Rust/GPUI）在文件对话框助手（`Ctrl + G`、自动切换、快速工具条）与文件夹内搜索中的目录识别（标题全路径 -> `RUSTYFILES_CONFIG_DIR` / AppData 增量缓存 `session`/`toml` 与多标签标题消歧 -> 有界 UIA 面包屑拼接 -> GlobalAtom / CWD 兜底）。
- **搜索结果双击「所在目录」列直达并高亮文件（`#291`）**：在全局搜索结果列表中双击「所在目录」列，将直接打开资源管理器对应文件夹并自动定位高亮选中该目标文件。

### 4. 鼠标手势三项强力进化：全局继承覆写、一步静默 OCR 与 `$1` 自由形状轨迹库（`#291`，感谢应用内反馈用户）
- **应用规则自动继承全局 + 优先覆写 + 精准屏蔽**：为特定应用配置手势时默认自动继承全部全局手势，支持按单条手势覆写为应用专属动作，或显式禁用某条全局手势且绝不回退执行全局动作；设置页同步展示继承/覆写/屏蔽状态徽章。
- **内置命令新增「一步框选 OCR 并复制」（`#59`）**：手势、触发角与键盘映射的内置命令选择器中直接提供「一步框选 OCR 并复制」，一次框选即可静默识别并自动写入剪贴板。
- **开放 32 点 `$1` 几何与自定义手绘自由形状库**：设置页新增自由形状轨迹管理与手绘画板，内置圆形、方形、三角形、对勾、Z 形、Alpha 等 6 类几何模板，并支持手绘录制和绑定专属自由形状手势。

### 5. 动作流零体积脚本化与键盘映射多步宏/模板增强（`#404`、`#384`、`#115`，感谢 `@EyoungShieh1992`、`@studentluo`、`@flyerhe-max`）
- **动作流命名转换、内联 Lua 5.5 沙箱与 UTF-8 静默外部脚本管道（`#404`）**：新增 `camelCase` / `snake_case` / `PascalCase` / `kebab-case` / `CONSTANT_CASE` 五项标识符命名转换步骤、内置 Lua 5.5 在线脚本编辑器，以及 0 安装包体积膨胀的 UTF-8 静默外部脚本管道（自动探测复用本机已安装的 `pwsh` / `powershell` / `node` / `python` / `ahk`，无黑框闪屏，配齐 Job Object 进程树超时强杀与临时文件回退）。
- **键盘映射多行模板无损粘贴、多步键序宏与联动动作流（`#384`、`#115`）**：键盘映射支持包含 `{{date}}` / `{{time}}` / `{{datetime}}` 变量的多行文本模板（自动保存并无损恢复用户原有剪贴板）、多步按键/文本/延时组合宏回放，以及一键直接绑定触发任意动作流。

### 6. 设置页全局搜索导航体验修复与统计页版本同步
- **修复设置页全局搜索态点击左侧导航无反应**：彻底解决在设置中心全局搜索状态下点击左侧任意菜单项时、输入框旧关键词在下一帧反写导致右侧停留在搜索结果的交互问题；现在点击左侧菜单会自动清空搜索框并立即切换至目标页面。
- **官网公开统计页版本分布校准**：优化版本聚合与展示策略，确保新发布版本及时准确呈现在 `tools3000.org/stats.html`。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.14-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.14-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
