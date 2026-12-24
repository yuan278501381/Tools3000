# Tools3000 开发者指南

本文档面向参与源码编译、架构研究、插件扩展与发布维护的开发者。面向普通用户的产品介绍与下载方式请返回 [简体中文 README](i18n/README.zh-CN.md) 或 [English README](../README.md)。

> 版权声明：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License

---

## 技术栈与纯原生系统架构 (v1.7.0+)

自 **v1.7.0** 起，Tools3000 已全面淘汰 Microsoft Edge WebView2 及历史 React 前端工程，定型为 **100% 纯原生 C++20 微内核 + Rust 原生 UI 与高性能引擎（GPUI 0.3 / Slint / Direct2D）** 的多进程隔离架构：

- **C++20 原生宿主与动态插件 (`Tools3000.exe` / `Tools3000Core.dll` / `plugins/Plugin_*.dll`)**：
  - 负责全局热键、1000Hz 低级鼠标钩子与三键摇杆/划动手势、Direct2D / DirectComposition 高帧率硬件加速浮层（截图、全景滚动长截屏、精准标注、120Hz 桌面贴图与多帧 GIF 播放、录屏与自动运镜演播室、按键回显 Keycast、双击 Ctrl 演示放大与聚光灯）、文件对话框助手、文件占用解锁、`.t3kpack` 加密备份同步、Windows Server 多会话隔离与 IPC 总线。
  - 全链路原生兼容 16 语种非 ASCII Unicode 安装路径与 Windows 用户名。
- **Rust GPUI 0.3 原生桌面 UI 宿主 (`Tools3000_GpuiHost.exe` — `src/ui_gpui/` + `src/ui_shared/`)**：
  - 承载全部交互式桌面窗口：设置中心与新手向导、全局秒搜、QuickLook 空格文件预览、托盘 Bento 菜单、上下文超级面板、原生待办清单 To Do（基于 `src/ui_shared/todo_engine/`）以及独立多引擎翻译窗。
  - 共享 `src/ui_shared/` 下的 `design_tokens`、`ipc_client`、`settings_model`、`todo_engine`、`win32_shell`，支持 5 档 Windows 11 原生材质、16 语种与阿拉伯语 (`ar`) 原生 RTL 镜像。
- **Rust Slint 原生子系统 (`Tools3000_ClipboardUi.dll` & `Tools3000_WindowKit.exe`)**：
  - `src/clipboard_ui/` + `src/clipboard/rust_clipboard/`：纯 Rust 原子持久化剪贴板历史引擎（5,000 条保留、重命名零失焦原位直填、简洁分组栏）与 Slint 原生面板；
  - `src/window_kit/`：独立按需窗口管理进程（磁吸分屏 SnapZones、工作区快照 Workspaces、Fluent `Alt+Tab` / `Alt+``），默认关闭时零进程、零内存。
- **按需索引服务 (`Tools3000_Service.exe` + `src/service/rust_content/`)**：
  - 严格遵循 `DEMAND_START`（开机绝不自启）契约，负责 NTFS MFT/USN 百万级索引、Live Watch 增量刷新、3 档可配置内存策略与 Rust SIMD 多格式文档正文检索。
- **独立零依赖 Rust 引擎与副产物**：
  - `src/keyboard_remapper/rust_engine/`：低延迟键盘映射与 CapsLayer 引擎；
  - `tools3000-cli.exe`（`src/cli/`）：约 350 KB 单文件命令行工具与只读本地 AI MCP (`stdio`) Server；
  - `Tools3000_Picasa_Viewer.exe`（`src/viewer/`）：不足 2 MB、零外部运行库依赖的 Rust + Direct2D 独立 Picasa 风格图片查看器（支持 41 种格式与一键 OCR）。

```mermaid
flowchart TB
    User["全局热键 / 鼠标手势 / 托盘入口 / CLI & MCP"] --> Host["Tools3000.exe (C++20 核心微内核宿主)"]
    Host --> Core["Tools3000Core.dll (配置 / 事件总线 / IPC / 文件解锁 / 会话隔离 / 备份 / 内存回收)"]
    Host --> Plugins["原生 C++ 动态插件 (Capture / Search / Gesture / Keycast / DialogEnhancer)"]
    Host --> D2D["Direct2D / DComp 硬件浮层 (截图 / 滚动长截屏 / 贴图 / 录屏 / 手势轨迹 / Keycast / 放大镜)"]
    Host <--> Gpui["Tools3000_GpuiHost.exe (Rust GPUI 0.3: 设置 / 搜索 / QuickLook / 托盘 / 超级面板 / To Do / 翻译窗)"]
    Host <--> Clip["Tools3000_ClipboardUi.dll (Rust + Slint 剪贴板面板 & 原子持久化引擎)"]
    Host <--> WinKit["Tools3000_WindowKit.exe (Rust + Slint 窗口管理套件 · 默认关闭 0 进程)"]
    Plugins <--> Service["Tools3000_Service.exe (DEMAND_START: NTFS MFT / USN + Rust SIMD 正文引擎)"]
    Cli["tools3000-cli.exe (CLI / AI MCP)"] <--> Service
```

---

## 仓库核心目录结构

| 目录 | 职责说明 |
| :--- | :--- |
| `src/core/` | C++20 核心共享库（`Tools3000Core.dll`）：配置管理、IPC 桥接、事件总线、备份加密、文件解锁、更新检查、多会话隔离与内存修剪 |
| `src/capture/` `src/ocr/` `src/gesture/` `src/keycast/` `src/dialog/` `src/search/` `src/text_expander/` `src/tray/` | 原生 C++ 插件与 Direct2D 浮层、截图/长截屏/标注/录屏演播室、离线 OCR 与自定义多模态识图、鼠标与摇杆手势、文本扩展与托盘交互 |
| `src/ui_gpui/` | Rust GPUI 0.3 桌面 UI 宿主（`Tools3000_GpuiHost.exe`），承载设置中心、全局搜索、QuickLook、托盘菜单、超级面板、To Do 与独立翻译窗 |
| `src/ui_shared/` | Rust UI 共享工作区：`design_tokens`、`ipc_client`、`settings_model`、`todo_engine`（待办核心引擎）、`win32_shell` |
| `src/clipboard/` `src/clipboard_ui/` | 剪贴板 C++ 桥接、Rust 原子持久化引擎（`rust_clipboard/`）与 Slint 原生面板（`Tools3000_ClipboardUi.dll`） |
| `src/window_kit/` | 独立按需窗口管理套件（`Tools3000_WindowKit.exe`）：SnapZones、Workspaces 与增强 `Alt+Tab` |
| `src/keyboard_remapper/` | 键盘映射与 CapsLayer 引导层（含 `rust_engine/`） |
| `src/service/` | 按需搜索服务（`Tools3000_Service.exe`）与 Rust SIMD 文档正文检索库（`rust_content/`） |
| `src/cli/` `src/viewer/` | 独立零依赖副产物：`tools3000-cli.exe`（CLI / MCP）与 `Tools3000_Picasa_Viewer.exe`（Rust + D2D 看图器） |
| `i18n/locales/` | 全仓 **16 语种**单一事实源词典（`zh.json`、`zh-TW.json`、`en.json`、`ja.json`、`ko.json`、`ru.json`、`pt-BR.json`、`es.json`、`de.json`、`fr.json`、`pl.json`、`tr.json`、`vi.json`、`it.json`、`id.json`、`ar.json`），支持阿拉伯语 RTL 布局镜像 |
| `scripts/` `scripts/gates/` | CAT-TIA 智能测试总控（`test.ps1`）、Build-Once 发版总控（`release.ps1`）、多 Provider 签名脚本与静态门禁（i18n、日志、工作集修剪、路径编码校验） |
| `tests/` | C++ 7 大高内聚领域测试集（`Tools3000Tests_<Domain>.exe`）与生命周期 / 实机打包 E2E 测试 |
| `packaging/` | Inno Setup 安装脚本（`installer/installer.iss`）、PowerShell 卸载脚本与 Winget 清单（`winget/`） |

---

## 运行期关键目录与数据路径

| 类别 | 标准安装模式路径 | 绿色便携模式路径 | 说明 |
| :--- | :--- | :--- | :--- |
| **主程序与独立工具** | `C:\Program Files\Tools3000\` | `<解压目录>\` | 包含 `Tools3000.exe`、`Tools3000_GpuiHost.exe`、`Tools3000_ClipboardUi.dll`、`Tools3000_WindowKit.exe`、`Tools3000_Service.exe`、`tools3000-cli.exe`、`Tools3000_Picasa_Viewer.exe` 与 `plugins\Plugin_*.dll` |
| **配置文件** | `%LOCALAPPDATA%\Tools3000\config\config.json` | `<解压目录>\data\config\config.json` | 全局设置、快捷键、手势与模块开关单一事实源 |
| **剪贴板与待办存储** | `%LOCALAPPDATA%\Tools3000\clipboard\` & `todo\` | `<解压目录>\data\clipboard\` & `todo\` | Rust 原子持久化剪贴板索引/媒体目录与 To Do 数据库 |
| **离线 OCR 模型目录** | `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<解压目录>\data\models\ocr\` | 50 语种离线 OCR 基础包及按需下载语言包 |
| **运行诊断日志** | `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` | `<解压目录>\data\logs\tools3000.log` | 分级滚动日志（问题反馈导出诊断包自动执行 10 规则隐私脱敏） |
| **右键菜单注册** | `HKCU\Software\Classes\...\Tools3000*` | 同左（纯当前用户 `HKCU`） | 零 Explorer DLL 注入，关闭模块或卸载自动清理 |

---

## 从源码构建、测试与发版

### 环境要求

- **操作系统**：Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025（原生支持 `x64` 与 `ARM64`，无 WebView2 SDK 依赖）
- **C++ 工具链**：Visual Studio 2022 或 Build Tools（勾选「使用 C++ 的桌面开发」工作负载，支持 C++20）
- **Rust 工具链**：`rustc` / `cargo` 1.85+（用于编译 GPUI 宿主、Slint 面板、WindowKit、正文 SIMD、剪贴板、键盘映射、CLI/MCP 与看图器）
- **构建与脚本工具**：CMake 3.25+、PowerShell 7+ (`pwsh`)、Git 2.40+
- **Node.js 20+（仅用于静态规范门禁）**：全仓已无前端框架构建，Node.js 仅用于执行 `scripts/gates/` 下的静态校验脚本（16 语种 i18n 7 重门禁、日志国际化、工作集修剪与编码门禁）

### 一键编译与打包

```powershell
# 1. 克隆仓库
git clone https://github.com/yuan278501381/tools3000.git
cd tools3000

# 2. 编译 Rust 全部原生 Crate、C++ 核心与插件，执行门禁并产出安装版与便携包
pwsh -NoProfile -File .\deploy.ps1
```

构建完成后（版本号自动读取根目录 `VERSION`）：
- 纯净可执行目录位于 `deploy_dist\`
- 标准安装程序位于 `Output\Tools3000-v<VERSION>-Setup.exe`
- 绿色便携包位于 `Output\Tools3000-v<VERSION>-win-x64-portable.zip`

### CAT-TIA 统一智能测试 (`scripts/test.ps1`)

全仓 7 大 C++ 领域单测、全部 Rust Workspace 单测、静态规范门禁与 E2E 统一收敛至 `scripts/test.ps1`（支持基于真实依赖图与内容指纹的增量校验）：

```powershell
pwsh scripts/test.ps1 -Mode smart         # L0 编码微循环：仅跑改动受影响的测试与静态门禁
pwsh scripts/test.ps1 -Mode affected      # L1 提交前增量门禁（基于 origin/main...HEAD）
pwsh scripts/test.ps1 -Mode release       # L2 发版权威门禁（全仓逻辑覆盖 + 打包成品实机冒烟）
pwsh scripts/test.ps1 -Mode full-nocache  # L3 全量冷复验（忽略缓存，跑满全部测试）
```

### 本地试跑 + GitHub Actions 官方云发版流水线 (`scripts/release.ps1` + `.github/workflows/release.yml`)

```powershell
# 阶段一：在当前短期专题分支按目标版本号单次构建、签名、安全扫描与全量门禁，并装机实测（不触碰 main / Tag / GitHub）
pwsh scripts/release.ps1 -StageOnly -Install

# 阶段二：本机实测确认无误后，合入 main、清理短分支并触发 GitHub Actions 云发版（产出 4 件套含 Ed25519 .sig 与 SLSA 溯源证明）
pwsh scripts/release.ps1 -CloudRelease

# 如需发布 GitHub Pre-release 尝鲜测试版（不合入 main、不更新稳定直链与 Scoop/Winget）
pwsh scripts/release.ps1 -PreRelease
```

---

## 专题与进阶文档

- [v1.7.0 纯原生架构定型与演进实录](ARCHITECTURE_V2_NATIVE.md)
- [实机内存基准与 11 款效率软件全景对比报告](BENCHMARK_AND_COMPARISON.md)
- [多会话并发架构与公网可信代码签名指南](CODE_SIGNING_AND_MULTI_SESSION.md)
- [C++ 原生动态插件开发指南](plugin-development.md)
- [Lua 扩展脚本 API 参考](api/lua-api.md)
- [内存收缩与性能调优实录](performance-tuning.md)
- [性能基线采集与验证协议](performance-baseline.md)
- [版本号管理与发布流水线规范](versioning.md)
- [Authenticode 自动化数字签名说明](release-signing.md)
- [SignPath 开源代码签名配置指南](signpath-setup-guide.md)
- [WinGet 包分发提交指南](winget-submission-guide.md)
