# Tools3000 v1.6.24 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.24** (compared against **v1.6.23**). This release eliminates a workspace capture crash and UI stall triggered by non-ASCII window titles, resolves single-tap `Alt+Tab` Quick Switch focus loss and IME glitches with per-app input methods / Rime Weasel, introduces one-gesture app exclusion and optional volume adjustment feedback sound, and hardens Screen Studio background video export stability:

1. **Workspace Capture Crash Fix & Zero-Blocking Two-Stage Async Pipeline**
   - **Eliminated Crash & 4-5s Freeze on Chinese / Non-ASCII Window Titles**: Fixed a crash when clicking **Capture Workspace** while windows with Chinese or other multibyte UTF-8 titles were open, which previously caused a multi-second freeze and left the hidden Settings window unrecovered. Also audited and hardened similar text-slicing edge cases across WindowKit.
   - **Zero-Blocking Two-Stage Capture**: Upgraded workspace capture so the UI thread only takes a lightweight millisecond window snapshot while heavy document/project resolution runs on a dedicated background worker thread, skipping unreachable network paths and automatically restoring the Settings window if anything fails.

2. **Single-Tap `Alt+Tab` Quick Switch IME & Focus Fix** (#86, @aspirin114)
   - **Per-App Input Method & Rime / Win11 Notepad Focus Integrity**: Fixed an issue where single-tap `Alt+Tab` fast switching caused input focus loss, unresponsive shortcuts, misplaced IME candidate bars, or brief window flicker when Windows "Let me use a different input method for each app window" or Rime (Weasel) TSF IME was active.
   - **Zero-Attach Priority & Alt Menu Guard**: Prioritized zero-`AttachThreadInput` foreground activation to keep TSF input contexts intact across apps, removed an unnecessary pre-activation Z-order raise, and injected a non-intrusive mask on first swallowed `Tab` so releasing `Alt` no longer triggers stray menu-bar activation (`SC_KEYMENU`) in the previous window.

3. **One-Gesture App Exclusion & Optional Volume Feedback Sound** (#87, @tionxp)
   - **New Built-in Command: Exclude Current App from Gestures**: Added the built-in command **Exclude current app from gestures** (bindable in `Settings -> Mouse Gestures` or `Settings -> Keyboard Remapper`). Triggering it on any window immediately adds that app to the gesture exclusion list with an on-screen confirmation toast and live Settings refresh — accurately resolving the real process for Microsoft Store/UWP apps, protecting Tools3000 and system shell windows from accidental lockouts, and deduplicating repeat triggers cleanly. (Manual management also remains available under `Settings -> Mouse Gestures -> + Add App -> Disable Gestures (Do Not Disturb)`.)
   - **Optional Volume Adjustment Feedback Sound**: Added a **Volume adjustment feedback sound** toggle under `Settings -> Mouse Gestures -> Trail Visuals & Feedback` (off by default). When enabled, adjusting system volume or per-app volume via gestures, scroll wheel, or shortcuts plays a gentle, rate-limited system cue and stays automatically silent when muted or at 0%.

4. **Screen Studio Export Stability Hardening**
   - **Deadlock-Free Background Compositing**: Migrated Screen Studio background video compositing and watermark offscreen rendering away from DXGI global lock contention to a dedicated CPU rendering pipeline and eliminated rare shutdown/export race conditions for smoother long-form exports.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.24-Setup.exe` / `Tools3000-v1.6.24-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.24**（以已正式发布的 **v1.6.23** 为对比基线）。本版本重点根治了点击「捕获工作区」遇到中文窗口标题时的崩溃卡顿，修复了单点 `Alt+Tab` 速切与独立输入法 / 小狼毫冲突导致的丢焦点与错位，新增一键手势加入应用免打扰与可选调节音量提示音，并进一步加固了录屏演播室后台导出稳定性：

### 1. 根治「捕获工作区」崩溃卡顿并升级两阶段零阻塞异步捕获
- **彻底解决含中文标题窗口触发的闪退与卡死**：修复了点击「捕获工作区」时，只要屏幕存在含中文等多字节字符标题的窗口就会导致捕获模块异常闪退、界面卡顿 4~5 秒且隐藏的设置窗口无法自动恢复的问题，并同步排查加固了窗口套件中同类多字节文本解析逻辑；
- **两阶段零阻塞异步提速**：主线程仅在毫秒级完成窗口快照采集，耗时的文档与项目路径解析移至独立后台线程执行并自动跳过不可达网络驱动器，点击捕获即点即响应；即使异常中断也会自动恢复隐藏的设置窗口。

### 2. 修复单点 `Alt+Tab` 窗口速切导致输入法丢焦点、错位与窗口闪烁 (#86, @aspirin114)
- **保护「每应用独立输入法」与小狼毫 Rime / Win11 记事本焦点**：重构单点 `Alt+Tab` 极速切窗的前台激活链路，优先使用不破坏输入法上下文的零线程附着方案，彻底解决在 QQ、Win11 记事本等应用间单点 `Alt+Tab` 互切后偶发丢失输入焦点、快捷键失灵、输入提示栏位置错位与窗口闪烁的问题；
- **阻断孤立 `Alt` 菜单栏误激活**：在首次吞噬 `Tab` 进入速切时自动屏蔽孤立 `Alt` 按键信号，防止旧窗口误以为用户单敲了 `Alt` 而错误激活顶部菜单栏。

### 3. 新增一键手势加入应用免打扰与可选调节音量提示音 (#87, @tionxp)
- **新增内置命令「将当前应用加入手势免打扰」**：可在 `设置 -> 鼠标手势` 或 `设置 -> 键盘重映射` 中将此命令绑定到任意手势或快捷键。在任意软件上触发即可瞬间将该软件加入手势免打扰黑名单并弹出清晰提示，同时自动同步刷新设置页列表；支持准确识别 Microsoft Store / UWP 应用真身进程、自动保护 Tools3000 自身与系统桌面/任务栏防误锁，重复触发自动去重（原手动入口继续保留在 `设置 -> 鼠标手势 -> 左侧「+ 添加应用」-> 策略选择「禁用手势 (免打扰)」`）；
- **新增可选「调节音量提示音」开关**：在 `设置 -> 鼠标手势 -> 轨迹视觉与反馈` 中新增 **「调节音量提示音」** 开关（默认关闭）。开启后，通过手势、滚轮或快捷键调节系统音量或当前应用音量时将播放轻柔系统提示音，内置防连发节流且在静音或 0% 音量时自动保持静默。

### 4. 录屏演播室后台合成与导出稳定性加固
- **消除后台导出与水印渲染偶发卡死**：将录屏演播室后台视频合成与水印离屏渲染升级为无全局图形锁竞争的纯 CPU 渲染管线，并修复导出收尾阶段的偶发竞态，长视频导出更流畅稳定。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.24-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.24-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.24-Setup.exe` | `1b9eb7bf80d9f8b3196600768927bdb9a617860029909ba31253b7450a7c3205` | [VirusTotal 查验](https://www.virustotal.com/gui/file/1b9eb7bf80d9f8b3196600768927bdb9a617860029909ba31253b7450a7c3205) |
| `Tools3000-v1.6.24-win-x64-portable.zip` | `656c173633268ea5039dfc88098c76bb1a1f0109117d973876d24c05e784e7a2` | [VirusTotal 查验](https://www.virustotal.com/gui/file/656c173633268ea5039dfc88098c76bb1a1f0109117d973876d24c05e784e7a2) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.24-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
