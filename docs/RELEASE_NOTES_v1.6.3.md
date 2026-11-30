# Tools3000 v1.6.3 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.3** (compared against **v1.6.2**). This targeted reliability and performance release focuses on **Windows 10 & Mechanical Hard Drive (HDD) Disk I/O Optimization**, **Instant Search Resume Black-Screen Elimination**, and **Silky Settings Window Responsiveness** while keeping **Windows 11 + SSD** speed and ultra-low memory footprint untouched:

1. **Media-Aware Disk I/O Optimization for Mechanical Drives (HDD) (#29, @xwshan)**
   - **No More Unnecessary Full-Disk Rescans on HDD**: The background search service now differentiates between SSD and rotational HDD volumes when replaying file-system change journals. On HDDs, journal catch-up covers up to 128 MB incrementally with gentle I/O pacing instead of prematurely falling back to minute-long full-disk rescans and full database rewrites.
   - **Zero Pagefile Thrashing on HDD System Drives**: When the system drive or index database resides on a rotational HDD, automatic idle memory compaction still clears caches and shrinks index buffers, but avoids aggressively evicting hundreds of megabytes of private index pages to `pagefile.sys` every few minutes. Systems running on SSD keep full automatic working-set trimming with zero behavior change, and manual "Trim Memory Now" remains available everywhere.
   - **Smooth Snapshot Pacing**: Snapshot persistence now automatically throttles write bursts whenever either the target database drive or the indexed volume is an HDD.
2. **Fixed Instant Search Blank Dark-Screen on Resume (#29, @xwshan)**
   - Eliminated an issue on Windows 10 (including LTSC 2019) and HDD machines where waking Instant Search after idle suspension could reveal an unresponsive blank `#0F172A` dark canvas.
   - Deferred compositor recovery pulses until after window reveal when a resume fallback occurs, and coordinated search service warm-up with the first rendered frame so waking the UI no longer competes with disk-heavy database loading during the first few hundred milliseconds.
3. **Eliminated Settings Window Stalls & Background I/O Noise (#29, @xwshan)**
   - **No More Tray-to-Settings Stall**: Fixed a race where clicking **Open Settings** from the tray menu triggered an immediate process-wide working-set trim as the tray menu closed, inadvertently paging out the newly activated Settings window. Global idle memory trims now wait until every Tools3000 window is closed and quiet.
   - **Silenced Redundant Background Activity**: Deduplicated repeated taskbar gesture bypass sync logging during rapid focus changes and stopped Instant Search status polling immediately upon hiding the window (instead of continuing to poll during the 25-second warm-keepalive window).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.3-Setup.exe` / `Tools3000-v1.6.3-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.3**。本版本以已正式发布的 **v1.6.2** 为对比基线，针对 **Windows 10 与机械硬盘（HDD）设备上的磁盘高占用、搜索框唤醒黑屏与打开设置卡顿** 推出专项根治优化，同时完整保留 **Windows 11 + SSD** 的极速秒搜与极致低内存表现：

### 1. 机械硬盘（HDD）介质感知磁盘 I/O 专项优化 (#29, @xwshan)
- **告别机械盘频繁全盘重扫**：搜索服务现按每块物理磁盘的实际介质（SSD / 机械硬盘）智能分治。机械盘上启动追赶文件系统变更日志的增量上限提升至 128 MB 并辅以温和 I/O 让渡，避免软件升级或日常开关机后动辄触发耗时一分多钟的全盘重扫与整库重写；SSD 分区则保持原有极速策略不受影响；
- **消除机械盘系统盘换页风暴**：当系统盘或索引库位于机械硬盘时，后台自动闲置整理依然清理临时缓存与紧缩索引容器，但不再每隔数分钟强行把数百 MB 索引内存刷出至机械盘页面文件（`pagefile.sys`），避免磁盘利用率反复冲高；系统盘为 SSD 的设备继续保留原有自动轻量化内存回收，手动点击「立即清理内存」在所有设备上均照常生效；
- **双向快照限速保护**：只要索引数据库所在盘或被索引分区任一为机械硬盘，后台快照落盘均自动启用分块平滑让渡，防止瞬时写盘把磁盘队列打满。

### 2. 彻底修复搜索框挂起唤醒后的空白深色屏 (#29, @xwshan)
- **修复唤醒后停留在纯色空窗的问题**：解决 Windows 10（含 LTSC 2019）与机械硬盘环境下，搜索框静默挂起后再次按快捷键呼出时偶尔停留在纯深色空窗的问题；
- **首帧与服务唤醒智能错峰**：挂起恢复呼出搜索框时，先确保搜索界面完成首帧绘制再拉起后台索引服务，在 SSD 上几乎无感知（数十毫秒即同步拉起），在机械硬盘上彻底避免服务加载索引库与界面唤醒争抢磁盘磁头导致的长时间空白。

### 3. 消除打开设置页卡顿与后台无效读写噪声 (#29, @xwshan)
- **修复从托盘「打开设置」卡顿十几秒**：修复关闭托盘菜单时的异步内存回收瞬间误伤刚刚打开的设置窗口的问题；现仅当全部 Tools3000 界面窗口均已隐藏且进入静默冷却后才执行全局工作集整理，在机械盘与 SSD 上点击托盘进入设置均更跟手；
- **清理后台高频日志与隐身轮询**：去重高频焦点切换时的重复任务栏手势状态日志，并在搜索窗口隐藏瞬间立刻停止索引状态轮询（不再在隐藏后的 25 秒保活期内继续高频请求服务），进一步降低空闲期磁盘与 CPU 开销。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.3-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.3-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.3-Setup.exe` | `2a641665309e66947ad57b6f1d449b4dba45baec74a97017a3bdd74fa0d04fbf` | [VirusTotal 查验](https://www.virustotal.com/gui/file/2a641665309e66947ad57b6f1d449b4dba45baec74a97017a3bdd74fa0d04fbf) |
| `Tools3000-v1.6.3-win-x64-portable.zip` | `d3ffbd732c95f59ac7438170df2a2abdfe7cd7418107d0aec537e41f6b8b8284` | [VirusTotal 查验](https://www.virustotal.com/gui/file/d3ffbd732c95f59ac7438170df2a2abdfe7cd7418107d0aec537e41f6b8b8284) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.3-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
