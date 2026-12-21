# Tools3000 v1.7.13 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.13** (compared against **v1.7.12**). This maintenance and experience release focuses on reliable in-app updates with official Ed25519 release signatures, cleaner unobtrusive Desktop Pin management with 1% fine-grained scaling, full QuickLook scrollbars & long-image reading, faster color-picker auto-exit, and a rock-solid Clipboard History hover preview fix:

1. **Reliable In-App Updates with Official Ed25519 Release Manifest Signatures & Honest Failure UI (`#389`, thanks `@fiveiiii`)**
   - **Ed25519 Manifest Verification & Monotonic Trust Ratchet**: In-app upgrades now verify official signed `SHA256SUMS.txt.sig` manifests alongside target SHA-256 digests so open-source GitHub Actions transparent builds update smoothly without false Authenticode failures, while enforcing a monotonic trust ratchet that never downgrades future public-CA signed builds.
   - **Deterministic Circuit Breaker & Clear Feedback**: Stops repeated background download retries when an update package is rejected by verification policy, prevents silent fallback to stale cached packages, and clearly displays both the blocked version and a direct link to the GitHub Release page inside `Settings -> About`.

2. **Desktop Pin Fine Scaling (`Alt + Wheel`), 100% Magnetic Snap & Unobtrusive Group Bar (`#390`, `#393`, thanks `@hbzyb`)**
   - **Precision `Alt + Wheel` 1% Scaling & Real-Time Size HUD (`#393`)**: Refined normal wheel zoom to a clean 10% step, added **`Alt + Wheel`** and **`Alt + '+' / '-'`** for precise **±1%** scaling (with automatic ±1px minimum step on tiny pins and high-precision touchpad support), added automatic magnetic snapping when crossing **100%** original size, added **`Ctrl/Shift + Alt + Wheel`** for 1% fine opacity adjustment, and upgraded the live zoom HUD pill to display exact percentage & pixel dimensions (`110% · 880×660` / `Fine 101% · 808×606`, gracefully compacting on narrow pins).
   - **WindowKit Overlay Avoidance**: Updated WindowKit's global `Alt + Wheel` opacity hook to automatically yield over Tools3000 Desktop Pins and the hardware zoom stage so pin fine-scaling is never intercepted.
   - **Desktop Pin Top Group Bar Hidden by Default (`#390`)**: Replaced the always-visible top pin navigation bar with a tri-state setting (`Settings -> Capture & Recording -> Pin Group Bar`: **Off (Default)** / **Auto Peek at Top Edge** / **Always On Top**) plus a one-click hide/switch entry in the right-click menu so desktop browser tabs are never covered unexpectedly.

3. **QuickLook Persistent Scrollbars, Keyboard Navigation & Long-Image Reading (`#391`, thanks `@17351590701`)**
   - **Always-Visible Glass Scrollbars Across All 14 Viewers**: Upgraded code, Markdown/Word, HTML, Excel/CSV, PPT slides & sidebar, PDF, DXF layers, folders, archives, fonts, video, Hex/binary, and image views to display sleek persistent scrollbars whenever content overflows (auto-hiding when not needed, supporting hover widening, drag scrolling, and RTL layout).
   - **Full Keyboard Scrolling & Long-Image Reading Mode**: Added smooth `Up/Down/Left/Right`, `PageUp/PageDown`, and `Home/End` scrolling plus `Ctrl+F` match auto-scroll; tall screenshots (`height >= 1200px` and aspect ratio `>= 2.2`) automatically open in top-aligned full-width scrollable reading mode with a toolbar toggle back to Fit-to-Window.

4. **One-Key Screenshot Color Copy Auto-Exit & Clipboard Hover Preview Fix (`#392`, thanks `@fpj0404`)**
   - **Auto-Exit Capture After Copying Color (`#392`)**: Pressing `C` / `Shift+C` / `K` / `I` to copy a pixel color before drawing a selection box now copies the color, shows a confirmation toast, and automatically closes the screenshot overlay (configurable via `Settings -> Capture & Recording -> Auto-exit capture after copying color`, enabled by default; stays open when sampling brush color inside an active selection).
   - **Clipboard History Thumbnail Hover Preview Fix**: Fixed an issue where opening and closing a right-click context menu left hover preview permanently suppressed until closing and reopening the Clipboard window, and ensured hovering over reused virtual list slots immediately updates preview when list items refresh in place.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.13-Setup.exe` / `Tools3000-v1.7.13-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.13**（以已正式发布的 **v1.7.12** 为对比基线）。本次版本重点根治应用内更新验签失败、贴图顶部悬浮条遮挡与剪贴板缩略图悬停预览失灵三大高频痛点，并带来贴图 `Alt + 滚轮` 1% 精准微调缩放、QuickLook 全场景常驻滚动条与长图阅读、以及截屏按 `C` 取色自动退出等流畅体验升级：

### 1. 应用内更新官方 Ed25519 发布签名与诚实状态反馈（`#389`，感谢 `@fiveiiii`）
- **官方 Ed25519 发布清单验签 + 单调防降级信任棘轮**：升级校验升级为「官方 Ed25519 签名清单（`SHA256SUMS.txt.sig`）+ 目标文件 SHA-256」强校验与 OS Authenticode 正交双轨，彻底解决云端透明构建版本在应用内更新时报签名校验失败的问题，同时保证未来接入公网 CA 证书后永不降级。
- **确定性失败熔断与透明提示**：同一版本遇到策略或签名拒绝后立即熔断，不再在后台反复重下浪费流量，也绝不静默退回旧缓存包；关于页将明确展示拦截原因与一键前往 GitHub 发布页手动下载入口。

### 2. 桌面贴图 `Alt + 滚轮` 1% 细微缩放、100% 磁吸与顶部导览栏默认隐藏（`#390`、`#393`，感谢 `@hbzyb`）
- **`Alt + 滚轮` 1% 精准缩放与实时像素尺寸胶囊（`#393`）**：
  - 普通滚轮收拢为规整 **10%** 步进，按住 **`Alt + 滚轮`** 或 **`Alt + '+' / '-'`** 进入 **±1%** 线性精准微调（自动对齐干净整数百分比，极小图自动保底每格至少变化 `±1px`，原生兼容高精度触控板）；
  - 缩放双向跨越 **100%** 时自动磁吸回正至原始像素尺寸，再次滚动顺畅放行不卡滞；
  - **`Ctrl/Shift + Alt + 滚轮`** 同步支持 **±1%** 精细透明度调节（普通 `Ctrl/Shift + 滚轮` 保持 `±5%`）；
  - 缩放悬浮胶囊实时展示精确百分比与当前像素尺寸（如 `110% · 880×660`、`微调 101% · 808×606`，窄贴图自动收拢防裁切）。
- **窗口管理 `Alt + 滚轮` 自动避让贴图**：开启窗口管理「`Alt + 滚轮` 调窗口透明度」时，光标位于桌面贴图及硬件缩放舞台上方将自动放行，彻底杜绝半路截胡。
- **贴图顶部悬浮分组栏默认关闭、按需三态切换（`#390`）**：新增 `设置 -> 截图与录屏 -> 顶部贴图分组导览栏` 三态模式（**隐藏（默认）** / **屏幕顶部触碰按需浮现** / **始终置顶**），并支持在导览栏右键一键隐藏，彻底解决顶部常驻悬浮窗遮挡浏览器标签页的问题。

### 3. QuickLook 全 14 类预览常驻微晶滚动条、键盘导航与长图阅读（`#391`，感谢 `@17351590701`）
- **14 类预览器全面常驻微晶滚动条**：代码、Markdown/Word、HTML、Excel/CSV（双轴）、PPT 侧栏与舞台、PDF（双轴）、DXF 图层、文件夹、压缩包、字体、视频、十六进制与长图预览在内容溢出时自动常驻微晶滚动条（未溢出自动隐身、悬停加粗、支持拖拽与 RTL 自动镜像）。
- **完整键盘翻阅与长图阅读模式**：支持 `↑/↓/←/→`、`PageUp/PageDown`、`Home/End` 平滑翻滚与 `Ctrl+F` 搜索命中自动定位；纵向长图（高度 `>= 1200px` 且高宽比 `>= 2.2`）自动以适配宽度顶对齐滚动阅读，并可在标题栏一键切换「长图阅读 / 整图适应」。

### 4. 截屏未框选态按 `C` 取色自动退出与历史剪贴板悬停预览修复（`#392`，感谢 `@fpj0404`）
- **纯取色态按 `C` 复制色值后自动退出（`#392`）**：进入截屏后未拉选区时按 `C` / `Shift+C` / `K` / `I` 复制当前像素色值，弹出提示后立即自动收起截屏遮罩，告别多余的 `Esc` 按键（已在 `设置 -> 截图与录屏` 提供开关，默认开启；已框选标注状态下按 `C` 吸取画笔色时仍保持留在画布）。
- **根治历史剪贴板缩略图悬停预览偶发失灵**：修复右键打开并关闭条目菜单后，内部旧行号残留导致悬停放大预览永久被锁死（必须关窗重进才恢复）的问题，并确保列表置顶/新增/筛选原地刷新时悬停预览立即同步更新。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.13-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.13-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
