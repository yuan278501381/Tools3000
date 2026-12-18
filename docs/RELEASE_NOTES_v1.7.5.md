# Tools3000 v1.7.5 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.5** (compared against **v1.7.4**). This release focuses on six high-priority community fixes covering desktop pin persistence across restarts, search window anti-freeze hardening, clipboard Enter-to-paste reliability, QuickLook narrow-window layout, and in-app updater signature verification:

1. **Desktop Pins Now Persist Across Restarts (Including Pin Groups)** (Thanks to `@hbzyb` for `#322`)
   - **Automatic Session Save & Restore**: All active desktop pins (images with full per-pixel transparency, animated GIFs, text pins, group 1..N assignments, collapsed/opacity/position states) are now automatically persisted in the background and restored cleanly on next launch, with multi-monitor clamping when external displays are disconnected.
   - **Configurable Option**: Added a **"Restore unclosed desktop pins on startup"** toggle under `Settings -> Capture & Recording` (enabled by default).

2. **Fixed Search Window "Not Responding" After Third-Party Screenshots** (Thanks to `@Malvin-Gong` for `#326`)
   - **Hang-Safe Foreground Activation**: Double-tapping `Ctrl` to open Search after capturing the search window with WeChat or other screenshot overlays no longer triggers Windows "Application Not Responding". Foreground handoff now probes target windows before attaching input queues and uses non-blocking window placement, while host-to-UI named pipe I/O runs asynchronously with bounded queues so a stalled UI frame never blocks the main process.

3. **Fixed Clipboard History Enter Key Not Pasting** (`#317`)
   - **Multi-Layer Enter-to-Paste Protection**: Resolved intermittent cases where pressing `Enter` (or `Shift+Enter` for plain text) in the Clipboard History panel failed to paste due to focus drift, stale IME composition flags, or out-of-range selection indices — adding a hardware `VK_RETURN` fallback with zero double-paste risk, real-time IME state self-healing, and target-window focus preservation after non-closing pastes or drag-and-drop.

4. **Fixed QuickLook Title Bar Clipping on Long-Filename Portrait Images** (Thanks to `@MagicCD` for `#315`)
   - **Responsive QuickLook Header**: Space-bar preview (QuickLook) on tall portrait images with long filenames no longer pushes right-side toolbar buttons or native window controls off-screen. The filename now elides cleanly within a computed width budget, image action pills compact into tooltipped icon buttons on narrower windows, and tall portrait previews open with a wider readable default width.

5. **Hardened In-App Updater Signature Verification & Diagnostics** (`#329` / `#330`)
   - **Independent PE Authenticode Digest Verification**: Strengthened same-signer update verification with broader untrusted-root status coverage, independent SHA-256/384/512 PE Authenticode content digest verification against any 1-byte tampering, structured failure diagnostics in logs, and unified `portableMode` detection between the updater and diagnostic reports.
   - **Note for `v1.7.2` / `v1.7.3` Users**: Because older `v1.7.2` and `v1.7.3` builds do not include the updated same-signer check, please manually download and overwrite-install `v1.7.5` once; future in-app updates will then work smoothly.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.5-Setup.exe` / `Tools3000-v1.7.5-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.5**（以已正式发布的 **v1.7.4** 为对比基线）。本次更新集中解决了 6 项社区高频反馈问题，涵盖桌面贴图跨重启自动恢复、搜索窗防假死、剪贴板回车粘贴可靠性、空格预览窄窗顶栏自适应以及在线更新验签加固：

### 1. 桌面贴图（含分组归属）支持跨重启自动保存与恢复（感谢 `@hbzyb` 反馈 `#322`）
- **重启不丢贴图**：所有桌面贴图（含透明 PNG、GIF 动图、纯文本贴图、所属贴图分组 1..N、折叠态、透明度与屏幕位置）现会在后台防抖自动保存；下次重启 Tools3000 后自动无感恢复，且在拔掉外接副屏后自动将坐标安全收拢回当前可见显示器。
- **开关可随时控制**：在 `设置 -> 截图与录屏` 中新增 **「重启时自动恢复未关闭的桌面贴图」** 开关（默认开启，可按需关闭）。

### 2. 彻底修复微信截图搜索界面后再次双击 `Ctrl` 触发「程序无响应」（感谢 `@Malvin-Gong` 反馈 `#326`）
- **跨进程零阻塞激活与异步管道通信**：修复双击 `Ctrl` 呼出搜索并使用微信截图等第三方覆盖层工具后，再次双击 `Ctrl` 偶尔弹出 Windows「应用程序没有响应」的问题。系统在窗口前置激活前会对目标窗口执行非阻塞探活并规避挂起/覆盖层线程输入队列绑定，同时宿主与原生界面通信管道全面升级为异步重叠 I/O 与有界队列，彻底消除主进程假死风险。

### 3. 修复剪贴板历史面板按下回车无法粘贴（`#317`）
- **全场景回车粘贴兜底与输入法状态自愈**：修复剪贴板历史窗口因焦点漂移、中文输入法组字标记残留、点击列表/滚动条后焦点未归位或选中下标越界导致的按 `Enter` / `Shift+Enter` 无反应问题；新增不重贴的底层 `VK_RETURN` 后置兜底、输入法组字态实时校准，并优化不关窗粘贴及拖放结束后的目标窗口归焦。

### 4. 修复空格预览（QuickLook）面对长文件名纵向图时顶栏按钮被截断（感谢 `@MagicCD` 反馈 `#315`）
- **响应式顶栏宽度预算与窄窗紧凑模式**：彻底解决长文件名的竖屏/纵向图片在空格预览默认窗口下将右侧功能按钮及关闭/最大化三键挤出右边界的问题；超长文件名现会在安全预算内自动省略号截断，较窄窗口下图片模式操作按钮自动切换为带提示气泡的纯图标样式，并提升纵向图片默认打开宽度以确保阅读与操作空间充足。

### 5. 加固在线更新同源验签与诊断信息一致性（`#329` / `#330`）
- **独立 PE 摘要完整性复核与日志去黑盒化**：扩展过渡签名同源验签覆盖的根证书未信任状态码，叠加独立的 SHA-256/384/512 PE Authenticode 内容摘要核验（零容忍任何字节篡改），并在异常时向日志输出清晰状态码、原因与叶证书指纹前缀；同步统一诊断报告与更新器的 `portableMode` 判定口径。
- **给 `v1.7.2` / `v1.7.3` 用户的升级提示**：由于 `v1.7.2` / `v1.7.3` 旧版本本身尚未内置新版同源验签逻辑，请手动下载下方 `v1.7.5` 安装包或便携包覆盖升级一次，升级至新版后后续即可正常在应用内一键在线更新。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.5-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.5-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
