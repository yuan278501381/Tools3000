# Tools3000 v1.7.14 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.14** (compared against **v1.7.13**). This major feature & reliability release brings **Action Workflows 2.0** with lightweight transparent region-drag triggers, a **modern proportional Hot-Corner Spatial Stage**, **Picasa Viewer native printing**, **PS-grade borderless Pin mode**, **Directory Opus 13.22 Everything 1.4 IPC full compatibility**, and **resilient in-app updater `.sig` verification**, plus comprehensive fixes across Screen Recording Studio, Pin secondary annotation, OCR/Translation placement, Settings stability, Game Hotkey detection, and Config Persistence:

1. **Action Workflows 2.0, Lightweight Transparent Region-Drag Triggers & Quick Region OCR/Translate (`#404`, thanks `@EyoungShieh1992`)**
   - **Typed Visual Workflow Builder 2.0**: Replaced the sprawling pill wall with 6 one-click workflow recipes, a compact single-row step ribbon, a progressive searchable/categorized step picker (6 categories + instant Chinese/English/Pinyin search), automatic `Text`/`Image`/`Files`/`Any` data-flow type inference & output filtering, 30+ text/vision/file processing steps (`json_format`, `dedupe_lines`, `sort_lines`, `strip_markdown`, case converters, inline Lua 5.5, silent UTF-8 external scripts), and one-click "Bind Mouse Gesture" shortcuts on workflow cards.
   - **Lightweight Transparent Region-Drag Triggers (Zero Dark-Backdrop Flicker)**: Bind modifier + mouse drag to draw a crisp `WDA_EXCLUDEFROMCAPTURE` transparent selection frame directly over live apps (reusing the unified `MouseHook` with a 12 DIP deadzone) and pipe the selected region straight into multi-step OCR, Translate, or Copy workflows.
   - **Quick Region OCR & Quick Region Translate Hotkeys**: Added dedicated `Quick OCR Capture` and `Quick Translate Capture` hotkeys (unbound by default so you can freely remap `F1` or any key; hold `Alt` on release to pause at the toolbar) alongside expanded `afterSelectionAction` choices.

2. **In-App Updater `.sig` Timeout Resilience & R2 Dual-Path Verification (`#420`, thanks `@Jesswjj`)**
   - **No More False `target_no_signature` Deletion Loops**: Separated `SHA256SUMS.txt` and `SHA256SUMS.txt.sig` fetch state in a unified SSOT helper so a transient `.sig` timeout during initial probing is retried automatically after the installer finishes downloading, with full R2 mirror `.sig` fallback across both download and cached-package checks.
   - **Preserve Verified 50 MB Partial Installers**: Distinguished HTTP 404 (genuinely absent `.sig`) from transient network/5xx timeouts; when the downloaded `.part` file matches SHA-256 100% and only `.sig` timed out, Tools3000 preserves the completed `.part` file (including HTTP 416 resume completion) without triggering a terminal circuit-breaker, enabling instant zero-redownload signature verification on retry.

3. **Modern Proportional Hot-Corner Spatial Stage & Config Persistence Hardening (`#416`, thanks `@yami1772`)**
   - **Proportional Spatial Monitor Stage**: Replaced the old 3x3 card grid with an adaptive true-aspect monitor bezel (16:9 / 16:10 / 21:9 / 9:16 portrait), glowing L-shaped corner zones, slim glass edge capsules, multi-monitor shared-edge visualization, and a centered glass focus HUD.
   - **Zero-Resurrection Persistence Fix (`#416`)**: Introduced explicit `schemaInitialized` tracking in `HotCornerConfigCodec` and audited full-repo config persistence so intentionally cleared Hot Corners and dynamic maps never resurrect as default actions across cold restarts.

4. **Directory Opus 13.22 Everything 1.4 IPC Full Compatibility & File Manager Registry (`#418`, `#408`, `#412`, thanks `@zhzhm2000`, `@EyoungShieh1992`, `@Zhou-YuanHang`)**
   - **Directory Opus 13.22 Everything IPC Compatibility Fix (`#418`)**: Fixed empty search results when Directory Opus queries Tools3000's Everything 1.4 IPC bridge by adding recursive `<...>` grouping & multi-modifier stacking (`nopath:`, `nocase:`, `wildcards:`, `infolder:`, `nosubfolders:`, `startwith:path:`, etc.), preserving full-path matching for explicit `path:` clauses, allowing external `WM_COPYDATA` queries to wake the `DEMAND_START` search service and wait cleanly for cold-start index readiness, and answering `WM_USER` capability probes (`409..415` & `419`) without prematurely waking the service.
   - **Unified File Manager Adapter Registry & RustyFiles Support (`#408`, `#412`)**: Consolidated third-party file manager folder detection into `FileManagerAdapterRegistry` SSOT covering Directory Opus (`dopus.lister`) and RustyFiles (`session.json` / `settings.toml` / title / bounded UIA / handle fallback) for both Dialog Enhancer (`Ctrl + G`) and in-folder Search, plus double-clicking the Search "Folder" column to reveal & highlight files in Explorer (`#291`).

5. **PS-Grade Borderless Pin Mode, Double-Click Close Discoverability, Secondary Edit Fix & 1% Fine Zoom (`#417`, `#413`, `#393`, thanks `@its-lis`, `@hbzyb`)**
   - **Pure Borderless Pin Mode (`#417`)**: Added global `none` border style, eliminated the stray 1px stroke in `ShadowOnly`, added per-pin border/shadow toggles with session persistence, right-click "Show Border / Pure Borderless" entries, and instant `B` key toggling for pixel-accurate Photoshop-style compositing.
   - **Double-Click Pin Action Discoverability & Right-Click Black-Box Fix (`#413`)**: Surfaced the 3-way "Double-Click Action" submenu (`Edit Markup` / `Fold` / `Close Pin`) directly in the Pin context menu, added a one-time non-intrusive hint on first double-click into edit mode, and fixed right-clicking during Pin secondary annotation mode resetting into `Selecting` state and flashing a fullscreen or partial dark overlay box.
   - **Zero-Focus-Steal `Alt + Wheel` 1% Fine Zoom (`#393`)**: Smooth 1% scaling across `10%–500%` without stealing foreground focus or colliding with WindowKit `Alt + Wheel` opacity hooks.

6. **Picasa Viewer Native Printing, OCR/Translation Center & Cross-Monitor Memory, Anti-Jump Settings & Game Hotkey Precision (`#414`, `#415`, `#405`, `#402`, `#403`, `#291`, `#384`, `#115`, thanks `@ShineLinQ`, `@TsaiQuinn`, `@DarkDance007`, `@studentluo`, `@flyerhe-max`)**
   - **Picasa Viewer Native Printing (`#414`)**: Added `Ctrl + P`, context-menu Print, and a symmetric vector toolbar icon across all 16 languages—materializing rotated states and modern formats (WebP/AVIF/HEIC/TIFF/RAW) cleanly into the native Windows Photo Printing Wizard with Win32 GDI `PrintDlgW` fallback.
   - **OCR/Translate & Standalone Translator Placement Fix (thanks `@ShineLinQ`)**: Eliminated horizontal drift by defaulting OCR/Translate result windows to `remember` (active-monitor center on first open + cross-monitor relative drag memory, with `center` and `near_anchor` options and titlebar double-click reset), and added matching cross-monitor geometry memory for the standalone `Alt + Shift + T` Translator window.
   - **Zero-Jump Settings Experience & Instant Sidebar Exit**: Locked Settings rows to monotonic schema order with per-session sticky retention so toggling any option never jumps out from under your cursor, and fixed clicking sidebar items while in global search mode.
   - **Game Hotkey False-Positive Fix (`#415`)**: Narrowed overly broad directory matching (e.g., `\wegame\`), expanded launcher/CEF allowlists, and added structured `[FullscreenHotkey]` diagnostic logging.
   - **Screen Recording Studio, Screenshot Polish, Mouse Gestures, Keyboard Macros & Background Config Hot-Reload Safety (`#405`, `#402`, `#403`, `#291`, `#384`, `#115`)**: Fixed Studio DXGI white-screen deadlock & memory spikes; unified `/capture/watermarkEnabled` with true hollow number badges & nested browser UI snapping; shipped Mouse Gesture global inheritance/override/blocking, One-Step Region OCR & Copy (`CaptureRegionOcrSilentCopy`), and the 32-point `$1` freeform shape library; upgraded Keyboard Remapper with multiline templates, multi-step macros, and direct workflow bindings; added in-flight callback drain barriers for `ConfigManager` hot-reloads; aligned `tools3000.org/stats.html` version distribution.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.14-Setup.exe` / `Tools3000-v1.7.14-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.14**（以已正式发布的 **v1.7.13** 为对比基线）。本次版本带来**动作流 2.0 与透明实时直框触发**、**应用内更新 `.sig` 超时保包与双路验签加固**、**触发角现代等比空间舞台**、**Picasa 看图器原生打印**、**PS 级贴图纯净无边框模式**与 **Directory Opus 13.22 Everything IPC 完整兼容**等重磅能力，并集中根治了贴图二次编辑右键黑框、录屏演播室、结果窗位置偏移、设置页跳行、游戏热键误屏蔽与触发角配置持久化等一系列高频实机痛点：

### 1. 动作流 2.0 强类型编排器、轻量透明直框与快速框选即 OCR / 即翻译（`#404`，感谢 `@EyoungShieh1992`）
- **动作流 2.0 可视化编排**：彻底告别冗长药丸墙，新增顶部 6 套一键模板配方、单行紧凑步骤条、支持实时中英/拼音搜索与 6 大分类页签的渐进式选择器、自动 `Text`/`Image`/`Files`/`Any` 数据流类型推导与兼容输出过滤、30+ 文本/视觉/文件处理积木（含 JSON 格式化/压缩、行去重、按行排序、去除 Markdown、5 种标识符命名转换、内联 Lua 5.5 沙箱与 0 体积 UTF-8 静默外部脚本管道），并在动作流卡片新增「设手势触发」一键直达。
- **方案 B 轻量透明实时直框触发**：支持为动作流绑定「修饰键 + 鼠标左键直接框选」，复用统一底层鼠标钩子（12 DIP 死区透传不干扰正常点击）、无全屏暗罩闪动，通过 `WDA_EXCLUDEFROMCAPTURE` 透明选框 + 选区角标实时提示，松手即直通多步 OCR / 翻译 / 复制流水线。
- **截图对称新增快速框选即 OCR / 即翻译**：新增 `快速框选并立即识字 (OCR)` 与 `快速框选并立即翻译` 独立热键（默认留空，方便自由将 `F1` 换绑到最顺手的入口；松手按住 `Alt` 可临时停留在工具栏），并同步扩充框选松手默认动作选项。

### 2. 应用内更新 `.sig` 超时保包与 R2 镜像双路验签加固（`#420`，感谢 `@Jesswjj`）
- **根治 `.sig` 瞬时超时误判删包**：将 `SHA256SUMS.txt` 与 `SHA256SUMS.txt.sig` 拉取收口为单一事实源双路辅助器，首次探测 `.sig` 超时后，安装包下载完成必自动重试补拉 `.sig`，并在本地缓存包校验（主通道与兜底通道）全线补齐 `dl.tools3000.org` R2 镜像 `.sig` 回退与内置 Ed25519 公钥零信任验真。
- **50 MB 完整包零重传保包**：严格区分远端明确 `HTTP 404` 无签名与网络超时/5xx 瞬态抖动；当已下载的 `.part` 文件 SHA-256 100% 匹配且仅 `.sig` 拉取超时时，保留完整文件（含 HTTP 416 断点完成自识别）且不触发永久熔断，重试时 0 字节重传秒补 100 字节 `.sig` 即刻验签就绪。

### 3. 触发角现代等比空间舞台重绘与配置持久化根治（`#416`，感谢 `@yami1772`）
- **现代等比空间热区舞台 UI**：废除旧版 3x3 九宫格大方块卡片，重绘为按用户真实显示器物理比例（16:9 / 16:10 / 21:9 / 9:16 竖屏）自适应的现代纤窄边框显示器，四角采用 L 形发光折角热区、四边采用贴边微晶胶囊光条、多屏拼缝共享边可视化呈现，中央 65%+ 留白悬浮微晶焦点 HUD。
- **触发角清空冷重启零复活（`#416`）**：为 `HotCornerConfigCodec` 引入显式 `schemaInitialized` 语义并全仓排雷配置持久化路径，彻底根治清空默认触发角后冷重启复活为默认动作的问题。

### 4. Directory Opus 13.22 Everything 1.4 IPC 完整兼容与第三方文件管理器统一适配（`#418`、`#408`、`#412`，感谢 `@zhzhm2000`、`@EyoungShieh1992`、`@Zhou-YuanHang`）
- **Directory Opus 13.22 Everything IPC 兼容桥 4 重根治（`#418`）**：
  - 完整支持 Everything 1.4 外部语法 `<...>` 递归分组与多修饰符堆叠（`nopath:`、`nocase:`、`wildcards:`、`infolder:`、`nosubfolders:`、`startwith:path:` 等）；
  - 保障 `matchPath=false` 时显式 `path:` 子句仍精准匹配全路径；
  - 修复未手动开启主搜索窗时外部 `WM_COPYDATA` 被静默拒查的隐藏缺陷，按需唤醒 `DEMAND_START` 搜索服务并在冷启动索引就绪前优雅重试避免空回包；
  - 补齐 `WM_USER` `409..415` 与 `419` 能力探测只读响应（严守 `DEMAND_START` 零提前唤醒）与结构化诊断日志。
- **统一文件管理器探测注册表与 RustyFiles 深度支持（`#408`、`#412`）**：将 Directory Opus（`dopus.lister`）与 RustyFiles（Rust/GPUI，`session.json` / `settings.toml` / 窗口标题 / 有界 UIA / 目录句柄多级兜底）收敛至统一 `FileManagerAdapterRegistry`，全面打通文件对话框助手（`Ctrl + G`）与文件夹内搜索；搜索结果双击「所在目录」列直接打开资源管理器并高亮选中目标文件（`#291`）。

### 5. PS 级贴图纯净无边框模式、双击关闭直达、二次编辑防黑框与 1% 精细缩放（`#417`、`#413`、`#393`，感谢 `@its-lis`、`@hbzyb`）
- **贴图无边框纯像素拼贴模式（`#417`）**：全局边框风格新增 `none`（无边框），彻底清除 `ShadowOnly` 残留的 1px 描边；支持单张贴图独立切换边框/阴影状态并跨会话恢复，右键新增「显示边框 / 纯净无边框（无边无影）」且支持按 `B` 键毫秒级速切，精准满足贴图对图与轻量代替 PS 拼贴工作流。
- **贴图双击动作可发现性与二次编辑右键防黑框（`#413`）**：右键菜单「多贴图批量管理」直出「双击贴图动作」三选子菜单（进入标注编辑 / 折叠缩略 / 直接关闭），首次双击进编辑弹出一次性非打扰轻提示；彻底根治贴图双击进入二次标注编辑态后按右键错误退回 `Selecting` 态导致闪现全屏或局部黑框的问题（右键逐级取消工具后干净退出二次编辑并还原贴图）。
- **贴图 `Alt + 滚轮` 1% 零抢焦精细缩放（`#393`）**：支持 `10%–500%` 丝滑 1% 微调，零焦点抢夺且完整避让 WindowKit `Alt + 滚轮` 调透明度钩子。

### 6. Picasa 看图器原生打印、结果窗跨屏居中记忆、设置页零跳行与游戏热键校准（`#414`、`#415`、`#405`、`#402`、`#403`、`#291`、`#384`、`#115`，感谢 `@ShineLinQ`、`@TsaiQuinn`、`@DarkDance007`、`@studentluo`、`@flyerhe-max`）
- **Picasa 极速看图器原生打印工作流（`#414`）**：新增 `Ctrl + P`、右键菜单与对称矢量工具栏打印入口（全 16 语种），自动将旋转态及 WebP/AVIF/HEIC/TIFF/RAW 等现代格式物化为高质量 PNG 呼起 Windows 原生照片打印向导，并内置 Win32 GDI `PrintDlgW` 兜底。
- **OCR / 翻译结果窗与独立翻译窗位置偏移根治（感谢 `@ShineLinQ`）**：结果窗默认切换为 `remember` 策略（首次弹出稳居当前显示器正中，手动拖拽后按跨屏相对位置记忆；同时可选始终居中或贴近锚点，双击标题栏一键复位尺寸与位置），同步为独立翻译工作台（`Alt + Shift + T`）补齐居中首发与跨屏几何记忆。
- **全仓 20+ 设置页零跳行与搜索侧栏瞬时退出**：锁定设置项严格保持原始单调顺序并加入本会话原地保活机制，点击切换任何开关/选项绝不再从鼠标下跨桶跳行或蒸发；修复全局搜索状态下点击左侧导航无响应问题。
- **游戏热键误屏蔽校准（`#415`）**：收紧 `\wegame\` 等过宽顶层目录误判、扩充游戏启动器与 CEF 内嵌窗口白名单，并补齐 `[FullscreenHotkey]` 结构化命中原因日志便于排查。
- **录屏演播室、截图打磨、鼠标手势、键盘映射宏与配置热加载并发加固（`#405`、`#402`、`#403`、`#291`、`#384`、`#115`）**：根治录屏演播室 DXGI 白屏死锁与异常内存暴涨；统一 `/capture/watermarkEnabled` 与真正透明镂空空心序号、重构浏览器多层 UI 吸附；鼠标手势升级全局继承/覆盖/精准屏蔽、一步框选 OCR 并复制（`CaptureRegionOcrSilentCopy`）与 32 点 `$1` 自由形状手绘画板；键盘映射升级多行变量模板无损粘贴、多步按键宏与一键联动动作流；为配置后台热加载补齐在途回调排空屏障与单线程 D2D 隔离守卫；校准官网统计页 `tools3000.org/stats.html` 版本分布。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.14-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.14-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.14-Setup.exe` | `0f8592ffbd38e0bc4e2fb8a5df2b1787a0b035b3d453d5fad315809bb8a48aaa` | [VirusTotal 查验](https://www.virustotal.com/gui/file/0f8592ffbd38e0bc4e2fb8a5df2b1787a0b035b3d453d5fad315809bb8a48aaa) |
| `Tools3000-v1.7.14-win-x64-portable.zip` | `86a796656c3b80b1b5629210f66596516c3c31c0f68d0fd3de642ee1cddd36aa` | [VirusTotal 查验](https://www.virustotal.com/gui/file/86a796656c3b80b1b5629210f66596516c3c31c0f68d0fd3de642ee1cddd36aa) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.14-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.14-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
