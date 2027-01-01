# QuickLook (4.5.x) 竞品功能与生态实证调研档案

| 维度 | 实证信息 |
| :--- | :--- |
| **软件名称** | QuickLook (QL-Win) |
| **调研基线版本** | v4.5.x（含 v4.4 / v4.5.0 系列原生内置插件扩展） |
| **开源协议** | GNU General Public License v3.0 (GPL-3.0) |
| **商业模式与定价** | 100% 免费开源（GitHub Releases 安装版/便携版与 Microsoft Store 版本功能完全一致，无付费分级、无广告） |
| **技术栈与平台** | C# / .NET / WPF + 原生 Win32 钩子与组件（WebView2、LAVFilters 等）；仅限 Windows（Win10 / Win11） |
| **官方主页与仓库** | https://github.com/QL-Win/QuickLook |

---

## 一、 免费与付费边界

QuickLook 属于完全免费的自由开源软件（FOSS），不存在功能锁、Pro 订阅或插件收费墙：
- **核心程序**：GitHub Releases（`.msi` / 便携 `.zip`）、Microsoft Store、Winget (`QL-Win.QuickLook`)、Scoop、Chocolatey 全部免费获取且功能完全等价。
- **内置插件**：v4.x 随安装包默认集成大部分高频预览插件，零额外付费。
- **第三方社区插件（`.qlplugin`）**：托管于 GitHub 开源仓库与官方 Wiki `Available Plugins` 目录，同样以免费开源为主；个别依赖商业渲染库（如旧版 Syncfusion 免费社区许可）的插件由插件作者按对应开源协议分发。

---

## 二、 完整功能列表

### 1. 触发交互与窗口控制
- **核心空格触发**：在支持的文件管理器中选中文件或文件夹后，按 `Space` 立即呼出预览窗，再按 `Space` 或 `Esc` 关闭。
- **键盘连续浏览（核心高频体验）**：预览窗打开状态下，直接按 `Up / Down / Left / Right`（或 `PgUp / PgDn`）无需关闭窗口即可实时切换预览同目录中的上一个/下一个文件。
- **快捷操作按键**：
  - `Enter`：使用系统默认关联程序打开当前文件并关闭预览窗。
  - `Ctrl + 鼠标滚轮`：缩放图片与文档视图。
  - `鼠标滚轮`：在音视频预览时直接调节播放音量，或在文档/代码中滚动。
  - `Pin（置顶）`：窗口标题栏提供图钉置顶按钮，可将当前预览窗口锁定在最前端用于多文件对照（置顶后可继续在其他位置打开或切换操作）。
  - `Open With / Share`：标题栏支持“默认程序打开”“选择打开方式”和系统分享。
- **现代显示与窗口行为（v4.5 增强）**：
  - Per-Monitor DPI V2 高分屏感知。
  - Windows 11 硬件圆角与暗黑/浅色主题自适应（Mica / Acrylic 风格适配）。
  - 实验性失焦自动关闭预览窗口选项。
  - 安装 `.qlplugin` 后内置一键重启按钮（v4.5.0 新增）。
  - 魔数（Magic Number）文件头探测：即使文件无扩展名，仍能按二进制头识别并调用对应预览器（v4.5 增强）。

### 2. 文件管理器与系统集成支持
- **开箱原生支持**：
  - Windows 文件资源管理器（File Explorer，含 Win11 多标签页）与桌面（Desktop）。
  - 标准 Windows 打开/保存文件对话框（Open/Save Common File Dialogs）。
  - **Everything (voidtools)**：原生无缝支持，在搜索结果中直接按空格预览。
  - **Directory Opus**：通过 `WM_COPYDATA` 通道原生集成。
  - **OneCommander / Files App**：通过命名管道 API (`QuickLook.App.Pipe`) 或原生协议对接。
- **配置/脚本对接支持**：
  - **Total Commander**：按官方 Wiki 指引配合配置即可空格联动。
  - **XYplorer / FreeCommander / Listary**：可通过社区 AutoHotkey 脚本或命令行/管道参数（`QuickLook.exe <path>` / `QuickLook.App.Pipe`）集成。

### 3. 官方核心内置预览插件（v4.4 / v4.5.x 原生自带）
随着 v4.x 演进，原本需要单独下载的高频查看器大多已收编为官方内置插件：
- **ImageViewer**：常规位图（PNG/JPG/BMP/ICO/GIF）、动图（GIF/APNG/WebP）、矢量图（SVG）、摄影 RAW、PSD/PSB、HEIC/AVIF、Clip Studio Paint (`.clip`)、Greenfish Icon (`.gfie`/`.gfi`)、PlantUML/Excalidraw（v4.5 扩展）。
- **TextViewer**：纯文本、日志与海量编程语言代码语法高亮（含 v4.5 新增 `.http`/`.rest`/`.pyi`/`.dot`/`.iss`/`.jsonc`/`.fish`/`.nu`/`.rst`/`.adoc` 等，以及 `.csv`/`.tsv`/`.psv` 彩虹列高亮）。
- **MarkdownViewer**：将 `.md` / `.markdown` 实时渲染为排版 HTML（含代码块、表格、列表，v4.5 同步覆盖 Jupyter `.ipynb`、AsciiDoc、reStructuredText 等文档扩展）。
- **HtmlViewer**：本地 `.html` / `.htm` / `.mht` 网页渲染（基于 WebView2 / 浏览器内核）。
- **PdfViewer**：多页 PDF 流畅滚动渲染预览（无需安装 Adobe Reader）。
- **VideoViewer & AudioViewer**：借助内置 LAVFilters（v4.5 升级至 v0.81.0）与 MediaFoundation 支持 MP4/MKV/AVI/MOV/WEBM/FLV 及 MP3/FLAC/WAV/OGG/AAC 等主流音视频直接播放、进度拖拽与封面展示。
- **ArchiveViewer**：免解压查看 `.zip`/`.rar`/`.7z`/`.tar`/`.gz`/`.bz2`/`.xz` 等压缩包内部目录树、文件大小与压缩率，支持目录浏览及单文件提取（v4.5 新增 `.DS_Store` / `Thumbs.db` 元数据查看）。
- **CsvViewer**：结构化表格网格预览 CSV / TSV 数据表。
- **FontViewer**：从 v4.0/4.1 起收编内置，免安装直接预览 `.ttf` / `.otf` 字体字符集与样张文本。
- **v4.4 / v4.5 新增极客与系统内置插件**：
  - **CertificateViewer**：预览数字证书与签名文件（`.p12`/`.pfx`/`.cer`/`.crt`/`.pem`/`.mobileprovision`/`.certSigningRequest`）。
  - **BinaryViewer**：十六进制/二进制字节检视器。
  - **DumpViewer**：Windows 崩溃转储 Minidump（`.dmp`/`.mdmp`/`.hdmp`）分析预览。
  - **DatabaseViewer**：直接预览 SQLite、加密 SQLite 与 LiteDB v5 数据库表。
  - **PrefetchViewer**：预览 Windows `.pf` 预读文件。
  - **ChmViewer**：预览编译 HTML 帮助文档（`.chm`）。
  - **PEViewer / ELFViewer / AppViewer / MailViewer / MediaInfoViewer / CLSIDViewer / ThumbnailViewer**：覆盖可执行文件头、邮件 `.eml`/`.msg`、媒体编码元数据、系统缩略图兜底。

### 4. 社区 `.qlplugin` 插件生态（按空格一键安装）
QuickLook 采用“选中 `.qlplugin` 按空格 -> 点击 Install -> 重启”的极简插件分发机制，核心社区生态包括：
- **OfficeViewer (`QuickLook.Plugin.OfficeViewer` / `OfficeViewer-Native`)**：
  - 独立版无需电脑安装 Microsoft Office 即可渲染 `.docx`/`.xlsx`/`.pptx`（借助 Syncfusion 等渲染组件）。
  - Native 版可调用本机已安装的 Office / WPS COM 组件实现高保真排版预览。
- **FolderViewer (`QuickLook.Plugin.FolderViewer` / `FolderViewer.For.Everything`)**：
  - 增强文件夹预览：统计目录总大小、子文件/子目录数量，并直接以列表或树形结构浏览内部文件（搭配 Everything 版本可实现毫秒级目录体积统计）。
- **EPubViewer (`QuickLook.Plugin.EpubViewer`)**：直接渲染翻阅 `.epub` 电子书（含目录与样式）。
- **HelixViewer (`QuickLook.Plugin.HelixViewer`)**：基于 Helix Toolkit 的交互式 3D 模型旋转缩放预览（`.stl`/`.obj`/`.3ds`/`.ply` 等）。
- **ApkViewer (`QuickLook.Plugin.ApkViewer`)**：解析 Android `.apk` 安装包图标、包名、版本号、权限清单与结构。
- **Comic / Sublime / Monaco / CAD / Lottie 等扩展**：社区持续维护 `.cbz`/`.cbr` 漫画预览、Monaco 编辑器高亮等细分格式插件。

---

## 三、 社区与用户群最依赖的核心杀手级功能

综合 Reddit (`r/windows`, `r/software`)、V2EX、Linux.do 与小众软件长期讨论，用户将 QuickLook 视为“Windows 效率三件套（Everything + QuickLook + Snipaste）”的核心原因在于：
1. **零启动负担的“选中即看 + 方向键连翻”肌肉记忆**：挑选数百张摄影图、审阅文件夹内零散 PDF/Office/代码文件时，按一次空格后直接狂按方向键连续翻阅，无需反复启动 Photoshop/Word/浏览器，也不污染文件默认关联。
2. **与 Everything / Directory Opus 的黄金组合**：在 Everything 里毫秒搜出文件后直接按空格秒看内容，构成了极客群体最难替代的本地检索-验证闭环。
3. **免装 Office 预览 Word/Excel/PPT 与免解压看压缩包**：`OfficeViewer` 和 `ArchiveViewer` 是下载量与社区提及率最高的两个刚需场景（尤其是轻度办公电脑、服务器或审阅外部压缩包时防误解压污染目录）。
4. **插件安装门槛极低与格式长尾全覆盖**：`.qlplugin` 空格一键安装模式，叠加 v4.5 原生内置的 SQLite、证书、Minidump、字体、代码、CSV 表格与音视频播放，几乎覆盖开发者与设计师 95% 以上的日常文件类型。
5. **预览窗 Pin 置顶对照**：一边保持技术文档/图片预览置顶，一边在编辑器中对照编写代码或文案。

---

## 四、 社区高频痛点与已知局限

1. **后台常驻与重型插件内存回落问题**：常规挂起约 10–30 MB，但预览大型 PDF、4K 视频或加载多个 WebView2/Office 插件后，部分用户反馈长期运行存在内存不及时释放或偶发假死需重启进程。
2. **Windows 11 资源管理器焦点与全屏层级冲突**：Win11 大版本更新后，资源管理器新标签页或第三方文件管理器偶发按空格无响应，或预览窗口被压在置顶窗口后方。
3. **Office 复杂排版与老旧格式兼容性**：独立版 `OfficeViewer` 对复杂公式/宏/老式 `.doc`/`.xls` 排版保真度有限，Native 版又强依赖本地 Office/WPS 环境且加载较慢。
4. **缺少内置全局文件搜索或系统级剪贴板/OCR 联动**：QuickLook 专注于“单点预览器”，不支持在预览图上直接进行离线 OCR 选字、截图翻译或深度全文内容检索。

---

## 五、 权威参考来源

- QuickLook 官方 GitHub 主仓库：https://github.com/QL-Win/QuickLook
- QuickLook 官方 Releases 与 v4.5.x 更新日志：https://github.com/QL-Win/QuickLook/releases
- QuickLook 官方插件目录 Wiki (`Available Plugins`)：https://github.com/QL-Win/QuickLook/wiki/Available-Plugins
- QuickLook 官方插件组织仓库：https://github.com/QL-Win
- Microsoft Store 官方页面：https://apps.microsoft.com/detail/9nv4bs3l1h4s
- voidtools Everything 官方社区 QuickLook 联动讨论：https://www.voidtools.com/forum/
- 社区评测与讨论来源：V2EX（`v2ex.com`）、小众软件（`appinn.com`）、Reddit (`r/windows`, `r/software`)
