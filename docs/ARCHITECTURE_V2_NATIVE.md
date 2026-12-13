# Tools3000 v1.7.0 纯原生架构演进蓝图 (Zero-WebView2 & Unified Action Architecture)

> 版权声明：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GPL-3.0  
> 演进分支：`next`（`main` 持续保持 `v1.6.x` 稳定热修通道；测试期统一迭代发布 GitHub Pre-release `v1.7.0-beta.x`，全部验收就绪后合并为一个正式里程碑版本 **`v1.7.0`**）

---

## 1. 总体愿景与六大架构红线

1. **100% 彻底物理去除 WebView2**：完成全部 4 个既有 WebView2 宿主窗口（托盘右键菜单、全局秒搜、设置中心含新手向导、QuickLook 文件预览）的原生化重构后，从源码、构建脚本、安装包与测试中彻底清除所有 WebView2 / Chromium 历史债务，实现全软件零浏览器子进程、零 Edge WebView2 Runtime 外部依赖。
2. **单共享原生 UI 内核 + 多进程零连坐**：磁盘仅存唯一一份 `Tools3000_NativeUi.dll`（基于 Rust Cargo Workspace + Slint），消除剪贴板与 WindowKit 重复打包 Slint 引擎带来的约 8.5~9 MB 体积冗余；运行时按职责物理隔离为 5 个独立进程，互不连坐、核心钩子与 UI 零阻塞。
3. **全环境硬兼容底线**：原生兼容 Windows 10 / Windows 11、VMware/VirtualBox/Hyper-V 虚拟机、远程桌面 (RDP)、独显与核显、SSD 与机械硬盘 (HDD)、16 语种（含 RTL 双向布局）、高分屏混合多屏 DPI（100% ~ 200%+）以及 x64 / ARM64 双架构。
4. **世界级视觉与微动画标准**：100% 纯矢量 Lucide 图标体系（零原生 Emoji）、统一 Design Tokens、支持深浅主题与全局动态主题色；所有微动画遵循“快速响应（120~220ms Ease-Out-Cubic/Spring）、脏区轻量合成、尊重 Windows `SPI_GETCLIENTAREAANIMATION` 减弱动态效果与虚拟机自动降级”原则。
5. **统一触发 × 自由动作流**：将全局快捷键、键盘重映射（单键 / 组合键 / CapsLock 超键 / 分应用 Profile）、鼠标手势、键鼠组合、屏幕触发角、类 uTools 上下文超级面板与全局秒搜上下文胶囊全部统一到 `ActionRegistry` + `ActionPipelineEngine`，支持选中文本/文件/框选区域自由编排及无弹窗原位静默替换。
6. **高内聚独立产品模块**：长截图升级为锤子手机（Smartisan OS）式零切屏实时预览卷轴；复刻 Microsoft To Do 的本地优先待办模块采用纯 Rust 后端 + 独立任务栏可固定薄壳应用 `Tools3000_Todo.exe`；历史剪贴板默认保留上限提升至 `5000` 条。

---

## 2. 单共享 DLL + 五进程零连坐拓扑

```text
[磁盘唯一共享 UI 内核 · Windows PE 跨进程共享只读 .text 代码段]
Tools3000_NativeUi.dll (~14~15 MB, panic = "unwind", FFI 全量 catch_unwind)
   │
   ├── 1. Tools3000.exe（核心守护微内核，不承重 UI）
   │      职责：全局热键、1000Hz 鼠标钩子/手势、键盘映射 (<3ns 位图直通)、截图/长截图/录屏、
   │            剪贴板监听与 SQLite 引擎、ActionRegistry 动作总线、进程看门狗。
   │      隔离保证：任何 UI/预览/WindowKit/To Do 进程极端崩溃均绝不中断核心守护进程。
   │
   ├── 2. Tools3000_UiHost.exe（薄壳宿主 ~200 KB）
   │      职责：托盘右键菜单、全局秒搜、历史剪贴板、设置中心、新手向导、超级面板。
   │      隔离保证：UI 线程严禁同步 I/O（全进后台线程池 + request_id 淘汰）；
   │                若遇极端 SEH 崩溃由主进程 100ms 无感自动拉起。
   │
   ├── 3. Tools3000_QuickLook.exe（按需预览沙箱 ~200 KB）
   │      职责：空格文件预览（图片/动图/SVG/代码/Markdown/表格/压缩包/字体/PDF/3D/CAD）
   │            + 原生 Windows Office COM IPreviewHandler 托管。
   │      隔离保证：畸形文件或第三方 COM 插件崩溃仅终止本进程；空闲自动退出内存归 0。
   │
   ├── 4. Tools3000_WindowKit.exe（瘦身独立进程，由 10.10 MB 降至 ~1.5 MB）
   │      职责：窗口分屏、QuickSwitch、工作区、置顶/透明/托盘收纳。
   │      隔离保证：动态加载 Tools3000_NativeUi.dll，保持独立进程与崩溃自动还原托盘窗口能力。
   │
   └── 5. Tools3000_Todo.exe（独立任务栏薄壳 ~200 KB + 纯 Rust 后端引擎）
          职责：本地优先 Microsoft To Do 替代品，独立 AppUserModelID 可固定任务栏、
                任务栏未完成角标、Jump List、SQLite WAL、Microsoft To Do 导入、全家桶转待办联动。
          隔离保证：未开启/未打开时 0 进程、0 内存占用。
```

### 防阻塞四铁律
1. **重 I/O 窗口进程物理隔离**：QuickLook 读大文件与第三方 COM 绝不阻塞托盘/秒搜/剪贴板事件循环。
2. **UI 线程零阻塞红线**：Slint UI 线程仅处理输入事件、ViewModel 更新与脏区渲染；磁盘 I/O、搜索查询、SQLite、网络翻译、图片/图标解码全部异步卸载至工作线程池，通过 `request_id` 丢弃过期响应。
3. **热路径零锁解耦**：`Tools3000.exe` 的钩子热路径仅通过异步 IPC 投递轻量命令，永不等待 UI 渲染帧。
4. **单窗口异常收敛**：共享 DLL 统一 `panic = "unwind"`，窗口与 FFI 边界全量 `catch_unwind`，单窗口异常只隔离该窗口。

---

## 3. 全仓 WebView2 历史债务清零审计清单

经 `git grep` 全仓精准审计，Tools3000 仅有 **4 个 WebView2 宿主窗口**，其余所有界面（剪贴板、WindowKit、截图/标注/录屏工作台、OCR 原位工作台、划词翻译浮窗、FileLocksmith、Picasa 看图器、Keycast/聚光灯/手势）均已 100% 原生。完成 Phase 1~2 后，以下全部历史 WebView2 资产将物理移除：

| 分类 | 待移除/清理资产 | 清理阶段 |
|---|---|---|
| 宿主窗口壳 | `src/ui/TrayWindow.{h,cpp}`、`src/ui/SearchWindow.{h,cpp}`、`src/ui/SettingsWindow.{h,cpp}`、`src/ui/QuickLookWindow.{h,cpp}` 中的 WebView2 宿主代码 | Phase 1 (Tray/Search) -> Phase 2 (Settings/QuickLook) |
| WebView2 基础设施 | `src/ui/WebViewEnvironmentManager.{h,cpp}`、`src/ui/WebViewSuspend.{h,cpp}`、`src/ui/WebViewDpi.h`、`src/ui/WebViewOriginPolicy.h`、`src/ui/WebViewSecurity.h`、`src/ui/WebViewWindowStyle.h` | Phase 2 完成后彻底物理删除 |
| 宿主集成与加速器 | `src/ui/KeyboardPipeline.{h,cpp}` WebView2 加速器分支、`src/core/utils/SessionIsolation.{h,cpp}` 与 `WinUtils` 中专供 `msedgewebview2.exe` 的数据目录与清理逻辑 | Phase 2 完成后清理 |
| 构建、打包与 SDK | `CMakeLists.txt` 中 `WEBVIEW2_VERSION`/`WebView2Loader.dll`、`scripts/restore-webview2.ps1`、`scripts/build.ps1` 与 `deploy.ps1` 中 WebView2 还原与打包、`packaging/installer/installer.iss` | Phase 2 完成后清理 |
| 前端 React 应用与单测 | 16 语种词典迁移至统一 `resources/locales/` 单一事实源后，移除旧 React/WebView2 页面构建产物与 WebView2 专用测试段落 | Phase 2 完成后清理 |

---

## 4. 核心功能专项架构契约

### 4.1 统一触发 × 自由动作流（Phase 3）
- **底座**：将 `BuiltinCommandBus` 升级为 `ActionRegistry` + `ActionPipelineEngine`，支持 `builtin.*`、`preset.*`、`workflow.*` 与 `lua.*`。
- **7 大统一触发器**：全局快捷键、键盘重映射（单键 / 组合键 / CapsLock 超键 / 分应用 Profile）、鼠标手势、键鼠组合、屏幕触发角、类 uTools 上下文超级面板（Slint 原生 10ms 弹出）、全局秒搜上下文胶囊。
- **4 段式动作编排**：`[触发方式]` -> `[输入源：选中文本 / 选中文件 / 框选区域 / 剪贴板 / 智能感知]` -> `[处理链：OCR / 翻译 / 二维码 / 文本清洗 / Lua]` -> `[输出方式：无弹窗原位静默替换 / 浮窗 / 原位图片覆盖 / 复制 / 贴图 / 工具栏继续 / 转待办]`。
- **原位静默替换五道护栏**：剪贴板全格式快照无痕恢复与历史录制静默令牌、前景窗口/控件焦点指纹防误贴降级、UI Automation 只读区域识别自动降级、物理修饰键释放同步防粘连、光标旁 18px 鼠标穿透式极简进度微环。

### 4.2 锤子手机式长截图实时浮窗（Phase 1）
- 100% 复用 `ScrollCapture` 分片引擎与 `ScrollCropRange` 裁切算法；
- 滚动中在选区外侧展示 `160~200px` 实时成长微型缩略卷轴 + 轻控制胶囊；
- 停止/触底瞬间**不切全屏编辑器**，原地展开顶部/底部拖拽裁切线与 `[复制]`/`[贴图]`/`[保存]`/`[标注...]` 终结操作，原全屏精修工作台退居为按需点击的深度标注入口。

### 4.3 设置中心复杂度治理（Phase 2）
- 采用单一事实源 **Setting Schema 引擎**驱动全部 Slint 设置页；
- 内建：新手角色画像（极简日常 / 办公效率 / 极客全开）、侧边栏仅显已启用模块、单页基础/高级两级渐进折叠、全局中文同义词设置搜索、`仅看已修改` 筛选与单项恢复默认、各浮窗就近微调菜单。

### 4.4 纯 Rust 后端独立任务栏 To Do（Phase 4）
- 纯 Rust 核心引擎（SQLite WAL + 定时提醒 + JSON/Markdown 备份 + Microsoft To Do 数据导入）封装进 `Tools3000_Todo.exe` + 共享 `Tools3000_NativeUi.dll`；
- 独立 `AppUserModelID (Yy1.Tools3000.Todo)` 支持右键固定到 Windows 任务栏、任务栏未完成角标（`ITaskbarList3::SetOverlayIcon`）、Jump List 快捷入口，并通过轻量 IPC 接收截图/贴图/剪贴板/秒搜/超级面板一键转待办。

---

## 5. 分期公测路线与验收门禁（合并归口至 `v1.7.0-beta.x` -> `v1.7.0`）

| 阶段 | 目标版本 | 交付核心 | 发版通道 |
|---|---|---|---|
| **Phase 0** | 基础设施 | `next` 分支、v1.7.0 架构文档、剪贴板默认上限 `5000`、`release.ps1 -PreRelease` 零污染门禁、`UpdateChecker` SemVer 预发布比较 + Beta 通道 + 跨次/主版本与预发布升级自动冷备份 | 内部验证 |
| **Phase 1** | `v1.7.0-beta.1` | 统一 Cargo Workspace & `Tools3000_NativeUi.dll` + `Tools3000_UiHost.exe`、`WindowKit` 瘦身共享 DLL、托盘菜单与全局秒搜去 WebView2、锤子式长截图实时浮窗 | GitHub Pre-release |
| **Phase 2** | `v1.7.0-beta.2` | Setting Schema + Slint 设置中心与新手向导、`Tools3000_QuickLook.exe` 全原生文件预览、全仓物理清除全部 WebView2 债务 | GitHub Pre-release |
| **Phase 3** | `v1.7.0-beta.3` | 统一 `ActionRegistry` & 动作流引擎、改键(含 CapsLock 超键)打通、无弹窗原位静默翻译替换、类 uTools 上下文超级面板、秒搜上下文胶囊 | GitHub Pre-release |
| **Phase 4** | `v1.7.0-beta.4` -> `v1.7.0` | 纯 Rust 后端独立任务栏 `Tools3000_Todo.exe`（含微软 To Do 导入与全家桶联动）；全量稳定后合入 `main` 发布统一正式版 `v1.7.0` | Pre-release -> 正式版 |
