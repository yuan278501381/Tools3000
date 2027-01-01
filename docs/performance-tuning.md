# Tools3000 性能调优与极致内存收缩实录

本文档记录 Tools3000 在架构演进与实测中的性能调优技术方案、数据结构优化与内存治理策略。所有内容均以源码实现与真实运行指标为准，并清晰区分 **现行 100% 纯 Rust 2024 架构** 与 **早期历史归档**。

> 版权声明：Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors | GNU GPL-3.0 License

---

## 目录
1. [全盘搜索服务（Tools3000_Service）内存紧缩](#1-全盘搜索服务tools3000_service内存紧缩)
2. [冷热路径物理工作集修剪体系（Memory Trim Pipeline）](#2-冷热路径物理工作集修剪体系memory-trim-pipeline)
3. [纯原生 UI 渲染管线（GPUI 0.3 / Direct2D）与零浏览器隔离](#3-纯原生-ui-渲染管线gpui-03--direct2d与零浏览器隔离)
4. [全链路键盘拦截与原子输入管线](#4-全链路键盘拦截与原子输入管线)
5. [Direct2D 分层透明渲染与文字抗锯齿优化](#5-direct2d-分层透明渲染与文字抗锯齿优化)
6. [历史早期实测归档与最新 40 组隔离基准索引](#6-历史早期实测归档与最新-40-组隔离基准索引)

---

## 1. 全盘搜索服务（Tools3000_Service）内存紧缩

在 200 万至 300 万级全盘 NTFS 文件索引场景下，搜索服务通过对内存布局、字符串池和检索算法的代码级重构，实现了显著的内存收缩与零性能损耗，并严格遵守 `DEMAND_START`（按需启动、开机绝不自启）契约。

### 1.1 消除全量小写文件名冗余与 Delta 池复用
- **代码实现**：[`crates/t3k-service/src/index/store.rs`](../crates/t3k-service/src/index/store.rs) 与 [`crates/t3k-service/src/query/mod.rs`](../crates/t3k-service/src/query/mod.rs)
- **优化原理**：
  - 索引条目仅存储单份原始文件名切片，Delta 增量更新时同 FRN 文件名未变化直接复用已有字符串池偏移（零重复分配）并维护死槽紧凑回收计数；
  - 百万级文件直接减去百万份小写副本，单此一项即可节省 **`40 MB ~ 100 MB`** 物理内存。

### 1.2 单趟即时大小写无关匹配与拼音旁路索引
- **优化原理**：
  - 搜索模式串在解析阶段预先转小写一次，扫描全盘记录时通过就地比对完成大小写无关匹配；
  - 前置判断 CJK 汉字范围，纯英文/数字/符号文件跳过拼音生成，仅对含汉字条目按需生成紧凑全拼与首字母，并支持 3 档服务内存模式（含闲置 0 MB 深度休眠）。

---

## 2. 冷热路径物理工作集修剪体系（Memory Trim Pipeline）

### 2.1 核心原则与物理隔离
- **代码实现**：[`crates/t3k-system/src/memory.rs`](../crates/t3k-system/src/memory.rs) 中的 `trim_working_set()`
- **底层 API**：调用 `SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX)`，仅在冷路径将未修改页面归还系统可用分页列表，并由静态门禁 `scripts/gates/check-trim-workingset.mjs` 守护（钩子与渲染热路径 0 容忍）。

```mermaid
flowchart TD
    subgraph HotPath["[HOT] 热操作路径 (严禁调用 trimWorkingSet)"]
        H1["1000Hz 低级鼠标钩子回调 (WH_MOUSE_LL)"]
        H2["Direct2D 60FPS / 144FPS 轨迹、贴图与光晕渲染循环"]
        H3["键盘连击流与 Keycast 按键回显"]
        H4["DXGI 桌面帧捕获与视频硬件编码循环"]
    end

    subgraph ColdPath["[COLD] 冷路径退场点 (主动触发 trimWorkingSet)"]
        C1["截图完成 / 用户按 ESC 取消截图"]
        C2["录屏与演播室导出完成并关闭"]
        C3["长截图拼接并成功交付"]
        C4["离线 OCR 识别结束与 Worker 冷却回收"]
        C5["重型窗口关闭 / 闲置退场与插件停用"]
        C6["鼠标聚光灯 / 演示放大与 Keycast 动画完全退场"]
    end

    HotPath -->|操作结束 / 状态退出| ColdPath
    ColdPath -->|归还物理内存| OS["[OS] Windows 操作系统物理内存池"]
```

### 2.2 防卡顿红线约束
- **严禁在热路径中触发内存修剪**，杜绝因软缺页中断（Soft Page Fault）导致的掉帧与微卡顿；
- 配合重型对象（Direct2D RenderTarget、OpenCV Mat 缓冲区、4K 贴图无损冷压缩与 GPU 纹理卸载）的惰性按需重构机制。

---

## 3. 纯原生 UI 渲染管线（GPUI 0.3 / Direct2D）与零浏览器隔离

Tools3000 已彻底物理移除 Microsoft Edge WebView2 运行时、旧版 React `ui/` 与历史 C++/Slint 组件，全面收敛为 **100% 纯 Rust 2024（GPUI 0.3 + Direct2D/DComp）** 架构（完整演进见 [ARCHITECTURE_V2_NATIVE.md](ARCHITECTURE_V2_NATIVE.md)）：

### 3.1 Rust GPUI 0.3 主桌面 UI 宿主 (`Tools3000_GpuiHost.exe`)
- 设置中心与新手向导、全局秒搜、QuickLook 空格文件预览、持久化剪贴板历史、托盘 Bento 菜单、超级面板、待办清单 To Do 与独立多引擎翻译窗全部运行在原生 GPU 加速进程 `Tools3000_GpuiHost.exe` 中；
- 彻底消灭多浏览器子进程开销与旧时代约 312 MB 的隐藏 WebView2 预热 Commit；
- 支持 4 级按需内存策略与息屏安全挂起（可在 `设置 -> 洞察与关于 -> 内存策略` 查看完整只读策略表）。

### 3.2 纯原生浮层与按需零驻留隔离
- **窗口管理套件 (`crates/t3k-window-manager/` · 集成于 `Tools3000_Overlay.exe`)**：完全按需启停，默认关闭时 **0 钩子、0 显存、0 RAM**；
- **重型 AI / 编码短命 Worker (`Tools3000_Worker.exe`)**：DirectML GPU OCR 与 FFmpeg 演播室编码均隔离在短命 Worker 进程中，任务完成或冷却期满后彻底退出，将 GPU 显存与 Commit 100% 归零。

### 3.3 历史归档（v1.0.x–v1.6.x WebView2 治理经验）
> **[ARCHIVE]** 在 v1.7.0 之前，Tools3000 曾通过共享单一 `ICoreWebView2Environment`、关闭隐藏时调用 `TrySuspend()` 与设置窗口 60 秒闲置销毁 Renderer 子进程，将 WebView2 时代的常驻物理内存压制至远低于同类框架应用的水平。随着物理移除全部 WebView2 基础设施（`WebViewEnvironmentManager` / `WebViewSuspend` / `WebView2Loader.dll`），该套兼容机制已完成历史使命并全部退役。

---

## 4. 全链路键盘拦截与原子输入管线

- **代码实现**：[`crates/t3k-hooks/src/arbitrator.rs`](../crates/t3k-hooks/src/arbitrator.rs) 与 [`crates/t3k-hooks/src/keyboard_hook.rs`](../crates/t3k-hooks/src/keyboard_hook.rs)
- **Win32 宿主消息过滤**：在宿主窗口消息循环统一拦截 `SC_KEYMENU`、`SC_CONTEXTHELP` 与 `WM_HELP`，杜绝按下 `Alt`、`F10` 或 `F1` 时系统原生菜单抢夺焦点；
- **无锁输入仲裁与高危快捷键护栏**：`WH_KEYBOARD_LL`/`WH_MOUSE_LL`（`TIME_CRITICAL`）热路径采用 `ArcSwap` Wait-Free 快照与无锁 `SpscRingBuffer`，进入快捷键录入态时通过暂停钩子防止误触发已有热键；
- **原子性按键投递**：手势与动作流分发将 `KeyDown` 与 `KeyUp` 打包于单次 `SendInput` 调用中原子提交，彻底杜绝修饰键粘滞与幽灵按键叠加。

---

## 5. Direct2D 分层透明渲染与文字抗锯齿优化

- **代码实现**：[`crates/t3k-overlay-host/src/overlays/keycast_overlay.rs`](../crates/t3k-overlay-host/src/overlays/keycast_overlay.rs) 与 [`crates/t3k-overlay-host/src/overlays/gesture_hotzone/trail_render.rs`](../crates/t3k-overlay-host/src/overlays/gesture_hotzone/trail_render.rs)
- **分层窗口灰度抗锯齿**：在 `UpdateLayeredWindow` 分层透明浮层上显式使用灰度文本抗锯齿模式，避免默认 ClearType 导致文字 Alpha 通道丢失而发灰；
- **局部最小包围盒与专注助手避让**：鼠标点击波纹、轨迹等瞬态浮层仅覆盖动态最小包围盒而非全屏，大幅降低合成带宽并防止误触发 Windows 专注助手免打扰。

---

## 6. 历史早期实测归档与最新 40 组隔离基准索引

> **[NOTE]** 最新且最完整的 **11 款同类软件 · 40 组单软件物理隔离实机基准报告**（含 Private WS / Private Commit 双口径、GPU VRAM、I/O 与 v1.7.0 纯原生架构升级说明）请直接查阅：
> - **[实机内存基准与 11 款效率软件全景对比报告 (BENCHMARK_AND_COMPARISON.md)](BENCHMARK_AND_COMPARISON.md)**
> - **[交互式对比中心与内存测算器 (`tools3000.org/compare.html`)](https://tools3000.org/compare.html?lang=zh)**

以下为项目早期 `v1.0.0` 性能调优里程碑的同机实测归档摘要（保留供架构演进纵向对照）：

- **手势绘制轨迹内存上限**：Direct2D / DirectComposition 硬件交换链配合 300 点滑窗循环缓冲，持续绘制内存稳定受控，动作执行延迟 `< 1 ms`（零 GC 停顿）；
- **冷路径退场效果**：重型截图、长截图与录屏任务退出后，主动调用 `trimWorkingSet()` 在 1 秒内将宿主常驻物理工作集回收 `95%+`；
- **长稳压测零泄漏**：在 555+ 次连续秒级采样及 100 轮覆盖层循环测试中，GDI 对象利用率 `< 4%`、USER 对象 `< 2.5%`，句柄与私有内存无单向泄漏漂移。
