# Tools3000 v1.6.15 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.15** (compared against **v1.6.14**). This release makes screen recording modes immediately discoverable, polishes settings layout and iconography, upgrades automatic background update reliability, and brings seamless language/theme adaptation and deeper transparency to the public statistics dashboard:

1. **Explicit "Region / Window / Fullscreen" Entry Points for Screen Recording**
   - **Floating Top Mode Dock**: When starting a screen recording, a frosted-glass segmented bar (`Region | Window | Fullscreen`) now stays pinned at the top center of the screen. Click **Window** to pick from a live list of open applications — including background or covered windows for occlusion-free recording — or click **Fullscreen** to record the current display, a specific monitor, or all displays combined.
   - **Always-Visible Scope Switcher on the Recording Toolbar**: After selecting a recording frame, the leftmost pill on the recording toolbar (`Region` / `Window` / `Screen`) stays visible at all times so you can switch modes or redraw a region in one click.
   - **Quick-Start Buttons in Settings**: Added direct **Region / Window / Fullscreen** launch buttons at the top of `Settings -> Capture & Record -> Screen Recording`.

2. **More Reliable Automatic Updates & Background Downloads**
   - **Resumable Downloads & Automatic Retry**: Background update downloads now support HTTP Range resume and automatic retry on transient network drops, followed by smart exponential backoff retries if a download fails — without ever forcefully restarting your app behind your back. Once verified, you still choose when to click **Restart & Install**.
   - **Instant Response & Clear Failure Feedback**: Turning on "Auto-check" or "Auto-download" in Settings takes effect immediately, waking from sleep automatically resumes pending update checks, and the **About** page now displays clear failure reasons along with a one-click **Retry Download** button.

3. **Settings UI Polish, Dedicated Keyboard Remapper Icon & About Transparency Hub**
   - **Clean Single-Row Shortcut Alignment**: Fixed shortcut rows in Capture, OCR, and Shortcuts settings where action buttons (such as app exclusions and try-now buttons) wrapped unevenly across multiple lines; all shortcut rows now sit cleanly aligned on one row and adapt smoothly on narrow windows.
   - **Dedicated Keyboard Remapper Icon**: Replaced the generic key icon used for **Keyboard Remapper** across the sidebar, plugins list, tray, and module header with a bespoke dual-keycap remapping icon.
   - **Adaptive Public Stats & Transparency Center on the About Page**: Fixed opening the Public Statistics Dashboard from Settings always landing in English; links to `tools3000.org` now automatically follow your active app language and light/dark theme without overwriting your browser preference. The **About** page now places **Live Benchmarks & Comparison** and **Public Real-Time Stats** side by side.
   - **More Accurate Zero-PII Statistics**: Upgraded the anonymous zero-PII daily version migration and monthly module catalog increment accounting (still zero IP addresses, zero device IDs, and zero cookies) and updated the public privacy policy accordingly.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.15-Setup.exe` / `Tools3000-v1.6.15-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.15**（以已正式发布的 **v1.6.14** 为对比基线）。本版本围绕高频使用体感与透明度进行全面打磨，补齐屏幕录制三大模式的直观入口，大幅提升自动更新与后台下载的成功率，并统一修正了设置页排版、图标与官网公开看板自适应问题：

### 1. 屏幕录制补齐显式「选区域 / 选窗口 / 选全屏」入口
- **取景态顶部常驻三模式切换舱**：按下录屏快捷键进入取景界面后，屏幕顶部居中常驻毛玻璃分段切换条 **`[ 选区域 | 选窗口 ▾ | 选全屏 ]`**。点击「选窗口」即可从实时应用列表中直选任意窗口（即使目标窗口在后台或被遮挡也能一键选中防遮挡录制）；点击「选全屏」可快速录当前屏、指定显示器或全部屏幕合并；
- **选区底栏最左侧常驻范围芯片**：框选完成后，底栏最左侧永久常驻范围芯片（`区域录 ▾` / `窗口录 ▾` / `全屏录 ▾`），随时一键改选窗口、切全屏或重新自由框选；
- **设置页三模式一键直达**：在 `设置 -> 截图与录屏 -> 屏幕录制` 顶部新增「选区域 / 选窗口 / 选全屏」三个快捷开始按钮，无需记住快捷键也能一步直达。

### 2. 自动更新与后台下载可靠性全面升级
- **断点续传与智能自动补拉**：后台下载安装包现已支持 HTTP 断点续传与网络瞬断自动续接；若遇临时网络波动导致下载失败，系统将在后台按智能退避间隔自动补拉，无需反复手动重下；下载并校验完整后仍将主动权完全交还给你，点击「立即重启并安装」再完成升级，绝不静默强关打断工作；
- **开关即时生效、休眠唤醒自愈与失败可视化**：在常规设置开启「自动检查更新」或「自动下载更新」后立即生效；电脑从睡眠唤醒或解锁屏幕后自动恢复检查与补拉；若下载仍受网络影响失败，关于页更新面板会清晰展示具体原因并提供一键「重试下载」按钮。

### 3. 设置页排版修复、键盘映射专属图标与关于页双列「官网透明中心」
- **修复快捷键行三行错乱并全站拉齐**：彻底解决「截图快捷键」等设置行右侧的排除应用、录入框与试用按钮折成多行错乱堆叠的问题，统一为清爽的单行右对齐与等高布局，窄窗口下亦能优雅自适应；
- **替换「键盘映射」专属双键帽图标**：为侧边栏、插件管理、托盘面板与键盘映射页统一换装定制的双键帽映射矢量图标，语义一眼直观；
- **官网公开统计看板自适应语言与深浅主题，并入关于页直达**：修复在设置页点击「查看公开统计看板」总是打开英文页的问题，现自动跟随软件当前界面语言（中文/英文）与深浅主题打开且不污染浏览器偏好；同时在 `设置 -> 洞察与关于 -> 关于` 中部以双列并排卡片呈现「实机内存与同类对比」与「公开实时统计与零隐私看板」；
- **零隐私公开统计口径进一步精准化**：在严格坚持零 IP、零设备 ID、零 Cookie 隐私底线的前提下，消除同日版本升级统计滞后与同月新增子模块统计偏差，并同步更新公开隐私政策与官网看板说明。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.15-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.15-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.15-Setup.exe` | `8df5095ac737db34cfed409ce651570c69754bc35e932ea80b04a2f7091f5e4a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/8df5095ac737db34cfed409ce651570c69754bc35e932ea80b04a2f7091f5e4a) |
| `Tools3000-v1.6.15-win-x64-portable.zip` | `1434a6756d5fee6f747ec7ca8769cf75d361e317164562be1b39e4882901b61b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/1434a6756d5fee6f747ec7ca8769cf75d361e317164562be1b39e4882901b61b) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.15-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
