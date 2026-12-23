# Tools3000 v1.7.18 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.7.18** (compared against **v1.7.17**). This release hardens desktop stability with **Out-of-Process High-Risk Shell & COM Isolation**, introduces **Crash Auto-Recovery for Desktop Pins & Recording Studio Projects**, unifies **One-Shot Release Across All Region Actions**, and launches **Interactive Modifier + Mouse Drag Workflow Triggers** (including `Alt + Left-Drag` with live Window Manager conflict arbitration):

1. **Out-of-Process Shell & COM Isolation (Zero-Idle Crash Containment)**
   - **Short-Lived Isolated Shell Workers**: High-risk Windows Shell & COM operations—including third-party Explorer context menus (`IContextMenu`), file property sheets, shell file/program launch fallbacks, and shell thumbnail extraction—now run inside on-demand, short-lived isolated worker processes (`0 MB` idle memory) instead of inside the main `Tools3000.exe` process.
   - **No More Cascade Freezes or Crashes**: If a buggy third-party shell extension or codec handler hangs or crashes, your open pinned screenshots, active Recording Studio session, clipboard history, and global hotkeys stay 100% unaffected.

2. **Automatic Crash Recovery for Desktop Pins & Recording Studio**
   - **Desktop Pin Hot-Checkpoint Recovery**: Even when *Restore pinned images on startup* is turned off, Tools3000 now continuously maintains a lightweight `600ms`-debounced hot recovery checkpoint while pins are open. A clean exit wipes it automatically; after an unexpected crash or power loss, your open pins (including notes, markups, and positions) are automatically restored on the next launch.
   - **Recording Studio Lossless Project Auto-Save**: Recording Studio now automatically saves a lightweight project snapshot (`500ms` debounce, referencing your raw recording with zero video duplication) on every trim, speed change, zoom segment, annotation, subtitle, watermark, backdrop, or export tweak. Closing intentionally via Export, Keep Raw, or Discard cleans up the checkpoint; after an unexpected shutdown, your unfinished Studio edits reopen automatically on next startup.

3. **Unified One-Shot Release for All Region Actions**
   - **Zero Toolbar Pause on Direct Region Actions**: Preset region workflows (*Region OCR & Copy*, *Region OCR & Translate*), the **Try Capture** button in Settings, standalone Region OCR, and standalone Region Translate now share the same one-shot release behavior as custom region workflows—releasing your mouse (or clicking a detected window) delivers the OCR text or translation immediately without stopping on the capture toolbar or overwriting your clipboard with a raw screenshot.
   - **Instant Fine-Tune Escape Hatch**: Hold `Alt` while releasing the mouse button whenever you want to pause on the toolbar to adjust bounds or annotate first. Regular `F1` screenshot mode remains unchanged.

4. **Interactive Modifier + Mouse Drag Workflow Triggers (`Alt + Left-Drag`, Middle-Drag & More)**
   - **Full Orthogonal Trigger Grammar**: Region workflows now support any safe modifier + mouse button combination (`Alt + Left`, `Ctrl + Left`, `Shift + Left`, `Ctrl + Alt + Left`, `Alt + Right`, `Middle`, `Alt + Middle`, `Side X1`, `Side X2`, etc.). Left/right buttons enforce at least one modifier key to protect normal clicking and context menus, while a `12 DIP` tap deadzone transparently passes short clicks (such as VS Code multi-cursor or browser `Alt + Click`) straight through to the underlying app.
   - **Card-Level Live Recorder for Both Presets & Custom Workflows**: Every region-capture workflow card (including built-in presets, without needing to duplicate first) now includes a direct **Set Drag** slot next to **Set Key**—simply click it, hold your modifier (e.g. `Alt`), and click the mouse button to bind, plus quick-pick presets and per-workflow app exclusions (`appBlacklist`).
   - **Smart Window Manager Conflict Arbitration**: When a drag trigger collides with *Window Manager -> Alt-Drag Move/Resize*, Tools3000 displays an inline conflict notice with one-click resolution options (switch Window Alt-Drag to `Ctrl + Alt`, disable Window Alt-Drag, or switch the workflow to a non-conflicting combo).

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates`, overwrite with `Tools3000-v1.7.18-Setup.exe` / `Tools3000-v1.7.18-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.7.18**（以已正式发布的 **v1.7.17** 为对比基线）。本次版本聚焦「防崩溃连坐与零数据丢失」及「框选动作流极致顺手体验」，全面上线 **外部短命高危 Shell/COM 隔离进程**、**桌面贴图与录屏演播室崩溃自动恢复**、**全部专项框选松手一步直达**，以及 **卡片级交互式 `Alt + 左键框选` 触发录制与智能冲突仲裁**：

### 1. 外部短命高危 Shell / COM 进程隔离（杜绝三方插件卡死连坐，闲置 0 MB 占用）
- **高危外壳操作全面移出主进程**：系统右键菜单（`IContextMenu`）、文件属性弹窗、Shell 兜底启动与外壳缩略图提取，现按需在独立的短命隔离进程中执行，用完立即退出并由系统 100% 回收内存与三方 DLL，闲置期间 **0 MB 额外常驻内存**。
- **彻底防连坐**：即便遇到异常的第三方右键菜单扩展或损坏的缩略图解码器导致卡顿/崩溃，你在桌面上贴着的多张贴图、正在剪辑的录屏演播室、历史剪贴板与全局热键均不会受到任何波及。

### 2. 桌面贴图与录屏演播室「热检查点」崩溃自动恢复
- **桌面贴图 600ms 崩溃热保护**：即使关闭了「开机恢复上次贴图」，只要屏幕上存在打开的贴图，后台也会以 `600ms` 轻量防抖持续维护独立的崩溃恢复检查点；正常退出时自动清空不留残影，一旦遇到意外闪退或异常断电，下次启动会自动将所有贴图（含位置、备注与标注）原样恢复并给出温和提示。
- **录屏演播室 500ms 无损工程自动存档**：在演播室中进行视频拆分、变速、自动运镜、标注、字幕、水印、背景与导出参数调整时，每 `500ms` 自动原子保存轻量工程描述文件（仅关联原片路径，不复制大视频文件）；主动点「导出 / 保留原片 / 不保存退出」会自动清理存档，意外崩溃后下次启动自动拉回未完成的剪辑现场。

### 3. 全部专项框选动作统一「松手一步直达」（不再卡截图工具栏）
- **全场景行为一致、零停顿交付**：无论是预设动作流「框选一步识字并复制」「框选一步原位译图」、设置页点击「框选体验」，还是独立截图识字 / 截图翻译热键，现与自定义框选动作流统一走单意图直达通道——**鼠标拉框松手（或单击吸附窗口）即直接输出 OCR 文字或双语译文**，不再停留在截图工具栏等待二次确认，也不会用原始截图覆盖剪贴板。
- **统一微调逃生舱**：若某次临时想先微调选区或加标注，**松手时按住 `Alt` 键**即可停留在工具栏精修；普通 `F1` 截图模式保持原样不变。

### 4. 动作流卡片级「设拖框」交互录制，原生支持 `Alt + 左键框选` 与智能冲突化解
- **全面开放正交「修饰键 + 鼠标键」透明直框**：现原生支持 `Alt + 左键`、`Ctrl + 左键`、`Shift + 左键`、`Ctrl + Alt + 左键`、`Alt + 右键`、`鼠标中键`、`侧键 X1 / X2` 等全部安全组合（左/右键硬性要求配合至少 1 个修饰键防止劫持日常点击），拖拽出极简半透明框选线不闪暗幕、松手即出结果；内置 `12px` 轻点死区（`Alt + 左键轻点` 原样透传给 VS Code 多光标或浏览器下载链接）并自动抑制松开 `Alt` 误触发顶部菜单栏。
- **预设与自定义卡片一键实时录制**：在所有「框选屏幕触发」动作流卡片操作区（**包含内置预设，无需先复制改写**），紧邻「设热键」新增同风格「设拖框」录制槽——点击后直接按住 `Alt` 再点一下鼠标左键即可录入 `Alt + 左键框选`，同时支持常用组合快选与排除应用进程名单。
- **联动「窗口管理 · Alt 任意拖拽」智能冲突仲裁**：若录制的组合与已启用的「窗口管理 · Alt 拖移/缩放窗口」冲突，卡片下方会实时给出柔和提醒，并提供一键「拖窗改用 Ctrl+Alt（两者并存）」「停用窗口 Alt 拖拽」或「改用无冲突组合」。

---

## 升级方式

- **应用内一键升级（`v1.7.17` 及以上用户推荐）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`，一键完成升级；
- **标准安装版手动覆盖**：下载 `Tools3000-v1.7.18-Setup.exe` 直接覆盖安装（100% 保留全部配置、热键、手势、剪贴板历史、待办与离线模型）；
- **绿色便携版**：下载 `Tools3000-v1.7.18-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录即可）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
