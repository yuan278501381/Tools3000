# Tools3000 v1.6.33 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.33** (compared against **v1.6.32**). This targeted hotfix and polish release resolves a critical clipboard crash when assigning items to groups from the card context menu, elevates Clipboard History selection and multi-select visuals, and refines top-bar clear discoverability and full-footer window dragging:

1. **Fixed Clipboard Disappearing & Becoming Unresponsive When Assigning to a Group** (`#119`, thanks to `@DemoorBug`)
   - **Resolved Context-Menu "Move to Group" Crash**: Fixed a reproducible crash triggered when creating a group and moving a clipboard entry into it via the card right-click menu, which previously caused the Clipboard History panel to vanish until Clipboard History was disabled and re-enabled.
   - **Built-In Runtime Protection & Auto-Recovery**: Added defensive callback containment and automatic runtime recovery so Clipboard History stays responsive and never requires a manual module reset.

2. **Refined Clipboard History Selection Highlight & Unified Circular Order Badges**
   - **Elevated Five-State Card Hierarchy**: Replaced the harsh high-saturation blue box outline and full-height edge bar with soft accent-tinted surfaces, subtle `1px` hairline borders, and a floating inset pill indicator on the active preview item—adapting seamlessly across Dark/Light themes, all 6 accent colors, all three list densities, and Arabic RTL.
   - **Unified Circular Multi-Select Order Badges**: Merged the redundant checkbox + circle number pair into a single clean circular control (an understated ring when unchecked, smoothly transitioning into a solid accent circle showing selection order `1`, `2`, `3` when checked) that aligns naturally with the circular `Alt+1..9` badges while clearly separating active preview focus from multi-selected items.

3. **Clearer Top-Bar "Clear" Control & Full-Width Bottom-Bar Dragging**
   - **Distinct "Clear (Keep Pinned)" Button**: Upgraded the top-bar clear control into a subtle pill button with a short "Clear" label separated from window controls by a crisp vertical divider, while preserving the 3-second two-step confirmation guard (auto-collapsing cleanly on narrow widths).
   - **Drag Window Anywhere Along the Footer**: The entire bottom shortcut hint bar and persistence badge area now supports smooth window dragging and double-click maximize without interfering with bottom-edge window resizing.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.33-Setup.exe` / `Tools3000-v1.6.33-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.33**（以已正式发布的 **v1.6.32** 为对比基线）。本版本第一时间修复社区反馈的剪贴板归入分组必现闪退问题，并全面升级剪贴板列表选中高亮、多选序号徽章、顶栏清空分区与底栏全幅拖窗体验：

### 1. 彻底修复剪贴板右键「归入分组」导致面板消失与唤不出的问题
- **根治归入分组必现闪退**（感谢 `@DemoorBug` 在 `#119` 提供的精准复现与诊断日志）：彻底修复新建分组后，在剪贴板卡片上点击右键选择「归入分组」导致剪贴板面板瞬间消失、后续按快捷键无法再次呼出、必须关闭/卸载剪贴板模块再重开才能恢复的问题；
- **新增界面异常防波堤与自动自愈重建**：同步为剪贴板原生面板增加回调异常隔离与运行时自动恢复机制，极端场景下自动无感重启恢复，彻底杜绝剪贴板面板失联。

### 2. 剪贴板列表选中高亮与多选徽章视觉重塑
- **微晶柔染底面 + 1px 细柔边 + 内缩悬浮焦点微胶囊**：告别此前“纯白底配高饱和纯蓝硬框 + 贴边撞圆角粗蓝条”的生硬观感，升级为温和主题色微染表面、克制 `1px` 半透微晶柔边以及 WinUI 3 风格的左侧内缩悬浮全圆角焦点微胶囊，同步适配深浅双主题、全部 6 色动态主题色、舒适/标准/紧凑三档密度与阿拉伯语 RTL 镜像；
- **正圆形二合一融合有序多选徽章**：将多选模式中原先冗余并排的「复选框 + 序号圆球」融合为单个精致的正圆形控件——未勾选时为轻盈细圆环，勾选后原地变为实心主题色正圆序号珠（`1` / `2` / `3`），与常规模式的 `Alt+1..9` 圆形序号标自然对齐；同时清晰区分「当前右侧预览焦点态」与「多选已勾选集合态」，视觉层次干净利落。

### 3. 剪贴板顶栏「清空（保留置顶）」视觉分区与底栏全幅拖窗
- **顶栏「清空」按钮一目了然**：将原先容易淹没在右上角窗口控制图标中的「清空（保留置顶）」入口，升级为带淡色胶囊底、细边框与「清空」简短文字的独立按钮，并以 `1px` 竖线与右侧窗口控制区清晰分隔（窄窗自动收拢保宽，完整保留 3 秒两段红色确认防误删）；
- **底栏任意区域顺滑拖窗**：剪贴板底部快捷键提示栏与「关机重启持久保留」整条底栏全面支持鼠标直接拖拽移动窗口与双击最大化，鼠标放在底栏任意文字或空白处均可拖窗，且不干扰底边缩放热区。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.33-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.33-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
