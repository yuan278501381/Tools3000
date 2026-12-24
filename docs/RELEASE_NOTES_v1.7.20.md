# Tools3000 v1.7.20 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.20** (compared against **v1.7.19**). This cloud-verified release restores full **GitHub Actions Transparent Build + Ed25519 Signed Manifest (`SHA256SUMS.txt.sig`) + SLSA Build Provenance** for seamless in-app upgrades, fixes **Workflow Shortcut & Drag-Trigger Recording** and **Quick Launch Drag-and-Drop**, unifies **Pin Zoom & Fold Cursor Anchor (Default)**, and redesigns the **In-App Feedback Composer** with **Short Screen Recording Attachment Support**:

1. **Cloud-Verified Release Pipeline & Seamless In-App Update Restoration**
   - **Official Ed25519 Signed Manifest & SLSA Attestation**: Built transparently on GitHub Actions runners with official `SHA256SUMS.txt.sig` signatures and SLSA Build Provenance, ensuring standard installer users upgrading from `v1.7.13`–`v1.7.18` update smoothly in-app with full cryptographic verification.
   - **Cloud-Only Release Guardrails**: Retired legacy local promotion publishing in favor of strict cloud-only production releases so future updates never ship without signed manifests.

2. **Workflow Shortcut & Drag-Trigger Silent Recording Fix**
   - **Reliable Keyboard Shortcut Capture (`Ctrl` / `Alt` / `Shift` & Double-Tap Modifiers)**: Added dedicated root focus tracking in Settings so clicking **Set Key** on any workflow card reliably focuses the recorder instead of silently dropping keystrokes, and added full `Double+Ctrl` / `Double+Alt` / `Double+Shift` support for inline workflow shortcuts.
   - **Mouse Gesture & Alt-Drag Isolation During Recording**: Entering keyboard or drag-trigger recording now automatically mutes global mouse gestures, region-drag hooks, mouse remaps, and WindowKit Alt-Drag (with crash-safe automatic restoration on cancel, blur, or disconnect), preventing gestures from hijacking `Alt+Right` or `Ctrl+Middle` during recording.
   - **Direct Drag-Trigger Access on Region-Capture Workflows**: Restored the **Set Drag** trigger slot directly beside **Set Key** on screen-region workflow cards so users can configure or inspect drag triggers at a glance without expanding the overflow menu.

3. **Quick Launch Full-Window File Drag-and-Drop Reliability**
   - **Eliminated Intermittent Drop Failures After Keyboard Invocation**: Resolved a framework input-modality bug where invoking Search by keyboard (`Alt+Space`) and immediately dragging a file from the desktop showed a drop cursor (`+`) yet silently ignored releasing the mouse unless the pointer moved inside the window first.
   - **Full-Window Drop Target, Visual Guide & Elevated UIPI Self-Healing**: Expanded external file drop handling to cover the entire Search window with a clear drop-target highlight and bottom guidance banner, preserved direct drop-to-category assignment, added clear status feedback and card pulse highlighting for duplicates or limits, and made the elevated UIPI `WM_DROPFILES` bridge self-heal whenever the window reactivates.

4. **Configurable Pin Zoom & Fold Anchor (Default: Follow Cursor)**
   - **Follow Cursor by Default Across Zoom & Folding**: Unified wheel zoom, fine `Alt+Wheel` zoom, keyboard/context-menu scale actions (`+` / `-` / `0` / presets), and folding into mini thumbnails (`Double-Click`, `M`, toolbar, context menu, middle-click) under a single **Pin Zoom & Fold Anchor** preference under *Settings -> Screen Capture -> Pin Live Text & Behavior*—defaulting to **Follow Cursor** (falling back smoothly to pin center when the cursor is outside the pin, with screen work-area clamping), while allowing one-click switching to **Pin Center** or **Top-Left**.

5. **Streamlined Feedback Composer & Short Screen Recording Attachments**
   - **Cleaner, Single-Screen Feedback Layout**: Consolidated the Feedback header into a single compact bar, removed the redundant banner stepper, collapsed the submission channel selector into one crisp toggle (defaulting to one-click zero-login relay with automatic progress tracking), and tucked optional reproduction steps & contact fields into a clean expandable row so the description and media tray stay immediately visible without scrolling.
   - **Attach Your Own Short Screen Recordings (`.mp4` / `.webm` / `.gif` / Animated `.webp`)**: In addition to up to 5 screenshots, you can now attach 1 short screen recording (`<= 5 MB`, total media `<= 8 MB`) via file picker, drag-and-drop, or `Ctrl+V` clipboard file paste—with animated GIF/WebP playing inline in GitHub Issues and MP4/WebM served with `Range` seeking via a zero-tracking watch page.

6. **Floating Dropdown Menu Overhaul (Settings & Translator)**
   - **Zero Layout Shift & Zero Sliced Rows**: Moved all long option selectors in Settings (Interface Language, UI Scale, OCR Language, Translation Languages, Search Default Category) onto a true top-level floating layer anchored to the trigger button—eliminating the awkward blank row expansion, keeping sibling rows stationary, snapping panel height to exact whole rows across 100%–200% DPI so the bottom item is never cut in half, and adding an always-visible slim scrollbar whenever the list overflows.
   - **Smart Upward Auto-Flip, Auto-Center & Full Keyboard Navigation**: Dropdowns automatically flip upward when opened near the bottom edge, center the active selection immediately on open, dismiss on any outside click, and support `Up` / `Down` / `Home` / `End` / `Enter` / `Space` / `Esc` navigation (with matching whole-row snapping and always-visible scrollbar applied to the standalone Translator language selector as well).

7. **Process-Wide Clipboard Concurrency Stability Fix**
   - **Eliminated Rare Crash on Rapid Copy -> `F3` Pin Paste**: Serialized all same-process Windows clipboard access across background clipboard history ingestion and foreground Pin Paste / capture / OCR operations via a unified process-wide RAII clipboard session guard, preventing a rare Win32 `0xC0000005` crash when pasting large 4K clipboard bitmaps immediately after copying.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.20-Setup.exe` / `Tools3000-v1.7.20-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.20**（以已发布的 **v1.7.19** 为对比基线）。本次版本回归 **GitHub Actions 官方云端透明构建 + Ed25519 签名清单（`SHA256SUMS.txt.sig`）+ SLSA 溯源证明** 全链路，彻底修复 **动作流设热键/设拖框录不进去** 与 **全局搜索启动器拖入时灵时不灵** 两大高频体验痛点，并将 **贴图缩放与收起基点** 升级为默认跟随光标可选配置，同时对 **问题反馈弹窗** 进行了极简高呼吸感重塑并新增 **短录屏附件贴入支持**：

### 1. 官方云端可信发布与无缝应用内更新恢复
- **完整四件套与官方 Ed25519 验签闭环**：由 GitHub Actions 官方托管环境透明构建并签发 `SHA256SUMS.txt.sig` 与 **SLSA Build Provenance** 证明，保障 `v1.7.13`–`v1.7.18` 存量标准安装版在应用内一键检查更新时 100% 顺畅通过零信任验签。
- **全面收口纯云端正式发版防线**：移除本地晋升直发正式版路径，确保今后所有正式版 100% 携带完整云端签名与溯源证明。

### 2. 彻底修复动作流「设热键」与「设拖框」录不进去
- **根治设置中心热键录制失焦吞键与补齐双击修饰键**：为设置中心根容器补齐焦点追踪句柄，点击任意动作流卡片「设热键」或全局快捷键槽时自动拉回键盘焦点并屏蔽输入法抢键，彻底解决按 `Ctrl`、`Alt`、`Shift` 组合键毫无反应的问题；同时为动作流等全局内联热键补齐 `Double+Ctrl` / `Double+Alt` / `Double+Shift` 双击修饰键录制与实时引导提示。
- **录制态全局鼠标静音防截胡**：进入快捷键或鼠标拖框录制态时，自动协同暂停底层鼠标手势、屏幕拖框、鼠标映射与 `WindowKit Alt 拖拽`（退出、失焦或异常断连均自动恢复），杜绝按下 `Alt+右键`、`Ctrl+中键` 录制时被手势引擎截胡画线。
- **框选型动作流「设拖框」回归卡片主操作区**：将「框选屏幕触发」类动作流的 **「设拖框」** 录制槽直接放回卡片右侧与「设热键」并排展示，无需展开 `···` 即可一目了然查看与修改。

### 3. 根治全局搜索启动器拖入「看着有反应、松手有时没成功」
- **击破键盘呼出后直接拖放哑火的底层框架盲区**：彻底修复通过快捷键（如 `Alt+Space`）呼出搜索窗后直接从桌面拖入应用/快捷方式时，光标显示 `+` 却因底层仍停留在键盘输入模态导致松手静默丢弃的问题。
- **全窗级落点接管、全域高亮引导与管理员 UIPI 穿透自愈**：将外部文件拖放范围从顶部窄条扩展至整个搜索窗口，拖入文件经过窗口任意区域即浮现高对比全窗光环与底部落点引导胶囊（保留拖至指定分类标签直接归类）；补齐重复项自动脉冲定位、上限提醒与路径规范化去重，并使管理员模式下的 `WM_DROPFILES` UIPI 穿透桥在窗口激活/呼出时自动幂等自愈。

### 4. 贴图缩放与折叠收起统一基点配置（默认跟随光标位置）
- **告别强制左上角收缩**：新增统一配置项 **「贴图缩放与收起基点」**（位于 `设置 -> 截图与录屏 -> 贴图与固定选区`），默认设为 **「跟随光标位置」**，并支持随时切换为 **「贴图中心」** 或 **「左上角」**。
- **全入口行为高度一致**：无论是鼠标滚轮缩放、`Alt + 滚轮` 精细微调、快捷键 `+`/`-`/`0` 与右键比例缩放，还是双击、按 `M`、点悬浮工具栏或中键收起为迷你缩略图，均统一遵循所选基点——在默认「跟随光标位置」下，缩小或折叠后鼠标依然直接停留在贴图/缩略图上，零移动即可继续微调、展开或拖动（光标在图外时自动平滑退化为贴图中心并四边防越界）。

### 5. 问题反馈弹窗极简高呼吸感重构 & 支持贴入用户自录短片
- **首屏 0 滚动清爽减负**：将顶栏精简为单排（「标题 + 紧凑本地脱敏胶囊 + 提交新反馈 / 我的反馈切换」），彻底删除冗余蓝底步骤条；把提交方式两张大卡收拢为一行紧凑双选条（默认推荐「免登录一键直提」），并将「复现步骤与联系方式」默认折叠为一行可展开项，释放充裕空间完整呈现核心说明与媒体附件托盘；同步为「我的反馈」补齐语义状态色条、维护者回复摘要微卡与加载防重动效。
- **无缝贴入自录短片（`.mp4` / `.webm` / `.gif` / 动图 `.webp`）**：除最多 5 张截图外，现支持通过 **选择文件**、**直接拖入** 或 **剪贴板复制文件后 `Ctrl+V` 粘贴** 附加 1 段自录复现短片（单文件 `<= 5 MB`，总附件 `<= 8 MB`）；边缘网关已同步支持 GIF / 动图 WebP 在 Issue 内原位自动播放，以及 MP4 / WebM 零追踪原生在线播放页与进度条拖动。

### 6. 全站下拉选择框顶层悬浮架构重塑（设置中心 & 独立翻译窗）
- **彻底消除展开留白、挤偏行高与底行文字腰斩**：将设置中心所有多选项下拉框（界面显示语言、全局缩放比例、OCR 识别语言、目标/次要翻译语言、全局搜索默认分类等）全面升级为真正的窗口顶层悬浮菜单——展开时不再把当前设置行撑出大片空白或把下方选项挤走；严格按整数行高自适应计算面板高度，在 100%–200% 任意高分屏缩放下彻底告别最后一行文字被裁成半截的现象，超出可见行数时直接显示常驻纤细滚动条并留出安全间距，不再出现「看不出还能往下滚」的困惑。
- **智能边界翻转、选中居中与全键盘导航**：靠近窗口底边展开时自动优雅向上翻转且永不遮挡标题栏；打开即自动将当前选中项滚动至居中位置，点击菜单外部任意区域一键收起，并完整支持 `↑` / `↓` / `Home` / `End` / `Enter` / `Space` / `Esc` 全键盘选择；独立翻译窗口的语种下拉框亦同步升级整行高度对齐、打开居中与常驻滚动条。

### 7. 全进程剪贴板并发稳定性加固（消除高频复制大图后立刻按 `F3` 贴图偶发闪退）
- **根治 Win32 同进程多线程 `OpenClipboard(NULL)` 释放竞争**：将剪贴板历史后台采集、截图/贴图读取、OCR 与各原生模块的系统剪贴板访问 100% 收口至统一的进程级 RAII 互斥会话，彻底消除复制 4K 超大图后瞬间触发 `F3` 贴图可能引发的 `0xC0000005` 闪退风险。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.20-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.20-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.20-Setup.exe` | `5a595459591686e7ec5175f59e70769f7faa97a02fb937facb8b3deb5fa60421` | [VirusTotal 查验](https://www.virustotal.com/gui/file/5a595459591686e7ec5175f59e70769f7faa97a02fb937facb8b3deb5fa60421) |
| `Tools3000-v1.7.20-win-x64-portable.zip` | `386062bf6dddf7d8c6ddb8c62926379a106c77765d64e9fb79e4a2c42ed09ca8` | [VirusTotal 查验](https://www.virustotal.com/gui/file/386062bf6dddf7d8c6ddb8c62926379a106c77765d64e9fb79e4a2c42ed09ca8) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.20-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.20-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
