# Tools3000 v1.6.22 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.22** (compared against **v1.6.21**). This release delivers a comprehensive overhaul to Mouse Gestures accuracy, trigger isolation, and state persistence, adds default open zoom scaling to the standalone photo viewer for 4K displays, exposes customizable QuickLook preview shortcuts in Search, refines single-Esc exit for Screenshot & Screen Recording selection, and fixes blank hotkey bindings:

1. **Mouse Gestures Accuracy Overhaul & High-DPI Normalization** (#78, @Dreamboat-Q)
   - **Zero-Config Profile-Aware 8-Direction Recognition**: Profiles with diagonal gestures enabled (such as `DR`, `DL`, `UR`, `UL`) now automatically switch to balanced 8-direction sectors and corner-verified polyline analysis, preventing slight downward or diagonal strokes (`↓`, `↘`) from being misclassified as orthogonal turns (`↓→`) and accidentally closing tabs, while preserving multi-segment diagonal gestures such as `↙↘` cleanly. Profiles using only 4 cardinal directions keep their classic forgiving feel.
   - **Full High-DPI & Multi-Monitor Consistency**: Gesture trigger thresholds, pause-cancel jitter tolerance, and screen-edge zones now automatically scale with the active monitor's DPI (with smooth damping for large custom thresholds), delivering consistent feel across 1080p, 2K, 4K (150%–200%), and negative-coordinate multi-monitor setups.
   - **Unified Live Preview & Release Recognition**: Live HUD action hints now run the exact same recognition, leading-inertia trim, and precompiled shape-matching pipeline as gesture release, eliminating "preview says one action, release triggers another" discrepancies and cutting hot-path CPU overhead.
   - **Smarter Scribble Cancel & Draw Canvas Parity**: Deliberate staircase and W-shaped gestures (`→↓→↓→`, `↘↗↘↗↘`) are no longer mistakenly canceled as scribbles; settings draw canvas rules now stay in sync with the engine so `↑↓↑` / `↓↑↓` strokes can be recorded reliably.

2. **Mouse Gestures Trigger Isolation, CAD/3D Bypass, Persistent Switch & Keycast Hot-Enable Fix** (#80, @aspirin114; #83, @LsJason)
   - **Strict Trigger & Modifier Prefix Isolation**: `Middle+`, `X1+`, `X2+`, `Left+`, and modifier-prefixed gestures no longer accidentally fall back to bare right-click gestures, and removing all middle-button gestures cleanly releases the middle-button hook without getting stuck.
   - **Zero-Latency CAD/3D Middle-Click & Per-App Button Bypass**: Professional CAD/3D apps (such as Siemens NX/UG, SolidWorks, Blender, AutoCAD) now bypass both right-click and middle-click hooks with zero latency out of the box, and per-app disabled buttons pass through natively.
   - **Persistent Disable Across Restarts & Updates**: Turning off Mouse Gestures in Settings or the Tray menu now permanently persists its disabled state across restarts and updates (and physically unloads the mouse hook without affecting Hot Corners), while the pause hotkey remains a clean session-only toggle.
   - **Keycast Hot-Enable & Fullscreen Recording Stability**: Hot-enabling Keycast after startup now initializes its overlay safely on the main UI thread so key overlays appear immediately and no longer stall fullscreen screen recording.

3. **Standalone Photo Viewer Smart High-DPI Default Open Zoom** (#82, @sha11weta1k)
   - **Smart DPI-Aware Default Open Zoom**: Added a **Default Open Zoom** preference defaulting to **Match System DPI Scale** (`100%`, `125%`–`400%`, and **Fit Display Area** also selectable in `Settings -> Picasa Viewer` and the viewer's native right-click menu). Standard small images such as 720p open comfortably magnified out of the box on 4K displays, while 1080p (100% DPI) displays remain 1:1; embedded image DPI metadata (144/192 DPI high-DPI screenshots) is respected automatically so retina/4K screenshots are never double-scaled, and oversized images always fit cleanly without overflow.
   - **Crisp Pixel Protection & Seamless 1:1 Toggle**: Tiny icons and pixel art (`<= 128px`) automatically use crisp nearest-neighbor scaling at exact integer magnifications (`2x`/`3x`/`4x`), regular photos use GPU high-quality cubic filtering, pressing `1` or double-clicking toggles smoothly between default view and physical 1:1 pixels, and toggling file associations never wipes saved viewer preferences.

4. **Search Result QuickLook Preview Shortcut Exposed & Customizable**
   - **Discoverable & Rebindable In-Search Preview (`F3` by Default)**: Added **QuickLook Result Preview** to both `Settings -> Keyboard Shortcuts -> In-Feature Contextual Shortcuts (In-Search Window)` and `Settings -> File Search`, plus a clickable `F3 Preview` action button in the search window footer bar.
   - **Works Out of the Box Inside Search**: Pressing the preview shortcut or clicking Preview inside the search window now opens QuickLook immediately without requiring the system-wide File Explorer Spacebar hook to be enabled; pressing the shortcut again (or `Esc` / `Space`) closes preview seamlessly.

5. **Single-Esc Instant Exit for Screenshot & Recording Selection**
   - **Zero-Friction Escape & Right-Click Reselect**: Pressing `Esc` once after clicking/selecting a screenshot window or switching to Screen Recording selection now exits immediately without requiring a second `Esc` press, while right-click preserves non-destructive reselection on the frozen screen.
   - **Smart Markup Protection**: Popups, in-place text editing, and multi-point line drafts still exit locally first; once annotations have been drawn, pressing `Esc` exits active annotation editing cleanly before exiting capture so drawn work is never lost accidentally.

6. **Accurate Mouse Click & Distance Statistics Independent of Gestures** (#84, @boxden)
   - **Core Hook Single-Point Collection**: Moved mouse click, wheel, and cursor distance tracking out of the Mouse Gestures interceptor into the always-on core mouse hook, ensuring today's clicks and travel distance continue recording accurately even when Mouse Gestures are disabled, paused, or fullscreen-suspended—with teleport spike filtering to prevent false distance inflation during fullscreen recentering or remote desktop switches.

7. **Blank Hotkey Prevention & Unified Recording Audio Defaults** (#76, @yuyanliu1988-sketch)
   - **Out-of-the-Box Recording Audio**: Fresh screen recording configurations enable system audio by default while keeping the microphone muted for privacy.
   - **IME & Save-Time Hotkey Protection**: Recording shortcuts under CJK IMEs or with `Shift+1..0` resolves physical keys reliably, and saving empty "Send Hotkey" gesture actions is blocked before writing invalid `0x00` entries.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.22-Setup.exe` / `Tools3000-v1.6.22-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.22**（以已正式发布的 **v1.6.21** 为对比基线）。本版本围绕鼠标手势精度/隔离/持久化、4K 看图默认放大倍数、搜索窗口快速预览与截图/录屏一键 Esc 退出体验进行了全面升级：

### 1. 鼠标手势识别精度全面重构与 4K 高分屏统一手感 (#78, @Dreamboat-Q)
- **零配置 4 方向 / 8 方向自适应防混淆**：当当前应用配置集启用了斜向手势（如 `↘` 粘贴、`↙↘` 粘贴并回车）时，引擎自动切换至均衡 8 方向扇区并引入折线拐点几何验证，彻底解决向下微弯或斜划（`↓`、`↘`）被误判为直角折线（`↓→`）导致误关标签页的问题；同时对长臂手势增加有界保护，大幅 `↙↘` 不再被误吞成 `↓→`；纯 4 方向用户仍保持原有宽容手感；
- **全链路 4K 高分屏与多屏一致体验**：手势最小识别距离、划动停顿抗抖半径与屏幕边缘热区全面按当前显示器 DPI 缩放自动归一化（并对历史大阈值配置平滑衰减，不二次放大），在 1080p / 2K / 4K（150%–200%）及负坐标副屏下保持统一跟手度；
- **实时预览与松手执行 100% 一致**：实时悬浮提示与松手执行完全共用同一识别、起笔惯性裁噪与预编译形状匹配管线，消除「划动时提示和松手执行不一致」的现象，同时降低高频鼠标移动期间的 CPU 与内存开销；
- **更精准的反悔识别与设置画板同步**：合法的阶梯与 W 形手势（如 `→↓→↓→`、`↘↗↘↗↘`）不再被乱画反悔逻辑误杀；设置页手势画板同步升级，绘制 `↑↓↑`、`↓↑↓` 时不再被折叠误覆盖单向手势。

### 2. 鼠标手势触发键隔离、CAD/3D 避让、开关持久化与按键回显热启修复 (#80, @aspirin114；#83, @LsJason)
- **严格隔离触发键与修饰键前缀**：中键 (`Middle+`)、侧键 (`X1+`/`X2+`)、左键与修饰键组合不再错误回退到裸右键手势；移除全部中键手势后自动释放中键拦截，不再陷入死锁；
- **专业 CAD / 3D 软件中键与分按键零延迟直通**：UG (`ugraf.exe`)、SolidWorks、Blender、AutoCAD 等专业软件开箱即同时零延迟避让右键与中键；针对单个应用禁用的按键立即原生放行；
- **关闭鼠标手势跨重启与自动更新永久生效**：彻底分离「永久开关」与「快捷键临时暂停」，在设置页或托盘关闭鼠标手势后立即物理卸载鼠标钩子并永久保留关闭态（更新重启绝不再自动重新打开，且不连坐影响屏幕触发角）；
- **按键回显运行中热开启修复**：启动后再手动开启按键回显模块时，悬浮窗自动在主 UI 线程初始化，不再无显示或连带导致全屏录屏卡顿。

### 3. 独立看图工具智能高分屏默认缩放（4K 开箱即爽）(#82, @sha11weta1k)
- **开箱即用的智能 DPI 默认缩放**：在 `设置 -> Picasa 看图工具` 与看图器原生右键菜单新增 **「默认打开放大倍数」**，初始默认采用 **「跟随系统 DPI 缩放」**（同时支持手动锁定 `100% 原始像素`、`125%` / `150%` / `200%` / `300%` / `400%` 与 `铺满显示范围`）：1080p（100% 缩放）保持严格 1:1，4K 屏下 720p 等小图开箱自动清晰放大，放大后超屏自动回落铺满绝不溢出；
- **内嵌高分屏 DPI 识别 + 极小图标零糊边**：自动读取 PNG / JPEG 等图片自带的高分屏 DPI 元数据（如 144/192 DPI 截图），避免高分屏截图被二次放大；128px 以下极小图标在 2x/3x/4x 整数倍下自动启用像素点对点锐利渲染，普通照片走 GPU 高阶立方滤波；随时按 `1` 键或双击在默认态与物理 1:1 间丝滑切换，取消文件关联绝不误删偏好。

### 4. 搜索窗口结果快速预览快捷键全面开放与自定义
- **快捷键一览与搜索页统一可配**：在 `设置 -> 快捷键一览 -> 功能内上下文快捷键（搜索窗口内）` 及 `设置 -> 文件搜索` 中全面开放 **「快速预览选中结果」** 快捷键（默认 `F3`，支持任意重绑或清空，与全局热键零冲突），并在搜索结果底部操作栏直接新增一目了然的 **`F3 预览`** 快捷按钮；
- **搜索内开箱即用**：在搜索窗口按预览快捷键、点击底部预览按钮或右键「快速预览」即可直接呼出 QuickLook 文件预览，不再受默认关闭的资源管理器全局空格开关连坐阻断；再按一次预览快捷键（或 `Esc` / `Space`）即可瞬间收起。

### 5. 截图与录屏选区智能一键 Esc 退出（右键不解冻重选）
- **零摩擦秒退**：按 `F1` 截图后左键点选窗口、拖拽选区或切换至区域录屏后，按 **1 次 `Esc`** 即可直接退出，无需连按两次；需要不解冻屏幕重新选区时点击 **鼠标右键** 即可，与主流截图软件肌肉记忆一致；
- **智能零误损保护**：展开下拉菜单/滑块或正在输入文字时，`Esc` 仍优先收起当前局部弹窗/退出文字编辑；已实际落笔标注且处于图元选中或画笔态时，第 1 次 `Esc` 一步退回浏览态保住已画标注，第 2 次直接退出。

### 6. 修复统计页鼠标点击数与移动距离漏计 (#84, @boxden)
- **核心钩子独立稳定采集**：将鼠标左/右键点击、滚轮次数与移动距离采集从手势插件上收至常驻核心鼠标钩子，彻底解决关闭鼠标手势、暂停手势或全屏让位后统计页鼠标数据归零的问题，并内置异常瞬移过滤，防止全屏游戏回中或切屏导致移动距离虚高。

### 7. 录屏音频默认策略统一与空白快捷键防线 (#76, @yuyanliu1988-sketch)
- **录屏系统声音默认开启**：全新配置默认开启系统声音录制、默认关闭麦克风（兼顾隐私保护），开箱即可在导演台演播室听到录屏原声；
- **输入法与保存前强校验**：在中文等输入法开启状态下录入快捷键或 `Ctrl+Shift+1~0` 时按物理键位准确识别，阻止保存空快捷键条目。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.22-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.22-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.22-Setup.exe` | `ca77f2f8cd1759d0771202199bd29e6994493d0d828673106aa67ccfa8dae13b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ca77f2f8cd1759d0771202199bd29e6994493d0d828673106aa67ccfa8dae13b) |
| `Tools3000-v1.6.22-win-x64-portable.zip` | `7ccc57be707d4837c4d34f9cfd8ab1e5c0abedf8bdf1748308f339ffad5d5caa` | [VirusTotal 查验](https://www.virustotal.com/gui/file/7ccc57be707d4837c4d34f9cfd8ab1e5c0abedf8bdf1748308f339ffad5d5caa) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.22-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
