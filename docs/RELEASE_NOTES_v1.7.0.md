# Tools3000 v1.7.0 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.0** (compared against **v1.6.45**). This milestone release transitions the entire Tools3000 desktop interface to a **100% pure-native C++20 + Rust GPUI architecture** with zero WebView2 runtime overhead, introduces a native **To Do** manager with Microsoft To Do sync and a standalone **Multi-Engine Translator Window**, brings comprehensive upgrades across **File Search**, **Screen Capture / Pin / GIF Playback**, **OCR Workbench & VLM Vision**, **Mouse Gestures & Hot Corners**, **QuickLook**, **Tray Menu**, and **16-language localization (with full Arabic RTL layout)**, and resolves 20 high-priority community issues:

1. **Pure-Native GPUI 0.3 Desktop Architecture & Hotkey Safety Guardrails (Zero WebView2)** *(Thanks to [@KrisShin](https://github.com/KrisShin) in [#233](https://github.com/yuan278501381/Tools3000/issues/233))*
   - Completely retired Microsoft Edge WebView2 across Settings, File Search, QuickLook, Tray Menu, Super Panel, To Do, and the new Translator window, delivering instant GPU-accelerated launch, lower steady-state memory usage, and automatic idle memory reclaim (`Settings -> Insights -> Memory Policy`).
   - Unified all desktop surfaces under 5 Windows 11 native materials (**Mica**, **Mica Alt**, **Acrylic** with calibrated luminous light frost, **Warm Paper**, and **Solid Porcelain**), 6 gemstone accent colors, per-monitor ICC color management, and real-time cross-window theme synchronization.
   - Added tiered **Global Hotkey Safety Guardrails** across all hotkey recorders to prevent accidental hijacking of common shortcuts such as `Ctrl+F`, `Ctrl+C`, or `Ctrl+S`, and eliminated occasional blue title-bar artifacts across Alt+Tab Quick Switch, Clipboard History, Layout Hub, and Workspace Manager on Windows 10, Windows Server, and RDP sessions.

2. **Built-In Native To Do & Microsoft To Do Sync**
   - Added a fast, standalone native **To Do** workspace (`Alt+Shift+D`) featuring My Day, Important, Planned, custom lists, steps/subtasks, due dates & reminder alerts, compact drawer layout, and lossless Microsoft To Do import/sync.

3. **Everything-Grade File Search, Web Search & Drag-to-Reorder Ranking** *(Thanks to [@didiboom](https://github.com/didiboom) in [#232](https://github.com/yuan278501381/Tools3000/issues/232), [@tqtxk](https://github.com/tqtxk) in [#249](https://github.com/yuan278501381/Tools3000/issues/249), [@yimingqiu](https://github.com/yimingqiu) in [#234](https://github.com/yuan278501381/Tools3000/issues/234), and [@dsyrock](https://github.com/dsyrock) in [#227](https://github.com/yuan278501381/Tools3000/issues/227))*
   - Upgraded File Search with full Everything-style query syntax, customizable **Web Search** engines (built-in + custom URL templates), **drag-to-reorder** 6-category result priority (Apps, System Settings & Commands, Folders, Files, Bookmarks, Web Search), explicit on-demand full-text mode, and a clean **Empty Input** selector (`All Files` vs `Start Page`).
   - Fixed rapid consecutive search hotkey toggling (`Alt+Space` / `Ctrl+Space` without IME interference), supported external cross-PC keyboard/mouse injection tools such as oink for double-Ctrl activation, and hardened portable/service index cache persistence across restarts.

4. **Screen Capture, Markup, Pin Windows, GIF Playback & Capture History** *(Thanks to [@wenfazheng](https://github.com/wenfazheng) in [#248](https://github.com/yuan278501381/Tools3000/issues/248), [@sky9639](https://github.com/sky9639) in [#221](https://github.com/yuan278501381/Tools3000/issues/221), [@chenxulanyu](https://github.com/chenxulanyu) in [#230](https://github.com/yuan278501381/Tools3000/issues/230), [@fiveiiii](https://github.com/fiveiiii) in [#240](https://github.com/yuan278501381/Tools3000/issues/240), and [@USERBAIPENG](https://github.com/USERBAIPENG) in [#247](https://github.com/yuan278501381/Tools3000/issues/247))*
   - **Capture & Precision Markup**: Introduced panoramic **Scrolling Capture** with live scroll-strip preview and in-place trimming, non-intrusive **Delayed Capture** countdown ring, customizable filename templates (`{date}`, `{time}`, `{app}`, `{window}`, `{seq}` with live preview), quick full-screen/window direct-save hotkeys, double-click exact `W×H` dimension editing & presets, **Freehand Brush** mode for Mosaic/Blur/AI Inpaint, and a local non-destructive **Stroke Eraser** with 50-step Undo/Redo.
   - **Pin Windows & Animated GIF**: Added **Pin Recycle Bin** (`Shift+F3` to restore closed pins), standard OLE **Drag-Out File** (`Ctrl+Drag` or handle to drop PNG/GIF directly into chat/browser apps), `rgb()/rgba()` & `hsl()/hsla()` color swatch pins, in-pin pixel color picker (`C`) and local crop (`K` with `Ctrl+Z` undo), native multi-frame **Animated GIF Pin Playback** (with one-click pinning from recorder/studio export), fixed multi-pin Z-order stacking, and added an independent **Pin Shadow** toggle.
   - **Reliability & History**: Fixed `F1` capture crash inside Excel/spreadsheets, added automatic **HDR-to-SDR tone mapping**, and upgraded **Capture History** with bounded persistence (up to 120 MB, coordinated with Auto-Copy/Auto-Save policies), source app/window metadata, starred favorites exempt from eviction, and one-click re-markup.

5. **Standalone Multi-Engine Translator, OCR Workbench, VLM Vision & Viewer OCR** *(Thanks to [@Yafine](https://github.com/Yafine) in [#250](https://github.com/yuan278501381/Tools3000/issues/250), [@swsungit](https://github.com/swsungit) in [#228](https://github.com/yuan278501381/Tools3000/issues/228), [@VioletPR3080](https://github.com/VioletPR3080) in [#245](https://github.com/yuan278501381/Tools3000/issues/245), and [@justinzhuying](https://github.com/justinzhuying) in [#220](https://github.com/yuan278501381/Tools3000/issues/220))*
   - **Native Multi-Engine Translator Window (`Alt+Shift+T`)**: Added a standalone GPUI translator with free-text input, clipboard auto-listen, parallel 1–4 engine side-by-side comparison, native **Anthropic Claude** support, 6 AI prompt presets + custom **Glossary**, word dictionary cards, offline system **TTS speech**, translation history & vocabulary vault (with CSV / Anki `.txt` export), plus opt-in on-demand **Selection Translate Floating Icon** and **Triple-Space In-Place Translation**.
   - **OCR Workbench, VLM & In-Place Image Translate**: Upgraded the OCR workbench with **Table Markdown copy & CSV export**, in-place character selection, secondary ROI re-OCR, **Multimodal VLM Vision OCR** (for LaTeX formulas, complex tables, and handwriting), text cleanup/regex bar, drag-and-drop image OCR, and 20-entry OCR history. In-place image translation now supports one-click **Copy / Save Translated Image**, hold `Space` to peek at the original image, and double-click any translated block for instant live text editing. Added one-click **OCR (`Ctrl+Shift+O`)** directly inside the built-in **Picasa Image Viewer**.
   - **Offline Models & Reliability**: Improved offline OCR speed with 10-minute GPU auto-recovery cooldown, unified **Offline Model Direct Links & Local Import** (`.onnx`, folder, or `.zip`), enhanced **Silent Copy OCR** (`Shift+Click`), and fixed browser selection translation.

6. **Mouse Gestures, Hot Corners, Clipboard, QuickLook, Dialog Enhancer & 16-Language Localization** *(Thanks to [@its-lis](https://github.com/its-lis) in [#246](https://github.com/yuan278501381/Tools3000/issues/246), [@VioletPR3080](https://github.com/VioletPR3080) in [#244](https://github.com/yuan278501381/Tools3000/issues/244), [@Toum1n](https://github.com/Toum1n) in [#243](https://github.com/yuan278501381/Tools3000/issues/243), [@Pneuma-X](https://github.com/Pneuma-X) in [#236](https://github.com/yuan278501381/Tools3000/issues/236), [@jasonz3157](https://github.com/jasonz3157) in [#229](https://github.com/yuan278501381/Tools3000/issues/229), and [@Yafine](https://github.com/Yafine) in [#218](https://github.com/yuan278501381/Tools3000/issues/218))*
   - **Mouse Gestures & Hot Corners**: Added **Rocker Gestures** (`RButton+LClick` / `LButton+RClick`), modifier temporary bypass (`Alt`/`Shift`/`Ctrl`), timed pause countdown & ignore-next-gesture, **Window Title** wildcard/regex scoping, `.t3kgesture.json` profile import/export, direct Unicode text typing (`SendText`, zero clipboard pollution), 3-position trajectory HUD (`Bottom` / `Center` / `Cursor`), interactive **Gesture Practice & Hit-Test Sandbox**, a **Disabled / No Action** rule to mask global gestures in specific apps, a native **Screen Crosshair Window Picker**, and **Run / Shell / Lua** actions for Hot Corners.
   - **Clipboard, QuickLook & Dialog Enhancer**: Raised Clipboard History retention to 5,000 items with optional **Deduplication** and **Promote on Paste**; rebuilt **QuickLook** in pure native GPUI with restored native Office/PPTX preview and **Coodesker** desktop support; added **WinRAR** extract path auto-sync; redesigned the **Bento Tray Menu** and **Mechanical Keyboard Heatmap**.
   - **Updater & Localization**: Hardened portable vs. installer auto-update rollback safety, and delivered complete 16-language localization including native **Arabic (RTL)** layout mirroring and custom language pack support.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.7.0-Setup.exe` / `Tools3000-v1.7.0-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.0**（以已正式发布的 **v1.6.45** 为对比基线）。这是 Tools3000 的里程碑大版本：全套桌面界面彻底告别 WebView2 全面迈入**纯原生 C++20 + Rust GPUI 架构**，新增原生**待办清单（To Do）**与**独立多引擎翻译窗口**，全面跃升**全局搜索、截图/标注/贴图/动图播放、OCR 工作台与 VLM 识图、鼠标手势与触发角、QuickLook、托盘菜单与 16 国语言（含阿拉伯语 RTL 镜像）**体验，并集中闭环解决了 20 项社区高优反馈：

### 1. 纯原生 GPUI 0.3 桌面底座与全仓快捷键安全护栏：彻底告别 WebView2（感谢 [@KrisShin](https://github.com/KrisShin) 反馈 [#233](https://github.com/yuan278501381/Tools3000/issues/233)）
- **零 WebView2 依赖**：设置中心、文件搜索、空格预览（QuickLook）、托盘菜单、超级面板、待办清单与全新独立翻译窗全部采用 Rust GPUI 纯原生 GPU 渲染，冷启秒开、常驻内存显著降低，支持「智能退场归零」等四级内存策略（`设置 -> 洞察与关于 -> 内存策略`），安装包自动清理旧版 WebView2 残留。
- **全站 5 档原生材质与 6 色宝石主题**：统一支持 **云母轻透 / 深层云母 / 磨砂亚克力（针对浅色模式校准为清透乳白磨砂，压在深色壁纸或终端上不发灰发脏）/ 护眼暖纸 / 纯净瓷纸**，支持跨多屏 ICC 色彩管理与全窗口深浅色/强调色/材质实时同步。
- **快捷键防误绑分级护栏与旧系统零蓝条**：全仓快捷键录入新增高危基础键安全护栏，防止无意绑定 `Ctrl+F`、`Ctrl+C`、`Ctrl+S` 等系统高频快捷键；全面根治 Windows 10、Windows Server 及远程桌面环境下 Alt+Tab 快速切窗、历史剪贴板、布局中心与工作区窗口偶现顶部蓝色标题栏条的问题。

### 2. 全新原生待办清单（To Do）与 Microsoft To Do 同步
- 新增独立原生**待办清单**模块（`Alt+Shift+D`），支持「我的一天 / 重要 / 已计划 / 自定义清单」、子步骤拆解、截止日期与后台准点提醒、窄窗紧凑抽屉模式，以及 Microsoft To Do 原序无损导入与同步。

### 3. Everything 级全局搜索、网页搜索与拖拽排序（感谢 [@didiboom](https://github.com/didiboom) [#232](https://github.com/yuan278501381/Tools3000/issues/232)、[@tqtxk](https://github.com/tqtxk) [#249](https://github.com/yuan278501381/Tools3000/issues/249)、[@yimingqiu](https://github.com/yimingqiu) [#234](https://github.com/yuan278501381/Tools3000/issues/234)、[@dsyrock](https://github.com/dsyrock) [#227](https://github.com/yuan278501381/Tools3000/issues/227)）
- **交互与能力全面升维**：支持完整 Everything 检索语法、内置及自定义**浏览器网页搜索**、**6 类搜索结果原生拖拽排序**（应用程序 / 系统设置与命令 / 文件夹 / 文件 / 浏览器书签 / 网页搜索）、按需显式全文检索防卡顿，以及清晰的「空输入行为（显示全盘文件 / 空态启动页）」分段设置。
- **热键与缓存深度修复**：根治连续快按 `Alt+Space` / `Ctrl+Space` 触发白屏或与输入法冲突的问题；兼容 oink 等跨机键鼠软件的双击 Ctrl 呼出；加固便携版与服务版索引缓存落盘与增量恢复，搜索服务继续严格保持按需启动。

### 4. 截图、专业标注、贴图与动图播放、截图历史全维升级（感谢 [@wenfazheng](https://github.com/wenfazheng) [#248](https://github.com/yuan278501381/Tools3000/issues/248)、[@sky9639](https://github.com/sky9639) [#221](https://github.com/yuan278501381/Tools3000/issues/221)、[@chenxulanyu](https://github.com/chenxulanyu) [#230](https://github.com/yuan278501381/Tools3000/issues/230)、[@fiveiiii](https://github.com/fiveiiii) [#240](https://github.com/yuan278501381/Tools3000/issues/240)、[@USERBAIPENG](https://github.com/USERBAIPENG) [#247](https://github.com/yuan278501381/Tools3000/issues/247)）
- **截图与专业标注升级**：新增锤子式实时**全景滚动长截图**卷轴控制台、不抢焦圆形倒计时**延时静态截图**、自定义自动保存**文件名模板**（支持 `{date}/{time}/{app}/{window}/{seq}` 与实时预览）及一键全屏/当前窗口直存热键；截图顶部尺寸胶囊支持双击原地精确输入 `W×H` 与常用像素预设；马赛克/高斯模糊/AI 智能消除支持「矩形框 / 自由画笔涂抹」双模式与粗细调节；新增画笔**局部无损橡皮擦**（50 步撤销/重做）。
- **贴图与多帧 GIF 动图播放**：新增**贴图回收站**（`Shift+F3` 一键找回误关贴图）、贴图原生 **OLE 拖出 PNG/GIF 文件**（拖动手柄或 `Ctrl+左键` 直甩微信/浏览器）、`rgb()/rgba()` 与 `hsl()/hsla()` 剪贴板色卡贴图、贴图内按 `C` 取色与按 `K` 局部二次裁剪（可撤销），以及原生多帧 **GIF 动图循环贴图播放**（录屏与演播室导出 GIF 后可一键贴图播放）；修复多张贴图层级错乱，新增全局与单张贴图独立的**贴图阴影开关**。
- **稳态、HDR 与截图历史升级**：彻底修复 Excel / 表格软件按 `F1` 截图闪退；新增 **HDR 屏幕与 HDR 视频自动色调映射**；「重启后保留截图历史」（上限 120MB，与自动复制/自动保存策略联动、关闭即刻零残留清盘）新增**来源应用/窗口记录、星标收藏（免淘汰）、按应用筛选及历史一键再标注**。

### 5. 全新独立多引擎翻译窗、OCR 工作台、VLM 识图与看图器识字（感谢 [@Yafine](https://github.com/Yafine) [#250](https://github.com/yuan278501381/Tools3000/issues/250)、[@swsungit](https://github.com/swsungit) [#228](https://github.com/yuan278501381/Tools3000/issues/228)、[@VioletPR3080](https://github.com/VioletPR3080) [#245](https://github.com/yuan278501381/Tools3000/issues/245)、[@justinzhuying](https://github.com/justinzhuying) [#220](https://github.com/yuan278501381/Tools3000/issues/220)）
- **原生独立多引擎翻译窗口（`Alt+Shift+T`）**：支持自由输入互译、剪贴板自动监听、1~4 家引擎并排对照、原生 **Anthropic Claude** 支持、6 档 AI 翻译场景预设与专业术语表（Glossary）、单词音标词典卡、离线系统语音（TTS）朗读，以及翻译历史与生词本管理（支持导出 CSV 与 Anki 记忆卡片）；新增默认关闭零常驻负载的可选**划词译图标浮标**与**输入框三连空格就地翻译替换**。
- **OCR 工作台、VLM 识图与原位译图**：工作台支持**表格一键复制 Markdown / 导出 CSV**、原位字符级划词、窗内二次局部框选重识、**多模态 VLM 视觉识图**（精准还原 LaTeX 数学公式、复杂合并表与手写内容）、去空行/正则文本净化栏、拖放图片识字与 20 条识别历史回溯；原位图片翻译新增一步**复制译图 / 保存译图**、按住 `Space` 实时透视原图对比及双击单个译文块原位即时校对；内置 **Picasa 看图器**新增底栏按钮、右键菜单与 `Ctrl+Shift+O` 一键送入 OCR 识字。
- **离线模型管理与提速自愈**：优化离线 OCR 性能并将 GPU 异常回退升级为 10 分钟自动冷却恢复（支持一键复位）；统一提供全仓 OCR 与 AI 消除模型官方直链与本地 `.onnx`/目录/`.zip` 一键导入；完善静默复制识字（支持截图栏 `Shift+左键`）并修复浏览器划词翻译与英译中识别。

### 6. 鼠标手势与触发角全面升维、剪贴板、QuickLook、WinRAR 同步与 16 国语言全球化（感谢 [@its-lis](https://github.com/its-lis) [#246](https://github.com/yuan278501381/Tools3000/issues/246)、[@VioletPR3080](https://github.com/VioletPR3080) [#244](https://github.com/yuan278501381/Tools3000/issues/244)、[@Toum1n](https://github.com/Toum1n) [#243](https://github.com/yuan278501381/Tools3000/issues/243)、[@Pneuma-X](https://github.com/Pneuma-X) [#236](https://github.com/yuan278501381/Tools3000/issues/236)、[@jasonz3157](https://github.com/jasonz3157) [#229](https://github.com/yuan278501381/Tools3000/issues/229)、[@Yafine](https://github.com/Yafine) [#218](https://github.com/yuan278501381/Tools3000/issues/218)）
- **鼠标手势与触发角专业升级**：新增**双键摇杆手势**（按住右键点左键 / 按住左键点右键）、**修饰键临时放行**（游戏/设计软件按住 `Alt`/`Shift`/`Ctrl` 临时让出右键）、定时暂停倒计时与单次忽略、**窗口标题**通配/正则生效规则、`.t3kgesture.json` 配置独立导入导出、零剪贴板污染**直接键入固定文本（`SendText`）**、轨迹提示 HUD 三方位定位（底部/居中/跟随光标）、内置交互式**手势练习与命中试画沙盒**、特定应用屏蔽全局手势的「禁用 / 无动作」规则、原生屏幕准星抓窗器，以及触发角运行程序 / 命令行 / Lua 脚本扩展。
- **剪贴板、QuickLook 与对话框助手**：历史剪贴板默认保留上限提升至 5,000 条并新增**去重**与**粘贴后置顶**开关；**QuickLook 空格预览**纯原生 GPUI 重构，恢复 PPTX / Office 原生排版预览并全面兼容**酷呆桌面（Coodesker）**；新增 **WinRAR** 解压目录切窗自动同步；重塑 Bento 托盘右键菜单、3D 实体键帽、物理机械键盘热力图与工作区吸顶预览舞台。
- **在线更新与 16 语种生态**：修复安装痕迹与便携标记共存时的在线更新异常，升级便携版两阶段原子备份回滚；全套界面完成 16 国语言深度校对与阿拉伯语原生 RTL 逻辑镜像，支持导入/导出自定义语言包。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.0-Setup.exe` 直接运行覆盖安装（自动清理旧版 WebView2 残留）；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.0-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
