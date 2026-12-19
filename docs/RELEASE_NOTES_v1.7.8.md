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

5. **Multi-Profile Translation Services & Regional Adapters Across All 16 Languages** (`#345`)
   - **Isolated Per-Service Profiles**: Upgraded translation settings so every configured service saves its own endpoint, model, region, and DPAPI-encrypted credentials independently (`activeProfileId` + `profiles`), eliminating key overwrite or cross-endpoint leakage when switching providers and supporting cloud-backup secret sanitization/re-encryption.
   - **25-Service Locale-Aware Catalog & 5 New Native Adapters**: Added an **Add Service** grouped picker that automatically prioritizes local/domestic options for Simplified Chinese (`zh-CN`) and international options for the other 15 languages (including RTL Arabic), with keyless, global, and China-mainland presets (SiliconFlow, DashScope/Qwen-MT, Zhipu GLM, Volcengine Ark, Tencent Hunyuan, Kimi, MiniMax, OpenRouter, Groq, LM Studio, and more) plus 5 zero-dependency Win32 CNG adapters (**NiuTrans**, **Baidu Translate**, **Tencent Cloud TMT**, **Volcengine Translate**, and **Microsoft Azure Translator**).

6. **Per-Hotkey Fullscreen Force-Enable & Optional Left/Right Modifier Distinction** (`#357`, `#316`)
   - **Fullscreen Game Policy & Single-Key Overrides**: Exposed the global **Fullscreen Game Bypass Policy** (`Smart` / `Strict` / `Gesture Only` / `Off`) and added a dedicated **Keep Active in Fullscreen Games** toggle inside each hotkey's exclusion modal—so bare keys like `F1` can be explicitly exempted in games such as Lost Ark without disabling protection globally.
   - **Left/Right Modifier Constraints**: Added optional side-specific bindings (`LCtrl`/`RCtrl`/`LAlt`/`RAlt`/`LShift`/`RShift`/`LWin`/`RWin`, 100% backward-compatible with existing shortcuts) routed directly through physical key-bit matching to avoid IME collisions such as `Right Alt + Space`, along with one-click suggestions for `Alt+Space` / `Ctrl+Space`.

7. **Super Panel Sizing Fix, Modal Double-Click Expand & Compact Segmented Tracks**
   - **Fixed Oversized Cold-Start Super Panel**: Resolved a DPI coordinate mismatch where cold-starting the Super Panel on high-DPI displays (`150%+`) fell back to GPUI's default oversized window rectangle; popups now always bind to the cursor monitor's real DPI and work area.
   - **Double-Click Modal Header & Adaptive Track Width**: Enabled double-clicking the header area of expandable modals (`What's New`, `Feedback`, `Window Picker`, `Hotkey Exclusions`, `Gesture Editor`) to expand/restore size, tightened stacked segmented tracks to hug option widths with zero trailing empty gray bar, and shortened verbose OCR option labels.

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

### 5. 多服务独立翻译槽位与 16 语种国内外翻译 API 全面扩展（`#345`）
- **独立槽位防串台与云备份安全脱敏**：翻译配置升级为多服务独立槽位（`activeProfileId` + `profiles`），每家服务的地址、模型、区域与 DPAPI 加密密钥彼此隔离，切换或做多引擎并行对照时再也不会互相覆盖或误发密钥；云备份与跨机同步已同步支持多槽位密钥剥离与目标机重封装。
- **25 家服务目录（按语言智能排序）+ 5 大原生机翻适配器**：新增清爽的「已配置服务列表 + 添加服务分组弹窗」，简体中文默认置顶免 Key 与国内高频大模型/机翻，其余 15 个语种默认置顶国际与全球常用服务（全面兼容 RTL 阿拉伯语与母语搜索）；除硅基流动、通义千问 DashScope (`qwen-mt`)、智谱 GLM、火山方舟、腾讯混元、Kimi、MiniMax、OpenRouter、Groq、LM Studio 等一键预设外，基于 Win32 BCrypt 零依赖新增 **小牛翻译、百度翻译、腾讯云 TMT、火山翻译、Microsoft Azure Translator** 5 大适配器并完整映射全部 16 语种代码。

### 6. 全屏游戏策略与单键强制生效开关 + 修饰键左右侧别区分（`#357`、`#316`）
- **解决 F1 等单键截图在游戏内无法显式豁免**：在通用设置暴露 **「全屏游戏自动避让策略」**（智能避让 / 严格全避让 / 仅避让手势 / 关闭避让），并在每条快捷键的避让弹窗中新增 **「全屏游戏内仍强制生效」** 独立开关（双层同步至热键与截图引擎，不被默认策略覆盖）；绑定裸单键时显示柔和避让提示。
- **修饰键左右侧别可选区分**：支持 `LCtrl`/`RCtrl`/`LAlt`/`RAlt`/`LShift`/`RShift`/`LWin`/`RWin` 侧别限定（完全兼容旧配置默认任意左右），限定后自动走底层物理键位匹配并隔离欧洲键盘 `AltGr` 假 `LCtrl`；遇到 `Alt+Space` / `Ctrl+Space` 撞输入法时支持一键改绑为 `LAlt+Space` / `LCtrl+Space`。

### 7. 修复超级面板偶发巨窗、弹窗双击放大与分段选择器贴合自适应
- **根治 `Alt+Shift+Space` 超级面板冷启巨窗**：修复冷启阶段硬编码 `scale=1.0` 导致高分屏（150%+ DPI）越界回退默认巨窗与异步 `initial_placement` 覆写问题，统一按锚点所在显示器真实 DPI 与工作区落位。
- **双击标题栏放大/还原 & 消除长死灰槽**：全部可展开二级弹窗（更新日志、问题反馈、窗口选择、热键避让、手势编辑器）均支持双击标题栏空白/标题区放大与还原（按钮区已防误触）；修复堆叠态分段选择器被拉满整行留下右半空灰槽的问题，增加描述文字呼吸间距并精简 OCR 分段选项文案。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.8-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.8-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.8-Setup.exe` | `49c860726d1b20b89443abc08b32a60d7fa19b796fc77c8db60ab47b925aaf8f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/49c860726d1b20b89443abc08b32a60d7fa19b796fc77c8db60ab47b925aaf8f) |
| `Tools3000-v1.7.8-win-x64-portable.zip` | `22fd907cf59f3edc5ce91f6c9f8212d2c8a91865aefe33625e36ffd762e2545e` | [VirusTotal 查验](https://www.virustotal.com/gui/file/22fd907cf59f3edc5ce91f6c9f8212d2c8a91865aefe33625e36ffd762e2545e) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.8-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
