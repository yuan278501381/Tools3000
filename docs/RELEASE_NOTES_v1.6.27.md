# Tools3000 v1.6.27 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.27** (compared against **v1.6.26**). This release completely fixes an issue where single-tap `Alt+Tab` window switching into or out of the modern Windows 11 Notepad could trigger its toolbar Alt shortcut badges (KeyTips) and block normal typing, while further hardening per-app IME and focus preservation:

1. **Fixed Modern Windows 11 Notepad Entering Alt Shortcut Mode (KeyTips) After `Alt+Tab` Switching (#86, @aspirin114)**
   - **Zero-Delay Menu/KeyTips Suppression**: Menu suppression is now sent synchronously at the exact moment `Alt+Tab` / `Alt+\`` (including mouse side-button macros and remappers) or `Alt+Drag` / `Alt+Scroll` is intercepted—eliminating fast-tap races (even on 10ms taps or releasing `Alt` before `Tab`) that previously caused Windows 11 Notepad to show toolbar shortcut badges (`F / E / V / ...`) and block typing regardless of input method or language.
   - **Clean Foreground Transition Without Synthetic `Alt` Leakage**: Foreground unlock pulses now drain cleanly before switching focus to the destination window, ensuring newly activated modern apps (such as Windows 11 Notepad) never receive stray `Alt` events while keeping standalone `Alt` taps working normally for intentional menu access.
   - **Stronger Per-App IME & Focus Protection**: Improved asynchronous foreground handoff verification for modern Windows 11 apps so focus transitions stay fast and reliable without unnecessarily falling back to invasive thread-input attachment, preserving third-party IMEs (such as Rime/Weasel) and editor focus cleanly.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.27-Setup.exe` / `Tools3000-v1.6.27-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.27**（以已正式发布的 **v1.6.26** 为对比基线）。本版本彻底修复了使用增强 `Alt+Tab` 窗口速切在任意软件与新版 Windows 11 记事本之间切换时，记事本顶部弹出 Alt 快捷键字母徽章（KeyTips）导致无法正常打字的问题，并进一步加固了跨窗口焦点与独立输入法保护：

### 1. 彻底修复单点 `Alt+Tab` 切换 Windows 11 新版记事本触发 Alt 快捷键状态无法输入 (#86, @aspirin114)
- **零延迟消除菜单/快捷键误触发**：将菜单抑制时机提前至拦截 `Alt+Tab` / `Alt+\``（同时兼容物理键盘与鼠标侧键/外设宏）的瞬间同步发出，并覆盖 `Alt+拖动` 与 `Alt+滚轮调透明度` 松手场景；即便是极速单点或「先松 `Alt` 后松 `Tab`」的操作节奏，新版记事本也不会再意外弹出顶部菜单快捷键小方块（`F / E / V / ...`）而锁死编辑区输入（同时完整保留您主动单敲 `Alt` 键打开菜单的原生体验）；
- **杜绝切窗过程中向目标窗口泄漏合成 `Alt` 信号**：切窗破锁脉冲在切换前台前确保彻底消化退场，确保新切入的新版记事本及其他现代应用零残留、零误触，切入瞬间光标即停留在编辑区直接可打字；
- **加固跨进程异步落稳与输入法保护**：完善新版 Windows 11 现代应用的前台异步落稳确认，避免误判切窗失败而触发多余的线程输入附着，持续保护小狼毫（Rime）等第三方输入法与「每应用独立输入法」不丢焦点、不错位。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.27-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.27-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.27-Setup.exe` | `451099882cba31630555cc56e41f612b97ffd69949d45eb3081f93f25fc04e0d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/451099882cba31630555cc56e41f612b97ffd69949d45eb3081f93f25fc04e0d) |
| `Tools3000-v1.6.27-win-x64-portable.zip` | `1bbef4577dbb2a704fbaeae7bcaebb5aaaa4d59dd81f9ea78ca72b544ef61185` | [VirusTotal 查验](https://www.virustotal.com/gui/file/1bbef4577dbb2a704fbaeae7bcaebb5aaaa4d59dd81f9ea78ca72b544ef61185) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.27-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
