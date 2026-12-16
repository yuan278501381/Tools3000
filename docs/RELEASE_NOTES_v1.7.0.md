# Tools3000 v1.7.0 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.0** (compared against **v1.6.45**). This milestone release transitions the entire Tools3000 desktop interface to a **100% pure-native C++20 + Rust GPUI architecture** with zero WebView2 runtime overhead, introduces a native **To Do** manager with Microsoft To Do sync, overhauls **File Search**, **Scrolling Capture**, **QuickLook**, **Tray Menu**, and **16-language localization (with full Arabic RTL layout)**, and resolves 20 high-priority community issues:

1. **Pure-Native GPUI 0.3 Desktop Architecture (Zero WebView2 Runtime)** *(Thanks to [@KrisShin](https://github.com/KrisShin) in [#233](https://github.com/yuan278501381/Tools3000/issues/233))*
   - Completely retired Microsoft Edge WebView2 across Settings, File Search, QuickLook, Tray Menu, Super Panel, and To Do, delivering instant GPU-accelerated launch, lower steady-state memory usage, and automatic idle memory reclaim (`Settings -> Insights -> Memory Policy`).
   - Unified all 6 desktop surfaces under 5 Windows 11 native materials (**Mica**, **Mica Alt**, **Acrylic** with calibrated luminous light frost, **Warm Paper**, and **Solid Porcelain**), 6 gemstone accent colors, per-monitor ICC color management, and real-time cross-window theme synchronization.
   - Eliminated occasional blue title-bar artifacts across Alt+Tab Quick Switch, Clipboard History, Layout Hub, and Workspace Manager on Windows 10, Windows Server, and RDP sessions.

2. **Built-In Native To Do & Microsoft To Do Sync**
   - Added a fast, standalone native **To Do** workspace (`Alt+Shift+D`) featuring My Day, Important, Planned, custom lists, steps/subtasks, due dates & reminder alerts, compact drawer layout, and lossless Microsoft To Do import/sync.

3. **Everything-Grade File Search, Web Search & Drag-to-Reorder Ranking** *(Thanks to [@didiboom](https://github.com/didiboom) in [#232](https://github.com/yuan278501381/Tools3000/issues/232), [@tqtxk](https://github.com/tqtxk) in [#249](https://github.com/yuan278501381/Tools3000/issues/249), [@yimingqiu](https://github.com/yimingqiu) in [#234](https://github.com/yuan278501381/Tools3000/issues/234), and [@dsyrock](https://github.com/dsyrock) in [#227](https://github.com/yuan278501381/Tools3000/issues/227))*
   - Upgraded File Search with full Everything-style query syntax, customizable **Web Search** engines (built-in + custom URL templates), **drag-to-reorder** 6-category result priority (Apps, System Settings & Commands, Folders, Files, Bookmarks, Web Search), explicit on-demand full-text mode, and a clean **Empty Input** selector (`All Files` vs `Start Page`).
   - Fixed rapid consecutive search hotkey toggling (`Alt+Space` / `Ctrl+Space` without IME interference), supported external cross-PC keyboard/mouse injection tools such as oink for double-Ctrl activation, and hardened portable/service index cache persistence across restarts.

4. **Screen Capture, Scrolling Capture, Pin Windows & Persistent Capture History** *(Thanks to [@wenfazheng](https://github.com/wenfazheng) in [#248](https://github.com/yuan278501381/Tools3000/issues/248), [@sky9639](https://github.com/sky9639) in [#221](https://github.com/yuan278501381/Tools3000/issues/221), [@chenxulanyu](https://github.com/chenxulanyu) in [#230](https://github.com/yuan278501381/Tools3000/issues/230), [@fiveiiii](https://github.com/fiveiiii) in [#240](https://github.com/yuan278501381/Tools3000/issues/240), and [@USERBAIPENG](https://github.com/USERBAIPENG) in [#247](https://github.com/yuan278501381/Tools3000/issues/247))*
   - Introduced a live panoramic **Scrolling Capture** scroll-strip console with in-place top/bottom trimming and direct delivery.
   - Fixed crash when pressing `F1` to capture inside Excel/spreadsheets, added automatic **HDR-to-SDR tone mapping** so HDR monitors and videos no longer wash out, fixed multi-pin Z-order stacking, and added an independent **Pin Shadow** toggle (global and per-pin right-click menu).
   - Added bounded **Persist Capture History Across Restarts** (up to 120 MB internal cache, immediately cleared on disable) properly coordinated with **Auto-Copy** and **Auto-Save** policies so plain confirmations never secretly store history when both output toggles are turned off.

5. **OCR Speed & Offline Model Direct Import, Silent Copy & Browser Translation** *(Thanks to [@Yafine](https://github.com/Yafine) in [#250](https://github.com/yuan278501381/Tools3000/issues/250), [@swsungit](https://github.com/swsungit) in [#228](https://github.com/yuan278501381/Tools3000/issues/228), [@VioletPR3080](https://github.com/VioletPR3080) in [#245](https://github.com/yuan278501381/Tools3000/issues/245), and [@justinzhuying](https://github.com/justinzhuying) in [#220](https://github.com/yuan278501381/Tools3000/issues/220))*
   - Improved offline OCR throughput and replaced permanent CPU lockout with automatic 10-minute cooldown recovery and one-click GPU reset.
   - Added a unified **Offline Model Direct Links & Local Import** panel (`.onnx`, folder, or `.zip`) for all OCR and AI inpaint models, enhanced **Silent Copy OCR** (including `Shift+Click` on the capture OCR button), and fixed browser selection translation and English-to-Chinese detection.

6. **Clipboard, QuickLook, Dialog Enhancer, Gestures, Workflows & 16-Language Localization** *(Thanks to [@its-lis](https://github.com/its-lis) in [#246](https://github.com/yuan278501381/Tools3000/issues/246), [@VioletPR3080](https://github.com/VioletPR3080) in [#244](https://github.com/yuan278501381/Tools3000/issues/244), [@Toum1n](https://github.com/Toum1n) in [#243](https://github.com/yuan278501381/Tools3000/issues/243), [@Pneuma-X](https://github.com/Pneuma-X) in [#236](https://github.com/yuan278501381/Tools3000/issues/236), [@jasonz3157](https://github.com/jasonz3157) in [#229](https://github.com/yuan278501381/Tools3000/issues/229), and [@Yafine](https://github.com/Yafine) in [#218](https://github.com/yuan278501381/Tools3000/issues/218))*
   - **Clipboard History**: Raised default retention to 5,000 items and added optional **Deduplication** and **Promote on Paste** settings.
   - **QuickLook**: Rebuilt in pure native GPUI, restored native Office/PPTX preview handler rendering, and added full **Coodesker** desktop selection compatibility.
   - **Dialog Enhancer & Gestures**: Added **WinRAR** extract path auto-sync, added a native **Screen Crosshair Window Picker**, added a **Disabled / No Action** gesture option to suppress global gestures in specific apps, and redesigned the **Bento Tray Menu** and **Mechanical Keyboard Heatmap**.
   - **Updater & Localization**: Hardened portable vs. installer auto-update rollback safety, and delivered complete 16-language localization including native **Arabic (RTL)** layout mirroring and custom language pack support.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.7.0-Setup.exe` / `Tools3000-v1.7.0-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.0**（以已正式发布的 **v1.6.45** 为对比基线）。这是 Tools3000 的里程碑大版本：全套桌面界面彻底告别 WebView2 全面迈入**纯原生 C++20 + Rust GPUI 架构**，新增原生**待办清单（To Do）**与长截图全景卷轴控制台，重塑全局搜索、QuickLook、托盘菜单与 16 国语言（含阿拉伯语 RTL 镜像）体系，并集中闭环解决了 20 项社区高优反馈：

### 1. 纯原生 GPUI 0.3 桌面底座：彻底告别 WebView2，极速启动与极低内存（感谢 [@KrisShin](https://github.com/KrisShin) 反馈 [#233](https://github.com/yuan278501381/Tools3000/issues/233)）
- **零 WebView2 依赖**：设置中心、文件搜索、空格预览（QuickLook）、托盘菜单、超级面板与待办清单全部升级为 Rust GPUI 纯原生 GPU 渲染，冷启秒开、常驻内存显著降低，并支持「智能退场归零」等四级内存策略（`设置 -> 洞察与关于 -> 内存策略`）。安装包自动清理旧版 WebView2 残留文件。
- **全站 5 档原生材质与 6 色宝石主题**：统一支持 **云母轻透 / 深层云母 / 磨砂亚克力（针对浅色模式校准为清透乳白磨砂，压在深色壁纸或终端上不发灰发脏）/ 护眼暖纸 / 纯净瓷纸**，支持跨多屏 ICC 色彩管理与全窗口深浅色/强调色/材质实时同步。
- **彻底修复旧系统切窗蓝条**：全面根治 Windows 10、Windows Server 及远程桌面环境下 Alt+Tab 快速切窗、历史剪贴板、布局中心与工作区窗口偶现顶部蓝色标题栏条的问题。

### 2. 全新原生待办清单（To Do）与 Microsoft To Do 同步
- 新增独立原生**待办清单**模块（`Alt+Shift+D`），支持「我的一天 / 重要 / 已计划 / 自定义清单」、子步骤拆解、截止日期与后台准点提醒、窄窗紧凑抽屉模式，以及 Microsoft To Do 原序无损导入与同步。

### 3. Everything 级全局搜索、网页搜索与拖拽排序（感谢 [@didiboom](https://github.com/didiboom) [#232](https://github.com/yuan278501381/Tools3000/issues/232)、[@tqtxk](https://github.com/tqtxk) [#249](https://github.com/yuan278501381/Tools3000/issues/249)、[@yimingqiu](https://github.com/yimingqiu) [#234](https://github.com/yuan278501381/Tools3000/issues/234)、[@dsyrock](https://github.com/dsyrock) [#227](https://github.com/yuan278501381/Tools3000/issues/227)）
- **交互与能力全面升维**：支持完整 Everything 检索语法、内置及自定义**浏览器网页搜索**、**6 类搜索结果原生拖拽排序**（应用程序 / 系统设置与命令 / 文件夹 / 文件 / 浏览器书签 / 网页搜索）、按需显式全文检索防卡顿，以及清晰的「空输入行为（显示全盘文件 / 空态启动页）」分段设置。
- **热键与缓存深度修复**：根治连续快按 `Alt+Space` / `Ctrl+Space` 触发白屏或与输入法冲突的问题；兼容 oink 等跨机键鼠软件的双击 Ctrl 呼出；加固便携版与服务版索引缓存落盘与增量恢复，搜索服务继续严格保持按需启动。

### 4. 截图稳态、HDR 校色、长截图全景卷轴与截图历史持久化（感谢 [@wenfazheng](https://github.com/wenfazheng) [#248](https://github.com/yuan278501381/Tools3000/issues/248)、[@sky9639](https://github.com/sky9639) [#221](https://github.com/yuan278501381/Tools3000/issues/221)、[@chenxulanyu](https://github.com/chenxulanyu) [#230](https://github.com/yuan278501381/Tools3000/issues/230)、[@fiveiiii](https://github.com/fiveiiii) [#240](https://github.com/yuan278501381/Tools3000/issues/240)、[@USERBAIPENG](https://github.com/USERBAIPENG) [#247](https://github.com/yuan278501381/Tools3000/issues/247)）
- **全景滚动长截图**：新增锤子式实时全景预览卷轴与零切屏原位首尾裁切控制台。
- **四大高频痛点根治**：彻底修复在 Excel / 表格软件中按 `F1` 截图闪退的问题；新增 **HDR 屏幕与 HDR 视频自动色调映射**，告别截图发白刺眼；修复多张贴图相互遮挡与悬停层级错乱；新增独立**贴图阴影开关**（全局设置及单张贴图右键菜单均可独立控制）。
- **透明可控的截图历史持久化**：新增「重启后保留截图历史」（上限 120MB 内部 LRU 缓存，关闭时立即清理磁盘缓存做到零残留），并与「自动复制到剪贴板 / 同时自动保存到本地文件夹」严格联动——当两项输出均关闭时，常规确认截图不会私自写入历史或落盘。

### 5. OCR 提速自愈、全仓离线模型直链导入、静默识字与划词翻译（感谢 [@Yafine](https://github.com/Yafine) [#250](https://github.com/yuan278501381/Tools3000/issues/250)、[@swsungit](https://github.com/swsungit) [#228](https://github.com/yuan278501381/Tools3000/issues/228)、[@VioletPR3080](https://github.com/VioletPR3080) [#245](https://github.com/yuan278501381/Tools3000/issues/245)、[@justinzhuying](https://github.com/justinzhuying) [#220](https://github.com/yuan278501381/Tools3000/issues/220)）
- **OCR 引擎提速与防锁死**：优化离线模型缓存与超时心跳，将旧版永久回退 CPU 锁死升级为 10 分钟自动冷却恢复（支持设置页一键复位 GPU）。
- **离线直链与本地导入**：在「文本识别与翻译 -> 离线模型管理」全面提供 OCR 与 AI 消除模型官方直链复制与本地 `.onnx` / 目录 / `.zip` 一键导入。
- **静默识字与划词翻译**：完善「识别后静默直接复制到剪贴板」体验（支持截图栏 `Shift+左键` 单次静默识字复制）；修复浏览器划词翻译失效及英译中误判问题。

### 6. 剪贴板去重置顶、QuickLook、WinRAR 同步、手势与 16 国语言全球化（感谢 [@its-lis](https://github.com/its-lis) [#246](https://github.com/yuan278501381/Tools3000/issues/246)、[@VioletPR3080](https://github.com/VioletPR3080) [#244](https://github.com/yuan278501381/Tools3000/issues/244)、[@Toum1n](https://github.com/Toum1n) [#243](https://github.com/yuan278501381/Tools3000/issues/243)、[@Pneuma-X](https://github.com/Pneuma-X) [#236](https://github.com/yuan278501381/Tools3000/issues/236)、[@jasonz3157](https://github.com/jasonz3157) [#229](https://github.com/yuan278501381/Tools3000/issues/229)、[@Yafine](https://github.com/Yafine) [#218](https://github.com/yuan278501381/Tools3000/issues/218)）
- **历史剪贴板**：默认保留上限提升至 5,000 条，新增**去重**与**粘贴后置顶**开关。
- **QuickLook 空格预览**：纯原生 GPUI 重构，修复 PPTX / Office 原生排版预览缺失问题，全面兼容**酷呆桌面（Coodesker）**选中项实时预览。
- **对话框助手、手势与工作台**：新增 **WinRAR** 解压目录切窗自动同步；鼠标手势新增「禁用 / 无动作」以便在特定软件中精准屏蔽全局手势，并升级全系统原生屏幕准星抓窗器；重塑 Bento 托盘右键菜单、3D 实体键帽、物理机械键盘热力图与工作区吸顶预览舞台。
- **在线更新与 16 语种生态**：修复同时存在安装痕迹与便携标记时在线更新异常问题，升级便携版两阶段原子备份回滚；全套界面完成 16 国语言深度校对与阿拉伯语原生 RTL 逻辑镜像，并支持导入/导出自定义语言包。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.0-Setup.exe` 直接运行覆盖安装（自动清理旧版 WebView2 残留）；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.0-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
