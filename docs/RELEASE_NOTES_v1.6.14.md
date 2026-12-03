# Tools3000 v1.6.14 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.14** (compared against **v1.6.13**). This focused polish and customization release eliminates mouse gesture trail flicker and jumping on large strokes while preserving buttery smoothness under heavy CPU load, and introduces customizable in-capture shortcuts with clear scope separation in the Shortcuts overview:

1. **Flicker-Free, Jump-Free Large Mouse Gesture Trails — Zero Regression Under High CPU Load**
   - **Zero Flicker & Zero Coordinate Jumping on Wide Strokes**: Redesigned the hardware gesture trail surface pipeline so wide or cross-screen mouse gestures expand smoothly off-screen and swap atomically in a single frame. Everyday and wide strokes now draw cleanly from start to finish without flashing transparent, stretching, or jumping sideways — and even rapid back-to-back strokes across monitors stay rock-steady.
   - **Smooth Under Heavy CPU Load & Ultra-Low Idle VRAM**: Preserved the dedicated high-priority GPU flip pipeline while eliminating redundant per-frame compositor commits and semaphore wait stalls during fade-out, keeping 1000 Hz input responsive under saturated CPU load while automatically shrinking back and releasing idle video memory.
   - **Edge-Case Protection**: Guarded against rare OS cursor-query failures so trails never shoot a stray line toward the top-left corner `(0, 0)`.

2. **Customizable In-Capture Shortcuts (Pin, OCR, In-Place Translate & Scrolling Capture) with Scoped Overview**
   - **No More Hardcoded In-Capture Action Keys**: You can now customize, rebind to single keys or combinations, clear (unbind), or reset to defaults the in-capture shortcuts for **Pin to Screen** (default `Ctrl+T`), **Extract Text (OCR)** (default `Ctrl+O`), **Translate In-Place** (default `Ctrl+Shift+T`), and **Scrolling Capture** (newly added default `Ctrl+L`) directly inside `Settings -> Capture & Record -> Screenshot & Markup`.
   - **Clear Separation in the Shortcuts Overview (`Settings -> Shortcuts`)**: Added a dedicated **In-Feature Contextual Shortcuts** section (distinct from **Global Shortcuts**) displaying all in-capture shortcuts — including Pin, OCR, Translate, Scrolling Capture, and Region Reuse — clearly labeled as feature-scoped (active only while the capture overlay is open, never occupying system-wide global hotkeys, and checking conflicts only within the capture context). Both pages stay synchronized in real time, and unified search filters global and contextual shortcuts together.
   - **Dynamic UI Sync Everywhere**: Toolbar hover tooltips, accessibility hints, the bottom-left shortcut guide overlay, and the live scrolling-capture control bar keycaps & pin shortcut all update dynamically to match your custom bindings (and automatically hide when unbound).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.14-Setup.exe` / `Tools3000-v1.6.14-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.14**（以已正式发布的 **v1.6.13** 为对比基线）。本版本聚焦于日常高频交互的极致顺滑与自由定制，彻底根治大范围鼠标手势轨迹闪烁与乱跳问题（同时严守高 CPU 负载下的流畅度），并为截图界面内的四大核心操作开放全面可自定义快捷键及分层总览管理：

### 1. 根治大范围鼠标手势轨迹闪烁与乱跳，高 CPU 占用下依然丝滑跟手
- **大幅度与跨屏划动零闪烁、零跳动**：重构手势轨迹硬件渲染与动态扩容流程，显著提升初始绘制视口覆盖范围（绝大多数日常及大幅手势全程零扩容），跨越超大范围或跨屏连画时先在离屏完成整帧绘制后再单帧原子切换，彻底消灭轨迹画大一点就闪白、拉伸或左右乱跳的问题；
- **严守高负载流畅度与低显存占用**：完整保留独立高优先级硬件直通渲染管线，同时消除了稳态绘制期的冗余合成提交与淡出期信号量误等造成的微卡顿，经 4 核 CPU 满载 + 1000Hz 高频输入实测依然跟手流畅；巨幅手势结束后下一笔自动缩回轻量画布，闲置后自动回收归零释放显存；
- **异常边界兜底**：修复系统偶发获取光标坐标失败时轨迹尾部误向屏幕左上角 `(0, 0)` 甩出异常飞线的问题。

### 2. 截图界面「贴图 / OCR / 原位翻译 / 长截图」支持自定义快捷键，快捷键总览清晰分层展示
- **四大截图核心操作全面解除写死**：现在可在 `设置 -> 截图与录屏 -> 截图与标注 -> 截图界面快捷操作` 中自由定制以下操作的快捷键（支持单键或组合键，点击清除即可解绑，并支持一键恢复默认）：
  - **贴图置顶到屏幕**：默认 `Ctrl+T`（同步作用于长截图过程中的一键贴图快捷键）；
  - **提取文字 (OCR)**：默认 `Ctrl+O`；
  - **原位翻译**：默认 `Ctrl+Shift+T`；
  - **开始长截图**：首次新增默认快捷键 `Ctrl+L`。
- **「快捷键一览」清晰区分「全局快捷键」与「功能内快捷键」**：在 `设置 -> 快捷键一览` 中新增独立的 **「功能内快捷键 · 截图界面」** 分区，集中展示并支持就地修改贴图、OCR、原位翻译、长截图与复用历史选区快捷键，明确标注「仅在截图界面激活时生效，不占用系统全局热键、不与其他软件冲突」，仅在截图上下文域内提示键位重叠；顶部搜索框支持同时检索全局与功能内快捷键，并与截图设置页实时双向同步；
- **界面提示全链路实时联动**：截图工具栏按钮悬停提示、左下角快捷键指引卡片、长截图悬浮控制栏键帽与无障碍提示全部实时跟随当前自定义配置更新，清空解绑后自动隐藏对应键位提示。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.14-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.14-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.14-Setup.exe` | `c1aa2131a2c0c3bfba5ca5e6e8c0bb0d77b54fce168db311b70011d5ca0fe132` | [VirusTotal 查验](https://www.virustotal.com/gui/file/c1aa2131a2c0c3bfba5ca5e6e8c0bb0d77b54fce168db311b70011d5ca0fe132) |
| `Tools3000-v1.6.14-win-x64-portable.zip` | `ce96c31ee5d76b5bc2acb1a605a467121e9f41716949af6d8d65cc21287777cc` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ce96c31ee5d76b5bc2acb1a605a467121e9f41716949af6d8d65cc21287777cc) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.14-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
