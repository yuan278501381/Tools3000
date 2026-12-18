# Tools3000 v1.7.6 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.6** (compared against **v1.7.5**). This release introduces dot-only mode for screenshot step markers, four-layer game runtime detection for zero-latency native mouse input in classic and windowed games, and hardened non-system-drive installer permissions and post-install launching:

1. **Zero-Latency Mouse Right-Click Protection for Classic, Indie & Windowed Games** (Thanks to `@lionkk007` for `#337`)
   - **Four-Layer Runtime Game Detection**: Added cached game-exclusive runtime module fingerprinting (`ddraw.dll`, `d3d8.dll`, `d3dx9_*.dll`, `dinput/dinput8.dll`, `xinput*.dll`, `mss32.dll`, `binkw32.dll`, `unityplayer.dll`, `steam_api*.dll`, `fmod*.dll`, `eossdk*.dll`, `galaxy*.dll`, `physx*.dll` — strictly excluding general desktop graphics DLLs like `d3d11`/`dxgi`/`opengl32` to guarantee zero false positives on browsers or productivity apps), dedicated game engine window classes, active `ClipCursor` confinement detection, and an expanded classic RTS/strategy/emulator roster (including all *Heroes of Might and Magic III* / HD Mod / HotA / Era / VCMI editions, Red Alert 2, StarCraft, Age of Empires, Civilization, Paradox strategy titles, Diablo II, and emulators).
   - **Delayed-Load Self-Healing & Cross-Window First-Click Pass-Through**: Automatically upgrades the mouse hook to `0 ms` native pass-through when a game enlarges from a splash window or loads graphics DLLs after launch, and remembers recently detected game windows so even the very first right-click when sliding in from a browser passes straight through to the game.

2. **Screenshot Number Tool: "Hide Numbers (Dot Only)" Badge Mode** (`#336`)
   - **Clean Dot Badges with Full Step-Tool Ergonomics**: Added a dedicated **"Hide Numbers (Dot Only)"** toggle under `Screenshot (F1) -> Number Tool (N) -> Number Style` dropdown. When enabled, markers continue incrementing internally and preserve existing badge shape (Circle / Rounded Square), solid/hollow fill style, color, leader arrows, and Undo/Redo while rendering clean text-free dots that never stretch into wide capsules at double-digit counts.
   - **In-Place Toggle & Persistence**: Selecting an existing numbered badge lets you toggle dot-only mode in place with full `Ctrl+Z` / `Ctrl+Y` support, persists to `/capture/markup/numberHideLabel`, and updates the toolbar button label across all 16 languages.

3. **Hardened Non-System-Drive Installer Permissions & Resilient Post-Install Launch** (Thanks to `@Yafine` for `#334`)
   - **Automatic Read-Execute ACL Baseline**: The installer now explicitly grants read-and-execute (`users-readexec` / Builtin Users `*S-1-5-32-545:(OI)(CI)RX`, strictly without write permissions) on custom non-system-drive install folders (such as `E:\Tools3000`), fixing `CreateProcess Error 5 (Access Denied)` when launching under the original non-elevated user account.
   - **Resilient Launch with Backoff Retry & Multilingual Guidance**: Replaced raw post-install `CreateProcess` invocation with a 3-attempt backoff launcher (`ExecAsOriginalUser` + on-demand RX ACL repair + `ShellExecAsOriginalUser` fallback) and clear 16-language guidance whenever security software blocks or quarantines the executable.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.6-Setup.exe` / `Tools3000-v1.7.6-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.6**（以已正式发布的 **v1.7.5** 为对比基线）。本次更新重点落地了经典与窗口化游戏鼠标右键 0ms 原生直通保护、截图标注序号「隐藏编号仅显示圆点」模式，以及非系统盘安装权限与完成页启动鲁棒性加固：

### 1. 彻底修复《英雄无敌3》及同类经典/独立/窗口化游戏内鼠标右键失效（感谢 `@lionkk007` 反馈 `#337`）
- **四层游戏运行时精准识别（告别纯黑名单局限）**：在严格保留浏览器、办公、IDE、播放器与远控护栏的前提下，新增带缓存的游戏专属运行时 DLL 指纹识别（覆盖 `ddraw.dll`、`d3d8.dll`、`d3dx9_*.dll`、`dinput`/`dinput8.dll`、`xinput*.dll`、`mss32.dll`、`binkw32.dll`、`unityplayer.dll`、`steam_api*.dll`、`fmod*.dll`、`eossdk*.dll`、`galaxy*.dll`、`physx*.dll`，绝不误伤加载通用 `d3d11`/`dxgi`/`opengl32` 的日常软件），叠加专属游戏引擎窗口类、前台 `ClipCursor` 光标锁定检测，并补全《英雄无敌3》全系（原版 / HD Mod / HotA / Era / WoG / VCMI）、红警2、星际1、帝国时代、文明、P社策略、暗黑2与主流模拟器清单。
- **延迟加载自愈与跨窗首击 0ms 放行**：解决游戏先以小窗启动后再放大或延迟加载图形库导致避让失效的隐蔽盲区；同时无锁缓存最近识别的游戏窗口，即便鼠标从浏览器直接划入窗口化游戏，**第一下右键**也直接 0ms 原生直通游戏（窗口化游戏下 `F1` 截图依然保留可用）。

### 2. 截图序号工具新增「隐藏序号（仅显示徽章圆点）」模式（`#336`）
- **一键连点纯色圆点与完整标号体验**：在 `截图 (F1) -> 序号工具 (N) -> 序号样式` 下拉菜单下方新增独立开关 **「隐藏序号（仅显示徽章圆点）」**；开启后仍沿用原计数器递增、圆标/方标外形、实心/空心填充、自定义颜色与拖拽引出箭头，但仅绘制干净的徽章圆点（即使计数超过两位数也恒定保持正圆/正方不拉宽）。
- **支持选中已画序号原地切换、撤销/重做与持久化**：选中已画好的序号元素后可直接开关切换并支持 `Ctrl+Z` / `Ctrl+Y` 撤销重做；二级工具栏同步显示圆点状态标识（完整覆盖 16 语种），开关状态自动持久化保存。

### 3. 加固非系统盘安装目录权限与安装完成页启动容错（感谢 `@Yafine` 反馈 `#334`）
- **自定义磁盘目录只读执行权限保底**：安装器现为自定义非系统盘安装目录（如 `E:\Tools3000`）显式补齐 Builtin `Users` 只读+执行权（`users-readexec` / `*S-1-5-32-545:(OI)(CI)RX`，绝不开放写权限），根治管理员安装后按原登录用户权限启动或双击报「拒绝访问 / 代码 5」的问题。
- **弹性重试与 16 语种友好引导**：安装完成页及静默更新拉起全面升级为 3 轮退避重试 + 按需 RX 权限自愈 + `ShellExecAsOriginalUser` 双路回退；若仍被安全软件拦截或隔离，则给出清晰友好的 16 语种排查提示，不再裸弹晦涩的 `CreateProcess 代码 5`。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.6-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.6-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.6-Setup.exe` | `8cb63ca7cb832ed70b26ad79d7fd3ef95eb785c045843ec03f0ba5e75bfef349` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8cb63ca7cb832ed70b26ad79d7fd3ef95eb785c045843ec03f0ba5e75bfef349) |
| `Tools3000-v1.7.6-win-x64-portable.zip` | `9914e860ed31b78e855689c646b096938108c239eb0c325042c0d62190e4fbad` | [VirusTotal 查验](https://www.virustotal.com/gui/file/9914e860ed31b78e855689c646b096938108c239eb0c325042c0d62190e4fbad) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.6-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
