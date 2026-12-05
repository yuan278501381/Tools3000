# Tools3000 v1.6.25 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.25** (compared against **v1.6.24**). This focused stability patch eliminates an edge-case focus race on Windows 11 where the very first `Alt+Tab` hold after launch or idle cleanup could inadvertently bring up the native Windows switcher:

1. **Zero-Activation Cold Creation for Quick Switch (`Alt+Tab`)**
   - **Native No-Activate First Show (`SW_SHOWNOACTIVATE`)**: Configured Quick Switch's native window creation attributes so that even on its very first cold creation (immediately after launching/updating Tools3000 or after the 25-second idle memory purge), the switcher opens strictly without stealing foreground focus and without flashing a taskbar entry — eliminating the brief activation window that could slip focus into Windows 11's `ForegroundStaging` shell layer and let subsequent `Alt+Tab` keys bypass the switcher hook.
   - **Eliminated Transient Focus-Loss Tug-of-War**: Prevented Quick Switch from forcefully reclaiming focus when a transient focus-loss event fires during non-search `Alt+Tab` navigation, preserving strict non-activating overlay behavior while keeping search/IME focus unaffected when typing or clicking the search box.
   - **Shell-Staging Guard on Menu-Suppress Mask**: Guarded the `Alt` menu-bar suppression pulse so it is only emitted when a real application window is in the foreground and never injected into Windows shell transition windows.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.25-Setup.exe` / `Tools3000-v1.6.25-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.25**（以已正式发布的 **v1.6.24** 为对比基线）。本版本为聚焦体验稳定性的精准热修，彻底根治 Windows 11 下重启升级或闲置回收后首次长按 `Alt+Tab` 偶发唤出系统原生切换界面的焦点竞态问题：

### 1. 彻底根治重启/闲置后首次按住 `Alt+Tab` 偶发弹出 Windows 原生切换界面的问题
- **冷创建首秀原生零抢焦**：在窗口速切（Quick Switch）首次冷创建（刚启动/升级完成后，或 25 秒闲置内存回收重建后）的原生窗口创建阶段即注入无激活与跳过任务栏属性，使首次弹出严格以不抢夺前台焦点的方式呈现，彻底消除以往首次弹窗短暂抢焦、进而触发 Windows 11 系统壳层过渡保护带导致后续按键漏给原生 `Alt+Tab` 的空窗期；
- **消除纯导航态瞬态失焦拉锯**：纯 `Alt+Tab` 导航浏览态下如遇瞬态失焦事件不再反手强抢前台焦点，杜绝与系统壳层陷入焦点拉锯；点击搜索框或直接打字进入搜索态时仍照常精准聚焦并完整支持中文输入法；
- **菜单栏抑制掩码壳层安全守卫**：仅在真实应用窗口处于前台时才执行 `Alt` 菜单栏防误触保护，绝不向系统壳层过渡窗口注入多余按键。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.25-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.25-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.25-Setup.exe` | `5fa083610aa446db2a2f1171699487f7fe5a209bd237cb42fb0eab861c030fef` | [VirusTotal 查验](https://www.virustotal.com/gui/file/5fa083610aa446db2a2f1171699487f7fe5a209bd237cb42fb0eab861c030fef) |
| `Tools3000-v1.6.25-win-x64-portable.zip` | `2ed4b77733c8833d542ff5c6eb06a7be859f713d0345d17aa9e2612d9803bf7e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2ed4b77733c8833d542ff5c6eb06a7be859f713d0345d17aa9e2612d9803bf7e) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.25-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
