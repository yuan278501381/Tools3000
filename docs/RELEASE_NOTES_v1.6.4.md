# Tools3000 v1.6.4 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.4** (compared against **v1.6.3**). This major feature and performance release delivers **Screenshot Markup Studio 2.0**, an **Ultra-Fast Smart Eraser**, a **Multilingual Anti-Confusion Text Pin Redesign**, **Hardware-Adaptive Memory & GPU Resource Governance**, and **Periodic / Wake-from-Sleep Update Checks**:

1. **Screenshot Markup 2.0: Redesigned Toolbar, Pro Drawing Engines & Full Preference Persistence**
   - **Lossless Free Rotation for Every Markup Element**: Rotate rectangles, ellipses, arrows, lines, text boxes, highlights, mosaics, blurs, watermarks, spotlights, and smart erasers smoothly to any angle with crisp visual handles.
   - **Independent Equal Stroke & Fill Channels**: Replaced the old fill checkbox and duplicate stroke-width buttons on rectangles and ellipses with clean side-by-side **Border Color** and **Fill Color** channels, a single unified stroke width, and a one-click **No Color / Turn Off** swatch at the left of the palette (with automatic safeguard so shapes never turn invisible).
   - **Modern Curves, Clean Arrows & Crisp Dashes**: Added two modern curved arrow styles (**Sweep-Fade Arc Arrow** with intuitive mid-arc bending and **S-Curve Ribbon Arrow** with dual control handles) alongside phase-locked dashed, dotted, dash-dot, and wavy line styles. Removed redundant arrow toggles from the Line tool, auto-hid inapplicable controls for ribbon arrows, and kept arrow drop shadows and outer outlines **off by default** (tucked cleanly into the new Arrow Appearance panel).
   - **Upgraded Text & Curved Text Annotations**: Added **Curved Text** right inside the text toolbar, a live-preview font picker with curated favorites, 6 one-click style presets (including sticky-note and curved presets), four clearly differentiated color channels (Text Color, Outline with 1-4 px width control, Outer Box / Curve Baseline, and Background Fill), and full hover tooltips even while actively typing inside a text box.
   - **5 Isolated Tool Families & Persistent Preferences**: Colors, alpha opacity, stroke widths, arrow/text styles, and presets are now saved across sessions and isolated across 5 tool families (Shapes/Lines, Highlighter, Privacy Brushes, Text, and Magnifier), so switching between text presets, mosaic brushes, and rectangles never overwrites each other.
   - **Clearer Controls & Refreshed Vector Icons**: Spotlight now sits directly beside Rectangle/Ellipse/Line; Spotlight shape, Number badge shape, and Magnifier mode/shape all use explicit segmented buttons; and key icons (Smart Eraser, Style Sliders, Fill Bucket, Outline, Border) have been redrawn for instant legibility at any DPI.
2. **Ultra-Fast Smart Eraser (Up to 250x Faster) with Hardware-Safe AI Refinement**
   - Rebuilt the Smart Eraser pipeline so even large 4K erase regions finish in **~10-35 ms** instead of freezing for several seconds, with smooth feathered blending and 120 FPS responsiveness while dragging or resizing erase boxes.
   - When the optional local MI-GAN AI inpaint model is installed, Smart Eraser delivers an instant preview with zero UI freeze and seamlessly refines the area in the background, automatically routing safely across discrete GPUs, Windows 11 integrated GPUs, Windows 10 older iGPUs, 8 GB systems, and GPU-less virtual machines.
3. **Multilingual Anti-Confusion Text Pins (`F3`) & Effortless Drag-First Interaction**
   - Clipboard text pins now automatically adapt typography for global scripts (including CJK, Korean, Thai tone-mark padding, and Cyrillic) while rendering code/password/ID tokens in crisp slashed-zero monospace (`0` vs `O`, `1` vs `l` vs `I`) so sensitive strings are unmistakable.
   - Refreshed the card look to a clean floating white card with native Windows 11 rounded-corner shadows and Drag-First interaction: drag anywhere immediately to move, or hover for quick **Copy** / **Select Text** actions (or hold `Alt` to select text directly).
4. **Cross-Hardware Adaptive Memory Governance & 4K GPU Commit Recovery**
   - Added cold-path Direct2D/DXGI surface trimming and isolated DirectML device cleanup across screenshots, long screenshots, pins, recording, and Studio Preview, cutting steady-state private memory commit after consecutive 4K captures by up to **80%** while keeping cold-start private working set around **~2 MB**.
   - Automatically adapts pin image caches, screenshot history buffers, AI/OCR idle unload windows, idle working-set trim cadence (preventing pagefile thrashing on mechanical HDDs), and large sequential recording write buffers (`512 KB - 1 MB` on HDD vs `256 KB` on SSD) across Windows 10/11, SSD/HDD, and 8 GB to 32 GB+ systems.
5. **Periodic & Wake-from-Sleep Update Checks**
   - Tools3000 now checks gently in the background every 6 hours and shortly after waking from sleep (with a 30-minute retry backoff when offline), so long-running desktop sessions stay informed of new releases without manual checking.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.4-Setup.exe` / `Tools3000-v1.6.4-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.4**。本版本以已正式发布的 **v1.6.3** 为对比基线，带来 **截图标注 2.0 全面重构、智能消除极速双引擎、F3 剪贴板文本贴图多语种升级、跨硬件自适应内存治理与运行期自动检查更新** 五大重磅进化：

### 1. 截图标注 2.0 全面升级：更顺手、更专业、设置永不丢失
- **全量标注元素任意角度无损旋转**：矩形、椭圆、箭头、直线、文字、荧光笔、马赛克、模糊、水印、聚光灯与智能消除均支持任意角度平滑旋转与精准手柄操控；
- **矩形 / 椭圆平等双通道「边框色 + 填充色」**：废除容易混淆的填充复选框与重复粗细按钮，升级为直观的「边框色 + 填充色」平等双通道与唯一线宽，调色板最左侧新增一键「无色 / 关闭」色块（并自动防止同时关闭导致图形隐形），开启填充绝不再覆盖原有边框色；
- **现代艺术箭头、纯粹直线与自适应虚线 / 波浪线**：新增「渐隐弧箭」与「丝带曲线」两款现代展示级弯曲箭头，同步升级虚线、点线、点划线与波浪线渲染，收尾整齐无粘连；直线工具去除与箭头重复的开关，艺术曲线箭头自动隐藏无关端点控件；箭头投影与外描边默认全关并收进「外观」微面板，画面更干净清爽；
- **文字标注增强与曲线文字**：文字二级栏内置「普通 / 曲线」模式切换，支持四点三次贝塞尔曲线文字、精选置顶 + 所见即所得系统字体菜单、6 套一键风格预设（含红框白底黑字、黄底便签与曲线预设）、描边粗细调节（1~4px），且**在文本框编辑输入期间将鼠标移到工具栏任意按钮或展开菜单上均有清晰提示**；
- **5 大工具族参数独立隔离与跨次持久化**：图形线条、荧光笔、隐私画笔（马赛克/模糊/消除）、文字与放大镜 5 组工具各自记住独立的颜色与粗细，切换工具互不串色、互不串粗细，且所有标注设置（含透明度与圆角）下次截图自动无损恢复；
- **消除隐蔽入口与全新高辨识矢量图标**：聚光灯直接常驻形状二级栏左侧；聚光灯形状、序号外形与放大镜模式/外形全部升级为直观并排分段切换；重绘字色、文字描边、外框、45° 倾倒油漆桶填充、样式滑块与智能消除橡皮擦图标，高分屏与低分屏均一眼可辨。

### 2. 智能消除极速提速（最高提速 250+ 倍）与全硬件安全 AI 精修
- **告别数秒卡顿，即画即消**：重构智能消除计算管线，4K 屏幕下即使框选大面积消除区域也能在 **10~35 毫秒** 内平滑出图，拖动、缩放或旋转消除框时依然保持顺滑跟手，并叠加边缘柔和羽化过渡；
- **已装 AI 模型后台无感精修，全硬件安全适配**：若您已在设置中下载了可选本地 AI 修复模型，智能消除将先以毫秒级速度瞬时消除（零阻塞界面），同时在后台自动完成 AI 纹理级无痕替换；系统会按实际硬件自动选路（独显满血、Win11 现代核显控显存加速、Win10 老核显 / 8GB 内存 / 无显卡虚拟机自动走安全 CPU 路径，遇驱动异常自动降级，绝不黑屏或卡死）。

### 3. F3 剪贴板文本贴图多语种防混淆与随手即拖重构
- **全球多语种排版与密码斜杠零防混淆**：文本贴图自动适配中文、日文、韩文、泰文（含多层声调安全边距不裁切）、西里尔文与拉丁文排版，并自动对混排中的密码、验证码、编号等片段启用带斜杠零的等宽字体，彻底分清 `0/O` 与 `1/l/I`；
- **去输入框化极简卡片与 Drag-First 交互**：呈现更清爽的纯净白底悬浮卡片与 Windows 11 原生柔和阴影；常态下在卡片任意位置左键按下即可直接拖动，鼠标悬停右侧提供快捷「复制原文」与「选字」按钮，也可按住 `Alt` 随时精准划词复制。

### 4. 跨 Win10/Win11 · SSD/HDD · 8GB/32GB+ 硬件自适应内存治理与 4K 显存回收
- **根治 4K 截图/贴图/录屏后数百 MB 隐性显存提交滞留**：在截图、长截图、贴图、录屏与演播室退场路径全面引入冷路径图形表面与显存池回收，连续多轮 4K 截图后的进程私有提交内存实测下降最高 **80%**，闲置稳态专用工作集保持在 **~2 MB** 级轻量水平；
- **按配置智能分档，兼顾老机与高配工作站**：自动感知本机物理内存（8GB 受限 / 16GB 均衡 / 32GB+ 高配）、Windows 10/11 版本与 SSD / 机械硬盘（HDD）介质，动态调节贴图热缓存预算、历史缓存上限、离线模型闲置卸载时长与闲置整理节奏（在机械盘系统盘上主动延长回收冷却避免页面文件硬缺页卡顿）；当录屏保存路径位于机械硬盘时自动启用大块顺序写盘缓冲，显著减少磁头寻道与掉帧。

### 5. 运行期周期与休眠唤醒自动检查更新
- 长期挂机运行 Tools3000 时，后台每 6 小时及系统休眠唤醒后自动静默检查一次新版本（断网时自动 30 分钟后重试），有新版本及时贴心提醒，无需手动点开关于页检查。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.4-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.4-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。

---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.4-Setup.exe` | `aa58014d216fdc0bc734fa4e09fe4c2075bdc65c43335701409ecf05ccd84af2` | [VirusTotal 查验](https://www.virustotal.com/gui/file/aa58014d216fdc0bc734fa4e09fe4c2075bdc65c43335701409ecf05ccd84af2) |
| `Tools3000-v1.6.4-win-x64-portable.zip` | `06efa2405e472e0e5ab62dcc943652497ecccf8cfce8125411cc9fea8eb51866` | [VirusTotal 查验](https://www.virustotal.com/gui/file/06efa2405e472e0e5ab62dcc943652497ecccf8cfce8125411cc9fea8eb51866) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.4-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
