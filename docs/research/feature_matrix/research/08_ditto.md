# Ditto (3.25.x) 竞品功能与生态实证调研档案

| 维度 | 实证信息 |
| :--- | :--- |
| **软件名称** | Ditto Clipboard Manager |
| **调研基线版本** | v3.25.x（含 v3.24 稳定基线至 v3.25 最新特性） |
| **开源协议** | GNU General Public License v3.0 (GPL-3.0) |
| **商业模式与定价** | 100% 免费开源（GitHub / SourceForge / Microsoft Store / Winget / Chocolatey 均完全免费、无广告、无付费功能墙） |
| **技术栈与平台** | C++ / Win32 / MFC + SQLite（v3.25 升级集成 `SQLite3MultipleCiphers`）；仅限 Windows |
| **官方仓库与主页** | GitHub：https://github.com/sabrogden/Ditto ；文档主页：https://ditto-cp.sourceforge.io/ |

---

## 一、 免费与付费边界

Ditto 自发布以来始终保持 **100% 免费且 GPL 开源**：
- **无任何收费分级**：无限历史记录、分组置顶、局域网多机加密同步（Friends）、ChaiScript 脚本自动化、特殊粘贴变换、快捷粘贴槽、便携版等全部高阶能力全部免费开放。
- **分发渠道一致**：GitHub Releases（安装版/便携 `.zip`）、SourceForge、Microsoft Store、Winget (`Ditto.Ditto`)、Chocolatey (`ditto` / `ditto.portable`) 功能完全一致。

---

## 二、 完整功能列表（Ditto 3.25.x）

### 1. 无限持久化存储与多格式捕获
- **SQLite 持久化引擎**：所有剪贴板条目持久化存入本地 SQLite 数据库（重启不丢失）；条目数量上限与自动过期天数均可自由设置，支持海量/事实无限历史，并支持一键压缩清理数据库。
- **数据库加密演进（v3.25）**：引入 `SQLite3MultipleCiphers` 底层支持，强化本地剪贴板数据库加密能力。
- **全格式剪贴板捕获**：
  - 纯文本 (`CF_TEXT` / `CF_UNICODETEXT`)、富文本 HTML (`CF_HTML`) 与 RTF (`CF_RTF`)。
  - 位图与图片 (`CF_DIB` / PNG)，支持列表内嵌缩略图（v3.25 优化缩略图生成速度并默认改用 Bicubic 双三次插值提升清晰度）。
  - 文件列表 (`CF_HDROP`) 及用户可手动追加的任意自定义 Windows 剪贴板格式。
  - 颜色代码自动识别预览（v3.25 增强 `#RRGGBB` 与 `rgb(...)` 色值色块绘制）。

### 2. 极速呼出、全文搜索与快捷粘贴槽
- **全局热键瞬时呼出**：默认 `Ctrl + \``（可完全自定义），支持窗口出现在光标位置、屏幕居中或记住上次位置，支持透明度、常驻置顶（Always on Top）与暗色/Nord/Terminal 等多套主题皮肤（v3.25 修复主题版本加载）。
- **毫秒级全文搜索**：唤出后直接打字即动态过滤历史记录，支持：
  - 普通子串搜索、通配符搜索、正则表达式搜索。
  - 按分组搜索、按来源或全量搜索。
- **快捷粘贴槽（Quick Paste Positions 1–10）**：可为最近的第 1–10 条历史条目绑定独立全局快捷键，无需打开主列表即可盲操直贴。
- **单条目专属全局快捷键 & 命名粘贴（Named Paste）**：任意常用固定条目（如邮箱、SQL 模板、签名）可单独绑定全局热键，或赋予短名称快速调用。

### 3. 分组管理、置顶与条目编辑
- **置顶（Sticky Clips）**：高频条目可永久置顶于列表顶部（支持分别置于首部或尾部）且免于过期自动清理。
- **自定义分组与嵌套分组（Groups）**：支持建立树形多级分组管理长期模板与分类素材，支持组内独立检索。
- **内联编辑与描述备注**：支持直接打开编辑器修改任意历史条目的文本内容、修改显示描述（Description）或查看所有底层剪贴板格式字节详情。
- **多选合并粘贴（Multi-Paste）**：使用 `Shift` / `Ctrl` 多选多条记录，按选中顺序或反序合并粘贴，可自定义条目间分隔符（换行/空格/自定义字符串），并支持“粘贴不改变条目顺序（Paste Don't Change Clip Order）”。

### 4. 特殊粘贴（Special Paste）与自动化脚本（ChaiScript）
- **纯文本粘贴**：默认 `Shift + Enter`（或配置默认行为）一键剥离 HTML/RTF 样式仅粘贴纯文本。
- **丰富的 Special Paste 变换菜单（含 v3.24/v3.25 扩展）**：
  - 大小写转换：`UPPERCASE`、`lowercase`、`Capitalize`、`Sentence case`、`CamelCase`（v3.24/v3.25 新增）。
  - 文本清洗与格式转换：去除换行符（Remove line feeds）、仅粘贴 ASCII 字符（1–127，v3.25 新增）、去除首尾空白、Windows/POSIX 路径斜杠转换（`Posixify Paths`，v3.24/v3.25 新增）。
  - 特殊生成与类型转换：粘贴新生成的 GUID（v3.24/v3.25 新增）、插入当前日期时间、以图片形式粘贴（`Paste as Image`，v3.24/v3.25 新增）、粘贴并原样保留列表排序。
- **内置 ChaiScript 脚本引擎（On Copy / On Paste Scripts）**：
  - 在 `Options -> Advanced -> On Copy Scripts / On Paste Scripts` 中编写自定义脚本。
  - 暴露 `clip` 对象 API（如 `GetAsciiString()`、`SetAsciiString()`、`GetClipMD5()`、`GetActiveApp()`、`AsciiTextMatchesRegex()`、`AsciiTextReplaceRegex()` 等）。
  - 可在复制瞬间按来源应用、窗口标题或正则自动清洗追踪参数/丢弃垃圾条目，或在粘贴瞬间执行任意自定义格式化逻辑。

### 5. 局域网多机加密同步（Friends）与安全隔离
- **点对点局域网同步（Friends）**：无需第三方云账号，在 `Options -> Friends` 中填入局域网内其他运行 Ditto 的主机 IP/计算机名（v3.24/v3.25 新增支持自定义端口与本地绑定 IP），即可实时双向或单向加密广播同步剪贴板（含文本与图片），完美适配多台办公电脑及局域网远程桌面环境。
- **应用排除与隐私防污染**：支持按进程名设置不监听的黑名单（如密码管理器）、按窗口标题过滤、配置忽略重复内容、设定复制缓冲区恢复延迟（v3.25 新增）。
- **命令行控制**：支持 `Ditto.exe /Exit` 等 CLI 参数便于自动化脚本控制。

---

## 三、 社区与用户群最依赖的核心杀手级功能

在 Reddit (`r/windows`, `r/software`, `r/productivity`)、V2EX、Linux.do 与小众软件中，Ditto 常年稳居 Windows 剪贴板工具榜首，十年老用户最离不开的核心功能包括：
1. **“几年历史随便搜”的 SQLite 极速持久检索**：对比 Windows 自带 `Win + V` 仅保留 25 条且重启清空（未同步时），Ditto 能轻松存数万条历史并毫秒级搜索定位几个月前复制过的命令、单号、代码片段。
2. **`Shift + Enter` 无格式纯文本粘贴与 Special Paste**：写文档、发邮件或往终端粘贴网页内容时，一键剥离字体/底色、转大小写、去换行、Windows 路径转 POSIX 路径，直击日常刚需。
3. **局域网点对点加密同步（Friends）**：内网开发者、双机办公党与政企断网环境下，无需登录微软/云账号即可跨机共享剪贴板，是商业软件和系统自带剪贴板最难覆盖的差异化优势。
4. **多选有序合并粘贴 + 快捷粘贴槽 + 单条独立热键**：批量收集零散信息后一次性合并贴出，或把常用片段绑定到固定热键，兼职半个文本扩展器。
5. **ChaiScript 脚本钩子**：极客用户通过 `On Copy` 脚本自动过滤无意义剪贴、清理 URL 追踪参数或执行正则替换。

---

## 四、 社区高频痛点与已知局限

1. **界面极其复古（经典 Win32/MFC 质感）**：默认 UI 与设置对话框陈旧密密麻麻，不符合 Windows 11 Fluent Design 审美，高分屏与暗色模式细节打磨不如现代原生应用。
2. **配置项晦涩、上手门槛偏高**：高级选项分散且命名偏工程化，普通用户很难发现 Friends 同步、ChaiScript、多选粘贴或分组管理的正确配置方式。
3. **不支持原生跨端云同步（移动端/macOS）**：Friends 仅限局域网直连，没有开箱即用的跨外网同步与 iOS/Android/macOS 客户端。
4. **默认热键 `Ctrl + \`` 与 VS Code 终端等快捷键冲突**：开发者装完后几乎必改热键；此外缺少与截图贴图/离线 OCR/跨窗口原生拖拽粘贴（如直接拖图进浏览器/微信/AI IDE）的一体化联动。

---

## 五、 权威参考来源

- Ditto 官方 GitHub 仓库：https://github.com/sabrogden/Ditto
- Ditto GitHub Releases 与 3.24/3.25 更新日志：https://github.com/sabrogden/Ditto/releases
- Ditto 官方 Wiki（含 ChaiScript / Special Paste / Friends 文档）：https://github.com/sabrogden/Ditto/wiki
- Ditto SourceForge 官网与镜像：https://ditto-cp.sourceforge.io/ 及 https://sourceforge.net/projects/ditto-cp/
- Microsoft Store 页面：https://apps.microsoft.com/detail/9nblggh3zbjq
- 社区讨论来源：Reddit (`r/windows`, `r/software`)、V2EX (`v2ex.com`)、小众软件 (`appinn.com`)
