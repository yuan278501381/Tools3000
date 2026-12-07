# Tools3000 v1.6.34 Release Notes | 官方正式版发布说明

**[English](#english-release-highlights)** · **[简体中文说明](#本次重点更新与体验改进)** · **[Upgrade / 升级方式](#升级方式)**

---

## English Release Highlights

Welcome to **Tools3000 v1.6.34** (compared against **v1.6.33**). This feature release introduces a lightweight, hardware-accelerated **360° Panorama Mode** in the standalone Picasa-style Image Viewer, and expands the built-in offline **Instant Scientific Calculator** inside Instant Search:

1. **Standalone Image Viewer: Hardware-Accelerated 360° Panorama Mode** (`#120`, thanks to `@kira4094`)
   - **Zero-Bloat GPU Spherical Projection**: View 360° equirectangular panoramas, VR photos, and 2:1 HDRI skyboxes smoothly with 8x anisotropic filtering and seamless longitude seam elimination — including live 360° animated images — with zero added installer bloat and zero overhead during regular 2D image viewing.
   - **Automatic Panorama Detection & Hint**: Automatically detects 360° panoramas via XMP `GPano` metadata or standard 2:1 equirectangular proportions, displaying a subtle accent dot on the bottom toolbar globe button and a `Panorama` entry in the EXIF details card (`I`).
   - **Fluid Natural Controls & Compass HUD**:
     - Toggle 360° Panorama Mode anytime via the bottom toolbar globe button, right-click menu, or pressing **`3`**;
     - Drag freely in 360° with FOV-coupled grab tracking and smooth inertial coasting (vertical pitch safely clamped at `±85°`);
     - Scroll the mouse wheel (or press `+`/`-` / `PageUp`/`PageDown`) to adjust FOV smoothly between `20°` and `122°`;
     - Click the top-right frosted glass **Compass & FOV HUD**, double-click the canvas, or press **`0` / `1` / `R`** to smoothly re-center to the horizon; use **`Shift + Arrow Keys`** for fine directional nudging;
     - Full 16-language UI localization across tooltips, context menu, toasts, and EXIF labels.

2. **Instant Search: Expanded Scientific Calculator & Syntax Guide** (`#121`, thanks to `@One-sixth`)
   - **Complete Scientific Function Suite**: Extended the built-in offline `Alt+Space` real-time calculator with `exp(x)`, `log2(x)`, `log10(x)`, inverse trigonometric functions (`asin`, `acos`, `atan`, `atan2`), hyperbolic functions (`sinh`, `cosh`, `tanh`), `cbrt`, `trunc`, `sign`, and constant `tau`, while strictly protecting filenames and search keywords (`v2`, `log2file`, etc.) from false positives.
   - **Discoverable Calculator Syntax Guide**: Added a dedicated **Calculator** category with one-click clickable examples (`exp(2) + log2(8)`, `255 to hex`, `1024mb to gb`) in the Search Syntax Quick Guide across all 16 languages.

**Upgrade**: In-app via `Settings -> Insights & About -> About -> Check for Updates` (supports both installer and portable builds), overwrite with `Tools3000-v1.6.34-Setup.exe` / `Tools3000-v1.6.34-win-x64-portable.zip`, or run `scoop update tools3000`.

---

## 本次重点更新与体验改进

欢迎升级至 **Tools3000 v1.6.34**（以已正式发布的 **v1.6.33** 为对比基线）。本版本为独立看图器带来轻量级硬件加速 **360° 全景沉浸看图模式**，并同步完善搜索框内置实时科学计算器的函数库与语法指引：

### 1. 独立看图器新增「360° 全景沉浸模式」
- **零膨胀硬件球面渲染**（感谢 `@kira4094` 在 `#120` 提出的建议）：原生支持 360° 等距柱状全景照片、全景相机直出图与 2:1 HDRI 天空盒的实时球面环视，支持 8x 各向异性滤波与经度接缝无缝消除（同时兼容 360° 动图实时球面播放）；按需启用、退出即释放显存，普通平面看图零性能与体积损耗；
- **智能全景识别与克制提示**：自动读取图像头 `GPano` XMP 全景元数据并结合标准 2:1 等距柱状比例自动识别全景图，识别后在底栏球体按钮右上角点亮微光提示圆点，并在 `I` 键详情面板中展示「全景投影」条目；
- **丝滑自然操控与右上角微晶罗盘 HUD**：
  - 点击底栏左侧新增的 **球体图标**、右键菜单勾选「360° 全景沉浸模式」或直接按数字键 **`3`** 一键切换；
  - 鼠标左键抓拖自由 360° 环视（灵敏度随当前视场角自适应跟手，松手带自然惯性滑行，上下俯仰角钳制在 `±85°` 防万向节翻转）；
  - 滚轮或 `+`/`-`、`PageUp`/`PageDown` 平滑调节视场角 FOV（`20° ~ 122°`），屏幕中央实时浮现当前 FOV 胶囊；
  - 右上角实时呈现微晶玻璃 **罗盘航向与视场角胶囊**（自动避开浮层关闭徽章），单击罗盘、双击画面或按 **`0` / `1` / `R`** 均可沿最短路径一键平滑回正水平中心，支持 **`Shift + 方向键`** 精细微调视角；
  - 切换相邻图片时，若同为全景图自动保持全景模式并重置正前视角，切回普通照片自动退回平面看图，完整覆盖 16 语种界面提示。

### 2. 快速搜索内置实时科学计算器补全与语法帮助增强
- **补全科学计算函数库**（感谢 `@One-sixth` 在 `#121` 提出的建议）：在 `Alt+Space` 搜索框已内置的离线实时计算器（结果置顶、回车一键复制）中，新增补齐 `exp(x)`、`log2(x)`、`log10(x)`、反三角函数（`asin`/`acos`/`atan`/`atan2`）、双曲函数（`sinh`/`cosh`/`tanh`）、`cbrt`、`trunc`、`sign` 与常数 `tau`，同时严格保护普通文件名与检索词（如 `v2`、`log2file` 等）零误判；
- **新增「计算与换算」语法帮助分类**：在搜索语法快速指引面板中新增独立的「计算与换算」分类及一键填入示例（`exp(2) + log2(8)`、`255 to hex`、`1024mb to gb`），覆盖全部 16 种界面语言，让内置离线计算、进制转换与单位换算功能一眼可发现。

---

## 升级方式

- **应用内一键升级（安装版与绿色便携版均支持）**：打开 `设置 -> 洞察与关于 -> 关于 -> 检查更新`（或点击系统托盘更新提示条）一键下载并自动完成原地升级，完整保留全部配置、自定义快捷键、剪贴板历史、工作区快照与离线模型；
- **标准安装版手动覆盖**：下载下方 `Tools3000-v1.6.34-Setup.exe` 直接运行覆盖安装；
- **绿色便携版手动覆盖**：下载 `Tools3000-v1.6.34-win-x64-portable.zip` 解压覆盖程序目录（保留 `data/` 目录配置与数据）；
- **Scoop 用户**：在终端执行 `scoop update tools3000`。
---

### 文件完整性校验与安全查验 (SHA-256 / VirusTotal)

| 发布文件 | SHA-256 | 安全检测 |
| :--- | :--- | :--- |
| `Tools3000-v1.6.34-Setup.exe` | `7553efe8bcae7f1c0acb2bb945ed33d5b2ef7fd4a1b7bb043ae3f0c27c854e5a` | [VirusTotal 查验](https://www.virustotal.com/gui/file/7553efe8bcae7f1c0acb2bb945ed33d5b2ef7fd4a1b7bb043ae3f0c27c854e5a) |
| `Tools3000-v1.6.34-win-x64-portable.zip` | `96f3644a60d45a05ca37e8a1a72e8b35f3cc644b0742d171b86a5d870b4bcb23` | [VirusTotal 查验](https://www.virustotal.com/gui/file/96f3644a60d45a05ca37e8a1a72e8b35f3cc644b0742d171b86a5d870b4bcb23) |

下载后可在 PowerShell 中快速核对本地文件哈希：

```powershell
Get-FileHash .\Tools3000-v1.6.34-Setup.exe -Algorithm SHA256
```

> 如遇 Windows Defender SmartScreen 未知发布者提示，核对上述 SHA-256 与 VirusTotal 无误后点击「更多信息 -> 仍要运行」即可；安装包与便携包内均随附 SBOM.spdx.json 软件物料清单。
