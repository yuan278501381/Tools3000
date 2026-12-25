# Tools3000 v1.7.21 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.21** (compared against **v1.7.20**). This release resolves major stability, rendering, and input-isolation bugs reported by the community, upgrades the native UI engine to **official `gpui 0.3.0` + `gpui-kit 1.1.0`**, introduces **per-app polymorphic Text Expander rules**, **XYplorer QuickLook**, **Keycast 9-grid live positioning**, **To Do backup jump & AI weekly/monthly Markdown summaries**, and hardens **capture, search, clipboard, hotkey, and feedback security** end to end:

1. **P0 Stability, Crash Elimination & Input Isolation**
   - **Fixed Held `Shift`/`Ctrl` Cut-Off Every ~1s When Mouse Gestures Enabled (`#524`, thanks `@lidangg`)**: Filtered Windows battery/power telemetry broadcasts (`PBT_APMPOWERSTATUSCHANGE`) and session unlock notifications out of input-flush paths so laptops and USB-C PD / UPS hosts no longer interrupt held modifier keys or active gestures every second.
   - **Fixed Maximized Search / Settings / Translator Half-Screen Clipping on Re-Open (`#525`)**: Stopped shrinking `WS_MAXIMIZE` windows back to restored dimensions during hidden reveal, enforced inward-only maximized `WM_NCCALCSIZE` clamping, and added automatic post-show maximized geometry self-healing across high-DPI displays (including `2880x1800 @ 200%`).
   - **Fixed P0 Production Crashes in Search Service & Exit Lifecycle**: Eliminated a concurrent use-after-free in `Tools3000_Service.exe` viewport session buffer release and fixed a static destruction order crash (`Tools3000Core.dll`) during elevation handoff / exit; added clean PDB symbol naming and fixed version-number over-redaction in diagnostic logs.
   - **Fixed Text Expander Pasting Previous Clipboard Content (`#522`)**: Upgraded clipboard paste-and-restore to an asynchronous `WM_RENDERFORMAT` consumption handshake with `WM_DESTROYCLIPBOARD` abort and rapid-chain snapshot preservation so expanded snippets are never overwritten by premature clipboard restore.

2. **Capture Engine, Multi-Monitor, HDR & Long-Capture Fixes**
   - **DirectComposition Hardware Capture Pipeline (`#501`)**: Migrated capture overlays to `WS_EX_NOREDIRECTIONBITMAP` + `CreateSwapChainForComposition` with display-output-aware GPU selection and an optional *Capture Overlay Renderer* (`Auto` / `DirectComposition` / `Software`) switch in Advanced settings, resolving black-screen capture on Win11 26H2 + recent NVIDIA drivers.
   - **Silky-Smooth Multi-4K Dragging, Multi-Monitor Focus & Accurate HDR Capture (`#502`, `#506`, `#513`, `#514`, `#516`, `#519`)**: Removed per-frame DXGI waitable-object stalls during selection dragging, fixed secondary-monitor click/focus lock caused by `WM_NCHITTEST` routing, corrected HDR10 PQ / WCG tone-mapping to eliminate washed-out or grayed captures, fixed bottom-half black output when trimming long screenshots (`#512`), and made the bottom shortcut hint bar setting persist cleanly across reboots.
   - **Pin Edge-Snap, Mouse Remapper & Floating HUD Refinement (`#504`, `#509`, `#517`)**: Exempted Tools3000 pins and interactive overlays from external mouse-remap hijacking (restoring Chrome middle-click remaps without breaking pin middle-click fold), froze floating capture/recording capsules when the cursor approaches so buttons never dodge your click, and tightened pin screen-edge snapping (`6 DIP` / `10 px` cap with `Alt` temporary bypass).

3. **Per-App Polymorphic Text Expander, Draggable Modal & XYplorer QuickLook**
   - **Per-App Text Expander Scope & Multi-App Same-Trigger Dispatch (`#523`, thanks `@studentluo`)**: Every Text Expander rule now supports **All Apps**, **Only Specific Apps (Whitelist)**, or **Exclude Specific Apps (Blacklist)** with screen crosshair picking and running-app selection—allowing the same trigger (e.g., `;sig`) to expand into different content per application while whitelist rules cleanly override global defaults and global sensitive-app protection remains enforced.
   - **Draggable Centered Text Expander Modal & Translator Hotkey Fix (`#515`, `#520`, thanks `@EyoungShieh1992`, `@LiangDongXing-cn`)**: Upgraded Text Expander add/edit into a clean centered draggable modal, and fixed standalone Translator shortcut display/registration when unbound or when the Capture module is disabled.
   - **Native XYplorer QuickLook Adapter (`#505`, thanks `@Telis-Tao`)**: Added zero-clipboard-pollution `WM_COPYDATA` selection & active-folder support for XYplorer alongside Explorer, Directory Opus, Total Commander, and OneCommander.

4. **Clipboard Placement & Fixed Size, Keycast 9-Grid, Mouse Gestures & To Do AI Summaries**
   - **Clipboard Placement & Fixed Window Size (`#521`, `#518`, thanks `@zhoucheng8023`)**: Fixed cursor-following placement anchoring across all 4 placement modes (`Follow Mouse`, `Center`, `Remember Last`, `Fixed`), and added cross-mode **Lock Popup Width & Height** controls.
   - **To Do Backup Direct Jump & AI Weekly/Monthly Summaries (`#526`)**: Upgraded the To Do backup action into a quick menu with one-click **Open Backup Folder**, **Export Full Markdown & Reveal in Explorer**, and one-click **Copy This Week / This Month Markdown Summary** ready to paste straight into AI assistants (also surfaced directly in *Settings -> To Do*).
   - **Keycast 9-Grid Positioning, Large-Box Gestures & Desktop/Taskbar Double-Click Presets (`#499`)**: Added interactive 3x3 anchor grid + X/Y offsets with live desktop preview pulse for Keycast; made box-capture gestures scale- and aspect-ratio-invariant for large `>500x500` boxes; and added optional built-in **Desktop / Taskbar Empty-Space Double-Click** presets (e.g. Toggle Desktop Icons / Show Desktop, off by default).

5. **UI Engine Upgrade, Smart Filter Bar, Hotkey Self-Healing & Feedback Security**
   - **Official `gpui 0.3.0` + `gpui-kit 1.1.0`, Zero-Flash Material Switch & `FacetFilterBar`**: Upgraded the native UI runtime (reducing `Tools3000_GpuiHost.exe` size), eliminated brief flashes when switching among the 5 surface materials, replaced crowded static filter pill rows with an adaptive diagnostic filter bar that stays quiet when healthy and surfaces conflicts immediately, fixed non-fullscreen Search context menu bottom clipping (`#510`), and eliminated false restart banners when hot-toggling core modules from Tray (`#514`).
   - **Global Hotkey Desired-State Reconciliation & Release/Feedback Security (`#500`, thanks `@Jesswjj`)**: Replaced brittle edge-triggered hotkey recovery with desired-state reconciliation + bounded retry backoff and live one-click rebind in **Recheck Conflicts**; reinforced Ed25519 4-asset release signing gates and hardened in-app feedback media uploads with structural container sanitization, polyglot rejection, pixel-bomb caps, and sandboxed asset serving.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.21-Setup.exe` / `Tools3000-v1.7.21-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.21**（以已发布的 **v1.7.20** 为对比基线）。本次版本集中攻克了社区高频反馈的一系列 P0 稳定性、渲染与输入隔离难题，将原生 UI 内核升级至 **官方 `gpui 0.3.0` + `gpui-kit 1.1.0`**，并带来 **快捷短语按应用多态生效**、**XYplorer 原生空格预览**、**按键回显九宫格实时定位**、**待办备份一键直达与 AI 周/月总结导出** 及 **全链路热键自愈与反馈附件纵深安全防线**：

### 1. P0 稳定性、崩溃根治与输入隔离
- **根治开启鼠标手势后长按 `Shift` / `Ctrl` 每秒被切断（`#524`，感谢 `@lidangg` 详尽取证）**：对 Windows 电池电量/充电功率等 1Hz 电源遥测广播（`PBT_APMPOWERSTATUSCHANGE`）与会话解锁通知实施精准过滤，仅在真实休眠/唤醒/锁屏/注销等跃迁点执行输入保护，彻底杜绝笔记本/UPS 环境下长按修饰键选字、大小写切换、连续复制粘贴被打断。
- **根治最大化搜索窗/设置窗/翻译窗复显缺失半块屏幕（`#525`）**：修复隐藏复显最大化窗口时错误写入非最大化尺寸导致外框与 GPUI 客户区撕裂、右侧裁切及顶部露出半截原生标题按钮的问题，并建立 `WM_NCCALCSIZE` 向内裁剪不变量与显现自愈防线（完整覆盖 2880×1800 @ 200% 等高分屏场景）。
- **消除搜索服务与退出阶段两类高频线上崩溃**：根治 `Tools3000_Service.exe` 视口分页会话并发释放引起的内存访问违例（`0xC0000005`）与主程序退出/提权交接阶段的静态析构顺序崩溃，并修复诊断日志误把四段版本号脱敏为 IP 的问题。
- **根治快捷短语剪贴板抢跑还原误贴上一条内容（`#522`）**：以真实的 `WM_RENDERFORMAT` 消费回执 + `WM_DESTROYCLIPBOARD` 竞态熔断重构剪贴板粘贴恢复状态机，确保展开文本被目标应用真正读取后再无感归还原剪贴板，连续快敲多条短语也不丢原快照。

### 2. 截图引擎、多屏、HDR 与长截图全面修复
- **截图覆盖层迁移至 DirectComposition 硬件合成管线（`#501`）**：彻底解决 Win11 26H2 + 新版 NVIDIA 驱动下截图黑屏问题；优化多卡选卡策略（优先挂载真实显示输出的显卡），并在高级设置新增「截图覆盖层渲染引擎」（自动 / DirectComposition / 软件兼容）可控开关。
- **丝滑多 4K 拖框、跨屏焦点解锁、HDR 真实色彩与长图精修修复（`#502`、`#506`、`#512`、`#513`、`#514`、`#516`、`#519`）**：移除截图选框拖动期的 DXGI 阻塞等待，显著提升双 4K 屏跟手度；修复副屏点击/焦点被主屏 `WM_NCHITTEST` 锁死问题；修正 HDR10 / 广色域截屏灰白偏色；修复长截图裁剪修图后下半段黑屏；修复截图底部快捷键提示条重启后被默认重置开启的问题。
- **贴图边缘吸附收敛、鼠标映射豁免与录屏悬浮胶囊防乱跑（`#504`、`#509`、`#517`）**：让 Tools3000 自有贴图与交互浮层免疫外部鼠标映射劫持（给 Chrome 改中键不再误伤贴图中键折叠）；光标靠近截图/录屏悬浮胶囊时原地稳定半透不再躲避点击；收窄贴图贴边吸附距离（上限 `6 DIP` / `10 px`，按住 `Alt` 临时跳过吸附）。

### 3. 快捷短语按应用多态生效、居中编辑弹窗与 XYplorer 空格预览
- **快捷短语支持「按应用生效 + 同短语不同应用不同内容」（`#523`，感谢 `@studentluo`）**：与键鼠映射保持完全一致的三态作用域体验（全部应用 / 仅指定应用 / 排除指定应用），支持屏幕准星抓窗与运行中进程拾取；允许同一触发词（如 `;sig`）在微信、VS Code 等不同应用中展开各自专属内容，且专属白名单规则可覆盖全局默认规则，同时完整保留全局密码管理器与黑名单一票否决安全底线。
- **快捷短语升级居中可拖拽编辑弹窗 & 修复独立翻译空热键错显（`#515`、`#520`，感谢 `@EyoungShieh1992`、`@LiangDongXing-cn`）**：新增/编辑快捷短语迁入舒展居中的可拖拽浮窗；修复独立翻译窗口热键为空时界面仍误显 `Alt+Shift+T` 且关闭截图模块时无法呼出独立翻译的问题。
- **QuickLook 新增 XYplorer 原生适配（`#505`，感谢 `@Telis-Tao`）**：通过原生 `WM_COPYDATA` 实现零剪贴板污染的选中文件空格快速预览与活动目录同步。

### 4. 历史剪贴板、按键回显九宫格、大框手势与待办 AI 周/月总结
- **历史剪贴板弹出位置与固定宽高锁定（`#521`、`#518`，感谢 `@zhoucheng8023`）**：修复「跟随鼠标」等弹出位置选项失效总弹同一处的问题，并新增跨位置模式生效的「固定弹窗宽度与高度」开关。
- **待办清单备份一键直达与 AI 周/月总结 Markdown（`#526`）**：独立待办窗顶栏「备份」升级为快捷菜单，支持 **导出全库 Markdown 并定位选中文件**、**一键打开备份目录**、**一键复制本周 / 本月总结（结构化 Markdown，直接粘贴给 AI 写周报/月报）**；导出后状态条直接提供「打开所在文件夹」与「复制 Markdown」快捷胶囊，设置中心「待办清单」页同步开放直达入口。
- **按键回显 3×3 九宫格实时定位、大尺寸画框手势与桌面/任务栏双击预设（`#499`）**：按键回显新增九宫格可视化锚点、X/Y 微调与桌面实时预览脉冲；鼠标手势矩形识别全面升级尺度与长宽比无关算法，彻底解决 `>500×500` 大框截图识别失败；内置桌面/任务栏空白处左键双击预设（隐藏/显示桌面图标、显示桌面，默认关闭按需开启）。

### 5. 原生 UI 引擎升级、极简诊断筛选、热键自愈与安全纵深加固
- **升级官方 `gpui 0.3.0` + `gpui-kit 1.1.0`、零闪烁材质切换与全站 `FacetFilterBar`**：减重原生 UI 进程体积，彻底消除 5 档材质切换瞬间闪白/降级；用极简自适应诊断筛选栏取代冗余胶囊墙（健康无冲突时 0 噪音，有冲突立刻高亮）；修复非全屏搜索右键菜单底部截断（`#510`）与托盘热关核心模块误弹「需要重启」提示（`#514`）。
- **全局热键期望状态对账自愈、发版验签与反馈附件纵深安全（`#500`，感谢 `@Jesswjj`）**：彻底根治进出虚拟机/远控后约 20 项热键永久卡在假外部冲突的问题，提供有界自动补绑与「重新检测冲突」一键夺回；强化 4 件套 Ed25519 发版签名门禁，并升级反馈图片/短片附件防线（客户端像素炸弹预检 + 边缘网关无损结构洗图、多态尾随载荷拦截、哈希黑名单与独立资产沙箱域隔离）。

---

## 升级方式

- **应用内一键升级（`v1.7.13` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.21-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.21-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
