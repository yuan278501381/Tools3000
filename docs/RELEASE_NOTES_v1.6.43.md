# Tools3000 v1.6.43 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.43** (compared against **v1.6.42**). This release resolves seven community-reported issues across Remote Boost, Long Screenshot Pinning, Clipboard History, QuickLook Preview, Quick Search, Mouse Gestures, and Screenshot Saving, while also tightening Windows process access to reduce false alerts from enterprise security software:

1. **Fixed Remote Boost Misidentifying WSLg as Active Remote Desktop & Sticky Hotkey Suspension** *(Thanks to [@GH-HYL](https://github.com/GH-HYL) in [#195](https://github.com/yuan278501381/Tools3000/issues/195))*
   - Remote Boost now strictly ignores invisible, minimized, zero-area proxy windows and WSLg's built-in `msrdc.exe` / `RAIL_WINDOW` host processes, so starting WSL no longer suspends local global hotkeys (such as `F1` capture or CapsLock remapping) or forcibly switches your input method to US English.
   - Hardened foreground leave-detection and added automatic state reconciliation so local hotkeys and keyboard hooks always recover reliably when leaving real remote desktop sessions, paired with lightweight non-intrusive status toasts when remote hotkey passthrough engages or releases.

2. **Fixed Blurry Long-Screenshot Pins Until Scrolling** *(Thanks to [@david830311](https://github.com/david830311) in [#186](https://github.com/yuan278501381/Tools3000/issues/186))*
   - Fixed a rendering regression where pinned long screenshots appeared blurry at rest and only sharpened transiently during wheel zoom animations.
   - Standard and long screenshots now stay at crisp native resolution with single-pass hardware cubic filtering, and very large pinned canvases automatically upgrade back to full sharpness immediately when zooming finishes.

3. **Fixed Clipboard History Pasting Image Title Text Instead of the Image** *(Thanks to [@david830311](https://github.com/david830311) in [#184](https://github.com/yuan278501381/Tools3000/issues/184))*
   - Clicking, pressing Enter on, or queueing an image entry in Clipboard History now always pastes the actual image—even when **Paste as plain text by default** is turned on—instead of pasting placeholder text such as `Image 1001x681`.
   - File entries also continue pasting real files by default while still honoring explicit plain-text path paste via Shift or the context menu.

4. **Fixed QuickLook Wrapping/Overlap on Narrow Previews & Portrait/Small Image Clipping** *(Thanks to [@li362717991](https://github.com/li362717991) in [#190](https://github.com/yuan278501381/Tools3000/issues/190) and [@agm129134-bit](https://github.com/agm129134-bit) in [#191](https://github.com/yuan278501381/Tools3000/issues/191))*
   - Raised QuickLook's minimum preview window geometry for image and portrait files so small images and tall documents no longer crush the header or clip the preview canvas.
   - Added responsive container adaptation for both the header and footer bars so filenames, zoom controls, action buttons, and shortcut hints stay clean on a single line without wrapping or overlapping even when resizing the window narrow.

5. **Unique Timestamped Default Filenames for Screenshot `Ctrl+S` & Save As** *(Thanks to [@agm129134-bit](https://github.com/agm129134-bit) in [#191](https://github.com/yuan278501381/Tools3000/issues/191))*
   - Pressing `Ctrl+S` or clicking Save As after `F1` screenshots, long screenshots, or pinned images now pre-fills a unique millisecond-timestamped filename (`Tools3000_YYYYMMDD_HHMMSS_mmm.png`) in your configured screenshot folder so consecutive captures never accidentally overwrite previous files.

6. **Fixed Pinned Search "Browse" Folder Button Not Responding** *(Thanks to [@7746351](https://github.com/7746351) in [#176](https://github.com/yuan278501381/Tools3000/issues/176))*
   - Connected the **Folder Scope -> Browse** button inside **Quick Search -> Pin Frequent Search** to a dedicated folder-picker action that keeps the search window open even when auto-hide on blur is enabled.

7. **Fixed Vertical Text Overflow on Edge Middle-Click Gesture Preview** *(Thanks to [@GH-HYL](https://github.com/GH-HYL) in [#180](https://github.com/yuan278501381/Tools3000/issues/180))*
   - Added a dedicated vector mouse-click badge with edge indicator for screen-edge middle-click gestures and removed a conflicting fixed-width fallback style so gesture previews never break into vertical overflowing text.

8. **Enterprise Security / EDR Compatibility Hardening**
   - Migrated process inspection across Windows helpers to strict least-privilege queries without reading foreign process memory, greatly reducing false-positive memory-protection alerts in corporate EDR environments.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.43-Setup.exe` / `Tools3000-v1.6.43-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.43**（以已正式发布的 **v1.6.42** 为对比基线）。本次更新集中修复了远程增强、长截图贴图、剪贴板历史、空格快速预览、文件搜索、鼠标手势与截图保存共 7 项社区高频反馈，并同步完成企业级安全防护兼容降敏优化：

### 1. 修复远程主控增强误判 WSLg 导致热键与键盘映射失效（感谢 [@GH-HYL](https://github.com/GH-HYL) 反馈 [#195](https://github.com/yuan278501381/Tools3000/issues/195)）
- 精准过滤不可见、最小化及零面积后台代理窗口，并原生豁免 WSLg 后台 `msrdc.exe` 与 `RAIL_WINDOW` 代理宿主，启动 WSL 不再误触发「正在远控」挂起 `F1` 截图、CapsLock 键盘映射或强切英文输入法。
- 全面加固离开远控前台的恢复链路与周期一致性对账自愈机制，杜绝因状态竞态导致本机热键粘滞挂起；真实进入或退出远控热键直通模式时新增轻量非抢焦点提示。

### 2. 修复长截图贴图初始模糊、滚轮缩放才清晰的问题（感谢 [@david830311](https://github.com/david830311) 反馈 [#186](https://github.com/yuan278501381/Tools3000/issues/186)）
- 修复滚轮缩放动画结束交回贴图窗口时漏升级高清纹理导致的「滚轮动时清晰、松手立刻糊」问题，并优化长截图贴图的清晰度策略，让常规截图与长截图始终以原生高清晰度呈现、免去二次采样发虚。

### 3. 修复剪贴板历史点击图片却粘贴出图片名称文字的问题（感谢 [@david830311](https://github.com/david830311) 反馈 [#184](https://github.com/yuan278501381/Tools3000/issues/184)）
- 即使开启了「默认纯文本粘贴」，在剪贴板历史中点击、回车或使用粘贴队列粘贴图片条目时，现始终直接粘贴真实图片，不再误贴出 `Image 1001x681` 等占位名称文字；文件条目默认同样直接粘贴文件，仅在显式纯文本操作时粘贴路径。

### 4. 修复空格快速预览窄窗顶底栏折行重叠及小图/竖式文件裁切（感谢 [@li362717991](https://github.com/li362717991) 反馈 [#190](https://github.com/yuan278501381/Tools3000/issues/190) 与 [@agm129134-bit](https://github.com/agm129134-bit) 反馈 [#191](https://github.com/yuan278501381/Tools3000/issues/191)）
- 合理提升图片及竖向文件的空格预览最小窗口尺寸，确保小图居中展示且竖向文件拥有充裕可视空间，不再把标题栏压扁或裁切预览内容。
- 顶栏与底栏全面升级容器自适应单行排版：窗口拉窄时自动收起次要文案并将次要操作平滑切换为图标按钮，彻底告别文件名重叠与底部快捷键折行。

### 5. 修复 F1 截图后 `Ctrl+S` 与另存为默认重名覆盖旧文件（感谢 [@agm129134-bit](https://github.com/agm129134-bit) 反馈 [#191](https://github.com/yuan278501381/Tools3000/issues/191)）
- 普通截图 `Ctrl+S` 另存为、长截图另存为与贴图另存为统一采用毫秒级唯一时间戳默认文件名（如 `Tools3000_20261210_140509_042.png`），并自动定位至你配置的截图保存目录，连续截图保存再也不会意外覆盖历史文件。

### 6. 修复文件搜索「固定常用搜索 - 指定目录 - 浏览」点击无反应（感谢 [@7746351](https://github.com/7746351) 反馈 [#176](https://github.com/yuan278501381/Tools3000/issues/176)）
- 为搜索窗口接入专属目录选择通道，点击「浏览」即可正常弹出系统目录选择框并回填路径，同时避免开启失焦自动隐藏时弹窗导致搜索窗被误关闭。

### 7. 修复添加「边缘中间单击」手势时预览字体错乱竖排（感谢 [@GH-HYL](https://github.com/GH-HYL) 反馈 [#180](https://github.com/yuan278501381/Tools3000/issues/180)）
- 为屏幕边缘中键单击类手势打造专属矢量鼠标点击预览徽章，并清理冲突的固定宽度回退样式，弹窗与手势列表均清晰规整无溢出。

### 8. 企业终端安全软件（EDR）最小权限兼容优化
- 全面收紧进程识别所需的系统查询权限并彻底消除跨进程内存读取行为，显著降低企业终端防护软件的误报拦截风险。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.43-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.43-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.43-Setup.exe` | `8648ed7f369c554ee8134c9eff8215ed5d48c9e7d401eec4c82c15770578b534` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8648ed7f369c554ee8134c9eff8215ed5d48c9e7d401eec4c82c15770578b534) |
| `Tools3000-v1.6.43-win-x64-portable.zip` | `3f0f77b9305044fdb2dded5fc3c4a8690e86f739a6b99e8e7c9385ac4dd3fb75` | [VirusTotal 查验](https://www.virustotal.com/gui/file/3f0f77b9305044fdb2dded5fc3c4a8690e86f739a6b99e8e7c9385ac4dd3fb75) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.43-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
