# Tools3000 v1.7.5 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.5** (compared against **v1.7.4**). This release delivers nine high-priority reliability and community fixes covering desktop pin persistence across restarts, search index anti-wipe protection and hang recovery, mouse gesture & desktop right-click self-healing, clipboard Enter-to-paste reliability, QuickLook narrow-window layout, and hardened in-app updates:

1. **Desktop Pins Now Persist Across Restarts (Including Pin Groups)** (Thanks to `@hbzyb` for `#322`)
   - **Automatic Session Save & Restore**: All active desktop pins (images with full per-pixel transparency, animated GIFs, text pins, group 1..N assignments, collapsed/opacity/position states) are now automatically persisted in the background and restored cleanly on next launch, with multi-monitor clamping when external displays are disconnected.
   - **Configurable Option**: Added a **"Restore unclosed desktop pins on startup"** toggle under `Settings -> Capture & Recording` (enabled by default).

2. **Search Index Anti-Wipe Protection, Volume Handle Self-Healing & Honest Empty-Index Status**
   - **Zero-Wipe Index Rebuild & USN Recovery**: Before rebuilding an NTFS volume index, the search service now validates and reopens stale volume handles automatically, refuses to clear existing healthy in-memory records or overwrite the on-disk snapshot with an empty `0`-record shell if enumeration fails, and automatically retries recoverable USN journal interruptions with bounded backoff.
   - **Automatic Orphan Temp Cleanup & Honest UI Feedback**: Stale `Tools3000.db.*.tmp` files older than 5 minutes are automatically purged on service startup to reclaim disk space. The Search window coalesces concurrent settings fetches into a single in-flight request, and when the index genuinely holds `0` items it now shows a clear amber warning (`Index empty (0 items) · Press F5 to rebuild`) instead of a misleading green online dot.

3. **Fixed Search Window "Not Responding" After Third-Party Screenshots & Added UI Host Auto-Recovery** (Thanks to `@Malvin-Gong` for `#326`)
   - **Hang-Safe Foreground Activation & Watchdog**: Double-tapping `Ctrl` to open Search after capturing the search window with WeChat or other screenshot overlays no longer triggers Windows "Application Not Responding". Foreground handoff probes target windows before attaching input queues and uses non-blocking placement, host-to-UI named pipe I/O runs asynchronously with bounded queues, and the main host now performs a non-blocking responsiveness probe before revealing UI windows so a genuinely hung UI host is cleanly recycled and relaunched automatically.

4. **Fixed Intermittent Mouse Gesture Failure & Right-Click Lockup (`#332`)**
   - **Self-Healing Left-Hold State & Zero-Millisecond Desktop Bypass**: Eliminated the state desynchronization between the low-level mouse hook and the gesture engine that could leave a stale "left button held" state behind and swallow both gestures and normal right-clicks. Each mouse packet now carries authoritative left-button state for automatic self-healing with input-conservation fallback, and disabling gestures on the Windows Desktop now bypasses the hook in `0 ms` for instant native desktop context menus.

5. **Automatic Native Right-Click Fallback When Security Software Blocks Synthetic Mouse Input** (Thanks to `@gugu6098` for `#331`)
   - **Adaptive Circuit Breaker & Actionable Guidance**: On systems where third-party security drivers or anti-cheat software silently block synthetic `SendInput` mouse events (`sent=0`), Tools3000 now logs foreground/cursor window diagnostics, trips an adaptive circuit breaker after consecutive failures to switch the affected button back to `0 ms` native pass-through immediately (restoring the desktop right-click menu without restarting), and surfaces a clear multilingual notification.

6. **Fixed Clipboard History Enter Key Not Pasting** (`#317`)
   - **Multi-Layer Enter-to-Paste Protection**: Resolved intermittent cases where pressing `Enter` (or `Shift+Enter` for plain text) in the Clipboard History panel failed to paste due to focus drift, stale IME composition flags, or out-of-range selection indices — adding a hardware `VK_RETURN` fallback with zero double-paste risk, real-time IME state self-healing, and target-window focus preservation after non-closing pastes or drag-and-drop.

7. **Fixed QuickLook Title Bar Clipping on Long-Filename Portrait Images** (Thanks to `@MagicCD` for `#315`)
   - **Responsive QuickLook Header**: Space-bar preview (QuickLook) on tall portrait images with long filenames no longer pushes right-side toolbar buttons or native window controls off-screen. The filename now elides cleanly within a computed width budget, image action pills compact into tooltipped icon buttons on narrower windows, and tall portrait previews open with a wider readable default width.

8. **Hardened In-App Updater Signature Verification & Clear Upgrade Guidance** (`#329` / `#330`, thanks to `@Maestro-S` for diagnostic feedback)
   - **Independent PE Authenticode Digest Verification & Localized Guidance**: Strengthened same-signer update verification with broader untrusted-root status coverage, independent SHA-256/384/512 PE Authenticode content digest verification against any 1-byte tampering, structured failure diagnostics in logs, unified `portableMode` detection between the updater and diagnostic reports, and clear localized guidance in the About page whenever `signatureInvalid` occurs.
   - **Note for `v1.7.2` / `v1.7.3` Users**: Because older `v1.7.2` and `v1.7.3` builds do not include the updated same-signer check, please manually download and overwrite-install `v1.7.5` once; all settings and data are preserved and future in-app updates will then work smoothly.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.5-Setup.exe` / `Tools3000-v1.7.5-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.5**（以已正式发布的 **v1.7.4** 为对比基线）。本次更新集中解决了 9 项高优可靠性与社区反馈问题，涵盖桌面贴图跨重启自动恢复、搜索索引防归零与窗口防假死自愈、鼠标手势防失步与安全软件冲突右键自动保护、剪贴板回车粘贴可靠性、空格预览窄窗顶栏自适应以及在线更新验签加固：

### 1. 桌面贴图（含分组归属）支持跨重启自动保存与恢复（感谢 `@hbzyb` 反馈 `#322`）
- **重启不丢贴图**：所有桌面贴图（含透明 PNG、GIF 动图、纯文本贴图、所属贴图分组 1..N、折叠态、透明度与屏幕位置）现会在后台防抖自动保存；下次重启 Tools3000 后自动无感恢复，且在拔掉外接副屏后自动将坐标安全收拢回当前可见显示器。
- **开关可随时控制**：在 `设置 -> 截图与录屏` 中新增 **「重启时自动恢复未关闭的桌面贴图」** 开关（默认开启，可按需关闭）。

### 2. 搜索服务索引防归零保护、卷句柄自愈与空库诚实提示
- **防空壳覆写与 USN 自动重连**：重建 NTFS 卷索引前自动检测并重新打开失效卷句柄；若扫描异常绝不清空现有健康内存索引，且严格禁止用 `0` 条空快照覆盖硬盘上已有的健康 `Tools3000.db`；USN 实时变更监听遭遇可恢复句柄错误时支持有界退避自动重连。
- **自动回收孤儿临时文件与诚实底栏提示**：服务启动时自动清理超过 5 分钟的遗留 `Tools3000.db.*.tmp` 临时文件释放磁盘空间；搜索窗口合并并发设置拉取请求消除重复 IPC 抖动，并在索引实际为空（0 项）时于顶栏与底栏切换为琥珀色提示（`索引为空 (0 项) · 按 F5 重建`），不再误显示绿色「索引在线」。

### 3. 修复微信截图搜索界面后再次双击 `Ctrl` 触发「程序无响应」并新增界面假死自愈（感谢 `@Malvin-Gong` 反馈 `#326`）
- **跨进程零阻塞激活 + 假死探活自愈**：修复双击 `Ctrl` 呼出搜索并使用微信截图等第三方覆盖层工具后，再次双击 `Ctrl` 偶尔弹出 Windows「应用程序没有响应」的问题。系统在窗口前置激活前会对目标窗口执行非阻塞探活并规避挂起/覆盖层线程输入队列绑定，宿主与原生界面通信管道全面升级为异步重叠 I/O 与有界队列；同时新增交互呼出前非阻塞探活看门狗，若原生界面进程确认假死将自动安全回收并静默重建，无需手动结束进程。

### 4. 修复鼠标手势偶发失效并连带导致右键失灵（`#332`）
- **左键状态真值自愈与桌面 0ms 原生直通**：彻底消除底层鼠标钩子与手势引擎之间因左键按下/抬起状态失步造成的假性摇杆锁死（导致手势与普通右键双双无响应），现由事件包实时携带物理左键真值并自动清理陈旧残留状态、补齐输入守恒补发兜底；在「Windows 桌面」禁用手势时于钩子层实现 0ms 原生直通，确保桌面右键菜单零延迟。

### 5. 新增安全软件/驱动拦截模拟右键时的自适应熔断与原生右键自动恢复（感谢 `@gugu6098` 反馈 `#331`）
- **连续补发失败自动切回系统原生右键**：针对部分安全防护驱动或反作弊环境静默拦截模拟鼠标事件导致桌面右键菜单打不开的场景，系统会在日志记录前台与光标窗口上下文，并在短时间内连续补发失败后自动触发熔断——立即将该触发按键切换为 0ms 系统原生直通以恢复正常右键操作，同时弹出清晰的多语言指引通知。

### 6. 修复剪贴板历史面板按下回车无法粘贴（`#317`）
- **全场景回车粘贴兜底与输入法状态自愈**：修复剪贴板历史窗口因焦点漂移、中文输入法组字标记残留、点击列表/滚动条后焦点未归位或选中下标越界导致的按 `Enter` / `Shift+Enter` 无反应问题；新增不重贴的底层 `VK_RETURN` 后置兜底、输入法组字态实时校准，并优化不关窗粘贴及拖放结束后的目标窗口归焦。

### 7. 修复空格预览（QuickLook）面对长文件名纵向图时顶栏按钮被截断（感谢 `@MagicCD` 反馈 `#315`）
- **响应式顶栏宽度预算与窄窗紧凑模式**：彻底解决长文件名的竖屏/纵向图片在空格预览默认窗口下将右侧功能按钮及关闭/最大化三键挤出右边界的问题；超长文件名现会在安全预算内自动省略号截断，较窄窗口下图片模式操作按钮自动切换为带提示气泡的纯图标样式，并提升纵向图片默认打开宽度以确保阅读与操作空间充足。

### 8. 加固在线更新同源验签、诊断口径统一与友好升级指引（`#329` / `#330`，感谢 `@Maestro-S` 提供实机截图反馈）
- **独立 PE 摘要完整性复核与多语言友好提示**：扩展过渡签名同源验签覆盖的根证书未信任状态码，叠加独立的 SHA-256/384/512 PE Authenticode 内容摘要核验（零容忍任何字节篡改），并在日志输出清晰状态码、原因与叶证书指纹前缀；同步统一诊断报告与更新器的 `portableMode` 判定口径，并在「关于」页面针对 `signatureInvalid` 等错误展示清晰的多语言升级指引。
- **给 `v1.7.2` / `v1.7.3` 用户的升级提示**：由于 `v1.7.2` / `v1.7.3` 旧版本本身尚未内置新版同源验签逻辑，请手动下载下方 `v1.7.5` 安装包或便携包覆盖升级一次（全部配置与数据均无损保留），升级至新版后后续即可正常在应用内一键在线更新。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.5-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.5-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.5-Setup.exe` | `8c150de8827fc3c0303fb0a772202403e1530c549697660251dfe22c56680621` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8c150de8827fc3c0303fb0a772202403e1530c549697660251dfe22c56680621) |
| `Tools3000-v1.7.5-win-x64-portable.zip` | `eed35dbd7863c8529fdd10d7ede350d9cca3ec3516508d1eec540749f701a287` | [VirusTotal 查验](https://www.virustotal.com/gui/file/eed35dbd7863c8529fdd10d7ede350d9cca3ec3516508d1eec540749f701a287) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.5-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
