# Tools3000 开发者指南

本文档面向参与源码编译、架构研究、插件扩展与发布维护的开发者。面向普通用户的产品介绍与下载方式请返回 [简体中文 README](i18n/README.zh-CN.md) 或 [English README](../README.md)。

> 版权声明：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License

---

## 技术栈与纯原生系统架构 (100% 纯 Rust 2024)

Tools3000 已全面淘汰 Microsoft Edge WebView2、旧版 React 前端工程以及历史 C++/CMake/Slint 组件，定型为 **100% 纯 Rust 2024（50 个 Workspace Crate · 7 个原生可执行产物 · GPUI 0.3 + Direct2D/DComp）** 的多进程隔离架构：

- **主宿主微内核 (`Tools3000.exe` — `crates/t3k-app/` 及核心业务域 Crate)**：
  - 负责全局热键、1000Hz 低级键鼠钩子（`t3k-hooks`）与三键摇杆/划动手势（`t3k-gesture`）、动作流 2.0（`t3k-actions`）、文本扩展器（`t3k-text-expander`）、键鼠映射（`t3k-remapper`）、文件对话框助手（`t3k-dialog`）、`.t3kpack` 加密备份同步（`t3k-backup`）、Ed25519 更新校验（`t3k-update`）、Windows Server 多会话隔离（`t3k-isolation`）与 IPC 总线（`t3k-ipc` / `t3k-protocol`）。
  - 主宿主通过 `client` 特性消费视觉域逻辑，在 `Cargo.lock` 传递闭包中保持 **0 图形/D2D/D3D11/ORT/OpenCV 重型依赖**，全链路原生兼容 16 语种非 ASCII Unicode 安装路径与 Windows 用户名。
- **Rust GPUI 0.3 原生桌面 UI 宿主 (`Tools3000_GpuiHost.exe` — `src/ui_gpui/` + `src/ui_shared/`)**：
  - 承载全部交互式桌面窗口：设置中心与新手向导、全局秒搜、QuickLook 空格文件预览、托盘 Bento 菜单、上下文超级面板、原生待办清单 To Do（基于 `src/ui_shared/todo_engine/`）、持久化剪贴板历史面板（基于 `src/clipboard/rust_clipboard/`）以及独立多引擎翻译窗。
  - 共享 `src/ui_shared/` 下的 `design_tokens`、`ipc_client`、`settings_model`、`todo_engine`、`win32_shell` 及底座 `t3k-color` / `t3k-i18n`，支持 5 档 Windows 11 原生材质、16 语种与阿拉伯语 (`ar`) 原生 RTL 镜像，以最小权限 Medium-IL 运行兼顾全局原生拖放。
- **Direct2D / DComp 原生浮层与窗口管理宿主 (`Tools3000_Overlay.exe` — `crates/t3k-overlay-host/`)**：
  - 负责 Direct2D / DirectComposition 高帧率硬件加速浮层（`t3k-capture-grab` 截图与控件吸附、`t3k-capture-scroll` 滚动长截屏与拼图、`t3k-capture-markup` 精准标注、`t3k-capture-pin` 120Hz 桌面贴图与 GIF 播放、`t3k-capture-record` 录屏与自动运镜演播室、按键回显 `t3k-keycast`、双击 Ctrl 演示放大与聚光灯 `t3k-overlays`）以及按需启停的窗口管理套件（`crates/t3k-window-manager/`：磁吸分屏 SnapZones、工作区快照 Workspaces、增强 `Alt+Tab` / `Alt+``，关闭时零占用）。
- **短命隔离 Worker (`Tools3000_Worker.exe` — `crates/t3k-media-worker/`)**：
  - 隔离执行离线 PP-OCRv6（`t3k-ocr`）、FFmpeg 视频导出与高危第三方 Shell/COM 调用，任务完成立即退出归还全部 RAM/VRAM（闲置 0 MB）。
- **按需索引服务 (`Tools3000_Service.exe` — `crates/t3k-service/` + `src/service/rust_content/`)**：
  - 严格遵循 `DEMAND_START`（开机绝不自启）契约，负责 NTFS MFT/USN + SMB/NAS/UNC 与挂载卷索引、Live Watch 增量刷新、3 档可配置内存策略与 Rust SIMD 多格式文档正文检索。
- **独立零依赖 Rust 工具与副产物**：
  - `src/keyboard_remapper/rust_engine/`：低延迟键盘映射与 CapsLayer 引擎；
  - `tools3000-cli.exe`（`src/cli/`）：约 350 KB 单文件命令行工具与只读本地 AI MCP (`stdio`) Server；
  - `Tools3000_Picasa_Viewer.exe`（`src/viewer/`）：不足 2 MB、零外部运行库依赖的 Rust + Direct2D 独立 Picasa 风格图片查看器（支持 41 种格式、原生打印与一键 OCR）。

```mermaid
flowchart TB
    User["全局热键 / 鼠标手势 / 托盘入口 / CLI & MCP"] --> Host["Tools3000.exe (t3k-app 纯 Rust 核心微内核宿主)"]
    Host <--> Gpui["Tools3000_GpuiHost.exe (Rust GPUI 0.3 Medium-IL: 设置 / 搜索 / QuickLook / 剪贴板 / 托盘 / 超级面板 / To Do / 翻译窗)"]
    Host <--> Overlay["Tools3000_Overlay.exe (Rust D2D / DComp 浮层宿主: 截图 / 长截屏 / 贴图 / 录屏演播室 / 手势轨迹 / Keycast / 放大镜 / 窗口管理)"]
    Host <--> Worker["Tools3000_Worker.exe (短命隔离 Worker: 离线 OCR / 视频导出 / 进程外 Shell & COM)"]
    Host <--> Service["Tools3000_Service.exe (DEMAND_START: NTFS MFT / USN + SMB / NAS + Rust SIMD 正文引擎)"]
    Cli["tools3000-cli.exe (CLI / AI MCP)"] <--> Host
    Cli <--> Service
```

---

## 仓库核心目录结构

| 目录 | 职责说明 |
| :--- | :--- |
| `crates/t3k-app/` | 主程序入口与核心编排宿主（`Tools3000.exe`），聚合配置、RPC 域、合规门卫、监督器与 IPC 路由，保持零图形重依赖 |
| `crates/t3k-{isolation,logging,system,color,i18n,config,protocol,extension-sdk}/` | 底层纯净底座 Crate：多会话与令牌降权隔离、结构化日志、系统路径/原子落盘/几何基础、跨屏 ICC 色彩与主题配方、16 语种词典底座、配置存储、线协议与扩展 SDK |
| `crates/t3k-{hooks,ipc,lua,actions,gesture,keycast,remapper,text-expander,dialog,search,clipboard,backup,update,translate,diagnostics,tray}/` | 核心效率域 Crate：1000Hz 低级钩子、命名管道/SHM 环、可信 Lua 通道、动作流 2.0、鼠标手势、按键回显、键鼠映射、文本扩展、对话框快跳、搜索、剪贴板、加密备份、Ed25519 更新与翻译 |
| `crates/t3k-{graphics,screen-selector,overlays,ocr,capture-*}/` | 图形与视觉域 Crate：`t3k-graphics`（D2D/D3D11/DComp 渲染管线）、6 个支持轻量 `client` 特性的视觉域 Crate（截图/标注/贴图/长截屏/录屏/演示浮层）与离线 OCR |
| `crates/t3k-overlay-host/` `crates/t3k-window-manager/` | 原生 D2D 浮层与桌面展示宿主（`Tools3000_Overlay.exe`）及按需窗口管理套件（SnapZones / Workspaces / Alt+Tab） |
| `crates/t3k-media-worker/` `crates/t3k-service/` | 短命重型隔离 Worker（`Tools3000_Worker.exe`）与按需搜索索引服务（`Tools3000_Service.exe`） |
| `src/ui_gpui/` `src/ui_shared/` | Rust GPUI 0.3 桌面 UI 宿主（`Tools3000_GpuiHost.exe`）与共享前端底座（`design_tokens`、`ipc_client`、`settings_model`、`todo_engine`、`win32_shell`） |
| `src/clipboard/rust_clipboard/` `src/keyboard_remapper/rust_engine/` `src/service/rust_content/` | Rust 高性能专项核心库：原子持久化剪贴板、低延迟键盘映射与 SIMD 文档正文搜索引擎 |
| `src/cli/` `src/viewer/` | 独立零依赖副产物：`tools3000-cli.exe`（CLI / MCP）与 `Tools3000_Picasa_Viewer.exe`（Rust + D2D 看图器） |
| `i18n/locales/` | 全仓 **16 语种**单一事实源词典（`zh.json`、`zh-TW.json`、`en.json`、`ja.json`、`ko.json`、`ru.json`、`pt-BR.json`、`es.json`、`de.json`、`fr.json`、`pl.json`、`tr.json`、`vi.json`、`it.json`、`id.json`、`ar.json`），支持阿拉伯语 RTL 布局镜像 |
| `scripts/` `scripts/gates/` | CAT-TIA 智能测试总控（`test.ps1`）、Build-Once 发版总控（`release.ps1`）、多 Provider 签名脚本与 **16 重并发静态门禁**（`run-static-gates.mjs`） |
| `tests/` | CAT-TIA 引擎与资源卫生单元测试（`tests/cat-tia/*.test.mjs`）、性能/内存基准注册表（`tests/benchmark/`）及受控 OCR 样本（`tests/fixtures/ocr/`） |
| `packaging/` | Inno Setup 安装脚本（`installer/installer.iss`）、PowerShell 安装/卸载脚本与 Winget 16 语种清单（`winget/`） |

---

## 运行期关键目录与数据路径

| 类别 | 标准安装模式路径 | 绿色便携模式路径 | 说明 |
| :--- | :--- | :--- | :--- |
| **主程序与独立工具** | `C:\Program Files\Tools3000\` | `<解压目录>\` | 包含 7 大纯 Rust 终局产物：`Tools3000.exe`、`Tools3000_GpuiHost.exe`、`Tools3000_Overlay.exe`、`Tools3000_Worker.exe`、`Tools3000_Service.exe`、`Tools3000_Picasa_Viewer.exe`、`tools3000-cli.exe` |
| **配置文件** | `%LOCALAPPDATA%\Tools3000\config\config.json` | `<解压目录>\data\config\config.json` | 全局设置、快捷键、手势与模块开关单一事实源 |
| **剪贴板与待办存储** | `%LOCALAPPDATA%\Tools3000\clipboard\` & `todo\` | `<解压目录>\data\clipboard\` & `todo\` | Rust 原子持久化剪贴板索引/媒体目录与 To Do 数据库 |
| **离线 OCR 模型目录** | `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<解压目录>\data\models\ocr\` | 50 语种离线 OCR 基础包及按需下载语言包 |
| **运行诊断日志** | `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` | `<解压目录>\data\logs\tools3000.log` | 分级滚动日志（问题反馈导出诊断包自动执行 10 规则隐私脱敏） |
| **右键菜单注册** | `HKCU\Software\Classes\...\Tools3000*` | 同左（纯当前用户 `HKCU`） | 零 Explorer DLL 注入，关闭模块或卸载自动清理 |

---

## 从源码构建、测试与发版

### 环境要求

- **操作系统**：Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025（原生支持 `x64` 与 `ARM64`，无 WebView2 SDK 依赖）
- **Rust 工具链**：`rustc` / `cargo` 1.95+（2024 Edition，含 `x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc` MSVC 链接工具）
- **脚本与运行时**：PowerShell 7+ (`pwsh`)、Git 2.40+
- **Node.js 20+（静态门禁与 Workers 测试）**：用于执行 `scripts/gates/run-static-gates.mjs` 16 重静态门禁、CAT-TIA 引擎与全部 12 套 `*.test.mjs` 测试（含 `infra/update-worker`）

### 一键编译与打包

```powershell
# 1. 克隆仓库
git clone https://github.com/yuan278501381/Tools3000.git
cd Tools3000

# 2. 编译全仓 50 个 Rust Workspace Crate（产出 7 大终局可执行文件），执行 16 重门禁并产出安装版与便携包
pwsh -NoProfile -File .\deploy.ps1
```

构建完成后（版本号自动读取根目录 `VERSION`）：
- 纯净可执行目录位于 `deploy_dist\`
- 标准安装程序位于 `Output\Tools3000-v<VERSION>-Setup.exe`
- 绿色便携包位于 `Output\Tools3000-v<VERSION>-win-x64-portable.zip`

### CAT-TIA 统一智能测试 (`scripts/test.ps1`)

全仓 50 Crate Rust 测试、16 重静态规范门禁、12 套 Node 测试与 E2E 统一收敛至 `scripts/test.ps1`（支持基于真实依赖图与内容指纹的增量校验）：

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
