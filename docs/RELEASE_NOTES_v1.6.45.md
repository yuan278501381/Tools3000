# Tools3000 v1.6.45 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.45** (compared against **v1.6.44**). This release eliminates the silent exit crash triggered by Windows 11 sleep / screen-off and fullscreen game resolution switches, delivers a cleaner and more responsive Clipboard History panel, optimizes file & content search for mechanical hard drives without slowing down SSDs, and introduces one-click Offline HD OCR activation right inside screenshot OCR results:

1. **Fixed Silent Auto-Exit on Windows 11 Sleep / Lid Close / Screen-Off & Fullscreen Games** *(Thanks to [@xgeed](https://github.com/xgeed) in [#212](https://github.com/yuan278501381/Tools3000/issues/212))*
   - Resolved a critical re-entrancy crash in the background gesture overlay whenever display resolution, DPI scaling, or monitor topology changed—such as closing/opening a Windows 11 laptop lid, entering/waking from Modern Standby screen-off, hot-plugging monitors, or launching/exiting exclusive fullscreen games.
   - Added invalid display geometry protection during screen-off (`0x0` virtual desktop) and unified exception containment across resident system callbacks, keeping Tools3000 rock-solid through sleep cycles, multi-monitor transitions, and gaming sessions.

2. **Clipboard History: Preview Toggle, Compact Minimal Mode & Shortcut Fixes** *(Thanks to [@xyswordzoro](https://github.com/xyswordzoro) in [#199](https://github.com/yuan278501381/Tools3000/issues/199))*
   - Added dedicated top-bar toggles to **show/hide the preview pane** and enter **Minimal Mode** (search box and list only), lowered the minimum panel width to **380 px** (also synced in Settings), streamlined the top bar, and automatically collapsed the custom group bar when no custom groups exist.
   - Fixed rapid back-to-back hotkey reopening after closing the panel, and resolved in-window shortcut issues across unfocused and Chinese IME states (`Enter` / `Shift+Enter`, `Alt+1..9` including numpad keys, `Ctrl+F`, `Ctrl+P`, `Ctrl+A`, `Home`/`End`/`Delete`).

3. **HDD-Friendly File & Content Search (Zero SSD Impact) & Smoother Search Residency** *(Thanks to [@hackwu-55](https://github.com/hackwu-55) and [@idesign2018](https://github.com/idesign2018) in [#198](https://github.com/yuan278501381/Tools3000/issues/198))*
   - Mechanical hard drives (HDD) now automatically use background I/O priority, per-physical-disk serialized indexing, and directory-clustered sequential reads during content search to minimize seek thrashing, while SSDs stay at full multi-threaded speed with zero throttling.
   - Widened SSD incremental USN catch-up headroom to 32 MiB to avoid unnecessary full rescans, disabled 25-second auto-suspend when **Keep Search Window Resident** is enabled (and relaxed suspend delays by memory tier/media), and eased background live-refresh polling while typing. The search service remains strictly on-demand at boot.

4. **One-Click Offline HD OCR Upgrade & Automatic Re-Recognition**
   - When screenshot OCR falls back to built-in Windows OCR because the offline high-accuracy model is not yet installed, the OCR workbench and transient OCR overlay now offer an unobtrusive one-click **Enable Offline HD OCR (~30MB)** pill with live download progress (and a persistent dismiss button).
   - Once the download completes, the current screenshot is automatically re-recognized with the high-accuracy offline engine and synced to the clipboard; existing pinned images cached from Windows OCR also seamlessly upgrade on next text selection.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.45-Setup.exe` / `Tools3000-v1.6.45-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.45**（以已正式发布的 **v1.6.44** 为对比基线）。本次更新重点根治了休眠息屏与全屏游戏下的静默自动退出问题，并集中升级了历史剪贴板精简布局与快捷键体验、机械硬盘搜索专项减负以及截图 OCR 一键启用高精度离线引擎流程：

### 1. 根治 Windows 11 息屏/合盖/睡眠及全屏游戏时的自动退出问题（感谢 [@xgeed](https://github.com/xgeed) 反馈 [#212](https://github.com/yuan278501381/Tools3000/issues/212)）
- 彻底修复笔记本合盖/开盖息屏、休眠唤醒、外接屏热插拔以及玩全屏游戏切换分辨率/刷新率时，鼠标手势覆盖层因显示拓扑与 DPI 变更重入触发系统回调异常，进而导致 Tools3000 无声退出的问题。
- 为息屏无有效显示输出瞬间补齐安全几何保护，并全面加固常驻系统窗口与事件回调的防崩溃防线，大幅提升长期后台驻留、频繁睡眠唤醒及全屏游戏场景的稳定性。

### 2. 历史剪贴板精简进化与全套窗内快捷键修复（感谢 [@xyswordzoro](https://github.com/xyswordzoro) 反馈 [#199](https://github.com/yuan278501381/Tools3000/issues/199)）
- 顶部工具栏新增**显隐预览面板**按钮与**一键简洁模式**（仅保留搜索栏与历史列表），窗口最小宽度放宽至 **380 px**（同步更新设置页尺寸下限）；未创建自定义分组时自动收起分组栏，界面更紧凑清爽。
- 彻底修复关闭剪贴板后短时间内连续按快捷键无法再次呼出的问题；全面修复 `Enter` / `Shift+Enter`、`Alt+1..9`（含小键盘数字键）、`Ctrl+F`、`Ctrl+P`、`Ctrl+A`、`Home`/`End`/`Delete` 在无焦点或中文输入法状态下的窗内快捷键异常。

### 3. 机械硬盘（HDD）搜索专项减负（SSD 零影响）与搜索响应优化（感谢 [@hackwu-55](https://github.com/hackwu-55) 与 [@idesign2018](https://github.com/idesign2018) 反馈 [#198](https://github.com/yuan278501381/Tools3000/issues/198)）
- 自动识别物理磁盘介质：机械硬盘分区自动启用低优先级后台 I/O、同盘串行扫描与按目录聚簇顺序读取，显著降低机械盘建索引和正文内容检索时的磁头抖动；固态硬盘（SSD）全程满血并发，零性能损耗。
- 放宽 SSD 增量日志追踪上限至 32 MiB 以减少不必要全盘重扫；开启「搜索窗口常驻秒开」后不再 25 秒自动冻结渲染进程，并放宽搜索页文件变化自动刷新轮询频率与打字退避，搜索与切换更跟手。搜索服务继续严格保持按需启动，绝不拖慢开机。

### 4. 截图 OCR 一键启用高精度离线引擎并自动重识
- 当本机尚未下载高精度离线 OCR 模型而临时回退系统 OCR 时，截图 OCR 工作台与快速原位浮层底栏直接提供克制的**「启用高精度离线 OCR (~30MB)」**一键引导按钮与实时下载进度条（支持点击关闭按钮永久不再打扰）。
- 模型下载完成后自动使用高精度引擎重新识别当前截图并刷新剪贴板结果；已贴图图片若此前缓存了系统 OCR 结果，模型就绪后再次选字亦自动升级重识，省去手动翻设置页和重新截图的麻烦。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.45-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.45-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.45-Setup.exe` | `ede14dcc9eef9d8c2cf447e15409a5cd292742ed173f45c7a8ea55e1d56525d6` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ede14dcc9eef9d8c2cf447e15409a5cd292742ed173f45c7a8ea55e1d56525d6) |
| `Tools3000-v1.6.45-win-x64-portable.zip` | `0fa75d60ec53c3180c9f6916cc0468cb4f609ae725f770b3d7dcf8d33a81fe54` | [VirusTotal 查验](https://www.virustotal.com/gui/file/0fa75d60ec53c3180c9f6916cc0468cb4f609ae725f770b3d7dcf8d33a81fe54) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.45-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
