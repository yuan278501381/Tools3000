# Tools3000 v1.6.6 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.6** (compared against **v1.6.4**; `v1.6.5` was skipped due to an interrupted immutable release asset upload).

> **Note on this follow-up release**: This release ships three major improvements and features that were committed and locally verified on **2026-12-01** on separate feature branches, but were inadvertently left unmerged when `v1.6.4` was packaged—together with two targeted fixes for Smart Eraser and HDD exit I/O. All changes are now cleanly merged, regression-tested, and delivered with complete signed release packages in `v1.6.6`.

1. **Zero-Delay Repeated Image Pasting (WeChat / IM Apps), Instant `F3` Pin History & Live Hotkey Overview Sync**
   - **No More Second-Paste Lag in WeChat & IM Apps**: Eliminated clipboard lock contention and synchronous background disk flushes when repeatedly copying screenshots or images and pasting them into chat apps, while avoiding forced delayed-rendering bitmap pulls when copying spreadsheet cells from Excel/Office.
   - **Instant `F3` Historical Pin Switching**: `F3` pin-history cycling now evaluates lightweight precomputed content fingerprints first and decodes only the single chosen screenshot on demand, eliminating 300-1500 ms pauses when stepping through dozens of high-DPI screenshots.
   - **Cleaner Hotkey Overview & Dedicated Paste Queue Group**: Removed the three rarely used foreground app-volume hotkeys (*Mute / Volume + / Volume -*) from the Screen Recording hotkey section (mouse gestures, edge scroll, and hot-corner volume control remain fully intact), and moved the three **Paste Queue** shortcuts into their own dedicated category across all 8 languages.
   - **Real-Time Sync Between Module Toggles & Global Hotkeys**: Turning off any core module (Capture, Instant Search, Mouse Gestures, Dialog Enhancer, Spotlight, Clipboard, or Window Manager) immediately releases its OS hotkeys and hides its entries from the Hotkey Overview without losing your custom key bindings; turning the module back on restores your exact bindings right away.
2. **Zero-Copy Memory-Mapped (`mmap`) Search Index Architecture & Fixed HDD Exit Pagefile Burst (#29, @xwshan)**
   - **Eliminated 260 MB+ Resident Private Memory in Search Service**: Upgraded the search index snapshot format to a zero-copy read-only memory-mapped baseline paired with a lightweight copy-on-write delta layer. Read-only mapped index pages no longer inflate private commit memory and can be reclaimed cleanly by Windows without writing to `pagefile.sys`.
   - **Millisecond Cold-Start Index Mounting**: Cold-loading a 200k-entry index now takes less than a millisecond instead of multi-second heap reconstruction, with automatic backward compatibility and silent background upgrades for existing index databases.
   - **Fixed Disk I/O Spike After Exiting Tools3000 on Mechanical Drives (HDD)**: Fixed an issue where exiting the main app sent a generic memory-trim command that the search service treated as a forced manual trim, bypassing HDD protection and flushing hundreds of megabytes of legacy heap pages to `pagefile.sys`. Exit-time trimming is now explicitly tagged as automatic (`manual=false`) and strictly honors HDD zero-pagefile protection.
3. **Smart Eraser Scene-Aware Routing & Anti-Hallucination Guard (No More Ghost Text on UI Screenshots)**
   - **Clean Plane Erasing for Solid/Gradient UI & Text Rows**: Smart Eraser now analyzes the surrounding background topology before choosing an engine. Solid or smooth-gradient UI screenshots (such as erasing words inside a line of text in chats, documents, or IDEs) are erased cleanly in `< 1.5 ms` using an outlier-robust linear background plane that ignores adjacent text strokes—completely preventing the natural-photo AI model (MI-GAN) from overwriting clean results with hallucinated grid/text artifacts or tinted patches.
   - **Boundary Protection & AI Quality Gate**: Added four-side boundary consistency checks (protecting two-tone UI panel borders), automatic AI boundary color-shift calibration, and an objective anti-hallucination quality gate that rejects spurious high-frequency AI artifacts on textured photos.
4. **Verifiable Zero-PII Insights, In-App Plaintext Request Preview & Public Transparency Stats**
   - **Live In-App Plaintext Preview**: Added an expandable preview panel under `Settings -> General -> Privacy & Data Transparency` that displays the exact 3 physically decoupled GET URLs (no IP storage, no device ID, 100% matching packet capture), the 72-hour steady-state countdown, and immediate mute status whenever the toggle is switched off.
   - **Public Open Stats Page**: Added a live public transparency dashboard at `https://tools3000.org/stats.html` showing aggregate environment and feature usage distributions alongside direct links to the open-source gateway code.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.6-Setup.exe` / `Tools3000-v1.6.6-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.6**（以已正式发布的 **v1.6.4** 为对比基线；`v1.6.5` 因不可变发布资产上传中断而跳过，完整安装包与全部更新统一于本版交付）。

> **补发说明**：本版本正式补发 **2026-12-01** 已完成开发提交与本地实机测试、但在打包发布 `v1.6.4` 时遗漏合并进主干的 **3 项重要性能优化与新特性**，并同步纳入智能消除防 AI 鬼影补字与机械盘退出写盘修复，现已完成全量合并、门禁校验与回归验收并统一交付。

### 1. 微信二次贴图零延迟、F3 历史贴图提速、快捷键精简与全模块开关实时联动
- **根治连续复制图片/截图贴入微信时的第二次卡顿**：将剪贴板图像格式构造与解码彻底移出系统剪贴板排他锁，新增进程内旁路零争抢入库，同时跳过 Excel / Office 复制文本时的延迟位图强拉并优化剪贴板日常写盘策略，连续复制粘贴图片到微信等聊天软件全程瞬时响应；
- **F3 历史贴图告别卡顿**：历史截图入库时预计算轻量内容指纹，按 `F3` 回溯历史贴图时先零解码完成去重与槽位决策，仅按需读取最终选中的那 1 张图，彻底消除翻阅历史截图时同步解码数十张高分屏图片造成的 300~1500ms 停顿；
- **精简快捷键一览与独立「粘贴队列」分组**：移除「高清录屏与场控」下不必要暴露的 3 项前景应用音量快捷键（*当前应用静音 / 音量 + / 音量 -*，原有鼠标手势、边缘滚轮与触发角音量调节功能完整保留）；将粘贴队列 3 项快捷键独立归类为「粘贴队列」分组（8 国语言完整覆盖）；
- **主功能开关与全局快捷键一览表实时联动**：关闭任意核心模块（截图、快速搜索、鼠标手势、文件对话框助手、聚光灯、剪贴板、窗口管理）时，立即物理释放对应系统热键并从快捷键一览表实时隐藏，同时完整保留您的自定义键位；重新开启后毫秒级无损恢复，且在关闭搜索时严格不触发后台搜索服务启动。

### 2. 搜索索引服务零拷贝内存映射（mmap）架构升级与机械盘退出写盘修复 (#29, @xwshan)
- **彻底解决搜索服务私有内存常驻 260MB+ 痛点**：将本地文件索引快照升级为「只读零拷贝文件映射基线 + 轻量写时复制增量层」双层架构。只读映射页不再计入进程私有提交内存，系统需要回收内存时可直接释放而不会向 `pagefile.sys` 写入换页，大幅降低机械盘与常规电脑的内存与磁盘压力；
- **冷启动索引挂载提速至毫秒级**：20 万级文件记录冷挂载耗时从数秒压缩至毫秒级，且 100% 向下兼容旧版索引库并在后台静默平滑升级，老用户升级零感知；
- **修复机械硬盘退出主程序后服务突发持续写盘问题**：修复右击退出主程序时触发的退场修剪被搜索服务误判为「用户手动强制清理」、从而绕过机械盘保护把数百 MB 私有内存强刷至 `pagefile.sys` 的缺陷；现已严格区分退场自动修剪与手动清理，在机械盘上坚决守护零换页写盘（说明：搜索服务按需启动后在本次会话独立常驻属既有设计，若希望不用时自动停止，可在 `设置 -> 快速搜索` 切换「闲置自动停止」模式）。

### 3. 智能消除三层场景自适应与防 AI 鬼影补字守卫
- **彻底根治文字行/纯色界面消除后过一秒冒出乱码鬼影字的问题**：智能消除现先对周边背景做毫秒级拓扑分析——遇到纯色或平滑渐变界面（如聊天窗、文档、代码行中框选抹除几个字）时，直接通过离群鲁棒二维渐变平面在 `< 1.5ms` 内一步无痕抹净（自动屏蔽左右紧邻白字干扰），**不再送给基于自然照片训练的 AI 模型胡乱续写假字**，彻底消灭“田田田”鬼影乱码与深灰补丁框；
- **跨色块边界保护 + 照片 AI 色彩对齐与防幻觉质量门禁**：自动识别并保护跨双色 UI 区块的清晰直边；仅在真实复杂纹理照片场景启动后台 AI 精修，并在替换画面前自动做边界色偏对齐与高频鬼影质量验收，不合格输出直接拒收并锁定保留更干净的第 1 层结果。

### 4. 零隐私三槽物理脱钩统计、设置页明文抓包预览与官网公开透明看板
- **设置页所见即所得「明文请求预览」**：在 `设置 -> 常规 -> 隐私与数据透明` 中新增可展开预览卡片，实时展示本机 3 条物理脱钩统计请求（零 IP 存储、零设备 ID）的完整明文 URL、72 小时稳态倒计时与本月上报状态，与实际网络抓包 1 字节不差；关闭统计开关后即刻切换为静默状态；
- **官网上线公开透明统计看板**：同步发布 `https://tools3000.org/stats.html`，面向全体用户公开展示聚合统计分布与开源网关代码入口，接受社区公开审计。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.6-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.6-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.6-Setup.exe` | `924919aa53ee5511b347fb76bc9b964599a9309b050c5b274bc38fc7f61c808d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/924919aa53ee5511b347fb76bc9b964599a9309b050c5b274bc38fc7f61c808d) |
| `Tools3000-v1.6.6-win-x64-portable.zip` | `49ba20c0066256a0c51b6c8b75811a7065773850ca618be332248932e49d7a80` | [VirusTotal 查验](https://www.virustotal.com/gui/file/49ba20c0066256a0c51b6c8b75811a7065773850ca618be332248932e49d7a80) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.6-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
