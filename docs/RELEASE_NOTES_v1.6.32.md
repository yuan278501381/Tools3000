# Tools3000 v1.6.32 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.32** (compared against **v1.6.31**). This focused maintenance and efficiency release delivers three community-requested improvements for Clipboard History and Spacebar QuickLook:

1. **Three-Tier Clipboard History List Density (20+ Entries per Page)**
   - **Comfortable / Standard / Compact Modes**: Added a new **History List Display Density** setting (`Settings -> Clipboard History` and a one-click cycle button right in the clipboard panel toolbar) supporting **Comfortable (`116px`)**, **Standard Two-Row (`68px`, ~10–13 items/page)**, and **Compact Single-Line (`34px`, 20+ items/page)** views (thanks to `@lucky6star9` in `#113`).
   - **Full Feature Continuity & Crisp Readability**: Compact and Standard modes keep smooth 60–120 FPS virtual scrolling across up to 5,000 entries, crisp `12px` / Medium typography, mini image thumbnails and color swatches, inline hover actions (Copy, Pin image, Pin, Delete), multi-select, drag-to-paste, RTL mirroring, Dark/Light themes, and adaptive `PageUp` / `PageDown` stepping across all 16 languages.

2. **Instant Hide-on-Blur Fix for Clipboard History**
   - **Fixed Outside-Click Dismissal Right After Hotkey Open**: Resolved a regression where opening Clipboard History via shortcut with **Auto-hide on focus loss** enabled did not dismiss immediately when clicking empty desktop space (previously requiring a click inside the clipboard window first). Outside-click dismissal now works immediately on the very first click—even when Mouse Gestures are disabled or paused (thanks to `@beipuo` in `#117`).

3. **Zero Spacebar QuickLook Interference While Renaming on Desktop & Explorer**
   - **Fixed Spacebar Triggering QuickLook During Chinese/IME Folder Rename**: Hardened desktop and Explorer inline-rename detection across Windows 10/11 (covering active text carets, real foreground input threads, visible inline `Edit` rename controls under Desktop/Explorer views, and active IME composition/candidate windows), so pressing `Space` to commit Chinese text or insert spaces while renaming never triggers QuickLook unexpectedly (thanks to `@420024` in `#112`).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.32-Setup.exe` / `Tools3000-v1.6.32-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.32**（以已正式发布的 **v1.6.31** 为对比基线）。本版本聚焦剪贴板历史浏览效率与高频交互稳定性，集中落地 3 项社区反馈改进：

### 1. 剪贴板历史新增三档列表密度，单页轻松浏览 20+ 条
- **舒适卡片 / 标准双行 / 紧凑单行随心切换**（感谢 `@lucky6star9` 在 `#113` 提出的建议）：
  - **舒适卡片（默认）**：保留经典三行大卡片、来源应用胶囊、多行预览与大图缩略图；
  - **标准双行**：高度减半，单页可展示约 **10–13 条**，兼顾单行摘要与来源应用图标；
  - **紧凑单行**：单条精炼至紧凑单行高度，单页轻松展示 **20 余条**历史记录，同时守住清晰饱满的字号字重、迷你图片缩略图/色块、悬停快捷图标条（复制/贴图/置顶/删除）、多选、拖拽直贴与右侧完整详情预览，5,000 条虚拟滚动依旧流畅满帧，翻页键步长随密度智能适配；
- **面板一键瞬切 + 设置页同步记忆**：在剪贴板面板筛选栏右侧直接点击密度切换按钮即可 0 延迟循环切换三档视图，同时在 `设置 -> 剪贴板历史 -> 历史列表显示密度` 双向实时同步并持久保存（完整支持 16 语种、深浅主题与 RTL 布局）。

### 2. 彻底修复剪贴板「失去焦点立即隐藏」不立马生效的问题
- **快捷键呼出后点窗外即刻隐藏**（感谢 `@beipuo` 在 `#117` 提供的精准复现）：修复开启「失去焦点时自动隐藏面板」后，用快捷键弹出剪贴板直接点击桌面或外部窗口空白处未立即隐藏、需要先点一次剪贴板再点空白处才隐藏的问题；同时解除鼠标手势暂停/关闭对窗外点击监听的连坐影响，无论手势是否开启，首次点击外部任意区域均可立即隐藏。

### 3. 修复桌面新建文件夹重命名按空格误弹快速预览（QuickLook）
- **中英文重命名彻底告别空格冲突**（感谢 `@420024` 在 `#112` 提供的复现步骤与诊断日志）：全面加固桌面与资源管理器行内重命名编辑态识别（覆盖文本光标 Caret、系统真实输入线程、桌面与文件夹视图下可见重命名编辑框以及中文输入法组字/候选态），现在在桌面新建文件夹并输入中文后按空格选词或输入空格，均不再误触空格快速预览。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.32-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.32-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.32-Setup.exe` | `bf9f7f285ab612d8f15c23bbf694bf9b37c387d917cc0db72d948da4dd07579e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/bf9f7f285ab612d8f15c23bbf694bf9b37c387d917cc0db72d948da4dd07579e) |
| `Tools3000-v1.6.32-win-x64-portable.zip` | `ffb98d6b82f9f11efd6eea2b2c0c74cf1d1216899e8ca1db4180e5ba41393f4f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ffb98d6b82f9f11efd6eea2b2c0c74cf1d1216899e8ca1db4180e5ba41393f4f) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.32-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
