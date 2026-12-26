# Tools3000 v1.7.22 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.22** (compared against **v1.7.21**). Leading this release is a brand-new capability rarely seen in screenshot tools: **Non-Destructive Screenshot Re-Annotation & Outward Canvas Expansion (`#464`, @sean12591)**, alongside a **To Do Overview cockpit & smart grouping upgrade**, **7-domain contextual hotkey panorama with navigation return stack (`#511`, @Baisbt)**, **pure-offline automatic light/dark theme scheduling (`#535`, @ttbadr)**, **real GPU hardware recording (`#536`, @MohannedElfatih)**, **per-rule fullscreen remapping exemption (`#537`, @MohannedElfatih)**, **actionable hotkey conflict advisor (`#538`)**, **crash-proof out-of-process document content search (`#540`)**, **custom language pack self-healing (`#534`)**, **opt-in Beta channel & staged rollout**, and **subtle offline seasonal accents**:

1. **New Feature: Non-Destructive Screenshot Re-Annotation, Outward Canvas Expansion & Unified Translucent Glass (`#464`, @sean12591)**
   - **Edit Already-Annotated Screenshots Anytime - No More Starting Over**: Spotted a misplaced arrow, a typo in a callout, or an off-target mosaic right after sending a screenshot? Tools3000 now automatically keeps the clean original image alongside editable vector layers whenever you deliver an annotated screenshot, with bounded automatic storage cleanup.
   - **One-Click Re-Annotate Directly from Clipboard History**: Open **Clipboard History** and click **Re-Annotate** (pencil icon) from the card hover action bar, item right-click menu, or preview toolbar (note editing now uses a distinct paper-and-pen icon). Every previous rectangle, arrow, text box, step badge, or mosaic reopens in place as a live editable object - move, resize, edit text, or delete individual marks cleanly without touching the underlying image.
   - **Expand Transparent Canvas Outward with GPU-Accelerated Smoothness**: Drag any of the 8 selection handles outward inside the transparent modeless editor to add transparent whitespace around your image for extra notes or arrows (while still letting you click outside to work freely in other windows). Powered by hardware-accelerated GPU transparent composition for fluid high-refresh-rate dragging even on large 4K canvases.
   - **Unified Translucent Frosted Glass Across Capture & Recording**: Recalibrated frosted glass refraction, crisp soft shadows, and readability across the capture toolbar, recording selection dock and bar, long-capture studio, collage bar, scroll-capture control bar, and recording indicator.

2. **To Do Overview Cockpit & Cross-List Smart Grouping Upgrade**
   - **Zero-Clutter Topbar Overview Cockpit (`Overview`)**: Added an `Overview` toggle beside `Import` (preserving full sidebar space for your project/client lists) featuring a complete dual-zone Bento counter bar - **4 global posture cards** (`All Active`, `In Progress / Attention`, `Unscheduled`, `Completed`) alongside **5 complete timeline cards** (`Overdue`, `Today`, `Tomorrow`, `Next 7 Days`, `Future`) under a clickable `Planned` group header.
   - **Live Multi-Perspective Grouping & Inline Action**: Click any card to instantly filter and group tasks by **List / Client**, **Timeline Bucket**, or **Work State**, collapse empty zero-task lists cleanly, check off tasks, toggle **My Day**, or slide open the full detail pane in place with instant counter updates.
   - **Unified Cross-List Metadata & Smart List Upgrades**: Every cross-list smart view (`My Day`, `Important`, `Planned`, `All Tasks`, `Completed`, `Overview`) now consistently displays each task's **List / Client badge**, **step progress (`done/total`)**, and **due date with weekday / exact overdue days**; `Planned` now folds cleanly across all 5 timeline buckets (including `Future`), and `All Tasks` supports scheduled-first client grouping.

3. **7-Domain Hotkey Panorama & Anti-Disorientation Return Stack (`#511`, @Baisbt)**
   - **Global vs. Contextual Hotkeys Panorama**: Upgraded **Hotkeys** into a clean layered view (`Global Hotkeys` by default + collapsible 7-scene `In-App Shortcuts` covering 70 verified shortcuts across Capture, Pin, Search, Clipboard, To Do, Picasa Viewer, and QuickLook, clearly distinguishing editable bindings from built-in references), while the top search box searches both layers simultaneously with scope badges.
   - **Direct Jump to Module Settings & Universal Return Stack**: Every hotkey row now offers a one-click jump to its owning settings page and sub-tab; jumping shows a gentle `Back to Hotkeys` return banner that restores your exact prior tab, filter, and search query.

4. **Pure-Offline Automatic Light/Dark Theme Scheduler with Registry Safety Guard (`#535`, @ttbadr)**
   - **Schedule & Offline NOAA Sunrise/Sunset Switching**: Added an opt-in (off by default) collapsible scheduler card under **General -> Appearance** supporting fixed daily schedules or pure-offline NOAA astronomical sunrise/sunset calculation (16 built-in cities + custom coordinates + `±60 min` offset, with safe polar day/night fallback - zero network calls, zero IP lookup, zero OS location prompts).
   - **Explicit Registry Confirmation & Lossless Snapshot Rollback**: Defaults to zero-intrusion **Tools3000 Only**; switching to **Windows System & Apps** or **Windows Apps Only** prompts an explicit confirmation dialog before modifying Windows theme registry keys, warns when Windows 11 taskbar accent color is enabled (offering one-click switch to **Windows Apps Only**), and automatically backs up and restores your exact prior system mode, app mode, taskbar accent color, and Tools3000 theme when disabled or switched back. Automatically defers during fullscreen apps or recording and calibrates on wake.

5. **Custom Language Pack Mixed-Language Self-Healing (`#534`)**
   - **Official Simplified Chinese Native Catalog & Runtime Self-Healing**: Shipped a verified native Simplified Chinese catalog so exported language packs are 100% authentic Chinese with zero untranslated English placeholders. Existing users with older custom overrides self-heal automatically while preserving all valid custom translations.
   - **One-Click Restore Banner**: When a custom pack overrides an official language, General settings shows a clear notice banner with one-click **Restore Official Translation**.

6. **Opt-In Beta Channel, Zero-PII Staged Rollout & Restrained Open-Source Support**
   - **Opt-In Beta Channel & Pre-Upgrade Safety Backup**: Added an optional **Receive Beta / Pre-Release Updates** toggle (off by default, with clear confirmation and `[BETA]` tray/About badges), automatic pre-upgrade config backup with one-click folder access, smooth graduation back to Stable, and zero-PII local rollout bucketing with rapid cloud kill-switch protection.
   - **Restrained GitHub Star Support**: Added an unobtrusive, offline-gated open-source Star reminder (only after 14+ days of active use, suppressed for 7 days after any error or bug report, capped at 2 lifetime appearances).

7. **Subtle Offline Ambient Glass Seasonal Accents (Capture Toolbar & Global Search Bar)**
   - **Minimalist Ambient Glass Craft**: Added purely offline calendar-driven seasonal ambiance (Christmas / culturally neutral Winter Snow, New Year, Spring Festival, Mid-Autumn) rendered strictly inside panel edges as feather-soft luminous rim glows and subtle corner frost/sparkle accents (zero cartoon stickers, 100% click-through, zero idle GPU cost on the capture toolbar, Dark/Light + 5-material + RTL support, and instant one-click toggle off).

8. **Per-Rule Fullscreen Exemption for Keyboard Remapper (`#537`, @MohannedElfatih)**
   - **Granular Fullscreen Whitelist with Zero Regression**: Global remapping rules continue to yield automatically inside fullscreen games by default; users can now toggle **Stay active in fullscreen apps** per individual rule (for example, keeping media keys active while gaming) via a one-click shield toggle or the rule editor (with an explicit focus-switch warning if paired with launching an external app). Per-app rules bound to a specific executable now stay active automatically when that app runs fullscreen.

9. **Dual-Track Real GPU Hardware Recording & Honest Encoder Reporting (`#536`, @MohannedElfatih)**
   - **Native Windows D3D11 Media Foundation + FFmpeg Discrete GPU Hardware Encoders**: Added a zero-dependency native Windows D3D11 + Media Foundation hardware H.264/HEVC encoding backend (GPU BGRA-to-NV12 conversion with synchronized 48 kHz stereo AAC audio) alongside FFmpeg NVENC / AMF / QSV hardware codecs.
   - **Eliminated False Hardware Reporting & Live Capability Badge**: Fixed `h264_mf` software fallback falsely reporting hardware encoding; Settings -> Capture & Recording now shows your verified real GPU hardware encoder or honestly indicates CPU software fallback (`libx264`).

10. **Actionable Hotkey Conflict Advisor & Per-Hotkey Force Hook Override (`#538`)**
    - **Suspected Occupant Identification & Smart Alternatives**: When an external hotkey conflict occurs, Hotkeys identifies the likely occupying running app (such as WeChat, QQ, NVIDIA Overlay, PowerToys, Snipaste, or Windows reserved shortcuts) and suggests up to 3 verified conflict-free replacement shortcuts that preserve your primary key muscle memory.
    - **Opt-In Per-Hotkey Force Hook Override**: Conflicted hotkeys can now be explicitly overridden via a low-level keyboard hook while still obeying fullscreen bypass, remote desktop suspension, recording pause, and safety guardrails - with one-click restoration back to standard registration.

11. **Out-of-Process Document Content Search Isolation (`#540`), Dialog Default (`#455`, @hbzyb) & Codebase Hygiene**
    - **Crash-Proof Document Content Search (`#540`)**: Isolated Windows and third-party COM `IFilter` extraction into a short-lived sandboxed worker process with automatic poison-file circuit breaking and pure-memory `.eml` / encrypted document handling, preventing faulty third-party document parsers from crashing the background search service.
    - **Less Intrusive Dialog Default (`#455`, @hbzyb) & Cleaner Builds**: **Type to Search in File Dialogs** now defaults to off for fresh installs with clearer wording (existing user preferences preserved), and unused legacy code was cleaned up across native and Rust modules.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.22-Setup.exe` / `Tools3000-v1.7.22-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.22**（以已发布的 **v1.7.21** 为对比基线）。本次版本重磅带来全新功能——**已标注截图无损原位二次编辑与透明画布外扩（`#464`，感谢 @sean12591）**，并同步交付 **To Do 待办汇总驾驶舱**、**7 大场景快捷键全景与防迷失返回栈（`#511`）**、**纯离线自动深浅色切换与注册表安全防线（`#535`）**、**录屏真实 GPU 硬编双轨架构（`#536`）**、**键盘映射全屏单条精准豁免（`#537`）**、**快捷键冲突溯源与强制接管（`#538`）**、**文档内容搜索进程外防崩隔离（`#540`）**、**自定义语言包中英混排自动自愈（`#534`）**、**可选 Beta 通道与灰度熔断升级** 以及 **极简微晶节日点缀**：

### 1. 重磅新功能：已标注截图无损原位二次编辑、透明画布外扩与全家族透光玻璃（`#464`，感谢 @sean12591）
- **画完发出的截图还能“反悔重改”，彻底告别重截重画**：平时截完图画好框线、箭头、文字、序号或马赛克发出去之后，突然发现箭头指偏了、文字写错了、马赛克打歪了，或者想补充几句说明却发现画面太挤？现在无需重新截图——只要通过 Tools3000 完成带标注的截图交付，系统会自动静默保留纯净原图与完整可编辑矢量图层（自动管理空间上限，零额外负担）。
- **历史剪贴板三入口一键「重新标注」，所有历史笔迹原地复活**：打开 **历史剪贴板**，在图片卡片右上角悬停操作条、条目右键菜单或右侧详情预览栏中，点击铅笔图标 **「重新标注」**（原「编辑备注」已升级为纸张+铅笔图标清晰区分），即可原位还原之前的所有标注图层——每一处方框、箭头、文字、序号与马赛克都可自由拖移、缩放、修改文案或单独删改，完全不破坏底层原图。
- **支持向外拖动扩展透明留白画布 + GPU 硬件丝滑跟手**：重新标注直接复用原生透明浮层编辑器（支持非模态操作，点击外部可照常切去其他窗口），按住选区四边或八向手柄即可向外自由扩展透明留白画布，方便在图外加长段批注与引出说明；底层全面升级至 GPU 硬件透明合成管线，大尺寸画布外扩拖拽依然丝滑跟手。
- **全家族浮层工具栏通透微晶玻璃统一**：同步重校截图主/副工具栏、录屏选区栏与顶部模式切换栏、长图精修工作台、拼图浮条、长截图控制栏与录屏悬浮条的光学磨砂透光层次与柔和阴影，明暗背景下观感清透立体一致。

### 2. To Do 原生「待办汇总」驾驶舱与跨清单智能视图全面补强
- **顶栏一键进入「汇总」驾驶舱（零挤占左侧客户清单区）**：在待办顶部 `导入待办` 左侧新增克制 **`汇总`** 切换按钮，采用完备闭合的 **「左 4 全局大盘 | 右 5 完整时间轴」双区数字卡**——左侧聚合 `全部待办 / 进行中与关注 / 无排期待办 / 已完成`，右侧在可点击的 `已计划` 组头下完整呈现 `已逾期 / 今天 / 明天 / 一周内 / 未来` 5 段排期，远期里程碑永不遗漏。
- **多视角折叠分组与原位实操**：点击任意数字卡即刻联动下方列表，支持一键在 **按客户清单分组 / 按时间分段 / 按进度状态** 之间切换，自动收纳 0 待办的沉睡清单；每条任务均支持直接勾选完成、标星、一键加入「我的一天」或点开右侧详情栏改备注、附件、子步骤与记账本，顶部数字实时同步无闪烁。
- **全部现有跨清单视图补齐三要素与分组能力**：在「我的一天 / 重要 / 已计划 / 全部任务 / 已完成 / 汇总」中统一补齐 **所属客户/清单微胶囊 + 子步骤进度 + 含星期几与精准逾期天数的到期日**；「已计划」升级为完整 5 段（含「未来」）可折叠时间轴，「全部任务」支持有排期优先的按客户清单折叠分组。

### 3. 7 大场景快捷键全景与设置中心通用防迷失返回栈（`#511`，感谢 @Baisbt）
- **分层不刷屏 + 搜索全量穿透**：**快捷键一览** 默认聚焦清晰的「全局热键」视图，顶部可一键切入按 7 大场景折叠的「功能内快捷键」全景目录（覆盖截图、贴图、全局搜索、历史剪贴板、待办、Picasa 看图器与 QuickLook 共 70 条实证快捷键，明确区分可自定义改键与内置速查）；在顶部搜索框输入关键词或按键组合（如 `Ctrl++`）时自动穿透全局与全部 7 大场景并附作用域胶囊标注。
- **直达所属功能设置 + 通用防迷失返回条**：每条快捷键行尾新增直达所属模块设置页（及对应子页签）的快捷入口；跳转后目标页顶部自动浮现柔和的 **`返回 快捷键一览`** 返回条，一键返回并无损恢复跳转前的页签、筛选域与搜索词。

### 4. 纯离线定时与日出日落自动深浅色切换与注册表安全防线（`#535`，感谢 @ttbadr）
- **固定时段 & 纯离线 NOAA 天文日出日落**：在 `常规设置 -> 外观与材质` 下方新增默认关闭、可折叠的「定时与日出日落自动切换」设置卡，支持每日固定时间点或纯离线 NOAA 天文公式（内置 16 个国内外代表城市预设 + 手动经纬度 + `±60` 分钟偏移微调，高纬度极昼/极夜自动安全回退），全程 **零联网、零 IP 定位、零系统定位权限弹窗**。
- **零侵入默认 + 修改注册表前置弹窗确认 + 无损快照还原**：默认范围设为零侵入的「仅 Tools3000」；切换至「系统任务栏与应用 / 仅 Windows 应用」或立即应用前**强制弹窗明示即将读写的系统注册表项**（未确认绝不修改），检测到 Windows 11 开启任务栏主题色时主动提醒并提供一键改用「仅 Windows 应用」；开启前自动备份完整系统双轨模式、任务栏着色开关与软件主题，关闭自动切换或切回「仅 Tools3000」时自动无损还原。全屏游戏、观影或录屏期间自动延后，休眠唤醒立即校准。

### 5. 自定义语言包中英混排自动自愈与永久防线（`#534`）
- **官方简体中文原生真值词典 + 运行期自动自愈**：正式随包分发完整简体中文原生词典，彻底杜绝导出简体中文语言包时出现英文原键占位；对已安装了旧版覆盖包导致截屏工具栏中英混排的用户，升级后无需手动删包即可在运行期自动跳过英文原键毒化项并瞬间恢复纯正中文，同时 100% 保留用户合法自定义译文。
- **显性提示条与一键恢复官方原版**：当本地自定义语言包正在覆写当前官方语种时，常规设置顶部自动展示柔和提示条并支持一键恢复官方原版译文。

### 6. 可选 Beta 测试通道、零 PII 灰度熔断升级与克制开源致谢
- **公开可选 Beta 通道与防升级失败冷备份**：在 `关于` 与标准/高级 `常规设置` 新增默认关闭的「接收测试版（Beta）更新」开关（配 3 点风险确认与托盘/关于页 `BETA` 标识）；跨版本升级前自动冷备份配置文件并支持一键打开冷备目录；退订 Beta 后温和停留当前版本并在新正式版上线时优先自然毕业；全链路采用本地匿名盲分桶（种子永不出机）、云端紧急熔断与 Ed25519 验签保护。
- **开源社区克制 Star 引导**：仅在持续深度使用满 14 天且近期无异常/更新报错时，于关于页、设置画布底部与更新日志底部温和呈现，终身至多提醒 2 次且绝不弹窗打断。

### 7. 截图工具栏 & 全局搜索栏极简微晶节日氛围点缀
- **极克制、纯离线、零卡通贴纸的微晶玻璃氛围**：基于纯本地离线公历与 2024–2035 农历查表（零联网），在圣诞/冬日初雪（按语言文化自动中立适配）、元旦跨年、农历春节与中秋期间，严格于工具栏与搜索栏圆角内侧呈现羽化柔光顶棱与细腻边缘冰霜/星芒/祥云/弦月暗纹，100% 鼠标穿透、截图工具栏纯静态零持续 GPU 耗电，全面适配深浅双主题、5 档材质与 RTL 镜像，支持随时一键关闭。

### 8. 键盘映射全屏应用单条规则精准豁免（`#537`，感谢 @MohannedElfatih）
- **默认零回归 + 单条按需豁免 + 分应用自动生效**：全局键盘映射规则在全屏游戏中继续保持默认自动避让；现支持在规则列表右侧一键点击盾牌图标或在规则表单中为单条规则开启「全屏应用中仍生效」（例如游戏内按 `F6` 暂停/继续背景音乐），对「启动外部程序」类规则同步给出防切出提醒；已明确绑定特定进程的分应用专属规则在该应用全屏时自动生效，切入/切出全屏状态机自动重置杜绝粘滞卡键。

### 9. 录屏真实 GPU 硬编双轨架构与诚实能力展示（`#536`，感谢 @MohannedElfatih）
- **原生 D3D11 + Media Foundation 硬件编码 & FFmpeg 独立显卡硬编双轨**：新增纯 Windows 原生零外部依赖的硬件 H.264/HEVC 编码后端（GPU 零拷贝色彩转换并同步封装 48kHz 立体声 AAC 音轨，原生兼容 x64 与 ARM64），同时为 FFmpeg 补齐 AMD AMF 与 x64 NVIDIA NVENC / Intel QSV 硬件编码支持。
- **彻底根治伪报硬编 + 设置页真实状态展示**：修复软件回退时误报硬件编码的问题，在「截图与录屏 -> 录屏」展示经实机核验的可用 GPU 硬编通道或诚实提示使用 CPU 软编（`libx264`）。

### 10. 快捷键冲突溯源、智能推荐替代键与单条强制钩子接管（`#538`）
- **疑似占用软件识别 + 3 枚即刻可用替代键**：当全局热键发生外部冲突时，基于纯内存进程名快照与常见软件热键指纹库精准提示疑似占用方（微信、QQ、NVIDIA/AMD 浮层、PowerToys、Snipaste、Windows 系统保留键等），并结合实机探测智能推荐最多 3 枚保留主键肌肉记忆的无冲突替代快捷键，一键点击即可改绑生效。
- **单条显式强制钩子接管**：支持对顽固外部冲突的热键按条开启「强制钩子接管」，通过底层键盘钩子优先抢占触发，同时 100% 遵循全屏避让、远程桌面静音、录制暂停与安全护栏，并可随时一键恢复标准注册。

### 11. 文档内容搜索进程外防崩隔离（`#540`）、对话框默认调整（`#455`，感谢 @hbzyb）与代码清理
- **彻底根治文档内容搜索服务崩溃（`#540`）**：将系统与第三方文档解析器（COM `IFilter`）彻底迁出搜索主服务进程，改由受限隔离短命子进程承载，配套异常文件自动熔断与 `.eml`/加密文档纯内存安全通道，彻底杜绝第三方解析器异常击毙后台搜索服务。
- **降低新装打扰（`#455`，感谢 @hbzyb）与代码精简**：`打开/保存窗口中直接打字搜索` 新装默认改为关闭并优化为通俗中文说明（老用户已有配置完全保留）；全面清扫各原生模块冗余代码。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.22-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.22-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.22-Setup.exe` | `ea380e1530fe21f3dc90fe97c7fca8b7ba6afdd12ff86d4793ac458eea560487` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ea380e1530fe21f3dc90fe97c7fca8b7ba6afdd12ff86d4793ac458eea560487) |
| `Tools3000-v1.7.22-win-x64-portable.zip` | `3c57a818bf19f327b31432006679cb66095694aa62a0799e320f2325e2316866` | [VirusTotal 查验](https://www.virustotal.com/gui/file/3c57a818bf19f327b31432006679cb66095694aa62a0799e320f2325e2316866) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.22-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.22-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
