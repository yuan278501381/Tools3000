# Tools3000 v1.6.36 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.36** (compared against **v1.6.35**). Alongside a major hover-stability overhaul for the Screen Pin external toolbar, this release delivers three highly requested community improvements covering instant search window residency, native **Arke** & upgraded **OneCommander** file manager integration, and QuickLook support for **OneCommander** and **Arke**:

1. **File Search: Optional Always-Resident Search Window for Instant Re-Opening** (Thanks `@xxxsjan`, `@wanchayuxia-prog` #131 & `@lijinbiao2026` #116)
   - Added a **Search Window Residency Policy** option under `File Search -> Service & Index -> Search Service Memory Policy`.
   - Keeps the default **Auto Idle Release** behavior unchanged for lean memory usage, while letting users switch with one click to **Keep Resident (Instant Open)** so the search window stays warm in memory and re-opens immediately without waiting for a cold reload after being idle.
   - Changes take effect immediately without restarting Tools3000, and the **Performance & Memory Governance** page now dynamically reflects your chosen residency policy with direct navigation back to the setting.
2. **Dialog Enhancer & Gesture Terminal: Native Arke File Manager Integration + Upgraded OneCommander Path Detection** (Thanks `@Jimokov` #127)
   - Natively integrates with **Arke**'s official integration protocol (supporting both active and split panes plus all open tabs).
   - In Windows Open/Save file dialogs, your configured quick-jump shortcut (default `Ctrl+T`, fully respecting any custom shortcut you bind) can now jump straight to your active Arke directory; the open-folders dropdown lists all open Arke tabs, and selecting a target inside Arke navigates in place cleanly.
   - Mouse-gesture terminal actions (`{{dir}}`) also automatically inherit the active Arke or OneCommander working directory, and OneCommander path detection now directly queries its official current-path endpoint for higher reliability.
3. **QuickLook Space Preview: Native OneCommander & Arke Adapters with Smart Text-Input Guard** (Thanks `@Roufoye` #129)
   - Press `Space` directly in **OneCommander** or **Arke** to preview the selected file instantly without touching the system clipboard.
   - Automatically detects inline rename boxes, filter fields, and search inputs inside modern file managers so `Space` passes through naturally while typing instead of accidentally opening QuickLook.
   - Both adapters include independent toggle switches under `Modules -> QuickLook Space Preview`.
4. **Screen Pins: Rock-Solid External Toolbar Hover Corridor & Multi-Pin Stability**
   - **Four-Way Safe Trapezoid Hover Corridor**: Replaced the narrow flat seam check with a full-edge safe trapezoid corridor spanning from any corner of wide or tall pins straight to the external toolbar (across top, bottom, right, and left docking), eliminating unexpected toolbar dismissal when moving diagonally from the left/right edges of a large pin toward the centered toolbar.
   - **Unified Grace Period & Zero Mid-Hover Dismissal**: Consolidated hover-leave arbitration with a natural `220ms` grace period and two-way hover keep-alive, completely eliminating the race where a pending fade-out timer could close the toolbar right under the cursor after entering it.
   - **Tooltip, Menu, Drag-Release & Multi-Pin Polish**: Moving onto a button's floating shortcut tooltip no longer dismisses the toolbar; opening the group/context menu keeps the bar steady without flicker; releasing a pin after dragging immediately restores the toolbar if the cursor remains over the pin; neighboring pins adjacent to the 6dp gap politely yield while you cross to the active pin's toolbar instead of stealing it; and unchanged pin repaints (such as background OCR completion) no longer trigger redundant toolbar redraws.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.36-Setup.exe` / `Tools3000-v1.6.36-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.36**（以已正式发布的 **v1.6.35** 为对比基线）。本版本重点带来了三项高频社区需求落地，并对屏幕贴图外置工具栏的悬停稳定性完成了深度加固：

### 1. 文件搜索新增「搜索窗口驻留策略（常驻秒开）」（感谢 `@xxxsjan`、`@wanchayuxia-prog` #131 与 `@lijinbiao2026` #116 反馈）
- 在 `文件搜索 -> 服务与索引 -> 搜索服务内存策略` 卡片中新增 **「搜索窗口驻留策略」** 选项：
  - **自动闲置回收（默认）**：保持原有低内存策略，窗口闲置超时后自动释放界面资源；
  - **常驻秒开**：隐藏后仍仅做轻量休眠、不再超时销毁界面实例，彻底消除长时间闲置后再次呼出搜索时的冷启动等待，做到随时毫秒级呼出。
- 切换后即时热生效，无需重启；同时 `性能与内存治理` 页面实时联动展示当前驻留策略，并支持一键跳转配置。

### 2. 对话框增强与手势终端原生支持 Arke 文件管理器，并升级 OneCommander 路径识别（感谢 `@Jimokov` #127 反馈与参考）
- 原生对接 **Arke** 官方集成协议，全面打通 Windows 打开/保存对话框增强体验：
  - 支持用户自定义的对话框快捷跳转热键（默认 `Ctrl+T`，完全跟随用户自定义配置，绝不写死）一键直跳 Arke 当前活动分栏目录；
  - 对话框「已打开文件夹」列表自动聚合 Arke 全部已打开标签页目录并去重展示，并支持向 Arke 原地导航切换目录；
  - 鼠标手势命令行动作的上下文工作目录同步自动识别 Arke 与 OneCommander 当前路径。
- 同步升级 **OneCommander** 路径读取通道，直接读取其官方当前路径接口，对话框跳转与手势终端目录识别更稳定准确。

### 3. 空格快速预览新增 OneCommander 与 Arke 原生适配及输入防误触保护（感谢 `@Roufoye` #129 反馈）
- 在 **OneCommander** 与 **Arke** 文件列表中选中文件后，直接按下 `Space` 即可触发空格快速预览，全程零剪贴板污染；
- 针对现代自绘界面新增智能文本输入焦点识别，在重命名、筛选过滤或地址栏输入时自动安全放行空格键，避免打字误呼出预览；
- 在 `模块管理 -> 空格快速预览` 卡片中新增 **OneCommander** 与 **Arke** 独立适配开关，可按个人习惯随时单独启停。

### 4. 屏幕贴图外置工具栏悬停走廊与跨窗状态机深度加固
- **全向安全梯形走廊，告别宽图斜移盲区**：将原先窄条缝隙判定升级为覆盖贴图整边到工具栏外缘的四向安全梯形走廊（同步支持上方、下方、超长竖图左/右侧外沿停靠）；在大宽图上从左上角或右上角斜着直奔居中工具栏，全程丝滑不中断，朝远离工具栏方向移出则干脆利落收起、绝不粘滞；
- **消除「鼠标已在工具栏上却突然消失」竞态**：建立统一的复合热区仲裁与 `220ms` 人类手腕自然离开宽限期，并打通外置工具栏双向悬停保活与独立鼠标离开追踪机制，彻底根除鼠标刚移上工具栏时被后台残留淡出倒计时误关、以及轻微甩过头就瞬间闪烁消失的问题；
- **全链路同源微交互一并打磨到位**：
  - 鼠标上滑进入按钮快捷键提示（Tooltip）气泡区时，不再误判为离开而关闭工具栏；
  - 首次移入贴图零延迟首帧显现外置工具栏，拖动贴图松手后若鼠标仍在贴图内立即自动恢复工具栏，无需再二次晃动鼠标；
  - 打开贴图分组菜单或右键菜单期间，外置工具栏平稳保活不乱闪；
  - 两张贴图上下紧挨摆放时，从下方贴图跨越细缝移往其上方工具栏不再被上方贴图被动路过抢走工具栏；
  - 后台 OCR 识别完成或光标划过文字块局部重绘时自动幂等去重，外置工具栏零冗余重绘与闪烁。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.36-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.36-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.36-Setup.exe` | `d111cbe1e46d24e084c56dec04e89d2a16d82afc526d5e357c38089f87d7a5a2` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d111cbe1e46d24e084c56dec04e89d2a16d82afc526d5e357c38089f87d7a5a2) |
| `Tools3000-v1.6.36-win-x64-portable.zip` | `4f8dd1dd95abd7177782a7e67f84a53fc0750298f32a25c643752a20f1e750ee` | [VirusTotal 查验](https://www.virustotal.com/gui/file/4f8dd1dd95abd7177782a7e67f84a53fc0750298f32a25c643752a20f1e750ee) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.36-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
