# Tools3000 v1.7.10 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.10** (compared against **v1.7.9**). This release eliminates large-index disk write amplification in the background search service, hardens screenshot-to-clipboard delivery so screenshots paste reliably right away, adds smarter two-tier clipboard deduplication for text cleanup utilities, reduces first-time manual OCR memory spikes, adds dedicated desktop and `.lnk` shortcut search alongside a refined Search settings experience, fixes screenshot focus capture while the Windows 11 Start Menu is open, upgrades double-click pin folding into a compact rounded corner thumbnail, and introduces subtle first-run discovery cues for both Search settings and capture toolbar/shortcut customization:

1. **Eliminated Search Index Disk Write Amplification (`#372`, `@dsyrock`)**
   - **Incremental Delta Sidecar Persistence**: Instead of rewriting the entire hundreds-of-megabytes `Tools3000.db` file every 5-20 minutes or on shutdown, the search service now keeps the main snapshot read-only memory-mapped and writes only lightweight incremental changes to `Tools3000.db.delta` (typically tens of KB to a few MB per flush), reducing daily disk writes by orders of magnitude.
   - **Journal-Aware & Adaptive Compaction**: Compaction frequency now scales automatically with index size (up to 12 hours for >=300 MB databases) while actively watching the real NTFS USN journal window to stay resilient across reboots, with dual-checksum fallback protection against power loss.

2. **Reliable Instant Screenshot Clipboard Delivery & Zero Lost Pastes**
   - **Clipboard-First Delivery Pipeline**: When confirming a regular screenshot (with default image-only copy), Tools3000 now writes the image to the Windows clipboard first, immediately hides the overlay and restores focus to your target app, and completes auto-save and capture history persistence afterward—eliminating races where pressing `Ctrl+V` immediately after a screenshot pasted nothing even though the capture appeared in history.
   - **Win32-Compliant Persistent Clipboard Owner & Resilient Retry**: Added a dedicated thread-persistent message-only clipboard owner window (fixing `OpenClipboard(nullptr) + EmptyClipboard()` ownership loss), eliminated redundant 32bpp `CF_DIBV5` allocation for opaque screenshots, fixed an internal clipboard watcher bypass race, and added bounded non-destructive background retry if an external clipboard tool temporarily locks the clipboard.

3. **Two-Tier Clipboard Deduplication for Text Cleanup Utilities (`#374`, `@shantian2026`)**
   - **Normalized Content Fingerprinting**: Deduplication now unifies line endings, strips invisible BOM/zero-width markers, and ignores leading/trailing whitespace differences when matching duplicates while still preserving the exact latest copied text.
   - **Rapid Cleanup Coalescing (650ms Window)**: When an upstream helper tool (such as Quicker or selection-cleanup scripts) reads and rewrites the clipboard milliseconds after copying to trim whitespace, collapse blank lines, or clean soft line breaks, Tools3000 now merges the cleaned version into the same history entry instead of leaving adjacent duplicates—without ever altering pinned entries or unrelated short text. Paste Queue recording also updates the tail preview in place when merged.

4. **Lower First-Time Manual OCR Memory Spikes & Smarter Pin/OCR Warmup**
   - **Persistent DirectML GPU Probe Cache & Post-Compile Soft Trim**: Caches verified DirectML hardware/driver/model probe results across worker restarts to skip redundant probe-bucket compilation, and automatically releases ~1 GB of transient DirectML/WinML compilation heap 2 seconds after a new session compiles while keeping the active OCR session warm (no longer waiting 90 seconds for idle trim).
   - **Paste-Protected Pin Warmup & Clipboard Sequence Guard**: Pure screenshots never trigger background OCR; pinned screenshots wait through a `1.2s` paste guard before silent Live Text warmup (preempted instantly on hover/click); explicit **Screenshot OCR / Translate** pre-warms only the worker IPC handshake while dragging a region; and delayed async OCR clipboard writes verify the clipboard sequence number so they never overwrite a newer screenshot.

5. **Shortcut Search, Refined Search Settings & First-Run Discovery (`#318`, `@xiaadd`)**
   - **Dedicated 7th Result Type - Shortcuts**: Added **Shortcuts** as an independent, reorderable, toggleable category in Search results (scanning user and public Desktop `.lnk`/`.url`/`.appref-ms` items, including redirected Desktop folders), plus a **Shortcuts** filter tab and `lnk:` / `shortcut:` search prefixes with automatic path deduplication.
   - **Reliable Start Page on Empty Input (`#318`, `@xiaadd`)**: Fixed cold-start, window-rebuild, and async-response races that previously reverted **Quick Start Page** back to showing all files.
   - **Clearer Settings Layout & Discoverable Entry**: Renamed empty-input wording to **When Empty** (**All Files** / **Quick Start Page**) and moved it near the top of **View & Sort**, promoted **Match Full Path** to the top of **Search & Interaction**, and upgraded the Search top-bar settings icon into a persistent **Settings** pill (`Ctrl+,`) with a gentle one-time highlight dot that permanently settles after the first click.

6. **Reliable Screenshot Focus Over Windows 11 Start Menu (`#370`, `@sky9639`)**
   - Fixed an issue on Windows 11 (including 4K HiDPI and HDR setups) where triggering a screenshot while the Start Menu, Search, or Notification Center was open prevented the capture overlay from taking focus or staying on top.

7. **Visual Rounded Corner Thumbnail for Folded Pins (`#368`, `@17351590701`)**
   - **Instant Visual Recognition**: Double-clicking a pinned screenshot now folds it in place at the clicked point into a compact `56x56 DIP` rounded thumbnail showing a cropped corner of the image rather than a plain text pill, with smart padding skip for text notes and checkerboard backing for transparent PNGs.
   - **Low Memory Preserved**: Generates a tiny `<= 64 KB` thumbnail before releasing GPU textures and cold-compressing large 4K images, keeping folded pins virtually weightless.

8. **Clearer Capture Toolbar & Shortcut Customization Entry**
   - Updated the **More Tools** footer entry to **Customize Toolbar & Shortcuts** across all 16 languages and added a progressive one-time discovery dot trail (`...` -> **Customize Toolbar & Shortcuts** -> **Edit shortcuts**) that clears each stage automatically once visited.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.10-Setup.exe` / `Tools3000-v1.7.10-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.10**（以已正式发布的 **v1.7.9** 为对比基线）。本次版本重点根治了大文件库场景下的搜索索引磁盘写放大问题，全面加固截屏后立刻粘贴的剪贴板交付可靠性，升级剪贴板历史双层去重与上游划词清洗自动合并，显著削平首次手动 OCR 瞬态内存尖峰并优化预热保护窗，为 `Alt+Space` 全局搜索新增独立的「快捷方式」搜索与排序类别并优化设置入口体验，修复 Windows 11 开始菜单展开时截屏无法获焦的问题，将贴图双击折叠升级为直观的圆角截图缩略方砖，并为搜索设置与截屏工具栏/快捷键定制增加了克制的首次发现引导：

### 1. 根治大文件库场景下搜索索引持续磁盘写放大（`#372`, `@dsyrock`）
- **主库只读 + 轻量增量侧车落盘**：搜索服务不再每 5~20 分钟或关机时重复重写数百 MB 的整份 `Tools3000.db`，而是保持主快照只读零拷贝映射，仅将运行期新增/变更的少量增量记录写入轻量侧车 `Tools3000.db.delta`（单次写入由数百 MB 降至几十 KB ~ 几 MB），将日写入量降低数个数量级。
- **自适应整理与断电容错**：根据索引体积动态拉长整库整理周期（300 MB 以上大库默认 12 小时），同时实时感知系统 NTFS 变更日志剩余窗口防止重启重扫；增量文件自带双重完整性校验，异常断电可无感安全回退。

### 2. 加固截图后立即粘贴的剪贴板交付链路，根治「截图历史里有但粘贴不上」
- **剪贴板优先交付 + 秒级归还焦点**：确认常规截图（默认纯图模式）后，优先将图像写入系统剪贴板并立刻隐藏截图覆盖层、将焦点交回目标应用，随后再完成自动落盘与截图历史入库，彻底消除截图完瞬间按 `Ctrl+V` 贴空或历史有图却贴不出的竞态。
- **合规常驻剪贴板所有者与极端锁冲突自愈**：为多格式剪贴板写入引入线程级常驻隐藏所有者窗口（根治无主 `OpenClipboard(nullptr)` 违约导致的写入失稳）；对普通不透明截图不再重复构造冗余 32 位 `CF_DIBV5` 以降低 4K 瞬时内存占用；修复内置剪贴板监听旁路竞态，并在遭遇第三方软件极端死锁时自动启动有界非破坏性后台补写重试。

### 3. 升级剪贴板历史双层去重，自动合并上游划词/文本清洗工具的连写重复（`#374`, `@shantian2026`）
- **归一化内容指纹去重**：全历史去重时自动统一换行符、剥离不可见 BOM/零宽字符并忽略首尾空白差异（历史条目仍原样保留最新复制文本），避免因尾随空格/换行差异漏去重。
- **650ms 短窗清洗合并**：当 Quicker 等划词增强/文本清洗工具在复制后数百毫秒内读取并自动去空格、去空行或去软回车再写回剪贴板时，Tools3000 自动将清洗后的文本就地合并至同条记录（绝不篡改已置顶条目或误伤无关短文本），告别两条相邻重复历史；粘贴队列录制模式同步就地刷新队尾预览，不产生重复排队项。

### 4. 首次手动 OCR 内存尖峰大幅削峰，贴图预热保护窗与显式 OCR 拖框预热
- **首次 OCR 内存削峰（GPU 探针健康缓存 + 编译后 2 秒即时软修剪）**：持久化记录已通过硬件自检的 DirectML 显卡/驱动/模型签名凭据，重启 OCR 进程时跳过冗余探针桶预编译；凡某次 OCR 触发了新推理会话编译，返回结果后 2 秒内即刻释放编译期高达 1 GB+ 的瞬态堆内存（不再死等 90 秒），同时保持模型热态确保后续 OCR 依旧毫秒级响应；CPU 模式同步启用编译后即刻释放 ONNX 图模型。
- **纯截图零 OCR、贴图 1.2 秒粘贴保护窗与剪贴板序列号防误覆写**：连续纯截图全程不触发任何后台 OCR；开启贴图实况文本时静默预热默认等待 1.2 秒避开截图后粘贴高峰（鼠标悬停或点击立刻 0ms 抢占提权）；显式呼出「截图 OCR / 截图翻译」拉框期间仅异步预热子进程通道不提前编译重型模型；后台异步 OCR 自动复制前校验系统剪贴板序列号，绝不覆盖用户之后新截的图。

### 5. 全局搜索新增「快捷方式」类别、修复空态启动页并优化设置体验（`#318`, `@xiaadd`）
- **新增第 7 类「快捷方式」独立搜索与排序**：支持扫描用户与公共桌面（含重定向桌面）的 `.lnk` / `.url` / `.appref-ms` 快捷方式并在「综合排序顺序」中自由拖拽排序或单独开关；新增「快捷方式」分类标签与 `lnk:` / `shortcut:` / `快捷方式:` 语法，自动与普通文件结果去重。
- **彻底修复「快捷启动页」自动恢复为显示全部文件（`#318`, `@xiaadd`）**：消除冷启动、窗口销毁重建及后台异步回包覆盖空输入设置的多处竞态，设置后长期稳定生效。
- **设置项重排与常驻「设置」入口**：将空输入选项更名为更直观的 **「未输入时显示」**（`全部文件` / `快捷启动页`）并提至「视图与排序」靠前位置，将 **「匹配完整路径」** 提至「检索与交互偏好」首位；顶栏设置入口升级为带文字的常驻 **「设置」** 胶囊并支持 `Ctrl+,` 一键开关，首次未打开过时附带柔和主题色圆点引导，点击一次后永久恢复低调常驻。

### 6. 修复 Windows 11 开始菜单展开时截屏无法获取焦点（`#370`, `@sky9639`）
- 修复 Windows 11（含 4K 高分屏与 HDR 场景）在开始菜单、系统搜索或通知中心展开时呼出截屏，覆盖层无法正常获得焦点或被系统浮层压制的问题，实现毫秒级稳定置顶响应。

### 7. 贴图双击折叠升级为直观的「截图一角」圆角缩略方砖（`#368`, `@17351590701`）
- **原地缩略、一眼辨识**：双击贴图收起不再是单调的纯文字胶囊，而是在双击落点原地收起为紧凑的圆角小方砖，直接展示截图一角局部画面；文本卡片自动跳过外圈留白，透明 PNG 自动贴合有内容区域并衬底柔和棋盘格防止点穿。
- **保持低内存占用**：折叠前生成极小预览微图并立即释放大图显存与冷压缩原图，即使同时折叠多张 4K 贴图依旧保持极低内存占用。

### 8. 截屏工具栏「自定义工具栏 & 快捷键」文案升级与三级首次轻引导
- 将截屏工具栏「更多工具」底部入口升级为 **「自定义工具栏 & 快捷键」**（16 语种同步更新），让快捷键自定义入口一目了然。
- 新增克制的三级级联首次发现小圆点（主工具栏 `...` -> `自定义工具栏 & 快捷键` -> `编辑快捷键`）：仅在首次未探索时柔和提示，点开「自定义工具栏 & 快捷键」后外层圆点立即永久消散、仅在面板内保留「编辑快捷键」接力提示，点开一次快捷键编辑后全部永久静默。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.10-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.10-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.10-Setup.exe` | `319d1c2e25c1eb913e8c948ebdb34672e5a005366deaf2f5cf87f0d1e4f8fee5` | [VirusTotal 查验](https://www.virustotal.com/gui/file/319d1c2e25c1eb913e8c948ebdb34672e5a005366deaf2f5cf87f0d1e4f8fee5) |
| `Tools3000-v1.7.10-win-x64-portable.zip` | `5556db14f1ed23998581e5f5cc153daf1f882ad20834a502ca7faf8c58001d33` | [VirusTotal 查验](https://www.virustotal.com/gui/file/5556db14f1ed23998581e5f5cc153daf1f882ad20834a502ca7faf8c58001d33) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.10-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
