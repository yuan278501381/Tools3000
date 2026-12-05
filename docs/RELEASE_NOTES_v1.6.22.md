# Tools3000 v1.6.22 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.22** (compared against **v1.6.21**). This release delivers a comprehensive upgrade to Mouse Gestures recognition accuracy on 4K/high-DPI displays, eliminates blank hotkey bindings, unifies screen recording audio defaults, and improves SDK compatibility:

1. **Mouse Gestures Accuracy Overhaul & High-DPI Normalization** (#78, @Dreamboat-Q)
   - **Zero-Config Profile-Aware 8-Direction Recognition**: Profiles with diagonal gestures enabled (such as `DR`, `DL`, `UR`, `UL`) now automatically switch to balanced 8-direction sectors and corner-verified polyline analysis, preventing slight downward or diagonal strokes (`↓`, `↘`) from being misclassified as orthogonal turns (`↓→`) and accidentally closing tabs, while preserving multi-segment diagonal gestures such as `↙↘` cleanly. Profiles using only 4 cardinal directions keep their classic forgiving feel.
   - **Full High-DPI & Multi-Monitor Consistency**: Gesture trigger thresholds, pause-cancel jitter tolerance, and screen-edge zones now automatically scale with the active monitor's DPI (with smooth damping for large custom thresholds), delivering consistent feel across 1080p, 2K, 4K (150%–200%), and negative-coordinate multi-monitor setups.
   - **Unified Live Preview & Release Recognition**: Live HUD action hints now run the exact same recognition, leading-inertia trim, and precompiled shape-matching pipeline as gesture release, eliminating "preview says one action, release triggers another" discrepancies and cutting hot-path CPU overhead.
   - **Smarter Scribble Cancel & Draw Canvas Parity**: Deliberate staircase and W-shaped gestures (`→↓→↓→`, `↘↗↘↗↘`) are no longer mistakenly canceled as scribbles; settings draw canvas rules now stay in sync with the engine so `↑↓↑` / `↓↑↓` strokes can be recorded reliably.

2. **End-to-End Protection Against Blank Hotkey Bindings (`keys=0x00`)** (#78, @Dreamboat-Q)
   - **IME & Shift+Digit Hotkey Recording Fix**: Recording gesture or global shortcuts while a Chinese/CJK IME is active (or using `Shift+1..0`) now resolves the physical key cleanly instead of producing unreadable keys.
   - **Save-Time Validation**: The gesture editor now requires a valid hotkey before saving a "Send Hotkey" action and cleanly rejects empty or invalid key payloads instead of storing broken `0x00` entries.

3. **Screen Recording Audio Default Policy Unified** (#76, @yuyanliu1988-sketch)
   - **System Audio On by Default, Microphone Off by Default**: Fresh screen recording configurations now enable system audio capture by default (while keeping the microphone muted by default for privacy), working together with the Studio Preview native audio playback engine introduced in v1.6.20 so recorded videos play back with sound out of the box.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.22-Setup.exe` / `Tools3000-v1.6.22-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.22**（以已正式发布的 **v1.6.21** 为对比基线）。本版本对鼠标手势识别算法与 4K 高分屏手感进行了全链路升级，彻底根治斜向/直角混淆与空白快捷键失效问题，并统一了录屏音频的开箱默认配置：

### 1. 鼠标手势识别精度全面重构与 4K 高分屏统一手感 (#78, @Dreamboat-Q)
- **零配置 4 方向 / 8 方向自适应防混淆**：当当前应用配置集启用了斜向手势（如 `↘` 粘贴、`↙↘` 粘贴并回车）时，引擎自动切换至均衡 8 方向扇区并引入折线拐点几何验证，彻底解决向下微弯或斜划（`↓`、`↘`）被误判为直角折线（`↓→`）导致误关标签页的问题；同时对长臂手势增加有界保护，大幅 `↙↘` 不再被误吞成 `↓→`；纯 4 方向用户仍保持原有宽容手感；
- **全链路 4K 高分屏与多屏一致体验**：手势最小识别距离、划动停顿抗抖半径与屏幕边缘热区全面按当前显示器 DPI 缩放自动归一化（并对历史大阈值配置平滑衰减，不二次放大），在 1080p / 2K / 4K（150%–200%）及负坐标副屏下保持统一跟手度；
- **实时预览与松手执行 100% 一致**：实时悬浮提示与松手执行完全共用同一识别、起笔惯性裁噪与预编译形状匹配管线，消除「划动时提示和松手执行不一致」的现象，同时降低高频鼠标移动期间的 CPU 与内存开销；
- **更精准的反悔识别与设置画板同步**：合法的阶梯与 W 形手势（如 `→↓→↓→`、`↘↗↘↗↘`）不再被乱画反悔逻辑误杀；设置页手势画板同步升级，绘制 `↑↓↑`、`↓↑↓` 时不再被折叠误覆盖单向手势。

### 2. 全链路杜绝空白/异常快捷键绑定 (`0x00`) (#78, @Dreamboat-Q)
- **输入法与上档键录入修复**：在中文等输入法开启状态下录入快捷键（如 `Ctrl+V`），或录入 `Ctrl+Shift+1~0` 时，自动按物理键位准确识别，不再产生无法执行的异常键码；
- **保存前强校验提示**：在手势编辑器选择「发送快捷键」时，未录入有效快捷键将清晰提示并阻止保存，彻底避免产生无响应的空快捷键条目。

### 3. 录屏音频开箱默认策略统一 (#76, @yuyanliu1988-sketch)
- **系统声音默认开启、麦克风默认关闭**：将全链路录屏初始默认值统一为「默认开启系统声音、默认关闭麦克风（兼顾隐私保护）」，配合 v1.6.20 已落地的导演台演播室原生音轨同步播放，首次录屏即可开箱获得带声音的视频与演播室预览体验（已手动调整过音频开关的老用户将继续保留个人设置）。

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
