# Tools3000 v1.7.11 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.11** (compared against **v1.7.10**). This release modernizes the entire screenshot, screen recording, scrolling capture, pin toolbar, and shortcut customizer visual language with real frosted glass and refined typography, promotes the high-contrast white-text dark-outline style to the out-of-the-box default for screenshot text annotations, and adds full inline **Text Note** support to the live Screen Annotator overlay alongside matching settings:

1. **Modern Dual-Theme Frosted Glass Redesign Across Capture, Recording, Scrolling & Pin Overlays**
   - **Real Backdrop-Refracting Frosted Glass**: Screenshot primary/secondary toolbars, quick-action side dock, customize-toolbar popover, style popovers, and dimension pill now refract the live screen backdrop behind rounded geometry in both Light (Porcelain Frost) and Dark (Obsidian Frost) themes, paired with dual soft elevation shadows, a crisp 1px top glass highlight rim, softened icon contrast, clearer group dividers, and a frameless glowing confirm pill.
   - **Unified Visual Language Across Related Overlays**: Extended the same modern frosted surface, rounded corners, softened iconography, and accent pill styling to the live recording top control bar, scrolling capture control bar and live preview dock, long-image studio header and minimap card, desktop pin floating bar / context menu / translate bar, and capture dropdown/slider popovers.
   - **Direct2D "Edit Shortcuts" Popup Overhaul**: Rebuilt the capture shortcut binding dialog from legacy GDI tables into a crisp Direct2D frosted-surface popup featuring tactile segmented tabs, symmetrical grouped cards, and physical micro-keycap badges.

2. **High-Contrast White-Text + Dark-Outline Default for Screenshot Text Annotations**
   - Opening screenshot text annotation for the first time now defaults directly to the **White + Dark Outline** high-contrast preset (crisp white ink, deep obsidian outline, and subtle drop shadow) so labels remain immediately readable over both light web pages and dark code editors—without affecting rectangle/arrow default colors and while continuing to remember any custom style changes you make.

3. **Live Screen Annotator: Inline "Text Note" Tool & Default Startup Tool (`#376`)**
   - **New 8th Tool (`7` or `T`) & Startup Tool Option**: Added **Text Note** (`7` / `T`, with Eraser now on `8`) to the Screen Annotator toolbar and added **Text Note** plus a dedicated **Default Text Size** selector under `Settings -> Productivity -> Mouse Spotlight & Effects -> Screen Drawing & Live Annotation`.
   - **Full Inline Editing with Live Chinese/CJK IME Tracking**: Dynamically enables system IME only while typing a text note—keeping all single-key drawing shortcuts (`1-8`, `T`, `R/B/Y/G/O/W`, `E`, `Tab`, `Esc`) instant outside text editing while supporting live IME composition underlines and cursor-anchored candidate windows while typing.
   - **Sharp High-Contrast Vector Outlines & Seamless Post-Edit Control**: Renders crisp hardware-accelerated vector-outlined text with soft shadows and an independent font-size channel (`14px-72px`, default `26px`) adjustable via mouse wheel, `[`/`]`, or the toolbar size pill without disturbing brush stroke width. Matches screenshot text muscle memory (`Enter` for newline, `Ctrl+Enter` / click outside / `Esc` to finish without closing the canvas), and supports live recoloring while typing, drag-to-move, double-click re-editing, object-level erasing, and full Undo/Redo (`Ctrl+Z` / `Ctrl+Y`).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.11-Setup.exe` / `Tools3000-v1.7.11-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.11**（以已正式发布的 **v1.7.10** 为对比基线）。本次版本将截屏、录屏、长截图、贴图与快捷键自定义等全系原生浮层全面升级为现代双主题真毛玻璃视觉体系，将高可读性的「白字黑描边 · 高反差」设为截图文字标注的开箱默认预设，并为屏幕实时画布补齐了完整的「文本备注」输入、编辑与默认起手工具支持：

### 1. 截屏、录屏、长截图、贴图与快捷键弹窗全面升级为双主题现代真毛玻璃视觉
- **截屏工具栏与自定义面板现代重塑**：主/副工具栏、侧边快捷竖条、自定义工具栏弹窗、样式微面板与选区尺寸胶囊全面支持跟随系统/软件明暗的双主题真毛玻璃实时背景折射，搭配双层柔和投影、顶部 1px 玻璃高光内棱、常态柔化/悬停提纯的图标视觉层级、更清晰的分组竖线、现代无框微光确认按钮、微凹立体分段条与三列圆角微卡片分组，并在展开自定义面板时自动避让右侧竖条防重叠。
- **全系同类原生浮层视觉 100% 统一**：将同一套现代微晶表面、柔润圆角比例、图标对比度与强调主按钮同步覆盖至录屏进行中顶部悬浮控制条、长截图滚动控制条与实时预览侧窗、长图编辑工作台顶栏/迷你缩略图卡、桌面贴图悬浮工具栏/右键顶栏/翻译条，以及截屏下拉菜单与无级滑块浮窗。
- **「编辑快捷键」弹窗 Direct2D 全新重绘**：告别传统白底平铺表格，重构为 Direct2D 微晶玻璃表面 + 顶部 4 分类微凹分段条 + 对称圆角微卡片分组 + 实体微晶键帽与录制态柔光高亮。

### 2. 截图文字标注开箱默认采用「白字黑描边 · 高反差」预设
- 首次使用截屏文字标注时，直接默认应用纯白字体 + 深邃曜石黑描边 + 柔和微投影的高反差样式，无论标注在亮色文档、网页还是深色代码/终端画面上都清晰锐利；不影响矩形、箭头等其他图形工具的默认配色，用户随时可按习惯调整并跨次自动记忆。

### 3. 屏幕画布新增「文本备注」工具与默认起手绘图工具支持（`#376`）
- **新增「文本备注」工具与设置项**：屏幕画布浮动工具栏新增第 7 项 **「文本备注」**（快捷键 `7` 或非编辑态按 `T` 秒切，橡皮擦顺延至 `8`）；在 `设置 -> 效率工具 -> 鼠标演示与特效 -> 屏幕画图与实时标注` 的 **「默认起手绘图工具」** 中新增 **「文本备注」** 选项，并同步提供独立的 **「默认文本字号」** 档位选择。
- **动态中文输入法（IME）门控与候选窗光标跟随**：非编辑态自动静默输入法，保证 `1-8`、`T`、`R/B/Y/G/O/W`、`E`、`Tab`、`Esc` 单键秒响不吞键；点击画布落点进入文本编辑态后自动激活中文输入法，支持未上屏拼音下划线预览，并将输入法候选框精准锚定在当前光标正下方，打字期间绝不误触清屏或切工具。
- **高反差矢量描边字幕与完整编辑体验**：采用硬件加速 DirectWrite 真矢量轮廓描边 + 柔和微投影，提供独立于画笔线宽的字号通道（`14px~72px`，默认 `26px`），支持鼠标滚轮、`[`/`]` 与工具栏微晶胶囊实时调字号及编辑中不失焦换色；沿用与截图文字标注完全一致的操作习惯（`Enter` 换行、`Ctrl+Enter` / 点击画布空白 / `Esc` 结束编辑且不误关画布），定稿后仍支持直接拖拽平移位置、双击原地重编辑、对象级橡皮擦精准擦除与全链路 `Ctrl+Z` / `Ctrl+Y` 撤销重做。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新` 一键下载并原地升级，完整保留全部配置、自定义快捷键、手势规则、剪贴板历史、待办事项、桌面贴图与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.7.11-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.7.11-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.7.11-Setup.exe` | `e3bfebc305cc0f5df72446f49252b12334ef2c2aaed43cc0a47d97cff81f3c7b` | [VirusTotal 查验](https://www.virustotal.com/gui/file/e3bfebc305cc0f5df72446f49252b12334ef2c2aaed43cc0a47d97cff81f3c7b) |
| `Tools3000-v1.7.11-win-x64-portable.zip` | `1c73b3a117baf39b87537201619dcc5c700abb549ccb6e0cb33cbea45cd72311` | [VirusTotal 查验](https://www.virustotal.com/gui/file/1c73b3a117baf39b87537201619dcc5c700abb549ccb6e0cb33cbea45cd72311) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.7.11-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
