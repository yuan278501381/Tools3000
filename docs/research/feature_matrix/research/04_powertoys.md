# 竞品深度调研档案 04：Microsoft PowerToys

> **调研基准时间**：2026-11-28
> **锚定版本**：Microsoft PowerToys v0.102（2026 年 10 月发布；完整梳理截至 v0.9x ~ v0.102 的全部内置模块与迭代里程碑）
> **官方来源**：[Microsoft Learn PowerToys 文档](https://learn.microsoft.com/en-us/windows/powertoys/) / [GitHub microsoft/PowerToys](https://github.com/microsoft/PowerToys) / [GitHub Releases](https://github.com/microsoft/PowerToys/releases)
> **适用架构与系统**：Windows 10 / Windows 11（原生支持 **x64** 与 **ARM64**，支持每用户/每机器安装、WinGet、Microsoft Store、Scoop）

---

## 1. 产品定位、开源协议与 2025–2026 演进基线

| 维度 | 官方事实说明 |
| :--- | :--- |
| **开发商 / 协议** | Microsoft 微软官方牵头、社区共建；**100% 免费开源（MIT License）**，无任何付费墙、无商业限制、无广告。 |
| **核心定位** | Windows 高级用户的“官方超级瑞士军刀”与系统级功能试验田，按模块化开关按需启用，覆盖窗口管理、启动器、文件增强、输入/键鼠增强、视觉辅助与系统开发运维。 |
| **技术栈与底座演进（v0.88 ~ v0.102）** | - **v0.88（2025-01）**：正式并入 Sysinternals **ZoomIt**；正式废弃并移除 **Video Conference Mute**。<br>- **v0.90（2025-04）**：重磅发布下一代可扩展启动器 **Command Palette（CmdPal）**。<br>- **v0.93 ~ v0.94**：推出卡片式仪表盘设置中心、Command Palette AOT 加速降内存、全局**快捷键冲突检测**、设置模糊搜索、Mouse Crosshairs 滑动光标（Gliding Cursor）。<br>- **v0.95**：新增 **Light Switch**（日出日落/定时自动切换深浅主题）；Peek 支持空格键触发。<br>- **v0.96**：Advanced Paste 接入多云/本地 AI（Azure OpenAI、Gemini、Ollama 等）；PowerRename 支持 EXIF/XMP 元数据。<br>- **v0.97**：新增 **CursorWrap** 鼠标跨边界环绕与更多 CLI 扩展。<br>- **v0.98**：推出 Command Palette Dock；重构 Keyboard Manager UI。<br>- **v0.99（2026-04）**：新增 **Power Display**（托盘显示器控制中心）与 **Grab and Move**（类 Linux 任意位置拖拽移动/缩放窗口）。<br>- **v0.100（2026-06）**：底层全面升级 **.NET 10**（安装体积缩减约 15%）；Command Palette 新增内建 **Extension Gallery（扩展市场）** 与多屏 Dock；**Shortcut Guide** 彻底重构为上下文感知侧边栏。<br>- **v0.101（2026-08）**：新增 **Window Hopper**（`Win + \`` 同应用多窗口切换）；新增 Stable/Insider 更新通道切换；Command Palette 紧凑模式；Advanced Paste 接入端侧 **Phi Silica** 离线 AI；ZoomIt 新增 **DemoMirror** 局部镜像投屏；Quick Accent/Mouse Jump 升级 WinUI 3。<br>- **v0.102（2026-10）**：新增 **Mouse Button Lock** 与 **CursorHide**；Command Palette 新增 **Quick-Access Shelf（`Alt+F1~F9` 快速访问架）** 与 Copilot 键重绑定；FancyZones 支持鼠标滚轮绑定；Color Picker 与 Text Extractor 完成 WinUI 3 现代化迁移。 |

---

## 2. 完整全量模块清单（截至 v0.102 共 31 项现役工具 + 历史废弃/合并说明）

为保证 MECE 全量覆盖，以下按功能域逐一列明每一个内置模块（注：鼠标家族中新近引入的 `CursorWrap`、`CursorHide`、`Mouse Button Lock` 在官方发布说明中部分作为独立实用工具/鼠标工具族条目分别介绍，下表全部显式列出以确保零遗漏）。

### 2.1 窗口与多屏管理类（7 项）

| 序号 | 官方工具名称 | 中文名称 | 核心用途与关键特性 |
| :---: | :--- | :--- | :--- |
| 1 | **FancyZones** | 窗口分区管理器 | 自定义复杂多屏/超宽屏窗口网格布局（含模板与画布编辑器），按住 `Shift` 拖拽窗口吸附进分区，支持跨区合并与 v0.102 滚轮操作绑定。 |
| 2 | **Workspaces** | 工作区 | 一键捕获当前桌面打开的全部应用、窗口坐标、尺寸与启动参数并保存为工作区，支持点击或桌面快捷方式瞬间恢复整套项目开发环境。 |
| 3 | **Always on Top** | 始终置顶 | 快捷键（默认 `Win + Ctrl + T`）将任意窗口钉在最顶层，可配置置顶彩色边框高亮、圆角贴合、提示音效及应用排除列表。 |
| 4 | **Crop And Lock** | 裁剪并锁定 | 将指定窗口的局部区域裁剪生成独立悬浮小窗口，支持「缩略图镜像（Thumbnail）」和「可交互子窗口（Reparent）」两种模式。 |
| 5 | **Grab and Move** | 抓取并移动 | *(v0.99 新增)* 类 Linux 窗口操控：按住修饰键（如 `Alt`/`Win`）在窗口任意位置左键拖拽即移动、右键拖拽即调整窗口大小，告别精准瞄准细窄标题栏与边框。 |
| 6 | **Window Hopper** | 同应用窗口切换器 | *(v0.101 新增)* 类似 macOS 的 `Cmd + \``，按 `Win + \`` 仅在当前激活应用程序的多个窗口实例间循环切换（多浏览器窗口/多终端/多 VS Code 窗口神技）。 |
| 7 | **PowerDisplay** (`Power Display`) | 显示器控制中心 | *(v0.99 新增，v0.100/v0.101 强化)* 通过系统托盘与 CLI 直接调节多台外接显示器的独立亮度、电源状态、输入源切换与色彩配置，无需伸手按显示器物理按键。 |

### 2.2 启动器、剪贴板与生产力效率类（7 项）

| 序号 | 官方工具名称 | 中文名称 | 核心用途与关键特性 |
| :---: | :--- | :--- | :--- |
| 8 | **Command Palette** (`CmdPal`) | 命令面板 | *(v0.90 新增，v0.100~0.102 主力演进)* PowerToys Run 的现代继任者（`Win + Alt + Space`，可重绑 Copilot 键），内置 **Extension Gallery** 扩展市场、多屏 **Dock**、紧凑搜索模式、**Quick-Access Shelf**（`Alt+F1~F9` 固定 9 个高频项），统一启动应用、搜文件、执行 Shell/CLI、计算与扩展插件。 |
| 9 | **PowerToys Run** | 经典快速启动器 | 经典 `Alt + Space` 插件化快速启动与搜索框（支持应用、文件、计算器、单位换算、进程杀手、系统指令及第三方如 Everything 插件）；官方仍与 Command Palette 并存维护。 |
| 10 | **Advanced Paste** | 高级粘贴 | 剪贴板智能转换中心（`Win + Shift + V`），支持一键转为纯文本、Markdown、JSON、本地图片/文件，支持接入 OpenAI/Azure OpenAI/Gemini/Ollama 及 v0.101 端侧本地 **Phi Silica** NPU 模型执行自然语言格式变换（已整合原 *Paste as Plain Text*）。 |
| 11 | **Text Extractor** | 文本提取器（OCR） | 快捷键 `Win + Shift + T` 框选屏幕任意位置（图片、视频帧、锁定 PDF、系统报错框），基于 Windows 原生 OCR 引擎瞬间提取文字到剪贴板（v0.102 升级 WinUI 3）。 |
| 12 | **Color Picker** | 颜色选择器 | 快捷键 `Win + Shift + C` 全局像素放大镜取色，支持 HEX、RGB、HSL、HSV、CMYK、Decimal 等十余种色彩格式自动复制、历史色板与微调编辑器（v0.102 升级 WinUI 3）。 |
| 13 | **Screen Ruler** | 屏幕标尺 | 快捷键 `Win + Shift + M` 调出像素测量工具，支持边界框、基于边缘检测的自动间距测量、水平/垂直标尺，便于 UI 走查。 |
| 14 | **ZoomIt** | 屏幕缩放与演示批注 | *(v0.88 并入原 Sysinternals 经典神器)* 面向演示和录课的实时静态/动态（LiveZoom）屏幕放大、全屏画笔/图形/文字标注、白板/黑板、休息倒计时、内建录屏，以及 v0.101 新增的 **DemoMirror** 局部窗口镜像投屏（主屏保留演讲者笔记）。 |

### 2.3 文件与资源管理器增强类（6 项）

| 序号 | 官方工具名称 | 中文名称 | 核心用途与关键特性 |
| :---: | :--- | :--- | :--- |
| 15 | **Peek** | 快速预览 | 类似 macOS Quick Look，在资源管理器选中文件按 `Ctrl + Space`（v0.95 起可选配空格键）毫秒级弹出轻量预览窗，支持图片、视频、PDF、Markdown、源码高亮、Office 文档与文件夹信息。 |
| 16 | **PowerRename** | 批量重命名 | 资源管理器右键菜单驱动的高级批量改名器，支持正则表达式查找替换、大小写转换、枚举编号、实时预览，v0.96 新增支持直接引用照片 **EXIF / XMP 元数据**变量重命名。 |
| 17 | **Image Resizer** | 图像大小调整器 | 资源管理器右键一键批量调整多张图片分辨率，支持自定义尺寸预设、等比缩放、仅缩小不放大、保留元数据与输出编码质量控制。 |
| 18 | **File Locksmith** | 文件解锁工具 | 右键无法删除/移动的被占用文件或目录，即刻列出所有持有句柄的占用进程（支持提权扫描系统进程）并支持一键结束进程解锁。 |
| 19 | **File Explorer Add-ons** | 文件资源管理器加载项 | 扩展 Windows 资源管理器的预览窗格与缩略图生成器，原生支持 **SVG、Markdown (.md)、PDF、多种编程语言源代码、G-code、STL 3D 模型、QOI** 等格式预览。 |
| 20 | **New+** | 右键新建增强 | 在资源管理器右键菜单提供自定义文件夹/文件模板库，支持一键按模板新建整套项目脚手架或预设文档。 |

### 2.4 键鼠与输入增强类（6 项 / 含鼠标工具子套件）

| 序号 | 官方工具名称 | 中文名称 | 核心用途与关键特性 |
| :---: | :--- | :--- | :--- |
| 21 | **Keyboard Manager** | 键盘管理器 | 系统级单键重映射（如 `CapsLock` 改 `Ctrl`）与快捷键组合重映射（支持全局或限定特定目标应用生效），v0.98 全面翻新配置界面。 |
| 22 | **Mouse Without Borders** | 无界鼠标 | Microsoft Garage 经典工具集成：同一局域网内用一套键鼠无缝跨最多 4 台 Windows 电脑操控，支持共享剪贴板文本/图片及跨电脑拖拽传文件。 |
| 23 | **Quick Accent** | 快速重音符号 | 按住基础字母键并配合左/右方向键或空格，快速弹出顶部工具栏输入德/法/西/北欧/数学/货币等变音与特殊字符，无需切换系统键盘布局（v0.101 升级 WinUI 3）。 |
| 24 | **Mouse Utilities**（鼠标实用工具核心 4 项） | 鼠标实用工具集 | 集合多项高频视觉与多屏光标增强：<br>- **Find My Mouse**：双击 `Ctrl` 或摇晃鼠标触发聚光灯定位光标；<br>- **Mouse Highlighter**：左/右键点击显示可定制彩色圆环（演示/录屏利器）；<br>- **Mouse Jump**：大屏/多屏下弹出全屏缩略图，一键瞬间远距瞬移光标（v0.101 升级 WinUI 3）；<br>- **Mouse Pointer Crosshairs**：全局十字准星（v0.94 新增无障碍滑动光标 Gliding Cursor）。 |
| 25 | **CursorWrap** | 光标边界环绕 | *(v0.97 新增，v0.98 强化多屏)* 鼠标移出显示器边缘时从对侧边缘无缝穿出，大幅缩短超宽屏/多屏光标移动距离。 |
| 26 | **CursorHide** & **Mouse Button Lock** | 光标自动隐藏 & 鼠标按键锁定 | *(v0.102 新增)* **CursorHide** 在鼠标闲置指定时间后自动隐藏光标消除阅读/观影干扰；**Mouse Button Lock** 允许虚拟锁定鼠标按键按下状态，减轻长时间拖拽或框选导致的手指疲劳。 |

### 2.5 系统外观、电源与开发运维工具类（5 项）

| 序号 | 官方工具名称 | 中文名称 | 核心用途与关键特性 |
| :---: | :--- | :--- | :--- |
| 27 | **Awake** | 唤醒 | 驻留系统托盘的防休眠开关，支持无限期保持唤醒、定时保持（如 2 小时）或唤醒至指定时间点，无需改动系统电源计划，支持 CLI 控制。 |
| 28 | **Light Switch** | 深浅主题自动切换 | *(v0.95 新增)* 根据当地日出日落时间或自定义时间表，自动或一键切换 Windows 系统及应用的浅色/深色模式。 |
| 29 | **Shortcut Guide** | 快捷键指南 | 按下 `Win + Shift + /` 展示系统与当前焦点应用相关的快捷键速查；v0.100 彻底重构，从旧版全屏遮罩升级为轻巧的**上下文感知侧边面板**。 |
| 30 | **Hosts File Editor** | Hosts 文件编辑器 | 现代化 UI 安全编辑 Windows `hosts` 文件，支持条目开关、按 IP/域名筛选、注释管理、连通性 Ping 检查与自动备份。 |
| 31 | **Environment Variables** / **Registry Preview** / **Command Not Found** | 开发者系统运维三件套 | - **Environment Variables**：可视化编辑用户/系统环境变量，并支持多套「配置文件 Profile」一键开关应用；<br>- **Registry Preview**：安全预览、可视化树状编辑 `.reg` 注册表脚本并一键写入；<br>- **Command Not Found**：PowerShell 7 模块，拦截未识别命令并自动推荐对应 WinGet 包安装。 |

> **[NOTE] 已废弃或整合的历史模块说明（避免误算）**：
> - **Video Conference Mute（视频会议静音）**：已于 **v0.88.0 正式废弃并移除**（原因：虚拟摄像头驱动维护成本高、硬件兼容性碎片化、使用率低，且 Windows 11 已原生支持 `Win + Alt + K` 全局静音）。
> - **Paste as Plain Text（纯文本粘贴）**：已合并入 **Advanced Paste（高级粘贴）**，不再作为独立工具存在。

---

## 3. 社区真实反馈：最核心、最舍不得换掉的杀手级功能与痛点

综合 **Reddit (`r/windowsapps`、`r/PowerToys`、`r/windows`)、V2EX、Linux.do、GitHub Discussions** 的真实高赞讨论：

### 3.1 社区公认“装机必开、离了它 Windows 没法用”的 Top 杀手级工具
1. **FancyZones（票选断层第一）**：超宽屏（21:9/32:9）与多屏用户的绝对刚需。相比 Windows 11 原生 Snap Layouts 仅限固定模板，FancyZones 的自定义网格、`Shift` 单手吸附和跨屏记忆被社区奉为 Windows 窗口管理天花板。
2. **Text Extractor（OCR）**：`Win + Shift + T` 随手框选网页图片、视频画面、不可选报错对话框提字，纯离线免配置、零弹窗。
3. **Peek（快速预览）**：把 macOS 最让人羡慕的“空格预览文件”带入 Windows，v0.95 补齐空格键触发选项后好评暴涨，大幅减少开重型软件看图/看代码的卡顿。
4. **PowerRename & Image Resizer（右键效率双雄）**：资源管理器右键即用，无需另开专用软件就能完成正则批量改名（含照片 EXIF）与多图一键压缩缩放，摄影师、前端与运维极度依赖。
5. **Color Picker / Always on Top / Awake / File Locksmith**：四个“平时低调、用时救命”的小微神技——尤其是 **File Locksmith** 完美终结了 Windows 几十年来“文件正在被另一程序使用无法删除”却不告诉你是哪个进程的世纪痛点。
6. **Command Palette + Mouse Without Borders + ZoomIt**：极客群体看重微软官方持续把 Raycast 式命令面板、无界鼠标和多屏演示缩放工具免费开源化，且支持统一更新与 ARM64。

### 3.2 社区公认痛点与用户克制使用原因
- **体量偏重与常驻内存/后台进程偏多**：这是 Reddit 与 V2EX 上最高频的吐槽！尽管 v0.100 升级 .NET 10 缩小了约 15% 安装体积，但全开 PowerToys 仍会驻留多个 C#/WinUI 3/C++ 子进程（内存占用常达数百 MB），因此绝大多数老鸟的共识是**“只开启最核心的 5~6 个模块，其余全部关闭”**。
- **单个专精模块深度不如垂直独立神器**：
  - *PowerToys Run / Command Palette* 文件搜索速度远不如 **Everything**（社区常需额外装第三方 Everything 插件补短板）；
  - *Text Extractor* 只能提字，不能像 **Snipaste / PixPin** 那样兼顾精准截图、标注、贴图、长截图与划词复制；
  - *Peek* 在音视频、压缩包内部结构、专业格式（如 PSD/Office 深度渲染）上早期常与老牌开源 **QuickLook** 互有胜负；
  - *Color Picker / Screen Ruler* 缺乏 Snipaste/PixPin 式无缝衔接标注与贴图的工作流闭环。
- **频繁版本迭代偶发兼容性/快捷键冲突**：体量庞大导致大版本升级偶尔出现某子工具短暂回归（这也是微软专门做 Stable/Insider 双通道与快捷键冲突检测的原因）。

---

## 4. 权威参考来源

- Microsoft Learn PowerToys 官方全量工具总览文档：`https://learn.microsoft.com/en-us/windows/powertoys/`
- Microsoft PowerToys 官方 GitHub 仓库：`https://github.com/microsoft/PowerToys`
- Microsoft PowerToys 官方 GitHub Releases（v0.88 ~ v0.102 完整发版说明）：`https://github.com/microsoft/PowerToys/releases`
- Microsoft PowerToys 官方博客与发布通告（Windows Blogs / GitHub）：`https://blogs.windows.com/`、`https://learn.microsoft.com/en-us/windows/powertoys/command-palette/overview`
- 社区讨论与评测来源：Reddit (`r/windowsapps`、`r/PowerToys`、`r/windows`)、V2EX (`v2ex.com`)、Windows Central、Thurrott、Pureinfotech、Ghacks
