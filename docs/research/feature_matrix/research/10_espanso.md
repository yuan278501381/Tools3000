# Espanso (2.4.x) 竞品功能与生态实证调研档案

| 维度 | 实证信息 |
| :--- | :--- |
| **软件名称** | Espanso |
| **调研基线版本** | v2.4.x（含 v2.3.0 时区扩展及 v2.4.0 / v2.4.1 最新更新） |
| **开源协议** | GNU General Public License v3.0 (GPL-3.0) |
| **商业模式与定价** | 100% 免费开源（无付费订阅、无账号体系、无功能限制，对比商业竞品 TextExpander 的年费订阅模式形成强替代） |
| **技术栈与平台** | Rust 原生内核；跨平台支持 Windows、macOS、Linux（X11 与 Wayland/wlroots） |
| **官网、文档与仓库** | 官网：https://espanso.org/ ；文档：https://espanso.org/docs/ ；仓库：https://github.com/espanso/espanso ；扩展中心：https://hub.espanso.org/ |

---

## 一、 免费与付费边界

Espanso 是彻底的隐私优先自由开源软件：
- **核心引擎与全部高级特性 100% 免费**：包含 YAML 匹配、正则表达式触发、交互式 Form 表单弹窗、Shell/外部脚本动态扩展、App-specific 应用隔离、Search Bar 模糊检索、图片/HTML/Markdown 富文本插入以及 Espanso Hub 社区扩展包管理，全程零费用、零云端强制登录、零遥测。

---

## 二、 完整功能列表（Espanso 2.4.x）

### 1. 文件驱动的纯文本 YAML 配置体系
- **模块化文件组织**：所有全局配置（`config/`）与短语规则（`match/`）均以人类可读的 YAML 文件存储，天然支持多文件拆分与 `imports` 引入，极客可直接接入 Git / OneDrive / Dropbox / 坚果云实现跨平台版本控制与同步。
- **严苛解析与热重载**：修改保存 YAML 后自动热重载生效（v2.4.x 要求严格缩进规范，v2.4.1 修复了含特殊字符如方括号的未加引号触发词解析回归）。

### 2. 丰富的触发词匹配机制（Matches）
- **基础与多触发词**：支持单一 `trigger` 或 `triggers` 列表（多个别名映射到同一输出）。
- **词边界控制**：支持 `word: true`（仅在独立单词边界触发，亦可细粒度控制 `left_word` / `right_word`），防止在普通长单词中间误触发。
- **大小写自适应传播（`propagate_case: true`）**：根据用户键入触发词的大小写形态自动调整替换结果的大小写（如 `alh` -> `although`，`Alh` -> `Although`，`ALH` -> `ALTHOUGH`）。
- **正则表达式触发（`regex`）**：允许通过完整正则表达式匹配动态输入模式，并在展开模板或脚本变量中直接引用正则捕获组（例如动态匹配工单号或日期数字并自动格式化为链接）。
- **光标定位（`$|$`）**：在展开后的多行代码或模板中自动将输入光标左移定位至指定插槽。
- **回退撤销与注入后端控制**：支持自动选择或强制指定注入模式（`Clipboard` 剪贴板粘贴 vs `Inject` 模拟击键），展开后自动还原原剪贴板内容，并支持立即退格撤销展开（Backspace Undo）。

### 3. 强大的动态变量与扩展系统（Extensions）
Espanso 不仅能做静态文本替换，其内置与可扩展变量体系涵盖：
- **`date` 扩展**：支持自定义格式化字符串、相对时间偏移（`offset`）以及 **IANA 时区参数 `tz:`**（v2.3.0 新增，如 `UTC`、`America/New_York`、`Asia/Shanghai`）。
- **`clipboard` 扩展**：直接读取当前系统剪贴板内容嵌入模板（如将剪贴板链接包装为 Markdown 语法）。
- **`echo` 与 `random` 扩展**：静态回显或从候选池中随机抽取内容（适合多样化问候语、测试数据生成）。
- **`choice` 选择弹窗扩展**：触发后弹出轻量下拉列表供用户快速择一插入（选项可静态写死，也可由 Shell 脚本动态生成）。
- **`form` 交互式表单弹窗**：使用 `[[field_name]]` 语法定义多字段 GUI 弹窗，支持单行文本框、多行文本框、下拉菜单与单选列表，填写完后按模板拼装成标准话术、邮件、工单或代码骨架。
- **`shell` 与 `script` 动态脚本执行**：
  - `type: shell`：直接执行系统命令（PowerShell / Cmd / Bash / WSL 等）并将 stdout 实时注入当前光标处（支持 `trim` 去首尾空白与管道处理）。
  - `type: script`：调用本地 Python / Node.js / Ruby 等脚本处理复杂逻辑或请求 API 返回实时数据。
- **全局变量（`global_vars`）与依赖链**：允许多个规则共享同一组全局动态变量，且一个变量的输出可作为下一个变量的输入参数。

### 4. 富文本与媒体插入
- **HTML / Markdown 富文本展开**：支持直接以富文本格式（`html` / `markdown` 字段）注入带加粗、超链接、标题与列表的内容，适配邮件客户端、Word、Notion 与飞书/Slack。
- **图片插入（`image_path`）**：支持直接通过触发词向聊天窗或文档插入指定本地图片。

### 5. 应用专属配置（App-Specific Configurations）
- 支持通过 `filter_exec`（进程路径/名）、`filter_title`（窗口标题正则）、`filter_class`（窗口类名）与 `filter_os`（操作系统）精确限定规则生效范围。
- 可实现：
  - 不同软件加载完全不同的短语集（如 VS Code 用代码片段、浏览器/客服系统用回复话术）。
  - 在密码管理器、终端或特定软件中彻底禁用 Espanso（`enable: false`）或切换专属注入后端与延迟参数。
- v2.4.0 新增对 Linux Wayland `wlroots` 合成器（Sway / Hyprland / labwc / Wayfire）的应用窗口检测支持。

### 6. 搜索栏（Search Bar）与 Espanso Hub 扩展包生态
- **全局 Search Bar**：默认按 `Alt + Space`（macOS 为 `Option + Space`）呼出模糊搜索面板，忘记触发词时可通过规则的 `label` 与 `search_terms` 快速检索并回车插入。
- **Espanso Hub 与 CLI 包管理器**：内置命令行包管理器（`espanso install <package_name>`），可从官方社区仓库 [Espanso Hub](https://hub.espanso.org/) 一键安装数以百计的社区包（如全套 Emoji、数学/希腊符号、常见拼写纠错、编程语法片段、Markdown 表格等）。

---

## 三、 社区与用户群最依赖的核心杀手级功能

综合 Reddit (`r/espanso`, `r/productivity`)、Hacker News、V2EX、Linux.do 与小众软件反馈，用户将 Espanso 视为“最强开源文本扩展器”的杀手级能力集中在：
1. **Form 表单弹窗 + Shell/Python 动态脚本**：把静态短语进化为“微型本地工作流”——客服、运营、财务和程序员输入一个短触发词，弹出填表框或自动拉取剪贴板/本机 IP/Git 分支/当前时间戳，一键生成规范工单或回复。
2. **YAML 纯文本 + Git 跨平台同步**：对开发者而言，所有短语就是几份可读 YAML，Windows / macOS / Linux 三端共用一套仓库，完全脱离商业软件的云端绑定和订阅费。
3. **正则表达式触发 + 大小写传播（`propagate_case`）**：英语写作者用它做自动纠错和自然大小写缩写展开，极客用正则捕获动态参数自动拼装 Jira/GitHub 链接。
4. **App-Specific 上下文隔离 + Search Bar**：既能避免不同软件间的触发词打架，又能通过 Search Bar 兜底“短语太多记不住触发词”的普遍难题。
5. **富文本（Markdown/HTML）与图片展开**：在日常沟通与邮件场景下直接展开带超链接和排版的富文本，而非冰冷的纯文本。

---

## 四、 社区高频痛点与已知局限

1. **中文输入法（IME）兼容性是国内社区头号痛点**：在 V2EX 与 Linux.do 讨论中，配合搜狗、微信输入法、RIME 等中文 IME 时，Espanso 的键盘拦截与退格替换机制极易在拼音组词上屏阶段冲突，导致拼音残留、漏删字符、字母错序，中文用户往往被迫放弃纯字母触发词，且难以像全角/半角同键位标点那样平滑兼容中文标点模式。
2. **缺乏官方原生可视化 GUI 编辑器**：纯 YAML 手写配置对非技术用户门槛极高，少一个空格或混入 Tab 即导致整个配置解析失败；社区第三方 GUI（如 *EspansoEdit*）体验碎片化且功能滞后。
3. **Windows 粘贴注入延迟与剪贴板时序偶发抖动**：在 Electron 应用、远程桌面或重负载窗口中偶发退格未删干净或原剪贴板恢复过早导致贴出旧内容，常需手工微调 `paste_shortcut_event_delay` 等底层 YAML 参数。
4. **Linux Wayland 权限配置繁琐**：尽管 v2.4.x 显著改善了 Wayland 支持，但在部分发行版上仍需手动处理输入设备组权限与打包依赖。

---

## 五、 权威参考来源

- Espanso 官方网站：https://espanso.org/
- Espanso 官方文档（Matches / Regex / Forms / Extensions / App-specific / Search Bar）：https://espanso.org/docs/
- Espanso 官方 GitHub 主仓库与 Releases (v2.3 / v2.4.x)：https://github.com/espanso/espanso/releases
- Espanso Hub 官方社区扩展包市场：https://hub.espanso.org/
- 社区讨论来源：Reddit (`r/espanso`)、V2EX (`v2ex.com`)、Linux.do (`linux.do`)、小众软件 (`appinn.com`)
