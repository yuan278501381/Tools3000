# Tools3000 全功能目录、动态演示与一软替代明细全表

[English](../FEATURES.md) · **简体中文** · [返回中文 README](README.zh-CN.md) · [交互式同类对比中心](https://tools3000.org/compare.html?lang=zh) · [40 组实机内存基准报告](../BENCHMARK_AND_COMPARISON.md)

> Tools3000 v1.7.18 全量采用 **C++20 + Rust（GPUI 0.3 / Slint / Direct2D）纯原生架构**，100% 零 Electron、零 WebView2 依赖，配备最小权限 Medium-IL 宿主、进程外高危 Shell/COM 防连坐隔离与零泄漏真便携模式；全套 28 项原子能力均支持在设置中心独立开关（关闭即卸载：0 进程、0 钩子、0 内存）。

---

## 目录

- [17 大核心模块全景说明](#17-大核心模块全景说明)
- [全功能动态演示库（15 组实录动图）](#全功能动态演示库15-组实录动图)
- [10 类常见软件一软替代对照与诚实边界](#10-类常见软件一软替代对照与诚实边界)
- [全部 28 项原子能力逐项平替对照全表](#全部-28-项原子能力逐项平替对照全表)
- [常用快捷键与本地数据路径速查](#常用快捷键与本地数据路径速查)

---

## 17 大核心模块全景说明

| 模块 | 核心体验（v1.7.18 纯原生现行版） |
| :--- | :--- |
| **极速融合文件搜索** | `Alt + Space`（支持接管 `Win + S`）毫秒秒搜百万 NTFS 文件、**无盘符 NTFS 挂载卷**，以及 **SMB/NAS 网络盘、UNC 共享与自定义目录**（断网/休眠保留离线快照，热路径零网络阻塞），同步集成**快捷启动台（自定义多级快捷方式目录）**、**资源管理器直接打字直搜**、**Directory Opus 13 Everything 1.4 IPC 完整兼容**、应用启动（`app:`）、37 个系统工具（`cmd:`）、纯离线原站图标书签（`bm:`/`b:`）与网页搜索；支持 **Live Watch 实时刷新**、**3 档内存模式**（含闲置 0 MB 休眠）、纯原生 GPUI 空格预览 **QuickLook**（资源管理器 / **Directory Opus 13** / **360 桌面助手** / 酷呆桌面），以及 350 KB 纯 Rust CLI 与只读本地 AI MCP Server。 |
| **文档正文全文搜索** | `content:`（或按需全文模式）基于 Rust SIMD 与多格式提取器穿透检索 Word、Excel、PDF、PPT、OFD、CAD 与源代码正文，云占位文件零水合，高亮上下文并一键复制行。 |
| **持久化剪贴板历史** | `Alt + V`（支持无痛接管 `Win + V` 不弹开始菜单）基于纯 Rust 原子持久化引擎（默认保留 5,000 条、重启不丢），具备双层智能去重、**剪贴板回收站（软删后悔药）**、固定坐标防覆写、可选**按分类独立记忆列表密度**、简洁模式分组栏、来源软件彩色原图标、重命名零失焦原位直填、跨浏览器/终端/AI IDE 拖贴、`Shift / Ctrl` 按序合并粘贴、富文本、内联编辑、`Alt + 1..9` 瞬贴与密码管理器自动跳过。 |
| **原生待办清单 (To Do)** | `Alt + Shift + D` 秒开独立原生 GPUI 待办工作台，支持「我的一天 / 重要 / 已计划 / 自定义清单」、**双引擎 AI 规划与任务/步骤台账**、子步骤拆解、截止日期与后台准点提醒、窄窗抽屉模式，以及 Microsoft To Do 原序无损导入与同步。 |
| **独立多引擎翻译窗口** | `Alt + Shift + T` 唤出纯原生 GPUI 翻译工作台，支持自由输入、剪贴板自动监听、1~4 家引擎并发快显对照、原生 **Anthropic Claude** 与自定义模型（OpenAI / DeepSeek / 本地 Ollama / DeepL）、6 档场景预设与专业术语表、单词音标词典卡、离线系统 TTS 朗读、翻译历史与生词本（支持导出 CSV 与 Anki），另配可选划词浮标与三连空格就地翻译替换。 |
| **动作流 2.0 与应用专属超级面板** | 4 段式强类型可视化编排器（可拖拽悬浮弹窗 + 快捷模板一键填好 + 脚本 Stdin 模板）与**按应用差异化的上下文超级面板**：**全部框选动作「松手一步直达」**（按住 `Alt` 停留微调），支持卡片级 **`Alt + 左键框选` / 修饰键+鼠标透明直框触发**、专属全局热键与零剪贴板污染的**实时试炼沙盒**。 |
| **全局文本扩展器** | 在任意 Windows 应用输入短触发词（如 `;date`、`;now`、`;sig`）秒速展开短语、15 类动态宏（`{{date+Nd}}`、`{{weekday}}`、`{{uuid}}`、`{{timestamp}}`、`{{user}}`、剪贴板与 `{{cursor}}`）、**通配符/正则动态触发**，以及**外部脚本/命令 stdout 实时注入**；兼容中日韩全/半角标点等价、密码管理器自动避让与隐私防污染标记，关闭零钩子零内存。 |
| **窗口管理套件（按需 · 默认关闭）** | 独立 Rust + Slint Fluent 引擎（零显存、未开启零进程零内存）：双层共视 **磁吸分屏（SnapZones）** 与 1:1 等比画布（支持拖拽时鼠标滚轮切换布局）、**工作区快照（Workspaces）** 4px 正红细边摆拍与 `+350ms/+850ms` 二次防复位校验、自由拖缩 **窗口速切器（`Alt+Tab` 拼音搜/`1–9` 直达 & 独立 `Alt+``）**，以及零滞后焦点/置顶边框。 |
| **鼠标与键盘映射（按需）** | 可视化单键、组合键、**鼠标按键与 `F13–F24` 扩展功能键**映射、静默带参启动程序（支持激活优先），或按住 `CapsLock` 开启主键盘区方向（`I/J/K/L`）与编辑引导层，支持**多应用分组方案**与高危键安全护栏，关闭零钩子。 |
| **文件对话框助手** | 在 Windows 原生「打开 / 另存为 / 选择文件夹」、**WPS 自定义文件对话框** 及 WinRAR 解压弹窗自动出现快捷导览条，按 `Ctrl + G` 跳活跃目录、`Ctrl + Shift + G` 内嵌搜目录一键跳转，严格保护另存文件名不被覆盖。 |
| **文件占用解锁（零常驻）** | 删不掉文件时通过资源管理器右键（可选仅 `Shift + 右键` 显示）、搜索结果右键或内置专页秒查占用进程并一键安全解锁；平时零常驻进程，纯当前用户 `HKCU` 注册，关闭即自动清理菜单项。 |
| **滚动长截图 2.0 与原生拼图工作台** | 全景滚动胶片舱支持**纵向 / 横向 / 全向「滑过头回头补帧」**、四边静态导航栏自动剥离、侧边**迷你视口雷达框**、确定/复制/贴图/保存零切屏秒交付、420px 高分屏卷轴、外凸剪刀裁切线与 **1:1 原始清晰度裁切放大带**、三档自滚、磁盘溢写防 OOM 与 `Ctrl + Z` 撤回末帧，另内置**原生多图拼图工作台**。 |
| **精准截图与专业标注** | `F1` 控件智能吸附、双主题现代真毛玻璃、HDR 自动色调映射、CAD 安全护航、标注态双击即复制、延时截图、默认虚线光学放大镜、6 种箭头（含**实心/空心锥形箭头**）、自由画笔马赛克/模糊/AI 消除、智能橡皮擦（50 步撤销重做）、开箱白字黑描边高反差文字、Figma/macOS 锐利光标、HUD 智能躲避、**4px/6px 极细框 + 连续滑块 + 极简边影 + 撕裂边缘（纸张断口）美化外壳**与持久化截图历史。 |
| **桌面贴图、分组与崩溃恢复** | `F3` 置顶贴图支持 120Hz 阻尼缩放、**`Alt + 滚轮` 1% 精准缩放**、**PS 级无边框模式**、**贴图原地二次标注**、8 向缩放、32 色分组与一键磁吸平铺、4K 无损冷压缩、**贴图回收站（`Shift + F3`）**、**WAL 快照崩溃自动恢复**、原生 OLE 拖出 PNG/GIF、色卡贴图、贴图内 `C` 取色/`K` 裁剪与多帧 **GIF 动图循环播放**。 |
| **50 语种离线 OCR 与多模态识图** | 内置 PP-OCRv6 本地离线识字（50 语种自动检测、冷启加速与**慢 GPU 自动降级**、计算后端与驻留时间可调、**OCR 文本区一键译文切换**、表格复制 Markdown/导出 CSV、红章穿透与 20 条识别历史），另支持可选**自定义 OpenAI 兼容多模态识图模型**（异常自动回退离线 OCR）；搭配 **1:1 原位截图翻译**（按住 `Space` 透视原图、双击译文块实时校对、一键复制/保存译图）。 |
| **录屏与无缝自动运镜演播室** | 免费无水印高清录屏联动键鼠回显与磨砂数字倒计时，停止即进 **1px 发丝无缝拼接双主题演播室（支持崩溃自动恢复）**——临界阻尼弹簧自动跟焦、3D 运镜、49 款画布背景、声波时间轴剪辑与离线 `.srt` 字幕；一键导出 **MP4**、**微信/聊天直发紧凑 GIF**（支持一键贴图）与**高清动态 WebP**。 |
| **全局手势、8 热区触发角、演示与看图器** | 多键划动、**手势包围盒一划即截**与完整**三键位鼠标摇杆**（4 套预设）、停顿防误触、33 款 CAD/3D 右键 0ms 直通、**8 热区多屏屏幕触发角与贴边（Studio Display 舞台）**、边缘滚轮、`SendText` 与高速 `t3k.*` Lua 脚本；搭配双击 `Ctrl` 2.2x 演示放大、屏幕画布文本备注工具、原生 D2D 按键回显、远控防卡键与可选独立 `<2 MB` Rust+D2D **Picasa 图片查看器**（41 格式、**原生打印**、`Ctrl+Shift+O` 识字）。 |

---

## 全功能动态演示库（15 组实录动图）

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/search_demo.webp" alt="毫秒级文件、应用、命令与原站图标书签融合搜索及空格快速预览" width="100%" /><br />
      <sub><b>1. 极速融合搜索与空格预览</b> · 原图标直达应用/书签/系统命令，Live 实时刷新与空格直看文档/压缩包/字体</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/ocr_live_text_demo.webp" alt="50 语种高精度离线文本识别、贴图划选与原位文本编辑" width="100%" /><br />
      <sub><b>2. 50 语种离线识字与批注</b> · 跨语种零切换离线识字，支持划选复制、波浪线批注与原位文本编辑</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/translate_demo.webp" alt="1:1 截图原位翻译与代码标识符保护" width="100%" /><br />
      <sub><b>3. 1:1 截图原位翻译</b> · 免 Key 双通道 + 自定义大模型/本地 Ollama，背景修补、代码保护与 0ms 原译瞬切</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/screen_recording_demo.webp" alt="录屏与自动运镜演播室" width="100%" /><br />
      <sub><b>4. 录屏与自动运镜演播室</b> · 屏幕录制、智能自动运镜，一键转微信 GIF、动态 WebP 与 MP4</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/scroll_capture_demo.webp" alt="全景滚动长截图与首尾无损裁切" width="100%" /><br />
      <sub><b>5. 滚动长截图</b> · 全景实时胶片预览、1:1 高清裁切放大带与首尾无损裁切</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/capture_markup_demo.webp" alt="精准截图标注与默认虚线放大镜" width="100%" /><br />
      <sub><b>6. 精准截图标注</b> · 默认虚线光学放大镜、空心锥形箭头、智能橡皮擦、隐私马赛克与自愈序号</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/pin_groups_demo.webp" alt="桌面贴图与多贴图分组按组切换与一键整理" width="100%" /><br />
      <sub><b>7. 桌面贴图与贴图组</b> · F3 多图置顶与 32 色分组，顶部导览条按组秒切显隐、一键磁吸平铺</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/content_search_demo.webp" alt="文档内容深度搜索与行号一键复制" width="100%" /><br />
      <sub><b>8. 文档内容搜索</b> · 穿透检索 PDF / Word / Excel / 代码正文，高亮上下文并一键复制行</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/clipboard_demo.webp" alt="重启不丢的剪贴板历史与 Shift/Ctrl 批量合并粘贴" width="100%" /><br />
      <sub><b>9. 剪贴板历史 (Alt + V)</b> · 关机重启不丢，5,000 条保留、简洁分组栏与 Shift/Ctrl 按序合并粘贴</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/text_expander_demo.webp" alt="全局文本扩展器：短缩写秒速展开、动态宏与零剪贴板污染" width="100%" /><br />
      <sub><b>10. 文本扩展器</b> · 输入 <code>;date</code> / <code>;sig</code> 任意窗口秒速展开，15 类动态宏与密码管理器避让</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/dialog_enhancer_demo.webp" alt="文件对话框助手 Listary 风格内嵌即搜即跳" width="100%" /><br />
      <sub><b>11. 文件对话框助手</b> · 打开/另存为及 WinRAR 弹窗直接搜目录一键跳，另存文件名绝不覆盖</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/file_locksmith_demo.webp" alt="文件占用解锁与托盘快捷开关" width="100%" /><br />
      <sub><b>12. 文件占用解锁</b> · 右键文件、搜索结果或页内直选，秒查占用进程并一键安全解锁</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/window_manager_demo.webp" alt="原生窗口管理套件：磁吸分屏、正红细边工作区摆拍与 Fluent 增强 Alt+Tab" width="100%" /><br />
      <sub><b>13. 原生窗口管理套件（按需）</b> · SnapZones 磁吸分屏与滚轮切布局、工作区精准复原与增强 Alt+Tab / Alt+`</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/caps_layer_demo.webp" alt="键盘映射与 CapsLayer 引导改键" width="100%" /><br />
      <sub><b>14. 键盘映射与 CapsLayer（按需）</b> · 单键/组合键映射、静默启动程序与 CapsLock + IJKL 方向编辑层</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/picasa_viewer_demo.webp" alt="独立 <2 MB Rust 图片查看器（复刻经典 Picasa）" width="100%" /><br />
      <sub><b>15a. 独立 &lt;2 MB 图片查看器</b> · 单文件零依赖独立运行，4K 锐度、41 格式与 Ctrl+Shift+O 一键识字</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/presenter_zoom_demo.webp" alt="双击 Ctrl 鼠标演示交互放大、聚光灯与原生 Direct2D 按键回显" width="100%" /><br />
      <sub><b>15b. 演示放大与按键回显（双击 Ctrl）</b> · 2.2x 实时交互放大（仍可点击打字）+ 聚光灯 + 原生 D2D 按键回显</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-CN/mouse_gesture_demo.webp" alt="全局鼠标手势与屏幕边缘滚轮" width="68%" /><br />
      <sub><b>附：全局鼠标手势与三键摇杆</b> · 默认停顿防误触、三键摇杆预设、窗口标题生效规则与边缘滚轮调音量</sub>
    </td>
  </tr>
</table>

---

## 10 类常见软件一软替代对照与诚实边界

老牌专精软件各有深厚积累，Tools3000 的目标不是否定它们，而是用**一个统一界面、统一快捷键、零广告零付费墙的纯原生套件**覆盖日常 90%+ 的高频组合场景，并坦诚标明何时建议保留专精单品：

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-zh.svg" alt="Tools3000 vs 竞品：8 大真实干活场景 3 态内存生命周期对比（基线 T0 -> 峰值 Peak -> +30s / +60s）" width="100%" />
</p>

<details>
<summary><b>展开查看：8 大赛道平替覆盖与诚实边界全景图</b></summary>
<br />
<img src="https://assets.tools3000.org/images/compare/feature-landscape-zh.svg" alt="Tools3000 一软平替 8 大赛道与诚实边界图谱" width="100%" />
</details>

| 常见独立工具 | Tools3000 覆盖的日常高频场景 | 仍建议保留或搭配原工具的专精场景 |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` / `Win + S` 毫秒级 NTFS + **SMB/NAS/UNC 与无盘符挂载卷**索引、**Directory Opus 13 Everything 1.4 IPC**、快捷启动台、拼音、`bm:` 书签、网页搜索与 `content:` 文档正文检索，内置 350 KB 纯 Rust CLI / MCP Server，按需启动不拖慢开机 | 需要 HTTP/ETP 局域网共享服务端、EFU 文件列表、EXIF/哈希全盘预索引，或强绑定旧 `es.exe` 脚本语法 |
| **Ditto / Windows `Win + V` 剪贴板** | `Alt + V` / `Win + V` 纯 Rust 原子持久化剪贴板（5,000 条重启不丢），双层去重、**剪贴板回收站后悔药**、分分类密度记忆、`Shift / Ctrl` 批量按序合并粘贴、富文本、内联编辑与 `Alt + 1..9` 秒贴 | 需要多台电脑之间的局域网 P2P 剪贴板实时同步（Friends）或 ChaiScript 脚本钩子 |
| **Snipaste / PixPin** | `F1` 截图标注（细线/撕裂美化外壳）、**滚动长截图 2.0（纵向/横向/全向回头补帧）**、**原生拼图工作台**、`F3` 120Hz 无边框/分组贴图（原地二次标注、GIF 播放、崩溃恢复与回收站）、1:1 截图原位翻译与 50 语种离线 OCR + 自定义多模态识图 | 需要跨 macOS/Linux 统一手感、文档版面转 Word/LaTeX（PixPin Pro）或特定命令行截图串联 |
| **WGestures / StrokesPlus** | 多键手势、**手势包围盒一划即截**与三键摇杆预设、停顿防误触、33 款 CAD/3D 右键 0ms 直通、边缘滚轮、**8 热区多屏触发角**、全屏游戏避让与 `t3k.*` Lua 脚本扩展 | 需要触发角碰撞/画线与纯摩擦边（WGestures 2），或多年沉淀的旧版 StrokesPlus 复杂宏 |
| **各类录屏工具（ShareX / FocuSee）** | 免费无水印录屏、键鼠回显、停止即进无缝双主题自动运镜演播室（**支持崩溃自动恢复**、声波剪辑与鼠标运镜），一键导出 MP4、微信直发 GIF 与动态 WebP | 需要 80+ 图床/S3/FTP/Webhook 截完自动上传链路、摄像头 AI 抠像/提词器或云端托管链接 |
| **Picasa 看图器 / FastStone / Windows 照片** | 可选内置不足 2 MB 的 Rust 复刻 Picasa 轻量看图器（可零依赖独立运行），极速开图、经典跟手动效，支持 4K High-DPI、41 格式（RAW/PSD/AVIF/SVG）、**原生打印**、无损翻转与一键识字 | 需要原版 Google Picasa 相册库管理、人脸识别，或专业批量 RAW 后期修图软件 |
| **Listary 对话框跳转 / PowerToys File Locksmith** | 在 Windows「打开 / 另存为」、**WPS** 与 WinRAR 弹窗直接输入搜目录一键跳转（严守另存文件名不覆盖）+ **资源管理器直接打字直搜**；零常驻「文件占用解锁」右键或页内直选一键安全解锁 | 需要 Listary 完整外部动作流插件生态，或极深度内核驱动级强制拆锁分析 |
| **Espanso / Beeftext / AutoHotkey 短语** | 内置原生文本扩展器（关闭零驻留），支持即时/边界双模式、15 动态宏、**通配/正则动态触发**、**外部脚本/命令 stdout 注入**、中日韩全半角标点等价、密码管理器避让、实时沙盒与 JSON 导入导出 | 需要复杂 YAML 交互表单弹窗或跨 Linux/macOS 同步 |
| **PowerToys FancyZones & Workspaces / AltTab** | 按需开启的纯原生 Rust + Direct2D/DComp 窗口管理套件（集成于 `Tools3000_Overlay.exe`，零显存、关闭零钩子零内存）：磁吸分屏与滚轮切布局、校验防复位工作区快照、可拖缩增强 `Alt+Tab`（拼音搜 + `1–9` 直达）与独立 `Alt+``，以及 GPUI 空格预览（**资源管理器 / DOpus 13 / 360 桌面助手**） | 需要 PowerToys 系统长尾工具（无界鼠标/Hosts/环境变量）或 i3 风格动态平铺 WM（GlazeWM / Komorebi） |
| **CapsLock+ / AutoHotkey 改键** | 按需开启的可视化**鼠标与键盘映射**（单键/鼠标键/组合键、`F13–F24`、静默带参启动与 `Caps+IJKL` 引导层）及**多应用分组方案** + **松手一步直达 `Alt+左键` 动作流**（关闭零钩子） | 需要复杂条件宏脚本语言或键盘固件级 QMK/VIA 刷写 |

---

## 全部 28 项原子能力逐项平替对照全表

> 以下 28 项能力均支持在「功能模块」中独立开关，关闭即卸载（0 进程 / 0 钩子 / 0 内存）；也可前往 **[交互式 28 项平替工作台](https://tools3000.org/compare.html?lang=zh#atomic)** 实时搜索筛选。

| 场景域 | 具体原子功能 | 常见独立替代软件 | Tools3000 实装与平替结论（免费开源） |
| :--- | :--- | :--- | :--- |
| 搜索与预览 | **1. 全盘与 NAS 毫秒搜索** | Everything / Listary | `Alt+Space` / `Win+S` 308 万 NTFS + **SMB/NAS/UNC 与挂载卷**秒搜 + **DOpus 13 IPC**，0M 休眠；需 HTTP/ETP 服务端、EFU 或 EXIF 预索引留 Everything |
| 搜索与预览 | **2. 文档正文全文搜索** | AnyTXT / Everything 1.5 | `content:` Rust SIMD 直搜 PDF/Office/OFD/代码正文，云占位零水合（直接平替） |
| 搜索与预览 | **3. 应用程序、快捷启动台、书签与命令搜索** | Listary / Flow Launcher / uTools | `app:` / `bm:` / `cmd:` + **快捷启动台** + **资源管理器直搜** + 网页搜索聚合应用、37 系统命令与离线原站图标书签（直接平替） |
| 搜索与预览 | **4. 文件对话框 `Ctrl+G` 快跳** | Listary Pro / QuickSwitch | 打开/另存为、**WPS** 及 WinRAR 弹窗按 `Ctrl+G` 跳活跃目录、`Ctrl+Shift+G` 全盘目录即搜，严守文件名不覆盖（免付费墙平替） |
| 搜索与预览 | **5. 空格多格式快速预览 (QuickLook)** | QuickLook / PowerToys Peek | 纯原生 GPUI 免插件直看 RAW/PSD/CAD/3D/字体/压缩包/PDF/Office，兼容**资源管理器 / DOpus 13 / 360 桌面助手 / 酷呆桌面**；需 `.qlplugin` 或 TC 留 QuickLook |
| 搜索与预览 | **6. AI 本地搜索 CLI & MCP Server** | `es.exe` / Node MCP | 350 KB 纯 Rust 零依赖直连 Claude / Cursor / Windsurf，屏蔽 `.ssh`/`.env`（按需启用） |
| 截图与翻译 | **7. 区域截图与控件吸附** | Snipaste / PixPin / 微信截图 | `F1` 控件吸附、HDR 色调映射、延时截图、自定义文件名模板、8 色值吸管、`Shift+F1` 重复与固定选区（直接平替） |
| 截图与翻译 | **8. 15 类矢量标注、美化外壳与原生拼图** | Snipaste PRO / PixPin Pro / CleanShot | 实心/空心锥形箭头、智能橡皮擦、自由画笔马赛克/AI 消除、4px/6px 极细与撕裂边缘美化外壳、**原生拼图工作台**全免费（免付费墙平替） |
| 截图与翻译 | **9. 智能滚动长截图 2.0** | PixPin / FastStone Capture | 全景胶片舱、**纵向/横向/全向回头补帧**、四边静态栏剥离、视口雷达、1:1 高清裁切放大带、三档自滚与 `Ctrl+Z` 撤回末帧（直接平替） |
| 截图与翻译 | **10. 桌面置顶贴图与崩溃自动恢复** | Snipaste / PixPin | `F3` 120Hz 缩放、`Alt+滚轮` 1% 精调、**PS 级无边框模式**、**原地二次标注**、GIF 播放、贴图回收站 (`Shift+F3`) 与 **WAL 崩溃自愈**（直接平替） |
| 截图与翻译 | **11. 32 色贴图分组与磁吸平铺** | Snipaste / PixPin | 32 色贴图分组、顶部导览条按组一键切换显隐与磁吸平铺整理（直接平替） |
| 截图与翻译 | **12. 50 语种离线 OCR 与多模态识图** | 微信 OCR / PixPin Pro / PowerToys OCR | 内置 PP-OCRv6（慢 GPU 自动降级、**文本区一键译文切换**）+ 表格 Markdown/CSV 导出 + 可选自定义多模态识图；需文档转 Word/LaTeX 留 PixPin Pro |
| 截图与翻译 | **13. 1:1 截图原位译、划词译与独立翻译窗** | 微信截图翻译 / PixPin Pro / Bob / Pot | 独立 GPUI 多引擎翻译窗 (`Alt+Shift+T`，支持 Claude/BYOK/Ollama/术语表/Anki) + 1:1 截图原位译与 `Alt+X` 划词译（免付费墙平替） |
| 录屏与演示 | **14. 高清录屏与动图导出** | PixPin / ScreenToGif / ShareX | 免费无水印导 H.264/H.265 MP4、微信直发紧凑 GIF（支持一键贴图）与动态 WebP；需 80+ 图床自动上传搭配 ShareX |
| 录屏与演示 | **15. 自动运镜录屏演播室** | FocuSee ($199) / Screen Studio | 弹簧跟焦、3D 运镜、49 背景、声波剪辑、离线字幕 SRT、0 显存残留；需摄像头 AI 抠像/提词器留 FocuSee |
| 录屏与演示 | **16. 鼠标演示放大（双击 `Ctrl`）与聚光灯** | ZoomIt / Find My Mouse | 2.2x 电影级交互放大（放大态下可真实点击打字）+ 聚光灯 + 点击波纹 + PPT 护航（直接平替） |
| 录屏与演示 | **17. 屏幕按键可视化回显 (Keycast)** | Keyviz / Carnac | 原生 Direct2D 极低占用（非 206M WebView2）+ 录屏自动停靠 + PPT 护航；需 3D 机械键帽留 Keyviz |
| 手势与输入 | **18. 全局鼠标手势、三键摇杆与边缘滚轮** | WGestures 2 / StrokesPlus | 多键与三键摇杆（4 套场景预设）、停顿防误触、修饰键临时放行、边缘滚轮与 33 款 CAD/3D 0ms 直通（免付费墙平替） |
| 手势与输入 | **19. 手势 `t3k.*` Lua 自动化脚本引擎** | StrokesPlus.net / WGestures 2 Pro | 内置完整 Lua 脚本动作编排按键、窗口与外部命令，100% 免费开源（免付费墙平替） |
| 手势与输入 | **20. 重启不丢的历史剪贴板 (`Alt+V`)** | Ditto / EcoPaste / CopyQ / Win+V | 纯 Rust 5,000 条持久化、双层去重、**回收站后悔药**、分分类密度记忆、接管 `Win+V` 不弹开始菜单、重命名零失焦直填与图片 OCR；需局域网多机同步留 Ditto |
| 手势与输入 | **21. 全局文本扩展器（宏 / 正则 / 脚本）** | Espanso / Beeftext / AutoHotkey | 可视化 GUI + 15 动态宏 + **通配/正则动态触发与脚本 stdout 注入** + 中日韩标点等价 + 避让密码管理器；需 YAML 交互表单或跨系统同步留 Espanso |
| 手势与输入 | **22. 鼠标与键盘映射 + 动作流 2.0（按需）** | CapsLock+ / AutoHotkey / PowerToys | 可视化**鼠标与键盘映射**（**多应用分组**、`F13–F24`、`Caps+IJKL`）、**应用专属超级面板**与**松手一步直达 `Alt+左键` 动作流**，关闭零钩子（直接平替） |
| 窗口与多屏 | **23. 磁吸分屏 (`SnapZones`)** | PowerToys FancyZones | 纯原生 Rust+D2D（0 显存、关闭 0 内存）：双层共视分屏、拖拽滚轮切布局与 1:1 磁吸画布，退场 30.2M（低 8.2x）（直接平替） |
| 窗口与多屏 | **24. 工作区快照 (`Workspaces`)** | PowerToys Workspaces | 识别目录/IDE 项目 + 正红细边一键恢复 + 二次稳态校验防自复位 + 置顶快捷面板（直接平替） |
| 窗口与多屏 | **25. 增强 `Alt+Tab` & 同应用 `Alt+``** | AltTab / PowerToys Window Hopper | 双栏 DWM 实时缩略图、拼音搜窗、`1–9` 瞬跳、UWP 全兼容（直接平替） |
| 看图与系统 | **26. 独立 `<2 MB` 图片查看器** | Google Picasa / FastStone / Windows 照片 | Rust+D2D 复刻 Picasa 动效，单文件零依赖独立用，4K 锐度、41 格式与 `Ctrl+Shift+O` 一键识字，零广告（直接平替） |
| 看图与系统 | **27. 文件占用解锁（按需零常驻）** | LockHunter / PowerToys File Locksmith | 平时 0 进程 0 内存，右键秒查全部占用进程并一键解锁（直接平替） |
| 看图与系统 | **28. `.t3kpack` 加密备份、原生待办与远控防卡键** | 商业云同步 / Microsoft To Do | 免账号 `.t3kpack` v2 分模块备份（本地/同步盘/WebDAV/S3 + AES-256-GCM）、原生待办 (`Alt+Shift+D`) 与远控防卡键 |

---

## 常用快捷键与本地数据路径速查

所有快捷键均可在设置中心自由修改，内置冲突检测与高危系统热键安全护栏：

| 快捷键 | 功能 |
| :--- | :--- |
| `Alt + Space` | 呼出 / 隐藏极速搜索（支持 `app:` / `cmd:` / `bm:` / `content:` / 网页搜索，选中按 `Space` 快速预览） |
| `Alt + V` | 呼出 / 隐藏剪贴板历史（支持 `Shift / Ctrl` 按序合并粘贴、`Alt + 1..9` 瞬贴，支持接管 `Win + V`） |
| `F1` / `Shift + F1` | 区域截图、标注与一键原位翻译（`Shift + F1` 重复上次选区，截图内按 `R` 切换历史/固定选区） |
| `F3` / `Shift + F3` | 将剪贴板图像、文本或色卡置顶贴图（`Shift + F3` 从贴图回收站一键恢复误关贴图） |
| `Alt + Shift + D` | 呼出 / 隐藏原生待办清单（To Do） |
| `Alt + Shift + T` | 呼出 / 隐藏独立多引擎翻译窗口（`Alt + X` 划词快译） |
| 快速双击 `Ctrl` | 唤起 / 关闭实时演示交互放大或鼠标聚光灯 |
| `Ctrl + Alt + Backspace` | 远控修饰键卡死一键释放（或快速双击右侧 `Ctrl`） |

### 界面入口与本地数据路径

完整兼容包含中文、日文、韩文、俄文、阿拉伯文等非英文字符的安装目录与 Windows 用户名：

| 项目 | 界面入口 / 标准安装路径 | 绿色便携版路径 |
| :--- | :--- | :--- |
| **统一可配置备份 (`.t3kpack` v2)** | `系统总控 -> 通用设置 -> 配置备份与同步`（支持本地 `.t3kpack` 导出导入、同步盘、WebDAV 与 S3 + 可选 AES-256-GCM 端到端加密） | 同左（凭据由 Windows DPAPI 加密保护，恢复前自动留存安全快照） |
| **内存策略与回收时间表** | `洞察与关于 -> 内存策略`（4 级按需挂起、闲置卸载与自动回收策略） | 同左 |
| **贴图自动识字 & 选区管理** | `效率工具 -> 截图与录屏 -> 贴图与固定选区` | 同左 |
| **文件占用解锁** | `系统总控 -> 功能模块` / `效率工具 -> 文件占用解锁` / 托盘、文件与搜索结果右键 | 同左（纯 `HKCU` 用户右键项，平时零常驻、关闭即自动清理） |
| **搜索原图标 / 实时刷新 / 内存模式** | `效率工具 -> 文件搜索`（图标风格 / 实时监控 / 服务内存管理 / 分类拖拽排序） | 同左（浏览器书签原站图标纯离线读取本地缓存，零联网） |
| **50 语种离线识字包** | `效率工具 -> 文本识别与翻译`；模型存于 `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<程序目录>\data\models\ocr\` |
| **剪贴板历史与待办数据** | `%LOCALAPPDATA%\Tools3000\clipboard\` 与 `%LOCALAPPDATA%\Tools3000\todo\` | `<程序目录>\data\clipboard\` 与 `<程序目录>\data\todo\` |
| **全局配置与诊断日志** | `%LOCALAPPDATA%\Tools3000\config\config.json` 与 `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` | `<程序目录>\data\config\` 与 `<程序目录>\data\logs\` |
| **独立命令行与看图工具** | `C:\Program Files\Tools3000\tools3000-cli.exe`（CLI / MCP）与 `Tools3000_Picasa_Viewer.exe` | `<程序目录>\tools3000-cli.exe` 与 `Tools3000_Picasa_Viewer.exe` |

---

Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors · 基于 [GNU GPL v3.0](../../LICENSE) 开源。
