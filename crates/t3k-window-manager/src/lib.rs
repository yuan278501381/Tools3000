//! `t3k-window-manager` — Tools3000 纯 Rust 2024 窗口管理核心引擎。
//!
//! 架构分层：
//! - `--no-default-features`（Layer 1 纯领域核心，0 `windows` 依赖）：
//!   `config`, `config_migration`, `filter`, `geometry`, `i18n`, `input_coherence` (POD 布局),
//!   `json`, `pinyin`, `project_resolver`, `topology`, `ui_scale`, `win_utils` (纯类型与算法),
//!   `app_icon` (Manifest/MRT 纯解析) 以及全部特性状态机与纯数学求解器；
//! - `windows-pal`（默认启用，Layer 3 Win32 PAL 薄壳）：
//!   Win32 窗口枚举、拓扑监测、DWM/RGN、焦点边界、置顶、透明、Alt+Drag、SnapZones、
//!   QuickSwitch、Workspaces、LayoutEditor 与渲染/UI 宿主委托桥 (`pal`)。
//!
//! 严格遵守资源卫生 Rule-H1：0 进程内未经批准的 Shell 加载器（所有文件图标查询
//! 统一带 `SHGFI_USEFILEATTRIBUTES`，`AppsFolder` / 真实路径图标走 `pal` 委托接口交由
//! `Tools3000_Worker.exe` 隔离执行）。

#![cfg_attr(not(feature = "windows-pal"), allow(dead_code))]

pub mod core;
pub mod features;
pub mod pal;
