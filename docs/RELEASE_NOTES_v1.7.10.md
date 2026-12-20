# Tools3000 v1.7.10 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.10** (compared against **v1.7.9**). This release eliminates large-index disk write amplification in the background search service, adds dedicated desktop and `.lnk` shortcut search alongside a refined Search settings experience, fixes screenshot focus capture while the Windows 11 Start Menu is open, upgrades double-click pin folding into a compact rounded corner thumbnail, and introduces subtle first-run discovery cues for both Search settings and capture toolbar/shortcut customization:

1. **Eliminated Search Index Disk Write Amplification (`#372`, `@dsyrock`)**
   - **Incremental Delta Sidecar Persistence**: Instead of rewriting the entire hundreds-of-megabytes `Tools3000.db` file every 5-20 minutes or on shutdown, the search service now keeps the main snapshot read-only memory-mapped and writes only lightweight incremental changes to `Tools3000.db.delta` (typically tens of KB to a few MB per flush), reducing daily disk writes by orders of magnitude.
   - **Journal-Aware & Adaptive Compaction**: Compaction frequency now scales automatically with index size (up to 12 hours for >=300 MB databases) while actively watching the real NTFS USN journal window to stay resilient across reboots, with dual-checksum fallback protection against power loss.

2. **Shortcut Search, Refined Search Settings & First-Run Discovery (`#318`, `@xiaadd`)**
   - **Dedicated 7th Result Type - Shortcuts**: Added **Shortcuts** as an independent, reorderable, toggleable category in Search results (scanning user and public Desktop `.lnk`/`.url`/`.appref-ms` items, including redirected Desktop folders), plus a **Shortcuts** filter tab and `lnk:` / `shortcut:` search prefixes with automatic path deduplication.
   - **Reliable Start Page on Empty Input (`#318`, `@xiaadd`)**: Fixed cold-start, window-rebuild, and async-response races that previously reverted **Quick Start Page** back to showing all files.
   - **Clearer Settings Layout & Discoverable Entry**: Renamed empty-input wording to **When Empty** (**All Files** / **Quick Start Page**) and moved it near the top of **View & Sort**, promoted **Match Full Path** to the top of **Search & Interaction**, and upgraded the Search top-bar settings icon into a persistent **Settings** pill (`Ctrl+,`) with a gentle one-time highlight dot that permanently settles after the first click.

3. **Reliable Screenshot Focus Over Windows 11 Start Menu (`#370`, `@sky9639`)**
   - Fixed an issue on Windows 11 (including 4K HiDPI and HDR setups) where triggering a screenshot while the Start Menu, Search, or Notification Center was open prevented the capture overlay from taking focus or staying on top.

4. **Visual Rounded Corner Thumbnail for Folded Pins (`#368`, `@17351590701`)**
   - **Instant Visual Recognition**: Double-clicking a pinned screenshot now folds it in place at the clicked point into a compact `56x56 DIP` rounded thumbnail showing a cropped corner of the image rather than a plain text pill, with smart padding skip for text notes and checkerboard backing for transparent PNGs.
   - **Low Memory Preserved**: Generates a tiny `<= 64 KB` thumbnail before releasing GPU textures and cold-compressing large 4K images, keeping folded pins virtually weightless.

5. **Clearer Capture Toolbar & Shortcut Customization Entry**
   - Updated the **More Tools** footer entry to **Customize Toolbar & Shortcuts** across all 16 languages and added a progressive one-time discovery dot trail (`...` -> **Customize Toolbar & Shortcuts** -> **Edit shortcuts**) that clears each stage automatically once visited.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.10-Setup.exe` / `Tools3000-v1.7.10-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.10**（以已正式发布的 **v1.7.9** 为对比基线）。本次版本重点根治了大文件库场景下的搜索索引磁盘写放大问题，为 `Alt+Space` 全局搜索新增独立的「快捷方式」搜索与排序类别并优化设置入口体验，修复 Windows 11 开始菜单展开时截屏无法获焦的问题，将贴图双击折叠升级为直观的圆角截图缩略方砖，并为搜索设置与截屏工具栏/快捷键定制增加了克制的首次发现引导：

### 1. 根治大文件库场景下搜索索引持续磁盘写放大（`#372`, `@dsyrock`）
- **主库只读 + 轻量增量侧车落盘**：搜索服务不再每 5~20 分钟或关机时重复重写数百 MB 的整份 `Tools3000.db`，而是保持主快照只读零拷贝映射，仅将运行期新增/变更的少量增量记录写入轻量侧车 `Tools3000.db.delta`（单次写入由数百 MB 降至几十 KB ~ 几 MB），将日写入量降低数个数量级。
- **自适应整理与断电容错**：根据索引体积动态拉长整库整理周期（300 MB 以上大库默认 12 小时），同时实时感知系统 NTFS 变更日志剩余窗口防止重启重扫；增量文件自带双重完整性校验，异常断电可无感安全回退。

### 2. 全局搜索新增「快捷方式」类别、修复空态启动页并优化设置体验（`#318`, `@xiaadd`）
- **新增第 7 类「快捷方式」独立搜索与排序**：支持扫描用户与公共桌面（含重定向桌面）的 `.lnk` / `.url` / `.appref-ms` 快捷方式并在「综合排序顺序」中自由拖拽排序或单独开关；新增「快捷方式」分类标签与 `lnk:` / `shortcut:` / `快捷方式:` 语法，自动与普通文件结果去重。
- **彻底修复「快捷启动页」自动恢复为显示全部文件（`#318`, `@xiaadd`）**：消除冷启动、窗口销毁重建及后台异步回包覆盖空输入设置的多处竞态，设置后长期稳定生效。
- **设置项重排与常驻「设置」入口**：将空输入选项更名为更直观的 **「未输入时显示」**（`全部文件` / `快捷启动页`）并提至「视图与排序」靠前位置，将 **「匹配完整路径」** 提至「检索与交互偏好」首位；顶栏设置入口升级为带文字的常驻 **「设置」** 胶囊并支持 `Ctrl+,` 一键开关，首次未打开过时附带柔和主题色圆点引导，点击一次后永久恢复低调常驻。

### 3. 修复 Windows 11 开始菜单展开时截屏无法获取焦点（`#370`, `@sky9639`）
- 修复 Windows 11（含 4K 高分屏与 HDR 场景）在开始菜单、系统搜索或通知中心展开时呼出截屏，覆盖层无法正常获得焦点或被系统浮层压制的问题，实现毫秒级稳定置顶响应。

### 4. 贴图双击折叠升级为直观的「截图一角」圆角缩略方砖（`#368`, `@17351590701`）
- **原地缩略、一眼辨识**：双击贴图收起不再是单调的纯文字胶囊，而是在双击落点原地收起为紧凑的圆角小方砖，直接展示截图一角局部画面；文本卡片自动跳过外圈留白，透明 PNG 自动贴合有内容区域并衬底柔和棋盘格防止点穿。
- **保持低内存占用**：折叠前生成极小预览微图并立即释放大图显存与冷压缩原图，即使同时折叠多张 4K 贴图依旧保持极低内存占用。

### 5. 截屏工具栏「自定义工具栏 & 快捷键」文案升级与三级首次轻引导
- 将截屏工具栏「更多工具」底部入口升级为 **「自定义工具栏 & 快捷键」**（16 语种同步更新），让快捷键自定义入口一目了然。
- 新增克制的三级级联首次发现小圆点（主工具栏 `...` -> `自定义工具栏 & 快捷键` -> `编辑快捷键`）：仅在首次未探索时柔和提示，点开「自定义工具栏 & 快捷键」后外层圆点立即永久消散、仅在面板内保留「编辑快捷键」接力提示，点开一次快捷键编辑后全部永久静默。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.10-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.10-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
