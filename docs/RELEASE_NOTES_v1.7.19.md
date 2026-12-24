# Tools3000 v1.7.19 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.19** (compared against **v1.7.18**). This release focuses on everyday screenshot, pin, gesture, OCR, shortcut, and QuickLook polish—introducing **Content-Aware Smart Folded Pin Thumbnails with Hover Quick-Peek**, **One-Click Capture Aspect Ratio Presets**, and targeted fixes for **CPU Offline OCR**, **`Win+V` Shortcut Recording**, **Browser Universal Mouse Gestures**, **QuickLook Long-Line Word Wrap & Horizontal Scroll**, **Save As Filename Template Inheritance**, and **Web Video Card Detection Anti-Flicker**:

1. **Smart Folded Pin Thumbnails & Hover Quick-Peek (`#471`)**
   - **Content-Aware Adaptive Thumbnail**: Folded desktop pins now default to **Smart Full Thumbnail (Recommended)**—automatically framing full images cleanly with adaptive card proportions, trimming excessive solid/transparent margins, or centering salient regions on ultra-tall/ultra-wide captures without hiding what each pin is. You can switch anytime between **Smart Full Thumbnail**, **Full Image (No Crop)**, and **Corner Crop (Snipaste Style)** under *Settings -> Screen Capture -> Pin Live Text & Behavior*.
   - **Click-Through Hover Quick-Peek (On by Default)**: Hovering briefly (~0.35s) over any folded pin thumbnail floats a crisp, click-through full-image preview card beside it without stealing focus—instantly switching as you glide across multiple folded pins, and toggleable in Settings.

2. **One-Click Capture Aspect Ratio Presets (`#478`)**
   - **Dual Quick-Pick Entries**: Both the selection top **Size Pill** (via a clickable ratio badge) and a customizable **Aspect Ratio** button on the capture toolbar now open a shared frosted-glass **Aspect Ratio Preset Popover** with **11 presets** (`Free`, `1:1`, `4:3`, `3:2`, `16:9`, `16:10`, `21:9`, `1.618:1`, `9:16`, `3:4`, `2:3`) plus one-click **Swap Orientation**—immediately reshaping active selections around their center within screen bounds.

3. **Offline CPU OCR Reliability Fix & Automatic OpenCV DNN Fallback (`#477` — thanks `@holt22003`)**
   - **Fixed Silent Empty Results on CPU-Only / Server / RDP Machines**: Resolved a regression introduced in v1.7.10 where Windows ML CPU sessions closed model weights immediately upon creation, causing offline PP-OCR to silently return zero text regions (`0 quads`) without logging a warning.
   - **Semantic Canary Self-Check & Seamless Fallback**: Upgraded startup self-checks to verify real session reuse and output probability map health, with a zero-false-positive runtime guard that automatically falls back to OpenCV DNN if a WinML CPU session ever returns degenerate all-zero output.

4. **Reliable `Win+V` Shortcut Recording & Reserved-Key Guard (`#482` — thanks `@LiangDongXing-cn`)**
   - **No More `Win+0xE8` Corruption**: Hardened the low-level hotkey recorder, serializer, IPC handler, and Settings UI to filter out Windows reserved/unassigned virtual keys (`0xE8`, `0xFC`, `0xFF`, etc.) and internal menu-suppression pulses—so recording `Win+V` (or `Win+S` / `Win+Shift+S`) cleanly saves and takes over `Win+V` without popping up the Windows Clipboard panel or leaking mask keys.

5. **Browser Universal Mouse Gesture Profile Fix (`#481`)**
   - **Automatic Routing Across 22 Mainstream Browsers**: Fixed an issue where rules configured under *Mouse Gesture -> Browser Universal* did not activate in Chrome, Edge, Firefox, Brave, Opera, Vivaldi, Arc, 360/QQ/Quark, and other mainstream browsers.
   - **Deterministic Priority & Safe Migration**: Explicit per-app disable rules and dedicated single-browser profiles continue to take precedence over *Browser Universal*, while legacy out-of-the-box `D-R = Paste` overrides are cleanly retired so existing users keep their global `D-R` (Close Tab) workflow intact.

6. **QuickLook Long-Line Word Wrap & Five-Way Horizontal Scrolling (`#479` — thanks `@17351590701`)**
   - **Working Soft Word Wrap & Plain-Text Default**: Fixed an issue where clicking **Word Wrap** on long-line `.txt` files had no effect and truncated lines. Plain text, logs, and Markdown files (`.txt`, `.log`, `.md`) now open with Word Wrap enabled by default, using lossless soft-wrapping with aligned line numbers, preserved syntax/`Ctrl+F` highlighting across wrapped segments, and viewport virtualization up to 200,000 visual rows.
   - **Smooth Horizontal Scrolling When Unwrapped**: Turning off Word Wrap now unlocks full horizontal scrolling via a persistent horizontal scrollbar, `Shift + Mouse Wheel`, touchpad horizontal gestures, `Left/Right` arrow keys, and click-and-drag panning.

7. **Unified Save As Custom Filename Template Inheritance (`#483`)**
   - **Consistent Naming Across Quick Save & Save As**: Leaving the **Save As Filename Template** blank (now the default, with one-time automatic migration of the legacy hardcoded default) automatically inherits your custom **Quick Save Filename Template** across region capture, pinned images, scrolling capture, collage, in-place translation, and capture history—expanding `{app}`, `{title}`, `{w}`, and `{h}` tokens identically.

8. **Web Video Card Element Detection Anti-Flicker (`#476` — thanks `@0o-0`)**
   - **Three-Layer Stability Filter**: Added a 4 DIP in-box spatial deadzone, frozen-screen quantized point-hit LRU cache, and 150ms nested-layer hysteresis filter to eliminate rapid highlight box flickering over nested video cards on sites like iQiyi, Youku, and Bilibili—while keeping zero-delay switching to sibling cards or via `Tab`/scroll-wheel hierarchy cycling.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.19-Setup.exe` / `Tools3000-v1.7.19-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.19**（以已正式发布的 **v1.7.18** 为对比基线）。本次版本重点打磨截图、贴图、鼠标手势、离线 OCR、快捷键与空格预览等高频核心体验，带来 **贴图折叠智能缩略图与悬停轻预览**、**截图选区比例快速选择弹窗**，并集中修复了 **CPU 离线 OCR 无结果**、**`Win+V` 录制变 `Win+0xE8`**、**浏览器通用手势不生效**、**QuickLook 长文本折行与横滚**、**另存为未继承自定义命名** 及 **视频网站卡片识别闪烁** 等问题：

### 1. 贴图折叠内容感知智能缩略图与悬停轻预览（`#471`）
- **智能完整缩略（默认推荐）**：贴图折叠后不再只裁切局部一角导致多张贴图难以分辨，默认升级为自适应比例圆角卡片，常规图完整清晰展示并自动裁去大面积纯色/透明留白，超长图/超宽图自动聚焦主体内容；亦可在「设置 -> 截图与贴图 -> 贴图选字与交互」随时切换为 **完整原图（零裁切）** 或 **局部一角（Snipaste 风格）**。
- **悬停缩略图轻预览（默认开启，可开关）**：鼠标停留在折叠态缩略图上片刻（约 0.35 秒），即在旁侧浮出不抢焦点、可点透的完整原图高清轻预览卡片，在多张折叠贴图间划过瞬间切换，移开即隐。

### 2. 截图选区比例预设快速选择（`#478`）
- **尺寸胶囊 + 主工具栏双入口一键直选**：点击选区顶部尺寸胶囊右侧的「比例」微晶角标，或点击截图主工具栏新增的「选区比例」按钮（支持在工具栏自定义中自由排序/显隐），即可弹出原生微晶玻璃 **11 档比例预设气泡**（`自由比例`、`1:1`、`4:3`、`3:2`、`16:9`、`16:10`、`21:9`、`1.618:1`、`9:16`、`3:4`、`2:3`）及 **一键横竖互换**，选中后立即以选区中心锚定重算并在屏幕边界内自动防越界。

### 3. 无显卡 / 远程桌面环境 CPU 离线 OCR 彻底修复与自动兜底（`#477` 感谢 `@holt22003`）
- **修复 WinML CPU 后端静默提示「未识别文字」**：根治自 v1.7.10 起在无 DirectML GPU、Windows Server 或 RDP 远程会话下，CPU 推理会话创建后提前释放模型权重导致复取会话失败、静默返回 0 区域的问题。
- **语义自检探针与零误杀自动回退**：升级自检探针校验真实会话复取与输出概率图分布健康度，并在运行时对异常全零/退化输出自动无缝降级至 OpenCV DNN CPU 引擎（对真实纯白/纯黑空白图零误判）。

### 4. 修复 `Win+V` 快捷键录制存成 `Win+0xE8` 导致接管半失效（`#482` 感谢 `@LiangDongXing-cn`）
- **全链路屏蔽保留虚键与内部掩码**：在底层键盘钩子录制态、快捷键解析序列化、IPC 落盘与设置页录制器建立 4 重防线，彻底拦截 Windows 未分配保留虚键（`0xE8`、`0xFC`、`0xFF` 等）及内部开始菜单抑制脉冲；现录制 `Win+V`（及 `Win+S`、`Win+Shift+S`）不会误弹系统面板、不会写入 `0xE8` 脏值，且保存后稳定接管。

### 5. 修复鼠标手势「浏览器通用」在 Chrome / Edge 中无法生效（`#481`）
- **打通 22 款主流浏览器自动路由**：修复「鼠标手势 -> 浏览器通用」配置集缺少进程匹配路由导致单独设置（如中键单击关闭标签页）在 Chrome、Edge、Firefox 等浏览器不生效的问题，完整覆盖 Chrome / Edge / Firefox / Brave / Opera / Vivaldi / Arc / Zen / 360 / QQ / 夸克等 22 款主流浏览器。
- **严格分层优先级与习惯保护**：用户单独为某款浏览器设置的「禁用/免打扰」或「单应用专属规则」始终优先于「浏览器通用」；同时自动清理旧出厂残留的 `D-R = 粘贴` 覆写，保护老用户在浏览器内继续沿用全局 `D-R` 关闭标签页习惯。

### 6. 修复 QuickLook 空格预览长行 TXT 自动换行失效与无法横向滚动（`#479` 感谢 `@17351590701`）
- **真软折行引擎与纯文本默认折行**：彻底修复超长文本行点击「自动换行」无响应及右侧内容截断的问题；`.txt`、`.log`、`.md` 等纯文本与文档文件首次空格预览默认开启自动换行，支持行号对齐、跨折行边界无损词法与 `Ctrl+F` 搜索高亮，以及最高 20 万视觉行流畅虚拟滚动。
- **关闭折行后五通道丝滑横滚**：关闭自动换行查看代码或日志时，完整支持 **底部水平滚动条拖拽**、**`Shift + 鼠标滚轮`**、**触控板横向滑动**、**键盘左右方向键** 以及 **正文左键拖拽平移**，切换折行时自动锚定当前阅读行不跳位。

### 7. 统一「另存为」继承用户自定义命名规则（`#483`）
- **快速保存与另存为命名规则一处生效**：将「另存为文件名模板」默认值统一改为空字符串（留空自动沿用快速保存自定义模板，并为历史版本已写入旧默认值 `Tools3000_{datetime}` 的用户执行一次性无损迁移），截屏选区、贴图、长截图、拼图、原位翻译与截图历史另存为全入口一致展开 `{app}`、`{title}`、`{w}`、`{h}` 等全部模板占位符。

### 8. 修复截图识别爱奇艺 / 优酷 / B站等网页视频卡片时高频闪烁（`#476` 感谢 `@0o-0`）
- **三层智能抗抖稳定器**：在截图智能元素识别链路中引入 4 DIP 框内空间死区、冻屏会话 `4x4 px` 量化点命中 LRU 缓存以及 150ms 多层级迟滞抗抖状态机，彻底消除鼠标轻微移动时在视频卡片容器、封面图与悬浮遮罩之间来回跳闪的问题；滑向相邻兄弟卡片或按 `Tab`/滚轮切换父子层级依然保持零延迟瞬切。

---

## 升级方式

- **应用内一键升级（`v1.7.18` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.19-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.19-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
