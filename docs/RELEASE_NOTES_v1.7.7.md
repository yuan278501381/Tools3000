# Tools3000 v1.7.7 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.7** (compared against **v1.7.6**). This release introduces a built-in zero-latency offline OpenCC Simplified/Traditional Chinese converter with IM-safe clipboard protection, and upgrades OCR paragraph merging to a 2D geometric layout engine with exact split-view line alignment:

1. **Built-In Offline OpenCC Simplified/Traditional Chinese Conversion Across All Workflows** (`#152`, thanks to `@joejoe168168` for `#158`)
   - **Zero-Network, 0ms OpenCC Dictionary Engine**: Bundled 15 official OpenCC dictionaries into a single `507 KB` compressed asset (`Apache-2.0`) with context-aware phrase disambiguation and automatic script direction detection. Choose between 4 conversion profiles under `Settings -> OCR & Translate -> Translate`: **OpenCC Standard (`s2t/t2s`)**, **Taiwan Standard (`s2tw/tw2s`)**, **Taiwan + Regional Phrases (`s2twp/tw2sp`)**, and **Hong Kong Standard (`s2hk/hk2s`)**.
   - **Seamless Multi-Entry Access & Zero Shortcut Conflict**:
     - Dedicated **Offline Chinese Script Convert** global shortcut (unassigned by default so it never conflicts with `Alt+Shift+X` Silent In-Place Translate; bind any key combo freely and persist it in your profile / `.t3kpack` backup);
     - **`Alt+X` Quick Translate Popup** now offers Offline Simp/Trad modes (`Auto` / `To Traditional` / `To Simplified`) with instant preview, one-click **Replace Text**, **Copy Result**, and quick flip;
     - Built directly into the standalone **Translator Window** (`S/T` button), **OCR Result Window** toolbar (`Simp/Trad` with `Ctrl+Z` undo), **Super Panel** smart Chinese selection recommendations, **Action Workflows** (`zh_convert` steps & preset), and **Mouse Gestures / Key Remapper** (`#58`).
   - **IM-Safe Asynchronous Clipboard Guard**: Absorbed and expanded WeChat / WeCom / QQ / TIM / DingTalk / Feishu clipboard protection (1000ms paste hold, 600ms + 300ms staged-copy retry, and pre-paste selection verification) across both in-place translation and Chinese script conversion to prevent stale clipboard restores or duplicate inserts.

2. **2D Geometric Layout OCR Paragraph Merging & Exact Split-View Line Mapping** (Thanks to `@Toum1n` for `#262`)
   - **Geometry-First Paragraph Merging**: Upgraded OCR smart paragraph merging to analyze real 2D bounding boxes (line height ratios for headings, vertical gaps, left indentation, and right-edge full-line wrapping) before falling back to enhanced text heuristics (headings, bullet lists, indentation, multi-column gaps, and CJK punctuation guards).
   - **Source Isolation & Exact Split-View Sync**: Isolated raw OCR lines from formatted text via strong source typing to prevent double-merge drift, and added exact bounding-box-to-row mapping in OCR Split View so hovering or selecting lines stays accurately synchronized in both Original Lines and Merged Paragraphs modes.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.7-Setup.exe` / `Tools3000-v1.7.7-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.7**（以已正式发布的 **v1.7.6** 为对比基线）。本次更新重点带来了内置 OpenCC 词库的 0ms 离线简繁互转全场景体系、全站微信/IM 异步剪贴板防错贴底座，以及 2D 几何排版优先的 OCR 智能段落合并升级：

### 1. 新增内置 OpenCC 离线简繁互转全场景能力与 IM 防错贴底座（`#152`，感谢 `@joejoe168168` 在 `#158` 提供的思路与微信剪贴板实战经验）
- **内置 507 KB OpenCC 官方词库引擎（0ms / 无需联网 / 零第三方运行库）**：精准处理一简多繁多义语境（如「头发/发展」「皇后/以后」「干活/干净/干扰」）并保留阻断保护词条（如「海內存知己」「軟體動物」）。在 `设置 -> 识字与翻译 -> 翻译` 中可自由选择 **4 档专业词库标准**：
  - OpenCC 标准繁简 (`s2t / t2s`)
  - 台湾正体字形 (`s2tw / tw2s`)
  - 台湾正体 + 惯用词 (`s2twp / tw2sp`，支持 软件↔軟體、内存↔記憶體、鼠标↔滑鼠、服务器↔伺服器 等地区词汇转换)
  - 香港繁体字形 (`s2hk / hk2s`)
- **全场景无缝直达且零热键冲突**：
  - **划词简繁互转独立快捷键（默认留空不冲突）**：默认留空以避免与 `Alt+Shift+X` 无弹窗静默原位翻译撞键，用户可在设置页自由绑定（如调整原位翻译后绑为 `Alt+Shift+X`）并自动持久化至个人配置与云同步；选中中文一键静默原位互转，只读区域自动降级弹出预览浮窗；
  - **`Alt+X` 划词浮窗简繁模式**：在目标语种下拉菜单可随时切换「离线简繁互转 · 自动 / 简转繁 / 繁转简」，支持 0ms 预览、一键「替换原文」、一键「复制结果」与一键翻转；
  - **独立翻译工作台、OCR 结果窗、超级面板与动作流全面内置**：翻译窗原文栏新增离线「简繁」按钮，OCR 结果窗工具栏新增「简繁互转」（支持 `Ctrl+Z` 撤销），选中中文呼出超级面板自动推荐简繁互转，并支持动作流步骤、鼠标手势与键盘映射触发。
- **微信 / 企微 / QQ / 钉钉 / 飞书异步剪贴板防错贴升级**：统一适配 IM 客户端异步消费与分步写入剪贴板特性（抓选区放宽轮询与分步写入重试、粘贴后剪贴板保持延至 1000ms、浮窗替换原文前复核原选区是否仍在），全站原位翻译与简繁互转一并受益。

### 2. OCR 智能段落合并升级为 2D 几何排版引擎与 Split 对照精准行映射（感谢 `@Toum1n` 提交 `#262`）
- **2D 几何排版优先 + 增强文本启发式双轨合并**：当 OCR 结果包含 2D 坐标框时，引擎优先依据行高突变（识别标题）、垂向行距、左边距缩进与右边距自然满行折行来判定是否续接段落；无坐标文本场景自动回退增强文本启发式（保留列表、标题、缩进与多列留白，避免误拼接）。
- **来源强隔离与对照视图精准行映射**：严格区分原始 OCR 行与已格式化文本，杜绝模式切换或二次复制造成的重复合并失真；OCR 左右对照视图现维护原图框到正文物理行的精确映射表，合并段落与保留原行模式下悬停高亮、点击定位与复制均精准同步。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.7-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.7-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
