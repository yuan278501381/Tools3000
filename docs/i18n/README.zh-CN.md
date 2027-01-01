<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**轻量、100% 纯原生的 Windows 多合一桌面效率工具集 —— 基于 C++20 & Rust（GPUI 0.3 / Slint / Direct2D），零 Electron、零 WebView2**

[English](../../README.md) · **简体中文** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#安装与下载)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#安装与下载)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[项目官网](https://tools3000.org/)** · **[同类软件实机对比](https://tools3000.org/compare.html?lang=zh)** · **[立即下载](#安装与下载)** · **[全功能目录（28 项与 15 组演示）](FEATURES.zh-CN.md)** · **[常见问题 FAQ](#常见问题解答-faq)** · [隐私声明](../PRIVACY.md) · [开发者指南](../DEVELOPER.md)

</div>

<br />

Tools3000 将**全盘毫秒搜索（NTFS + SMB/NAS/UNC 共享与挂载卷、Directory Opus 13 Everything IPC、快捷启动台、资源管理器直搜、应用/命令/原站图标书签/网页搜索与 CLI & 本地 AI MCP）、文档正文检索、纯原生空格预览（支持资源管理器 / DOpus 13 / 360 桌面助手）、带回收站后悔药的历史剪贴板、带 AI 规划的原生待办清单（To Do）、独立多引擎翻译窗、动作流 2.0 与应用专属超级面板（框选松手一步直达 + `Alt + 左键` 透明直框触发）、支持通配/正则与脚本执行的文本扩展器、按需窗口管理套件（磁吸分屏/工作区/增强 Alt+Tab）、鼠标与键盘多应用分组映射（含 `F13–F24`）、文件对话框快跳（含 WPS）、零常驻文件占用解锁、滚动长截图 2.0（纵向/横向/全向回头补帧）与原生拼图工作台、精准标注与 120Hz 贴图（支持原地二次标注、GIF 播放与崩溃恢复）、50 语种离线识字与 1:1 原位译图、无缝重塑的自动运镜录屏演播室、全局鼠标/摇杆手势与 8 热区多屏触发角，以及独立 `<2 MB` Rust Picasa 看图器**整合为单一高内聚原生套件。全套界面 100% 基于 **C++20 + Rust（GPUI 0.3 / Slint / Direct2D）纯原生架构**，零 Electron、零 WebView2 依赖，具备最小权限 Medium-IL 宿主、外部短命高危 Shell/COM 防连坐隔离、贴图/演播室崩溃自动恢复、零泄漏真绿色便携模式、16 国语言（含阿拉伯语 RTL 镜像）、`x64` / `ARM64` 架构与 Windows Server 多用户并发支持。

> **快速下载与一键安装** — 直接获取 **[标准安装包 `.exe` / 绿色便携包 `.zip`（最新版）](https://github.com/yuan278501381/Tools3000/releases/latest)**，或通过 **Scoop** 一键安装（WinGet 官方清单位于 [`packaging/winget/`](../../packaging/winget/)）：
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## 核心功能一览

<p align="center">
  <img src="https://assets.tools3000.org/images/zh-CN/feature_bento_overview.png" alt="Tools3000 核心效率能力全景速览" width="100%" />
</p>

## 核心能力与精选演示

| 效率域 | 纯原生内置核心能力（全模块独立开关，关闭即零占用） |
| :--- | :--- |
| **搜索与预览** | `Alt + Space` / `Win + S` 全盘百万 NTFS + **SMB/NAS/UNC 与无盘符挂载卷**秒搜、**Directory Opus 13 IPC**、快捷启动台、资源管理器直搜、`content:` Rust SIMD 文档正文搜、离线原图标书签、`Space` 纯原生 GPUI QuickLook（资源管理器 / DOpus 13 / 360 桌面助手）、`Ctrl + G` 文件对话框快跳（含 WPS）与 350 KB 本地 AI MCP |
| **截图、贴图与演播室** | `F1` 控件吸附标注（实心/空心锥形箭头、智能橡皮擦、细线/撕裂边缘美化外壳、双主题真毛玻璃）、**滚动长截图 2.0**（纵向/横向/全向回头补帧 + 迷你视口雷达）与**原生拼图工作台**、`F3` 120Hz 无边框/分组贴图（原地二次标注、`Alt+滚轮` 1% 精调、GIF 播放、崩溃恢复与 `Shift+F3` 回收站）、无水印自动运镜录屏演播室（MP4 / 微信 GIF / WebP） |
| **离线识字与翻译** | 50 语种 PP-OCRv6 本地离线识字（慢 GPU 自动降级、表格 Markdown/CSV、文本区一键译文切换 + 可选多模态识图）、1:1 原位截图翻译，以及独立多引擎 GPUI 翻译窗（`Alt + Shift + T`，支持 Claude / BYOK / Ollama / 术语表 / Anki） |
| **动作流、剪贴板与输入** | **动作流 2.0** 与**应用专属超级面板**（全部框选松手一步直达、`Alt + 左键` 透明直框触发与实时沙盒）、`Alt + V` / `Win + V` 5,000 条 Rust 剪贴板（回收站后悔药与分分类密度）、原生待办（`Alt + Shift + D`，AI 规划与同步 MS To Do）、**文本扩展器**（15 动态宏 + 通配/正则 + 脚本执行）、全局手势与三键摇杆、**8 热区多屏触发角**、**鼠标与键盘多应用分组映射（含 `F13–F24`）** |
| **窗口、隔离与系统工具** | 按需 Rust + Slint 窗口管理套件（磁吸分屏滚轮切布局、防复位工作区、增强 `Alt+Tab` / `Alt+``，关闭零进程）、**Medium-IL 宿主 + 进程外 Shell/COM 防连坐隔离 + 零泄漏真便携**、零常驻文件占用解锁、双击 `Ctrl` 2.2x 演示放大与 Keycast、`<2 MB` 独立 Rust 看图器（支持原生打印） |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/search_demo.webp" alt="极速融合搜索与空格快速预览" width="100%" /><br />
      <sub><b>极速融合搜索与原生 QuickLook</b> · 文件、应用、原站图标书签与网页搜索</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/ocr_live_text_demo.webp" alt="50 语种离线文本识别与批注" width="100%" /><br />
      <sub><b>50 语种离线 OCR 与实景选字</b> · 划选批注、表格 CSV 与多模态识图</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/translate_demo.webp" alt="1:1 截图原位翻译" width="100%" /><br />
      <sub><b>1:1 原位译图与独立多引擎翻译窗</b> · 代码原样保留、免 Key 双源与 BYOK/Ollama</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/screen_recording_demo.webp" alt="录屏与自动运镜演播室" width="100%" /><br />
      <sub><b>录屏与自动运镜演播室</b> · 弹簧跟焦运镜，一键导 MP4 / 微信 GIF / WebP</sub>
    </td>
  </tr>
</table>

> **查阅完整能力图谱**：查看**全部 15 组实录动图演示、17 大模块明细、常用快捷键、本地数据路径，以及完整的 28 项原子能力逐项平替对照表**，请直达 **[docs/i18n/FEATURES.zh-CN.md](FEATURES.zh-CN.md)**。

<details>
<summary><b>速览：10 类常见软件一软替代对照与诚实边界</b>（28 项完整明细见 FEATURES.zh-CN.md）</summary>
<br />

| 常见独立工具 | Tools3000 覆盖的高频日常场景（免费开源） | 仍建议保留原工具的专精边界 |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC 与无盘符挂载卷**索引、**Directory Opus 13 IPC**、拼音、`bm:` 书签、`content:` 全文与 350 KB MCP | HTTP/ETP 局域网共享服务端、EFU 文件列表或 EXIF/哈希全量预索引 |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5,000 条 Rust 持久化、**回收站后悔药**、批量合并粘贴、分分类密度记忆与重命名零失焦直填 | 局域网多机 Friends 同步或 ChaiScript 脚本钩子 |
| **Snipaste / PixPin** | `F1` 标注（细线/撕裂美化外壳）、**滚动长截图 2.0（全向回头补帧）**、**原生拼图工作台**、`F3` 120Hz 无边框/分组贴图（原地二次标注、GIF、崩溃恢复）、50 语种 OCR 与 1:1 原位译 | macOS/Linux 跨平台、文档转 Word/LaTeX 或命令行截图链路 |
| **WGestures / StrokesPlus** | 多键、**手势包围盒截屏**与三键摇杆、33 款 CAD/3D 0ms 直通、**8 热区多屏触发角**、边缘滚轮与 `t3k.*` Lua 脚本 | 触发角碰撞/画线与纯摩擦边 |
| **ShareX / FocuSee** | 免费无水印录屏、按键回显与无缝重塑自动运镜演播室（**崩溃自动恢复**，导出 MP4 / 微信 GIF / WebP） | 80+ 图床自动上传、摄像头 AI 抠像提词器或云端视频托管 |
| **Picasa / FastStone** | 可选 `<2 MB` 独立 Rust+D2D 看图器（41 格式、4K 锐度、**原生打印**、`Ctrl+Shift+O` 一键识字） | 相册库人脸管理或专业批量 RAW 后期调色 |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` 文件、**WPS** 及 WinRAR 对话框快跳、**资源管理器直接打字直搜**与快捷启动台；零常驻右键文件解锁 | Listary 全套外部动作流插件或内核驱动级拆锁 |
| **Espanso / AHK 短语** | 可视化 GUI 文本扩展器（15 动态宏、**通配/正则动态触发与脚本 stdout 注入**、中日韩标点等价、密码管理器自动跳过） | YAML 交互表单弹窗或 Linux/macOS 跨系统同步 |
| **PowerToys（窗口/预览）** | 按需 Rust+Slint 磁吸分屏（滚轮切布局）、校验工作区、增强 `Alt+Tab` 与 GPUI 预览（**资源管理器 / DOpus 13 / 360 桌面助手**） | 无界鼠标/Hosts/环境变量等长尾运维工具或 i3 动态平铺 WM |
| **CapsLock+ / AutoHotkey** | 按需可视化**鼠标与键盘映射**（**多应用分组**、`F13–F24` 扩展键、`Caps+IJKL` 引导层）与**松手一步直达 `Alt+左键` 动作流**（关闭零钩子） | 复杂可编程宏语言或 QMK/VIA 键盘固件改键 |

</details>

---

## 同类软件实机对比

1 款原生 C++20 + Rust 微内核 vs 8 款分立效率软件 —— 基于 Windows 11 实机、**308.5 万真实 NTFS 文件**与 **40 组单软件物理隔离实测**，Private WS 物理内存、Private Commit 虚拟总账与 GPU 显存零隐藏全披露：

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-zh.svg" alt="Tools3000 vs 8 款分立效率软件实机物理隔离内存基准对比" width="100%" />
</p>

> **v1.7.0 纯原生架构更新说明**：上方 40 组物理隔离实测数据严格保留自 **v1.5.7 / v1.6.x** 时期（当时仍含治理版 WebView2），绝不编造未实测的新跑分。而在现行 **v1.7.0** 中，全仓已物理移除所有 WebView2 / Edge 运行时并全面升级至 **C++20 + Rust GPUI 0.3 / Slint / Direct2D**，历史 ~312 MB WebView2 预热 Commit 与 155s 冷毁等待已彻底归零。欢迎访问 **[交互式同类对比与内存测算中心](https://tools3000.org/compare.html?lang=zh)** 或审计 **[完整 40 组实机测试报告](../BENCHMARK_AND_COMPARISON.md)**。

---

## 安装与下载

- **Scoop（推荐 · 绿色便携持久化于 `data/`，升级零丢失）**：
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**：规范清单位于 [`packaging/winget/`](../../packaging/winget/)（包 ID：`Yy1.Tools3000`，每次发版自动通过 `winget validate`；收录微软官方源后可直接 `winget install Yy1.Tools3000`）。
- **GitHub Releases（[最新稳定版](https://github.com/yuan278501381/Tools3000/releases/latest)）与官方中国大陆镜像（[CNB 发行版](https://cnb.cool/yuan278501381/Tools3000/-/releases)）**：
  - `Tools3000-vX.Y.Z-Setup.exe` — 标准安装版，支持按需勾选组件、开机自启与无感覆盖升级（自动清理旧版 WebView2 残留）。
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — 绿色便携版，解压即用、配置存于 `data/`，支持在 `设置 -> 关于` 一键热更新。
  - `SHA256SUMS.txt` — 每次发版的 SHA-256 完整性校验清单。
  - **Pre-release 测试通道**：尝鲜测试构建通过 GitHub Pre-release（`vX.Y.Z-beta.N`）发布，可在 `设置 -> 关于 -> 更新通道` 按需切换，不影响稳定版用户。

> **系统要求**：Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025；源码原生支持 `x64` 与 `ARM64`（Releases 当前预编译提供 `x64`，ARM64 设备可按 [开发者指南](../DEVELOPER.md) 原生编译或直接运行 `x64`）。**100% 纯原生 C++20 + Rust（GPUI 0.3 / Slint / Direct2D），零 Electron、零 WebView2 运行时依赖。** 原生内置 16 国语言界面（默认自动跟随系统语言，含阿拉伯语 RTL 镜像）。

### 安全校验与信任说明

完整安全策略见 **[SECURITY.md](../../.github/SECURITY.md)**：

1. **官方渠道与 SHA-256 校验**：请仅从 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**、**[CNB 中国大陆镜像](https://cnb.cool/yuan278501381/Tools3000/-/releases)**、**[tools3000.org](https://tools3000.org/)** 或 **Scoop** 下载，并使用 `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` 核对 `SHA256SUMS.txt`（附官方 Ed25519 签名 `SHA256SUMS.txt.sig`）。
2. **VirusTotal 与内嵌 SPDX SBOM**：可将校验值粘贴至 **[VirusTotal](https://www.virustotal.com/)** 公开查毒；每个发布包均随附 `SBOM.spdx.json` 与 `THIRD_PARTY_NOTICES.txt`。
3. **代码签名策略（SignPath Foundation）**：Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**。公网签名包全部由 GitHub-hosted Actions Runner 基于公开源码透明构建（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）；Committers / Reviewers / Approvers：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)。新版本累积 SmartScreen 信誉初期如提示「未知发布者」，核对哈希后点击 **「更多信息 -> 仍要运行」** 或自行源码编译。
4. **防评论区恶意脚本投毒声明**：官方**绝不会**在 Issue 或 Discussion 评论区要求您按 `Win+R` 或运行一行外部 PowerShell 脚本（如 `irm ... | iex`）；遇此类评论均为木马投毒，切勿执行并请立即举报。

---

## 常见问题解答 (FAQ)

### 1. 功能这么多，会不会“连坐”导致卡顿、内存暴涨或崩溃互相拖累？
不会。Tools3000 从底层坚持**模块化物理隔离与零闲置负担**：
- **关闭即零占用**：全套功能均可独立开关，未启用的模块 **0 进程、0 钩子、0 MB 内存**（例如窗口管理套件 `Tools3000_WindowKit.exe` 默认完全关闭，未开启时绝不拉起任何后台进程）。
- **多进程零连坐、高危 Shell/COM 隔离与崩溃自愈**：UI 界面运行在最小权限 Medium-IL `Tools3000_GpuiHost.exe`（兼顾全局原生拖放），窗口管理在 `Tools3000_WindowKit.exe`，NTFS/NAS 索引在 `Tools3000_Service.exe`；高危第三方 Shell/COM 调用与离线 OCR、录屏、转码均在隔离的短命 Worker 中执行（闲置 0 MB 占用），任何第三方插件或重任务异常绝不卡死连坐主程序。桌面贴图与录屏演播室均支持 WAL 状态快照崩溃自动恢复。
- **纯原生零 WebView2、Ed25519 验签与冷路径收缩**：全仓已物理移除 WebView2 与任何浏览器子进程，应用内更新采用官方 Ed25519 清单签名校验，便携版 100% 零泄漏沉淀于 `data/`，并配合冷路径 `trimWorkingSet` 回收策略在重任务结束后自动将闲置物理内存归还系统。

### 2. 为什么建议/需要管理员身份运行？没有管理员权限能用吗？
没有管理员权限同样可以正常使用绝大部分功能。建议或按需提权仅源于 Windows 系统的两项安全边界：
1. **全盘秒搜读取 NTFS MFT / USN**：直接解析 NTFS 卷元数据需要高权限，Tools3000 已将其解耦为严格按需启动（`DEMAND_START`）的 **`Tools3000_SearchService`** 系统服务 —— 开机绝不自启，仅在您首次主动呼出搜索时启动。
2. **Windows UIPI 安全隔离机制**：Windows 默认阻止普通权限进程向管理员窗口（如任务管理器、提权终端、管理员身份运行的 IDE 等）发送输入或拦截手势。以管理员权限运行可让鼠标手势、全局快捷键与键盘映射在管理员窗口上方无缝生效，同时让 File Locksmith 能够查询并释放高权限进程锁定的文件句柄。非管理员权限下，仅在管理员窗口上方操作时会受系统 UIPI 限制。

### 3. 会主动修改我的电脑系统配置或注册表吗？具体改了什么？
绝不做黑盒篡改：**绝不向 `C:\Windows\Fonts` 写入字体、绝不向 `explorer.exe` 注入 DLL、绝不修改组策略或 `hosts` 文件**；绿色便携版对 `HKLM` 零写入。
- **运行期写入仅限当前用户 `HKCU`（全项可选、关闭即删）**：可选开机自启 `HKCU\...\Run`、纯静态命令的文件解锁右键菜单（`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`）与图片右键贴图菜单（`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`），以及可选的 Picasa 看图器图片格式关联与偏好。
- **仅标准安装版额外写入**：标准 Windows 卸载注册项、按需启动的 `Tools3000_SearchService`（`DEMAND_START`）与可选开机自启计划任务。关闭对应开关或卸载软件后，上述全部注册项均会自动无损还原清理。

### 4. 如何备份或向新电脑迁移我的全部配置、手势、待办与历史剪贴板？
进入 **`设置 -> 系统总控 -> 通用设置 -> 配置备份与同步`**，即可使用统一 **`.t3kpack` v2** 可配置备份与本地导入导出（同时向后兼容旧版 `.t3kbak` 快照）：
- **按模块与类型精细勾选**：支持按模块自由勾选（全局配置、快捷键、鼠标手势与 Lua 脚本、文本扩展、待办清单、窗口布局/工作区等），并支持对历史剪贴板按 **文本 / 颜色 / 图片 / 文件** 细粒度过滤。
- **多通道备份与端到端加密**：支持本地单文件导入导出、本地同步盘（自动识别 OneDrive / Google Drive / Dropbox / iCloud / 坚果云）、标准 **WebDAV** 与 **S3 兼容存储**，支持可选本地 **AES-256-GCM** 端到端加密；本机凭据由 Windows DPAPI 保护，且每次恢复前都会自动保存本地保险快照。

### 5. 联网行为与隐私透明性如何？能否 100% 离线使用？
核心功能（搜索、全文检索、剪贴板、待办、离线 OCR、截图标注、录屏、手势、看图）100% 本地离线可用，**无账号、无广告、绝不收集或上传文件内容、剪贴板、截图、路径、IP 日志或设备 ID**。可选检查更新默认经开源 [`api.tools3000.org`](../../infra/update-worker/) 边缘网关发送三槽物理脱钩的单维整数计数请求；您可以在 **`设置 -> 系统总控 -> 通用设置 -> 隐私与数据透明`** 实时查看本机完整明文请求并一键关闭匿名计数，或关闭自动检查更新实现 100% 零外联。完整字段级审计见 **[PRIVACY.md](../PRIVACY.md)**。

---

## 开发初衷、反馈共创与开源许可

<details>
<summary><b>开发初衷</b> —— 用一个纯原生开源工具，让系统托盘回归清净</summary>
<br />
作为 Everything 十多年老用户，日常长期同时常驻截图/贴图、手势、剪贴板、录屏、看图器与 PowerToys 等多款工具，饱受托盘杂乱、热键冲突、弹窗广告与框架臃肿之苦。于是亲手用 C++20 + Rust 从零打造并重度自用打磨至今，如今自己的系统托盘里只剩下 Tools3000 这一个软件。欢迎每一位用户在 GitHub 提交 Issue 或参与 PR 共创。
</details>

- **反馈与共创**：在设置窗口左下角点击 **「问题反馈」** 即可体验双通道上报（**GitHub Issue** 或 **免登录一键直提**），支持 10 规则自动本地隐私脱敏与 `Ctrl+V` 多图附件；也可直接提交 **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)**、加入 **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)** 或前往 **[LINUX DO](https://linux.do/)** 社区交流。
- **官方 QQ 交流群**：欢迎加入 **Tools3000 交流群1**（群号：`1057244703`），交流日常效率技巧、动作流/鼠标手势规则与问题反馈。
  <details>
  <summary><b>点击展开 QQ 群二维码（群号：1057244703）</b></summary>
  <br />
  <img src="https://assets.tools3000.org/images/qq-group-1057244703.png" alt="Tools3000 交流群1（群号：1057244703）二维码" width="240" />
  </details>
- **赞助支持**：Tools3000 坚持 GPL-3.0 免费开源、零广告、离线优先；如果它每天都在帮你省时间，欢迎自愿通过 **[爱发电 (Afdian)](https://ifdian.net/a/tools3000)** 请作者喝杯奶茶或给 AI 续点 Token（支持微信、支付宝、国际卡与 PayPal，不赞助同样可免费使用全部完整功能）。
- **开源致谢**：Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**。核心基座感谢 **[GPUI](https://www.gpui.rs/)**、**[Slint](https://slint.dev/)**、**[FFmpeg](https://ffmpeg.org/)**、**[OpenCV](https://opencv.org/)**、**[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**、**[spdlog](https://github.com/gabime/spdlog)**、**[fmt](https://github.com/fmtlib/fmt)**、**[nlohmann/json](https://github.com/nlohmann/json)**、**[Lucide Icons](https://lucide.dev/)**、**[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**、**[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**、**[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**，以及 **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** 的交互灵感。
- **文档与协议**：**[全功能目录](FEATURES.zh-CN.md)** · **[开发者指南](../DEVELOPER.md)** · **[纯原生架构实录](../ARCHITECTURE_V2_NATIVE.md)** · **[隐私声明](../PRIVACY.md)** · **[安全披露](../../.github/SECURITY.md)** · **[贡献指南](../../.github/CONTRIBUTING.md)** · 基于 **[GNU GPL v3.0](../../LICENSE)** 开源（附 [Windows 系统链接豁免](../../LICENSE-EXCEPTION.md)）。

<p align="center">
  <a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
      <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" width="76%" />
    </picture>
  </a>
</p>

`Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
