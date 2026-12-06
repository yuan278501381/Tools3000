# Tools3000 v1.6.29 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.29** (compared against **v1.6.28**). This release resolves three high-impact community reports across Clipboard History, Screenshot Capture, and Mouse Gestures, and delivers a major redesign of the open public statistics dashboard:

1. **Zero-Intrusion Spreadsheet Clipboard Protection (`#92`, thanks to `@wanchayuxia-prog`)**
   - **Fixed WPS / Excel Cell Copy & Paste Corruption**: Fixed a compatibility issue where copying numeric or text cells in WPS Spreadsheets or Microsoft Excel while Tools3000 Clipboard History was active could record cells as bitmap images and break in-sheet pasting with malformed HTML fragments.
   - **Clean Text Capture + Full Chart Preservation**: Spreadsheet cells are now captured cleanly as plain text without triggering delayed bitmap/HTML rendering inside the host spreadsheet app, while pure embedded charts or images copied from spreadsheets continue to be saved as full-resolution images. Malformed clipboard HTML payloads are also validated and filtered automatically.

2. **Instant Screenshot QR Code Recognition, Copy & Safe Link Opening (`#93`, thanks to `@MichaelZiYan`)**
   - **Live Selection QR Radar**: Selecting any region containing one or more QR codes during screenshot capture now automatically decodes them in the background and surfaces a compact frosted-glass action pill next to the selection—zero extra clicks required.
   - **One-Click Copy, Safe Open & Multi-QR Cycling**: Click `Copy link` / `Copy` to copy decoded content straight to the clipboard, or click `Open` on validated `http://` / `https://` links to open directly in your default browser (non-HTTP/unsafe schemes are strictly blocked). When multiple QR codes appear in one selection, a compact `1/N` switcher lets you cycle cleanly between them. Hold `Ctrl` while clicking to keep the capture overlay open for further annotation.

3. **Native Windows 10/11 Virtual Desktop Switching, Loop Wrap-Around & VM Escape (`#91`, thanks to `@wanchayuxia-prog`)**
   - **Native Virtual Desktop API & Loop Wrap-Around**: Upgraded virtual desktop switching gestures (`Next Desktop` / `Previous Desktop`) to use Windows 10/11 native virtual desktop interfaces instead of brittle keyboard simulation, and added a new **Loop Virtual Desktop Switching** option (`Settings -> Mouse Gestures`, enabled by default) so scrolling past the last desktop seamlessly wraps back to the first (and vice versa).
   - **Reliable Return from Hyper-V & Remote Desktop Sessions**: Fixed an issue where switching onto a virtual desktop running Hyper-V or Remote Desktop prevented switching back via wheel gestures. Non-fullscreen VM/RDP windows now limit auto-bypass strictly to their inner guest viewport (keeping the title bar responsive), enabled screen-edge wheel gestures remain available as an instant escape channel, and explicit app scope rules always override automatic bypass.

4. **Redesigned Public Open Statistics Dashboard (`https://tools3000.org/stats.html`)**
   - **Balanced Visual Hierarchy & Interactive Trends**: Rebuilt the public zero-PII statistics dashboard with quick section navigation pills, KPI period-over-period badges and DAU/MAU stickiness metrics, active-window DAU trend focus with floating hover tooltips, segmented proportion bars across all cards, and a dedicated **Language Distribution** panel covering all 16 UI languages and the 26 coarse Windows primary-language buckets across all 16 website locales (including Arabic RTL).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.29-Setup.exe` / `Tools3000-v1.6.29-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.29**（以已正式发布的 **v1.6.28** 为对比基线）。本版本重点解决社区反馈的 WPS/Excel 表格复制兼容、截图实时二维码识别复制打开、虚拟机场景切回虚拟桌面与循环切换等三大高频体验痛点，并同步全面升级官网零隐私公开统计看板：

### 1. WPS / Excel 表格单元格剪贴板零侵扰护航（`#92`，感谢 `@wanchayuxia-prog` 反馈）
- **根治表格复制被误存为图片与粘贴带 HTML 属性乱码**：修复开启 Tools3000 剪贴板历史时，在 WPS 表格 / Excel 中复制数字或文本单元格会被误记录为图片，并在表格内粘贴时出现 `table border=0...` 残缺 HTML 属性乱码的问题；
- **纯文本精准留存 + 纯图表完整兼容**：针对电子表格单元格改为静默纯文本采集，绝不提前拉取表格软件的延迟位图/HTML 渲染，彻底保护表格内部粘贴格式与公式结构；从表格中直接复制纯图片或独立图表时仍完整记录为高清图片，并同步对破损 HTML 片段做双向校验拦截。

### 2. 截图选区实时二维码识别：一键复制内容与安全直达链接（`#93`，感谢 `@MichaelZiYan` 建议）
- **框选即自动识别，无需手动点按钮**：截图框选包含二维码的区域后，后台自动无感解码，并在选区旁贴合浮现半透明微晶操作胶囊，支持深浅双主题与高分屏清晰渲染；
- **一键复制、直达网页与多码切换**：若二维码为合法 `http://` / `https://` 网址，提供「复制链接」与「打开」双按钮一键直达默认浏览器（严格拦截非安全协议）；普通文本提供「复制」按钮；同一选区内存在多个二维码时自动出现 `1/N` 切换器。点击操作后默认自动收起截图，按住 `Ctrl` 点击可保留截图界面继续标注。

### 3. 跨 Windows 10/11 原生虚拟桌面切换、首尾循环切换与虚拟机顺畅切回（`#91`，感谢 `@wanchayuxia-prog` 反馈与建议）
- **原生虚拟桌面直切 + 首尾循环环绕**：将鼠标手势切换上/下一个虚拟桌面升级为直接调用 Windows 10/11 原生虚拟桌面接口，摆脱虚拟按键注入在 Hyper-V / 远程桌面窗口下被吞键的限制；同时在 `设置 -> 鼠标手势` 中新增 **「循环切换虚拟桌面」** 开关（默认开启），滚到最后一个桌面后继续滚动可无缝回到桌面 1，反向亦然；
- **Hyper-V / 远程桌面多路丝滑切回**：修复切入运行 Hyper-V 虚拟机或远程桌面的虚拟桌面后无法通过手势切回的问题——窗口化 VM/RDP 仅在内部客户区画面自动避让，悬停标题栏或窗外空白处可直接右键+滚轮切回；已启用的屏幕边缘滚轮（如屏幕顶边滚轮）不受 VM 避让阻断，且在手势作用范围中为对应程序添加自定义规则时始终优先于默认避让。

### 4. 官网公开透明统计看板全面重构（https://tools3000.org/stats.html）
- **均衡双栏布局与交互式趋势洞察**：全新升级零隐私公开统计页，新增快速锚点跳转条、KPI 环比涨跌徽章与 DAU/MAU 粘性比、30 天 DAU「活跃期聚焦 / 完整 30 天」双视角切换与跟随式悬浮详情浮窗、全卡片顶部多段堆叠占比彩条，以及一键复制协议抓包 URL / `curl` 命令；
- **16 语种界面与 26 桶系统主语种专题宽卡**：新增跨列「语言分布」专题面板，实时汇总覆盖语种数与全球非简中用户占比，支持全部 16 语种界面与阿拉伯语 RTL 镜像无溢出浏览，并完整适配 v1.6.28+ 的 26 个 Windows 系统主语种零 PII 粗桶统计展示。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.29-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.29-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.29-Setup.exe` | `2b85a2970600b281a3db18a76531f31505f2ea63f06ca3d28d964c9c3118d016` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2b85a2970600b281a3db18a76531f31505f2ea63f06ca3d28d964c9c3118d016) |
| `Tools3000-v1.6.29-win-x64-portable.zip` | `cbce87afec38e6e9ec9d8ddd900cebcfff111f4c20a044553e2b488fc98cdce6` | [VirusTotal 查验](https://www.virustotal.com/gui/file/cbce87afec38e6e9ec9d8ddd900cebcfff111f4c20a044553e2b488fc98cdce6) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.29-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
