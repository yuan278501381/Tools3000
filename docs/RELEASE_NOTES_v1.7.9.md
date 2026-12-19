# Tools3000 v1.7.9 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.9** (compared against **v1.7.8**). This release introduces multi-region capture collage and horizontal/omnidirectional scrolling capture, brings native Windows file operations (`F2` inline rename, multi-select Recycle Bin confirmation, and standalone multiline batch rename) to `Alt+Space` Search, separates regional recommendations from the interface language, optimizes in-app update throughput and verified resume, fixes third-party file manager item reveal for Arke, and keeps excluded-drive indexing policies strictly synchronized:

1. **Multi-Region Capture Collage, Horizontal/Omnidirectional Scroll Capture & Primary Save As**
   - **Multi-Region Collage**: Drag additional frozen regions outside your active selection with `Ctrl+Drag`, or launch **Multi-Region Collage** directly from **More Tools** in the capture toolbar to compose multiple screen regions into one clean output image.
   - **Horizontal & Omnidirectional Scrolling Capture**: Extended scrolling capture beyond vertical strips so wide tables, timelines, and large canvases can be stitched horizontally or omnidirectionally into one image (`ScrollPanCanvas`).
   - **Save As Primary Toolbar Action**: Made **Save As** the primary toolbar save button while keeping quick save accessible via right-click, preventing accidental overwrite or unexpected save locations.

2. **Native File Operations in `Alt+Space` Search** (`#358`)
   - **Inline `F2` Rename**: Press `F2` directly on a search result row to rename it inline (with IME composition safety and instant row focus restoration) instead of opening a separate modal.
   - **Explicit Multi-Select Recycle Bin Confirmation & Cross-Page Reconciliation**: Press `Del` to recycle selected files with an explicit confirmation prompt, reconciling deletions cleanly across virtualized result pages.
   - **Standalone Multiline Batch Rename Page**: Isolated batch rename into a dedicated page inside the Search window so controls never overlap the result list.

3. **Separate Regional Preference from Interface Language**
   - **Decoupled `regionPreference`**: Users can now pick their interface language and regional defaults independently (e.g. English UI with China-mainland defaults, or vice versa), governing recommended translation providers, search engine ordering, and localized placeholder examples without forcing both to match.

4. **Faster & More Resilient In-App Updates** (`#356`)
   - **Throughput Sampling, Bounded Failover & Verified Resume**: Improved mirror/download throughput sampling, bounded failover across stalled endpoints, and integrity-verified range resume so interrupted updates recover reliably without restarting from zero.

5. **Reliable "Open Containing Folder" Selection & Excluded-Drive Policy Sync**
   - **Arke Official v1 Reveal-and-Select Integration**: Fixed **Open Containing Folder (`Ctrl+Enter` / context menu)** when Arke is configured or detected as the system default file manager—Tools3000 now sends Arke's official v1 `open` command with `select` to highlight the exact file (with launch-and-retry fallback) instead of opening only the parent directory. Search also waits for the backend result instead of dismissing the window or falsely reporting success when a file is missing or cannot be revealed.
   - **Single-Source Excluded-Drive Synchronization & Indicator**: Fixed a drift where an unconfigured `indexExcludeDrives` setting in `config.json` skipped syncing and left stale entries in the service-side `index_policy.json` (which could silently exclude `C:` from automatic indexing). The service policy now stays strictly synchronized with user settings, avoids redundant disk writes when unchanged, and displays a compact amber **Excluded** badge next to the Search result count whenever any drive is excluded.

6. **Faster & Transparent Screen Recording Encoder Probing** (`#364`)
   - **Single-Codec Heartbeat Circuit Breaker & GPU Vendor Pruning**: Isolated encoder workers now publish the active codec into shared memory before each `avcodec_open2` probe and enforce a single monotonic init deadline (eliminating stacked timeouts). If a specific GPU/MFT encoder hangs, only that codec is circuit-broken for 7 days (automatically cleared on driver or OS build change) instead of stalling every recording start by ~6 seconds. Cross-vendor encoders (e.g., `nvenc`/`qsv` on AMD GPUs) are pruned via DXGI `VendorId` before probing.
   - **Unified Candidates, Fallback Notice & Encoder Policy Setting**: Unified candidate ordering across worker and in-process recording paths, added an explicit toast notice whenever H.265 falls back to compatible H.264 (`libx264`), and added **Video Encoder Policy** (`Auto` / `Hardware Only` / `Software Only`) plus a **Re-probe Hardware Encoders** button under Capture & Recording settings.

7. **Multi-Region Collage `Ctrl` Hint & Drag Reliability**
   - **Live `Ctrl` Hint, Capture Ordering & Self-Capture Guard**: Added real-time crosshair cursor and overlay cue updates when holding `Ctrl` outside an active selection, ordered `SetCapture` ahead of hint dismissal, switched to triple-signal `Ctrl` detection (`MK_CONTROL` / `GetKeyState` / `GetAsyncKeyState`), ignored self-targeted `WM_CAPTURECHANGED`, and added `[Collage]` diagnostic logging.

8. **Pure-Color Dot Mode & Fine Step Badge Scaling** (`#366`)
   - **Borderless, Shadow-Free Dots**: When **Hide Number (Dot Only)** is enabled on the Number tool, solid circles and rounded squares now render as pure flat accent color with zero white/dark ring border and zero drop shadow (hollow mode omits the filled background and scales stroke width down to avoid filling in at tiny sizes).
   - **0.20x–3.00x Fine Presets**: Unified preview, export, drag-scaling handle, hit-testing, and mouse-wheel/hotkey sizing onto `NumberBadgeMetrics.h`, adding fine presets down to `0.20x` (~6px dot) and `0.50x` (~15px) persisted via `/capture/markup/numberSizeScale`.

9. **Monitor-Off (`GUID_CONSOLE_DISPLAY_STATE`) Render Suspension** (`#367`)
   - **Eliminated Hidden-Window `dwm.exe` Spin on Display Off**: Added a zero-overhead `GUID_CONSOLE_DISPLAY_STATE` power-setting listener in both `Tools3000_GpuiHost` (`power_monitor.rs`) and `Tools3000.exe` (`main.cpp`). On display off, hidden GPUI SwapChains are destroyed immediately, visible windows are suspended without losing state (and restored without stealing focus on wake), frame refreshes are gated while off, and idle managed hosts exit cleanly—preventing `dwm.exe` single-core load even outside the aggressive memory-exit policy.

10. **Custom capture shortcuts and smoother mouse gestures**
   - Open **More → Customize Toolbar → Edit shortcuts** during capture to change shortcuts for 45 actions across annotation, collage, scrolling capture and recording. The editor stays hidden until you open it.
   - Updated toolbar hints and recording controls. Gesture trails now reuse the graphics device across short idle periods while releasing large drawing surfaces.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.9-Setup.exe` / `Tools3000-v1.7.9-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.9**（以已正式发布的 **v1.7.8** 为对比基线）。本次版本新增多区截图拼图与横向/全向滚动截图，为 `Alt+Space` 全局搜索补齐原生 `F2` 行内重命名、多选 `Del` 回收站确认与独立页批量重命名，将地区偏好与界面语言解耦，全面优化在线更新吞吐与断点续传，并修复 Arke 文件定位选中及排除盘符双端配置撕裂问题：

### 1. 多区截图拼图、横向/全向滚动截图与「另存为」主保存
- **多区截图拼图**：冻结截图态下支持 **`Ctrl` + 选区外拖选** 提前追加多个选区，也可在工具栏 **「更多工具 -> 多区拼图」** 中进入拼图模式，将多个屏幕区域一次性合成为一张图片。
- **横向与全向滚动截图**：突破以往仅支持纵向长截图的限制，支持横向滚动与全向平移拼接宽表格、时间轴与大型画布。
- **主保存按钮改为「另存为」**：截图工具栏主保存动作调整为「另存为」对话框以便明确保存路径，同时保留右键快速保存。

### 2. `Alt+Space` 全局搜索补齐 Windows 原生文件操作（`#358`）
- **`F2` 原地行内重命名**：在搜索结果列表内直接按 `F2` 即可原地编辑文件名，完整保护输入法组合态（IME）并在提交或取消后稳妥恢复焦点。
- **多选 `Del` 回收站确认与跨页对齐**：支持多选结果后按 `Del` 移至回收站（显式确认防误删），并在虚拟分页视图中精准对账清理已删除项。
- **独立页多行批量重命名**：将批量重命名界面隔离为独立页面，彻底解决此前浮层与搜索结果重叠的问题。

### 3. 地区偏好与界面语言解耦（独立本地化配置）
- **新增独立 `regionPreference`**：界面语言与地区默认偏好不再强制绑定（例如可同时使用英文界面 + 中国大陆默认推荐），统一驱动翻译服务目录排序、网页搜索引擎预设与示例文本。

### 4. 在线更新吞吐采样、有界容灾与校验断点续传（`#356`）
- **更稳更快的更新下载**：新增下载吞吐速率动态采样与有界失败切换策略，并在断点续传时严格校验分片完整性，大幅减少弱网或镜像抖动导致的重复从零下载。

### 5. 修复「打开所在文件夹」定位选中与排除盘符双端撕裂
- **Arke 官方 v1 协议精准高亮选中**：修复本机将 Arke 设为默认文件管理器时，从搜索点 **「打开所在文件夹（`Ctrl+Enter` / 右键菜单）」** 仅打开父目录而未选中目标文件的问题；现自动通过 Arke 官方 v1 集成协议携带 `select` 列表原地定位并高亮文件（未开窗时先拉起目录再轮询补发选中指令）。同时搜索前端不再盲目提前隐藏窗口或谎报成功，文件不存在或定位失败时保留搜索窗口并给出明确提示。
- **根治 `index_policy.json` 残留误排除系统盘 + 界面可视化提示**：修复用户未显式配置 `/search/indexExcludeDrives` 时启动同步被跳过、导致服务侧 `index_policy.json` 旧残留长期误排除 `C:` 等磁盘的同步漏洞；服务侧策略更新同步变为幂等零冗余写盘，并在搜索结果总数旁对当前已排除的盘符显示轻量琥珀胶囊提示（点击直达索引设置）。

### 6. 录屏编码器单候选熔断缓存、厂商剪枝与策略设置（`#364`）
- **单候选共享内存心跳与 7 天持久化熔断**：短命编码子进程在每次 `avcodec_open2` 前向共享内存写入当前探测编码器名并打印 `probing codec=...` / `open ret=... elapsedMs=...` 诊断日志，同时父进程统一采用共享单调截止时间（杜绝多段 IPC 超时叠加）。若某显卡/MFT 编码器挂起，仅对该单候选熔断 7 天（显卡驱动或系统版本变化时自动失效重探），避免后续每次录屏启动反复卡顿约 6 秒；并通过 DXGI 主显卡 `VendorId` 提前剪枝无关厂商编码器（如 AMD 自动跳过 `nvenc`/`qsv`）。
- **统一候选列表、降级透明提示与设置页控制**：统一子进程与进程内编码候选单一事实源；请求 `MP4 (H.265)` 被回退至兼容编码（如 `libx264`）时弹出明确提示；并在「截图与录屏 -> 录屏」页新增 **「视频编码器策略」**（`自动（推荐）` / `仅硬件` / `仅软件`）与 **「重新检测硬件编码器」** 按钮。

### 7. 多区截图拼图 `Ctrl` 实时提示与框外拖拽加固
- **实时光标/状态提示与捕获时序修复**：在选区外按住 `Ctrl` 时实时切换十字光标并显示拼图提示，修复焦点变化或取消时的 `Ctrl` 黏连；同时采用三重 `Ctrl` 检测（`MK_CONTROL` / `GetKeyState` / `GetAsyncKeyState`）、调整 `SetCapture` 与提示浮层隐藏顺序、忽略自身句柄触发的 `WM_CAPTURECHANGED` 并补充 `[Collage]` 结构化日志。

### 8. 序号「隐藏数字」纯色无边圆点与 `0.20x ~ 3.00x` 精细小尺寸（`#366`）
- **真正纯色无描边无阴影**：开启 **「隐藏序号（仅显示徽章圆点）」** 后，实心圆形与圆角方形默认不再绘制白边/深边与黑色投影，仅保留抗锯齿纯色填充；空心模式不填白底并按比例收细描边，避免小圆点堵死成实心。
- **精细小档位与统一缩放源**：抽离单一事实源 `NumberBadgeMetrics.h` 统一预览、落盘、拖拽缩放手柄与滚轮/快捷键调节，支持下探至 **`0.20x`（约 `6px` 小点）**、**`0.35x`**、**`0.50x`（约 `15px`）** 等精细档位，并持久化至 `/capture/markup/numberSizeScale`（默认兼容旧版尺寸）。

### 9. 显示器息屏（`GUID_CONSOLE_DISPLAY_STATE`）挂起渲染，根治 `dwm.exe` 单核满载（`#367`）
- **全内存策略生效的息屏防护**：在 `Tools3000_GpuiHost`（新增 `power_monitor.rs`）与 `Tools3000.exe` 主进程同步订阅系统 `GUID_CONSOLE_DISPLAY_STATE` 息屏广播。进入息屏（`0 = Off`）后：主进程立即收起演示放大/聚光灯/屏幕标注等瞬态浮层；`gpui_host` 立即销毁所有隐藏窗口 D3D11 SwapChain、拦截 `window.refresh()` / `on_next_frame`，对息屏前可见窗口无损隐藏暂停 DWM 合成（亮屏后不抢焦即时恢复），空壳托管进程直接优雅退场——无需手动切换「智能退场清零」即可杜绝息屏 `dwm.exe` 单核满载与风扇全速。

### 10. 截图快捷键自定义与鼠标手势流畅度优化

- 截图时打开「更多 → 自定义工具栏 → 编辑快捷键」，可修改截图标注、拼图、长截图和录屏共 45 个操作的快捷键。编辑面板默认收起。
- 调整工具栏提示和录屏控件布局。鼠标手势短暂闲置后会复用图形设备，减少再次划动时的卡顿，同时按时释放大块绘制资源。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.9-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.9-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.9-Setup.exe` | `30e95a4723854e42650f00cff23132943203803af4e2e3d160eca836d7b80da5` | [VirusTotal 查验](https://www.virustotal.com/gui/file/30e95a4723854e42650f00cff23132943203803af4e2e3d160eca836d7b80da5) |
| `Tools3000-v1.7.9-win-x64-portable.zip` | `15580a9680146abc32b845e9532076b6cb8cb87acc1e3fbf6949f97d85ebb3de` | [VirusTotal 查验](https://www.virustotal.com/gui/file/15580a9680146abc32b845e9532076b6cb8cb87acc1e3fbf6949f97d85ebb3de) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.9-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
