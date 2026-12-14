<div align="center">

<img src="../images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**轻量、原生的 Windows 多合一桌面效率工具集**

[English](../../README.md) · **简体中文** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#安装与下载)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#安装与下载)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[项目官网](https://tools3000.org/)** · **[同类软件实机对比](https://tools3000.org/compare.html?lang=zh)** · **[立即下载最新版本](#安装与下载)** · [核心功能一览](#核心功能一览) · [全功能演示](#全功能动态演示) · [安全与校验](#安全校验与信任说明) · [开发初衷](#开发初衷) · [一软替代清单](#一软替代清单) · [参与共创](#参与共创与反馈) · [开发者指南](../DEVELOPER.md)

</div>

<br />

Tools3000 将日常高频的**文件/应用/系统命令与原站图标书签搜索（含实时刷新、3 档内存省电模式及命令行/MCP）、文档内容搜索、重启不丢的剪贴板历史、全局文本扩展器、文件对话框内嵌即搜、文件占用解锁、滚动长截图、精准截图标注、桌面贴图与贴图组、原生窗口管理（磁吸分屏、工作区与 Alt+Tab）、键盘改键、16 种界面语言、50 种语言本地离线识字与可选 1:1 原位截图翻译（在线 / 自带 API / 本地 Ollama）、录屏（自动运镜演播室、支持导出微信 GIF 与动态 WebP）、全局鼠标手势、配置端到端加密云备份与 Rust 轻量看图器**整合为单一原生软件。核心功能 100% 本地离线运行、完整支持中文及多语言安装目录与用户名，主程序常驻约 **2–6 MB**（出厂默认整棵进程树待机仅 **~7.6 MB**，搜索后台支持闲置 0 MB 休眠），同时适配个人电脑（`x64` / `ARM64`）与 Windows Server 多用户并发办公。

> **快速下载与一键安装** — 直接下载 **[标准安装包 `.exe` / 绿色便携包 `.zip`（最新版）](https://github.com/yuan278501381/Tools3000/releases/latest)**，或使用 **Scoop** 安装（`winget install Yy1.Tools3000` 的官方源 PR [#487469](https://github.com/microsoft/winget-pkgs/pull/487469) 仍在等待合并）：
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## 核心功能一览

<p align="center">
  <img src="../images/zh-CN/feature_bento_overview.png" alt="Tools3000 28 项高频效率能力全景速览" width="100%" />
</p>

---

## 同类软件实机对比

1 款原生 C++20 + Rust 微内核 vs 8 款主流分立效率软件——基于 Windows 11 实机、**308.5 万真实文件**与 **40 组单软件物理隔离实测**，Private WS 物理内存、Private Commit 虚拟总账与 GPU 显存零隐藏全披露：

<p align="center">
  <img src="../images/compare/memory-showdown-zh.svg" alt="Tools3000 vs 8 款分立效率软件：实机物理隔离内存基准与同轴实时时间线对比" width="100%" />
</p>

> **交互式探索与完整审计**：打开 **[11 款同类软件实机对比与自由内存测算（tools3000.org/compare.html）](https://tools3000.org/compare.html?lang=zh)**，下滑查看 **[8 赛道干活峰值对比与一软替代清单](#一软替代清单)**，或查阅 **[完整 40 组实机测试报告](../BENCHMARK_AND_COMPARISON.md)**。

---

## 全功能动态演示

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/search_demo.webp" alt="毫秒级文件、应用、命令与原站图标书签融合搜索及空格快速预览" width="100%" /><br />
      <sub><b>极速融合搜索与空格预览</b> · 原图标直达应用/知乎等书签/系统命令，Live 实时刷新与空格直看文档/压缩包/字体</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/ocr_live_text_demo.webp" alt="50 种语言离线文本识别、贴图划选与原位文本编辑" width="100%" /><br />
      <sub><b>50 种语言离线识字与批注</b> · 拉丁字母与中日文默认识别，韩文、西里尔、阿拉伯文、泰文按需下载；准确率高于微信截图 OCR，划选复制、波浪线、原位改字</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/scroll_capture_demo.webp" alt="滚动长截图与首尾无损裁切" width="100%" /><br />
      <sub><b>滚动长截图</b> · 自动滚动无缝拼接、右侧实时预览，首尾一键无损裁切</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/screen_recording_demo.webp" alt="录屏与自动运镜演播室" width="100%" /><br />
      <sub><b>录屏与自动运镜演播室</b> · 屏幕录制、智能自动运镜，一键转微信 GIF、动态 WebP 与 MP4</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/content_search_demo.webp" alt="文档内容深度搜索与行号一键复制" width="100%" /><br />
      <sub><b>文档内容搜索</b> · 穿透检索 PDF / Word / Excel / 代码正文，高亮上下文并一键复制行</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/capture_markup_demo.webp" alt="精准截图标注与默认虚线放大镜" width="100%" /><br />
      <sub><b>精准截图标注</b> · 默认虚线光学放大镜、自动吸附控件、隐私马赛克与自愈序号</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/pin_groups_demo.webp" alt="桌面贴图与多贴图分组按组切换与一键整理" width="100%" /><br />
      <sub><b>桌面贴图与贴图组</b> · F3 多图置顶与彩色分组，顶部导览条按组秒切显隐、一键磁吸平铺</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/mouse_gesture_demo.webp" alt="全局鼠标手势与屏幕边缘滚轮" width="100%" /><br />
      <sub><b>全局鼠标手势</b> · 默认停顿自动取消防误触、应用参数精准切窗、不松键瞬发与边缘滚轮调音量</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/translate_demo.webp" alt="微信级截图原位翻译与代码标识符保护" width="100%" /><br />
      <sub><b>1:1 截图原位翻译</b> · 免 Key 双通道 + 自定义大模型，智能背景修补与原位译文覆盖、代码原样保留与 0ms 原译瞬切</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/clipboard_demo.webp" alt="重启不丢的剪贴板历史与 Shift/Ctrl 批量合并粘贴" width="100%" /><br />
      <sub><b>剪贴板历史 (Alt + V)</b> · 关机重启不丢，Shift/Ctrl 按序合并粘贴、富文本、分组与托盘快捷开关</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/dialog_enhancer_demo.webp" alt="文件对话框助手 Listary 风格内嵌即搜即跳" width="100%" /><br />
      <sub><b>文件对话框助手</b> · 打开/另存为及软件自身弹窗直接搜目录一键跳，另存为文件名绝不覆盖</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/file_locksmith_demo.webp" alt="文件占用解锁与托盘快捷开关" width="100%" /><br />
      <sub><b>文件占用解锁</b> · 右键文件、搜索结果或页内直选，秒查占用进程并一键安全解锁</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="../images/zh-CN/text_expander_demo.webp" alt="全局文本扩展器：短缩写秒速展开、动态宏与零剪贴板污染" width="68%" /><br />
      <sub><b>文本扩展器</b> · 输入 <code>;date</code> / <code>;sig</code> 任意窗口秒速展开，动态宏、密码管理器避让与零剪贴板污染</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/window_manager_demo.webp" alt="原生窗口管理套件：磁吸分屏、正红细边工作区摆拍与 Fluent 增强 Alt+Tab" width="100%" /><br />
      <sub><b>原生窗口管理套件（按需启用）</b> · SnapZones 等比磁吸分屏、4px 正红细边工作区快照与增强 Alt+Tab / Alt+`（零显存、关闭零进程）</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/caps_layer_demo.webp" alt="CapsLayer 引导改键：手不离主键盘区 IJKL 方向编辑与应用级映射" width="100%" /><br />
      <sub><b>CapsLayer 引导改键（按需启用）</b> · 按住 CapsLock + IJKL 盲打方向与编辑，支持应用级预设（关闭零钩子）</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/picasa_viewer_demo.webp" alt="独立 &lt;2 MB Rust 图片查看器（复刻经典 Picasa）" width="100%" /><br />
      <sub><b>独立 &lt;2 MB 图片查看器</b> · 单文件零依赖可独立运行，复刻 Picasa 经典跟手动效，支持 4K 锐度与 RAW/PSD/WebP/AVIF/HEIC/SVG 等 41 格式</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="../images/zh-CN/presenter_zoom_demo.webp" alt="双击 Ctrl 鼠标演示交互放大、聚光灯与原生 Direct2D 按键回显" width="100%" /><br />
      <sub><b>鼠标演示放大与按键回显（双击 Ctrl）</b> · 电影级 2.2x 实时交互放大（放大态下仍可真实点击与打字）+ 聚光灯 + 原生 D2D 按键回显，PPT 放映自动护航</sub>
    </td>
  </tr>
</table>

| 模块 | 核心体验 |
| :--- | :--- |
| **极速文件搜索** | `Alt + Space` 全盘百万文件毫秒秒搜，融合中文全拼/首字母、已安装软件（`app:`）、37 个常用 Windows 系统工具（`cmd:env` 等）与 Edge/Chrome/Brave/Vivaldi 浏览器书签（`bm:`/`b:`，纯离线直接显示网站原本图标）；支持 **实时刷新**（新下载/新建文件直接出现）、**3 档内存模式**（含闲置 0 MB 休眠）、打开次数统计与自定义拖拽分类栏；选中按 `Space` 免打开快速预览（文档、PDF、代码、CAD、PSD、3D、压缩包 ZIP/7Z/RAR、字体 TTF/OTF 与音视频画面）；并附带 350 KB 轻量命令行与 MCP 工具 `tools3000-cli.exe`。 |
| **文档内容搜索** | `content:` 直接穿透检索 Word、Excel、PDF、PPT、CAD 与源代码正文，实时高亮上下文片段并支持点击行号一键复制。 |
| **剪贴板历史** | `Alt + V` 秒呼（支持托盘右键快捷打开与托盘面板一键开关），关机重启不丢历史记录；卡片直观显示复制来源软件的真实彩色图标与名称，支持向现代浏览器网页输入框、命令行终端、无边框应用及 AI 编程工具全场景智能拖拽直贴，以及 `Shift / Ctrl` 按序批量合并粘贴与删除、HTML/RTF 富文本、收藏分组、内联编辑、`Alt + 1..9` 极速瞬贴、非置顶分类一键隐藏置顶项与敏感应用自动跳过。 |
| **文本扩展器** | 在任意 Windows 应用输入短触发词（如 `;date`、`;now`、`;sig`）瞬间展开完整短语与 15 类动态宏（支持 `{{date+Nd}}` 天数偏移、随界面语言的星期 `{{weekday}}`、`{{uuid}}`、`{{timestamp}}`、`{{user}}`、剪贴板引用与 `{{cursor}}` 光标定位）；默认兼容中日韩全角符号触发（如 `；sig`）、支持保留触发边界键与实时展开预览，内置密码管理器自动避让与隐私排除标记（绝不污染剪贴板历史或 `Win + V`），关闭时零钩子零内存占用。 |
| **窗口管理套件（按需 · 默认关闭）** | 纯 Rust + Slint Fluent 独立引擎（零 WebView2、零 GPU 显存，未开启时零进程零占用）：双层共视 **磁吸分屏**与 1:1 等比磁吸画布、**工作区（Workspaces）** 4px 正红细边摆拍与桌面快捷方式、自由拖缩 **窗口速切器（`Alt+Tab` 1–9 直达秒搜 & 独立同应用 `Alt+``）**，以及零滞后焦点/置顶边框。 |
| **键盘改键（CapsLayer · 按需 · 默认关闭）** | 可重映射单键和快捷键，也能静默启动程序或命令行（可带参数）；按住 `CapsLock` 时，主键盘区 `I/J/K/L` 当方向键，并带行首/行尾/删除。按前台软件切换方案，默认关闭、零钩子，开启时附带输入法习惯提示。 |
| **文件对话框助手** | 在 Windows 原生「打开 / 另存为 / 选择文件夹」及 Tools3000 自身弹窗上方自动出现快捷导览条，像 Listary 一样直接输入搜目录一键跳转；另存为模式下严格保护底部文件名不被覆盖。 |
| **文件占用解锁** | 删不掉文件时一键找出谁在占用：在资源管理器右键文件或文件夹（可选仅按住 `Shift + 右键` 显示）、搜索结果右键，或在设置页内直接选择文件/文件夹，都能秒查占用进程并一键安全解锁；平时零内存常驻、不改系统底层，关闭即自动清理右键项。 |
| **滚动长截图** | 网页、文档与聊天记录自动滚动无缝拼接，右侧实时预览，支持首尾无损裁切（随时往回拖恢复）与长图原位标注。 |
| **精准截图标注** | `F1` 自动吸附窗口与界面控件，支持像素级取色、默认虚线光学放大镜、6 种箭头、自愈步骤序号、隐私马赛克、美化分享壳、自动复制与自动保存独立开关，以及 `Shift + F1` / `R` 快速复用固定与历史选区。 |
| **桌面贴图与贴图组** | `F3` 一键将截图或剪贴板图像置顶悬浮，支持 120Hz GPU 平滑阻尼缩放、透明调节、鼠标穿透、多贴图彩色分组与一键磁吸平铺；内置多张 4K 大图及超长截图无损冷压缩与显存卸载保护，海量贴图常驻依然极度省内存，并可按需开关贴图时自动识别文字。 |
| **50 种语言离线识字与原位翻译** | 本地离线识别 50 种语言（拉丁字母、中文、日文默认识别；韩文、西里尔字母、阿拉伯文、泰文语言包按需下载，贴图右键可单图切语种）。可划选复制、波浪线/荧光笔批注、原位改字做演示脱敏，也能提取表格和二维码。**1:1 截图原位翻译**可选免 Key 双通道，或自带 OpenAI 兼容接口 / 本地 Ollama；代码原样保留，原文和译文 0ms 切换。 |
| **录屏与自动运镜演播室** | 录屏联动键鼠回显，停止即进演播室——光标点击处智能自动运镜聚焦，搭配多款质感壁纸与声波时间轴剪辑；支持一键导出 **MP4**、**微信直发 GIF**（免点直播表情 / 可双击放大高清大图分档）与**高清动态 WebP**。 |
| **全局鼠标手势** | 按住右键一划即可切标签、后退、关窗口；默认开启「划动中途停顿自动取消」防误触，支持「运行程序」精准切回已有窗口（含 Chrome 多开不同配置）、不松键瞬发、屏幕边缘滚轮调音量/硬件亮度、8 秒彩蛋、全屏游戏自动避让与 Lua 扩展。 |
| **演示特效与远控助手** | 投屏清透键帽与双击 `Ctrl` 聚光灯；mstsc、RustDesk、ToDesk、向日葵等远控系统热键直通与卡键一键释放；侧边栏左下角内置支持本机隐私自动打码的「问题反馈」与诊断包导出通道。 |
| **Picasa 图片查看器（Rust 复刻 · 可选）** | 基于 Rust + Direct2D 复刻的经典 Picasa 轻量图片查看器（**非原版 Google Picasa 全功能套件**）。**单文件不足 2 MB、零外部运行库依赖，既可随 Tools3000 使用也可直接拎出来完全独立使用**；安装默认不勾选，勾选或设置页启用即自动关联全部 41 种支持的图片格式（附经典拍立得图标与原生深浅自适应关联面板）。在高度还原原版丝滑阻尼光标缩放、胶片缩略图涟漪、关闭收拢与整屏交叉叠化幻灯片动效的同时，**补足了原版缺失的现代功能**：4K High-DPI 100%~250%+ 物理像素锐度与 60~240Hz VSync 硬件渲染、WebP / AVIF / HEIC / SVG / QOI / DDS / 主流相机 RAW 解码、动图逐帧/倍速播控、水平与垂直无损镜像翻转及 16 种界面语言。 |

---

## 安装与下载

### 方式一：包管理器一键安装（推荐）

- **Scoop（即刻可用 · 自动绿色便携模式，配置持久化于 `data/`，升级零丢失）**：

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget（官方规范清单已就绪）**：仓库 [`packaging/winget/`](../../packaging/winget/) 已随版本自动生成并通过微软官方 `winget validate` 校验（包 ID：`Yy1.Tools3000`），收录至微软官方 [`microsoft/winget-pkgs`](https://github.com/microsoft/winget-pkgs) 源后可直接运行 `winget install Yy1.Tools3000`（当前 PR [#487469](https://github.com/microsoft/winget-pkgs/pull/487469) 尚未合并；源码环境亦可通过 `winget install -m packaging/winget` 本地安装）。

### 方式二：GitHub Releases 直接下载

前往 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)** 下载最新版本：

- **标准安装程序（`Tools3000-vX.Y.Z-Setup.exe`）** — 推荐日常使用，支持开机自启、按需组件勾选与无感覆盖升级。
- **绿色便携版（`Tools3000-vX.Y.Z-win-x64-portable.zip`）** — 解压即用，配置与数据均保存在当前目录，并支持在 `设置 -> 关于` 中一键原地热更新。
- **校验清单（`SHA256SUMS.txt`）** — 提供每次发布的 SHA-256 完整性校验值。

> **系统要求**：Windows 10（1809 及以上）/ Windows 11 / Windows Server 2019–2025，源码与构建管线原生支持 `x64` 与 `ARM64` 架构（GitHub Releases 当前预编译提供 `x64` 安装包与便携包，ARM64 设备可按[开发者指南](../DEVELOPER.md)原生编译或直接运行 `x64` 版本），依赖系统内置 Microsoft Edge WebView2 Runtime。界面原生支持 16 种语言：简体中文、繁體中文、English、日本語、한국어、Русский、Português (Brasil)、Español、Deutsch、Français、Polski、Türkçe、Tiếng Việt、Italiano、Bahasa Indonesia、العربية（阿拉伯语从右到左），默认跟随系统显示语言；也可在 `设置 -> 通用设置 -> 界面语言` 导入单个 `.t3klang.json` 自定义语言包。

### 安全校验与信任说明

为彻底消除对 Windows 桌面工具的安全顾虑，Tools3000 提供五重零黑盒验证与防投毒保障机制（完整披露见 **[SECURITY.md](../../.github/SECURITY.md)**）：

1. **官方唯一渠道与 SHA-256 完整性校验**：请仅从官方渠道（**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**、**[tools3000.org](https://tools3000.org/)** 或 **Scoop**）获取安装包，谨防第三方网盘二次打包旧版；下载后可在 PowerShell 中核对 `SHA256SUMS.txt`：
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **VirusTotal 公开查毒**：在 **[VirusTotal](https://www.virustotal.com/)** 搜索框输入发布包 SHA-256（或直接点击 Release 说明中的查毒直链），公开核验 70+ 主流杀毒引擎检测结果。
3. **代码签名策略与开源致谢（Code Signing Policy · SignPath Foundation）**：
   - Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**（由 SignPath.io 提供免费开源代码签名服务，证书由 SignPath Foundation 签发）。
   - **构建溯源**：所有公网签名发布包均严格由 GitHub-hosted Actions Runner 基于公开源码透明编译（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）。
   - **团队角色（Team Roles）**：提交者与代码审查者（Committers & Reviewers）：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)；签名审批者（Approvers）：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)。
   - **隐私合规**：详见 **[PRIVACY.md](../PRIVACY.md)** —— 核心功能 100% 本地离线运行，零个人身份信息（PII）、零设备指纹、零行为遥测；全部可选外联（更新检查、用户主动触发的在线翻译/OCR 语言包下载、可选 WebDAV/S3 云同步）均完整公开并可在设置中一键关闭实现 100% 零外联。
   - *关于 SmartScreen 提示*：在 SignPath 正式公网证书完成切换前或新版本刚发布累积云端信誉初期，Windows 可能会提示「未知发布者」；核对 `SHA256SUMS.txt` 与 VirusTotal 无误后点击 **「更多信息 -> 仍要运行」** 即可，或随时依 **[开发者指南](../DEVELOPER.md)** 从源码从零编译。
4. **内嵌 SPDX 软件物料清单（SBOM）**：每个安装包与便携包根目录均随附 `SBOM.spdx.json` 与 `THIRD_PARTY_NOTICES.txt`，所有依赖与开源许可透明可查。
5. **防评论区恶意脚本投毒声明**：Tools3000 官方在**任何情况下都不会**在 GitHub Issue 或 Discussion 评论区要求您按 `Win+R` 或在 PowerShell 中运行一行外部脚本（例如伪装成“清理缓存/修复界面”的 `irm ... | iex` 或混淆下载命令）。凡遇到此类评论均为自动化木马投毒，**切勿执行**并请直接点击举报。

---

## 开发初衷

我是 **Everything** 十多年的老用户；截图软件最早用 **QQ、微信截图**，后来换到标注方便的 **FastStone Capture**，再之后换到可以贴图的 **Snipaste**，后来因为需要滚动长截图、截图放大镜效果和文本识别，又换到了 **PixPin**；鼠标手势从 **WGestures** 一路用到 **WGestures 2**；录屏软件也前前后后换过很多款，中途还试过微软的 **PowerToys** 工具套件，但总还是缺那么几块核心拼图，最后依然得同时常驻好几个工具。

至于看图软件，国产看图工具大多充斥着弹窗广告与捆绑推广；Google 停更 **Picasa** 之后，我也在网上找过不少替代品——比如 **FastStone Image Viewer**，甚至 **Everything** 官方出品的看图软件（Void Image Viewer）——但实际用下来总觉得没有 Picasa 那种行云流水般顺手的交互与动效，折腾一圈后干脆放弃，退回将就着用 Windows 自带的照片应用。既然在打造自己的效率工具集，便顺手用 Rust + Direct2D 把心心念念的经典 Picasa 轻量看图器亲手复刻回来（不到 2 MB 单文件零依赖、也能直接独立使用），并把原版早已缺席的高分屏锐度、WebP/AVIF/HEIC/SVG/RAW 等现代格式与动图控制一并补齐。

某一天看着 Windows 系统托盘里排成一串的图标，心想：**要是能把它们合并成一个软件就好了。** 再加上日常使用时一直被几个痛点困扰——PixPin 的文本识别在识别率和速度上始终不如微信；WGestures 从某一天起总会在屏幕上残留一个很小的文本框挡住视线，只有重启软件才能消掉。趁着 AI 时代到来，我干脆自己动手，借助 AI 一步步做出了这款多合一效率工具 **Tools3000**。

给各位潜在用户做一个真诚的交代：在公开发布之前，我已经**重度自用了 4 个月**，一边渐进式开发新功能，一边陆续修掉日常遇到的各种问题。最开始还是老软件开着兜底，Tools3000 哪里用着不顺手就先切回去，修完再切回来；**而现在，我的系统托盘终于清净了，只剩下 Tools3000 这一个软件。**

当然，考虑到真实桌面环境和使用场景的复杂性，大家在实际使用中难免还会遇到新的问题。在 AI 时代，软件演进的门槛已经大大降低——无论是通过 **[GitHub Issues](https://github.com/yuan278501381/Tools3000/issues) 把问题发给我**，还是**直接参与共创（Pull Request）**，都非常欢迎我们一起把它打磨得越来越顺手。

---

## 一软替代清单

老牌专精软件各有深厚积累，Tools3000 的目标不是否定它们，而是用**一个统一界面、统一快捷键、零广告零付费墙的原生进程**，覆盖日常 90%+ 的高频组合场景，让系统托盘回归清净：

<p align="center">
  <img src="../images/compare/memory-workload-3state-zh.svg" alt="Tools3000 vs 竞品：8 大真实干活场景 3 态内存生命周期对比（基线 T0 -> 峰值 Peak -> +30s / +60s）" width="100%" />
</p>

> **交互式探索与科研级审计**：欢迎打开 **[11 款同类软件对比中心与自由内存测算](https://tools3000.org/compare.html?lang=zh)**（支持 Private WS / Commit 双口径切换、1v1 指定竞品直面对决与一键筛查「竞品独有优势」），或直接查阅 **[完整实机内存基准与 11 款对比矩阵报告](../BENCHMARK_AND_COMPARISON.md)**。
>
> <details>
> <summary><b>展开查看：8 大赛道平替覆盖与诚实边界全景图</b></summary>
> <br />
> <img src="../images/compare/feature-landscape-zh.svg" alt="Tools3000 一软平替 8 大赛道与诚实边界图谱" width="100%" />
> </details>

| 常见独立工具 | Tools3000 覆盖的日常高频场景 | 仍建议保留或搭配原工具的专精场景 |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` 毫秒级全盘文件名、拼音/首字母、`bm:` 浏览器书签与 `content:` 文档正文穿透检索，内置 350 KB 纯 Rust CLI / MCP Server，按需启动不拖慢开机 | 需要 HTTP/ETP 局域网共享搜索、EXIF/音视频全属性列索引，或强绑定既有 `es.exe` 第三方脚本语法 |
| **Ditto / Windows `Win + V` 剪贴板** | `Alt + V` 纯 Rust 原子持久化剪贴板历史（关机重启不丢），支持 `Shift / Ctrl` 批量按序合并粘贴与删除、HTML/RTF 富文本、自定义分组、内联编辑与 `Alt + 1..9` 秒贴 | 需要多台电脑之间的跨设备局域网剪贴板实时同步，或海量历史条目的云端账号漫游 |
| **Snipaste / PixPin** | `F1` 截图标注、默认虚线放大镜、滚动长截图、`F3` 120Hz 阻尼贴图分组、1:1 截图原位翻译，以及 50 种语言本地离线 OCR（拖选复制、波浪线批注与演示脱敏文本编辑） | 需要 Snipaste 对老旧特殊 GUI 控件的极致单点元素探测，或特定命令行截图工作流 |
| **WGestures / StrokesPlus** | 按住右键一划切标签/后退/关窗、不松键瞬发、屏幕边缘滚轮调音量、四角触发、全屏游戏自动避让与内置 Lua 扩展 | 需要极复杂的多键组合触发（如左键按住加右键手势）、复杂窗体区域条件或多年沉淀的宏录制脚本 |
| **各类录屏工具（如 ShareX）** | 录屏、键鼠回显、停止即进自动运镜演播室（声波剪辑与鼠标运镜），一键导出 MP4、微信直发 GIF 与动态 WebP | 需要 80+ 图床/S3/FTP/Webhook 截完自动上传工作流，或高度定制的自定义 FFmpeg 批处理流水线 |
| **Picasa 看图器 / FastStone / Windows 照片** | 可选内置不足 2 MB 的 Rust 复刻 Picasa 轻量看图器（亦可零依赖独立运行），极速开图、经典跟手动效，并补齐 4K High-DPI、WebP/AVIF/HEIC/SVG/RAW 与无损翻转等现代能力 | 需要原版 Google Picasa 的相册库扫描管理、人脸识别，或专业批量转码/RAW 后期调色修图软件 |
| **Listary 对话框跳转 / PowerToys File Locksmith** | 在 Windows「打开 / 另存为」与自身弹窗内直接输入搜目录一键跳转（严守另存文件名不覆盖）；「文件占用解锁」平时零常驻，右键文件或页内直选即可秒查占用进程并一键解锁 | 需要 Listary 全套自定义动作流/外部启动器插件，或极深度的内核句柄级强制拆锁分析 |
| **Espanso / Beeftext / AutoHotkey 短语** | 内置原生文本扩展器（开箱即用，关闭零驻留），支持即时/边界双模式触发、日期/剪贴板/光标动态宏、密码管理器自动避让、实时体验沙盒与 JSON 导入导出 | 需要复杂 YAML 表单弹窗、Shell 脚本命令动态输出或跨平台 Linux/macOS 同步配置 |
| **PowerToys FancyZones & Workspaces / AltTab** | 按需开启的纯 Rust + Slint Fluent 窗口管理套件（零显存、关闭零占用）：双层共视分屏与磁吸画布、正红细边工作区一键快照与桌面快捷方式、可拖缩增强 `Alt+Tab`（拼音搜 + `1–9` 直达）与独立 `Alt+`` | 需要 GlazeWM / Komorebi 等全自动平铺窗口管理器（i3 风格动态平铺）的极客工作流 |
| **CapsLock+ / AutoHotkey 改键** | 按需开启的可视化改键：单键和快捷键重映射、静默启动程序，以及 `Caps+IJKL` 引导层；应用级键位预设，不用手写脚本（关闭零钩子） | 需要编写复杂条件脚本、多键连发宏或键盘硬件级 QMK/VIA 刷写 |


<details>
<summary><b>展开查看：全部 28 项具体原子功能逐项平替对照与诚实边界全表（点击展开）</b></summary>
<br />

> 以下 28 项能力均支持在「功能模块」中独立开关，关闭即卸载（0 进程 / 0 钩子 / 0 内存）；也可前往 **[交互式 28 项平替工作台（支持搜关键词）](https://tools3000.org/compare.html?lang=zh#atomic)** 实时筛选。

| 场景域 | 具体原子功能 | 常见独立替代软件 | Tools3000 实装与平替结论（免费开源） |
| :--- | :--- | :--- | :--- |
| 搜索与预览 | **1. 全盘文件毫秒搜索** | Everything / Listary | `Alt+Space` 308 万 NTFS 毫秒搜 + 全拼/首字母，0M 休眠；需 HTTP/ETP 局域网共享或非 NTFS 盘监控留 Everything |
| 搜索与预览 | **2. 文档正文全文搜索** | AnyTXT / Everything 1.5 | `content:` Rust SIMD 直搜 PDF/Office/OFD/代码正文，云占位零水合（直接平替） |
| 搜索与预览 | **3. 应用程序、书签与系统命令搜索** | Listary / Flow Launcher / uTools | `app:` / `bm:` / `cmd:` 聚合应用、37 系统命令与离线原站图标书签（直接平替） |
| 搜索与预览 | **4. 文件对话框 `Ctrl+G` 快跳** | Listary Pro / QuickSwitch | 打开/另存为弹窗按 `Ctrl+G` 跳活跃目录、`Ctrl+Shift+G` 全盘目录即搜，严守文件名不覆盖（免付费墙平替） |
| 搜索与预览 | **5. 空格多格式快速预览 (QuickLook)** | QuickLook / PowerToys Peek | 免插件直看 RAW/PSD/CAD/3D/字体/压缩包/PDF，退场 14.5M（低 Peek 42.8x）；需 `.qlplugin` 或 DOpus/TC 空格直连留 QuickLook |
| 搜索与预览 | **6. AI 本地搜索 CLI & MCP Server** | `es.exe` / Node MCP | 350 KB 纯 Rust 零依赖直连 Claude / Cursor / Windsurf，屏蔽 `.ssh`/`.env`（按需启用） |
| 截图与翻译 | **7. 区域截图与控件吸附** | Snipaste / PixPin / 微信截图 | `F1` 控件吸附、8 色值吸管、虚线放大镜、`Shift+F1` 重复选区与固定选区工作台（直接平替） |
| 截图与翻译 | **8. 15 类矢量标注与美化外壳** | Snipaste PRO / PixPin Pro / CleanShot | 6 种箭头、自愈序号、OpenCV 杂物消除、原位文本编辑、画布/macOS 美化外壳全免费（免付费墙平替） |
| 截图与翻译 | **9. 智能滚动长截图** | PixPin / FastStone Capture | 自动/手动无缝拼接、自动剥离固定导航栏、磁盘防 OOM、首尾无损裁切（直接平替） |
| 截图与翻译 | **10. 桌面置顶贴图与 8 向缩放** | Snipaste / PixPin | `F3` 120Hz 缩放 + 四边/四角等比拖拽缩放 + 半透明穿透 + 4K 无损冷压缩 + 实景选字（直接平替） |
| 截图与翻译 | **11. 32 色贴图分组与磁吸平铺** | Snipaste / PixPin | 32 色贴图分组、顶部导览条按组一键切换显隐与磁吸平铺整理（直接平替） |
| 截图与翻译 | **12. 50 种语言本地离线 OCR** | 微信 OCR / PixPin Pro / PowerToys OCR | 内置 PP-OCRv6（约 30 MB，覆盖 50 种语言，GPU/CPU 三级容灾）、红章穿透、表格重建全免费；需转 Word/LaTeX 留 PixPin Pro |
| 截图与翻译 | **13. 1:1 截图原位翻译 & `Alt+X` 划词译** | 微信截图翻译 / PixPin Pro / Bob / Pot | 免 Key 双源 + BYOK(DeepSeek/OpenAI/Ollama/DeepL)，无痕覆写、代码保护、0ms 切换（免付费墙平替） |
| 录屏与演示 | **14. 高清录屏与动图导出** | PixPin / ScreenToGif / ShareX | 免费无水印导 H.264/H.265 MP4、微信直发紧凑 GIF、动态 WebP，退场 5.1~10.5M（直接平替） |
| 录屏与演示 | **15. 自动运镜录屏演播室** | FocuSee ($199) / Screen Studio | 弹簧跟焦、3D 运镜、49 背景、声波剪辑、离线字幕 SRT、0 显存残留；需摄像头 AI 抠像/提词器留 FocuSee |
| 录屏与演示 | **16. 鼠标演示放大（双击 `Ctrl`）与聚光灯** | ZoomIt / Find My Mouse | 2.2x 电影级交互放大（放大态下可真实点击打字）+ 聚光灯 + 点击波纹 + PPT 护航（直接平替） |
| 录屏与演示 | **17. 屏幕按键可视化回显 (Keycast)** | Keyviz / Carnac | 原生 Direct2D 极低占用（非 206M WebView2）+ 录屏自动停靠 + PPT 护航；需 3D 机械键帽留 Keyviz |
| 手势与输入 | **18. 全局鼠标手势、边缘滚轮与触发角** | WGestures 2 / StrokesPlus | 多键自定义、停顿防误触、边缘滚轮调音亮、33 款 CAD/3D 0ms 右键直通（免付费墙平替） |
| 手势与输入 | **19. 手势 Lua 自动化脚本引擎** | StrokesPlus.net / WGestures 2 Pro | 内置完整 Lua 脚本动作编排按键、窗口与外部命令，100% 免费开源（免付费墙平替） |
| 手势与输入 | **20. 重启不丢的历史剪贴板 (`Alt+V`)** | Ditto / EcoPaste / CopyQ / Win+V | 纯 Rust 持久化、接管 `Win+V` 不弹开始菜单、重命名零失焦粘贴、拖贴与图片 OCR；需局域网多机同步留 Ditto |
| 手势与输入 | **21. 全局文本扩展器（快捷短语）** | Espanso / Beeftext / AutoHotkey | 可视化 GUI + 15 动态宏 + 中日韩全半角标点等价 + 避让密码管理器；需 Form 表单/Shell 注入留 Espanso |
| 手势与输入 | **22. 键盘改键与 CapsLayer（按需）** | CapsLock+ / AutoHotkey / PowerToys Keyboard | 可视化重映射单键和快捷键、静默启动程序，以及 `Caps+IJKL` 主键区方向/编辑；应用级预设，关闭零钩子（直接平替） |
| 窗口与多屏 | **23. 磁吸分屏 (`SnapZones`)** | PowerToys FancyZones | Rust+Slint（0 显存、关闭 0 进程）：双层共视分屏 + 1:1 磁吸画布，退场 30.2M（低 8.2x）（直接平替） |
| 窗口与多屏 | **24. 工作区快照 (`Workspaces`)** | PowerToys Workspaces | 识别目录/IDE 项目 + 正红细边一键恢复 + 置顶快捷面板，退场 17.0M（低 14.5x）（直接平替） |
| 窗口与多屏 | **25. 增强 `Alt+Tab` & 同应用 `Alt+``** | AltTab / PowerToys Window Hopper | 双栏 DWM 实时缩略图、拼音搜窗、`1–9` 瞬跳、UWP 全兼容（直接平替） |
| 看图与系统 | **26. 独立 `<2 MB` 图片查看器** | Google Picasa / FastStone / Windows 照片 | Rust+D2D 复刻 Picasa 动效，单文件零依赖可独立用，4K 锐度与 41 格式（RAW/PSD/AVIF/SVG），零广告（直接平替） |
| 看图与系统 | **27. 文件占用解锁（按需零常驻）** | LockHunter / PowerToys File Locksmith | 平时 0 进程 0 内存，右键秒查全部占用进程并一键解锁（直接平替） |
| 看图与系统 | **28. 端到端加密云备份 & 远控防卡键** | 商业账号同步 / 手动脚本 | 免账号 OneDrive/WebDAV/S3 + AES-256-GCM 同步配置与 Lua 脚本；一键解救远控修饰键卡死 |

</details>
---

## 常用快捷键与入口/文件位置速查

所有快捷键均可在设置中心自由修改并自动检测冲突：

| 快捷键 | 功能 |
| :--- | :--- |
| `Alt + Space` | 呼出 / 隐藏极速搜索（支持 `app:` / `cmd:` / `bm:` / `content:`，选中结果按 `Space` 快速预览） |
| `Alt + V` | 呼出 / 隐藏剪贴板历史（支持 `Shift / Ctrl` 按序合并粘贴与 `Alt + 1..9` 瞬贴，也可在托盘右键菜单打开） |
| `F1` / `Shift + F1` | 区域截图、标注与一键原位翻译（`Shift + F1` 直接重复上次选区截图，截图内按 `R` 切换历史/固定选区） |
| `F3` | 将剪贴板图像或文本置顶贴图 |
| 快速双击 `Ctrl` | 唤起 / 关闭鼠标聚光灯 |
| `Ctrl + Alt + Backspace` | 远控修饰键卡死一键释放（或快速双击右侧 `Ctrl`） |

### 界面入口与本地数据路径

完整兼容包含中文、日文、韩文、俄文、西葡等非英文字符的安装目录与 Windows 用户名：

| 项目 | 界面入口 / 标准安装路径 | 绿色便携版路径 |
| :--- | :--- | :--- |
| **配置云端与同步盘备份** | `系统总控 -> 通用设置 -> 配置云端与同步盘备份`（自动识别 OneDrive/Google Drive/Dropbox/iCloud/坚果云，内置 WebDAV 与 S3 通道及可选端到端加密） | 同左（本机凭据经系统加密保护，恢复前自动生成本地保险副本） |
| **内存策略与回收时间表** | `洞察与关于 -> 内存策略`（4 层 10 项按需挂起、闲置卸载与自动回收只读时间表） | 同左 |
| **贴图自动识字 & 选区管理** | `效率工具 -> 截图与录屏 -> 贴图与固定选区`（「贴图时自动识别文字」开关与置顶固定选区工作台） | 同左 |
| **文件占用解锁** | 设置：`系统总控 -> 功能模块`、`效率工具 -> 文件占用解锁`；快捷：`托盘右键面板`、`文件右键`、`搜索结果右键` | 同左（仅写入当前用户右键项，平时零常驻、关闭即自动清理） |
| **搜索原图标 / 实时刷新 / 内存模式** | `效率工具 -> 文件搜索`（图标风格 / 实时监控 / 服务内存管理）；搜索窗底部状态栏支持一键开关实时监控 | 同左（浏览器书签原站图标纯离线读取本地缓存，零联网） |
| **50 种语言离线识字包** | `效率工具 -> 文本识别与翻译` / 贴图右键 `识字语种`；模型存于 `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<程序目录>\data\models\ocr\` |
| **剪贴板历史数据** | 托盘右键面板一键开关；数据存于 `%LOCALAPPDATA%\Tools3000\clipboard\` | `<程序目录>\data\clipboard\` |
| **全局配置与诊断日志** | 配置 `%LOCALAPPDATA%\Tools3000\config\config.json`；日志 `%LOCALAPPDATA%\Tools3000\logs\tools3000.log`（左下角「问题反馈」导出前会自动抹除路径用户名、IP、邮箱等隐私） | `<程序目录>\data\config\` 与 `<程序目录>\data\logs\` |
| **独立命令行与看图工具** | `C:\Program Files\Tools3000\tools3000-cli.exe`（命令行 / MCP）与 `Tools3000_Picasa_Viewer.exe`（独立看图器） | `<程序目录>\tools3000-cli.exe` 与 `Tools3000_Picasa_Viewer.exe` |

---

## 隐私与网络透明声明

- **本地优先、核心离线可用**：文件索引、文档搜索、持久化剪贴板、离线 OCR 与键鼠统计均 100% 在本地完成，断网可用；仅检查更新或您主动触发的在线功能（点击翻译、下载 OCR 扩展包、手动配置的 WebDAV/S3 云同步）才会产生外联请求。
- **零个人身份与行为遥测、无账号**：无广告弹窗、无需登录，**绝不收集或存储任何个人身份信息、设备 ID/指纹、IP 日志、Cookie、文件内容或操作频次/行为遥测**。
- **透明开源更新网关（三槽物理脱钩 · 设置页可实时查看明文）**：为消除匿名访问 GitHub API 403 限流并了解真实硬件与模块偏好，同时彻底杜绝跨维度设备指纹，检查更新默认经开源的 [`api.tools3000.org`](../../infra/update-worker/) 边缘网关发送 3 条彼此脱钩、当场拆散为单维整数的极简请求（零 IP/零设备 ID）：
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # 每月 1 次，不含版本/系统/模块
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # 满 72h 后每月 1 次，不含硬件/版本
  ```
  在 **`设置 -> 系统总控 -> 通用设置 -> 隐私与数据透明`** 中可随时展开查看本机完整明文或一键关闭匿名计数（关闭后 `/v1/env` 与 `/v1/mod` 零请求，仅留纯无参 `GET /v1/latest`），关闭自动检查更新即可实现 100% 零外联；完整字段级披露见 **[PRIVACY.md](../PRIVACY.md)**。
- **按需轻量**：所有模块均可自由开关，搜索服务严格遵循按需启动（`DEMAND_START`），日常待机几乎零感知。
---

## 参与共创与反馈

- **报告问题**：推荐直接在软件内点击 **设置窗口左下角「问题反馈」**（或 **`设置 -> 关于 -> 问题反馈`**），支持 `Ctrl + V` 直接粘贴截图，并在本地自动抹除用户名路径、邮箱、IP 与密钥等隐私后一键导出诊断包（含最近 1000 行日志）或预填 GitHub Issue；也可以直接通过 **[Bug Report 模板](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** 手动提交。
- **需求建议**：有好用的顺手小功能想法，欢迎提交 **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** 或前往 **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)** 交流。
- **社区交流与友链**：欢迎前往 **[LINUX DO](https://linux.do/)** 社区分享使用体验与改进建议。
- **代码共创**：非常欢迎提交 Pull Request（也欢迎借助 AI 共同打磨），构建与开发细节请参阅 **[开发者指南](../DEVELOPER.md)** 与 **[包管理器维护说明](../../packaging/README.md)**。

---

## Star History

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## 开源致谢

Tools3000 的诞生离不开以下优秀开源项目、模型社区与公益基础设施的支持：

- **开源代码签名**：Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**。
- **核心开源基座**：**[FFmpeg](https://ffmpeg.org/)**（含 `x264`、`libvpx`、`Opus`、`OpenH264`）、**[OpenCV](https://opencv.org/)**、**[Slint](https://slint.dev/)**、**[Lua](https://www.lua.org/)** 与 **[sol2](https://github.com/ThePhD/sol2)**、**[spdlog](https://github.com/gabime/spdlog)**、**[fmt](https://github.com/fmtlib/fmt)**、**[nlohmann/json](https://github.com/nlohmann/json)**、**[React](https://react.dev/)**、**[Lucide Icons](https://lucide.dev/)** 与 **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**（全部上游依赖完整许可正文与软件物料清单随每个发布包附带于 `THIRD_PARTY_NOTICES.txt` 与 `SBOM.spdx.json`）。
- **开源 AI 模型（按需下载）**：**[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)**（`PP-OCRv6` / `PP-OCRv4`，Apache-2.0）与 **[RapidOCR](https://github.com/RapidAI/RapidOCR)**（Apache-2.0）提供 50 种语言的本地离线 OCR 模型，**[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**（`andraniksargsyan/migan`，MIT）提供可选智能消除与无痕底纹修复模型。
- **开源交互致敬**：**[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**（MIT）为自由缩放双栏窗口速切器（`Alt+Tab`）提供了宝贵的交互灵感。

---

## 文档与许可

- **开发、隐私与安全**：贡献指南见 **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**，源码编译与插件扩展见 **[开发者指南](../DEVELOPER.md)**，隐私与网络透明声明见 **[PRIVACY.md](../PRIVACY.md)**，安全披露见 **[SECURITY.md](../../.github/SECURITY.md)**，版本变更见 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**。
- **合法用途声明**：内置截图文本编辑与图像清理仅面向合法文档排版、截图翻译与演示隐私脱敏，严禁用于伪造金融凭证、聊天记录、公文证件、司法证据或去除他人版权标识（详见 **[SECURITY.md](../../.github/SECURITY.md)**）。
- **开源协议**：本项目基于 **[GNU GPL v3.0](../../LICENSE)** 开源（附 [Windows / WebView2 链接豁免](../../LICENSE-EXCEPTION.md)）。
- **版权声明**：`Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
