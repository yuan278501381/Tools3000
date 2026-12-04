# Tools3000 v1.6.17 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.17** (compared against **v1.6.16**). This release resolves severe search & settings stutter on mechanical hard drives (HDDs) with multi-million file indexes, fixes WPS Save As `Ctrl+G` jumping into the search box instead of navigating folders, and eliminates small-pin in-place translation HUD text occlusion:

1. **Mechanical Hard Drive (HDD) & Multi-Million File Smoothness Overhaul (#59, @xwshan)**
   - **Zero Automatic Working-Set Eviction on HDD**: When the search index database resides on a rotational hard drive, automatic idle memory trimming now only compacts private heap & query caches and never evicts the memory-mapped index from RAM—eliminating 7–25 second disk-thrashing stalls after 2 minutes of idle time (manual "Clean Memory Now" remains available anytime).
   - **Control-Plane Pipe Isolation & Instant Stale-Query Preemption**: Expanded main search pipe workers to 6–8 with at least 2 lanes permanently reserved for instant `cancel` and status checks, capped concurrent heavy scans on HDDs to 2, and added 0ms preemption for queued stale keystroke queries—eliminating `ERROR_PIPE_BUSY` stalls during fast typing.
   - **Eliminated 2-Second UI Thread Freezes & Icon Storm Stalls**: Moved live index change detection off the main UI thread with slow-response backoff, coalesced per-row native icon fetches into visible-first micro-batches (at most 24 items per batch), and added a 2-way HDD icon I/O gate plus a 1.2s per-batch budget guard.
   - **Faster Settings Re-Open on HDD**: Extended hidden Settings window suspended keep-alive on HDDs from 15 to 45 minutes for instant re-open, and added a 180ms theme-matched frame reveal during cold loads to eliminate the unresponsive wait feel.

2. **Fixed WPS Office Save As `Ctrl+G` Jumping into the File Search Box (#66, @gzx19990101)**
   - **Multi-Dimensional Search-Box Exclusion**: Non-standard Qt / WPS file dialogs now strictly exclude search/filter inputs (including top-right "Search Files" fields that contain the word "File") by multilingual semantics and top-right geometry heuristics.
   - **Address Bar First & Lossless Filename Preservation**: Prioritizes activating and navigating via the top address bar without touching your Save As filename; when falling back to the bottom filename input, cleanly navigates the folder and automatically restores your original filename.

3. **Zero-Occlusion In-Place Translation HUD on Compact Pinned Screenshots (#64, @gzx19990101)**
   - **Clean Reading State**: The bottom translation status pill now auto-hides 2 seconds after translation finishes, keeping 100% of your translated screenshot unobstructed while reading.
   - **Text-Aware Smart Slot Avoidance & Graceful Hide**: On hover or right after translation, the status pill automatically checks every translated paragraph rectangle and picks the first non-overlapping edge slot; on small text-dense screenshots with no free space, the pill gracefully hides (you can still view the active provider and toggle original/translated via the top toolbar button).
   - **Compact Group Indicator**: On grouped small pins, the top-left group badge automatically shrinks into a corner dot when it would overlap translated text at rest and expands on hover.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.17-Setup.exe` / `Tools3000-v1.6.17-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.17**（以已正式发布的 **v1.6.16** 为对比基线）。本版本重点根治机械硬盘大文件量场景下的搜索与设置卡顿、修复 WPS 另存为 `Ctrl+G` 误入搜索框，以及彻底消除小尺寸截图原位翻译的文字遮挡：

### 1. 机械硬盘 (HDD) 与数百万文件场景极致流畅度专项治理（#59, @xwshan）
- **机械盘索引不再每 2 分钟自动清空工作集**：当索引库位于机械硬盘时，自动闲置策略现仅做轻量堆紧缩与查询缓存释放，不再将数百 MB 的只读索引页踢出物理内存，彻底消除每次闲置回来搜索被迫重读磁盘 7~25 秒的卡顿（设置页手动「立即清理内存」仍随时可用）；
- **搜索通道读写隔离与 0ms 旧查询抢占**：扩充搜索服务主管道并发通道至 6~8 路并永久预留至少 2 条控制面快车道专供取消与状态检测秒级通行；机械盘重型扫描并发限制为 2 路，连续打字时新输入会瞬间作废排队的旧查询，彻底消除快速输入时管道繁忙与长时间空白转圈；
- **消除主界面 2 秒假死与搜索图标扫盘风暴**：修复实时索引变动监测阻塞主界面线程的问题并加入慢响应自动退避；文件原生图标加载升级为同帧微批聚合与可视区优先小批量拉取（单批上限 24 条），后端对机械盘真实文件图标提取加入 2 路并发限流与 1.2 秒单批时间预算，不再拖垮整机磁盘；
- **机械盘打开设置界面更流畅**：将机械盘环境下隐藏设置窗口的挂起保活时长延长至 45 分钟（挂起态几乎零 CPU，再次打开毫秒瞬显）；冷启动超过 180ms 时优先亮出同主题干净窗口底板，消除点击后等待无反应的卡顿感。

### 2. 修复 WPS Office 另存为按下 `Ctrl+G` 误触发文件搜索（#66, @gzx19990101）
- **多维度搜索框精准排雷**：针对 WPS 等定制 Qt 非标准文件对话框，通过多语种搜索语义与右上角位置特征彻底跳过「搜索文件」等搜索/筛选输入框，绝不再把跳转路径误填入搜索框；
- **地址栏优先与另存为文件名无损保护**：优先通过安全窗口消息激活顶部地址栏直达目标目录（零触碰底部文件名）；当当前窗口形态无可用地址栏时，精准定位底部文件名框切换目录并在跳转后自动恢复您原本的另存为文件名。

### 3. 修复小尺寸截图原位翻译后底部标签遮挡译文（#64, @gzx19990101）
- **静态阅读态零遮挡**：原位翻译完成后的底部状态胶囊将在 2 秒后自动隐藏，平时阅读译文时不再有任何浮层挡住文字；
- **译文区域智能避让与小图优雅退让**：鼠标悬停或刚翻译完成时，状态胶囊会自动避开所有译文段落，按底中 / 底右 / 底左 / 顶左顺序寻找无重叠空位；若整张小图布满文字没有空位，则自动隐藏胶囊（悬停顶部工具栏「译图」按钮时仍可查看当前翻译引擎并一键切换原图/译图）；
- **分组标签智能微缩**：已分组贴图在译图阅读态若左上角分组标签会与译文重叠，将自动收缩为贴角小点，鼠标悬停时再完整展开。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.17-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.17-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.17-Setup.exe` | `e09f9a4070c6108f2fd31676dccf7000382a5ed0fd53ec258ef4610de253d95b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e09f9a4070c6108f2fd31676dccf7000382a5ed0fd53ec258ef4610de253d95b) |
| `Tools3000-v1.6.17-win-x64-portable.zip` | `ff0504a7f8c64cbe5d57ea381eb247b9e83479e419ef960f43d1ad588c78dc9f` | [VirusTotal 查验](https://www.virustotal.com/gui/file/ff0504a7f8c64cbe5d57ea381eb247b9e83479e419ef960f43d1ad588c78dc9f) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.17-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
