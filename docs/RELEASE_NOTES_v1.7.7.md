# Tools3000 v1.7.7 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.7** (compared against **v1.7.6**). This release introduces a built-in zero-latency offline OpenCC Simplified/Traditional Chinese converter with IM-safe clipboard protection, delivers an end-to-end OCR recognition & workbench overhaul, fixes mouse-gesture tab closing in non-browser tabbed apps, and hardens cloud backup settings hydration & anti-wipe safety:

1. **Built-In Offline OpenCC Simplified/Traditional Chinese Conversion Across All Workflows** (`#152`, thanks to `@joejoe168168` for `#158`)
   - **Zero-Network, 0ms OpenCC Dictionary Engine**: Bundled 15 official OpenCC dictionaries into a single `507 KB` compressed asset (`Apache-2.0`) with context-aware phrase disambiguation and automatic script direction detection. Choose between 4 conversion profiles under `Settings -> OCR & Translate -> Translate`: **OpenCC Standard (`s2t/t2s`)**, **Taiwan Standard (`s2tw/tw2s`)**, **Taiwan + Regional Phrases (`s2twp/tw2sp`)**, and **Hong Kong Standard (`s2hk/hk2s`)**.
   - **Seamless Multi-Entry Access & Zero Shortcut Conflict**:
     - Dedicated **Offline Chinese Script Convert** global shortcut (unassigned by default so it never conflicts with `Alt+Shift+X` Silent In-Place Translate; bind any key combo freely and persist it in your profile / `.t3kpack` backup);
     - **`Alt+X` Quick Translate Popup** now offers Offline Simp/Trad modes (`Auto` / `To Traditional` / `To Simplified`) with instant preview, one-click **Replace Text**, **Copy Result**, and quick flip;
     - Built directly into the standalone **Translator Window** (`S/T` button), **OCR Result Window** toolbar (`Simp/Trad` with Undo/Redo), **Super Panel** smart Chinese selection recommendations, **Action Workflows** (`zh_convert` steps & preset), and **Mouse Gestures / Key Remapper** (`#58`).
   - **IM-Safe Asynchronous Clipboard Guard**: Absorbed and expanded WeChat / WeCom / QQ / TIM / DingTalk / Feishu clipboard protection (1000ms paste hold, 600ms + 300ms staged-copy retry, and pre-paste selection verification) across both in-place translation and Chinese script conversion to prevent stale clipboard restores or duplicate inserts.

2. **End-to-End OCR Engine & Workbench Upgrade** (Thanks to `@Toum1n` for `#262`)
   - **Short-Glyph & Punctuation Line Recovery (Windows OCR)**: Preserved native WinRT `OcrLine` envelopes and added vertical-projection short-glyph attachment so dots, commas, bullets, dashes, and narrow characters (e.g., `1.7.7`, bullet lists, CJK `一`) stay cleanly attached to body lines instead of scattering into stray punctuation rows—without breaking multi-column XY-Cut or table tabs.
   - **Long-Screenshot Tiled Detection (DeepOCR)**: Added vertical sliding-window tiled DBNet detection with overlap deduplication for ultra-tall screenshots so small text is no longer blurred by aggressive aspect-ratio downscaling, with zero overhead on standard captures.
   - **2D Geometric Paragraph Merging & Always-On Split-View Provenance**: Upgraded smart paragraph merging to analyze real 2D bounding boxes first, and rebuilt the OCR workbench on an immutable raw snapshot + row-level multi-to-many provenance model (`DocumentRow`). Stripping blank lines, smart CJK space cleanup (preserving English single spaces and code indentation), Simp/Trad conversion, regex replace, inline edits, line splits/merges, and in-place ROI re-OCR all preserve bidirectional image-text highlight and click-to-scroll sync with zero ghost blank lines.
   - **Full Undo / Redo / Restore Original, Table Edit Sync & Keyboard Editing**: Added visible **Undo**, **Redo**, and **Restore Original** buttons (`Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z`), honest no-op cleanup notices, live table export sync (CSV / Markdown / HTML+TSV reflect user corrections), and cursor navigation (`Up`/`Down`/`Home`/`End` with `Shift` selection).

3. **Fixed Mouse Gesture "Close Tab" Closing Entire Windows in Non-Browser Tabbed Apps** (`#341`, thanks to `@wqshen2016`)
   - Reversed the `Ctrl+W` close-window policy from a narrow browser-only allowlist to faithful `Ctrl+W` passthrough by default (retaining window-close promotion only for Tools3000's own tabless dialogs and explicit vendor-specific single-window hosts). Multi-tab apps such as **Sublime Text**, **SumatraPDF**, **Adobe Acrobat**, **Notepad++**, **Windows Terminal**, **JetBrains IDEs**, and **WPS** now close only the active tab as expected.

4. **Hardened Cloud Backup Hydration, Anti-Wipe Guard & Exit Deduplication** (`#339`)
   - **Unified Backup Form Hydration & Anti-Wipe Protection**: Fixed lazy input hydration across view-mode switches and page navigation so saved S3 / WebDAV / sync-folder fields never reset to blank, and added dual frontend + backend guards preventing manual sync/backup actions from ever overwriting saved connection fields with empty strings.
   - **Auto-Load Snapshots & Smart Exit Guard**: Automatically fetches the remote snapshot list once when valid cloud sync credentials are configured, and upgrades Auto Backup on Exit to skip redundant uploads when local content fingerprints and scoped data are unchanged—or safely skip pushing when a newer remote snapshot exists to prevent accidental cross-device overwrite conflicts.

5. **In-Place Screenshot Toolbar Customization & Layout Refresh (Visual Polish Ongoing)** (`#207`)
   - **Top-Level Shape Tools & On-Toolbar Customization**: Promoted Rectangle, Ellipse, Line, and Spotlight to top-level tools with a streamlined Standard default layout and a compact two-column **More Tools** menu (automatically yielding the attribute bar while open). Rebuilt the **Customize Toolbar** panel with lightweight checkmarks, drag-to-reorder, `Full / Standard / Minimal` presets, and accurate pointer/hand/drag cursor routing, plus `Alt+Drag` direct reordering on the main bar.
   - **Updated Color Swatch & Opacity Popover**: Updated color popovers with circular swatches, contrast-aware checkmarks, live `#RRGGBB` hex readouts, and an integrated segmented opacity track in both Light and Dark themes.
   - **Shared Per-Display UI Color Management**: Unified theme accent presets and per-display ICC / HDR / Windows ACM-aware UI color transforms between GPUI and the native Direct2D capture toolbar while leaving raw captured pixels, color picking, and exports untouched.
   - **Known Note**: This release focuses first on delivering top-level shape access and in-place toolbar customization; a few visual styling and layout details on the screenshot toolbar still need refinement and will continue to be polished in upcoming releases.

6. **Fixed QuickLook v1 Compat Pipe Field Parsing for Third-Party File Managers** (`#173`, thanks to `@LiangDongXing-cn` for `#346`)
   - Parsed QuickLook v1 named-pipe messages strictly as `<message>|<path>|<options>` (taking only the path field and defensively truncating any trailing `|` or options such as `/top,/pin` while staying compatible with legacy two-field messages), fixing "file not found" failures when previewing from RustyFiles and other QuickLook-compatible file managers.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.7-Setup.exe` / `Tools3000-v1.7.7-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.7**（以已正式发布的 **v1.7.6** 为对比基线）。本次更新重点带来内置 OpenCC 词库的 0ms 离线简繁互转全场景体系、OCR 识别与工作台全链路深度升级、非浏览器多标签软件关闭标签页手势修复，以及云端备份防擦盘与水合加固：

### 1. 新增内置 OpenCC 离线简繁互转全场景能力与 IM 防错贴底座（`#152`，感谢 `@joejoe168168` 在 `#158` 提供的思路与微信剪贴板实战经验）
- **内置 507 KB OpenCC 官方词库引擎（0ms / 无需联网 / 零第三方运行库）**：精准处理一简多繁多义语境（如「头发/发展」「皇后/以后」「干活/干净/干扰」）并保留阻断保护词条（如「海內存知己」「軟體動物」）。在 `设置 -> 识字与翻译 -> 翻译` 中可自由选择 **4 档专业词库标准**：
  - OpenCC 标准繁简 (`s2t / t2s`)
  - 台湾正体字形 (`s2tw / tw2s`)
  - 台湾正体 + 惯用词 (`s2twp / tw2sp`，支持 软件↔軟體、内存↔記憶體、鼠标↔滑鼠、服务器↔伺服器 等地区词汇转换)
  - 香港繁体字形 (`s2hk / hk2s`)
- **全场景无缝直达且零热键冲突**：
  - **划词简繁互转独立快捷键（默认留空不冲突）**：默认留空以避免与 `Alt+Shift+X` 无弹窗静默原位翻译撞键，用户可在设置页自由绑定（如调整原位翻译后绑为 `Alt+Shift+X`）并自动持久化至个人配置与云同步；选中中文一键静默原位互转，只读区域自动降级弹出预览浮窗；
  - **`Alt+X` 划词浮窗简繁模式**：在目标语种下拉菜单可随时切换「离线简繁互转 · 自动 / 简转繁 / 繁转简」，支持 0ms 预览、一键「替换原文」、一键「复制结果」与一键翻转；
  - **独立翻译工作台、OCR 结果窗、超级面板与动作流全面内置**：翻译窗原文栏新增离线「简繁」按钮，OCR 结果窗工具栏新增「简繁互转」（支持撤销/重做），选中中文呼出超级面板自动推荐简繁互转，并支持动作流步骤、鼠标手势与键盘映射触发。
- **微信 / 企微 / QQ / 钉钉 / 飞书异步剪贴板防错贴升级**：统一适配 IM 客户端异步消费与分步写入剪贴板特性（抓选区放宽轮询与分步写入重试、粘贴后剪贴板保持延至 1000ms、浮窗替换原文前复核原选区是否仍在），全站原位翻译与简繁互转一并受益。

### 2. OCR 识别引擎与工作台全链路深度升级（感谢 `@Toum1n` 提交 `#262`）
- **Windows OCR 矮标点/符号/「一」精准归行与反相评分优化**：保留 WinRT 原生 `OcrLine` 行包络并新增矮字形垂直吸附通道，根治小数点、逗号、顿号、列表圆点与汉字「一」散落成独立废行及正文缺字问题（如 `1.7.7`、`版本号一致`、`• 列表项` 完整还原），同时保护表格 `\t` 分列与多栏排版，并在双路竞优中对碎裂标点施加惩罚。
- **离线深度 OCR 超长截图纵向滑窗切片检测**：针对超高纵横比长截图自动启用纵向滑窗切片检测与跨片去重，彻底消除长截图被压进固定画布导致的糊字漏识；普通尺寸截图保持零开销直通。
- **2D 几何排版智能合并 + 全操作常驻左右对照联动**：升级为 2D 几何框优先的智能段落合并，并引入不可变原始底稿与行级多对多溯源模型——执行「去空行」「智能去空格（自动清理中文字符与中文标点间误插空格，同时保护英文单空格与代码缩进）」「简繁互转」「正则替换」「单字微调」「回车拆行/退格合并行」及「局部重识（按位置原位替换或有序插入）」后，**左右图/文双向高亮与点击滚动联动全程不断裂**，彻底消灭幽灵空行。
- **事务级撤销 / 重做 / 还原原文 + 表格校对同步 + 键盘编辑增强**：右侧工具栏新增可见的 **撤销 / 重做 / 还原原文** 按钮（同步支持 `Ctrl+Z`、`Ctrl+Y`、`Ctrl+Shift+Z`）；无实际变化时诚实提示不虚报、不入撤销栈；人工校对后的内容实时同步至 CSV / Markdown / HTML+TSV 表格导出；编辑光标激活态支持 `Up`/`Down`/`Home`/`End` 及 `Shift` 扩选。

### 3. 修复非浏览器多标签软件中鼠标手势「关闭标签页」误关整个窗口（`#341`，感谢 `@wqshen2016`）
- 将 `Ctrl+W` 关闭手势策略从狭窄的浏览器类名白名单反转为「默认忠实透传 `Ctrl+W` + 极小专有单窗黑名单（仅限 Tools3000 自身无标签弹窗与已知单窗宿主）」。现在在 **Sublime Text、SumatraPDF、Adobe Acrobat、Notepad++、Windows Terminal、JetBrains IDE、WPS** 等多标签软件中画关闭标签手势时，可精准逐一关闭当前标签页而不再误关整个软件。

### 4. 加固云端备份设置页水合、防空擦盘与退出防冲突保护（`#339`）
- **统一云备份表单单一事实源与防空擦写双门禁**：修复设置页在模式切换、折叠展开或切页重建输入框后 S3 / WebDAV / 同步盘连接字段回填为空的问题；前后端同步增加防空擦写保护，避免点击「立即手动同步」或「立即备份」时将已保存的对象存储连接信息覆盖清空。
- **重启自动静默拉取云端快照 & 退出自动备份智能防重避冲突**：开启云同步且凭据完整时，打开云备份设置自动静默刷新云端快照列表；退出自动备份前先核验内容指纹与各勾选模块修改时间（无改动直接跳过不产生冗余副本），若检测到云端已有其他设备推送的新快照则自动跳过推送以防覆盖冲突。

### 5. 截图工具栏新增现场自定义与布局优化（视觉细节持续打磨中，`#207`）
- **一级图形拆分与现场自定义开关/排序**：矩形、椭圆、直线、聚光灯提级为独立一级按钮，默认采用精炼标准布局并将低频工具收纳至紧凑双列 **「更多工具」** 菜单（展开时自动让位属性栏避免叠压）；**「自定义工具栏」** 浮卡升级为三列轻量勾选 + 拖动排序 + 顶部分段预设（全显 / 标准 / 精简），修复面板内悬停光标路由，并支持在主栏按住 `Alt` 直接拖拽调整顺序。
- **色盘与不透明度浮卡改版**：文字/边框/填充色盘升级为圆形色样、对比度自适应对勾、标题栏实时 `#RRGGBB` 色值预览与一体化不透明度分段轨道，适配浅色与深色模式。
- **原生截图与 GPUI 共享每屏色彩管理**：统一双端深浅色与 6 套主题色预设，接入每显示器 ICC 校色与 Windows HDR / 自动色彩管理避让（仅作用于 UI 渲染，绝不篡改截图原图、取色与导出色值）。
- **坦诚说明**：本版本优先交付了「一级常用图形直达」与「截图工具栏现场自定义显示/排序」核心交互；截图工具栏整体 UI 视觉与部分细节仍存在待打磨空间，将在后续版本持续优化升级，欢迎在 Issues 中反馈具体槽点。

### 6. 修复 QuickLook v1 兼容管道协议解析，彻底解决第三方文件管理器路径尾部带 `|` 导致预览失败（`#173`，感谢 `@LiangDongXing-cn` 提交 `#346`）
- 严格按 QuickLook v1 标准三段协议 `<message>|<path>|<options>` 拆分管道报文，仅提取第二字段作为文件路径并在路径规范化阶段防御性截断非法字符 `|`（同时向下兼容无第三字段旧写法），彻底修复 RustyFiles 及其他 QuickLook 兼容文件管理器触发空格预览时提示「文件不存在」的问题。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.7-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.7-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.7-Setup.exe` | `8d7ed3325fdf1581467efbe8f3ac6227766e319ef838217eeb659ca6c60a6f06` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8d7ed3325fdf1581467efbe8f3ac6227766e319ef838217eeb659ca6c60a6f06) |
| `Tools3000-v1.7.7-win-x64-portable.zip` | `e2b70e6659369974ce2d08b4e4183f364397b4b46d82f09ee9d27fbaa332d6ad` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e2b70e6659369974ce2d08b4e4183f364397b4b46d82f09ee9d27fbaa332d6ad) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.7-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
