# Tools3000 v1.6.28 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.28** (compared against **v1.6.27**). This milestone release expands Tools3000 from 8 to **16 full native languages** (including complete Arabic Right-to-Left support), introduces a **single-file Custom Language Pack engine** for community refinement and new languages, redesigns the **pinned screenshot OCR & translation workflow**, and resolves multilingual layout and WindowKit display issues:

1. **Global 16-Language Full-Stack Support & Full Arabic RTL**
   - **8 New Built-In Languages**: Added complete native localization for **German (`de-DE`), French (`fr-FR`), Polish (`pl-PL`), Turkish (`tr-TR`), Vietnamese (`vi-VN`), Italian (`it-IT`), Indonesian (`id-ID`), and Arabic (`ar-SA`)**, alongside existing Simplified Chinese, Traditional Chinese, English, Japanese, Korean, Russian, Brazilian Portuguese, and Spanish.
   - **End-to-End Coverage**: All 16 languages cover the Settings interface, native desktop context menus and overlays, Window Manager (WindowKit), Picasa Photo Viewer, the Windows Setup installer, and Winget package manifests. File Search and App Launcher also gain full Unicode diacritic, German `ß/ss`, Polish `ł`, Vietnamese tone, and Turkish dotted/dotless `İ/ı` matching.
   - **Full Arabic Right-to-Left (RTL) Adaptation**: Automatic RTL mirroring across Settings pages, dialogs, native DirectWrite menus, WindowKit overlays, and Picasa Photo Viewer while keeping keyboard shortcuts, file paths, and code badges clean and Left-to-Right.
   - **Strict On-Demand Loading & Lightweight Footprint**: Language packs load strictly on demand (only the active language is loaded into memory and evicted on switch), keeping the entire 8-language expansion under 1 MB of installer overhead.
   - **Automatic Native Language Upgrade**: Existing users on newly supported Windows display languages who previously fell back to English automatically switch to their system language after upgrading, while explicitly chosen languages are never overwritten. Diagnostic logs remain cleanly bilingual (Chinese / English).

2. **Single-File Custom Language Packs (`.t3klang.json`)**
   - **Export, Refine, Import & Hot-Reload**: Under `Settings -> General -> Interface Language -> Custom Language Packs`, export any built-in language or starter template as a single `.t3klang.json` file containing both UI and native desktop strings, refine translations manually or with AI, and import directly with instant hot-reload.
   - **Two Flexible Modes**: Refine specific terms on top of any official language (only overriding changed entries while inheriting official updates), or add brand-new LTR/RTL community languages (such as Ukrainian, Dutch, or Hebrew) selectable directly from the language switcher.
   - **Built-In Safety Validation & Instant Restore**: Validates JSON structure, safe pack IDs, and dynamic placeholder integrity (`{{var}}`, `{0}`, format specifiers) before import, with one-click restoration back to official language packs.

3. **Redesigned Pinned Screenshot Translation Workflow**
   - **Adjacent Language Pickers in Context Menu**: Reorganized the right-click `Text, OCR & Translate` submenu so **OCR Language** and **Target Language** sit directly adjacent with zero visual separation, and surfaced the active language pair right on the root submenu badge (for example, `JA -> EN`).
   - **Responsive Hover Quick Bar on Translated Pins**: Hovering a translated pinned screenshot now reveals a compact frosted-glass bottom quick bar with `[Source] -> [Target]` dropdown pickers, one-click Original / Translated toggle, Copy Translation, and Retry. The bar adapts gracefully to narrow pins and disappears completely when idle so your pinned image stays 100% unobstructed.

4. **Multilingual Layout, WindowKit & Stability Fixes**
   - **Fixed WindowKit Language Display**: Fixed an issue where Window Manager (WindowKit) overlays displayed Chinese text on Russian, Japanese, Korean, Spanish, and Portuguese Windows installations; WindowKit now accurately reflects all 16 languages.
   - **Eliminated Multilingual Text Overlap & Truncation**: Fixed column overlap in Mouse Gestures (for example, long English/German action type badges colliding with detail pills), fixed scope sidebar clipping, eliminated leaked Chinese default descriptions on wheel gestures, and fixed the `"Saved"` toast freezing after switching languages.
   - **Japanese JIS Keyboard & Stability Improvements**: Refined WindowKit `Alt+Halfwidth/Fullwidth` handling on Japanese JIS keyboards, and fixed an asynchronous background callback timing edge case in smart screenshot inpainting.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.28-Setup.exe` / `Tools3000-v1.6.28-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.28**（以已正式发布的 **v1.6.27** 为对比基线）。本版本是一次重磅全球化与交互打磨升级，正式将全栈多语言支持扩展至 **16 大主流语种（含阿拉伯语全栈 RTL）**，新增**单文件自定义语言包热覆盖引擎**，重构**贴图翻译右键菜单与悬停快捷条**，并全面清零多语言排版重叠与 WindowKit 错显问题：

### 1. 全球 16 语种全栈原生支持与阿拉伯语完整 RTL
- **新增 8 大主流语种**：在原有简体中文、繁体中文、英语、日语、韩语、俄语、巴西葡语、西班牙语的基础上，全新覆盖 **德语（`de-DE`）、法语（`fr-FR`）、波兰语（`pl-PL`）、土耳其语（`tr-TR`）、越南语（`vi-VN`）、意大利语（`it-IT`）、印尼语（`id-ID`）与阿拉伯语（`ar-SA`）**；
- **全组件一站式贯通**：16 语种同步贯通设置主界面、全部原生桌面右键菜单与浮层、窗口管理（WindowKit）、Picasa 极速看图器、Windows 安装向导与 Winget 包清单；全盘搜索同步增强拉丁变音符、德语 `ß/ss`、波兰语 `ł`、越南语声调与土耳其语 `İ/ı` 模糊匹配；
- **阿拉伯语完整从右到左（RTL）镜像适配**：设置页、弹窗、原生菜单、WindowKit 与看图器在阿拉伯语下自动启用 RTL 镜像排版与原生连字保护，同时保持快捷键、文件路径与代码徽章清晰左对齐；
- **严格按需懒加载与超轻量体积**：前端与原生词典均严格按当前活跃语种按需加载、切语即释放旧表，新增 8 语种全部打包进安装包的净增量不到 1 MB；
- **历史英文兜底用户升级自动匹配母语**：此前因系统语言未适配而自动回退至英语的历史用户，升级后将自动切回本机系统母语；已手动锁定语言的用户的选择绝不被覆盖。底层诊断日志继续保持严格中/英双语输出。

### 2. 统一单文件自定义语言包引擎（`.t3klang.json`）
- **导出 -> 精修 / AI 翻译 -> 一键导入热生效**：在 `设置 -> 通用设置 -> 界面语言 -> 自定义语言包` 中，可将任意官方语言或模板导出为单个易读 `.t3klang.json` 文件（含完整前端界面与原生桌面词条），支持人工润色或交给 AI 翻译后一键导回，无需重启即时生效；
- **精校覆盖与新增语种双模式**：既可对任意内置语言做局部词条精校覆盖（未改动词条持续继承官方更新），也可自由新增官方未内置的 LTR / RTL 社区扩展语种（如乌克兰语、荷兰语、希伯来语等）并直接出现在语言切换列表中；
- **防崩占位符体检与零耗时还原**：导入前自动校验 JSON 结构、安全 ID 与动态占位符完整性，避免翻译失误导致界面异常，并支持一键移除恢复官方原版。

### 3. 贴图翻译交互全面重构（右键紧邻选语 + 悬停微晶快捷条）
- **右键菜单重构，识别语种与目标语种零间距紧邻**：重新梳理贴图右键「文字、OCR 与翻译」子菜单信息层级，将「识别语言 (OCR)」与「翻译目标语言」直接相邻排布，并在根菜单徽章实时外显当前语言对（如 `日语 -> 简中`），大幅减少来回翻找菜单的鼠标移动；
- **译后贴图悬停底部快捷条（闲置零遮挡）**：鼠标悬停在已翻译的贴图上时，底部优雅浮现半透明快捷条，一站式提供「识别语种下拉 -> 目标语种下拉」、「原图/译图切换」、「复制译文」与「重新翻译」按钮；窄图自动响应式折叠且鼠标移开后完全隐匿，100% 不遮挡贴图画面。

### 4. 多语言排版防重叠、WindowKit 语种修复与稳定性加固
- **彻底修复 WindowKit 非中英系统错显中文**：修复俄语、日语、韩语、西语、葡语等系统环境下窗口管理浮层误显中文的问题，现已原生精准适配全部 16 语种；
- **清零多语言文字重叠、裁切与提示僵死**：全面排查并修复鼠标手势页多语言列宽重叠（如英文/德文长动作类型标签与详情胶囊撞车）、作用范围侧栏裁切、滚轮手势默认中文泄漏，以及切换界面语言后底部「已保存」提示条偶发停滞不消失的问题；
- **日语 JIS 键盘兼容与涂抹修复稳定性**：优化 WindowKit 对日语 JIS 键盘 `Alt+半角/全角` 键位的识别避让，并修复截图智能消除后台异步回调的极小概率时序竞态。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.28-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.28-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.28-Setup.exe` | `e0532f93b02827ed5ff840646cb2aea9123c7b2650672fb9b4e549f54f692f73` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e0532f93b02827ed5ff840646cb2aea9123c7b2650672fb9b4e549f54f692f73) |
| `Tools3000-v1.6.28-win-x64-portable.zip` | `03c365f6ce11fa2f232d15c1c53744cbc60bc3db8139e46c9822cc258f498021` | [VirusTotal 查验](https://www.virustotal.com/gui/file/03c365f6ce11fa2f232d15c1c53744cbc60bc3db8139e46c9822cc258f498021) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.28-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
