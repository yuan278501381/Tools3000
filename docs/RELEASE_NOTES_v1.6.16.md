# Tools3000 v1.6.16 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.16** (compared against **v1.6.15**). This release fixes third-party file manager routing across Search and the rest of Tools3000, adds native support for **RustyFiles** and four additional modern file managers, upgrades multi-source auto-detection, and makes the Default File Manager settings page clear and mistake-proof (#62, @idesign2018):

1. **Consistent Third-Party File Manager Routing Everywhere (#62, @idesign2018)**
   - **Fixed Opening Folders from Search**: Opening a folder item directly from File Search (`Enter`, double-click, or right-click **Open Folder**) now routes through your configured third-party file manager instead of falling back to Windows Explorer.
   - **Distinct Open vs. Reveal Behavior**: Pressing `Enter` opens the folder directly, while pressing `Ctrl+Enter` (**Open Containing Folder**) opens the parent folder and highlights the item (falling back cleanly for drive roots).
   - **Unified Across All Modules**: Opening folders from QuickLook, mouse gesture actions, screen recording finish indicator, exported diagnostic logs, and fallback shell menus now consistently honors your Default File Manager configuration.

2. **Native RustyFiles Support & Expanded File Manager Discovery (#62, @idesign2018)**
   - **5 New Built-In Presets**: Added native presets for **RustyFiles** (supporting both direct folder open and `/select` file highlight), **FreeCommander XE**, **Multi Commander**, **Explorer++**, and **File Pilot**, and enabled Dialog Quick Jump recognition for RustyFiles, Arke, Explorer++, and File Pilot.
   - **Multi-Source Auto-Detection**: Auto-detection now scans system default registrations, Windows `App Paths`, standard `Uninstall` entries (including custom non-C drives and `current/` layouts), Scoop/WinGet paths, and system `PATH`, and the **Re-detect** button immediately bypasses the cache for a fresh scan.

3. **Mistake-Proof File Manager Settings & Clear Diagnostics**
   - **No More Accidental Mode Overwrites**: Clicking **Installed Manager** or **Custom Command** to inspect options no longer silently overwrites your active configuration until you explicitly select an installed card or click **Save & Enable**.
   - **Live Active Status & Accurate Test Feedback**: Added a clear status bar showing the currently active file manager (or exact fallback reason if an executable path is missing), automatic recommended argument filling when browsing for a known preset `.exe`, and strict **Test Open** error reporting when a configured path cannot be found.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.16-Setup.exe` / `Tools3000-v1.6.16-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.16**（以已正式发布的 **v1.6.15** 为对比基线）。本版本围绕第三方文件管理器集成体验进行了全链路修复与扩展升级（#62, @idesign2018）：

### 1. 全域统一第三方文件管理器路由，彻底修复搜索打开文件夹仍调系统资源管理器（#62, @idesign2018）
- **搜索直接打开文件夹全面生效**：修复在文件搜索中选中文件夹按 `Enter`、双击或右键「打开 文件夹」时，仍调用系统默认 Windows 资源管理器而非已配置第三方文件管理器的问题；
- **清晰区分「进入文件夹」与「父目录高亮定位」**：在搜索中对文件夹按 `Enter` 会直接在你的文件管理器中进入该目录，按 `Ctrl+Enter`（打开所在文件夹并定位）则打开其上级目录并高亮选中该文件夹（盘符根目录自动打开自身）；
- **全域入口一致受益**：同步收口 QuickLook 打开目录、鼠标手势打开文件夹、录屏完成胶囊「打开文件夹」、导出诊断日志定位及回退右键菜单，确保全局每一处打开/定位文件夹都严格遵循你的「默认文件管理器」配置。

### 2. 原生支持 RustyFiles 等 5 款文件管理器，升级多源自动探测（#62, @idesign2018）
- **扩充内置预设至 14 款**：新增内置 **`RustyFiles`**（自动适配直接打开目录与 `/select` 定位选中文件）、**FreeCommander XE**、**Multi Commander**、**Explorer++** 与 **File Pilot** 预设；同时在「目录快切」中补充识别 RustyFiles、Arke、Explorer++ 与 File Pilot 窗口；
- **自定义盘符也能自动检出**：自动探测升级为多源扫描（系统默认设置、应用注册表路径、已安装程序列表及 `current/` 目录、常见/Scoop/WinGet 路径与系统环境变量），即便第三方文件管理器安装在非 C 盘自定义目录也能自动识别；点击「重新探测」立即实时刷新不再受缓存延迟。

### 3. 设置页防误覆优化与明确状态诊断
- **浏览页签不再静默覆盖已保存配置**：在 `设置 -> 常规 -> 默认文件管理器` 中，切到「指定已安装管理器」查看列表或切到「自定义命令模板」编辑时，不再偷偷覆写当前已生效的模式，仅在你真正点击某张已安装卡片或点击「保存并启用」时才切换生效；
- **实时生效状态条与精准测试诊断**：新增顶部状态条一眼看清当前真实生效的文件管理器（若自定义路径缺失或失效会直接提示具体回退原因）；通过「浏览...」手动选择便携版已知管理器（如 `rustyfiles.exe`）时自动填入推荐参数模板；点击「测试打开」在路径无效时将明确报错提醒，不再静默弹出系统资源管理器误报成功。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.16-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.16-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.16-Setup.exe` | `8f8d4e752cfc5a0e56373dd5650328466d16bed783bbfb9d8d99b706ad108ede` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8f8d4e752cfc5a0e56373dd5650328466d16bed783bbfb9d8d99b706ad108ede) |
| `Tools3000-v1.6.16-win-x64-portable.zip` | `c82b32057775f4d2a7d870722fe9767ee61d4fcbbc5de99bf810dbd0d1bc360f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/c82b32057775f4d2a7d870722fe9767ee61d4fcbbc5de99bf810dbd0d1bc360f) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.16-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
