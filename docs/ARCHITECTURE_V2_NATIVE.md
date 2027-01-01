# Tools3000 纯原生架构定型与演进实录 (v1.7.0 -> 100% Pure Rust 2024 Architecture)

> **版权声明**：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License  
> **状态**：**自 `v1.7.0` 彻底去除 WebView2 后，已完成向 100% 纯 Rust 2024（50 个 Workspace Crate · 7 个原生可执行产物 · GPUI 0.3 + Direct2D/DComp）全面收敛，彻底移除 C++/CMake/Slint 历史债，并实装 `t3k-app` 零图形传递依赖瘦身、最小权限 Medium-IL UI 宿主、进程外高危 Shell/COM 隔离、WAL 崩溃自愈、SMB/NAS 离线快照与合作式冷修剪**

---

## 1. 架构定型总结与六大工程红线

在早期演进探索中，团队曾先后迭代过 WebView2、C++20 插件微内核以及 Slint 面板方案；经过高信息密度设置页、全局秒搜多类别排版、QuickLook 多格式富交互预览、阿拉伯语 RTL 逻辑镜像及跨进程稳定性压测权衡后，最终全面收敛至 **100% 纯 Rust 2024（GPUI 0.3 主桌面 UI 宿主 + Direct2D / DirectComposition 高帧率硬件浮层 + 多进程零连坐微内核）**：

1. **100% 彻底物理去除 WebView2 与 C++/Slint 历史债**：历史上全部 4 个 WebView2 宿主窗口、旧版 React `ui/` 工程、以及早期 C++/CMake/Slint 组件已物理清除；安装包 `[InstallDelete]` 会在覆盖升级时自动清扫历史残留目录与 DLL。
2. **多进程职责隔离、零连坐与按需启停**：核心守护主宿主（`Tools3000.exe` 通过 `client` 特性彻底切断对 `t3k-graphics` 等重型图形库的 6 路传递依赖）、桌面 UI 宿主（`Tools3000_GpuiHost.exe`）、D2D 浮层与窗口管理宿主（`Tools3000_Overlay.exe`）、全盘索引服务（`Tools3000_Service.exe`）与重型短命 Worker（`Tools3000_Worker.exe`）各自运行在独立进程边界内；未启用模块严格保持 **0 进程、0 钩子、0 内存**。
3. **全环境硬兼容底线**：原生适配 Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025、VMware / VirtualBox / Hyper-V 虚拟机、远程桌面 (RDP)、独显与核显、SSD 与 HDD、16 语种（含阿拉伯语原生 RTL 镜像）、混合多屏 High-DPI（100% ~ 250%+）以及 `x64` / `ARM64` 双架构。
4. **原生材质与纯矢量视觉体系**：色彩管理与 6 色宝石主题令牌统一收敛至 `crates/t3k-color` 与 `design_tokens`，GPUI 桌面窗口支持 5 档 Windows 11 原生材质、跨多屏 ICC 色彩管理与 100% 纯矢量 Lucide SVG 图标体系（全仓零原生 Unicode Emoji）。
5. **统一触发 × 自由动作流（超级面板与快捷键总线）**：将全局快捷键、键盘映射（单键/组合键/CapsLock 引导层）、多键与三键摇杆鼠标手势、触发角与上下文超级面板统一收敛至 `t3k-actions` 动作流引擎，并支持独立热键绑定与零剪贴板污染的实时试炼沙盒。
6. **高内聚新增原生能力闭环**：在纯原生 GPUI 底座上交付原生**待办清单（To Do，含 Microsoft To Do 同步）**、**独立多引擎翻译窗口**、**全景滚动长截屏胶片舱**，并将持久化剪贴板默认保留上限提升至 **5,000 条**。

---

## 2. 现行 7 大纯 Rust 终局进程拓扑

```text
[Tools3000 纯 Rust 2024 多进程隔离拓扑 (50 Workspace Crates · 7 Native Binaries)]
  │
  ├── 1. Tools3000.exe（crates/t3k-app 主守护微内核 · 零图形重依赖）
  │      职责：全局热键与无锁输入仲裁（t3k-hooks）、三键摇杆/包围盒手势（t3k-gesture）、8 热区多屏触发角、
  │            鼠标与键盘多应用分组映射（t3k-remapper，含 F13–F24）、动作流 2.0（t3k-actions）、
  │            文本扩展（t3k-text-expander）、文件对话框助手（t3k-dialog）、.t3kpack 加密备份（t3k-backup）、
  │            Ed25519 抗 TOCTOU 更新器（t3k-update）与 IPC 总线（t3k-ipc / t3k-protocol）。
  │      隔离保证：通过 `client` 特性切断 6 路图形依赖，冷启动 0 重型 DLL 预载，热路径无锁无阻塞。
  │
  ├── 2. Tools3000_GpuiHost.exe（最小权限 Medium-IL Rust GPUI 0.3 原生 UI 宿主，panic = "unwind"）
  │      模块共享：src/ui_shared/{design_tokens, ipc_client, settings_model, todo_engine, win32_shell} + t3k-color + t3k-i18n
  │      职责：设置中心与新手向导、全局融合秒搜（含快捷启动台）、QuickLook 空格预览（资源管理器 / DOpus 13 / 360 桌面）、
  │            持久化剪贴板历史（5,000 条原子落盘）、托盘 Bento 菜单、应用专属上下文超级面板与动作流 2.0、
  │            原生待办清单 To Do (Alt+Shift+D) 与独立多引擎翻译窗 (Alt+Shift+T)。
  │      权限与内存策略：降权以 Medium-IL 运行，既兼顾核心高权限操作又 100% 恢复全局原生拖放；支持息屏安全隐藏与 4 级按需内存治理。
  │
  ├── 3. Tools3000_Overlay.exe（crates/t3k-overlay-host · Direct2D / DComp 硬件浮层 + 按需窗口管理）
  │      职责：F1 截图/标注/滚动长截图 2.0/原生拼图/120Hz 无边框与分组贴图/GIF 播放/无缝演播室/Keycast/演示放大，
  │            以及按需启停的窗口管理套件（t3k-window-manager：磁吸分屏 SnapZones、工作区快照 Workspaces、增强 Alt+Tab）。
  │      隔离保证：所有 D2D/D3D11/DXGI 与窗口管理隔离于本进程；未启用模块零钩子零显存占用。
  │
  ├── 4. Tools3000_Worker.exe（crates/t3k-media-worker · 短命隔离 Worker · 闲置 0 MB）
  │      职责：进程外高危第三方 Shell/COM 扩展、50 语种离线 PP-OCRv6（t3k-ocr）、FFmpeg 编码与演播室导出，
  │            跑完立即销毁归还全部 RAM/VRAM，绝不连坐宿主。
  │
  ├── 5. Tools3000_Service.exe（crates/t3k-service + src/service/rust_content · DEMAND_START）
  │      职责：NTFS MFT / USN + 无盘符挂载卷 + SMB/NAS/UNC 共享与自定义目录离线快照监控、
  │            Directory Opus 13 Everything 1.4 IPC 桥接、Live Watch Single-Flight 合并刷新、
  │            合作式让权冷修剪（不抢占活跃查询）与三层快慢车道 Rust SIMD 文档正文检索。
  │      契约保证：开机绝不自启，仅在用户首次主动呼出搜索时按需启动，具备多租户 SID 隔离。
  │
  └── 6. 独立零依赖副产物
         ├── tools3000-cli.exe（src/cli · ~350 KB 纯 Rust 命令行与只读本地 AI MCP Server）
         └── Tools3000_Picasa_Viewer.exe（src/viewer · <2 MB 零依赖 Rust + Direct2D 独立看图器，支持原生打印）
```

### 防阻塞四铁律（全链路落地）

1. **宿主热路径零阻塞**：`Tools3000.exe` 的键盘/鼠标低级钩子严禁执行同步磁盘 I/O、阻塞锁或等待 UI 渲染帧，仅通过 Wait-Free SPSC 环形缓冲与异步工作线程投递指令。
2. **UI 线程严禁同步重 I/O**：`Tools3000_GpuiHost.exe` 仅处理输入与视图渲染，文件预览解码、搜索查询、网络翻译、SQLite 读写与图标提取全部卸载至后台线程池并通过请求序号淘汰过期响应。
3. **重型任务短命隔离**：DirectML GPU OCR、FFmpeg 编码、演播室渲染与高危 Shell/COM 运行在隔离 Worker（`Tools3000_Worker.exe`）生命周期内，冷退场时自动销毁回收句柄与显存，绝不污染常驻工作集。
4. **冷路径修剪纪律**：仅在重任务结束、窗口退场或闲置冷却等冷路径触发 `trim_working_set()`，严禁在 1000Hz 钩子或 60~240Hz 渲染循环中修剪。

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

- **滚动长截图 2.0 与原生拼图工作台**：支持纵向 / 横向 / 全向「滑过头回头补帧」、四边静态导航栏自动剥离与侧边迷你视口雷达框；保留 420px HiDPI 卷轴、1:1 原始清晰度裁切放大带与零切屏直接交付，并内置原生多图拼图工作台。
- **最小权限 Medium-IL UI 宿主 + 进程外高危 Shell/COM 隔离 + WAL 崩溃自愈**：`Tools3000_GpuiHost.exe` 以 Medium-IL 降权运行彻底恢复管理员场景下的全局原生拖放；本地 `.lnk` 走纯二进制 MS-SHLLINK 毫秒直达，所有第三方 Shell/COM 扩展统一隔离至短命独立 Worker（闲置 0 MB）杜绝连坐；桌面贴图与录屏演播室持久化 WAL 状态快照，异常重启可自动恢复未保存内容。
- **动作流 2.0、应用专属超级面板与键鼠全能映射**：4 段式强类型编排器搭配「全部框选松手一步直达」与卡片级 `Alt + 左键` 透明直框触发；文本扩展升级通配符/正则与外部脚本 stdout 执行；鼠标按键映射、`F13–F24` 与键盘多应用分组映射统一接入动作总线。
- **搜索服务全盘/NAS 融合索引与防抢占可靠度**：在本地 NTFS MFT/USN 之外，扩展支持无盘符 NTFS 挂载卷、SMB/NAS 网络盘 / UNC 共享与自定义目录的 `ReadDirectoryChangesW` 实时监控和离线快照缓存（断网/休眠保留离线可搜，查询热路径零网络阻塞），并完整兼容 Directory Opus 13 Everything 1.4 IPC；自动冷修剪升级为跨阶段合作式让权绝不抢占活跃查询，GPUI Live Watch 采用 Single-Flight 合并刷新杜绝叠发超时，全文正文检索采用三层快慢车道 + 重型 COM IFilter 舱壁闸门 + 毒丸慢文件负缓存熔断，日常 USN 刷新不误杀进行中翻页计划。
- **安装器 SSOT 全量载荷校验与宿主资源瘦身**：安装器通过编译期 ISPP 清单在启动前校验全部核心 EXE、运行库 DLL（含 `libwebp.dll`、`opencv_*.dll`、`av*.dll` 等）与插件完整性并显式告知杀软拦截；主进程收敛 OpenCV `CONCRT140` 线程上限并通过 `ReapableThreadSlot` 清零 26 处一次性后台线程槽位的僵尸线程句柄。
- **零泄漏真绿色便携模式与 Ed25519 验签更新**：全模块存储路径收敛至单一事实源（便携态 100% 落盘 `<app>\data\`、零写入 `%APPDATA%` / `HKLM`），应用内更新采用官方 Ed25519 发布清单签名校验。
- **原生待办清单（To Do）**：后端引擎沉淀于 `src/ui_shared/todo_engine/`（本地优先持久化 + 后台准点提醒 + Microsoft To Do 无损导入与同步），由 `Tools3000_GpuiHost.exe` 提供独立原生窗口（`Alt+Shift+D`），默认未打开零额外窗口开销。
- **独立多引擎翻译与多模态 OCR 管线**：独立 GPUI 翻译工作台（`Alt+Shift+T`）支持 1~4 引擎并行对照、Claude/BYOK/本地 Ollama、术语表与 Anki 导出；OCR 在本地 50 语种 PP-OCRv6（含 10 分钟 GPU 冷却恢复）基础上，新增默认关闭、透明提醒的自定义 OpenAI 兼容多模态识图通道，异常自动回退离线 OCR。
- **统一可配置备份（`.t3kpack` v2）**：支持按模块勾选与剪贴板按类型（文本/颜色/图片/文件）过滤，覆盖本地单文件导出导入、同步盘、WebDAV 与 S3，配合 Windows DPAPI 凭据保护与可选 AES-256-GCM 端到端加密。
