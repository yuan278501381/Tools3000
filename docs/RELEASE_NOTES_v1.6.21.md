# Tools3000 v1.6.21 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.21** (compared against **v1.6.20**). This release delivers a comprehensive Windows-grade overhaul of Instant Search for applications and browser bookmarks—bringing word-boundary matching, full UWP/Store app coverage, zero-wait instant local results, layered sort protection, and a streamlined category bar:

1. **Windows-Parity Application Search & Ordered Word-Boundary Matching**
   - **Natural Abbreviation & Shorthand Matching**: Typing shorthand such as `vscode` now reliably brings **Visual Studio Code** straight to the top (along with camelCase, acronym, and Chinese Pinyin initial matching such as `wx` or `blbl`), matching Windows Start Menu search intuition.
   - **Complete Installed App Coverage (`AppsFolder` + Shortcut Metadata)**: Expanded app discovery to cover Windows Store / UWP / MSIX apps, Start Menu shortcuts (including target executables and app descriptions), App Paths, and portable apps, with two-phase progressive warmup so installed apps are immediately searchable on cold launch without blocking.
   - **Unified `app:` Mode & Friendly Labels**: Searching under the **Apps** tab (`app:`) now surfaces matching system commands alongside apps, adds distinct visual badges for apps, commands, and browser bookmarks, and displays friendly `Windows App` labels for Store/UWP entries.

2. **All-Profile Browser Bookmark Discovery & Multi-Browser Support**
   - **Dynamic Multi-Profile & Firefox Support**: Removed the old fixed profile limit so bookmarks in arbitrary Chromium profiles (such as `Profile 10` and beyond) are automatically discovered across Chrome, Edge, Brave, Vivaldi, Arc, Opera, Chromium, 360, and QQ Browser, and added read-only support for Firefox bookmarks.
   - **Smarter Title, Domain & Pinyin Ranking**: Bookmarks now support word-boundary, domain-weighted, and Chinese Pinyin initial matching.

3. **Zero-Wait Instant Local Results & Layered Sort Protection in "All" View**
   - **Instant `<1ms` Top Hits While Full Disk Scans**: Searching broad terms like `chrome` across millions of indexed files now shows top matching apps and high-relevance bookmarks immediately at the top in under 1 millisecond, eliminating blank loading screens while disk results stream in smoothly underneath without jarring jumps.
   - **Top-Hit Sort Protection & One-Click Sort Reset**: Under the **All** view, high-confidence apps and high-relevance bookmarks now stay anchored at the top even when a file column sort (such as Name, Size, or Modified Date) is active, while all files below strictly follow your column sort. Added a one-click **Sort Reset Pill** in the toolbar to restore smart relevance ordering at any time, while dedicated single-category tabs (**Apps**, **Bookmarks**, **Documents**, etc.) continue to sort freely across the entire table.

4. **Streamlined Default Category Order & Overflow Navigation**
   - **Apps & Bookmarks Front and Center**: Updated the default search category order to **All -> Apps -> Bookmarks -> Content -> Documents -> Images -> Videos -> Audio -> Archives -> Code -> Folders**.
   - **Smooth Horizontal Scrolling & Overflow Controls**: Narrower search windows now support vertical-wheel-to-horizontal scrolling on the category bar, subtle edge fade masks, and `< / >` quick-scroll controls so no category is silently clipped out of view.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.21-Setup.exe` / `Tools3000-v1.6.21-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.21**（以已正式发布的 **v1.6.20** 为对比基线）。本版本对全局搜索中的「应用检索」与「浏览器书签检索」进行全面重塑，实现与 Windows 开始菜单一致的直觉命中体验，并彻底解决多文件排序冲散顶栏推荐与大词短暂白屏等待问题：

### 1. 应用搜索全面对齐 Windows 体验：词边界智能匹配与全量应用发现
- **所想即所得的缩写与词边界匹配**：直接输入 `vscode` 即可稳居首位命中 **Visual Studio Code**，全面支持英文词边界缩写（如 `wterm` / `devps`）、驼峰切分、快捷方式目标元数据解析以及中文拼音首字母检索（如 `wx`、`blbl`），同时兼容中文全角冒号前缀（`app：`、`b：`、`cmd：`）；
- **完整覆盖 UWP / 商店应用与两阶段秒级预热**：新增接入 Windows 系统应用目录，完整覆盖 Microsoft Store / UWP / MSIX 应用、开始菜单快捷方式、系统注册应用与便携应用；冷启动采用两阶段后台渐进预热，首字输入立即可搜不卡顿；
- **视觉与信息识别升级**：为「应用」「命令」「浏览器书签」提供差异化微晶语义徽章；对系统商店应用在所在目录列友好展示 `Windows 应用`（悬停仍可查看完整标识）。

### 2. 浏览器书签全 Profile 自动发现与 Firefox 支持
- **彻底告别多配置文件漏扫**：取消原有固定数量限制，自动发现 Chrome / Edge / Brave / Vivaldi / Arc / Opera / 360 / QQ 浏览器下的全部用户配置文件（如 `Profile 10` 等）；同步新增 **Firefox** 浏览器只读免锁书签检索；
- **书签相关性全面升级**：支持书签标题词边界、汉字拼音首字母与站点域名加权排序。

### 3. 「全部」视图 0ms 瞬搜秒显、分层排序保护与一键排序复位
- **大词检索告别白屏等待**：在数百万文件全盘索引下搜索 `chrome`、`vscode` 等高频词时，进程内并发瞬搜通道将在 `<1ms` 内先把高置信应用与高相关书签直接呈现于列表顶部，彻底消除 0.5 秒空白等待感，待磁盘文件返回后在下方平滑补齐、顶部零跳动；
- **表头列排序不再冲散应用与书签**：在「全部」混合视图下，高置信应用与高相关书签始终稳定锚定于顶栏推荐区（按相关性与使用频率排序），下方所有本地文件则严格遵循你选定的文件名、大小或修改时间列排序；切换至「应用」「书签」「文档」等单类视图时仍支持整表自由排序；
- **显式列排序一键复位胶囊**：启用任意表头列排序后，分类栏右侧自动显示 `按<列名> ↑/↓ ×` 提示胶囊，点击即可一键恢复默认智能排序。

### 4. 默认分类栏顺序优化与窄窗横向平滑滚动
- **高频分类前置**：官方默认分类顺序调整为 **全部 -> 应用 -> 书签 -> 文档内容 -> 文档 -> 图片 -> 视频 -> 音频 -> 压缩包 -> 代码 -> 文件夹**（仍支持右键菜单随时自定义或恢复默认顺序）；
- **杜绝分类被静默裁切**：分类栏宽度受限时自动显示 `< / >` 翻页微钮与边缘渐隐遮罩，并支持直接滚动鼠标滚轮横向浏览全部分类。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.21-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.21-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.21-Setup.exe` | `bedc7099dcb63921ea8cfb90c93e5273588d496488339bb98d2177ce451fca01` | [VirusTotal 查验](https://www.virustotal.com/gui/file/bedc7099dcb63921ea8cfb90c93e5273588d496488339bb98d2177ce451fca01) |
| `Tools3000-v1.6.21-win-x64-portable.zip` | `a04c5bbc77b644fa292717e22fa637ca7dfbc91d8afc65fd98bd1990e1a00f80` | [VirusTotal 查验](https://www.virustotal.com/gui/file/a04c5bbc77b644fa292717e22fa637ca7dfbc91d8afc65fd98bd1990e1a00f80) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.21-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
