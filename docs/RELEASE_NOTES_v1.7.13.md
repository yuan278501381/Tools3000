# Tools3000 v1.7.13 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

> [!IMPORTANT]
> **旧版安装版升级提示 (`v1.7.4 ~ v1.7.12` -> `v1.7.13`) / One-Time Manual Upgrade Note for Existing Installer Users**
>
> - **中文**：由于本项目已全面切换为 **GitHub Actions 云端透明构建 + 官方 Ed25519 发布签名**，此前已安装 `v1.7.4 ~ v1.7.12` **标准安装版** 的用户在应用内升级时，旧客户端会因尚未内置新验签逻辑而提示「数字签名校验未通过」，这属于预期过渡现象，安装包本身安全可信（下方提供 SHA-256 与官方 SLSA 构建溯源验证）。请**本次手动下载下方 `Tools3000-v1.7.13-Setup.exe` 直接覆盖安装一次**（全部配置、热键、手势、剪贴板历史、待办与离线模型 100% 保留）。升至 `v1.7.13` 后，从下个版本起将永久恢复无感应用内一键升级。**绿色便携版 (`.zip`) 与 Scoop 用户不受影响**，可照常一键更新。
> - **English**: Tools3000 has switched to transparent GitHub Actions cloud builds verified by official Ed25519 release manifest signatures (`SHA256SUMS.txt.sig`). Existing **installer (`Setup.exe`) users on `v1.7.4 - v1.7.12`** may see a signature verification error when updating in-app because older clients do not yet include the new Ed25519 verifier. Please download and run `Tools3000-v1.7.13-Setup.exe` below once to install over your existing copy (all settings, hotkeys, gestures, clipboard history, To Do items, and offline models are preserved). Starting from `v1.7.13`, automatic in-app updates work normally again. **Portable ZIP and Scoop users are not affected.**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.13** (compared against **v1.7.12**). This major polish and reliability release brings official Ed25519 release signatures for in-app updates, drive-letter-less NTFS mount-point volume indexing, a built-in Clipboard Recycle Bin with instant Undo, Win+S search takeover, rock-solid Text Expander delimiter handling, Hot Corner & Microsoft To Do import fixes, Desktop Pin 1% fine scaling, full QuickLook scrollbars, and 14 end-to-end settings alignment fixes:

1. **Reliable In-App Updates with Official Ed25519 Release Manifest Signatures & Honest Failure UI (`#389`, thanks `@fiveiiii`)**
   - **Ed25519 Manifest Verification & Monotonic Trust Ratchet**: In-app upgrades now verify official signed `SHA256SUMS.txt.sig` manifests alongside target SHA-256 digests so open-source GitHub Actions transparent builds update smoothly without false Authenticode failures, while enforcing a monotonic trust ratchet that never downgrades future public-CA signed builds.
   - **Deterministic Circuit Breaker & Clear Feedback**: Stops repeated background download retries when an update package is rejected by verification policy, prevents silent fallback to stale cached packages, and clearly displays both the blocked version and a direct link to the GitHub Release page inside `Settings -> About`.

2. **NTFS Directory Mount-Point Volume Indexing, `Win+S` Takeover & Instant Search Clear (`#401`, `#396`, thanks `@fortis-flumen`, `@syrr`)**
   - **Drive-Letter-Less Local Volume Indexing (`#401`)**: Upgraded the search service from 26-letter drive masks to the native Windows Volume Management API (`FindFirstVolumeW` + `GetVolumePathNamesForVolumeNameW`). Local NTFS volumes mounted onto empty folders (e.g., `C:\Users\<user>\work\`) without a drive letter are now automatically discovered, indexed via full-speed MFT/USN (or portable directory walk fallback), persisted in zero-copy snapshots by 128-bit Volume GUID, searchable by filename/path/content, and individually excludable in `Settings -> Search` (volumes that have both a drive letter and a mount point are indexed once by drive letter to prevent duplicate results).
   - **Optional `Win+S` Search Takeover (`#396`)**: Added `Settings -> Search -> Take over Win+S to open Tools3000 Search` (off by default; coexists with `Alt+Space`), and routed all `Win`-modifier hotkeys through the low-level hook so releasing `Win` never pops up the Windows Start menu.
   - **Instant Search Clear & 8x Event Broadcast Storm Fix**: Fixed clicking the Search `Clear` (`×`) button leaving stale results behind, eliminated cross-module config broadcast leaks on search saves, and deduplicated wildcard IPC broadcasts across shared GPUI targets (cutting redundant event fan-out by 8x).

3. **Clipboard Recycle Bin (Soft-Delete Undo) & Hover Preview Reliability (`#400`, thanks `panqucheng`)**
   - **7-Day Soft-Delete Recycle Bin & `Ctrl+Z` Undo Toast (`#400`)**: Deleting single items, batch-deleting, or clearing clipboard history now moves items safely into a built-in Recycle Bin (default 7 days / 100 items, configurable 0–30 days in `Settings -> Clipboard -> Privacy`) while preserving full image & thumbnail blobs intact. A 5-second bottom Undo toast and `Ctrl+Z` shortcut restore accidental deletions instantaneously; a dedicated Recycle Bin tab supports search, one-click restore (with smart duplicate merge), restore all, and permanent purge.
   - **Clipboard Thumbnail Hover Preview Fix**: Fixed an issue where opening and closing a right-click context menu left hover preview permanently suppressed until closing and reopening the Clipboard window, and ensured hovering over reused virtual list slots updates immediately on in-place list refreshes.

4. **Text Expander Reliability, Hot Corner Persistence, Key Remapper Activate-First & To Do Import Order (`#395`, `#399`, thanks `@EyoungShieh1992`, `@Hao-Da-Da`)**
   - **Clean Text Expander `Tab`/`Enter` Delimiter Consumption (`#395`)**: Synchronously consumes `Tab` and `Enter` trigger delimiters (plus their paired KeyUp) inside the low-level hook and delivers backspaces, expansion text, and cursor repositioning in paced stages—eliminating occasional leftover abbreviation characters or stray tabs/newlines on Windows 10 while keeping `Space` pass-through safe for IMEs.
   - **Hot Corner Deletion Persistence Fix (`#399`)**: Switched Hot Corner config writes from partial JSON merge-patch to atomic section replacement so deleting default Top-Right / Bottom-Right actions never resurrects or duplicates after restarting Tools3000.
   - **Keyboard Remapper Launch Modes**: Added a tri-state launch mode for "Launch Application" rules (**Activate if Running (Default)** / **Toggle Activate or Minimize** / **Always Launch New Window**).
   - **Microsoft To Do Import Order Fix**: Restored exact native `position DESC` ordering for imported Microsoft To Do lists and groups so sidebar order stays identical across idempotent imports, and aligned "New Group Below" / "New List" placement accordingly.

5. **Desktop Pin Fine Scaling (`Alt + Wheel`), Unobtrusive Group Bar, QuickLook Scrollbars & Color Copy Auto-Exit (`#390`, `#391`, `#392`, `#393`, thanks `@hbzyb`, `@17351590701`, `@fpj0404`)**
   - **Precision `Alt + Wheel` 1% Pin Scaling & Real-Time HUD (`#393`)**: Refined standard wheel zoom to 10%, added **`Alt + Wheel`** / **`Alt + '+' / '-'`** for linear **±1%** scaling (with ±1px floor on tiny pins), automatic **100%** magnetic snapping, **`Ctrl/Shift + Alt + Wheel`** for ±1% opacity, real-time `110% · 880×660` HUD badge, and WindowKit overlay yield so global `Alt + Wheel` opacity hooks never intercept Desktop Pins.
   - **Desktop Pin Top Group Bar Hidden by Default (`#390`)**: Added tri-state `Settings -> Capture & Recording -> Pin Group Bar` (**Off (Default)** / **Auto Peek at Top Edge** / **Always On Top**) plus a right-click hide option so browser tabs are never obstructed.
   - **QuickLook Persistent Scrollbars & Long-Image Reading (`#391`)**: Added sleek persistent scrollbars across all 14 QuickLook viewers when content overflows, full keyboard navigation (`Arrows`/`PageUp`/`PageDown`/`Home`/`End` + `Ctrl+F` auto-scroll), and automatic top-aligned scrollable reading mode for tall screenshots (`height >= 1200px`, ratio `>= 2.2`).
   - **Auto-Exit Capture After Copying Color (`#392`)**: Pressing `C` / `Shift+C` / `K` / `I` before drawing a selection copies the color and automatically closes the screenshot overlay (configurable in `Settings -> Capture & Recording`, on by default; stays open when picking brush color inside an active selection).

6. **Settings Consistency Audit, Rounded Modal Polish & 4-Slot Decoupled Zero-PII Insights**
   - **14 Frontend-Backend Settings Fixes**: Removed dead legacy toggles (`minimizeToTray`, `autoReleaseSettingsMemory`), fixed tray left-click dependency, live desktop pin shadow/border/opacity refresh, watermark defaults, Screen Annotator hotkey arming on rebind, selection-translate blacklist defaults, and live appearance/language broadcasts.
   - **8 Rounded Modal & Card Bottom-Corner Fixes**: Eliminated double-layer square corner bleed across Search, To Do, and Settings dialogs/cards.
   - **4-Slot Physically Decoupled Zero-PII Insights**: Added a strictly anonymous preference bucket slot (`/v1/pref`, including Top-20 coarse Windows region buckets and 9 additional granular feature monthly flags under `c=5`) with zero IP/device/user identifiers and a live 2×2 four-slot preview panel in `Settings -> General`.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.13-Setup.exe` / `Tools3000-v1.7.13-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.13**（以已正式发布的 **v1.7.12** 为对比基线）。本次版本带来了应用内更新官方 Ed25519 发布签名、无盘符目录挂载卷原生索引、剪贴板回收站与 `Ctrl+Z` 后悔药、`Win+S` 搜索接管、文本扩展替换防残留、触发角删键重启复活与微软 To Do 导入顺序修复、桌面贴图 `Alt+滚轮` 1% 精准缩放、QuickLook 全 14 类常驻滚动条，以及全仓 14 项设置前后端一致性根治：

### 1. 应用内更新官方 Ed25519 发布签名与诚实状态反馈（`#389`，感谢 `@fiveiiii`）
- **官方 Ed25519 发布清单验签 + 单调防降级信任棘轮**：升级校验升级为「官方 Ed25519 签名清单（`SHA256SUMS.txt.sig`）+ 目标文件 SHA-256」强校验与 OS Authenticode 正交双轨，彻底解决云端透明构建版本在应用内更新时报签名校验失败的问题，同时保证未来接入公网 CA 证书后永不降级。
- **确定性失败熔断与透明提示**：同一版本遇到策略或签名拒绝后立即熔断，不再在后台反复重下浪费流量，也绝不静默退回旧缓存包；关于页将明确展示拦截原因与一键前往 GitHub 发布页手动下载入口。

### 2. 文件搜索支持无盘符目录挂载卷、`Win+S` 接管与「× 清空」零延迟修复（`#401`、`#396`，感谢 `@fortis-flumen`、`@syrr`）
- **原生索引无盘符 NTFS 目录挂载卷（`#401`）**：搜索服务底层从 26 盘符位掩码升级为原生 Windows Volume Management API（`FindFirstVolumeW` + `GetVolumePathNamesForVolumeNameW`），自动发现并索引仅挂载到 NTFS 空目录、没有独立盘符的本地固定卷（例如 `C:\Users\<user>\work\`）：
  - 管理员服务模式直连 `\\?\Volume{GUID}` 享受同等百毫秒级 MFT 枚举与实时 USN 监控，非管理员便携版亦支持独立以挂载根遍历完整索引；
  - 零拷贝快照通过 128-bit Volume GUID 无冲突持久化，支持按文件名、多级挂载目录路径及文档全文搜索，并在 `设置 -> 文件搜索` 中独立展示挂载卷卡片与一键排除/恢复索引；
  - 遵循 Everything 无重复原则：同一物理卷若同时分配了盘符和目录挂载点，默认仅按盘符索引一次，绝不产生双份重复结果。
- **独立「接管 `Win+S` 呼出 Tools3000 搜索」开关（`#396`）**：在 `设置 -> 文件搜索` 新增独立开关（默认关闭，可与 `Alt+Space` 共存接管系统搜索快捷键）；全部带 `Win` 修饰符的热键统一直走底层钩子并抑制开始菜单误弹。
- **搜索「× 清空」0ms 立即生效与 8 倍事件广播风暴根治**：修复点击搜索框右侧「× 清空」按钮无响应、上次搜索结果残留的问题，隔离搜索配置写入通知作用域杜绝串台，并去重 GPUI 共享处理器通配广播，彻底消除全仓 8 倍冗余 IPC 刷新。

### 3. 历史剪贴板回收站（后悔药）、5 秒底部撤销条与悬停预览修复（`#400`，感谢应用内反馈用户 `panqucheng`）
- **软删除回收站与 `Ctrl+Z` 一键撤销（`#400`）**：单条删除、批量删除或清空历史不再直接永久抹除，而是软删除移入内置回收站（默认保留 **7 天 / 最多 100 条**，可在 `设置 -> 剪贴板历史 -> 隐私与存储` 调整 `0–30` 天，原图与缩略图 Blob 无损保护）；删除后底部浮现 **5 秒撤销条**，点击「撤销」或直接按 **`Ctrl+Z`** 立即无损还原；顶栏新增回收站入口支持关键词检索、单条还原（自动与现有重复项智能合并）、全部还原与彻底清空。
- **根治历史剪贴板缩略图悬停预览偶发失灵**：修复右键打开并关闭条目菜单后悬停放大预览被永久锁死（必须关窗重进才恢复）的问题，并确保列表原地刷新时悬停预览立即同步更新。

### 4. 文本扩展防残留、触发角删键持久化、键盘映射「激活优先」与 To Do 导入排序修复（`#395`、`#399`，感谢 `@EyoungShieh1992`、`@Hao-Da-Da`）
- **文本扩展 `Tab`/`Enter` 同步吞键与分阶段替换（`#395`）**：使用 `Tab` / `Enter` 触发短语扩展时，底层键盘钩子同步消费按下与配对松键并按退格、正文、光标回退三阶段稳定投递，彻底根治 Windows 10 部分应用中偶发替换不干净、残留首字母或误输制表符/换行的问题（空格触发保持原生放行以保护中文输入法选词）。
- **根治触发角删除内置配置重启复活（`#399`）**：触发角配置存盘由局部合并补丁改为整节原子替换，彻底解决删除右上/右下等默认触发角规则后重启应用自动复活或叠加重复的问题。
- **键盘映射「启动应用程序」新增激活优先三态**：支持 **已运行则激活前置（默认）** / **激活或最小化切换** / **每次新建窗口**，按下映射键不再重复打开多个同类程序窗口。
- **修复 Microsoft To Do 导入后侧栏排序颠倒**：统一待办侧边栏顶层排序与微软 To Do 原生 `position DESC` 完全同向，保持幂等导入前后列表与分组顺序 100% 一致，并同步校准选中项正下方新建分组与底部新建列表落位。

### 5. 桌面贴图 `Alt + 滚轮` 1% 精准缩放、QuickLook 全 14 类常驻滚动条与截屏取色自动退出（`#390`、`#391`、`#392`、`#393`，感谢 `@hbzyb`、`@17351590701`、`@fpj0404`）
- **桌面贴图 `Alt + 滚轮` 1% 细微缩放与顶部导览栏默认隐藏（`#390`、`#393`）**：普通滚轮收拢为规整 **10%** 步进，**`Alt + 滚轮`** / **`Alt + '+'/'-'`** 进入 **±1%** 精准微调（极小图保底 `±1px`），跨越 **100%** 自动磁吸回正，**`Ctrl/Shift + Alt + 滚轮`** 支持 **±1%** 细腻透明度，悬浮胶囊实时显示精确百分比与像素尺寸（如 `110% · 880×660`），窗口管理 `Alt + 滚轮` 透明钩子自动避让贴图；顶部贴图分组导览栏改为三态配置（默认**隐藏** / 顶部触碰按需浮现 / 始终置顶）并支持右键一键隐藏。
- **QuickLook 全 14 类预览常驻微晶滚动条与长图阅读（`#391`）**：代码、Markdown/Word、HTML、Excel/CSV、PPT、PDF、DXF 图层、文件夹、压缩包、字体、视频、十六进制与图片视图在内容溢出时自动常驻微晶滚动条，补全方向键/`PageUp`/`PageDown`/`Home`/`End` 翻阅与 `Ctrl+F` 定位，纵向长图（高度 `>= 1200px` 且高宽比 `>= 2.2`）自动进入宽度适配顶对齐滚动阅读模式。
- **截屏未框选态按 `C` 取色自动退出（`#392`）**：未拉选区时按 `C` / `Shift+C` / `K` / `I` 复制当前像素色值后弹出提示并自动关闭截屏遮罩（可在 `设置 -> 截图与录屏` 开关，默认开启；已框选标注态吸取画笔色时保持停留画布）。

### 6. 全仓 14 项设置前后端深度对齐、8 处弹窗圆角精修与 4 槽物理隔离零 PII 隐私统计
- **全仓 14 项设置一致性修复**：清理无效残留开关，修复托盘左键联动、贴图外观热刷新、水印透明度默认值与企业策略锁对齐、屏幕画图空热键重绑即时生效、划词翻译默认黑名单同步及外观语言即时推送。
- **全仓 8 处 GPUI 圆角弹窗/卡片底栏精修**：彻底消除搜索常用固定、待办快捷添加/提醒、设置手势编辑与窗口管理卡片等 8 处弹窗底部双层直角穿帮。
- **4 槽物理隔离低熵匿名改进统计**：在严守零 IP、零设备 ID、零个人路径红线的基础上升级为 4 槽完全解耦架构（新增偏好粗桶槽 `/v1/pref` 含 Top-20 Windows 系统区域粗桶，及 `c=5` 新增 9 项细分功能月活），并在 `设置 -> 通用` 提供实时 **2×2 四槽脱钩透明预览**，随时可查可一键关闭。

---

## 升级方式

- **标准安装版（`v1.7.4 ~ v1.7.12` 升级本次必读）**：请手动下载下方 `Tools3000-v1.7.13-Setup.exe` 直接运行覆盖安装一次（完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型）；升至 `v1.7.13` 后，后续版本即可通过 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 恢复应用内一键升级；
- **绿色便携版（应用内一键升级或手动覆盖均可）**：可在应用内一键升级，或下载下方 `Tools3000-v1.7.13-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.13-Setup.exe` | `9251e6a45b304fc0fce7c0d5ff30f44a7180a72112d7ef3c4f4a5c10cad639e0` | [VirusTotal 查验](https://www.virustotal.com/gui/file/9251e6a45b304fc0fce7c0d5ff30f44a7180a72112d7ef3c4f4a5c10cad639e0) |
| `Tools3000-v1.7.13-win-x64-portable.zip` | `bccc855c37a3c732c93ac122ab1cb5ace94630b040acb129652f66384700901d` | [VirusTotal 查验](https://www.virustotal.com/gui/file/bccc855c37a3c732c93ac122ab1cb5ace94630b040acb129652f66384700901d) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.13-Setup.exe -Algorithm SHA256
```
本版本全部资产由 **GitHub Actions 官方托管云环境** 从公开源码零干预透明构建，并签发不可伪造的 **GitHub SLSA Build Provenance** 构建溯源证明，可通过 GitHub CLI 一键验真：

```powershell
gh attestation verify .\Tools3000-v1.7.13-Setup.exe -R yuan278501381/Tools3000
```

> **安全信任说明**：本版本由 GitHub Actions 云端透明构建并附带官方 SLSA 溯源证明（待 SignPath Foundation 正式代码签名证书启用后，同一条流水线将无缝叠加公网 CA 签名）。如首次运行遇 Windows Defender SmartScreen 未知发布者提示，请先通过上述 `gh attestation verify` 或 SHA-256 / VirusTotal 验真无误后点击「更多信息 -> 仍要运行」；安装包与便携包内均随附 `SBOM.spdx.json` 软件物料清单。
