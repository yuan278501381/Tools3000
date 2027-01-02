---
trigger: always_on
---

# Tools3000 智能体核心工程规范 (Core Engineering Standards)

> **定位与基准**：Tools3000 是基于 **100% 纯 Rust 2024（GPUI 0.3 + Direct2D/DComp）** 的 Windows 轻量桌面效率套件（50 个 Workspace Crate · 7 个原生可执行产物 · 17 重静态门禁）。工程活记忆位于 `.agents/PROJECT_MEMORY.md`（历史归档位于 `.agents/archive/`）。仅在特定场景需要的厚重流程已拆为按需工作区 Skills（`.agents/skills/`），避免常驻上下文膨胀与截断。

---

## 1. 产品品质与视觉红线
1. **世界级桌面体验**：兼顾极客效率与日常易用度，全面支持 100%~200%+ 混合多屏 High-DPI、深浅主题自适应、全局动态主题色、Windows `TextScaleFactor` 与高对比度 WCAG AAA 降级。
2. **零 Emoji 与纯矢量红线**：严禁在 UI 徽章、提示、文档、终端日志或提交信息中使用原生 Unicode Emoji；图标统一采用 Lucide 矢量 SVG + 微晶玻璃胶囊质感。

---

## 2. 纯 Rust 2024 原生系统工程铁律
1. **底座纯净与 6 路零图形泄漏**：`t3k-app` 主宿主（`Tools3000.exe`）通过 `client` 特性消费 `t3k-overlays` 及 5 个 `t3k-capture-*` crate，在 `Cargo.lock` 传递闭包中严禁引入 `t3k-graphics`、`tiny-skia`、`rustfft`、`fast_image_resize`、`gif`、`onnxruntime`、`opencv`、`slint` 或 D2D/D3D11/DXGI 依赖；底层底座 crate（`t3k-isolation`、`t3k-extension-sdk`、`t3k-logging`、`t3k-system`、`t3k-color`、`t3k-i18n`、`t3k-config`、`t3k-protocol`、`t3k-screen-selector`、`t3k-window-manager`）严禁反向依赖上层业务或宿主 crate。
2. **避开 Windows 宏与键位常量冲突**：自定义快捷键修饰符掩码必须加自定义前缀（如 `MOUSE_MOD_`、`APP_MOD_`），避免与系统 Win32 `MOD_*` 常量混淆。
3. **物理内存修剪 (`trim_working_set`)**：严守「冷路径退场修剪，热路径绝不修剪」。仅在重型任务结束、重型组件彻底销毁（GPUI 窗口销毁 / 息屏 SwapChain 释放 / 模块停用）或闲置超时调用；严禁在 1000Hz 键鼠钩子（`crates/t3k-hooks`）、打字流、手势追踪或 60FPS 渲染循环中调用（受 `check-trim-workingset.mjs` 守护）。
4. **冷启动零违规预载**：严守 Win32 重型 DLL（如 `crypt32.dll`、D3D/D2D/DirectML 等）按需 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` 延迟加载，确保 `Tools3000.exe --probe-startup` 0 违规预载。
5. **键盘管线防抢焦**：所有顶层宿主窗须拦截 `SC_KEYMENU`、`SC_CONTEXTHELP`、`WM_HELP`；GPUI 快捷键与动作流录制控件进入录制态时须经 `hotkey.setPaused(true)` 静默全局热键，防误触。
6. **浮层避让专注助手**：局部瞬态特效（波纹/轨迹/手势）须按活跃元素计算局部最小包围盒，严禁建虚拟全屏窗；全屏暗角（Spotlight）物理尺寸缩减 1px（`vw - 1, vh - 1`）打破全屏独占判定。
7. **无边框通用圆角双保险与防闪烁**：所有无边框窗几何变更统一走 `t3k_graphics::corner_radius` / `win32_shell::chrome`：
   - 带 `WS_CAPTION` 的标准无边框应用窗在 Win11 DWM 启用且 `DWMWCP_ROUND` 成功时仅走硬件圆角并清旧 RGN，**严禁叠加 `SetWindowRgn`**；
   - `WM_NCPAINT` 仅在非 DWM / Win10 RGN 降级态截断返回 `0`，DWM 开启态严禁无条件截断；`WM_NCCALCSIZE` 恒返回 `0`；
   - 无 `WS_CAPTION` 的 `WS_POPUP` 浮层保留 `DWMWCP_ROUND` + `SetWindowRgn` 双保险（`SetWindowRgn` 失败须释放 `HRGN`）；
   - GPUI 实底材质（纯净瓷纸 / 护眼暖纸）须启用 `WindowBackgroundAppearance::Opaque`（防透穿并解锁 3x ClearType），五档材质与色彩热切须保持零闪烁。
8. **FFmpeg `sws_scale` 内存安全红线**：`crates/t3k-capture-record` 中任何 `sws_scale` 严禁裸喂未对齐像素缓冲，必须一律经 `AlignedSwsBuffer`（64B 对齐 + 128B 安全垫）。
9. **跨架构与可观测性**：原生代码须同时兼容 **x64** 与 **ARM64**（架构专有指令须有 `#[cfg(target_arch = "aarch64")]` / `#[cfg(target_arch = "x86_64")]` 保护，且跨架构 CI 须覆盖 `--no-default-features --features prod-namespace`）；统一使用 `t3k-logging` 日志宏与 `TraceID` 透传；所有用户/日志中文映射须通过 `node scripts/gates/check-logger.mjs`。

---

## 3. GPUI 纯原生界面、排版与 16 语种门禁
1. **表单原语单一封装**：GPUI 视图代码严禁绕过 `ui_primitives` 裸写 `Input::new(` / `Textarea::new(` / `Button::new(`（受 `typography.rs` 静态单测永久守护）。
2. **零系统字体污染与 96 DPI 清晰度底线**：严禁向 `C:\Windows\Fonts` 写字体或改系统注册表；沿用单字重思源黑体（`noto-sans-sc-500.woff2`）与系统字体栈；等效缩放 `<= 105%` 时优先 TrueType Hinting 系统字体（`Microsoft YaHei UI` / `Microsoft JhengHei UI`）保 96 DPI 锐度；界面所有文本字号 `>= 11.8px`、字重 `>= 500`、行高 `>= 1.4`。
3. **统一主题令牌与 Medium-IL 拖放契约**：色彩与表面材质统一收口至 `t3k-color`、`design_tokens` 与 GPUI `theme_bridge.rs`（严禁在视图中硬编码散落明暗色值，必须兼顾浅/深主题与高对比度 WCAG AAA）；`Tools3000_GpuiHost.exe` 须保持 Medium-IL 运行以保障原生 OLE 拖放；所有惰性缓存输入框须经 `sync_cached_input_placeholder` 防热切语言占位符滞留。
4. **16 语种同构矩阵**：全仓 16 语种词典（`i18n/locales/*.json` 与 `resources/locales/native/*.json`，统一由 `t3k-i18n` 底座驱动）必须通过 `scripts/gates/check-i18n.mjs` 与 `scripts/gates/check-native-i18n.mjs`：双向键对齐、0 非法汉字/Emoji 污染、占位符 1:1 对齐、GPUI 热切语言占位符同步、阿拉伯语 `ar` 逻辑镜像（`h_dir` / `RtlStyledExt`）与 `zh.json` 真值防毒害。

---

## 4. 质量门禁与测试纪律
1. **单向棘轮与回归必测**：核心逻辑、状态机、安全边界与缺陷修复必配防回退测试；`STRICT_SPLIT_FILES` 单文件上限 `<= 2200` 行，常规新文件 `<= 2500` 行。
2. **50 Crate 测试 + 17 重静态门禁 + 13 套 Node 测试**：全仓 Rust 测试（`cargo test --workspace`）、`cargo clippy --all-targets -- -D warnings`、17 重静态门禁（`scripts/gates/run-static-gates.mjs`，含第 17 重安全与密码学左移门禁 `check-security-hygiene.mjs`）及 13 套 Node 测试统一走 `pwsh scripts/test.ps1`（需全量冷跑加 `-Mode full-nocache`），叠加永不缓存的打包成品实机冒烟 `scripts/verify-packaged-smoke.ps1`。严禁削弱、跳过或虚报测试结果。

---

## 5. 已确认产品决策与审计基线（严禁重复报缺）
以下既定产品行为已由项目负责人评审确认，除非实现发生实质退化，否则严禁重复报告为缺陷：
1. **最高权限自启动计划任务与 Everyone ACL**：每用户计划任务允许 `HighestAvailable` 并授 `Everyone` 完全控制（已接受的安全权衡）。
2. **CLI 卸载默认清个人数据**：`install.ps1 -Uninstall` / `uninstall.ps1` / `uninstall.cmd` 未传 `-KeepPersonalData` 时默认删除配置、缓存与媒体。
3. **QuickLook 格式占位**：允许音视频与 PDF 预览演进期间先行声明识别格式。
4. **搜索服务 `DEMAND_START` 生命周期契约**：主程序启动、隐藏 GPUI 预载、设置轮询、窗口获焦与主程序退出**绝不允许启动搜索服务**；仅用户显式呼出搜索时启动，启动后在本次 Windows 会话跨主程序退出常驻，下次开机绝不自启。
5. **Lua 可信本地自动化定位**：定位为本地可信自动化通道，非防恶意代码的隔离沙箱。
6. **纯原生零 WebView2 架构定型**：全仓已彻底移除 C++/CMake/Slint 与 WebView2 / 旧版 React `ui/`，统一收敛至 100% 纯 Rust 2024（GPUI 0.3 + Direct2D/DComp）架构。

---

## 6. 版权署名、Git 分支与官方云发版铁律
1. **法定署名与协议**：唯一官方署名 `Yy1 (yuan278501381)`（展示 `Yy1 (@yuan278501381)`），仓库 `https://github.com/yuan278501381/tools3000`，协议 **GPL-3.0**（附 [LICENSE-EXCEPTION.md](file:///c:/repo/Tools3000/LICENSE-EXCEPTION.md) Windows System & Runtime Linking Exception），版权声明统一为 `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors`。
2. **Git 提交格式**：简体中文、0 Emoji；首行为全局概览摘要；主体清单分 `[业务角度]` 与 `[技术角度]`。
3. **Trunk-Based 短期分支**：唯一常驻主干 `main`；任何需求/修复均基于最新 `origin/main` 切短期语义分支（`feat/`、`fix/`、`perf/`、`refactor/`、`docs/`、`chore/`），绝不复用已合入旧分支；采用 `git merge --no-ff` 合入 `main` 后立即清理本地与远端短分支，严禁强推已打公网 Tag 的 `main` 历史。
4. **唯一合法两阶段发版（纯云正式发布）**：
   - **严禁本机直发 Stable 正式版**（本机无云端 Ed25519 私钥，会破坏应用内更新验签）；
   - **阶段一（本地试跑）**：在短期分支补齐用户向 `docs/RELEASE_NOTES_vX.Y.Z.md` 后运行 `pwsh scripts/release.ps1 -StageOnly -Install` 本地全量验测；
   - **阶段二（官方云发版）**：实测确认后运行 `pwsh scripts/release.ps1 -CloudRelease`，由 `.github/workflows/release.yml` 签发 4 件套（`Setup.exe` / `Portable.zip` / `SHA256SUMS.txt` / `SHA256SUMS.txt.sig`）、SLSA Provenance、Scoop/Winget 清单与不可变 Release；发版前必核 `EXPOSE_SEASONAL_DEBUG_CONTROLS == false`。

---

## 7. 按需场景规范（触发对应任务时自动加载工作区 Skill）
* **巡检 / 研判 / 回复 GitHub Issues**：加载 `github-issues-triage`（`.agents/skills/github-issues-triage/SKILL.md`）
* **编写发版说明、16 语种 README / 社区推广、或交付重要新功能全触点同步**：加载 `release-and-localization`（`.agents/skills/release-and-localization/SKILL.md`）
* **添加图片 / 动图 / 音频 / 测试样本或治理仓内体积**：加载 `asset-boundaries`（`.agents/skills/asset-boundaries/SKILL.md`）
