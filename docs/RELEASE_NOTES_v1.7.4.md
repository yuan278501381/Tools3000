# Tools3000 v1.7.4 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.4** (compared against **v1.7.3**). This release fixes several high-priority community-reported issues across in-app auto-updates, transparent PNG pinning, in-capture mouse shortcuts, OCR/HUD tooltip alignment, clipboard settings, mouse gesture layout, and cloud sync protection:

1. **Reliable In-App Auto-Updates & Seamless Multi-Release Catch-Up** (Thanks to `@Maestro-S` for `#295`)
   - **Same-Signer Authenticode Verification**: Fixed standard installed builds failing in-app updates with `signatureInvalid` on machines where the transitional signing root is not pre-installed. Updates signed by a system-trusted CA pass immediately, while transitional builds strictly verify a matching signer certificate SHA-256 fingerprint and reject any tampered, unsigned, expired, or revoked binary.
   - **Shadow Double-Buffering for Consecutive Releases**: Background update checks no longer stall on an older downloaded package (`readyToInstall`). When a newer version is released before you install the previous one, Tools3000 keeps the existing package ready while silently downloading and verifying the newer release in the background, switching atomically once verified and clearing stale version cooldowns upon version changes.

2. **Per-Pixel Alpha Support for Transparent PNG Pinning** (Thanks to `@hbzyb` for `#296`)
   - **True Transparent Pin Windows**: Copying a transparent PNG image (including `image/png` clipboard payloads and `CF_DIBV5` alpha masks) and pinning it with `F3` now preserves crisp per-pixel transparency with zero black background artifacts, while keeping transparent areas smoothly draggable and resizable and keeping opaque pins on the zero-overhead hardware path.

3. **Mouse Middle & Side Button Shortcuts in Screen Capture** (Thanks to `@Maestro-S` for `#295` / `#302`)
   - **Full `MouseMiddle` / `MouseX1` / `MouseX2` Support**: In-capture action shortcuts (Pin, Copy, Save, OCR, Translate) now support recording and triggering via the mouse middle button (wheel click) and side buttons (`X1`/`X2`) in both **Capture & Recording** and **Shortcuts Overview**, with localized keycap labels and clean HUD presentation.
   - **Unified Shortcut Whitelist**: Aligned global and single-key recorder validation across frontend and backend (`PrintScreen`, `Pause`, `ScrollLock`, numpad operators, media keys) with gentle toast notices when overriding built-in capture keys.

4. **OCR Workbench Tooltip Alignment & DirectWrite Layout Hardening** (`#311`)
   - **Zero-Drift Tooltip Bubbles**: Fixed the OCR workbench engine badge hover tooltip displaying its text floating below an empty rounded box (`#311`), and unified all DirectWrite floating tooltips and HUD text layouts across OCR workbench, Quick Translate popup, and Screenshot size HUD — eliminating horizontal HUD text offset, loading subtitle drift, RTL overflow, and tight-window clipping while keeping empty top-bar space cleanly draggable.

5. **Clipboard Settings Wiring, Gesture Table Responsiveness & Sync Safety** (`#298`)
   - **Clipboard Switches Fixed**: Fixed two switches in **Clipboard History** ("Auto-deduplicate & promote latest copy" and "Promote item to top after pasting from history") that previously snapped back on toggle, backed by a full bidirectional audit across all 301 settings.
   - **Adaptive Mouse Gesture Rule Table** (`#298`): Upgraded the Mouse Gesture rule list to a three-tier responsive container layout so action names, shortcut keycaps, and action buttons never overlap on medium-width windows (such as `1920x1080 @ 125%`).
   - **Cloud Sync & Migration Safeguard**: Hardened first-time cloud sync and cross-version migration sentinels so older cloud backups cannot accidentally wipe newly added built-in mouse gesture presets.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.4-Setup.exe` / `Tools3000-v1.7.4-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.4**（以已正式发布的 **v1.7.3** 为对比基线）。本次更新重点修复了社区反馈的多项高频体验问题，涵盖应用内在线更新、透明 PNG 贴图、截图鼠标中/侧键快捷键、文字识别工作台提示气泡、剪贴板开关、手势列表适配与云同步防护：

### 1. 彻底修复标准安装版在线更新 `signatureInvalid` 与连续发版追新体验（感谢 `@Maestro-S` 反馈 `#295`）
- **同源签名验真机制**：修复部分用户电脑未预装过渡签名根证书时，标准安装版在应用内更新弹出 `signatureInvalid` 无法在线升级的问题；系统受信任 CA 签名直接放行，过渡签版本严格仅在无篡改且与当前宿主叶证书 SHA-256 指纹 100% 一致时放行，绝不放行任何篡改、未签名、过期或吊销文件。
- **连续发版无缝追新**：后台定时检查不再被旧版已就绪安装包长期锁死；若旧包尚未点击安装时又发布了更新版本，Tools3000 会在保留旧包随时可装的同时于后台静默下载验签最新版并原子切换，且检测到版本变化后自动解除旧版 4 小时冷却限制。

### 2. 支持透明 PNG 原样贴图，彻底消除 `F3` 贴图变黑底（感谢 `@hbzyb` 反馈 `#296`）
- **逐像素 Alpha 透明贴图渲染**：复制带透明背景的 PNG 图片（同步增强剪贴板 `"image/png"` 与 `CF_DIBV5` Alpha 通道读取）后按 `F3` 贴图至桌面，现自动启用逐像素透明分层渲染，彻底告别黑底与黑边；透明区域依然顺手可拖拽、可缩放，普通不透明贴图继续保持零开销硬件路径。

### 3. 截图内动作快捷键全面支持鼠标中键与侧键 `X1` / `X2`（感谢 `@Maestro-S` 反馈 `#295` / `#302`）
- **中键滚轮与侧键即点即录**：截图内的 5 项动作快捷键（贴图到屏幕、复制、保存、提取文字 OCR、原位翻译）在「截图与录屏」与「快捷键一览」中均已支持直接录制并触发 **鼠标中键** 及 **侧键 1 (`MouseX1`) / 侧键 2 (`MouseX2`)**，配备清晰本地化键帽展示并优化长截图与快捷键提示条显示。
- **前后端快捷键白名单对齐**：补齐 `PrintScreen`、`Pause`、`ScrollLock`、小键盘算符与媒体键录制支持，防止单键槽误录裸 `Win` 键，并在覆盖截图内置键时给出温和提示。

### 4. 修复文字识别工作台悬停提示气泡错位与全仓原生排版对齐（`#311`）
- **文字与弹框 100% 精准贴合**：彻底修复文字识别工作台悬停顶栏模型微署名时「空框在上、引擎说明文字飘在框外」的错位问题（`#311`）；同步排查全仓原生 DirectWrite 文本绘制点，一并修复截图尺寸 HUD 文字向右微偏、识别加载态副标题纵向错位以及划词翻译弹窗供应商悬停气泡在长文与 RTL 语种下的同源隐患，同时收紧顶栏微署名命中区以保留空白顶栏拖拽体验。

### 5. 剪贴板设置开关修复、鼠标手势中宽自适应与云同步防反杀（`#298`）
- **剪贴板两项开关恢复生效**：修复「剪贴板历史」中「自动去重并置顶最新复制」与「从历史面板粘贴后置顶该项」点击后弹回无法切换的问题，并完成全软件 301 项设置的双向读写校验。
- **鼠标手势规则表三档响应式布局**（`#298`）：解决 `1920x1080 @ 125%` 等中宽窗口下鼠标手势列表「功能文字与快捷键重叠、右侧按钮被挤出」的显示异常。
- **首次云同步与跨版本迁移防反杀**：加固云端备份合并与跨版本预置迁移保护，避免旧版云端配置覆盖导致新版内置鼠标手势预置丢失。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.4-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.4-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.4-Setup.exe` | `ec2cc0611426241d6aafc34169528d59c061551e80beb1e30223367739173dc0` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ec2cc0611426241d6aafc34169528d59c061551e80beb1e30223367739173dc0) |
| `Tools3000-v1.7.4-win-x64-portable.zip` | `24fa2271f8bbedef5ba8e0d4881fe08faa0bad5dcc9ed5cbbd523ac6a94d3b23` | [VirusTotal 查验](https://www.virustotal.com/gui/file/24fa2271f8bbedef5ba8e0d4881fe08faa0bad5dcc9ed5cbbd523ac6a94d3b23) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.4-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
