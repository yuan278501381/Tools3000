# Keyviz (2.1.x) 竞品功能与生态实证调研档案

| 维度 | 实证信息 |
| :--- | :--- |
| **软件名称** | Keyviz |
| **调研基线版本** | v2.x（v2.0 / v2.1.x 系列） |
| **开源协议** | GNU General Public License v3.0 (GPL-3.0) |
| **商业模式与定价** | 100% 免费开源（GitHub Releases 直接免费提供 Windows `.msi`、macOS `.dmg` 与源码构建，无付费层、无水印、无订阅） |
| **技术栈与平台** | 跨平台桌面应用（v1.x 基于 Flutter，v2.x 重构演进引入现代化桌面架构/Tauri 与 Web/Flutter 渲染栈）；原生支持 Windows、macOS（Apple Silicon / Intel）及 Linux (X11) |
| **官方仓库** | https://github.com/mulaRahul/keyviz |

---

## 一、 免费与付费边界

Keyviz 为彻底的开源免费工具：
- **核心与进阶样式全免费**：所有键帽预设样式、修饰键独立配色、鼠标点击高亮特效、历史堆叠模式、入场/退场动画、多显示器定位及快捷键过滤器全部免费开放，无任何 Pro 解锁或商业录屏水印限制。

---

## 二、 完整功能列表（Keyviz 2.x / 2.1.x）

### 1. 按键可视化与智能过滤模式
- **仅显示快捷键（Hotkey Filter）vs 全键显示（All Keys）**：
  - 开启 Hotkey Filter 后，普通连续打字不刷屏，仅显示带修饰键（`Ctrl`、`Alt`、`Shift`、`Win`/`Cmd`）的组合快捷键，适合写代码、设计演示与教学录屏。
  - 关闭过滤后可全量实时展示每个按键（含功能键、方向键、标点及可选的 Shift 组合符号如 `Shift + 3` 显示 `#`）。
- **自定义按键过滤器（Custom Filters）**：支持细粒度忽略指定修饰键（如单独屏蔽 `Shift` 避免打大写字母刷屏）或屏蔽特定按键/输入，减少敏感信息（如密码输入）暴露风险。
- **跨平台键位符号适配**：支持自动展示规范图标与平台专属符号（Windows 徽标、macOS `Cmd/Opt/Ctrl` 图标等）。

### 2. 鼠标点击、滚轮与拖拽联动可视化
- **完整鼠标事件追踪**：支持实时捕获并展示鼠标左键点击、右键点击、中键点击、滚轮上下滚动以及按住拖拽事件。
- **键鼠组合联动**：支持清晰呈现 `Ctrl + Click`、`Alt + Drag`、`Shift + Scroll`、`Cmd + Click` 等高频设计与剪辑软件核心组合操作。
- **光标点击高亮（Cursor Highlighting）**：支持在光标位置实时渲染点击高亮反馈，与独立按键浮层相辅相成。

### 3. 高度可定制的视觉样式体系
- **多套键帽视觉预设（Keycap Styles）**：内置 **Mechanical（机械立体键帽）**、**Elevated（悬浮立体）**、**Minimal（极简扁平）**、Solid/Flat 等多种现代键帽风格，彻底摆脱传统工具的纯文字黑框观感。
- **修饰键与普通键双通道独立配色**：分别为修饰键（`Ctrl/Alt/Shift/Win`）和普通主键自定义背景色、前景色、边框色与圆角、阴影。
- **字号、图标与几何细节**：支持自由调节缩放比例、字体大小、边框宽度、键帽图标显隐与组合连接符样式。
- **多语言界面**：v2.x 支持英文、中文、西班牙语、法语等界面本地化。

### 4. 历史堆叠（History Mode）、位置边距与动画系统
- **历史堆叠模式（History Mode）**：
  - 可开启或关闭历史轨迹显示，在屏幕上保留最近数次按键/快捷键的连续序列（支持向上或向下堆叠排列），方便教程观众回看刚刚按过的多步连招（如 Vim / Blender / Photoshop 连续快捷键）。
- **灵活定位与多显示器支持**：
  - 支持屏幕九宫格/各角落与边缘对齐定位，可精细调整 X/Y 轴屏幕边距（Margin）。
  - 支持多显示器环境指定显示目标屏幕。
- **入场/退场动画与驻留时长**：
  - 提供多种预设入场与退场动效（淡入淡出、缩放弹出、滑动等），并可自定义按键停留时长（Linger Duration）与动画速度。
- **OBS 录屏/直播兼容**：支持作为独立窗口源接入 OBS Studio，搭配系统托盘控制与全局启停开关快捷键随时暂停录制回显。

---

## 三、 社区与用户群最依赖的核心杀手级功能

在 Reddit、GitHub、OBS 论坛、V2EX 与小众软件的评测中，Keyviz 迅速取代老牌工具 *Carnac*、*KeyCastOW* 和 *KeyCastr* 的核心原因在于：
1. **“颜值即正义”的现代机械/立体键帽美学**：Mechanical / Elevated 等高质感矢量键帽配合修饰键分色，直接提升 B 站/YouTube 软件教程、直播编程和产品 Demo 的专业观感，开箱即出片。
2. **Hotkey Filter（仅显快捷键）+ 鼠标动作联动（如 `Alt + Drag`）**：对于 Blender、Figma、Photoshop、VS Code 教程作者来说，只显示快捷键和键鼠组合拖拽（而不把聊天/写文档时的字母全刷出来）是绝对刚需。
3. **历史堆叠回看**：观众在看快节奏操作演示时来不及记住单帧闪过的热键，堆叠历史列让观众有充足时间看清操作链路。
4. **全平台免费开源**：Windows / macOS / Linux 三端统一开源免费，团队协作录制跨平台教程风格一致。

---

## 四、 社区高频痛点与已知局限

1. **资源占用高于原生 C++ 工具**：早期 Flutter 版本及 Webview/图形渲染层常驻内存和 GPU 占用相对原生 Win32/Direct2D 工具（几 MB）明显偏高。
2. **无原生屏幕录制与自动运镜闭环**：Keyviz 仅是独立浮层工具，录制视频时仍需用户自行搭配 OBS / ScreenToGif 等软件，无法自动停靠至录屏选区内部，也无法与鼠标聚光灯、点击放大或自动运镜无缝整合。
3. **边界场景兼容性偶发问题**：在社区 Issue 中偶见全屏独占游戏未自动静默、部分系统权限（如 macOS 辅助功能/输入监控或 Windows 管理员提权窗口）下丢键、以及某些 v2.0 预览/迭代版本的过滤规则稳定性或重启配置问题。
4. **缺少实时键盘热力图/键鼠统计或远程桌面防粘滞**：定位严格聚焦于“演示期按键可视化”，不包含日常效率统计或输入辅助能力。

---

## 五、 权威参考来源

- Keyviz 官方 GitHub 主仓库：https://github.com/mulaRahul/keyviz
- Keyviz 官方 Releases 与 v2.x 更新日志：https://github.com/mulaRahul/keyviz/releases
- Keyviz SourceForge 分发页：https://sourceforge.net/projects/keyviz.mirror/
- OBS Studio 社区联动讨论：https://obsproject.com/forum/
- 社区评测来源：HelloGitHub (`hellogithub.com`)、小众软件 (`appinn.com`)、V2EX (`v2ex.com`)、Reddit
