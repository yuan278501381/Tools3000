# Tools3000 v1.7.16 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.16** (compared against **v1.7.15**). This release introduces **SMB/NAS Network Drive & Custom Folder Indexing**, **Scrolling Capture 2.0 (Bidirectional/Omni Backtrack & Fill + Static Sidebar Suppression + Live Viewport Radar)**, **Win11 Fullscreen/Maximized Mica Fix**, **Out-of-Process Non-Blocking Shell Launching**, and a comprehensive **UI Craft Overhaul** across the Recording Studio, Screenshot Toolbar & Beauty Shell, Hot Corners Display Stage, 8-Way Resize Cursors, Countdown Motion, and Smart HUD Avoidance:

1. **SMB/NAS Network Drive, UNC Share & Custom Folder Indexing (`#363`, thanks `@Heathcliff-third-space` & `@xchongwong`)**
   - **Dual-Track Everything-Grade Architecture**: Runs network and custom folder crawling inside your interactive Windows user session—inheriting mapped drive letters (`Z:`, `Y:`) and Synology / QNAP / fnOS / Samba credentials cleanly—while streaming compact entries into the unified 40-byte in-memory search engine alongside local NTFS MFT volumes.
   - **Real-Time Watching + Scheduled Sync**: Uses asynchronous `ReadDirectoryChangesW` with debounced batching for near-instant create/delete/rename updates, paired with configurable periodic rescan intervals (`1h / 6h / 24h / Manual`) for Samba/NFS shares that do not emit change events.
   - **Offline Cache Retention & Auto-Reconnect**: Stores independent dual-checksum snapshots (`T3KFIDX1`) per folder; when a NAS sleeps or Wi-Fi disconnects, indexed entries remain searchable (`Offline · Cached`) instead of being wiped, and automatically resume watching and re-sync upon reconnection—with zero synchronous network I/O on the search typing hot path and strict `DEMAND_START` zero-RAM standby.
   - **Dedicated Settings UI**: Mapped network drives now appear directly under **Indexed Drives** (opt-in by default to avoid saturating NAS bandwidth) with remote UNC subtitles and online/offline badges, accompanied by a new **Network Paths (UNC / NAS) & Custom Folder Indexing** management card.

2. **Scrolling Capture 2.0 — Bidirectional/Omni Backtrack & Fill, Static Sidebar Suppression & Live Viewport Radar**
   - **Backtrack & Prepend in All Modes**: Scrolling down (or right) and then rolling back up (or left) past the starting edge now seamlessly extends the top/left/all four canvas boundaries instead of discarding backward frames. Backtracking across already-captured areas tracks position cleanly without duplicate slices.
   - **First-Write-Wins Protection & Multi-Scale Global Re-Anchor**: Horizontal and 2D Omni modes now maintain a coverage mask so hover tooltips or cursors on return passes never overwrite already-clean pixels, backed by 0.25x global re-localization when fast panning temporarily loses local overlap.
   - **Automatic Left/Right Static Sidebar Suppression**: Detects static navigation rails and scrollbars alongside vertically scrolling chat/code panes, isolates them from match scoring, preserves the original sidebar once at the top, and extends its sampled background cleanly below—eliminating repeated sidebar tiling.
   - **Live Minimap Viewport Radar**: Displays a translucent accent tracking frame inside the filmstrip dock showing exactly where your live screen viewport sits within the stitched panorama.

3. **Windows 11 Maximized / Fullscreen Light Mica Blackout Fix (`#444`, thanks `@0o-0`)**
   - **Zero Black Mica Voids & Zero Taskbar Overflow**: Added a dedicated GPUI maximize & backdrop guard across all 5 main windows and 3 material popups (`Settings`, `Search`, `To Do`, `QuickLook`, `Translator`, `Tray`, `Super Panel`, `Quick Add`) that clamps maximized bounds accurately to monitor work areas (including auto-hide taskbar insets and secondary monitors), prevents system `ImmersiveColorSet` broadcasts from overriding locked Light/Dark themes, and seamlessly transitions translucent materials to matching opaque porcelain surfaces during true full-monitor fullscreen before restoring native Mica/Acrylic on exit.

4. **Beauty Shell Thin-Line Presets, Manual Slider, Persistence, Minimal Frame & Torn Edge (`#443`)**
   - **4px / 6px Hairline & Thin Presets + 0–96px Manual Slider**: Added `4px` and `6px` thin-border presets alongside an inline `0–96 px` continuous padding slider with concentric corner convergence and clean low-bleed thin borders; all Beauty Shell preferences now persist automatically across sessions.
   - **Minimal Frame (Anti-Blend White-on-White Mode)**: Zero colored canvas and zero fake titlebar—applies an adaptive 1px antialiased hairline border plus soft transparent drop shadow so light screenshots stand out cleanly on white documents.
   - **Torn Edge Mode (Modern FastStone-Style Paper Cutout)**: Deterministic antialiased organic paper-tear contour with per-edge toggles (`Bottom`, `Top & Bottom`, `Left & Right`, `All`, or individual edges), matching torn-contour drop shadow, and 1:1 live Direct2D preview.

5. **Screenshot Visuals, Solid Tapered Arrow (`#436`), High-DPI Annotation Sizing, Figma/macOS Cursors & Smart HUD Avoidance**
   - **Solid Tapered Arrow (`#436`)**: Added `Solid Tapered` to the arrow style menu (preserving the existing default arrow style unchanged), with 1:1 Direct2D preview, GDI+ export, hit testing, and preference persistence.
   - **True High-DPI Annotation Proportions**: Fixed geometric strokes, arrow heads, and text box sizes so 150%/200% displays render crisp, balanced annotations without shrinking text font sizes on slider/wheel edits; raised default logical text size to `22 DIP` with a comfortable initial box.
   - **Craft Visual Polish**: Upgraded selection frames to an Apple/CleanShot minimalist double hairline, aligned regular capture toolbar geometry with the Scrolling Capture bar, redesigned the color/line-style/width popover with concentric focus rings and Apple-style segmented controls, replaced blunt resize cursors with crisp Figma/macOS solid vector double-headed arrows (plus matching rotate cursors), and rebuilt the recording countdown into a minimalist frosted-glass digit pulse (no noisy progress ring).
   - **Tiered Smart HUD Avoidance**: Shortcut hints now track `StylePopover` and all active overlays as hard obstacles with strict priority over selection rectangles, smoothly escaping to free corners and fading cleanly to zero opacity (no gray ghost fog) on ultra-narrow screens.

6. **Recording Studio Seamless Workspace, Hot Corners Studio Display Reuse & Non-Blocking Shell Launch Isolation**
   - **Recording Studio UI Overhaul**: Replaced nested white rounded card boxes and chunky sliders with a seamless borderless NLE workspace across both Light and Dark themes (following system theme), featuring precision sliders, segmented controls, a centered circular transport playhead, clean empty tracks, and unified export/close dialogs.
   - **Hot Corners Studio Display Stage**: Reused the exact same aluminum Studio Display hardware frame from Window Management, removed the center-blocking popup card, outer leader lines, and redundant `1` badges, and embedded 8 strictly symmetrical corner/edge capsules with unmistakable Selected (accent) vs. Configured (emerald) semantics.
   - **Non-Blocking `.lnk` Launch & Anti-Cascading Hardening**: Added a zero-COM pure binary MS-SHLLINK parser so desktop directory shortcuts (e.g., `Folder.lnk`) route straight to `openDirectory` in milliseconds; eliminated cross-process COM `IShellDispatch2` 1500ms stalls and detached STA COM threads in favor of Medium-IL token process creation (`CreateProcessWithTokenW`) and bounded worker queues; added 500ms idempotent anti-double-click guards on Quick Launch cards and enforced `[Rule-R6-NoDetachedComThread]` in the release resilience gate.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.16-Setup.exe` / `Tools3000-v1.7.16-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.16**（以已正式发布的 **v1.7.15** 为对比基线）。本次版本重点推出 **SMB/NAS 网络盘与自定义目录索引**、**滚动截图 2.0（全模式回头补帧 + 静态侧栏无痕抑制 + 迷你视口雷达）**、**Win11 最大化/全屏浅色 Mica 变黑根治**、**进程外无阻塞快捷方式/文件启动隔离**，并对录屏演播室、截图美化外壳、工具栏/颜色面板、触发角显示器舞台、8 向光标、录屏倒计时与快捷键 HUD 智能躲避进行了全维度工业级视觉重塑：

### 1. SMB/NAS 网络驱动器、UNC 共享路径与自定义目录索引（`#363`，感谢 `@Heathcliff-third-space`、`@xchongwong`）
- **Everything 级双轨架构，本地与网络盘 100% 统一秒搜**：彻底突破 Windows Session 0 系统服务无法读取用户映射网盘与 NAS 凭据的限制——网络盘与自定义目录在交互用户会话中安全采集（原样继承 `Z:`/`Y:` 映射盘与群晖/威联通/fnOS/Samba 凭据），再汇入统一的 40 字节压缩内存引擎，完整享受拼音/首字母、正则、`ext:`/`path:`、大小与时间排序及虚拟视口瞬时滚动。
- **实时监听 + 定时校准双保险**：通过异步 `ReadDirectoryChangesW` 配合防抖批合并，秒级同步 NAS 文件新增、删除与重命名；同时支持可配定时校准周期（`每 1/6/24 小时` 或 `仅手动`），兼容不推送变更事件的老式 Samba/NFS 共享。
- **离线保留缓存 + 断网重连自动恢复**：独立双校验二进制快照（`T3KFIDX1`）按目录隔离持久化；NAS 休眠或断网时**绝不清空已建索引**（状态标注为「离线 · 缓存可用」，仍可秒搜历史文件），重连后自动恢复监听并增量校准；搜索击键热路径严格 0 网络 I/O，全文内容搜索默认跳过网络盘防拖慢 NAS，且严格恪守 `DEMAND_START` 未呼出搜索前 0 MB 驻留。
- **设置页全新网络盘管理**：`文件搜索 -> 服务与索引` 的「索引驱动器范围」自动识别 Windows 映射网络盘（默认不强制勾选，勾选即启用，带远程 UNC 路径与在线/离线状态）；同步新增「**网络路径 (UNC / NAS) 与自定义目录索引**」卡片，支持直填 `\\服务器\共享目录` 或浏览选择任意目录。

### 2. 滚动截图 2.0：纵向/横向/全向回头补帧、左右静态侧栏抑制与迷你视口雷达
- **全模式支持“先下滑/右滑，再回头向上/左补帧”**：纵向模式升级为双向世界坐标追踪，回头穿过已截区域时零重复拼接且平滑重定位，继续向上越过初始顶边时自动前插补全顶部内容（内存与磁盘溢出双路径完整兼容，原位裁切点自动锚定平移）。
- **横向/全向首次写入保护与多尺度全局重定位**：引入覆盖掩膜（First-Write-Wins）与接缝窄带防污染羽化，回头经过已截区域绝不会被悬停提示/光标盖脏好图；快速大幅回拖丢帧时通过 `0.25x` 全画布多尺度重定位自动重新咬合。
- **纵向左右静态侧栏自动无痕抑制**：自动识别聊天列表、导航侧栏与固定滚动条并从匹配区剥离，首帧完整保留原窗构图，后续分段以采样主底色自然延续并保留 1px 竖分隔线，彻底告别左侧栏文字/图标纵向重复平铺。
- **侧边胶片舱实时视口雷达**：在缩略全景胶片上实时绘制通透的主题色视口追踪框与四角微晶角标，回头补帧时一眼看清当前屏幕处在整张长图中的精确位置。

### 3. Windows 11 最大化/全屏浅色 Mica 变黑根治（`#444`，感谢 `@0o-0`）
- **全 5 大主窗 + 3 大材质浮窗统一根治**：为设置、搜索、待办、QuickLook、独立翻译、托盘、超级面板与速记窗统一挂载 GPUI 专属最大化与材质守护，最大化时精准收敛至目标屏安全工作区（支持四边常驻任务栏、自动隐藏任务栏 2px 退让与无任务栏副屏避让），杜绝溢出覆盖任务栏；拦截系统 `ImmersiveColorSet` 广播冲翻应用锁定明暗；进入真物理整屏全屏时自动切换同明暗不透明瓷纸色板杜绝露纯黑底，退出瞬间无损恢复 Mica/Acrylic。

### 4. 美化外壳新增细线预设、连续滑块、配置记忆、极简边影与撕裂边缘（`#443`）
- **新增 `4px 超细线` / `6px 细线` 预设与 `0~96px` 手动连续滑块**：保留既有全部画布渐变预设原汁原味不变，细线留白下自动优化同心圆角与去脏黑影，菜单内嵌连续滑块实时微调，所有外壳配置自动记忆跨会话沿用。
- **新增「极简边影」白底防粘连模式**：零彩色大画布、零假标题栏，自动采样四边亮度叠加 1px 抗锯齿冷灰发丝描边与柔和透明悬浮阴影，白底截图贴进 Word / 飞书 / Notion 边界清晰分明。
- **新增「撕裂边缘」现代纸张撕口模式**：支持底边、上下、左右、四边预设及四边独立勾选，采用确定性抗锯齿纸张锯齿波形与随齿透明落影，实时 Direct2D 预览与导出 100% 一致。

### 5. 截图视觉、实心锥形箭头（`#436`）、高 DPI 标注比例、Figma/macOS 光标与 HUD 智能躲避
- **新增实心锥形箭头（`#436`）**：箭头样式下拉菜单新增「实心锥形 (`Solid Tapered`)」（严格保留原有默认初始样式不变），预览、导出、命中与持久化全链路打通。
- **彻底修复高 DPI 截图标注初始尺寸**：统一几何线宽、箭头尺寸与文本框字号的逻辑 DIP / 物理像素转换（150%/200% 高分屏不再出现蚂蚁箭头或发丝细线），根治调节滑块/滚轮导致字号二次缩水的问题，并将默认逻辑字号提升至更易读的 `22 DIP` 与舒展空框尺寸。
- **全方位视觉与动效精雕**：选区框升级为 Apple / CleanShot 极简微晶双细线；常规截图工具栏质感对齐长截图控制栏并重塑颜色/线型/粗细面板（同心留白聚焦环 + 分段控制器 + 可视圆点粗细）；8 向缩放与旋转光标重绘为 Figma / macOS 实心锐利矢量双箭头；录屏倒计时重构为 Screen Studio 级极简磨砂数字脉冲（去除繁杂进度环）。
- **HUD 智能躲避分级逃逸 + 零残影兜底**：将样式弹窗、滑块、菜单与所有交互浮层统一纳入高优先级硬禁区，强制压倒选区框触发丝滑逃逸；极窄屏幕确实无处躲避时平滑淡出至完全透明（消除残留灰雾），弹窗关闭后自动浮现。

### 6. 录屏演播室去塑料感重塑、触发角同源显示器舞台与防连坐无阻塞启动加固
- **录屏演播室无缝精密工作台重塑**：继续跟随系统明暗主题，浅/深双主题同步废除 4 块白圆角塑料盒套娃，升级为 1px 发丝无缝拼接的原生 NLE 工作台，重塑精密滑块、分段控制器、居中圆形主播放走带、纯净空轨道与统一导出/关闭弹窗。
- **触发角舞台复用同源 Studio Display 硬件显示器**：直接复用窗口分屏同款铝合金窄边显示器与支架底座，移除挡在屏幕中央的大白卡、外部杂乱引线与多余 `1` 圆球，8 热区严格像素对称内嵌屏幕内缘，清晰区分「当前编辑（唯一主题高亮）」与「已配置（翡翠绿点）」。
- **根治 `.lnk` 目录快捷方式卡死与防连坐隔离加固**：新增纯只读二进制 MS-SHLLINK 解析器，指向本地目录的快捷方式毫秒直达目录打开路径；彻底移除跨进程 COM `IShellDispatch2` 1500ms 阻塞与 `std::thread::detach()` 游离 COM 线程隐患，改用原生 Medium IL 令牌 `CreateProcessWithTokenW` 进程外隔离启动；快速启动卡片新增 500ms 幂等防连点，并在发布门禁 `check-resilience.mjs` 新增零容忍 `[Rule-R6-NoDetachedComThread]` 规则永久锁死防回退。

---

## 升级方式

- **应用内一键升级（`v1.7.15` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.16-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.16-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.16-Setup.exe` | `6501b65c103aee81bed36e05433d11c50f48f553b18eb9ef9ad81bf3df6a6b5a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/6501b65c103aee81bed36e05433d11c50f48f553b18eb9ef9ad81bf3df6a6b5a) |
| `Tools3000-v1.7.16-win-x64-portable.zip` | `8bed9201bec7f93b708427d1d96baab14ac142c08cabee2d4d01120e7e5217ec` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8bed9201bec7f93b708427d1d96baab14ac142c08cabee2d4d01120e7e5217ec) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.16-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.16-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
