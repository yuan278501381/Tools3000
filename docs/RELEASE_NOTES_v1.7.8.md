# Tools3000 v1.7.8 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.8** (compared against **v1.7.7**). This release unifies all 24 Settings pages and secondary modals for every display size from 1280px laptops to 4K/ultrawide monitors, delivers the redesigned SnapZones layout editor and wheel-switch filtering, fixes missing non-Chinese translations across Window Manager and Search column menus, and hardens the installer against self-renaming during in-place upgrades:

1. **Unified 1400px Centered Settings Container & Responsive Expandable Modals** (`#126`, thanks to `@LiangDongXing-cn` for `#350`)
   - **Zero Header Jump & Consistent Edges Across All 24 Pages**: Added symmetric `4px` inner breathing space next to the sidebar (automatically mirrored in RTL) and aligned every page title, subtitle, secondary tab bar, workbench, and settings card to a single `1400px` centered container—filling 100% of 1280px–1080p@125% displays while staying cleanly balanced and aligned on 2K/4K/ultrawide monitors with zero mismatched half-width cards.
   - **Viewport-Adaptive Modals with One-Click Full Expand & Wide Split Gesture Editor**: Replaced hardcoded pixel caps on secondary modals (`What's New`, `Feedback`, `Window Picker`, `Hotkey Exclusions`, `Gesture Editor`) with responsive viewport-clamped sizing tiers, added a **Expand / Restore** header button (`94% × 92%` viewport), and enabled automatic side-by-side dual-column layout in the Gesture Editor when `>= 960px` wide (gracefully stacking on smaller screens).

2. **Redesigned SnapZones Layout Editing & Strict Wheel-Switch Filtering** (`#312`, thanks to `@LiangDongXing-cn` for `#352`)
   - **Direct Preview Editing & Live Monitor Gallery**: Moved the layout gallery and creation panel above the live monitor preview, added a persistent right-side **Layout Actions** panel supporting add/split/delete blocks, free-canvas dragging, and `1%` percentage steppers/inputs, and kept built-in templates read-only (rename/duplicate) while deleting custom layouts falls back to the previous available layout.
   - **Strict Wheel-Switch Filtering & Binding Persistence**: Persisted per-layout `wheelSwitchEnabled` checkboxes across C++ / Rust / GPUI so excluded layouts are never cycled by mouse wheel, normalized Canvas percentage coordinates, synced global gap previews optimistically, and prevented stale offline monitor bindings from resurfacing after restart.

3. **Complete Translations Across Window Manager & Search Column Menus** (`#349`, thanks to `@GKN472`)
   - **Window Manager & Search Table Localization**: Added **160 missing strings** across all 16 interface languages (`windowManager.gpuiTabs.*` covering **Workspaces**, **Quick Switch**, and **Utilities & Keys**; `search.tableExt.*` covering the Search column management menu and resize/reorder toasts; plus WebDAV, S3 endpoint, and history search placeholders).
   - **Eliminated i18n Gate Blind Spot**: Upgraded `check-i18n.mjs` to strip only individual `#[cfg(test)]` items lexically while preserving line numbers instead of truncating files at the first `#[cfg(test)]`.

4. **Installer Self-Protection During In-Place Upgrades** (`#351`, thanks to `@Yafine`)
   - **Excluded Active Installer Path**: Excluded `{srcexe}` during install-time locked-file inspection and NTFS rename-aside evacuation so running `Tools3000-Setup.exe` from inside the target installation folder can never accidentally rename the active installer itself.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.8-Setup.exe` / `Tools3000-v1.7.8-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.8**（以已正式发布的 **v1.7.7** 为对比基线）。本次版本全面统一了 24 个设置页与二级弹窗在全尺寸屏幕矩阵下的自适应体验，合入磁吸分屏布局编辑重构与滚轮切换过滤，彻底修复非中文界面漏译，并加固覆盖安装时的安装包自身防护：

### 1. 全站统一 1400px 对称居中容器与二级弹窗自适应展开（`#126`，感谢 `@LiangDongXing-cn` 提交 `#350`）
- **24 页上下严丝合缝、切页零横跳**：补齐主内容区靠侧栏一侧 `4px` 对称留白（RTL 自动镜像），页头、二级 Tab 轨、工作台横条与表单卡片统一收敛至单一 `1400px` 居中容器——在 `1280px` 笔记本 / 竖屏 / `1080p@125%` 下自动 100% 铺满零浪费，在 `2K / 4K / 21:9 / 32:9` 带鱼屏下对称居中、上下齐平，彻底消灭「上宽下窄」与单侧空洞。
- **二级弹窗告别固定小框 + 一键展开全幅 + 手势编辑宽屏双栏**：废除「版本更新日志」「问题反馈」「窗口/应用选择」「快捷键排除名单」「手势规则编辑器」的固定像素封顶，统一升级为按视口比例钳制的弹性尺寸；顶栏新增 **「展开全幅 / 还原大小」** 按钮（`94% × 92%`），且鼠标手势编辑器在宽度 `>= 960px` 时自动切为舒适的左右双栏（左画布与摇杆，右动作与参数），小屏自动回退单栏。

### 2. 优化磁吸分屏布局编辑交互并完善滚轮切换过滤（`#312`，感谢 `@LiangDongXing-cn` 贡献 `#352`）
- **预览区直接编辑与新建所见即所得**：布局缩略图画廊与新建面板上移至预览显示器上方，右侧新增常驻「布局操作」列，支持添加/拆分/删除区块、自由布局拖拽移动与 `1%` 百分比精确微调；内置模板保持只读可重命名与复制副本，删除自定义布局后自动回退激活前一个可用布局。
- **严格过滤滚轮切换与过期绑定防复活**：跨 C++ / Rust / GPUI 显式持久化每套布局的「参与滚轮切换」勾选状态并严格过滤，修复 Canvas 百分比坐标兼容与全局分区间距预览同步，彻底根治过期显示器绑定清理后重启复活的问题。

### 3. 彻底修复窗口管理与搜索列管理菜单漏译（`#349`，感谢 `@GKN472`）
- **补全 16 语种共 160 条缺失词条**：一次性补齐英文及其他 14 个非中文界面下 **Window Manager（Workspaces / Quick Switch / Utilities & Keys 三个子页）**、**搜索结果表格列管理菜单与自适应提示**，以及 WebDAV / 对象存储 Endpoint / 历史搜索占位符的全部译文，切换语言后不再回退显示中文。
- **根治多语言门禁截断盲区**：将静态门禁 `check-i18n.mjs` 升级为词法级精准剥离单个 `#[cfg(test)]` 项并保真行号，杜绝测试辅助函数置于文件前中部导致后续生产文案逃逸审查。

### 4. 加固覆盖安装时的安装包自身路径防护（`#351`，感谢 `@Yafine`）
- **排除安装程序自身路径 (`{srcexe}`)**：在安装期文件占用检测与 NTFS 原地改名腾位逻辑中显式跳过当前正在运行的安装包自身路径（仅安装态生效，兼容卸载程序），防止将 `Tools3000-Setup.exe` 放在目标安装目录内覆盖运行时误改名自身而触发读取源数据错误。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.8-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.8-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
