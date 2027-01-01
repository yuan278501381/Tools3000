# Tools3000 v1.5.7（含当前分支全文搜索 v2）源码实证能力与边界审计档案

> **审计声明**：本文档所有结论 100% 依据本地仓库 `c:/repo/Tools3000` 真实源码（`VERSION` = `1.5.7`，分支 `perf/memory-commit-and-lazy-ocr`，HEAD `ddc4d24`）逐模块核查沉淀。严格区分**「已落地实证能力」**与**「明确尚未实现/不支持的边界」**，绝不夸大、绝不遗漏。

---

## 一、 总体架构与模块启停真相

- **版本与开源协议**：`v1.5.7` + 全文搜索引擎 v2（`ddc4d24`）；GNU GPL-3.0 协议（附 Windows / WebView2 链接豁免 `LICENSE-EXCEPTION.md`）；100% 免费开源、零广告、零账号、零遥测。
- **技术栈与跨架构**：C++20（Win32 / Direct2D / DirectComposition / WIC / OpenCV 4.12 / FFmpeg / WinML DirectML）+ Rust 独立静态库/独立进程（剪贴板存储、全文 SIMD 内核、CapsLayer 状态机、CLI/MCP 工具、Picasa 看图器、WindowKit + Slint 原生窗口引擎）+ React/TypeScript WebView2 设置/搜索/剪贴板/预览界面；源码支持 `x64` 与 `ARM64` 双架构；8 国语言原生 UI（`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`）。
- **微内核动态按需插件机制**（实证：`src/core/plugin/PluginManager.cpp`、`ui/src/config/routes.ts`、`src/core/ipc/MessageBridge.cpp`）：
  - **默认开启模块**：`capture`（含截图/标注/长截图/贴图/录屏/Studio/历史/OCR 与翻译）、`clipboard`、`gesture`（含鼠标手势与触发角）、`text_expander`、`search`、`dialog_enhancer`、`keycast`、`spotlight`。
  - **默认关闭（Opt-in · 0 进程 / 0 钩子 / 0 占用）模块**：`window_manager`（独立进程 `Tools3000_WindowKit.exe`）、`caps_layer`、`file_locksmith`、`picasa_viewer`（独立进程 `Tools3000_Picasa_Viewer.exe`）、`quick_look`（关闭时底层空格钩子 0ms 原生放行，与第三方 QuickLook 零冲突）、`remote_boost`。
  - **支持运行期热加载**：启动时跳过禁用的 DLL 不映射重型依赖（如 OpenCV/FFmpeg），运行期启用时支持动态热加载；支持安装版与真绿色便携版（含 Scoop Bucket 与 Winget 清单）。

---

## 二、 逐模块源码实证能力与未实现边界

### 1. 即时文件搜索、全文内容搜索 v2 与 CLI / MCP

**源码实证路径**：
- `src/service/MftParser.cpp`、`src/service/MftParserQuery.cpp`、`src/service/FileIndexStore.h`、`src/service/SearchExpression.h`、`src/service/SearchExpression.cpp`
- `src/service/content/ContentSearchEngine.cpp`、`src/service/content/ContentMatchUtils.h`、`src/service/content/IContentExtractor.h`、`src/service/content/PlainTextExtractor.cpp`、`src/service/content/ZipXmlExtractor.cpp`、`src/service/content/PdfExtractor.cpp`、`src/service/content/WindowsIFilterExtractor.cpp`、`src/service/content/PsdAiExtractor.cpp`、`src/service/content/DxfExtractor.cpp`、`src/service/rust_content/src/`
- `src/search/BrowserBookmarkIndex.h`、`src/search/InstalledAppIndex.h`、`src/search/SystemCommandCatalog.cpp`、`src/search/SearchPropertyExtractor.h`、`src/search/SearchPropertyExtractor.cpp`
- `src/cli/src/cli.rs`、`src/cli/src/mcp.rs`、`ui/src/SearchApp.tsx`

**已实现能力**：
1. **NTFS MFT 极速文件检索与生命周期契约**：
   - `Alt + Space`（支持自定义及双击修饰键）检索百万级 NTFS 文件，支持 USN Journal 增量实时监听（Live Watch）、3 档内存模式（最低支持闲置 0 MB 休眠）与 40 字节紧凑 `StoredFileRecord`。
   - 严格 `DEMAND_START` 服务契约：仅首次显式呼出搜索时启动，之后在本次 Windows 会话中跨主程序退出常驻，开机不自启。
   - 原生支持中文全拼与拼音首字母检索（`PinyinEngine`）、通配符 `*`/`?`、线性时间安全正则（`regex:`/`r:`）、布尔与/或/非、`size:`、`dm:`/`date:` 日期范围（`today`/`yesterday`/`thisweek`/`last7days`/`2026-09-01..2026-09-30`）、`file:`/`folder:`/`dir:`、`ext:`、`path:`、`parent:`/`p:`、`exact:`、`case:`、`pinyin:`/`nopy:`。
   - **v2 语义分类宏与零噪音作用域胶囊（`ddc4d24`）**：`SearchExpression` 内置 6 大语义宏（`doc:`/`pic:`/`video:`/`audio:`/`archive:`/`code:`，含中文别名如 `文档:`、`代码:`、全角冒号 `：` 自动归一化），共覆盖 150+ 扩展名；前端点击分类 Tab 转为输入框内嵌语义胶囊而非注入冗长 `ext:...` 字符串，支持退格一键卸载。
2. **多源聚合启动器能力**：
   - **已安装桌面应用 & UWP 应用（`app:`）**，带原生应用图标与运行频次统计（Open Count）。
   - **37 条系统极客命令（`cmd:`）**：涵盖 `env`、`services`、`devmgmt`、`ncpa`、`regedit`、`cmd`、`wt`、`powershell` 等中英拼音混合检索。
   - **零网络离线浏览器书签（`bm:` / `b:`）**：自动发现 Chrome / Edge / Brave / Vivaldi / Chromium 多 Profile 书签，并纯离线读取本地 Favicons SQLite 展示真实站点图标。
3. **全文内容搜索引擎 v2（`content:` / `c:` / `内容:` / `文档内容:`，`ddc4d24`）**：
   - 6 类内容提取器协作：`PlainTextExtractor`（含 `<=256KB` 非 RTF 小文件 `thread_local ReadFile` 零映射快路径 + Rust SIMD UTF-16/编码探测内核）、`ZipXmlExtractor`（DOCX/XLSX/PPTX/ODT/EPUB/OFD 等）、`PdfExtractor`、`WindowsIFilterExtractor`（老版 DOC/XLS/PPT/WPS 等）、`PsdAiExtractor`、`DxfExtractor`，并支持用户自定义扩展名与禁用扩展名。
   - **云占位零水合跳过**：在 `StoredFileRecord` 零内存增量下映射保存 `FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS`，内存层与全部提取器双重拦截，绝不意外拉起 OneDrive/iCloud 下载。
   - **快慢双车道 + AIMD 自适应并发**：纯文本与重型文档分离调度，机械硬盘（HDD）自动锁 2 线程 `BACKGROUND_BEGIN`；三方 SDK/构建缓存与 `.log`/`package-lock.json` 自动降权；4 档相关性分级（完整连续短语 1000 > 同行全词 750 > 跨行全词 450 > 词内子串 150）；支持真实 `scanned/total` 进度条与软暂停续扫、匹配行一键复制。
4. **视口惰性扩展属性列（`SearchPropertyExtractor`）**：
   - 按需懒提取 35+ 扩展列（如 `type`、`dimensions`/`width`/`height`/`aspectRatio`/`bitDepth`、PE `fileVersion`/`productVersion`/`company`、媒体 `duration`/`frameRate`/`audioBitRate`/`artist`/`album`、文档 `pageCount`/`wordCount`/`authors`、相机 EXIF `dateTaken`/`cameraModel`/`focalLength`/`isoSpeed`、哈希 `crc32`/`md5`/`sha256`、`owner`、`childCount`、任意 `System.*` 属性），内置 4096 项 LRU 与云占位保护。
5. **独立纯 Rust CLI & MCP Server（`tools3000-cli.exe`，~350 KB）**：
   - 子命令：`search`、`content`、`status`、`mcp`（兼容 NDJSON 与 Content-Length 双帧头，暴露 3 个只读工具 `search_files`、`search_content`、`get_index_status`），默认关闭需在设置中显式开启，强制剔除 `.ssh`/`.env`/浏览器凭证与私钥路径。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持 HTTP / ETP 局域网文件索引服务器**（Everything 专属网络共享协议）。
- `[NO]` **不支持基于磁盘属性的全库持久化预索引与全盘按 EXIF/媒体时长毫秒级过滤排序**（当前 `SearchPropertyExtractor` 为视口惰性提取，不将全部 EXIF/音频属性常驻索引库）。
- `[NO]` **不支持非 NTFS 文件系统（如 FAT32/exFAT/SMB 网络映射盘）的 MFT 实时枚举或完整文件夹监控索引**。
- `[NO]` **不支持 Everything 1.5 的重复文件查找算子（`dupe:`/`sizedupe:`）、高级宏定义书签语法、批量重命名工具与插件化启动器工作流（如 Listary/Flow Launcher 第三方插件生态）**。

---

### 2. 空格快速预览（内置 QuickLook）

**源码实证路径**：
- `src/ui/QuickLookWindow.h`、`src/ui/QuickLookWindow.cpp`、`src/ui/QuickLookNavigation.h`
- `src/main.cpp` (L2873–L3000)、`src/core/utils/WinUtils.cpp` (L2908–L2960)
- `src/core/utils/OfficeAndPdfPreview.h`、`src/core/utils/ArchivePreview.h`、`src/core/utils/DesignAndCadPreview.h`、`src/core/utils/FontPreview.h`、`src/core/utils/TextFilePreviewDecoder.h`

**已实现能力**：
- **默认关闭、零冲突开关**：模块 ID `quick_look`，关闭时钩子 0ms 放行空格键；开启后支持在 **Tools3000 搜索窗口**、**Windows 文件资源管理器（含 Win11 多标签）** 与 **Windows 桌面** 选中文件按 `Space`（搜索框前台亦支持 `Alt+Space`）即时预览，按 `Space` / `Esc` 关闭，支持方向键连续切换同级/搜索结果文件，隐藏后 15s 软冻结 + 90s 冷销毁三段式内存治理。
- **开箱内置格式覆盖（无需安装外部插件）**：
  - **图片与专业设计**：PNG/JPG/WebP/GIF/APNG/BMP/SVG/ICO/AVIF + 扩展 WIC/RAW（HEIC/HEIF/TIFF/TGA/DDS/JXL/DNG/CR2/CR3/NEF/ARW/ORF/RW2/RAF）、PSD/PSB 合成图与图层数、CorelDRAW (`.cdr`) 多页缩略、AI/EPS 矢量页。
  - **CAD 与 3D 模型**：原生 DXF 矢量解析（最高 30,000 实体与图层列表）、DWG/SLDPRT/SLDASM/SKP 快照预览、STL/OBJ 3D 网格采样（最高 50,000 三角面）交互预览。
  - **Office 与 PDF**：免装 Office 原生提取预览 DOCX/PPTX（含内嵌图片）与 XLSX（多 Sheet 表格，最多 24 Sheet x 200 行 x 64 列）、老式 DOC/XLS/PPT/RTF 降级提取、PDF 前 6 页渲染（含密码保护识别）。
  - **压缩包直览（`ArchivePreview`）**：零文件锁直读 ZIP/JAR/APK/WHL/NUPKG/VSIX/XPI/EPUB（ZIP64 EOCD <5ms）、TAR/TAR.GZ/TGZ/GZ 原生解析、7Z/RAR/TXZ/TBZ2/TZST（魔数探测 + Win11 `System32\tar.exe` 枚举，上限 2000 条目）。
  - **字体预览（`FontPreview`）**：免安装零锁解析 TTF/OTF/WOFF/WOFF2/TTC 元数据、可变轴与字形数，并将 TTC 无损抽离单字面流供 WebView2 实时试打字。
  - **代码/文本/Markdown/CSV**：256 KB 极速预览上限，自动编码解码、Markdown 渲染、CSV/TSV 表格、50+ 编程语言语法高亮与二进制 Hex Dump 兜底。
  - **音视频流式预览**：`BoundedFileIStream` 支持 HTTP Range/206 零拷贝流式播放 MP4/WebM/MKV/MOV/MP3/WAV/FLAC/AAC/M4A，并支持独立短命子进程 `--worker=media-probe` 对 AVI/WMV/FLV/RMVB/TS 等提取多帧缩略与编码信息。
  - **文件夹预览**：展示目录下前 50 项名称与大小。
  - **生态独有联动**：支持将预览图片直接一键转为桌面置顶贴图（Pin）。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持第三方 `.qlplugin` 社区插件扩展生态**。
- `[NO]` **不支持第三方文件管理器空格直连**（`WinUtils::isForegroundExplorerReadyForQuickLook` 仅支持 Windows Explorer / 桌面，不支持 Directory Opus、Total Commander、OneCommander、XYplorer、Files App 或第三方 Open/Save 对话框空格预览）。
- `[NO]` **PDF 与 Office 为有界轻预览而非全量高保真翻页阅读器**：源码中 PDF 渲染上限硬编码为前 6 页（`renderPdfPreviewPages(filePath, 6, 1240)`），XLSX 上限 200 行 x 64 列，DOCX/PPTX 为提取 Markdown 文本+内嵌图而非 1:1 原版排版渲染；文件夹仅枚举前 50 项且不递归统计文件夹总大小。
- `[NO]` **压缩包预览仅支持只读目录浏览，不支持在预览窗内单文件提取解压**。
- `[NO]` **缺少 QuickLook 4.5 新增的专业运维/开发专属查看器**：不支持 SQLite/LiteDB 数据库表预览、数字证书（`.pfx`/`.pem`/`.cer`）解析、Windows Minidump (`.dmp`)、Prefetch (`.pf`)、CHM 帮助文档、EPUB 富排版电子书阅读（目前 `.epub` 按 ZIP 归档目录展示）及 APK 权限元数据解析。
- `[NO]` **不支持预览窗独立 Pin 置顶后多窗口对照（仅支持将图片转为截图贴图）**。

---

### 3. 持久剪贴板历史（Clipboard）

**源码实证路径**：
- `src/clipboard/ClipboardManager.h`、`src/clipboard/ClipboardManager.cpp`、`src/clipboard/ClipboardNativeDrag.cpp`
- `src/clipboard/rust_clipboard/src/model.rs`、`src/clipboard/rust_clipboard/src/storage.rs`、`src/clipboard/rust_clipboard/src/store.rs`
- `src/ui/ClipboardWindow.cpp`

**已实现能力**：
- **纯 Rust 零依赖原子持久化存储**：`Alt + V` 呼出（支持托盘开关与自定义热键），基于 `history.t3k` 临时文件 `sync_all()` + 原子替换持久化，跨重启保留；支持配置最大条数（默认 500）、最大保留天数（默认 30 天）、单图上限（默认 16 MB）、单条文本及 HTML/RTF 上限 512 KB。
- **多格式捕获与识别**：文本、HTML/RTF 富文本（惰性落盘于 `blobs/`，可按原样或纯文本粘贴）、图片（PNG/DIB 后台编码落盘，0ms 阻塞 `Ctrl+C`）、文件列表、颜色值自动识别（`#RGB`/`#RRGGBB`/`#RRGGBBAA`/`rgb()` 色卡可视化）。
- **来源应用信息与原生交互**：提取并缓存来源进程友好名称与彩色原生图标；支持单选/多选（`Shift`/`Ctrl`）**有序合并粘贴**与批量删除；支持 `Alt + 1..9` 快捷直贴；支持**跨窗口原生拖拽粘贴**（兼容现代浏览器、CLI 终端、无边框应用与 AI IDE）；支持窗口位置三模式（跟随鼠标/记住上次/固定位置+锁定尺寸）。
- **分组、置顶与内联编辑**：支持置顶保护（免过期/清理）、最多 40 个自定义收藏分组（创建/重命名/删除/归类）、“其他分类隐藏已置顶条目”开关、条目文本内联编辑。
- **隐私与生态联动**：严格遵守 Windows 官方 3 项剪贴板隐私标志（`ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory` / `Clipboard Viewer Ignore`）+ 默认密码管理器黑名单（KeePass/1Password/Bitwarden 等）；图片条目可一键直连桌面贴图、离线 OCR 与原位翻译。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持局域网多机实时同步（Ditto Friends）或云端剪贴板历史漫游同步**（云备份模块仅备份应用配置，不同步实时剪贴板流）。
- `[NO]` **不支持自定义复制/粘贴自动化脚本引擎**（无类似 Ditto 的 ChaiScript `OnCopy` / `OnPaste` 钩子）。
- `[NO]` **不支持 Special Paste 文本变换菜单**（无转大小写、CamelCase、去换行、POSIX 路径转换、粘贴 GUID、仅 ASCII 等一键转换粘贴；仅支持“保留富文本 vs 纯文本粘贴”）。
- `[NO]` **不支持单条目绑定独立全局快捷键或命名粘贴（Named Paste），也不支持多级嵌套子分组**（分组为单层扁平结构，上限 40 组）。
- `[NO]` **本地历史数据库无独立密码加密**（仅普通二进制原子文件 + 依赖系统磁盘保护，不像 Ditto 3.25 集成 `SQLite3MultipleCiphers`）。
- `[NO]` **搜索为大小写不敏感子串过滤，不支持正则表达式/通配符搜索**。

---

### 4. 原生文本扩展器（Text Expander）

**源码实证路径**：
- `src/text_expander/TextExpanderTypes.h`、`src/text_expander/TextExpanderMatcher.h`、`src/text_expander/TextExpanderManager.cpp`
- `ui/src/pages/TextExpanderPage.tsx`

**已实现能力**：
- **零钩子按需架构与可视化 GUI**：在设置页内置规则管理、实时沙盒测试与 JSON 导入/导出；关闭时彻底卸载底层键盘钩子，零常驻内存。
- **双触发模式与 8 语种深度兼容**：
  - 支持 `Immediate`（敲完即展开）与 `Delimiter`（敲完按 `Space`/`Tab`/`Enter` 展开，且可选 `keepDelimiter` 是否保留触发分隔符），采用最长触发词优先匹配（缓冲上限 64 字符）。
  - **独有中日韩全角/半角智能等价**：默认 `fullwidthSensitive = false`，中文输入法标点模式下敲出 `；date`、`。sig` 等全角符号与同键位中文标点自动等价识别，并覆盖拉丁重音、俄语西里尔与韩文词首边界保护。
- **14/15 类单遍动态宏展开（免疫剪贴板递归注入）**：
  - `{{date}}`、`{{date_compact}}`、`{{date_slash}}`、`{{date+Nd}}` / `{{date-Nd}}`（支持 +/-36500 天公历精确偏移）、`{{time}}`、`{{time_sec}}`、`{{datetime}}`、`{{weekday}}`（8 国语言本地化星期名）、`{{clipboard}}`、`{{clipboard_trim}}`、`{{cursor}}`（精准计算 UTF-16 代理对与 `\r\n` 左移步数）、`{{uuid}}`（BCrypt 真随机 UUIDv4）、`{{timestamp}}`（Unix 秒）、`{{user}}`（系统用户名）。
- **零剪贴板污染与安全防护**：展开注入时写入三项 Windows 官方剪贴板隐私标志（不污染 `Win+V` 与 Tools3000 剪贴板历史）并在 140ms 后自动还原原剪贴板；默认自动跳过密码管理器、远程桌面与系统凭据/UAC 弹窗（11 个内置进程 + 用户自定义排除名单）。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持交互式 Form 表单弹窗与 Choice 选择列表弹窗**（Espanso 杀手级特性）。
- `[NO]` **不支持 Shell 命令或外部脚本（Python/PowerShell/Lua）动态执行并将 stdout 注入文本**。
- `[NO]` **不支持正则表达式触发（Regex Matches）与大小写自动传播（`propagate_case`）**。
- `[NO]` **不支持按应用专属规则集（App-specific Matches）**（目前仅支持全局进程排除黑名单，不能实现“VS Code 与微信使用两套不同短语”）。
- `[NO]` **不支持 HTML / Markdown 富文本格式插入或图片插入**（仅纯文本展开）。
- `[NO]` **不支持全局片段模糊搜索弹窗（类似 Espanso `Alt+Space` Search Bar）与社区扩展包市场（Espanso Hub）**。
- `[NO]` **不支持 IANA 指定时区（`tz:`）与一键退格撤销展开（Backspace Undo）**。

---

### 5. 全局鼠标手势、触发角与 Lua 自动化

**源码实证路径**：
- `src/gesture/GestureAction.h`、`src/gesture/GestureEngine.h`、`src/gesture/GestureRecognizer.h`、`src/gesture/GestureInputPolicy.h`、`src/gesture/MouseHook.h`、`src/gesture/ScopeRule.h`、`src/gesture/HotCornerEngine.h`、`src/gesture/RadialMenuStyle.h`
- `src/core/lua/LuaEngine.h`、`src/core/lua/LuaEngine.cpp`

**已实现能力**：
- **高性能低级钩子与多触发键**：独立输入线程 + 4096 槽位无锁 `SpscRingBuffer` POD 数据包；支持右键、中键、侧键 1 (`X1`)、侧键 2 (`X2`) 及按需开启的左键/边缘触发，支持叠加 `Ctrl` / `Alt` / `Shift` 修饰键，支持按住触发键期间的滚轮手势（`WheelUp`/`WheelDown`）及屏幕四边（Top/Bottom/Left/Right Edge）滚轮/滑动手势（音量/亮度调节等）。
- **八方向 + 几何形状相似度混合识别**：支持 8 方向（U/D/L/R/UL/UR/DL/DR）实时拐点识别 + RDP 圆弧折叠 + 可调阈值（50%–100%）几何形状相似度兜底；支持 `instantExecute`（识别即触发无需松手）、涂抹/打圈反悔取消、**默认开启的划动中途停顿自动取消（400–2000ms）**、起始静止超时自动还原原生点击，以及 10 秒乱画彩蛋。
- **44 项内置命令 + 4 类动作**：
  - `SendKeys`、`BuiltinCommand`（0–43，覆盖窗口控制、置顶/透明度、虚拟桌面切换、选词 Web 搜索、划词快速翻译、截图/录屏/贴图、多媒体/亮度控制、呼出自定义径向轮盘 `ShowRadialMenu` 及 12 项 WindowKit 联动命令）、`RunProgram`（支持 `activate_or_run` / `toggle_or_run` / `always_new` 及按命令行 Profile / 窗口标题精准唤醒已有窗口如 Chrome 多 Profile）、`LuaScript`。
- **完整作用域规则与专业软件智能避让**：
  - `ScopeRuleEngine` 支持按窗口句柄、窗口类名、进程名（精确/通配符/正则）及桌面/任务栏配置 `Enable` / `Disable` / `UseProfile`（独立配置集）。
  - 默认内置全屏游戏自动绕行，并内置 **33 款专业 CAD / EDA / 3D 软件（AutoCAD/SolidWorks/UG/KiCad/Altium/Blender/Unity/Unreal 等）单右键 0ms 原生放行清单**（保留中键/侧键与副屏手势）。
- **屏幕触发角（`HotCornerEngine`）**：支持四角独立绑定命令、可调停留延迟（100–5000ms）、全屏免打扰、**默认开启多显示器拼接共享内角屏蔽**，并在拖拽/画手势/截图期间自动防误触。
- **Lua (sol2) 权限化脚本引擎**：暴露 `easy.*` 命名空间（`log`/`keyboard`/`mouse`/`clipboard`/`shell`/`window`/`screen`/`fs`/`http`/`ui`/`url`），支持 11 级细粒度权限位、交互授权确认与 5s 执行超时。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持触发角的“碰撞 / 点击 / 滚轮 / 画线 / 滑动”多模态触发**（`HotCornerEngine` 仅支持光标在角落驻留达到 `triggerDelayMs` 触发）。
- `[NO]` **不支持 WGestures 式的纯无按键“摩擦边（光标推向边缘反复摩擦触发）”**（仅支持边缘滚轮与按键+边缘滑动）。
- `[NO]` **不支持按键序列区分左右修饰键**（`KeyStroke` 使用统一 `MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN` 位掩码；`MouseHook` 修饰键同样为合并 `Ctrl/Alt/Shift`，不区分左右）。
- `[NO]` **不支持多按键和弦手势（如按住左键同时按右键划手势）**（追踪期间按下非当前触发键会触发 `cancelsGestureTracking` 立即取消）。
- `[NO]` **不支持将自定义菜单固定（Pin）在屏幕上长期停留**（内置为瞬态径向轮盘菜单 `ShowRadialMenu`，非可固定列表菜单）。
- `[NO]` **仅支持 Windows，无 macOS 跨平台同步**。

---

### 6. 按键可视化（Keycast）与鼠标聚光灯演示（Spotlight）

**源码实证路径**：
- `src/keycast/KeycastOverlay.h`、`src/keycast/KeycastStyle.h`、`src/keycast/KeycastOverlay.cpp`
- `src/ui/SpotlightOverlay.h`、`src/ui/CinemaZoomEngine.h`

**已实现能力**：
- **原生 Direct2D 按键可视化（`KeycastOverlay`）**：
  - 3 种过滤模式：`smart_shortcuts`（仅快捷键）、`with_single_modifiers`、`all_keys`（全键），另可独立开关功能键（`includeFunctionKeys`）。
  - 6 方位预设定位 + **`Alt + 左键` 任意位置自由拖拽定位持久化**，支持录屏选区内部自动停靠（`setDockingRegion`）与全屏游戏自动免打扰。
  - 视觉与动效定制：字号、胶囊不透明度（20–100%）、文字色、背景色、修饰键底色/透明度/自适应高对比文字色；支持首键/后续键独立微动效（`slide`/`pop`/`fade`/`none`）、同排连击合并（含微弹簧角标计数）、换行级联上推与消融退场。
- **鼠标聚光灯、电影级实时放大与点击/轨迹特效（`SpotlightOverlay` + `CinemaZoomEngine`）**：
  - 支持双击 `Ctrl`（三模式：经典聚光灯 / 电影级平滑实时放大 `1.25x–4.0x` 含 `Ctrl+滚轮` 调倍与光标跟随 / 电影放大+光环）及摇晃鼠标双轴防误触触发。
  - 支持 3 种聚光灯样式（向心引力/科技声纳/极简涟漪）、5 种鼠标左/中/右键分色点击水波纹（`sparkle_burst`/`ripple_ring`/`target_pulse`/`soft_glow`/`mac_zoom`）与 4 种鼠标流光轨迹（`sonar_pulses`/`stardust_orbs`/`aurora_ribbon`/`classic_comet`），采用局部最小包围盒与 `vw-1, vh-1` 避让 Windows 专注助手。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **Keycast 本身不支持在按键胶囊中显示鼠标点击/滚轮/拖拽组合（如 `Alt + Drag`、`Ctrl + Click`、`Scroll Up`）**（源码 `src/keycast/` 零鼠标事件监听；鼠标点击水波纹由独立的 `SpotlightOverlay` 在光标处渲染，不与 Keycast 组合按键拼装展示）。
- `[NO]` **Keycast 不支持 3D 机械键帽 / Isometric / Elevated / Minimal 等多套预设键帽皮肤体系**（仅统一微晶平面圆角胶囊样式 + 颜色/透明度调节）。
- `[NO]` **Keycast 不支持自定义按键黑名单/单键屏蔽过滤**（仅支持 3 档预设过滤模式）。
- `[NO]` **Keycast 不支持自由设定历史堆叠行数上限与堆叠方向，也不提供独立的 OBS 透明采集窗口隔离模式**（依赖系统分层透明浮层叠加）。

---

### 7. 截图、精密标注、长截图、分组贴图、离线 OCR、原位翻译与录屏 Studio

**源码实证路径**：
- `src/capture/CaptureState.h`、`src/capture/MarkupEngine.h`、`src/capture/ScrollCapture.h`、`src/capture/PinGroupManager.h`、`src/capture/PinContextMenuModel.cpp`、`src/capture/PinMemoryGovernor.h`、`src/capture/ScreenRecorder.h`、`src/capture/StudioTimeline.h`、`src/capture/StudioVideoCompositor.h`
- `src/ocr/OcrEngine.h`、`src/ocr/DeepOcrEngine.h`、`src/core/translate/TranslationTypes.h`

**已实现能力**：
- **精密截图与 15 类标注工具（`F1` / `Shift+F1` / `R` 复用固定与历史选区）**：
  - 窗口与 UI 元素层级智能吸附、8 种颜色格式取色器（HEX/RGB/RGBA/0x/HSL/HSV/CMYK/DEC）、固定宽高比（自由/16:9/4:3/1:1/黄金比）、选区圆角滑块、CleanShot X 风格美化外壳（BeautyShell）、自动二维码识别。
  - 15 类矢量图元（矩形、直线/多点折线/平滑曲线 + 10 种起止端点、6 种箭头含行军双轨、椭圆、画笔、智能文字荧光笔/波浪线/直线下划线、马赛克、高斯模糊、文本+自适应描边、4 种引出线光学放大镜、5 种制式自动递增序号标号、聚光灯、平铺水印、OpenCV 智能消除 Inpaint、**原位无痕改字 TextReplace**），支持 50 步撤销重做与二次编辑，截图内支持 `Ctrl+O` 一键 OCR、`Ctrl+T` 贴图、`Ctrl+Shift+T` 原位翻译。
- **长截图（`ScrollCapture`）**：自动滚动 + 手动滚轮补截混合模式，自动剥离顶部/底部固定栏，多频带共识拼接，上限 250 帧/256 MB（超 32 MB 自动溢写磁盘暂存防 OOM），支持长图画布 Minimap 导航、无损裁切与原位标注。
- **桌面贴图与 32 组贴图分组（`F3`）**：120Hz 缩放/透明度/鼠标穿透/网格平铺整理、自定义组名与 12 色调色板（`Ctrl+1..9` 归组、`Alt+1..9` 筛选）、无损冷压缩与 GPU 纹理卸载控内存、支持贴图实景 Live Text 选字与原位改字/原位翻译。
- **双引擎离线 OCR（`OcrEngine` + `DeepOcrEngine`）**：
  - 调度 **PP-OCRv6 Small / Medium（兼容旧 PP-OCRv4）**（WinML DirectML GPU 加速 + OpenCV DNN CPU 回退，按需下载并支持韩/俄/阿/泰等扩展识别包，自动覆盖 8 大界面语种及多语种）与 **Windows.Media.Ocr** 双离线引擎。
  - 支持字符级 `charBoxes`、递归 XY-Cut 分栏重排、表格重建（`OcrTableReconstructor`）、红章穿透滤除、手写/纸面去阴影、拍屏去摩尔纹、二维码/条码检测、闲置 120s 自动卸载显存。
- **1:1 原位截图翻译与划词翻译（`TranslationService`）**：
  - 免 Key 通道（默认开箱 Bilibili Index-Translate + Microsoft Edge / Google 免费双源）+ BYOK（OpenAI 兼容协议含 DeepSeek/Gemini/本地 Ollama、DeepL Free/Pro），密钥经 Windows DPAPI 加密，支持代码保护与 0ms 原文/译文切换。
- **屏幕录制与 Auto-Zoom 演播室 Studio**：
  - FFmpeg 独立编码子进程支持 **MP4 (H.264 / H.265)**、**WebM (VP9)**、**优化调色板 GIF** 及 Studio 导出 **紧凑 GIF / 动图 WebP**；支持 15/30/60fps、4 档码率（4–32 Mbps）、WASAPI 系统声+麦克风双轨混音与人声降噪、录制期隐藏桌面图标/任务栏与 Keycast 联动。
  - **Studio 演播室**：One-Euro 光标平滑、临界阻尼弹簧 2D/3D 运镜（3 档预置+无级调节+视觉差分因果校正+锁定视角防晃+动态模糊）、49 款高定背景+自定义壁纸、5 种画幅比例、18 类时间轴标注与隐私打码、磁性波纹拆分/剪除/倍速（1.0x/1.5x/2.0x）、真实音频波形轨道、离线语音字幕与 `.srt` 导出。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **不支持 ShareX 式的 80+ 云端图床/S3/FTP/Webhook 截图自动上传与自定义外部工具后处理流水线**。
- `[NO]` **不支持录屏叠加摄像头画中画（Webcam PiP）或虚拟背景抠像**（Studio 当前专注屏幕画面+音频+运镜标注，无摄像头采集轨）。
- `[NO]` **不支持定时自动截屏、屏幕标尺独立工具、多屏视频源多轨剪辑或商业级非线性视频转场特效**。

---

### 8. 原生窗口管理套件（WindowKit）、CapsLayer、文件对话框助手、文件解锁器、Picasa 看图器与系统平台能力

**源码实证路径**：
- `src/window_kit/src/core/config.rs`、`src/caps_layer/rust_caps/src/lib.rs`、`src/dialog/DialogEngine.h`、`src/core/utils/FileLocksmithEngine.h`、`src/viewer/src/constants.rs`、`src/core/remote/RemoteMasterEngine.h`、`src/core/backup/ConfigBackupTypes.h`、`src/core/stats/StatsManager.h`、`src/core/hotkey/ModifierDoubleTapDetector.h`

**已实现能力**：
1. **原生窗口管理套件（`Tools3000_WindowKit.exe`，Rust + Slint，默认关闭 0 RAM/0 VRAM）**：
   - 8 大独立子开关：
     - **SnapZones**：对齐 FancyZones 的 6 大参数化模板（无/焦点/列/行/网格/优先级网格，1–16 区）+ 网格/自由画布自定义编辑器（磁吸等分、0–9 布局快捷键、4 级多屏/虚拟桌面/横竖屏布局解析、跨区合并）。
     - **Workspaces**：红框摆拍捕获桌面应用布局并一键恢复（支持进程/参数/管理员提权/UWP AUMID、多区绑定、桌面 `.lnk` 快捷方式、启动时无关窗口保持/最小化/收纳托盘）。
     - **Quick Switch (`Alt+Tab` & 独立 `Alt+``)**：双栏 DWM 实时预览、拼音搜索、`1–9` 直跳、自由拖拽与 8 向缩放记忆。
     - **Always On Top 置顶边框**、**窗口透明度（Alt+滚轮）**、**Alt+左/右键任意位置拖动与缩放窗口**、**活跃窗口焦点边框**、**多屏工具（跨屏比例保持、新窗居中、窗口最小化收纳托盘、找回离屏窗口）**。
2. **CapsLayer 引导层与分应用改键（Rust 状态机，默认关闭 0 钩子）**：
   - 短按 Caps 可配（原生大小写/Esc/禁用）、`Shift+Caps` 保留原生大小写、按住 Caps 进入引导层（单键映射、组合键、文本输出），具备滚键零粘滞防漏字保护、全局层 + 按进程独立覆写层 + 排除黑名单。
3. **文件对话框助手（`DialogEngine`）**：
   - 挂载于 Windows Open/Save/Folder 对话框（含 Tools3000 自身对话框），提供 Listary 风格内联文件夹搜索、路径记忆、已打开 Explorer 路径速跳，严格保护 Save-As 文件名不被覆盖。
4. **文件解锁器（`FileLocksmithEngine`，默认关闭 0 常驻内存）**：
   - 双引擎混合扫描（Windows Restart Manager + `NtQuerySystemInformation(64)` 带 `CancelSynchronousIo` 防死锁超时），分级保护系统关键进程防蓝屏、支持安全重启 Explorer，提供纯 HKCU 无 DLL 注入右键菜单（可选 `Shift+右键`）。
5. **Picasa 看图器独立复刻版（`Tools3000_Picasa_Viewer.exe`，Rust + Direct2D，<2 MB，默认关闭）**：
   - 仅看图器（非相册管理套件），可脱离 Tools3000 独立运行；支持 **41 种图片格式**（含 WebP/AVIF/HEIC/SVG/QOI/DDS 及 10 种主流相机 RAW）、动图 GIF/WebP/APNG 帧率控制与进度条拖拽、最高 6400% 光标锚定阻尼缩放、胶片波浪动画、幻灯片光学叠化、无损水平/垂直翻转与一键格式关联管理器。
6. **远程主控增强（`RemoteMasterEngine`，默认关闭）**：
   - 识别 22 款主流远控/虚拟机客户端（mstsc/ToDesk/RustDesk/AnyDesk/Sunlogin/Parsec/VMware 等），提供沉浸式系统热键直通（自动识别 Raw Input 客户端避免干扰）、一键修饰键卡死冲刷急救（`Ctrl+Alt+Backspace`）、聚焦远控自动切换纯英文输入法脱敏。
7. **通用基础设施**：
   - **双击修饰键全局热键（v1.5.7）**：支持任意全局快捷键绑定双击 `Ctrl` / `Alt` / `Shift`（带五重防误触状态机）。
   - **云与同步盘配置备份（`ConfigBackupService`）**：自动识别 OneDrive/Google Drive/Dropbox/iCloud/坚果云，支持 WebDAV 与 S3 兼容存储，可选 PBKDF2 + AES-256-GCM 端到端加密与恢复前自动安全快照。
   - **输入统计（`StatsManager`）**：无锁统计每日键鼠按键热力图、左右键点击、滚轮次数与鼠标移动里程。
   - **应用内抗限流一键更新 + 本地脱敏诊断反馈包**（自动脱敏用户名/IP/邮箱/Token）。

**明确尚未实现 / 不支持的边界**：
- `[NO]` **WindowKit 不支持平铺窗口管理器（Tiling WM）自动重排脚本生态**（如 GlazeWM / Komorebi 的全自动 BSP 动态平铺与工作区 Bar）。
- `[NO]` **CapsLayer 仅聚焦 CapsLock 单引导键层级映射，不支持通用任意键重映射（SharpKeys/PowerToys Keyboard Manager 全键互换）、QMK 宏编程或复杂条件脚本（AutoHotkey 级别）**。
- `[NO]` **Picasa 看图器不含 Google Picasa 的相册图库管理、人脸识别、批量 RAW 调色修图或 EXIF 批量编辑功能**。
- `[NO]` **DialogEnhancer 仅覆盖标准/通用文件对话框与 Explorer 路径跳转，不支持 Listary 式的全功能第三方插件动作菜单与自定义文件管理器深度钩子**。
- `[NO]` **全套软件仅原生支持 Windows（Win10 1809+ / Win11 / Server 2019–2025），无 macOS / Linux 版本**。

---

## 三、 跨竞品赛道能力边界速览矩阵（源码实证视角）

| 细分赛道 | 标杆竞品 | Tools3000 v1.5.7 已覆盖核心能力 | Tools3000 明确未实现/不支持边界 |
| :--- | :--- | :--- | :--- |
| **空格预览** | QuickLook 4.5.x | Explorer/桌面/搜索框空格预览；内置图/RAW/PSD/CAD/3D/Office/PDF/压缩包/字体/代码/音视频流式预览 + 一键贴图 | 无 `.qlplugin` 社区插件生态；不支持 Directory Opus/TC 等三方文件管理器；PDF 限前 6 页、文件夹限 50 项；压缩包不可单文件提取；缺 SQLite/证书/Minidump/CHM/EPUB 富阅读 |
| **鼠标手势** | WGestures 2.9.x | 右/中/侧/左键 + 修饰键 + 边缘滚轮/滑动 + 44 内置命令 + 33 款 CAD/3D 自动避让 + 作用域规则 + 停留触发角 + 径向轮盘 + Lua 脚本 | 触发角仅支持停留（无碰撞/点击/画线/滚轮）；无纯摩擦边；按键序列不区分左右修饰键；无多键和弦手势；菜单不可固定于屏幕；仅 Windows |
| **剪贴板管理** | Ditto 3.25.x | Rust 原子持久化历史 + HTML/RTF/图/文件/色卡 + 来源彩色图标 + 跨应用拖拽粘贴 + 有序合并粘贴 + 40 组收藏 + 内联编辑 + `Alt+1..9` + 隐私防污染 + 联动 OCR/贴图 | 无局域网多机同步（Friends）；无自定义复制/粘贴脚本（ChaiScript）；无 Special Paste 文本变换（大小写/去换行/POSIX 路径/GUID）；无单条目独立全局热键；无嵌套子分组与数据库加密；无正则搜索 |
| **按键可视化** | Keyviz 2.1.x | 原生 D2D 低占用胶囊 + 3 档过滤 + 自由拖拽/录屏区停靠 + 修饰键配色 + 连击微弹簧计数；鼠标点击水波纹由 Spotlight 模块独立提供 | Keycast 不支持鼠标点击/滚轮/拖拽组合展示（如 `Alt+Drag`）；无机械/立体/极简等多套键帽皮肤；无单键自定义屏蔽；无自由历史堆叠行数/方向与 OBS 独立采集模式 |
| **文本扩展** | Espanso 2.4.x | 零钩子可视化 GUI + 即时/边界双模式 + 14/15 动态宏（日期偏移/8 语种星期/剪贴板/光标/UUID/时间戳/用户名）+ 中日韩全半角标点智能兼容 + 隐私防污染 | 无交互式 Form 表单/Choice 弹窗；无 Shell/脚本动态输出；无正则触发与大小写传播；无 App-specific 专属规则集；无 HTML/Markdown/图片展开；无全局 Search Bar 与扩展包生态；无 YAML Git 工作流与跨平台 |
| **本地文件搜索** | Everything 1.5 | NTFS MFT 毫秒搜索 + Live Watch + 全拼/首字母 + 37 系统命令 + 离线真实 Favicon 书签 + 全文搜索 v2（150+ 语义宏/零水合云跳过/4 档排序）+ 35+ 视口惰性属性列 + CLI/MCP | 无 HTTP/ETP 网络服务；无全盘属性列持久化预索引与全盘 EXIF 过滤；不支持非 NTFS 盘 MFT 索引；无 `dupe:` 查重与批量重命名工具 |
