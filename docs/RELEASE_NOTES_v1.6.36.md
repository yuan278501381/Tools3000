# Tools3000 v1.6.36 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.36** (compared against **v1.6.35**). This focused polish release makes moving the cursor between a **Screen Pin** and its **external companion toolbar** rock-solid across wide pins, multi-pin layouts, and rapid mouse movements:

1. **Screen Pins: Rock-Solid External Toolbar Hover Corridor & Multi-Pin Stability**
   - **Four-Way Safe Trapezoid Hover Corridor**: Replaced the narrow flat seam check with a full-edge safe trapezoid corridor spanning from any corner of wide or tall pins straight to the external toolbar (across top, bottom, right, and left docking), eliminating unexpected toolbar dismissal when moving diagonally from the left/right edges of a large pin toward the centered toolbar.
   - **Unified Grace Period & Zero Mid-Hover Dismissal**: Consolidated hover-leave arbitration with a natural `220ms` grace period and two-way hover keep-alive, completely eliminating the race where a pending fade-out timer could close the toolbar right under the cursor after entering it.
   - **Tooltip, Menu, Drag-Release & Multi-Pin Polish**: Moving onto a button's floating shortcut tooltip no longer dismisses the toolbar; opening the group/context menu keeps the bar steady without flicker; releasing a pin after dragging immediately restores the toolbar if the cursor remains over the pin; neighboring pins adjacent to the 6dp gap politely yield while you cross to the active pin's toolbar instead of stealing it; and unchanged pin repaints (such as background OCR completion) no longer trigger redundant toolbar redraws.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.36-Setup.exe` / `Tools3000-v1.6.36-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.36**（以已正式发布的 **v1.6.35** 为对比基线）。本版本专门针对 **屏幕贴图外置工具栏的悬停与跨区移动体验** 进行了深度稳定性加固，彻底解决鼠标从贴图移向上方工具栏时偶发消失及一系列关联微交互问题：

### 1. 屏幕贴图外置工具栏悬停走廊与跨窗状态机深度加固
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
