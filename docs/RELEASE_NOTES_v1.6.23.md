# Tools3000 v1.6.23 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.23** (compared against **v1.6.22**). This release fixes Mouse Gestures trigger isolation, CAD/3D compatibility, persistent disable state, and Keycast hot-enable stability, introduces smart High-DPI default zoom to the standalone photo viewer, exposes customizable QuickLook preview shortcuts in Search, streamlines single-Esc exit for Screenshot & Screen Recording selection, and restores reliable mouse click & travel statistics:

1. **Mouse Gestures Trigger Isolation, CAD/3D Zero-Latency Bypass & Keycast Hot-Enable Fix** (#80, @aspirin114)
   - **Strict Trigger & Modifier Prefix Isolation**: `Middle+`, `X1+`, `X2+`, `Left+`, and modifier-prefixed gestures no longer fall back to bare right-click gestures, and removing all middle-button gestures cleanly releases middle-click interception without getting stuck.
   - **Zero-Latency CAD/3D Middle-Click & Per-App Bypass**: Professional CAD/3D applications (including Siemens NX/UG, SolidWorks, Blender, and AutoCAD) now bypass both right-click and middle-click hooks with zero latency out of the box, and per-app disabled buttons pass through natively.
   - **Keycast Hot-Enable & Fullscreen Recording Stability**: Enabling Keycast after startup now initializes its overlay safely on the main UI thread so key overlays appear immediately without restarting and no longer stall fullscreen recording.

2. **Persistent Mouse Gestures Disable Across Restarts & Updates** (#83, @LsJason)
   - **True Persistent Switch Decoupled from Pause**: Turning off Mouse Gestures in Settings or the Tray menu now permanently persists its disabled state across restarts and automatic updates, physically unloads gesture interception without affecting Hot Corners, and keeps the pause hotkey strictly session-only.

3. **Standalone Photo Viewer Smart High-DPI Default Open Zoom** (#82, @sha11weta1k)
   - **Smart DPI-Aware Default Open Zoom**: Added a **Default Open Zoom** preference defaulting to **Match System DPI Scale** (`100%`, `125%`–`400%`, and **Fit Display Area** also selectable in `Settings -> Picasa Viewer` and the viewer's native right-click menu). Standard small images such as 720p open comfortably magnified out of the box on 4K displays, while 1080p (100% DPI) displays remain 1:1; embedded high-DPI metadata (144/192 DPI screenshots) is automatically respected so high-DPI screenshots are never double-scaled, and oversized images always fit cleanly without overflow.
   - **Crisp Small-Icon Protection & Seamless 1:1 Toggle**: Tiny icons and pixel art (`<= 128px`) automatically use crisp nearest-neighbor scaling at exact integer magnifications (`2x`/`3x`/`4x`), photos continue using GPU high-quality cubic filtering, pressing `1` or double-clicking toggles smoothly between default view and physical 1:1 pixels, and toggling file associations never wipes saved viewer preferences.

4. **Search Result QuickLook Preview Shortcut Exposed & Customizable**
   - **Discoverable & Rebindable In-Search Preview (`F3` by Default)**: Added **QuickLook Result Preview** to `Settings -> Keyboard Shortcuts -> In-Feature Contextual Shortcuts (In-Search Window)` and `Settings -> File Search`, plus a clickable `F3 Preview` button in the search window footer bar.
   - **Works Out of the Box Inside Search**: Pressing the preview shortcut or clicking Preview inside Search now opens QuickLook immediately without requiring the system-wide File Explorer Spacebar hook to be enabled; pressing the shortcut again (or `Esc` / `Space`) closes preview cleanly.

5. **Single-Esc Instant Exit for Screenshot & Recording Selection**
   - **Zero-Friction Escape & Right-Click Reselect**: Pressing `Esc` once after clicking/selecting a screenshot window or switching to Screen Recording selection now exits immediately without requiring a second `Esc` press, while right-click preserves non-destructive reselection on the frozen screen.
   - **Smart Markup Protection**: Popups, in-place text editing, and multi-point line drafts still exit locally first; once annotations have been drawn, pressing `Esc` exits active annotation editing cleanly before exiting capture so drawn work is never lost accidentally.

6. **Accurate Mouse Click & Distance Statistics Independent of Gestures** (#84, @boxden)
   - **Always-On Core Mouse Statistics**: Moved mouse left/right click, scroll wheel, and cursor distance tracking out of the Mouse Gestures interceptor into the always-on core mouse hook so today's mouse statistics keep recording accurately even when Mouse Gestures are disabled, paused, or fullscreen-suspended, with teleport spike filtering to prevent false distance inflation during fullscreen recentering or remote desktop switches.

7. **Product Focus, Visual Polish & Community Roadmap Transparency**
   - **Stabilizing First & Refining Visual Depth**: Rapidly adding new features recently has occasionally caused unintended regressions in previously tested modules. Going forward, Tools3000 will in principle pause adding major new modules and focus on refining existing features — improving stability, responsiveness, everyday usability, and UI visual polish (such as subtle elevation shadows and clearer visual hierarchy) — while still prioritizing truly necessary, well-fitting features when warranted.
   - **Application Launcher (Linux.do Community Feedback — Deferred to a Future Release)**: Still under careful thought; we have not yet settled on a clean design that adds real value without overlapping File Search or bloating the app, so it remains on hold for a later release.
   - **One-Key "Screenshot -> OCR -> Translate" Workflow (Linux.do Community Feedback — Planned for a Future Release)**: The direction is clear and already halfway designed with an initial prototype concept in mind; recent time constraints have kept us from refining every interaction detail, so we will revisit and ship it in a future release once it can be polished to a high standard.
   - **Issues & Feedback Always Welcome (Pacing Note)**: Please feel free to keep opening GitHub Issues for bugs or refinement ideas. I have other higher-priority commitments to focus on for a while, so turnaround may be slower than before, and I will review and optimize them whenever I have time.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.23-Setup.exe` / `Tools3000-v1.6.23-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.23**（以已正式发布的 **v1.6.22** 为对比基线）。本版本重点解决了鼠标手势中键隔离、关闭手势跨更新复活、4K 看图默认缩放、统计页鼠标漏计等社区反馈痛点，并全面开放搜索结果快速预览快捷键与截图/录屏一键 `Esc` 退出体验：

### 1. 鼠标手势触发键隔离、CAD/3D 零延迟避让与按键回显热启修复 (#80, @aspirin114)
- **严格隔离触发键与修饰键前缀**：中键 (`Middle+`)、侧键 (`X1+`/`X2+`)、左键与修饰键组合不再错误回退到裸右键手势；移除全部中键手势后自动释放中键拦截，不再卡死；
- **专业 CAD / 3D 软件中键与分按键零延迟直通**：UG (`ugraf.exe`)、SolidWorks、Blender、AutoCAD 等专业软件开箱即同时零延迟避让右键与中键；针对单个应用禁用的按键立即原生放行；
- **按键回显运行中热开启修复**：启动后再手动开启按键回显模块时，悬浮窗自动在主 UI 线程初始化，无需重启即刻生效，不再无显示或连带导致全屏录屏卡顿。

### 2. 关闭鼠标手势跨重启与自动更新永久生效 (#83, @LsJason)
- **永久开关与临时暂停彻底解耦**：在设置页或系统托盘关闭鼠标手势后立即物理卸载鼠标手势拦截并永久保留关闭态，重启或自动更新后绝不再自动重新打开，且不连坐影响屏幕触发角；全局暂停手势快捷键保持纯会话级临时切换。

### 3. 独立看图工具智能高分屏默认缩放（4K 开箱即爽）(#82, @sha11weta1k)
- **开箱默认「智能跟随系统 DPI」**：在 `设置 -> Picasa 看图工具` 与看图器原生右键菜单新增 **「默认打开放大倍数」**，初始默认采用 **「跟随系统 DPI 缩放」**（同时支持手动锁定 `100% 原始像素`、`125%` / `150%` / `200%` / `300%` / `400%` 与 `铺满显示范围`）：1080p（100% 缩放）保持严格 1:1，4K 屏下 720p 等普通小图开箱自动清晰放大，放大后超屏自动回落铺满绝不溢出；
- **内嵌高分屏 DPI 识别 + 极小图标零糊边**：自动读取 PNG / JPEG 等图片自带的高分屏 DPI 元数据（如 144/192 DPI 截图），避免高分屏 2x 截图被二次放大；128px 以下极小图标在 2x/3x/4x 整数倍下自动启用邻近像素点对点锐利渲染，普通照片继续使用 GPU 高阶立方滤波；随时按 `1` 键或双击在默认态与物理 1:1 间丝滑切换，取消文件关联绝不误删偏好。

### 4. 搜索窗口结果快速预览快捷键全面开放与自定义
- **快捷键一览与搜索页统一可配**：在 `设置 -> 快捷键一览 -> 功能内上下文快捷键（搜索窗口内）` 及 `设置 -> 文件搜索` 中全面开放 **「快速预览选中结果」** 快捷键（默认 `F3`，支持任意重绑或清空，与全局热键零冲突），并在搜索结果底部操作栏新增一目了然的 **`F3 预览`** 快捷按钮；
- **搜索内开箱即用**：在搜索窗口按预览快捷键、点击底部预览按钮或右键「快速预览」即可直接呼出 QuickLook 文件预览，不再受默认关闭的资源管理器全局空格开关连坐阻断；再按一次预览快捷键（或 `Esc` / `Space`）即可瞬间收起。

### 5. 截图与录屏选区智能一键 Esc 退出（右键不解冻重选）
- **零摩擦秒退**：按 `F1` 截图后左键点选窗口、拖拽选区或切换至区域录屏后，按 **1 次 `Esc`** 即可直接退出，无需连按两次；需要不解冻屏幕重新选区时点击 **鼠标右键** 即可，与主流截图软件肌肉记忆一致；
- **智能零误损保护**：展开下拉菜单/滑块或正在输入文字时，`Esc` 仍优先收起当前局部弹窗/退出文字编辑；已实际落笔标注且处于图元选中或画笔态时，第 1 次 `Esc` 一步退回浏览态保住已画标注，第 2 次直接退出。

### 6. 修复统计页鼠标点击数与移动距离漏计 (#84, @boxden)
- **核心钩子独立稳定采集**：将鼠标左/右键点击、滚轮次数与移动距离采集从手势插件上收至常驻核心鼠标钩子，彻底解决关闭鼠标手势、暂停手势或全屏让位后统计页鼠标数据归零的问题，并内置异常瞬移过滤，防止全屏游戏回中或切屏导致移动距离虚高。

### 7. 迭代原则、界面打磨与社区建议进度说明
- **稳固现有体验，原则上暂缓开新坑（合适且必须的功能仍优先）**：这段时间持续加新功能，难免会对之前已经测好的功能产生连带波及。接下来一段时间内，Tools3000 原则上暂不频繁新增大功能模块，主要精力将回归优化现有功能的稳定性、响应速度与细节体验，并持续打磨界面美观度（包括适当的阴影与更清晰的视觉层次感）；当然，确实合适且必须的实用功能依然会酌情优先安排；
- **快捷启动器（感谢 Linux.do 社区建议 · 留待后续版本）**：目前尚未想透一个既真正顺手、又不会与现有文件搜索重叠或让软件变臃肿的产品形态，先暂缓立项，等想清楚后再在后续版本推进，宁缺毋滥；
- **一键完成「截图 -> OCR -> 翻译」（感谢 Linux.do 社区建议 · 留待后续版本）**：这个方向非常认可，目前已经想了一半、脑中有了初步雏形；但近期暂未腾出完整时间把选区与结果呈现等交互细节打磨透，不愿仓促端出半成品，计划留到后面版本打磨成熟后再高完成度上线；
- **欢迎继续提交 Issue（近期精力与优先级说明）**：非常欢迎大家继续在 GitHub Issues 反馈遇到的问题或优化建议；这段时间我还有其他更优先的事情要忙，响应与更新节奏可能会放缓一些，空下来就会逐一跟进优化。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.23-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.23-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.23-Setup.exe` | `e41343de9a2d70536eea4448a4e69d5fcb36d2731779c9e1ca70c69360b1e8ce` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e41343de9a2d70536eea4448a4e69d5fcb36d2731779c9e1ca70c69360b1e8ce) |
| `Tools3000-v1.6.23-win-x64-portable.zip` | `cb644a1e0eb3287b9d0b525612041d3209107d967148442573ef93e7943e4c5b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/cb644a1e0eb3287b9d0b525612041d3209107d967148442573ef93e7943e4c5b) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.23-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
