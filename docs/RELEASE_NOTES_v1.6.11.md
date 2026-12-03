# Tools3000 v1.6.11 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.11** (compared against **v1.6.9**; supersedes `v1.6.10` which was locked without binaries under GitHub Immutable Releases). This release delivers a comprehensive cross-hardware memory & performance overhaul with a live transparent Memory Policy dashboard, a major QuickSwitch (`Alt+Tab`) responsiveness and conflict-free upgrade, a refined painter's palette custom color entry, and a pixel-accurate fix for zero-radius screenshot beauty shells.

1. **Deep Cross-Hardware Memory & Performance Overhaul + Live Memory Policy Dashboard**
   - **Dramatically Lighter Startup & Idle Footprint**: Cold-start private memory drops by nearly 80% with zero shared GPU memory at boot and zero idle WebView processes sitting in the background; idle memory after heavy multi-feature use drops by over half and shared VRAM by over 80%.
   - **Automatic Hardware-Aware Adaptation**: Automatically adapts retention timers, disk flushing, and GPU rendering across 8GB / 16GB / 32GB+ RAM tiers, SSD vs. HDD/hybrid drives (avoiding forced pagefile churn on mechanical disks), Windows 10 / 11 / RDP sessions, and dual-GPU laptops (preferring low-power integrated graphics for overlays and the image viewer). Clipboard history now loads lightweight thumbnails in the list while preserving lossless originals for preview and paste.
   - **Transparent Live Memory Policy Page**: Upgraded `Settings -> System -> Memory Policy` with a 4-card real-time hardware profile banner and live effective budgets across all 6 memory layers, synchronized across all 8 UI languages.
2. **Native-Feel QuickSwitch (`Alt+Tab`), Zero-Flicker Instant Switching & Conflict-Free Hotkeys** *(#53, thanks to `@fxzou`)*
   - **Zero-Flicker `< 5ms` Ping-Pong Switching (120ms Delayed UI Reveal)**: Quick taps of `Alt+Tab` or same-app `Alt+\`` now switch directly between your two most recent windows in milliseconds without flashing the switcher panel. Holding `Alt` longer than 120ms smoothly opens the live preview panel for multi-window browsing. Window order tracks true foreground recency and is no longer disrupted by Always-on-Top windows.
   - **Rock-Solid Hold-Alt Continuous Cycling & One-Handed `Space` Confirm**: Holding `Alt` and tapping `Tab` repeatedly reliably steps through windows and commits immediately on releasing `Alt`. Press `Space` when the search box is empty (or while holding `Alt`) to confirm one-handedly with your left hand, while preserving `Space` as a multi-word filter separator and keeping CJK IME composition intact.
   - **Zero Cross-Hotkey Conflicts**: Rapid back-and-forth `Alt+Tab` / `Alt+\`` switching no longer falsely triggers `Double+Alt` hotkeys, and active QuickSwitch sessions cleanly yield `Alt+Space` Search, QuickLook Space preview, and unfocused Clipboard navigation.
3. **Screenshot Beauty Shell Color Fix & Minimalist Painter's Palette Entry**
   - **Zero-Radius Beauty Shell Color Fidelity Fix** *(#52, thanks to `@NuomiSeek`)*: Fixed an issue where enabling Screenshot Beauty Shell with `0px` (sharp corners) or very small corner radius applied a semi-transparent shell-colored tint over the captured image. Exported, copied, and pinned screenshots now preserve 100% original pixel colors at every corner radius.
   - **Minimalist Painter's Palette Custom Color Icon**: Replaced the ringed `+` custom color button with a crisp, immediately recognizable painter's palette icon featuring four jewel-tone color dots, aligned as a matching rounded square inside style popovers with a non-overlapping hover tooltip and cleanly separated on the right side of compact toolbars.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.11-Setup.exe` / `Tools3000-v1.6.11-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.11**（以已正式发布的 **v1.6.9** 为对比基线；完整替代因 GitHub 不可变发行版锁定而未挂载安装包的 `v1.6.10`）。本版本带来全栈跨硬件内存与性能深度瘦身、透明直观的实时「内存策略」看板、快速切窗（QuickSwitch）零闪屏瞬切与全快捷键防冲突升级、截图美化外壳直角偏色修复，以及自定义颜色入口画家调色盘焕新。

### 1. 全栈跨环境内存性能深度瘦身与实时「内存策略」看板
- **冷启动与闲置占用断崖式下降**：优化启动初始化与多窗口生命周期回收机制，冷启动私有内存降低近 80%，开机共享显存归零且不再常驻空闲浏览器内核进程；全功能使用后静置内存占用降低超一半、共享显存降低 83% 以上，全天挂机更加轻盈无感；
- **全硬件环境自适应保护**：自动识别 8GB / 16GB / 32GB+ 内存、SSD 与机械硬盘/混合盘（机械盘下智能防换页与宽容保活，避免冷重载抖动）、Windows 10 / 11 / 远程桌面以及双显卡笔记本（轻量悬浮特效与看图器优先低功耗核显，不轻易唤醒独显）；剪贴板列表图片支持轻量缩略图极速渲染，预览与粘贴保持原图无损；
- **主界面「内存策略」页升级为实时透明看板**：在 `设置 -> 系统总控 -> 内存策略` 顶部新增当前电脑硬件自适应档案（内存档位、存储介质、系统环境、显卡与 AI 推理路由），全面透明展示各模块当前真实生效的内存回收与保活参数，同步校准 8 国语言说明与设置搜索索引。

### 2. 快速切窗（QuickSwitch）零闪屏瞬切与全局零冲突升级（#53，感谢 `@fxzou`）
- **120ms 延迟显窗，极速 `< 5ms` 零闪屏来回切窗**：短按 `Alt+Tab` 或同应用切换 `Alt+\`` 并在 120ms 内松开 `Alt` 时，跳过切窗面板显隐直接毫秒级切至上一个窗口，彻底告别高频来回切窗时的界面闪烁；按住 `Alt` 超过 120ms 再平滑展开实时预览面板供多窗挑选；切窗顺序严格遵循真实最近使用顺序，不再被置顶窗口打乱；
- **丝滑原生连续切窗与左手单手空格确认**：全面加固按住 `Alt` 连续轻按 `Tab`、松开 `Alt` 即刻切换的原生连贯手感，避免极端场景下切换卡滞；打开切窗后在搜索词为空或按住 `Alt` 时可直接按 `Space` 单手确认切窗，输入关键词筛选时依然保留空格分隔多词与中文输入法候选选字；
- **彻底根治跨快捷键误触与抢键**：连续快速按 `Alt+Tab` / `Alt+\`` 来回切换窗口时不再误触「双击 Alt」等自定义热键；切窗过程中 `Alt+Space` 全局搜索、空格快速预览及剪贴板导航自动礼让，彻底零冲突。

### 3. 截图美化外壳直角滤镜修复与画家调色盘焕新
- **修复截图美化外壳直角/微圆角表面覆盖彩色滤镜问题**（#52，感谢 `@NuomiSeek`）：彻底修复开启截图美化外壳且将圆角半径设为 `0`（直角）或极小圆角时，截图画面被叠上一层半透明外壳底色的问题；导出、复制与贴图在任意圆角下均 100% 保持原图准确色彩；
- **截图自定义颜色入口升级为极简画家调色盘**：将原多重圆环与居中 `+` 升级为辨识度更高的极简线性画家调色盘图标（配 4 颗原色颜料微点），属性色卡微面板中统一为整齐圆角方格并补齐无遮挡悬停提示，二级单色工具栏将调色盘移至最右侧并以竖线清晰分隔。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.11-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.11-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.11-Setup.exe` | `9149e26cbd90a79431b35c3a7ede8752e15510bd987704daeae4cc20edd61cad` | [VirusTotal 查验](https://www.virustotal.com/gui/file/9149e26cbd90a79431b35c3a7ede8752e15510bd987704daeae4cc20edd61cad) |
| `Tools3000-v1.6.11-win-x64-portable.zip` | `de995b07198165c8b36d7171520847476a177ca42f569bd4afc3045bc642dd11` | [VirusTotal 查验](https://www.virustotal.com/gui/file/de995b07198165c8b36d7171520847476a177ca42f569bd4afc3045bc642dd11) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.11-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
