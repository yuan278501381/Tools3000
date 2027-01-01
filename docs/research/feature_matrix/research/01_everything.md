# 竞品深度调研档案 01：Everything (voidtools)

> **调研基准时间**：2026-11-28
> **锚定版本**：Everything 1.4.1.1032 稳定版（2026-01-23 发布） + Everything 1.5 Alpha 增量演进特性
> **官方来源**：[voidtools.com](https://www.voidtools.com/) / [voidtools 支持文档](https://www.voidtools.com/support/everything/) / [voidtools 官方论坛](https://www.voidtools.com/forum/)
> **适用架构与系统**：Windows（原生支持 x86 / x64 / ARM64，提供安装版、MSI 企业包、便携压缩版及精简 Lite 版）

---

## 1. 产品定位与商业授权模式

| 维度 | 官方事实说明 |
| :--- | :--- |
| **开发商 / 维护者** | voidtools（独立开发者 David Carpenter） |
| **核心定位** | 基于 NTFS/ReFS MFT 与 USN 变更日志的 Windows 瞬时文件与文件夹搜索引擎 |
| **开源 / 闭源状态** | 闭源免费软件（Freeware），二进制分发采用与 MIT 协议等价的宽松许可声明，但核心源码未开源 |
| **个人与商业授权边界** | **[FREE] 客户端完全免费（含个人与商业/企业环境）**：桌面端 1.4 / 1.5 客户端、命令行工具 `es.exe`、Everything SDK 均允许免费用于个人及商业办公，作者接受自愿捐赠。<br>**[PAID] 唯一商业付费点（Everything Server）**：Everything 1.5 引入的企业级集中索引服务器 `Everything Server` 个人使用免费，商业/企业环境部署需要购买 **Everything Server Site License**。 |
| **版本演进现状** | **1.4.1.1032**（2026-01-23）：1.4 稳定分支维护版，修复以英文句点 `.` 结尾的文件启动安全漏洞及 MSI 安装器未自动停止进程的问题。<br>**1.5 Alpha**：已持续多年高频迭代，成为硬核极客和社区实际主力版本，补齐了属性索引、内容索引、深色模式、标签页、虚拟目录索引等现代能力。 |

---

## 2. 完整功能清单：Everything 1.4.1.1032 稳定版

### 2.1 索引引擎与数据源架构
- **NTFS 极速底层索引**：直接读取 NTFS 主文件表（MFT），通过监控 **USN Change Journal（更新序列号变更日志）** 实时增量同步文件增删改，毫秒级响应，后台几乎零 CPU/磁盘占用。
- **ReFS 卷原生支持**：支持对 Windows ReFS 文件系统进行索引与实时变更监听。
- **文件夹索引（Folder Indexing）**：支持对非 NTFS 卷（FAT32/exFAT）、映射网络驱动器、NAS / SMB 共享路径按计划周期扫描或变更监听建立索引。
- **文件列表索引（EFU - Everything File List）**：
  - 使用轻量级纯文本 CSV 结构化 `.efu` 文件记录离线存储介质（外置硬盘、光盘、冷备归档）的路径、大小、时间戳。
  - 支持直接打开浏览或合并入主索引库，设备拔出离线后仍可瞬间检索历史归档文件。
- **元数据内存索引与快速排序**：支持将文件大小、修改日期、创建日期、访问日期、文件属性（只读/隐藏/系统等）载入内存，实现百万级结果零磁盘 I/O 瞬时排序。
- **排除列表（Exclude）**：支持按目录、通配符、隐藏/系统文件规则排除无需索引的路径与文件。
- **Everything Service 服务模式**：通过独立 Windows 系统服务提权读取 MFT，避免主界面每次弹出 UAC 权限提示，兼顾低权限普通进程安全与实时索引。
- **多实例运行（Multiple Instances）**：支持通过 `-instance "<Name>"` 命令行参数同时运行多个独立配置、独立索引数据库的 Everything 实例。

### 2.2 搜索语法与查询语言体系
单个搜索词完整语法：`[!][search-modifier:][search-function:]<text>`

| 语法分类 | 核心能力与典型示例 |
| :--- | :--- |
| **布尔逻辑运算符** | 空格表示 `AND`（`invoice 2026`）；`|` 表示 `OR`（`*.jpg | *.png`）；`!` 表示 `NOT`（`!draft`）；`< >` 用于优先级分组。 |
| **通配符** | `*` 匹配零或多个任意字符；`?` 匹配单个任意字符。 |
| **搜索修饰符（Modifiers）** | 可临时覆写全局开关，加 `no-` 前缀取反：`case:`（区分大小写）、`path:`（匹配完整路径）、`regex:`（启用正则表达式）、`wholewords:` / `ww:`（全字匹配）、`wfn:`（完整文件名）、`file:`（仅文件）、`folder:`（仅文件夹）、`diacritics:`（区分变音符号）、`ascii:`、`utf8:`、`wildcards:`。 |
| **搜索函数（Functions）** | `size:`（如 `size:>10mb`）、`ext:`（多扩展名如 `ext:pdf;docx`）、`dm:` / `date-modified:`（如 `dm:today` / `dm:lastweek`）、`dc:`（创建时间）、`da:`（访问时间）、`rc:`（近期变更）、`attrib:`（属性）、`len:`（文件名长度）、`parents:` / `depth:`（目录深度）、`child:`（包含指定子项的文件夹）、`empty:`（空文件夹）、`root:`（根目录）、`dupe:` / `sizedupe:`（同名/同大小查重）、`runcount:`（运行次数）、`content:` / `ansicontent:` / `utf8content:` / `utf16content:`（非索引按需全文内容搜索，支持正则）、`dimensions:` / `width:` / `height:`（图像分辨率过滤）。 |
| **过滤器与宏（Filters & Macros）** | 内置及自定义过滤器，支持宏前缀快速限定类型：`audio:`、`zip:`、`doc:`、`exe:`、`pic:`、`video:`、`folder:`，可为自定义过滤器绑定快捷键与宏名。 |
| **高级搜索对话框** | 面向非语法用户的图形化复合条件构建器，自动拼接等效搜索语句。 |
| **书签（Bookmarks）** | 保存常用复杂查询语句、过滤器、排序方式与视图状态，支持自定义快捷键与宏调用。 |
| **搜索历史与运行历史** | 记录搜索词自动补全与打开频率（Run History），支持按最常运行次数置顶高频文件。 |

### 2.3 界面交互与批量文件操作
- **实时键入即搜（Search-as-you-type）**：逐字符输入毫秒级刷新结果列表。
- **缩略图视图与内嵌预览窗格（Thumbnails & Preview Pane）**：调用 Windows Shell 缩略图与预览处理器，在窗口内直接预览图片、文档、代码与媒体文件。
- **高级批量重命名（Advanced Rename, `Shift + F2`）**：支持基于通配符与正则表达式捕获组（`\1` ~ `\9`）批量改名，支持大小写转换、插入序号与文件属性。
- **高级批量复制/移动（Advanced Copy / Advanced Move to Folder）**：将分散在不同路径下的搜索命中结果，按旧路径到新路径的规则或正则映射动态重构目录结构并批量复制/移动。
- **全局热键**：支持配置新建窗口、显示窗口、切换显示/隐藏窗口（Toggle）等全局快捷键，支持一键最小化到系统托盘。
- **结果导出**：支持将检索结果导出为 `EFU`、`CSV`、`TXT`、`M3U`、`M3U8` 格式。

### 2.4 局域网共享服务与远程协议
- **ETP / FTP 服务器**：内置 ETP（Everything Transfer Protocol）及兼容标准 FTP 服务，局域网内其他 Everything 客户端可通过 `Tools -> Connect to ETP server` 远程连接并实时搜索宿主机索引；支持账密验证与路径映射。
- **HTTP 服务器**：内置轻量级 Web 服务器，手机、平板或局域网任意设备通过浏览器即可搜索、浏览与下载本机文件；支持账密保护及「禁止下载（仅检索）」安全开关。

### 2.5 IPC、SDK 与命令行自动化生态
- **IPC 跨进程通信机制**：通过 Windows 窗口消息（`WM_COPYDATA` 与 `EVERYTHING_IPC_WNDCLASS`）向本地第三方程序暴露高速检索能力。
- **官方 Everything SDK**：提供 `Everything32.dll` / `Everything64.dll` 及 C/C++、C#、Python 等语言绑定（核心接口 `Everything_SetSearch`、`Everything_Query`、`Everything_GetResultName` 等）。
- **官方命令行工具 `es.exe`**：独立 CLI 客户端，通过 IPC 连接后台 Everything 实例，支持 `-case`、`-regex`、`-path`、`-max`、`-sort`、`-instance`、CSV/EFU 导出等丰富参数，广泛用于批处理、PowerShell 与自动化脚本。

---

## 3. Everything 1.5 Alpha 核心增量特性清单

Everything 1.5 是架构级大换代版本，社区大量重度用户已提前迁移至 1.5 Alpha。相较 1.4 稳定版，核心增量包括：

| 增量模块 | 核心能力详解 |
| :--- | :--- |
| **全属性索引与展示（Property Indexing）** | 除大小/日期外，可将 EXIF 拍摄时间、照片分辨率、音视频时长/码率、文档作者、Windows Property System 属性乃至 MD5/SHA256/CRC32 哈希编入内存索引，实现元数据瞬时检索与排序。 |
| **原生内容索引（Content Indexing）** | 后台建立文档全文内容索引（默认支持 `*.txt`、`*.docx`、`*.pdf`、`*.xlsx` 等，支持借助系统 IFilter），可限定「仅索引指定目录」并随时从状态栏暂停/恢复，让 `content:` 从磁盘慢扫变为毫秒级内存检索。 |
| **原生深色模式（Dark Mode）** | 原生支持跟随 Windows 深浅主题或手动切换 `View -> Theme -> Dark`，支持自定义强调色与列表配色（1.4 仅浅色）。 |
| **多标签页与侧边目录树（Tabs & Folder Sidebar）** | 单窗口内支持浏览器式多标签并行搜索；新增左侧文件夹目录树侧边栏与页内查找条（Findbar）。 |
| **虚拟文件夹与云盘/移动设备索引** | 支持索引非 NTFS 虚拟文件系统，包括 OneDrive、Google Drive、Box 等云盘映射、MTP 手机存储、FTP 目录与 Shell 虚拟路径。 |
| **Everything Server（新版局域网索引服务）** | 面向团队/多机共享的新一代集中索引服务器，支持加密连接、用户权限隔离与客户端增量同步（企业使用需 Site License）。 |
| **增强查重体系（Find Duplicates）** | 在任意列标题右键直接查找重复项（按名称、大小、哈希、元数据属性组合查重），配合 `dupe:` / `distinct:` / `unique:` / `dupefrom:` 精准清理重复文件。 |
| **结果临时/永久忽略（Result Omissions）** | 无需重建索引即可一键临时屏蔽或永久隐藏噪点目录/文件，随时开关切换。 |
| **操作撤销系统（Undo System）** | 内置文件操作撤销栈，支持撤销在 Everything 中执行的重命名、移动等批量操作。 |
| **索引变更日志（Index Journal）** | 实时记录文件系统增删改历史流水，便于追踪刚生成/改动的临时文件与系统变更审计。 |
| **后台无锁刷新与自然排序** | 索引维护与文件夹重扫完全后台异步执行不卡 UI；支持混合文件/文件夹排序、自然数字排序、自定义打开命令、预处理器公式以及原生插件框架（Plug-ins，直接加载 `IbEverythingExt` 等插件）。 |

---

## 4. 社区真实反馈：最核心、最舍不得换掉的杀手级功能与痛点

综合 **Reddit (`r/windowsapps`、`r/windows`、`r/DataHoarder`)、V2EX、Linux.do、小众软件 (Appinn)** 的长期高频讨论：

### 4.1 用户“死也不肯换掉”的杀手级粘性（Killer Features）
1. **颠覆性的“亚毫秒级键入即出”零等待体验**：社区普遍评价其为“微软几十年都没做出来的系统级刚需”。用户甚至因此改变了个人文件管理哲学——不再费心维护深层目录树，而是“随便扔哪，起个好名字，0.05 秒搜出来”。
2. **极致的轻量化与低存在感**：常驻后台几乎零 CPU 占用、内存极省、安装即用、无广告无强制联网无账号捆绑，且商业免费。
3. **无敌的搜索语法与正则表达式**：极客、开发者和数据囤积者（DataHoarder）高度依赖 `ext:`、`size:`、`dm:`、`regex:`、`!` 排除与多条件组合，用于排查磁盘大文件、检索多 TB 归档硬盘、精准定位源码或素材。
4. **无可替代的底层 IPC 生态位**：大量高级用户甚至不直接打开 Everything 主界面，而是把它当作 Windows 桌面底层搜索引擎底座，挂载到 **Flow Launcher、PowerToys Run（Everything 插件）、EverythingToolbar（任务栏替代 Windows 搜索）、Total Commander、Directory Opus、uTools / Wox** 中实现全局快捷键秒搜。
5. **中文社区刚需组合：`Everything + IbEverythingExt` 拼音/双拼搜索**：在 V2EX、Linux.do、小众软件中，中文用户普遍将开源插件 `Chaoses-Ib/IbEverythingExt`（支持简拼、全拼、多音字、小鹤/微软/自然码等双拼方案，且小写同时匹配拼音与英文、大写仅匹配英文，以及结果列表 `0~9`/`A~Z` 快速选择）视为必装搭档。
6. **1.5 Alpha 的“全能文件管理中枢”潜力**：随着 1.5 加入深色模式、多标签页、属性/内容索引、重复文件排查与高级批量重命名，不少用户已开始用它替代部分资源管理器与查重工具的日常工作。

### 4.2 社区公认痛点与流失/补充诱因
- **1.4 稳定版界面老旧且无原生深色模式**：1.4 默认 Win32 浅色经典外观与现代 Win11 视觉割裂；1.5 长期处于 Alpha 阶段，新用户不易发现或担心稳定性。
- **原生缺乏中文拼音/首字母模糊匹配**：官方本体不支持拼音搜索；且 1.4.1.1027 及以上版本因强化 DLL 劫持安全防护导致旧版 `IbEverythingExt` 无法直接注入 1.4（最高支持到 `1.4.1.1026`，新版本必须切到 1.5 的官方插件机制）。
- **1.4 全文内容搜索慢且易卡顿**：1.4 的 `content:` 为无索引实时扫盘，若不先限定路径/后缀极易阻塞；真正可用的内容索引要等到 1.5 才补齐。
- **缺少现代启动器级的“多模态动作流”**：原生只擅长“搜文件”，缺乏应用启动聚合、剪贴板历史、快捷计算、QuickLook 空格一键现代预览等一体化交互，因此用户常需要再叠装启动器 + QuickLook 等多个常驻软件。

---

## 5. 权威参考来源

- voidtools 官方网站与下载页：`https://www.voidtools.com/`
- voidtools 1.4 完整变更日志（含 1.4.1.1032）：`https://www.voidtools.com/Changes.txt`
- Everything 官方搜索语法文档（操作符/修饰符/函数）：`https://www.voidtools.com/support/everything/searching/`
- Everything 官方 ETP/FTP 与 HTTP 服务器文档：`https://www.voidtools.com/support/everything/etp/`、`https://www.voidtools.com/support/everything/http/`
- Everything 官方文件列表（EFU）与多实例文档：`https://www.voidtools.com/support/everything/file_lists/`、`https://www.voidtools.com/support/everything/multiple_instances/`
- Everything 官方命令行工具 ES 与 SDK 文档：`https://www.voidtools.com/support/everything/command_line_interface/`、`https://www.voidtools.com/support/everything/sdk/`
- Everything 1.5 Alpha 官方特性与内容/属性索引说明：`https://www.voidtools.com/forum/viewtopic.php?t=9787`、`https://www.voidtools.com/forum/viewtopic.php?t=12403`
- 中文社区生态插件 `IbEverythingExt`：`https://github.com/Chaoses-Ib/IbEverythingExt`
- Reddit / V2EX / 小众软件社区讨论：`r/windowsapps`、`r/DataHoarder`、`v2ex.com`、`appinn.com`
