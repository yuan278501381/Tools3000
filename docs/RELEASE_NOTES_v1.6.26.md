# Tools3000 v1.6.26 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.26** (compared against **v1.6.25**). This release fixes the default shortcut mismatch for in-search QuickLook preview and introduces a unified contextual shortcut priority architecture so in-feature shortcuts never collide with or get hijacked by global hotkeys:

1. **Restored `Alt+Space` Default for In-Search QuickLook Preview (Zero Conflict with `F3` Pin Paste)**
   - **Correct Default Binding**: Restored the default shortcut for `Settings -> Shortcuts -> In-Feature Contextual Shortcuts -> In-Search Window -> QuickLook Result Preview` from `F3` back to `Alt+Space`. Outside the search window, `Alt+Space` opens Search as usual; while the search window is focused, `Alt+Space` previews the selected result (press again or `Esc` to close), keeping global `F3` Pin Paste completely free of conflicts.
   - **Independent of Explorer Space-Preview Toggle**: In-search QuickLook preview now works reliably even when Explorer/Desktop Space preview is disabled (for example, when using a third-party QuickLook app).
   - **Clean Unbind & Rebind Release**: Removed hardcoded `Alt+Space` fallback handling so rebinding or clearing the in-search preview shortcut immediately returns `Alt+Space` to toggling/minimizing the search window.

2. **Unified Contextual Shortcut Priority Across Search, QuickLook, Screenshot & Scrolling Capture**
   - **Search & QuickLook Context Arbitration**: Whether using the default `Alt+Space` or customizing the in-search preview shortcut to any key that overlaps with a global hotkey (such as `F3` or `Alt+X`), the active search/preview context always takes priority with built-in key-repeat protection and `Alt` menu-bar suppression. When a QuickLook window is pinned and you switch to another app, global hotkeys pass through normally.
   - **Hijack-Free Screenshot & Scrolling Capture Shortcuts**: While the screenshot selection, annotation, or long-screenshot studio overlay is active, non-recording global hotkeys yield automatically so in-capture shortcuts (Pin, OCR, Translate, Scrolling Capture) work reliably even if customized to overlap with global bindings like `F3`, `Ctrl+Shift+O`, or `Alt+X` — while keeping active recording controls (`Record Pause`, `Record Snapshot`, `Mute`) fully responsive. Scrolling capture transient hotkeys also take top priority over same-key global bindings.

3. **WYSIWYG `Pin (F3)` Shortcut in Clipboard History**
   - When the Clipboard History floating panel is open and an image entry is highlighted, pressing your live `Pin Paste` shortcut (default `F3`) now pins that exact highlighted history image directly to the screen instead of pasting an older system clipboard item. Selecting text entries or closing the panel seamlessly falls back to standard clipboard/history pinning.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.26-Setup.exe` / `Tools3000-v1.6.26-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.26**（以已正式发布的 **v1.6.25** 为对比基线）。本版本修正了「搜索窗口内快速预览选中结果」默认快捷键误设为 `F3` 与全局贴图撞车的问题，并全面升级了全功能「上下文快捷键优先仲裁」体系，确保功能内快捷键始终所见即所得、不被全局热键劫持：

### 1. 搜索窗口内「快速预览选中结果」默认键恢复为 `Alt+Space`，彻底告别与全局 `F3` 贴图撞车
- **恢复正确默认键位**：将 `设置 -> 快捷键一览 -> 功能内快捷键 -> 搜索窗口内 -> 快速预览选中结果` 的初始默认值由误配的 `F3` 恢复为 **`Alt+Space`**。在搜索窗口外按 `Alt+Space` 照常呼出搜索，搜索窗口获焦时按 `Alt+Space` 直接快速预览当前选中文件（再按一次或按 `Esc` 关闭预览），与全局「剪贴板贴图 (`F3`)」彻底互不干扰；
- **独立于资源管理器空格预览开关**：即便您在功能模块中关闭了「资源管理器/桌面空格快速预览」（例如搭配第三方 QuickLook 软件使用），搜索窗口内的快速预览快捷键也始终正常生效；
- **改绑/清空即时归还键位**：移除前端硬编码的 `Alt+Space` 残留拦截，当您将搜索预览键改为其他组合或清空解绑后，在搜索窗内按 `Alt+Space` 会立即交还给全局搜索热键收起窗口。

### 2. 全功能「上下文快捷键优先仲裁」，彻底消除全局热键截胡
- **搜索窗口与 QuickLook 预览优先**：无论保持默认 `Alt+Space`，还是自定义为 `F3`、`Alt+X` 等与全局热键相同的按键，在搜索窗前台或预览窗口活跃期间均由当前功能上下文最高优先响应，内置长按连击防重与 `Alt` 菜单栏防误触；若 QuickLook 已置顶且您已切换至其他软件办公，按键会自动放行给全局热键；
- **截图界面与长截图零劫持**：进入截图框选、贴图二次标注或长截图精修界面时，系统自动为截图内动作快捷键（贴图置顶、提取文字 OCR、原位翻译、开始长截图等）让位，即使自定义为与全局热键重合的 `F3`、`Ctrl+Shift+O`、`Alt+X` 也 100% 精准直达截图界面，同时完整保留录屏进行中的暂停、抓拍与静音控制键；长截图运行期瞬态热键同样拥有最高优先级。

### 3. 剪贴板历史面板 `贴图 (F3)` 快捷键所见即所得
- 打开剪贴板历史并高亮选中任意一条历史图片时，直接按下按钮上标注的贴图快捷键（默认 `F3`，实时跟随您的自定义键位）即可一键将当前选中的历史图片直接贴图置顶到屏幕，不再误贴系统旧剪贴板内容；选中文本条目或关闭剪贴板面板时照常执行常规贴图。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.26-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.26-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.26-Setup.exe` | `73158a1c9b26c30b7f0b8606b96425b153222edb27b356817e94d2c484019ca0` | [VirusTotal 查验](https://www.virustotal.com/gui/file/73158a1c9b26c30b7f0b8606b96425b153222edb27b356817e94d2c484019ca0) |
| `Tools3000-v1.6.26-win-x64-portable.zip` | `f0ed17287aaa7e110f2c2d33748571135df99ed4f7f4f9a7e1d844e164ac9d21` | [VirusTotal 查验](https://www.virustotal.com/gui/file/f0ed17287aaa7e110f2c2d33748571135df99ed4f7f4f9a7e1d844e164ac9d21) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.26-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
