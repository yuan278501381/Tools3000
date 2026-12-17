# Tools3000 v1.7.0 纯原生架构定型与演进实录 (Pure-Native Zero-WebView2 Architecture)

> **版权声明**：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License  
> **状态**：**已于 `v1.7.0` 正式定型并全量交付（100% 物理清除全部 WebView2 与旧版 React `ui/` 前端工程）**

---

## 1. 架构定型总结与六大工程红线

在早期演进探索中，团队曾评估过「单共享 Slint DLL」方案；经过高信息密度设置页、全局秒搜多类别排版、QuickLook 多格式富交互预览、阿拉伯语 RTL 逻辑镜像及 Windows 11 原生材质的实机压测权衡后，最终在 **v1.7.0** 定型为 **C++20 原生微内核 + Rust GPUI 0.3（主桌面 UI 宿主）+ Rust Slint（剪贴板与窗口套件）+ Direct2D / DirectComposition（高帧率硬件浮层）** 的分层多进程零连坐架构：

1. **100% 彻底物理去除 WebView2**：历史上全部 4 个 WebView2 宿主窗口（设置中心含新手向导、全局秒搜、QuickLook 文件预览、托盘右键菜单）已 100% 重构为纯原生 **Rust GPUI 0.3 (`Tools3000_GpuiHost.exe`)**；源码、CMake、打包脚本与安装程序中所有 WebView2 运行时依赖与旧版 React `ui/` 工程已物理清除，安装包 `[InstallDelete]` 会在覆盖升级时自动清扫旧版 `{app}\ui` 与 `WebView2Loader.dll` 残留。
2. **多进程职责隔离、零连坐与按需启停**：核心输入钩子、UI 渲染、窗口管理、全盘索引与重型 AI/编解码任务分别运行在隔离进程与短命 Worker 中；任何未启用模块严格保持 **0 进程、0 钩子、0 内存**（如 `Tools3000_WindowKit.exe` 默认关闭）。
3. **全环境硬兼容底线**：原生适配 Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025、VMware / VirtualBox / Hyper-V 虚拟机、远程桌面 (RDP)、独显与核显、SSD 与 HDD、16 语种（含阿拉伯语原生 RTL 镜像）、混合多屏 High-DPI（100% ~ 250%+）以及 `x64` / `ARM64` 双架构。
4. **原生材质与纯矢量视觉体系**：GPUI 桌面窗口统一支持 5 档 Windows 11 原生材质（云母轻透 / 深层云母 / 磨砂亚克力 / 护眼暖纸 / 纯净瓷纸）、6 色宝石主题色、跨多屏 ICC 色彩管理与 100% 纯矢量 Lucide SVG 图标体系（全仓零原生 Unicode Emoji）。
5. **统一触发 × 自由动作流（超级面板与快捷键总线）**：将全局快捷键、键盘映射（单键/组合键/CapsLock 引导层）、多键与三键摇杆鼠标手势、触发角与上下文超级面板统一收敛至动作注册表与动作流引擎，并支持独立热键绑定与零剪贴板污染的实时试炼沙盒。
6. **高内聚新增原生能力闭环**：在纯原生 GPUI 底座上交付原生**待办清单（To Do，含 Microsoft To Do 同步）**、**独立多引擎翻译窗口**、**全景滚动长截屏胶片舱**，并将持久化剪贴板默认保留上限提升至 **5,000 条**。

---

## 2. v1.7.0 实装多进程零连坐拓扑

```text
[Tools3000 v1.7.0 纯原生零 WebView2 进程与模块拓扑]
  │
  ├── 1. Tools3000.exe + Tools3000Core.dll + plugins/Plugin_*.dll（C++20 核心守护微内核）
  │      职责：全局热键、1000Hz 鼠标钩子与三键摇杆手势、键盘映射桥接、Direct2D/DComp 高帧率浮层
  │            （F1 截图/标注/全景滚动长截屏/120Hz 贴图/GIF 播放/录屏演播室/Keycast/演示放大）、
  │            文件对话框助手、文件占用解锁、.t3kpack 加密备份、会话隔离与看门狗。
  │      隔离保证：核心热路径仅通过异步 IPC 通知 UI，任何 UI 进程或重型 Worker 异常均绝不中断宿主。
  │
  ├── 2. Tools3000_GpuiHost.exe（Rust GPUI 0.3 原生 UI 宿主，panic = "unwind"）
  │      模块共享：src/ui_shared/{design_tokens, ipc_client, settings_model, todo_engine, win32_shell}
  │      职责：设置中心与新手向导、全局融合秒搜、QuickLook 空格文件预览、托盘 Bento 菜单、
  │            上下文超级面板、原生待办清单 To Do (Alt+Shift+D) 与独立多引擎翻译窗 (Alt+Shift+T)。
  │      内存策略：支持 4 级按需挂起、冷路径退场回收与自动归零（设置 -> 洞察与关于 -> 内存策略）。
  │
  ├── 3. Tools3000_ClipboardUi.dll + rust_clipboard（Rust + Slint 原生剪贴板子系统）
  │      职责：Alt+V / Win+V 持久化剪贴板历史（5,000 条原子落盘）、去重、简洁分组栏、
  │            重命名零失焦原位直填与跨应用智能拖贴。
  │
  ├── 4. Tools3000_WindowKit.exe（Rust + Slint 独立窗口管理进程 · 默认关闭 0 进程）
  │      职责：磁吸分屏 SnapZones（支持拖拽滚轮切布局）、工作区快照 Workspaces（+350ms/+850ms 稳态校验）、
  │            增强 Alt+Tab / Alt+` 窗口速切与置顶/透明/焦点边框。
  │      隔离保证：独立进程运行，未启用时零进程零显存，异常退出可自动还原托管窗口。
  │
  ├── 5. Tools3000_Service.exe + rust_content（Windows 服务 Tools3000_SearchService · DEMAND_START）
  │      职责：NTFS MFT / USN 百万级索引、Live Watch 增量监控、3 档内存策略（含 0 MB 闲置休眠）
  │            与 Rust SIMD 文档正文检索。
  │      契约保证：开机绝不自启，仅在用户首次主动呼出搜索时按需启动。
  │
  └── 6. 独立零依赖副产物 & 短命隔离 Worker
         ├── tools3000-cli.exe（~350 KB 纯 Rust 命令行与只读本地 AI MCP Server）
         ├── Tools3000_Picasa_Viewer.exe（<2 MB 零依赖 Rust + Direct2D 独立看图器）
         └── OCR / 录屏编码 / 演播室导出短命 Worker（任务完成或冷却期满后自动销毁，归还全部 RAM/VRAM）
```

### 防阻塞四铁律（全链路落地）

1. **宿主热路径零阻塞**：`Tools3000.exe` 的键盘/鼠标低级钩子严禁执行同步磁盘 I/O 或等待 UI 渲染帧，仅通过异步 IPC 投递轻量指令。
2. **UI 线程严禁同步重 I/O**：`Tools3000_GpuiHost.exe` 与 Slint 面板仅处理输入与视图渲染，文件预览解码、搜索查询、网络翻译、SQLite 读写与图标提取全部卸载至后台线程池并通过请求序号淘汰过期响应。
3. **重型任务短命隔离**：DirectML GPU OCR、FFmpeg 编码与演播室渲染运行在隔离 Worker 生命周期内，冷退场时自动销毁回收句柄与显存，绝不污染常驻工作集。
4. **冷路径修剪纪律**：仅在重任务结束、窗口退场或闲置冷却等冷路径触发 `WinUtils::trimWorkingSet()`，严禁在 1000Hz 钩子或 60~240Hz 渲染循环中修剪。

---

## 3. 全仓 WebView2 历史债务清零验收记录

| 分类 | 已彻底清除的历史 WebView2 债务 | v1.7.0 现行纯原生替代方案 |
| :--- | :--- | :--- |
| **4 大宿主窗口** | 原 `TrayWindow`、`SearchWindow`、`SettingsWindow`、`QuickLookWindow` 的 WebView2 宿主实现 | 统一重构为 `Tools3000_GpuiHost.exe`（Rust GPUI 0.3），并新增超级面板、To Do 与独立翻译窗 |
| **WebView2 基础设施** | 原 `WebViewEnvironmentManager`、`WebViewSuspend`、`WebViewDpi`、`WebViewOriginPolicy`、`WebViewSecurity`、`WebViewWindowStyle` 及 `SessionIsolation` 中的 `webview2_data` 槽位租约 | 全数物理删除；纯原生进程无 Chromium Profile 互斥冲突，多会话仅保留轻量 `Local\Tools3000_SingleInstance_Mutex` |
| **旧前端工程与打包资产** | 原 `ui/` React 19 + Vite 前端目录、`WebView2Loader.dll`、WebView2 SDK 还原脚本与安装包冗余规则 | 全数物理删除；16 语种单一事实源词典收敛至 `i18n/locales/*.json`；安装包 `[InstallDelete]` 自动清扫旧版本残留 |
| **多语言与布局系统** | 原前端 `react-i18next` 与浏览器 CSS RTL 依赖 | 升级为原生 Rust/GPUI 静态字典 + `scripts/gates/check-i18n.mjs` 7 重防护门禁，全 7 窗原生支持阿拉伯语 RTL 镜像 |

---

## 4. 关键专项架构定型亮点

- **全景滚动长截屏胶片舱**：复用 `ScrollCapture` 分片引擎与无损裁切算法，实现 420px HiDPI 实时预览卷轴、外凸全宽剪刀裁切线与 60fps 边缘自滚、拖动即现 **1:1 原始清晰度裁切放大带**、慢/标/快三档自滚、撤回末帧（`Ctrl+Z`），确定/复制/贴图/保存零切屏直接交付，仅按需进入深度标注。
- **原生待办清单（To Do）**：后端引擎沉淀于 `src/ui_shared/todo_engine/`（本地优先持久化 + 后台准点提醒 + Microsoft To Do 无损导入与同步），由 `Tools3000_GpuiHost.exe` 提供独立原生窗口（`Alt+Shift+D`），默认未打开零额外窗口开销。
- **独立多引擎翻译与多模态 OCR 管线**：独立 GPUI 翻译工作台（`Alt+Shift+T`）支持 1~4 引擎并行对照、Claude/BYOK/本地 Ollama、术语表与 Anki 导出；OCR 在本地 50 语种 PP-OCRv6（含 10 分钟 GPU 冷却恢复）基础上，新增默认关闭、透明提醒的自定义 OpenAI 兼容多模态识图通道，异常自动回退离线 OCR。
- **统一可配置备份（`.t3kpack` v2）**：支持按模块勾选与剪贴板按类型（文本/颜色/图片/文件）过滤，覆盖本地单文件导出导入、同步盘、WebDAV 与 S3，配合 Windows DPAPI 凭据保护与可选 AES-256-GCM 端到端加密。
