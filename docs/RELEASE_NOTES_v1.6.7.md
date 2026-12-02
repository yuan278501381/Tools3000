# Tools3000 v1.6.7 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.7** (compared against **v1.6.6**). This targeted maintenance release resolves two high-impact real-world usability issues reported by the community, with full regression and hardware-hook E2E verification.

1. **Zero Global Hotkey Interference in Dialog Enhancer — Never Triggers External `Alt+D` / `Ctrl+L` Apps (#50, @fxzou)**
   - **Eliminated Global `SendInput` Key Injection**: Completely removed the legacy global `Ctrl+L` / `Alt+D` keyboard-injection fallback when navigating modern Windows file dialogs (`IFileDialog`). Third-party utilities bound to `Alt+D` or `Ctrl+L` will never be accidentally triggered when a browser or app opens a Save/Open dialog.
   - **Precision Breadcrumb Activation & Safe Native Fallback**: Fixed a control-tree mismatch where the address-bar refresh/history toolbar could overshadow the real breadcrumb bar, upgraded breadcrumb blank-area targeting for high-DPI monitors (including 200% 4K displays) and deep paths, and added a zero-hotkey filename-box fallback for `Open` / `Save` dialogs that preserves existing default filenames intact (while strictly protecting folder pickers from accidental submission).
   - **Archive Path Fallback for Quick Jump**: Pressing Quick Jump while browsing inside a `.zip` compressed folder in File Explorer now automatically jumps to its parent folder instead of silently failing.
2. **Zero-Blank Atomic Reveal for Tray Menu & Clipboard History Panel (Thanks to Linux.do @wei_gao)**
   - **No More Brief Blank Flash When Opening Tray Menu or Clipboard**: Upgraded both the right-click Tray Menu and the Clipboard History panel to use native DWM Cloak (`DWMWA_CLOAK`) atomic frame-synchronized reveal across cold starts, idle rebuilds, and resume-from-suspend wakeups. Windows stay completely invisible until content and final layout dimensions are rendered and committed—appearing fully painted on the very first visible frame.
   - **Eliminated Premature Idle Rebuilds & Serial Startup Stalls**: Added a 30-second hot keep-alive grace period for the Tray Menu (instant `< 16 ms` reopening while preserving background suspend memory savings), aligned idle renderer teardown for both Tray and Clipboard to 10 minutes (fixing an unintended 90-second clipboard teardown), and parallelized initial clipboard data fetching so history items load immediately without waiting serially on settings IPC.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.7-Setup.exe` / `Tools3000-v1.6.7-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.7**（以已正式发布的 **v1.6.6** 为对比基线）。本版本聚焦并彻底根治了两项来自社区反馈的高频桌面体验痛点，并已完成全链路真机端到端验收。

### 1. 文件对话框助手彻底杜绝误触发外部 `Alt+D` / `Ctrl+L` 快捷键 (#50, @fxzou)
- **物理移除全局键盘注入**：全面废弃并移除现代文件对话框自动跳转时的系统级 `SendInput`（`Ctrl+L` / `Alt+D`）组合键回退路径，浏览器或桌面软件弹出打开/保存对话框时，绝不再误触发本地绑定了 `Alt+D` 或 `Ctrl+L` 的第三方软件；
- **高分屏与长路径精准静默激活 + 原生无损回退**：修复地址栏右侧刷新按钮工具栏误覆盖面包屑工具栏的问题，升级高分屏（含 4K 200% 缩放）与深层路径下的面包屑空白区精准定位，并在标准打开/保存对话框场景补齐零全局热键的原生安全回退通道（自动完整保留另存为默认文件名，且严格禁止文件夹选择器误提交）；
- **快速跳转支持压缩包视图自动降级**：当资源管理器当前打开的是 `.zip` 压缩文件夹时，在文件对话框中执行快速跳转将自动定位至其所在父目录，不再静默失败。

### 2. 右键托盘菜单与剪贴板历史窗口彻底告别唤出短暂空白（感谢 Linux.do @wei_gao）
- **原生隐身帧同步原子揭幕（出现即成品）**：为系统托盘右键菜单与剪贴板历史悬浮面板全面接入原生桌面合成隐身护航（`DWMWA_CLOAK`）与双帧渲染握手——无论是冷启动、长时闲置重建还是挂起后唤醒，窗口均在首屏数据、最终列表与精确尺寸完全绘制完毕后再瞬时展现，彻底消除“先弹出一块空白停留片刻才出内容”的闪烁与尺寸跳动；
- **消除过激冷重建与首屏串行等待**：为托盘菜单新增 30 秒热保活宽限期（高频连续右键瞬时弹出，超时后仍自动挂起省内存），并将剪贴板与托盘的闲置渲染器销毁周期统一调整为 10 分钟（修复剪贴板此前误设为 90 秒导致日常办公频繁重建的问题）；同时将剪贴板首屏数据查询全面并行化并去重，冷启动响应速度大幅提升。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.7-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.7-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.7-Setup.exe` | `d85ffeb569344e9dddce2a16a9e26c81ce3abe011ee1cbfbe5ea9a1e0712f255` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d85ffeb569344e9dddce2a16a9e26c81ce3abe011ee1cbfbe5ea9a1e0712f255) |
| `Tools3000-v1.6.7-win-x64-portable.zip` | `a0dd546ba81ae6da91a2da0ec421ce8b2a49083dc5783ae4baf0950fbae3ad01` | [VirusTotal 查验](https://www.virustotal.com/gui/file/a0dd546ba81ae6da91a2da0ec421ce8b2a49083dc5783ae4baf0950fbae3ad01) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.7-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
