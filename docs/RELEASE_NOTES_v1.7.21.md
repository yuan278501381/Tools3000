# Tools3000 v1.7.21 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.21** (compared against **v1.7.20**). This release resolves major stability, rendering, input-isolation, and long-capture bugs reported by the community, upgrades the native UI engine to **official `gpui 0.3.0` + `gpui-kit 1.1.0`**, rebuilds **QuickLook PPT/PPTX & inline video playback**, introduces **cross-volume duplicate file search (`dupe:` / `sizedupe:`)**, **per-app polymorphic Text Expander rules**, **XYplorer QuickLook**, **Keycast 9-grid live positioning**, and **key-hold auto-repeat filtering & independent local input stats controls**:

1. **P0 Stability, Crash Elimination & Input Isolation**
   - **Fixed Held `Shift`/`Ctrl` Cut-Off Every ~1s When Mouse Gestures Enabled (`#524`, thanks `@lidangg`)**: Filtered Windows battery/power telemetry broadcasts (`PBT_APMPOWERSTATUSCHANGE`) and session unlock notifications out of input-flush paths so laptops and USB-C PD / UPS hosts no longer interrupt held modifier keys or active gestures every second.
   - **Fixed Maximized Search / Settings / Translator Half-Screen Clipping on Re-Open (`#525`, `#530`)**: Stopped shrinking `WS_MAXIMIZE` windows back to restored dimensions during hidden reveal, enforced inward-only maximized `WM_NCCALCSIZE` clamping, and added automatic post-show maximized geometry self-healing across high-DPI displays (including `2880x1800 @ 200%`).
   - **Fixed P0 Production Crashes in Search Service & Exit Lifecycle (`#532`, thanks `@Awitl`)**: Hardened `Tools3000_Service.exe` pipe workers with UTF-8 replacement JSON serialization and thread-boundary exception isolation (eliminating `BEX64 / ucrtbase.dll / 0xc0000409` crashes on malformed document bytes), fixed concurrent viewport session release UAF and thread-pool shutdown races, fixed a static destruction order crash in `Tools3000Core.dll`, and stopped diagnostic logs from over-redacting version numbers.
   - **Fixed Text Expander Pasting Previous Clipboard Content (`#522`)**: Upgraded clipboard paste-and-restore to an asynchronous `WM_RENDERFORMAT` consumption handshake with `WM_DESTROYCLIPBOARD` abort and rapid-chain snapshot preservation so expanded snippets are never overwritten by premature clipboard restore.

2. **QuickLook PPT/PPTX 3-Tier Engine, Inline Video Playback & XYplorer Adapter**
   - **Rebuilt QuickLook `.ppt` / `.pptx` Presentation Preview (`#527`, thanks `@Hzlin7`)**: Upgraded the zero-dependency fast engine to parse `.pptx` ZIP64 archives, `<p:sp>` shape image fills, `<p:grpSp>` grouped shapes, `<mc:AlternateContent>`, slide backgrounds, and embedded thumbnails, plus added a native zero-dependency OLE2/CFBF `.ppt` parser so legacy decks never degrade into raw Hex dumps; restored isolated Shell `IPreviewHandler` hosting; and added an isolated `--worker=office-pdf` high-definition PDF cache pipeline with instant **HD Original / Outline** switching.
   - **QuickLook Inline Hardware Video Playback (`#528`, thanks `@Hzlin7`)**: Added an isolated Media Foundation (`mfplay.dll`) hardware-accelerated inline video player with zero binary bloat, instant handle release on close (never locking previewed files), Play/Pause (`P`/`K`), `-5s/+5s` (`J`/`L`), seek bar, volume/mute (`M`), one-click toggle to the 5-frame storyboard, and automatic fallback for unsupported codecs.
   - **Native XYplorer QuickLook Adapter (`#505`, thanks `@Telis-Tao`)**: Added zero-clipboard-pollution `WM_COPYDATA` selection & active-folder support for XYplorer alongside Explorer, Directory Opus, Total Commander, and OneCommander.

3. **Duplicate File Search (`dupe:` / `sizedupe:`) & Input Statistics Hardening**
   - **Cross-Volume Duplicate File Search (`#529`, thanks `@Hzlin7`)**: Added native `dupe:` (same filename) and `sizedupe:` (same non-zero byte size, automatically excluding folders and 0-byte files) operators directly inside `Tools3000_Service.exe`, with group-first default sorting and inline Search UI syntax hints.
   - **Key-Hold Auto-Repeat Filtering & Independent Local Stats Toggle (`#533`, thanks `@studentluo`)**: Added a lock-free key-state bitmap in `KeyboardHook` so OS HID key auto-repeat when holding a key is excluded by default (configurable via *Count Key Hold Auto-Repeat*), plus an independent local *Enable Input Statistics* toggle (completely decoupled from anonymous feature telemetry) and one-click *Clear All* action in Settings -> Statistics.

4. **Capture Engine, Multi-Monitor, HDR & Long-Capture Anti-Overlap/Truncation Fixes**
   - **DirectComposition Hardware Capture Pipeline (`#501`)**: Migrated capture overlays to `WS_EX_NOREDIRECTIONBITMAP` + `CreateSwapChainForComposition` with display-output-aware GPU selection and an optional *Capture Overlay Renderer* (`Auto` / `DirectComposition` / `Software`) switch in Advanced settings, resolving black-screen capture on Win11 26H2 + recent NVIDIA drivers.
   - **Long-Capture Anti-Overlap & Anti-Truncation Hardening (`#532`, thanks `@Awitl`)**: Replaced the aggressive 256ms stationary manual resync with a multi-step forward-scroll & relaxed-overlap guard; added a dual-frame empirical static lock on sticky-bottom trimming so dynamic body lines are never sliced off; lowered tail duplicate detection to `24-55px` short segments while exempting periodic tables; and separated lazy-load end-of-page probing from overshoot backtrack recovery.
   - **Silky-Smooth Multi-4K Dragging, Multi-Monitor Focus & Accurate HDR Capture (`#502`, `#506`, `#512`, `#513`, `#514`, `#516`, `#519`, `#531`)**: Removed per-frame DXGI waitable-object stalls during selection dragging, fixed secondary-monitor click/focus lock across mixed-DPI displays (e.g. `150% + 100%`), corrected HDR10 PQ / WCG tone-mapping, fixed bottom-half black output when trimming long screenshots, and persisted the bottom shortcut hint bar setting across reboots.
   - **Pin Edge-Snap, Mouse Remapper & Floating HUD Refinement (`#504`, `#509`, `#517`)**: Exempted Tools3000 pins and interactive overlays from external mouse-remap hijacking, froze floating capture/recording capsules when the cursor approaches so buttons never dodge your click, and tightened pin screen-edge snapping (`6 DIP` / `10 px` cap with `Alt` temporary bypass).

5. **Per-App Text Expander, Clipboard Size Lock, Keycast 9-Grid, To Do Backup & UI Engine Upgrade**
   - **Per-App Text Expander Scope, Draggable Modal & Translator Hotkey Fix (`#515`, `#520`, `#523`, thanks `@studentluo`, `@EyoungShieh1992`, `@LiangDongXing-cn`)**: Added per-rule **All Apps / Whitelist / Blacklist** targeting with screen crosshair picking and multi-app same-trigger dispatch, upgraded editing into a centered draggable modal, and fixed standalone Translator shortcut display/registration.
   - **Clipboard Placement & Fixed Size, To Do Backup Menu, Keycast 9-Grid & Desktop Double-Click Presets (`#499`, `#518`, `#521`, `#526`, thanks `@zhoucheng8023`)**: Fixed cursor-following Clipboard placement and added cross-mode **Lock Popup Width & Height**; streamlined To Do backup into one-click **Export Full Markdown & Reveal in Explorer** and **Open Backup Folder**; added Keycast 3x3 anchor grid with live preview pulse, scale-invariant large-box gestures (`>500x500`), and optional built-in **Desktop / Taskbar Empty-Space Double-Click** presets (off by default).
   - **Official `gpui 0.3.0` + `gpui-kit 1.1.0`, Zero-Flash Material Switch, Hotkey Self-Healing & Feedback Security (`#500`, `#510`, `#514`, thanks `@Jesswjj`)**: Upgraded the native UI runtime, eliminated surface material switch flashes, introduced adaptive `FacetFilterBar` diagnostics, fixed non-fullscreen Search context menu bottom clipping and false Tray restart banners, added desired-state hotkey reconciliation, and reinforced Ed25519 release signing & feedback media upload sanitization.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.21-Setup.exe` / `Tools3000-v1.7.21-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.21**（以已发布的 **v1.7.20** 为对比基线）。本次版本集中攻克了社区高频反馈的稳定性、渲染、长截图与输入隔离难题，将原生 UI 内核升级至 **官方 `gpui 0.3.0` + `gpui-kit 1.1.0`**，全面重构 **QuickLook PPT/PPTX 演示文稿与视频内嵌播放**，并新增 **跨卷重复文件搜索（`dupe:` / `sizedupe:`）**、**键鼠统计长按连发默认过滤与本地独立开关**、**快捷短语按应用多态生效**、**XYplorer 原生空格预览** 与 **按键回显九宫格实时定位**：

### 1. P0 稳定性、崩溃根治与输入隔离
- **根治开启鼠标手势后长按 `Shift` / `Ctrl` 每秒被切断（`#524`，感谢 `@lidangg` 详尽取证）**：对 Windows 电池电量/充电功率等 1Hz 电源遥测广播（`PBT_APMPOWERSTATUSCHANGE`）与会话解锁通知实施精准过滤，仅在真实休眠/唤醒/锁屏/注销等跃迁点执行输入保护，彻底杜绝笔记本/UPS 环境下长按修饰键选字、大小写切换、连续复制粘贴被打断。
- **根治最大化搜索窗/设置窗/翻译窗复显缺失半块屏幕（`#525`、`#530`）**：修复隐藏复显最大化窗口时错误写入非最大化尺寸导致外框与 GPUI 客户区撕裂、右侧裁切及顶部露出半截原生标题按钮的问题，并建立 `WM_NCCALCSIZE` 向内裁剪不变量与显现自愈防线（完整覆盖 2880×1800 @ 200% 等高分屏场景）。
- **彻底根治搜索服务 `0xc0000409` 与多类线上崩溃（`#532`，感谢 `@Awitl` 协助定位）**：为 `Tools3000_Service.exe` 管道工作线程引入 UTF-8 容错序列化与线程顶层异常兜底，彻底消除扫描含非标准字节文档时触发 `ucrtbase.dll` `0xc0000409`（`BEX64`）崩溃；同步根治视口分页会话并发释放 UAF、线程池关闭竞态与主程序退出静态析构崩溃，并修复诊断日志误将版本号脱敏为 IP 的问题。
- **根治快捷短语剪贴板抢跑还原误贴上一条内容（`#522`）**：以真实的 `WM_RENDERFORMAT` 消费回执 + `WM_DESTROYCLIPBOARD` 竞态熔断重构剪贴板粘贴恢复状态机，确保展开文本被目标应用真正读取后再无感归还原剪贴板。

### 2. QuickLook PPT/PPTX 三层预览重构、视频内嵌播放与 XYplorer 原生适配
- **彻底重构 QuickLook `.ppt` / `.pptx` 演示文稿预览（`#527`，感谢 `@Hzlin7`）**：
  - 零依赖极速通道全面补齐 `.pptx` ZIP64、形状内嵌图、组合图形、背景图与缩略图解析，并新增旧版二进制 `.ppt` 原生 OLE2/CFBF 幻灯片提取器，彻底告别演示文稿退化为十六进制乱码；
  - 修复 GPUI 架构后的 Windows Shell 预览扩展隔离宿主通信，并新增隔离 `--worker=office-pdf` 高清原版分页缓存管线，支持在「高清原版」与「极速大纲」视图间一键秒切。
- **QuickLook 新增视频内嵌硬件解码播放（`#528`，感谢 `@Hzlin7`）**：引入动态加载系统 Media Foundation（`mfplay.dll`）的独立隔离视频播放宿主（零安装包体积膨胀，关闭瞬间释放文件句柄绝不锁文件），支持播放/暂停（`P`/`K`）、快退/快进 5 秒（`J`/`L`）、进度条拖放、音量/静音（`M`）、5 帧故事板一键切换及外部播放器打开；遇到系统缺少解码器的编码格式自动无缝回退 5 帧故事板。
- **QuickLook 新增 XYplorer 原生适配（`#505`，感谢 `@Telis-Tao`）**：通过原生 `WM_COPYDATA` 实现零剪贴板污染的选中文件空格快速预览与活动目录同步。

### 3. 跨卷重复文件搜索（`dupe:` / `sizedupe:`）与键鼠统计防连发升级
- **全局搜索新增重复文件精准检索（`#529`，感谢 `@Hzlin7`）**：`Tools3000_Service.exe` 原生支持 `dupe:` / `重复:`（同名重复文件）与 `sizedupe:` / `同大小:`（同字节大小重复文件，自动排除文件夹与 0 字节空文件），默认按重复分组直觉排序让重复项两两紧挨，并在搜索框提供快捷语法提示。
- **键鼠统计默认过滤长按连发 & 本地独立总开关（`#533`，感谢 `@studentluo`）**：在底层 `KeyboardHook` 引入 512 位无锁按压位图，默认过滤按住按键不放产生的 OS HID 自动连发（每按一次仅计 1 次，可在统计页按需开启「计入长按连发」）；同时在「按键与鼠标统计」新增与隐私/匿名遥测完全解耦的独立「启用键鼠统计」本地开关与「清空全部记录」操作。

### 4. 截图引擎、多屏、HDR 与长截图抗重叠防截断全面加固
- **截图覆盖层迁移至 DirectComposition 硬件合成管线（`#501`）**：彻底解决 Win11 26H2 + 新版 NVIDIA 驱动下截图黑屏问题，并在高级设置新增「截图覆盖层渲染引擎」（自动 / DirectComposition / 软件兼容）可控开关。
- **长截图抗重叠与防截断 4 项核心算法加固（`#532`，感谢 `@Awitl`）**：移除手动模式 256ms 静止误触发断档重锚并建立重锚前局部重叠双门禁；为固定底栏裁剪新增双帧原地静止实证锁杜绝腰斩正文；尾部防重下探至 `24~55px` 2~3 行短段同时豁免周期性重复表格；自动滚动将懒加载触底探测与超调失配多步回滚补帧彻底解耦，兼顾长页不截断与不重叠。
- **丝滑多 4K 拖框、跨屏异构缩放焦点解锁、HDR 真实色彩与贴图/悬浮条精修（`#502`、`#504`、`#506`、`#509`、`#512`、`#513`、`#514`、`#516`、`#517`、`#519`、`#531`）**：移除拖框期 DXGI 阻塞等待；修复 150%+100% 混合缩放双屏副屏选区锁定；修正 HDR10 / 广色域偏色与长图裁剪后下半段黑屏；持久化截图底部提示条开关；免疫自有贴图与浮层的外部鼠标映射劫持；悬浮胶囊在光标靠近时原地稳定半透不再躲避点击；收窄贴图边缘吸附距离（上限 `6 DIP` / `10 px`，按 `Alt` 临时跳过）。

### 5. 快捷短语按应用多态生效、剪贴板固定尺寸、按键回显九宫格与 UI 引擎升级
- **快捷短语支持「按应用生效 + 同短语不同应用不同内容」& 居中编辑弹窗（`#515`、`#520`、`#523`，感谢 `@studentluo`、`@EyoungShieh1992`、`@LiangDongXing-cn`）**：支持全部应用 / 仅指定应用 / 排除指定应用三态作用域与准星抓窗，同一触发词可在不同应用展开专属内容且白名单覆盖全局默认；升级为居中可拖拽编辑弹窗；修复独立翻译空热键错显。
- **历史剪贴板定位与固定宽高、极简待办备份、按键回显九宫格与桌面双击预设（`#499`、`#518`、`#521`、`#526`，感谢 `@zhoucheng8023`）**：修复历史剪贴板「跟随鼠标」弹出定位并新增跨模式固定宽高锁定；独立待办窗与设置页提供「导出全库 Markdown 并定位文件」与「一键打开备份目录」极简入口；按键回显新增 3×3 九宫格定位与实时脉冲预览；大框手势全面支持 `>500×500` 任意长宽比；内置桌面/任务栏空白处左键双击预设（默认关闭按需开启）。
- **升级官方 `gpui 0.3.0` + `gpui-kit 1.1.0`、零闪烁材质切换、热键自愈与安全防线（`#500`、`#510`、`#514`，感谢 `@Jesswjj`）**：减重原生 UI 宿主，消除 5 档材质切换瞬间闪烁，推出自适应诊断筛选栏 `FacetFilterBar`，修复非全屏搜索右键菜单底部截断与托盘热关误报重启；以期望状态对账根治进出虚拟机/远控假冲突；强化 Ed25519 四件套发版验签与反馈附件无损洗图/沙箱隔离安全防线。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.21-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.21-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.21-Setup.exe` | `b6775d5fd4a31809c5acb759f9080f6c12413f28c3f0c74e0bfc191e7bf69770` | [VirusTotal 查验](https://www.virustotal.com/gui/file/b6775d5fd4a31809c5acb759f9080f6c12413f28c3f0c74e0bfc191e7bf69770) |
| `Tools3000-v1.7.21-win-x64-portable.zip` | `6e4f10f134e190c5893bbb31c65db6fb1479c06aeb2a3438763bbe54859d9ed2` | [VirusTotal 查验](https://www.virustotal.com/gui/file/6e4f10f134e190c5893bbb31c65db6fb1479c06aeb2a3438763bbe54859d9ed2) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.21-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.21-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
