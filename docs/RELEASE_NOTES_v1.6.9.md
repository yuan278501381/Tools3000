# Tools3000 v1.6.9 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.9** (compared against **v1.6.8**). This major polish and UX release delivers a ground-up redesign of screenshot annotation color & style controls, buttery-smooth 120FPS text & vector dragging, hover-to-open menus and sliders with zero tooltip overlap, Escape-key polish across Settings and native color dialogs, high-DPI pin menu and capture detection fixes, and finer zero-PII public stats coverage for Window Manager sub-modules.

1. **Redesigned Screenshot Annotation Controls & High-Visibility Color Picker**
   - **Independent Color Swatch Chips & Dedicated Style Popovers**: Shapes (Rectangle/Ellipse) and Text toolbars now replace hidden channel switching and jumping `[none]` buttons with clear, large color chips (with checkerboard alpha preview and bold red slash when turned off). Hovering or clicking opens a dedicated popover with an explicit On/Off switch (plus anti-invisible protection for shapes), 2x5 vivid palette swatches, and one-stop line style, width, opacity, corner radius, and curve dot controls.
   - **High-Contrast Circular Spectrum Color Wheel (`+`) & Instant `Esc` Exit**: The custom color picker button is upgraded into a thick, circular full-spectrum color wheel with a centered auto-contrasting `+` symbol so it stands out immediately next to square preset swatches. Opening the native Windows color dialog now reliably stays on top with focus and closes cleanly on `Esc` from any sub-control without accidentally dismissing your active screenshot.
   - **Hover-to-Open Menus & All Slider Popups with Zero Tooltip Overlap**: All multi-option secondary menus and adjustment sliders (stroke width, font size, corner radius, mosaic/blur/brush size, spotlight dim, and selection side corner radius) now open automatically on hover, switch smoothly between adjacent items, stay alive while dragging a slider or moving across the bidirectional safe corridor, and guarantee zero physical overlap between tooltips and open popovers.
2. **Silky-Smooth 120FPS Text & Vector Dragging + High-DPI Corner Handle Fix**
   - **Zero-Lag Text & Shape Dragging**: Dragging text boxes and foreground vector annotations now runs on a hardware-accelerated drag sprite path with zero full-canvas CPU re-rendering per mouse frame, eliminating sluggish dragging and accidental line re-wrapping while moving text. Editing text boxes now provide wider DPI-scaled drag borders and a dedicated top-edge grip capsule.
   - **High-DPI Rectangle Corner Handle Alignment**: Fixed corner-radius circle handles on rectangles and rectangular spotlights being misaligned from their hit targets on 125%–250%+ HiDPI displays and zoomed long-image captures, restoring crisp 1:1 dragging and double-click quick toggle.
3. **Settings `Esc` Exit, Search History, Taskbar Snap & 4K Pin Menu Fixes**
   - **Layered `Esc` to Close Settings**: Pressing `Esc` in Settings now gracefully closes open popups/dropdowns, blurs active text inputs to protect drafts, respects hotkey recording and IME composition, and closes the Settings window cleanly.
   - **Search History Persistence & Instant Capture Detection** *(thanks to Linux.do `@up-zheng`)*: Fixed an issue where clicking Search History could clear saved queries, and eliminated double-jump/slow-motion spring lag when hovering capture auto-detection across the Windows taskbar or top-level window boundaries.
   - **4K High-DPI Pin Context Menu Stability** *(#51, thanks to `@fxzou`)*: Fixed pinned image right-click menus immediately dismissing on 175%–200%+ HiDPI displays or when moving the cursor over pinned images.
4. **Expanded Zero-PII Public Stats Transparency & Window Manager Sub-Module Metrics**
   - **Window Manager Sub-Modules & Daily Live Versions**: Added the 8 built-in Window Manager sub-feature switches (SnapZones, Workspaces, Alt+Tab Quick Switch, Always on Top, Opacity, Alt-Drag, Focus Border, Multi-Monitor) to the 72h steady-state zero-PII catalog (`c=2`) with strict master-switch gating and isolated `c>=2` denominators (zero cross-version dilution), plus daily live version tracking and stricter 72h gating.
   - **One-Click Public Stats Link in Settings**: Added a **View Public Stats** button right next to the outgoing request preview inside `Settings -> General -> Privacy & Data Transparency`.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.9-Setup.exe` / `Tools3000-v1.6.9-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.9**（以已正式发布的 **v1.6.8** 为对比基线）。本版本聚焦截图标注人机交互重构、高分屏精度与丝滑流畅度打磨、多项社区实测痛点修复，以及零隐私公开统计透明度的全面升级。

### 1. 截图标注交互与视觉全面焕新
- **独立大号属性色卡芯片与专属微面板**：矩形/椭圆与文字二级工具栏彻底取消「通道切换 + 远处共享色板 + 隐藏开关 + 工具栏跳动」，改为直观的大号独立属性色卡（清晰展示当前真色、透明棋盘格底衬，关闭态呈现醒目红斜杠，并光学放大了填充/背景图标）。悬停或点击即可展开专属微面板，顶部直接提供显式开关（矩形/椭圆内置防双关隐形自动保底），面板内一站式完成选色、线型、粗细、不透明度、圆角与曲线端点调节；
- **高辨识度正圆全光谱彩虹色轮与颜色选框 `Esc` 一键退出**：自定义颜色入口由易被淹没的细边小方块升级为「正圆加粗 360° 全光谱彩虹色轮 + 居中自动反色 `+`」，在一排纯色色块中 0.2 秒即可辨认；点开 Windows 原生颜色选框后可靠置顶获焦，无论焦点停留在基本色块、彩虹画布、亮度条还是数值框，按 `Esc` 均可干净退出颜色选框且绝不误关当前截图；
- **全量二级菜单与滑块面板支持悬停展开且零遮挡**：所有多项二级菜单以及线宽、字号、标注圆角、选区侧边圆角、马赛克/模糊粒度、聚光灯暗度等全部调节滑块面板，现均支持鼠标移过自动展开、跨按钮无缝切换、移出安全走廊优雅收起，拖拽滑块期间绝不误收起；功能描述提示与所有展开菜单之间严格保持零重叠。

### 2. 120FPS 跟手文本拖拽与高分屏圆角手柄精准对齐
- **编辑文字与矢量标注丝滑跟手拖拽**：拖拽文本及矩形/椭圆/箭头/线条/画笔/序号 7 大前景标注切换至硬件直通精灵渲染，彻底告别拖动文本框时的卡顿掉帧与误触发重新折行；编辑态文本框同步放宽了高分屏边框拖拽热区，并在顶边新增 3 点微晶拖拽胶囊；
- **修复矩形圆角小圆圈手柄高分屏错位**：彻底解决在 125%~250%+ 高分屏及长图缩放模式下，鼠标移到矩形框/矩形聚光灯圆角图标上无法直接拖拽、必须退回顶角空白区才能触发的问题，同步恢复 1:1 跟手推拉与双击快捷切换圆角。

### 3. 设置页 `Esc` 退出与多项社区反馈痛点修复
- **设置窗口分层 `Esc` 退出**：在设置界面按下 `Esc` 可按层级依次收起下拉菜单/弹窗、退出可编辑文本框聚焦保护草稿、避让快捷键录制与输入法组字，并在常规态下优雅关闭设置窗口；
- **修复搜索历史点击即清空与截图捕捉任务栏二次抽搐**（感谢 Linux.do `@up-zheng`）：修复文件搜索中点击历史图标误将本地搜索记录清空的问题；优化截图自动选区捕捉策略，滑入任务栏或跨顶层窗口时不再出现慢动作拖尾与「先框整条任务栏再缩回小图标」的二次跳动；
- **修复 4K 高分屏贴图右键菜单弹出闪退与悬停误关**（#51，感谢 `@fxzou`）：彻底解决 175%~200%+ 高分屏下右键贴图呼出菜单瞬间闪退或鼠标划过贴图导致菜单意外关闭的问题。

### 4. 零隐私公开统计升级与设置页一键直达
- **窗口管理 8 大细分子模块纳入零隐私统计**：在不增加请求数、零设备 ID、零 IP 存储的前提下，将窗口管理套件旗下的 `SnapZones`、`Workspaces`、`Alt+Tab 快速切窗`、`窗口置顶`、`透明度调节`、`Alt 随处拖移缩放`、`焦点高亮边框`、`多屏与新窗居中` 8 项独立开关纳入满 72 小时稳态统计（严格受总开关门控，并按新版目录样本独立计算分母，绝不被旧版本稀释）；同步上线日活实时版本分布与更严谨的 72 小时首次安装门控；
- **设置页一键打开公开统计看板**：在 `设置 -> 系统总控 -> 通用设置 -> 隐私与数据透明` 的明文预览旁新增「查看公开统计看板」按钮，支持随时前往 [tools3000.org/stats.html](https://tools3000.org/stats.html) 查看实时聚合数据。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.9-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.9-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.9-Setup.exe` | `a6d57eff63b5543f5ee1ad8cd90384f65ec132fd21074e8af52bc9b28a0fa007` | [VirusTotal 查验](https://www.virustotal.com/gui/file/a6d57eff63b5543f5ee1ad8cd90384f65ec132fd21074e8af52bc9b28a0fa007) |
| `Tools3000-v1.6.9-win-x64-portable.zip` | `5628cff28f3627f511ed509d5ffe73a82c624a4db0514b0cc93a6123c7b9ac6a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/5628cff28f3627f511ed509d5ffe73a82c624a4db0514b0cc93a6123c7b9ac6a) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.9-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
