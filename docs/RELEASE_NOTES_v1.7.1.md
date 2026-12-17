# Tools3000 v1.7.1 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.1** (compared against **v1.7.0**). This quality & productivity release delivers one-click multi-device manual cloud sync with end-to-end encrypted LLM API key portability, major usability upgrades to Clipboard History (unfocused hover wheel scrolling, independent single/split-pane auto-resizing, and out-of-window hover zoom preview), multi-pin stacking & independent Always-on-Top toggles, HDR capture & full-screen HUD clarity fixes, WindowKit Focus Border Z-order & edge-clamping repairs, reliable per-app browser mouse gestures, and comprehensive 16-language localization across all built-in data presets:

1. **Clipboard History: Unfocused Hover Scroll, Adaptive Single/Split Width, Hover Quick Preview & Viewer Respect** *(Thanks to [@JuiceClaire](https://github.com/JuiceClaire) in [#277](https://github.com/yuan278501381/Tools3000/issues/277) and [@runoober](https://github.com/runoober) in [#159](https://github.com/yuan278501381/Tools3000/issues/159) & [#160](https://github.com/yuan278501381/Tools3000/issues/160))*
   - **Unfocused Hover Wheel Scrolling & Modern 3-State Scrollbar**: Mouse wheel scrolling now works immediately when hovering over the Clipboard History list even while the popup is unfocused, paired with a crisp 3-state custom-drawn scrollbar (subtle resting rail, expanded hover/drag thumb, instant click-to-jump).
   - **Independent Single-Pane & Split-Pane Auto-Resizing**: Toggling the right detail pane now smoothly expands or collapses the window between independently remembered Single-Pane (`420 DIP` default) and Split-Pane (`760 DIP` default) widths while clamping cleanly inside monitor work areas.
   - **Out-of-Window Hover Quick Preview Popup**: Hovering over large images, tall scrolling captures (top-crop preview with soft fade), long text snippets, or multi-file entries opens a crisp, zero-focus Direct2D/WIC preview card outside the clipboard window (`Single-Pane Only` / `Always` / `Off`), releasing decoded buffers immediately on hide.
   - **Strict Respect for Built-In Picasa Viewer Toggle**: When the built-in Picasa Image Viewer is disabled, double-clicking or opening clipboard images routes directly to your system default image viewer instead of forcing the built-in viewer.

2. **One-Click Multi-Device Manual Sync, Encrypted LLM API Key Portability & Forward/Backward Compatibility** *(Thanks to [@wanchayuxia-prog](https://github.com/wanchayuxia-prog) in [#94](https://github.com/yuan278501381/Tools3000/issues/94))*
   - **One-Click Manual Sync & Smart Direction Detection**: Added **Sync Now**, **Pull Latest**, and **Check Status** controls inside the Cloud Sync panel. Freshly installed PCs default to pulling existing cloud snapshots instead of accidentally overwriting them, and concurrent modifications on two machines surface a clear side-by-side resolution banner.
   - **Transparent Granular Coverage & Encrypted LLM API Key Sync**: Clearly surfaces all synchronized configuration domains (Appearance & preferences, Mouse gestures & per-app rules, Default window sizes & pin scale, Selection & quick web search engines, Workflows & Super Panel, Text Expander snippets, Translation history/vocabulary, and WindowKit layouts). Added an opt-in switch to securely sync Translation/VLM OCR LLM API keys — strictly gated behind AES-256-GCM end-to-end encryption and automatically re-wrapped with the target PC's Windows DPAPI on restore without ever exposing plaintext or damaging local keys.
   - **Controlled Deep-Merge & Schema Compatibility**: Restores now perform controlled deep-merging (preserving newly introduced settings on newer versions while updating rule lists cleanly and optionally keeping machine-local save paths) and enforce Additive-Only `minReaderVersion` compatibility for seamless upgrades across future versions.

3. **Screen Capture, HDR Parity, Full-Screen HUD Clarity & Pin Window Stacking / Always-on-Top** *(Thanks to [@x0342](https://github.com/x0342) in PR [#276](https://github.com/yuan278501381/Tools3000/pull/276), [@fiveiiii](https://github.com/fiveiiii) in [#240](https://github.com/yuan278501381/Tools3000/issues/240), and [@hbzyb](https://github.com/hbzyb) in [#204](https://github.com/yuan278501381/Tools3000/issues/204))*
   - **HDR Capture Base Sync & Full-Screen HUD Clarity**: Merged community PR `#276` synchronizing HDR capture base bitmaps with Feishu SDR color regression coverage, completed `GdiFlush`/HDR synchronization across capture paths, hardened `PinGroupBar` teardown against deadlocks, and fixed the full-screen capture/recording shortcut HUD erroneously fading dim.
   - **Multi-Pin Drag Stacking & Independent Always-on-Top Toggle**: Fixed dragging an earlier pin across a newer pin causing the dragged pin to slip underneath and breaking the active glow border along the overlap; added a per-pin **Always on Top** toggle (right-click menu and `P` / `Ctrl+P`) so individual pins can drop into the normal window Z-order on demand.

4. **Browser Per-App Mouse Gestures, WindowKit Focus Border Reliability & 16-Language Preset Localization** *(Thanks to [@micowisp](https://github.com/micowisp) in [#189](https://github.com/yuan278501381/Tools3000/issues/189))*
   - **Browser Mouse Gesture Persistence & Smart Scroll**: Fixed per-app browser gesture profiles (e.g. Microsoft Edge / Chrome) losing edits or failing after restart via atomic single-transaction rule persistence and cache invalidation; newly created browser profiles now default `U`/`D` to Scroll to Top / Bottom with address-bar-focused wheel-pulse fallback.
   - **WindowKit Focus Border & Always-on-Top Border Rendering**: Fixed the active window Focus Border being occluded along one edge by lower neighboring windows (such as WeChat overlapping File Explorer), fading into dark bottom window shadows, or clipping at monitor/taskbar edges through per-edge work-area layout clamping, atomic `SWP_SHOWWINDOW | SWP_NOOWNERZORDER` positioning, and automatic Z-order self-healing.
   - **Comprehensive 16-Language Preset Localization & Automated Gate**: Built-in mouse gesture names/descriptions, screen gesture HUD labels, Super Panel presets, Clipboard Hover Preview captions, To Do default groups, and Translator badges now localize dynamically across all 16 languages — seamlessly upgrading existing `config.json` presets while preserving custom user names — backed by an upgraded 9-layer automated i18n CI gate.
   - **Official `dl.tools3000.org` Streaming Download Mirror**: Launched an official zero-cost streaming mirror for faster update downloads with full SHA-256 and Authenticode signature verification.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.1-Setup.exe` / `Tools3000-v1.7.1-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.1**（以已正式发布的 **v1.7.0** 为对比基线）。本次版本聚焦高频日常体验打磨与社区实测反馈闭环，带来**剪贴板悬停滚轮/单双栏自适应伸缩/窗外悬停预览、多设备一键手动同步与加密大模型密钥跨机迁移、HDR 截图与全屏 HUD 清晰度修复、双贴图拖动层级与独立置顶开关、浏览器单应用手势持久化、WindowKit 焦点边框四边完整贴合**，以及**全仓 16 国语言深度收口**：

### 1. 历史剪贴板全面进化：无焦点悬停滚轮、单双栏自适应伸缩、窗外放大预览与看图器开关尊重（感谢 [@JuiceClaire](https://github.com/JuiceClaire) [#277](https://github.com/yuan278501381/Tools3000/issues/277)、[@runoober](https://github.com/runoober) [#159](https://github.com/yuan278501381/Tools3000/issues/159) / [#160](https://github.com/yuan278501381/Tools3000/issues/160)）
- **无焦点悬停滚轮与现代三态滚动条**：剪贴板窗口在未获焦状态下，鼠标移至列表区域直接滚动滚轮即可顺滑翻阅历史记录；同步升级细腻的三态自绘滚动条（静止微显、悬停加宽、点击直跳）。
- **单栏/双栏独立自适应宽度伸缩**：切换右侧详情栏显隐时，剪贴板窗口自动在独立记忆的**单栏宽度**（默认 420 DIP）与**双栏宽度**（默认 760 DIP）间平滑伸缩，并自动贴合显示器工作区不越界。
- **窗外无焦点悬停放大预览浮窗**：鼠标悬停在大图、超长竖图（首屏高清裁切 + 柔和渐隐提示）、长文本或多文件卡片上时，自动在剪贴板窗外展开纯原生 D2D/WIC 高清无焦点预览浮窗（支持设置「仅单栏模式 / 始终开启 / 关闭」），隐藏即刻释放缓冲零常驻内存。
- **严格尊重内置 Picasa 看图器开关**：当用户关闭内置 Picasa 看图器模块时，在剪贴板双击或打开图片严格交由系统默认看图应用打开，不再强制拉起内置看图器。

### 2. 云同步跃升：一键手动同步、全细项透明覆盖、加密 API 密钥跨机迁移与前后向兼容（感谢 [@wanchayuxia-prog](https://github.com/wanchayuxia-prog) [#94](https://github.com/yuan278501381/Tools3000/issues/94)）
- **多设备一键手动同步与智能方向判别**：在云端同步面板顶部新增醒目的**「立即手动同步」**、**「拉取云端最新」**与**「检查状态」**按钮；智能比对本机配置指纹与云端快照，新装电脑首次同步优先拉取保护云端历史配置不误覆盖，双端并发改动时弹出清晰双键横幅由你决定覆盖方向。
- **同步细项透明化与大模型 API 密钥安全跨机重封装**：直观呈现跨设备同步覆盖的全部细项（外观与偏好、鼠标手势与多应用规则、默认窗口尺寸与贴图缩放、划词与快捷搜索引擎、动作流与超级面板、文本扩展短语库、翻译历史与生词本、WindowKit 分屏与规则）；新增可选**「同步翻译/OCR 大模型 API 密钥」**开关——强制绑定 AES-256-GCM 端到端加密（明文导出绝不携带密钥），还原至目标电脑时自动以本机 Windows DPAPI 重新封装落盘，且绝不破坏目标机本地已有密钥。
- **受控深度合并与版本前后向兼容**：还原配置升级为受控深度合并（旧快照恢复到新版绝不抹除新版新增功能键，默认保留目标机本地专属绝对保存目录防跨盘符覆盖，同时正常同步默认窗口尺寸与全部规则列表），并通过 `minReaderVersion` Additive-Only 协议保障未来跨版本平滑兼容读取。

### 3. 截图、HDR 色彩同步、全屏 HUD 清晰度与贴图层级 / 独立置顶开关（感谢 [@x0342](https://github.com/x0342) PR [#276](https://github.com/yuan278501381/Tools3000/pull/276)、[@fiveiiii](https://github.com/fiveiiii) [#240](https://github.com/yuan278501381/Tools3000/issues/240)、[@hbzyb](https://github.com/hbzyb) [#204](https://github.com/yuan278501381/Tools3000/issues/204)）
- **HDR 截图同步与全屏 HUD 清晰度修复**：合入社区 PR `#276` 同步 HDR 截图底图并补齐飞书 SDR 配色回归测试，补全抓屏链路 `GdiFlush`/HDR 同步与 `PinGroupBar` 析构防死锁，修复全屏截图与录屏快捷键 HUD 误淡隐发灰看不清的问题。
- **双贴图拖动层级/光边修复与独立「始终置顶」开关**：根治先后截取两张贴图时，拖动旧贴图滑过新贴图表面被压盖以及重叠处激活光边断裂的问题；每张贴图新增独立的**「始终置顶」**开关（右键菜单与 `P` / `Ctrl+P` 快捷键），支持随时取消置顶退回普通窗口层与其他软件自由叠放。

### 4. 浏览器单应用手势修复、WindowKit 焦点边框完整渲染、16 国语言全仓收口与加速镜像（感谢 [@micowisp](https://github.com/micowisp) [#189](https://github.com/yuan278501381/Tools3000/issues/189)）
- **浏览器单应用手势持久化与智能滚顶/滚底**：修复为 Edge / Chrome 等浏览器添加单应用手势规则后编辑不生效或重启失效的问题（原子单事务持久化与缓存失效），新建浏览器专属配置集自动预置 `U`/`D` 回到顶部/滚动到底部，并新增地址栏获焦时的网页滚轮脉冲兜底。
- **WindowKit 活动窗口焦点边框（Focus Border）与置顶边框修复**：彻底解决微信等窗口与后方文件资源管理器重叠时单侧焦点边框被下层窗口遮挡显示不全、底边落入深色阴影发灰以及贴靠屏边/任务栏裁切的问题，引入显示器工作区逐边贴齐布局求解、原子 `SWP_SHOWWINDOW | SWP_NOOWNERZORDER` 定位与 Z-Order 掉层即时自愈。
- **全仓 16 语种预设动态翻译与 9 重防漏门禁**：全面收口切换 English 及其他海外语种后的中文残留问题——内置鼠标手势规则表与屏幕实时手势 HUD、超级面板预设、剪贴板悬停预览浮窗、To Do 默认分组与翻译工作台均实时呈现 16 国母语（无缝兼容老用户已有 `config.json` 且保留自定义名称），并将后端数据预设与视图裸中文检测升级为 9 重自动化 CI 门禁永久护航。
- **官方 `dl.tools3000.org` 流式加速下载镜像**：上线零成本官方流式加速镜像，显著提升国内更新下载速度，同步维持官方 `SHA256SUMS.txt` 与数字签名零信任强校验。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.1-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.1-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.1-Setup.exe` | `dd92a21333ba81bbb888dc8f9ebc2852dca92aa0776dd78de818a8e75b0eef6e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/dd92a21333ba81bbb888dc8f9ebc2852dca92aa0776dd78de818a8e75b0eef6e) |
| `Tools3000-v1.7.1-win-x64-portable.zip` | `fcfde23781deea04b7857b0f8f2fefbfb511a790966a34fe9e9a0f905e7b953b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/fcfde23781deea04b7857b0f8f2fefbfb511a790966a34fe9e9a0f905e7b953b) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.1-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
