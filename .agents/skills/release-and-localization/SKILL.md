---
name: release-and-localization
description: >-
  Tools3000 release notes baseline & community attribution, 16-language cross-regional
  localization (README, posters, HN/overseas drafts), and major-feature full-touchpoint
  sync checklist across GPUI/C++/website/docs. Use when drafting release notes, updating
  localized READMEs/posters/website, drafting overseas community posts, or shipping a
  major new feature or top-level module.
---

# 发版说明、16 语种地域化与大功能全触点同步规范

## 1. 发行版说明用户向基线与社区/Issue 反馈署名规范
1. **锚定上一个已发布的 GitHub Release**：编写或更新 `docs/RELEASE_NOTES_v*.md` 时，必须以 **上一个正式发布的 GitHub Release**（通过 `gh release list` 核实）为变更对比基线，绝不以上一个本地 Git 提交为基线，严禁把未发布过的新功能写成「修复」或暴露中间开发迭代细节。
2. **纯用户向文档风格**：完全面向终端用户撰写，聚焦真实可感知的新功能、痛点解决、使用入口与升级方式，不堆砌底层代码类名/实现细节，**100% 严禁原生 Unicode Emoji**。
3. **社区用户反馈与 GitHub Issue 精炼署名**：
   - 凡源自社区/用户反馈落地的功能或修复，须以精炼描述注明来源社区与用户名（如 `（感谢 V2EX @wildqueen）`、`（感谢 Linux.do @宫灵紫凝）`、`（感谢 Reddit r/windowsapps @redchrism）`）；仅知用户名未知社区时仅写 `（感谢 @username）`；
   - 对应 GitHub Issue 按 `(#123, @username)` 署名；**应用内匿名反馈中继代理发出的单（作者为 `yuan278501381`）不署名账号**；所有署名必须实证核查，严禁杜撰。

## 2. 多语种 README、视觉海报与全球推广地域化铁律
核心原则：**地域化重构而非字面硬译（Localization != Literal Translation）**。

1. **各语系本土参照物精准锚定（严禁跨文化陌生词污染）**：
   - **英文主版 (`README.md` / 欧美社区)**：严禁残留 `WeChat`、`QQ`、`PixPin` 等陌生本土词；统一锚定欧美生态（`Discord / Slack / GitHub-ready compact GIF`、`ShareX / Greenshot / Snipaste / PowerToys Text Extractor / AutoHotkey / Screen Studio`）。
   - **日文版 (`docs/i18n/README.ja.md` / Zenn / Qiita / 窓の杜)**：锚定日本国民桌面工具（贴图对标 `Rapture`、剪贴板对标 `Clibor`、截图对标 `WinShot`），突出 `レジストリを汚さないポータブル対応`、`日本語パス完全対応` 与极低常驻内存。
   - **韩文版 (`docs/i18n/README.ko.md` / GeekNews)**：锚定 `픽픽(PicPick)`、`알캡처(ALCapture)`、`칼무리(Kalmuri)`，突出 `광고·번들 제로` 与便携免安装。
   - **俄/葡/西版 (`ru` / `pt-BR` / `es`)**：锚定 `Lightshot / ShareX / Greenshot`，动图场景适配 `Telegram / Discord / WhatsApp / Slack`，突出 `~2–6 MB` 低内存对 8GB/16GB 设备友好。
   - **简/繁中文版 (`zh-CN` / `zh-TW`)**：保留中文用户高频共鸣的 `微信直发 GIF`、`PixPin / Snipaste / Everything / Listary` 等参照系。
2. **总览海报常青化与零截断门禁 (`feature_bento_overview.png`)**：
   - 严禁在海报角标硬编码具体版本号（统一使用 `TOOLS3000 · NATIVE C++20 & RUST SUITE` 等常青标识）；
   - 新增一级模块须同步更新各语种海报，渲染后逐图目视核验 **0 处 `...` 标题省略截断**。
3. **首屏 5 秒转化漏斗与外部社区规范**：
   - README 首屏简介正下方置顶紧凑的 **Quick Install 一键安装栏**（Scoop/Winget 命令 + 最新安装包/便携包直链）；英文主版默认展开核心 6 项代表性动图，其余收纳于 `<details>` 折叠面板。
   - 对外文案专业克制，**严禁提及「万星」等自夸字眼**；Hacker News `Show HN` 标题严控 `<= 78` 字符且用 `and` 代替 `&`，提交页填 `url` 留空 `text`，发帖后立即将底层工程解析贴为一楼首评。
4. **海外社区复制直发草稿「纯 ASCII 人类手打标准」**：
   - 项目负责人不直接手写外语，草稿会被 1:1 原文直发；
   - 必须 **100% 满足纯键盘手打质感**：**绝对严禁 Unicode 长破折号 `—`（统一用带空格短横线 ` - ` 或句号/括号）**、严禁花哨弯引号、严禁 AI 排比腔与客套废话，句式自然简练，附带简体中文对照；HN 发评后可通过公开 API（`firebaseio.com/v0/item/<id>.json`）核验 `dead` 状态并控制相邻发言间隔 `>= 15` 分钟。

## 3. 重要新功能全触点同步交付清单（仅限重要功能/一级模块，小修小补无需执行）
发版前须同步完成以下全部触点并保持 16 国语言一致（全部指向现行纯原生 GPUI / C++ 源码）：
1. **新手向导**：`src/ui_gpui/gpui_host/src/views/settings_modals/onboarding.rs`（体现核心价值与入口；默认关闭的进阶模块明确标注零后台占用、按需启用）；
2. **功能模块页**：`src/ui_gpui/gpui_host/src/views/settings_system/plugins.rs` + `PluginManager.cpp` + `MessageBridge.cpp`（补齐 16 语种名称、定位描述、资源/输入影响提示与零残留启停开关）；
3. **快捷键一览页**：`src/ui_gpui/gpui_host/src/views/settings_system/hotkeys.rs` + `src/ui_gpui/gpui_host/src/views/settings_system/contextual_hotkeys_catalog.rs`（覆盖 16 语种名称映射与作用域标识）；
4. **系统托盘页**：`src/ui_gpui/gpui_host/src/views/tray_view.rs`（常规后台效率模块注册快捷开关；**独立按需工具如 Picasa 看图器不加托盘入口**，保持极简）；
5. **各语言精细优化 README**：`README.md` + `docs/i18n/README.*.md`（遵循第 2 节地域化铁律，绝不机翻）；
6. **演示动图与项目总览图**：渲染更新至独立公开资产仓 `https://github.com/yuan278501381/tools3000-assets` 并经 `https://assets.tools3000.org/images/...` 引用（严禁向主仓 `docs/images/` 写入任何媒体），目视核验无截断；
7. **GitHub Pages 官网**：`docs/site/index.html` 与 `docs/site/locales/`（同步功能卡片、演示轮播、版本号与下载直链）；
8. **关于页面技术栈**：`src/ui_gpui/gpui_host/src/views/settings_system/about.rs`（引入重要底层框架/渲染器/推理引擎时同步更新技术栈与开源致谢）；
9. **内存治理策略全景页**：`src/ui_gpui/gpui_host/src/views/settings_system/performance.rs`（涉及独立进程、渲染表面、缓存池、按需启停或冷路径回收策略时同步登记）。
