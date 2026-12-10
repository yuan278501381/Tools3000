# Tools3000 v1.6.44 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.44** (compared against **v1.6.43**). This release enriches the File Dialog Enhancer's **Recent** menu with Windows recent locations and completes full 16-language native localization coverage for the newest prompts:

1. **File Dialog "Recent" Menu Now Merges Windows Recent Locations** *(Thanks to [@joejoe168168](https://github.com/joejoe168168) in [#175](https://github.com/yuan278501381/Tools3000/pull/175) for [#174](https://github.com/yuan278501381/Tools3000/issues/174))*
   - The **Recent** dropdown and inline quick search in Open/Save dialogs now also display each app's last Open/Save folder and folders of recently saved or opened files remembered by Windows—making **Recent** immediately useful even for apps you have not used since installing Tools3000.
   - Tools3000's own per-app memory remains highest priority, temporary directories are excluded, network/UNC/optical drives are never probed so the dialog never stalls, and Windows privacy / Group Policy settings are strictly honored. Everything is read locally only.
   - Added a dedicated toggle **Include Windows recent locations in Recent** under `Settings -> File Dialog Enhancer` so you can turn it off anytime.

2. **Complete 16-Language Native Localization & Release Pipeline Reliability** *(Includes CI improvements by [@joejoe168168](https://github.com/joejoe168168) in [#193](https://github.com/yuan278501381/Tools3000/pull/193))*
   - Completed native translations across all 14 non-Simplified-Chinese/English language catalogs for the remote-mode status toasts, pinned-search folder picker, and dialog recent-menu headers.
   - Hardened automated CI / release checks and Inno Setup compiler detection for cleaner builds across Windows runner environments.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.44-Setup.exe` / `Tools3000-v1.6.44-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.44**（以已正式发布的 **v1.6.43** 为对比基线）。本次更新重点增强了文件对话框「最近」目录体验，并补齐了全部 16 种语言的原生提示翻译：

### 1. 文件对话框「最近」菜单合并 Windows 最近位置（感谢 [@joejoe168168](https://github.com/joejoe168168) 贡献 [#175](https://github.com/yuan278501381/Tools3000/pull/175) 解决 [#174](https://github.com/yuan278501381/Tools3000/issues/174)）
- 打开/保存文件对话框顶部的「最近」下拉菜单与快速搜索候选，现同步合并展示 Windows 本机记录的**各应用上次打开 / 保存的文件夹**以及**最近保存或打开的文件所在文件夹**，即使是安装 Tools3000 后首次打开的软件也能立刻直达历史目录。
- Tools3000 自身的按应用独立记忆保持最高优先级；系统临时目录自动排除，网络盘/UNC/光驱绝不探测以防界面卡顿，并严格遵循 Windows 隐私开关与组策略；所有数据仅在本机读取，绝不上传。
- 可随时在 `设置 -> 文件对话框增强` 中通过 **「最近」中包含 Windows 记录的最近位置** 开关按需启停，零快捷键冲突。

### 2. 16 语种原生提示全覆盖与构建门禁加固（含 [@joejoe168168](https://github.com/joejoe168168) 贡献 [#193](https://github.com/yuan278501381/Tools3000/pull/193)）
- 补齐远程模式进出提示、固定常用搜索目录选择框标题及对话框「最近」菜单等词条在全部 14 套海外/繁体原生词典中的地道翻译。
- 修复自动构建环境下的 Inno Setup 编译器识别与短路径用例校验问题，进一步提升全链路持续集成稳定性。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.44-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.44-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.44-Setup.exe` | `7121aa66663f13e9202dadc2c45d98b19a1d5570df70bc90807ee600864c9719` | [VirusTotal 查验](https://www.virustotal.com/gui/file/7121aa66663f13e9202dadc2c45d98b19a1d5570df70bc90807ee600864c9719) |
| `Tools3000-v1.6.44-win-x64-portable.zip` | `4f52a80fcaec9db1eca65bde14500693240e9e6483c5345633fb14234deae9da` | [VirusTotal 查验](https://www.virustotal.com/gui/file/4f52a80fcaec9db1eca65bde14500693240e9e6483c5345633fb14234deae9da) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.44-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
