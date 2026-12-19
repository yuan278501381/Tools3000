# Tools3000 v1.7.8 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.8** (compared against **v1.7.7**). This focused maintenance release fixes missing non-Chinese translations across Window Manager and Search column menus, eliminates horizontal header jumping across Settings pages while keeping forms readable on ultrawide displays, and hardens the installer against self-renaming during in-place upgrades:

1. **Complete Translations Across Window Manager & Search Column Menus** (`#349`, thanks to `@GKN472`)
   - **Window Manager & Search Table Localization**: Added **160 missing strings** across all 16 interface languages (`windowManager.gpuiTabs.*` covering **Workspaces**, **Quick Switch**, and **Utilities & Keys**; `search.tableExt.*` covering the Search column management menu and resize/reorder toasts; plus WebDAV, S3 endpoint, and history search placeholders).
   - **Eliminated i18n Gate Blind Spot**: Upgraded `check-i18n.mjs` to strip only individual `#[cfg(test)]` items lexically while preserving line numbers instead of truncating files at the first `#[cfg(test)]`, preventing production UI code after early test helpers from ever bypassing localization checks again.

2. **Unified Left-Anchor Settings Layout Without Ultrawide Form Stretching** (`#126`, thanks to `@LiangDongXing-cn` for `#350`)
   - **Zero Horizontal Header Jump & Symmetric Margins**: Added symmetric `4px` inner breathing space next to the sidebar (automatically mirrored in RTL) and aligned every page title, subtitle, and secondary tab bar to the exact same left anchor so switching pages never shifts headers sideways.
   - **Dual-Track Width Policy**: Multi-column workbenches and wide tables (`Stats`, `Performance`, `Window Manager`, `Mouse Gestures`, `Key Remapper`, `Hotkeys`, `Capture`, `OCR`, `History`, `Search`, `Workflows`, `Plugins`, and `File Locksmith`) now expand freely across large monitors (removing the old `1160px` cap in Gesture table column auto-upgrade), while pure toggle/input forms stay anchored at a comfortable `1000px` reading width so titles and switches are never separated across ultrawide screens.

3. **Installer Self-Protection During In-Place Upgrades** (`#351`, thanks to `@Yafine`)
   - **Excluded Active Installer Path**: Excluded `{srcexe}` during install-time locked-file inspection and NTFS rename-aside evacuation so running `Tools3000-Setup.exe` from inside the target installation folder can never accidentally rename the active installer itself and trigger a source-read failure.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.8-Setup.exe` / `Tools3000-v1.7.8-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.8**（以已正式发布的 **v1.7.7** 为对比基线）。本次版本聚焦修复非中文界面漏译、统一设置页布局锚点并兼顾超宽屏可读性，以及加固覆盖安装时的安装包自身防护：

### 1. 彻底修复窗口管理与搜索列管理菜单漏译（`#349`，感谢 `@GKN472`）
- **补全 16 语种共 160 条缺失词条**：一次性补齐英文及其他 14 个非中文界面下 **Window Manager（Workspaces / Quick Switch / Utilities & Keys 三个子页）**、**搜索结果表格列管理菜单与自适应提示**，以及 WebDAV / 对象存储 Endpoint / 历史搜索占位符的全部译文，切换语言后不再回退显示中文。
- **根治多语言门禁截断盲区**：将静态门禁 `check-i18n.mjs` 从按首个 `#[cfg(test)]` 一刀截断文件尾部升级为词法级精准剥离单个 `#[cfg(test)]` 项并保真行号，彻底杜绝 20 余个源文件前中部存在测试辅助函数时后续生产 UI 文案逃逸审查。

### 2. 统一设置页左锚点双轨布局并补齐靠侧栏呼吸留白（`#126`，感谢 `@LiangDongXing-cn` 提交 `#350`）
- **切页零横跳与对称外框留白**：补齐主内容区靠侧栏一侧 `4px` 内边距（左/右/下对称，RTL 自动镜像），并让全站页头大标题、副标题与二级分段 Tab 轨统一铺满左对齐，切换任意模块时页头纹丝不动。
- **工作台吃满大屏 + 表单舒适限宽**：多栏工作台与宽表格页（数据统计、内存策略、窗口管理、鼠标手势、键盘映射、快捷键一览、截图与录屏、识字与翻译、截图历史、文件搜索、动作流、功能模块、文件占用解锁）铺满可用宽度（同步解除手势规则表旧 `1160px` 封顶，2K 屏高缩放下也可自动升级 5 列排版）；纯开关与输入表单卡片统一限宽 `1000px` 逻辑左对齐（RTL 自动右对齐），避免带鱼屏将标题与开关拉开两千像素。

### 3. 加固覆盖安装时的安装包自身路径防护（`#351`，感谢 `@Yafine`）
- **排除安装程序自身路径 (`{srcexe}`)**：在安装期文件占用检测与 NTFS 原地改名腾位逻辑中显式跳过当前正在运行的安装包自身路径（仅安装态生效，兼容卸载程序），防止将 `Tools3000-Setup.exe` 放在目标安装目录内覆盖运行时误改名自身而触发读取源数据错误。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.8-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.8-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
