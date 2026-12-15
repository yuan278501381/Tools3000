// ─────────────────────────────────────────────────────────────────────────────
// features/workspaces.rs — Workspaces v2：工作区全量快照捕获 + 异步编排引擎 + 原生进度浮窗
//
// 世界级组合降维亮点:
//   1. 精准快照：仅捕获当前虚拟桌面窗口（含最小化窗真实还原位置），采集 PEB 启动参数、
//      TokenElevation 管理员标识、UWP AUMID、32px WIC PNG 真实彩色图标、4 级显示器指纹、
//      归一化相对坐标，并自动识别窗口当前命中的 SnapZones 分区槽位（含跨区并集）。
//   2. 智能启动编排：
//      - 按需联动绑定工作区关联的 SnapZones 布局；
//      - 按 runAsAdmin 精准分流（普通应用经 Explorer 降权启动，管理员应用 runas 提权，UWP 协议直启）；
//      - 4 级缺屏折叠回退（3 屏工作区切单屏笔记本按比例丝滑落屏绝不失联）；
//      - 三态无关窗口清场（保留 / 最小化 / 收纳系统托盘）；
//      - 场景态自动施加单应用置顶（Always-on-Top）与自定义透明度（Opacity）；
//   3. 原生轻量启动进度浮窗：位于主屏右下角，纯 Direct2D 分层透明窗，完成后 1.6s 销毁归零。
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::{
    UnrelatedWindowAction, WindowKitConfig, WorkspaceAppEntry, WorkspaceProfile, ZoneLayoutType,
};
use crate::core::constants::{
    WM_WK_INTERNAL_WORKSPACE_DONE, WM_WK_INTERNAL_WORKSPACE_PROGRESS,
    WORKSPACE_MATCH_TIMEOUT_MS, WORKSPACE_POLL_INTERVAL_MS,
};
use crate::core::geometry::{
    detect_matching_zone_indices, merge_zone_rects, resolve_zone_by_index, RectI,
};
use crate::core::json::JsonValue;
use crate::core::project_resolver::{
    build_effective_launch_command, effective_entry_directory_for_jump,
    effective_entry_project_path, is_folder_workspace_entry, normalize_launch_executable,
    normalize_path_key, query_all_open_explorer_folders,
    resolve_captured_window_target_with_context, window_title_matches_project,
    WorkspaceCaptureContext,
};
use crate::core::topology::{
    enumerate_virtual_desktop_topology, is_window_on_current_virtual_desktop,
    match_monitor_with_fallback, move_window_to_current_virtual_desktop, MonitorMatchQuality,
    MonitorOrientation, NormalizedWorkRect, VirtualDesktopFilter,
};
use crate::core::win_utils::{
    activate_window_or_popup, copy_text_to_clipboard, enumerate_monitors, enumerate_user_windows,
    extract_path_icon_png_data_url, extract_window_icon_png_data_url, get_window_aumid,
    get_window_normal_placement_rect, get_window_visual_rect, is_process_elevated,
    minimize_window_async, monitor_for_hwnd, open_directory_in_terminal, place_window_visual_rect,
    query_process_command_line_args, spawn_process_with_elevation_policy, MonitorInfo, WindowInfo,
};
use crate::render::d2d::SharedGraphics;
use crate::{wk_info, wk_warn};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 后台编排线程 -> 主线程无阻塞回调事件队列（零锁死风险）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum WorkspaceRuntimeEvent {
    BindSnapLayout {
        monitor_id: String,
        desktop_id: String,
        layout_id: String,
    },
    MinimizeWindowToTray {
        hwnd_raw: isize,
    },
    ApplySceneWindowState {
        hwnd_raw: isize,
        always_on_top: bool,
        opacity_percent: u8,
    },
    Progress {
        workspace_name: String,
        placed: usize,
        total: usize,
        collapsed_screens: usize,
        finished: bool,
    },
}

fn event_queue() -> &'static Mutex<Vec<WorkspaceRuntimeEvent>> {
    static Q: OnceLock<Mutex<Vec<WorkspaceRuntimeEvent>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(Vec::new()))
}

fn push_runtime_event(ctrl_raw: isize, evt: WorkspaceRuntimeEvent) {
    if let Ok(mut q) = event_queue().lock() {
        q.push(evt);
    }
    if ctrl_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(ctrl_raw as *mut c_void),
                WM_WK_INTERNAL_WORKSPACE_PROGRESS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// 由主线程在收到 WM_WK_INTERNAL_WORKSPACE_PROGRESS 时一次性取出全部待处理事件
pub fn drain_workspace_runtime_events() -> Vec<WorkspaceRuntimeEvent> {
    if let Ok(mut q) = event_queue().lock() {
        std::mem::take(&mut *q)
    } else {
        Vec::new()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. Workspaces v2 全量智能快照捕获（当前虚拟桌面 + 真实图标 + PEB + 提权 + 分区识别）
// ─────────────────────────────────────────────────────────────────────────────

/// 第一阶段轻量桌面窗口快照（纯内存中、可安全跨线程转移，耗时 < 10ms）
#[derive(Debug, Clone)]
pub struct CapturedWindowSeed {
    pub hwnd_raw: isize,
    pub pid: u32,
    pub title: String,
    pub process_name: String,
    pub exe_path: String,
    pub is_maximized: bool,
    pub is_minimized: bool,
    pub effective_rect: RectI,
    pub mon_idx: usize,
    pub mon_id: String,
    pub mon_friendly: String,
    pub mon_ori: MonitorOrientation,
    pub rel_rect: Option<NormalizedWorkRect>,
    pub matched_zones: Vec<usize>,
}

/// 第一阶段轻量桌面上下文快照（主线程瞬时锁定几何与 Z-Order，不触碰重型 COM/磁盘/图标编码）
#[derive(Debug, Clone)]
pub struct WorkspaceDesktopSnapshot {
    pub monitors: Vec<MonitorInfo>,
    pub desktop_id: String,
    pub desktop_name: String,
    pub active_primary_layout_id: String,
    pub windows: Vec<CapturedWindowSeed>,
    pub enum_ms: u128,
}

/// 工作区捕获分阶段耗时诊断（毫秒级性能遥测）
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkspaceCaptureTiming {
    pub app_count: usize,
    pub enum_ms: u128,
    pub ctx_ms: u128,
    pub resolve_ms: u128,
    pub icon_ms: u128,
    pub total_ms: u128,
}

/// 阶段 1（毫秒级）：在隐藏捕获框后的瞬间锁定当前虚拟桌面的精确窗口列表、几何矩形与 SnapZones 匹配，
/// 绝不执行重型磁盘 I/O、Recent COM 枚举、PEB 读取或 WIC PNG 图标编码。
pub fn capture_desktop_snapshot(
    cfg: &WindowKitConfig,
    exclude_hwnd: Option<HWND>,
) -> WorkspaceDesktopSnapshot {
    let t0 = Instant::now();
    let monitors = enumerate_monitors();
    let vd_topo = enumerate_virtual_desktop_topology();
    let desktop_id = vd_topo.current_id.clone();
    let desktop_name = vd_topo
        .current_entry()
        .map(|d| d.name.clone())
        .unwrap_or_default();

    let windows = enumerate_user_windows(true, &cfg.excluded_apps);
    let mut vd_filter = VirtualDesktopFilter::new();

    let mut active_primary_layout_id = String::new();
    if let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
        let lay = cfg.resolve_layout_for_monitor(
            primary,
            if cfg.snap_zones.per_virtual_desktop && !desktop_id.is_empty() {
                Some(desktop_id.as_str())
            } else {
                None
            },
        );
        if lay.layout_type != ZoneLayoutType::None {
            active_primary_layout_id = lay.id.clone();
        }
    }

    let mut seeds = Vec::with_capacity(windows.len());
    for w in windows {
        if let Some(ex) = exclude_hwnd {
            if w.hwnd == ex {
                continue;
            }
        }
        // 严禁把 Tools3000 自身设置中心/秒搜/悬浮宿主误捕获进用户工作区快照
        if crate::core::filter::is_tools3000_own_process(&w.process_name) {
            continue;
        }
        // 严格只捕获当前虚拟桌面窗口，绝不串抓其他虚拟桌面！
        if !vd_filter.is_on_current_desktop(w.hwnd) {
            continue;
        }

        let mon_idx = monitor_for_hwnd(w.hwnd, &monitors)
            .and_then(|m| monitors.iter().position(|x| x.id == m.id))
            .unwrap_or(0);
        let mon_opt = monitors.get(mon_idx);
        let mon_id = mon_opt
            .map(|m| m.id.clone())
            .unwrap_or_else(|| w.monitor_id.clone());
        let mon_friendly = mon_opt
            .map(|m| m.friendly_name.clone())
            .unwrap_or_default();
        let mon_ori = mon_opt
            .map(|m| MonitorOrientation::from_rect(m.physical_rect))
            .unwrap_or(MonitorOrientation::Landscape);

        // 最小化窗使用 GetWindowPlacement 获取真实还原桌面坐标，供前端微缩舞台精确定位
        let effective_rect = if w.is_minimized {
            get_window_normal_placement_rect(w.hwnd).unwrap_or(w.rect)
        } else {
            get_window_visual_rect(w.hwnd).unwrap_or(w.rect)
        };
        let rel_rect = mon_opt
            .and_then(|m| NormalizedWorkRect::from_rect_in_work_area(effective_rect, m.work_rect));

        // 自动识别该窗口当前是否停靠在显示器绑定的 SnapZones 单个或多个分区槽位内
        let mut matched_zones: Vec<usize> = Vec::new();
        if !w.is_minimized && !w.is_maximized {
            if let Some(mon) = mon_opt {
                let lay = cfg.resolve_layout_for_monitor(
                    mon,
                    if cfg.snap_zones.per_virtual_desktop && !desktop_id.is_empty() {
                        Some(desktop_id.as_str())
                    } else {
                        None
                    },
                );
                if lay.layout_type != ZoneLayoutType::None {
                    let gap = lay.effective_gap(cfg.snap_zones.zone_gap);
                    let zones = lay.resolve(mon.work_rect, gap);
                    matched_zones = detect_matching_zone_indices(effective_rect, &zones);
                }
            }
        }

        seeds.push(CapturedWindowSeed {
            hwnd_raw: w.hwnd.0 as isize,
            pid: w.pid,
            title: w.title,
            process_name: w.process_name,
            exe_path: w.exe_path,
            is_maximized: w.is_maximized,
            is_minimized: w.is_minimized,
            effective_rect,
            mon_idx,
            mon_id,
            mon_friendly,
            mon_ori,
            rel_rect,
            matched_zones,
        });
    }

    WorkspaceDesktopSnapshot {
        monitors,
        desktop_id,
        desktop_name,
        active_primary_layout_id,
        windows: seeds,
        enum_ms: t0.elapsed().as_millis(),
    }
}

/// 阶段 2（可在独立后台 STA 线程安全运行）：按需采上下文、解析全谱系目标路径、去重提取 PNG 图标并输出 Workspaces v2 标准 JSON
pub fn materialize_workspace_snapshot_json(
    snapshot: WorkspaceDesktopSnapshot,
) -> (JsonValue, WorkspaceCaptureTiming) {
    let t_total = Instant::now();
    let t_ctx = Instant::now();
    let capture_ctx = WorkspaceCaptureContext::snapshot_for_processes(
        snapshot.windows.iter().map(|w| w.process_name.as_str()),
    );
    let ctx_ms = t_ctx.elapsed().as_millis();

    let mut icon_cache: HashMap<String, String> = HashMap::new();
    let mut apps_arr = JsonValue::array();
    let mut resolve_us: u128 = 0;
    let mut icon_us: u128 = 0;

    for (seq, w) in snapshot.windows.iter().enumerate() {
        let hwnd = HWND(w.hwnd_raw as *mut c_void);

        let t_res = Instant::now();
        let aumid = get_window_aumid(hwnd).unwrap_or_default();
        let raw_args = query_process_command_line_args(w.pid);
        let run_as_admin = is_process_elevated(w.pid);
        let resolved = resolve_captured_window_target_with_context(
            hwnd,
            &w.process_name,
            &w.title,
            &raw_args,
            &capture_ctx,
        );
        resolve_us += t_res.elapsed().as_micros();

        let is_folder = resolved.entry_kind == "folder";
        let normalized_exe = normalize_launch_executable(&w.exe_path, &w.process_name);

        let t_ico = Instant::now();
        // 图标去重缓存（文件夹统一提取清晰系统文件夹图标，UWP/Win32 按 AUMID/exePath 缓存）
        let cache_key = if is_folder {
            "kind:folder".to_string()
        } else if !aumid.is_empty() {
            format!("aumid:{}", aumid.to_ascii_lowercase())
        } else if !w.exe_path.is_empty() {
            format!("exe:{}", w.exe_path.to_ascii_lowercase())
        } else {
            format!("hwnd:{}", w.hwnd_raw)
        };
        let icon_data_url = if let Some(cached) = icon_cache.get(&cache_key) {
            cached.clone()
        } else {
            let encoded = if is_folder {
                extract_path_icon_png_data_url(&resolved.project_path, true, 48)
                    .or_else(|| extract_window_icon_png_data_url(hwnd, &w.exe_path, &aumid, 48))
                    .unwrap_or_default()
            } else {
                extract_window_icon_png_data_url(hwnd, &w.exe_path, &aumid, 48)
                    .unwrap_or_default()
            };
            icon_cache.insert(cache_key, encoded.clone());
            encoded
        };
        icon_us += t_ico.elapsed().as_micros();

        let mut item = JsonValue::object();
        item.insert("id", JsonValue::String(format!("app_{}", seq + 1)));
        item.insert(
            "entryKind",
            JsonValue::String(resolved.entry_kind.to_string()),
        );
        item.insert(
            "projectPath",
            JsonValue::String(resolved.project_path.clone()),
        );
        item.insert("appName", JsonValue::String(resolved.display_name));
        item.insert("processName", JsonValue::String(w.process_name.clone()));
        item.insert("exePath", JsonValue::String(normalized_exe));
        item.insert("args", JsonValue::String(resolved.launch_args));
        item.insert("titleHint", JsonValue::String(w.title.clone()));
        item.insert("aumid", JsonValue::String(aumid));
        item.insert("iconDataUrl", JsonValue::String(icon_data_url));
        item.insert("monitorId", JsonValue::String(w.mon_id.clone()));
        item.insert("monitorFriendly", JsonValue::String(w.mon_friendly.clone()));
        item.insert(
            "monitorOrientation",
            JsonValue::String(w.mon_ori.as_str().to_string()),
        );
        item.insert("monitorIndex", JsonValue::from_usize(w.mon_idx));
        item.insert("rect", w.effective_rect.to_json());
        if let Some(rr) = w.rel_rect {
            item.insert("relRect", rr.to_json());
        }
        if let Some(&first_z) = w.matched_zones.first() {
            item.insert("zoneIndex", JsonValue::from_usize(first_z));
        }
        if !w.matched_zones.is_empty() {
            item.insert(
                "zoneIndices",
                JsonValue::Array(
                    w.matched_zones
                        .iter()
                        .map(|&idx| JsonValue::from_usize(idx))
                        .collect(),
                ),
            );
        }
        item.insert("maximized", JsonValue::Bool(w.is_maximized));
        item.insert("minimized", JsonValue::Bool(w.is_minimized));
        item.insert("runAsAdmin", JsonValue::Bool(run_as_admin));
        item.insert("alwaysOnTop", JsonValue::Bool(false));
        item.insert("opacityPercent", JsonValue::from_i32(100));
        apps_arr.push(item);
    }

    let mut mons_arr = JsonValue::array();
    for m in &snapshot.monitors {
        mons_arr.push(m.to_json());
    }

    let mut root = JsonValue::object();
    let count = match &apps_arr {
        JsonValue::Array(v) => v.len(),
        _ => 0,
    };
    root.insert("count", JsonValue::from_usize(count));
    root.insert("desktopId", JsonValue::String(snapshot.desktop_id));
    root.insert("desktopName", JsonValue::String(snapshot.desktop_name));
    root.insert(
        "boundLayoutId",
        JsonValue::String(snapshot.active_primary_layout_id),
    );
    root.insert("monitors", mons_arr);
    // 同时提供 windows 与 apps 别名，确保旧版与新版前端无缝兼容
    root.insert("windows", apps_arr.clone());
    root.insert("apps", apps_arr);

    let timing = WorkspaceCaptureTiming {
        app_count: count,
        enum_ms: snapshot.enum_ms,
        ctx_ms,
        resolve_ms: resolve_us / 1000,
        icon_ms: icon_us / 1000,
        total_ms: snapshot.enum_ms + t_total.elapsed().as_millis(),
    };
    (root, timing)
}

/// 兼容旧 CLI/Action 入口的默认捕获函数
pub fn capture_workspace_json(excluded_apps: &[String]) -> JsonValue {
    let mut cfg = WindowKitConfig::default();
    cfg.excluded_apps = excluded_apps.to_vec();
    capture_workspace_v2_json(&cfg, None)
}

/// 捕获当前虚拟桌面全量应用窗口快照，输出 Workspaces v2 标准 JSON
pub fn capture_workspace_v2_json(
    cfg: &WindowKitConfig,
    exclude_hwnd: Option<HWND>,
) -> JsonValue {
    let snapshot = capture_desktop_snapshot(cfg, exclude_hwnd);
    let (root, _) = materialize_workspace_snapshot_json(snapshot);
    root
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. Workspaces v2 异步编排启动引擎（整套工作区 + 任意单项独立启动）
// ─────────────────────────────────────────────────────────────────────────────

/// 单项独立启动模式（供前端工作台与原生 WorkspaceHubWindow 复用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleLaunchMode {
    /// 默认：文件夹聚焦已有窗口或按路径打开；IDE/应用聚焦同项目窗口或按项目路径启动
    Default,
    /// 在终端（Windows Terminal / PowerShell）中打开文件夹或项目目录
    Terminal,
    /// 将真实文件夹或项目路径（普通应用为 exe 路径）复制到剪贴板
    CopyPath,
}

impl SingleLaunchMode {
    pub fn from_str_value(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "terminal" | "open_terminal" => Self::Terminal,
            "copy" | "copy_path" | "copypath" => Self::CopyPath,
            _ => Self::Default,
        }
    }
}

/// 异步独立启动工作区中的任意单个条目（绝不触发无关窗口清场！）
pub fn launch_single_workspace_item_async(
    entry: WorkspaceAppEntry,
    cfg: WindowKitConfig,
    control_hwnd: HWND,
    mode: SingleLaunchMode,
    trace_id: String,
) {
    let ctrl_raw = control_hwnd.0 as isize;
    thread::spawn(move || {
        let com_inited = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
            .is_ok()
        };

        let ok = execute_single_item_launch(&entry, &cfg, mode, &trace_id);
        wk_info!(
            &trace_id,
            "workspaces",
            "single workspace item '{}' mode={:?} ok={}",
            entry.app_name,
            mode,
            ok
        );

        if ctrl_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(ctrl_raw as *mut c_void),
                    WM_WK_INTERNAL_WORKSPACE_DONE,
                    WPARAM(if ok { 1 } else { 0 }),
                    LPARAM(0),
                );
            }
        }

        if com_inited {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    });
}

fn execute_single_item_launch(
    entry: &WorkspaceAppEntry,
    cfg: &WindowKitConfig,
    mode: SingleLaunchMode,
    trace_id: &str,
) -> bool {
    match mode {
        SingleLaunchMode::CopyPath => {
            let text = effective_entry_project_path(entry);
            let target = if !text.is_empty() {
                text
            } else if !entry.exe_path.trim().is_empty() {
                entry.exe_path.trim().to_string()
            } else {
                entry.app_name.trim().to_string()
            };
            !target.is_empty() && copy_text_to_clipboard(&target)
        }
        SingleLaunchMode::Terminal => {
            let Some(dir) = effective_entry_directory_for_jump(entry) else {
                return false;
            };
            open_directory_in_terminal(&dir)
        }
        SingleLaunchMode::Default => {
            let existing = enumerate_user_windows(true, &cfg.excluded_apps);
            let explorer_folders = if is_folder_workspace_entry(entry) {
                query_all_open_explorer_folders()
            } else {
                HashMap::new()
            };
            let empty_claimed = HashSet::new();
            if let Some(matched) =
                find_matching_window(entry, &existing, &empty_claimed, &explorer_folders)
            {
                if !is_window_on_current_virtual_desktop(matched.hwnd) {
                    let _ = move_window_to_current_virtual_desktop(matched.hwnd);
                }
                return activate_window_or_popup(matched.hwnd);
            }

            let (exe_path, args) = build_effective_launch_command(entry);
            if exe_path.trim().is_empty() && entry.aumid.trim().is_empty() {
                wk_warn!(trace_id, "workspaces", "single item has neither exePath nor aumid");
                return false;
            }
            spawn_process_with_elevation_policy(&exe_path, &args, &entry.aumid, entry.run_as_admin)
        }
    }
}

/// 在后台独立线程异步启动并编排工作区（绝不阻塞主消息循环与钩子）
pub fn launch_workspace_async(
    profile: WorkspaceProfile,
    cfg: WindowKitConfig,
    control_hwnd: HWND,
    trace_id: String,
) {
    let ctrl_raw = control_hwnd.0 as isize;
    thread::spawn(move || {
        // 后台线程同样需要 COM STA 才能调用 IShellDispatch2 降权启动 Explorer
        let com_inited = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
            .is_ok()
        };

        let (placed, collapsed) = execute_workspace_launch(&profile, &cfg, ctrl_raw, &trace_id);
        push_runtime_event(
            ctrl_raw,
            WorkspaceRuntimeEvent::Progress {
                workspace_name: profile.name.clone(),
                placed,
                total: profile.apps.len(),
                collapsed_screens: collapsed,
                finished: true,
            },
        );
        wk_info!(
            &trace_id,
            "workspaces",
            "workspace '{}' ({}) finished: placed {}/{} app(s), collapsedScreens={}",
            profile.id,
            profile.name,
            placed,
            profile.apps.len(),
            collapsed
        );
        if ctrl_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(ctrl_raw as *mut c_void),
                    WM_WK_INTERNAL_WORKSPACE_DONE,
                    WPARAM(placed),
                    LPARAM(0),
                );
            }
        }

        if com_inited {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    });
}

fn execute_workspace_launch(
    profile: &WorkspaceProfile,
    cfg: &WindowKitConfig,
    ctrl_raw: isize,
    trace_id: &str,
) -> (usize, usize) {
    if profile.apps.is_empty() {
        return (0, 0);
    }

    let monitors = enumerate_monitors();
    let total = profile.apps.len();
    let mut collapsed_screens = 0usize;
    let mut seen_collapsed_ids: HashSet<String> = HashSet::new();

    // 预检是否有绑定到离线显示器的应用（统计缺屏折叠数，用于右下角原生进度条提示）
    for app in &profile.apps {
        if !app.minimized && !app.monitor_id.trim().is_empty() {
            if let Some(m) = match_monitor_with_fallback(
                &app.monitor_id,
                &app.monitor_friendly,
                app.monitor_orientation,
                app.monitor_index,
                &monitors,
            ) {
                if matches!(
                    m.quality,
                    MonitorMatchQuality::IndexFallback | MonitorMatchQuality::PrimaryFallback
                ) && seen_collapsed_ids.insert(app.monitor_id.to_ascii_lowercase())
                {
                    collapsed_screens += 1;
                }
            }
        }
    }

    push_runtime_event(
        ctrl_raw,
        WorkspaceRuntimeEvent::Progress {
            workspace_name: profile.name.clone(),
            placed: 0,
            total,
            collapsed_screens,
            finished: false,
        },
    );

    // 组合优势 #1：工作区联动绑定 SnapZones 布局！
    if !profile.bound_layout_id.trim().is_empty()
        && cfg.find_layout(&profile.bound_layout_id).is_some()
    {
        if let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                enumerate_virtual_desktop_topology().current_id
            } else {
                String::new()
            };
            push_runtime_event(
                ctrl_raw,
                WorkspaceRuntimeEvent::BindSnapLayout {
                    monitor_id: primary.id.clone(),
                    desktop_id,
                    layout_id: profile.bound_layout_id.clone(),
                },
            );
        }
    }

    let existing = enumerate_user_windows(true, &cfg.excluded_apps);
    let has_folder_entries = profile.apps.iter().any(is_folder_workspace_entry);
    let explorer_folders = if has_folder_entries {
        query_all_open_explorer_folders()
    } else {
        HashMap::new()
    };
    let mut claimed_hwnds: HashSet<isize> = HashSet::new();
    let mut assigned: Vec<Option<HWND>> = vec![None; total];

    // 1. 若开启 move_existing_windows，先一对一复用已有匹配窗口（跨虚拟桌面自动迁回当前桌面；
    //    资源管理器按真实路径严格比对、IDE 按项目名严格比对，杜绝多开项目/多文件夹串窗！）
    if profile.move_existing_windows {
        for (idx, app) in profile.apps.iter().enumerate() {
            if let Some(win) =
                find_matching_window(app, &existing, &claimed_hwnds, &explorer_folders)
            {
                claimed_hwnds.insert(win.hwnd.0 as isize);
                assigned[idx] = Some(win.hwnd);
            }
        }
    }

    // 2. 组合优势 #3：无关窗口三态清场（Keep / Minimize / MinimizeToTray）
    let unrelated_action = profile.unrelated_action.unwrap_or_else(|| {
        if profile
            .minimize_unrelated
            .unwrap_or(cfg.workspaces.minimize_unrelated)
        {
            UnrelatedWindowAction::Minimize
        } else {
            UnrelatedWindowAction::Keep
        }
    });
    if unrelated_action != UnrelatedWindowAction::Keep {
        let mut vd_filter = VirtualDesktopFilter::new();
        for win in &existing {
            if !win.is_minimized
                && !claimed_hwnds.contains(&(win.hwnd.0 as isize))
                && vd_filter.is_on_current_desktop(win.hwnd)
            {
                match unrelated_action {
                    UnrelatedWindowAction::Minimize => minimize_window_async(win.hwnd),
                    UnrelatedWindowAction::MinimizeToTray => {
                        push_runtime_event(
                            ctrl_raw,
                            WorkspaceRuntimeEvent::MinimizeWindowToTray {
                                hwnd_raw: win.hwnd.0 as isize,
                            },
                        );
                    }
                    UnrelatedWindowAction::Keep => {}
                }
            }
        }
    }

    // 3. 并发拉起尚未运行的缺失应用/文件夹/具体 IDE 项目（按 runAsAdmin 精准分流降权/提权启动）
    let mut pending_indices = Vec::new();
    for (idx, app) in profile.apps.iter().enumerate() {
        if assigned[idx].is_some() {
            continue;
        }
        let (launch_exe, launch_args) = build_effective_launch_command(app);
        if !launch_exe.trim().is_empty() || !app.aumid.trim().is_empty() {
            if spawn_process_with_elevation_policy(
                &launch_exe,
                &launch_args,
                &app.aumid,
                app.run_as_admin,
            ) {
                wk_info!(
                    trace_id,
                    "workspaces",
                    "launched app exe='{}' args='{}' aumid='{}' admin={} for slot {}",
                    launch_exe,
                    launch_args,
                    app.aumid,
                    app.run_as_admin,
                    idx
                );
                pending_indices.push(idx);
            } else {
                wk_warn!(
                    trace_id,
                    "workspaces",
                    "failed to launch exe='{}' aumid='{}' for slot {}",
                    launch_exe,
                    app.aumid,
                    idx
                );
            }
        }
    }

    // 4. 先安置已经就绪的既有窗口 + 施加场景态置顶与透明度
    let mut placed_count = 0usize;
    for (idx, maybe_hwnd) in assigned.iter().enumerate() {
        if let Some(hwnd) = *maybe_hwnd {
            let app = &profile.apps[idx];
            if apply_workspace_app_placement(hwnd, app, profile, cfg, &monitors) {
                placed_count += 1;
                dispatch_scene_window_state(ctrl_raw, hwnd, app);
                push_runtime_event(
                    ctrl_raw,
                    WorkspaceRuntimeEvent::Progress {
                        workspace_name: profile.name.clone(),
                        placed: placed_count,
                        total,
                        collapsed_screens,
                        finished: false,
                    },
                );
            }
        }
    }

    // 5. 最长轮询 8 秒匹配新启动进程出现的主窗口并自动就位
    let deadline = Instant::now() + Duration::from_millis(WORKSPACE_MATCH_TIMEOUT_MS);
    while !pending_indices.is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(WORKSPACE_POLL_INTERVAL_MS));
        let current_windows = enumerate_user_windows(true, &cfg.excluded_apps);
        let live_explorer_folders = if pending_indices
            .iter()
            .any(|&i| is_folder_workspace_entry(&profile.apps[i]))
        {
            query_all_open_explorer_folders()
        } else {
            HashMap::new()
        };
        let mut still_pending = Vec::new();
        for idx in pending_indices {
            let app = &profile.apps[idx];
            if let Some(win) =
                find_matching_window(app, &current_windows, &claimed_hwnds, &live_explorer_folders)
            {
                claimed_hwnds.insert(win.hwnd.0 as isize);
                if apply_workspace_app_placement(win.hwnd, app, profile, cfg, &monitors) {
                    placed_count += 1;
                    dispatch_scene_window_state(ctrl_raw, win.hwnd, app);
                    push_runtime_event(
                        ctrl_raw,
                        WorkspaceRuntimeEvent::Progress {
                            workspace_name: profile.name.clone(),
                            placed: placed_count,
                            total,
                            collapsed_screens,
                            finished: false,
                        },
                    );
                }
            } else {
                still_pending.push(idx);
            }
        }
        pending_indices = still_pending;
    }

    (placed_count, collapsed_screens)
}

fn dispatch_scene_window_state(ctrl_raw: isize, hwnd: HWND, app: &WorkspaceAppEntry) {
    let op = app.opacity_percent.unwrap_or(100).clamp(25, 100);
    if app.always_on_top || op < 100 {
        push_runtime_event(
            ctrl_raw,
            WorkspaceRuntimeEvent::ApplySceneWindowState {
                hwnd_raw: hwnd.0 as isize,
                always_on_top: app.always_on_top,
                opacity_percent: op,
            },
        );
    }
}

fn find_matching_window<'a>(
    app: &WorkspaceAppEntry,
    candidates: &'a [WindowInfo],
    claimed: &HashSet<isize>,
    explorer_folders: &HashMap<isize, String>,
) -> Option<&'a WindowInfo> {
    let target_project = effective_entry_project_path(app);
    let is_folder = is_folder_workspace_entry(app);

    // 1. 文件夹条目：严格按 IShellWindows 实时激活目录路径匹配，绝不把不同目录的资源管理器窗口错配串窗！
    let mut vd_filter = VirtualDesktopFilter::new();
    if is_folder && !target_project.is_empty() {
        let target_key = normalize_path_key(&target_project);
        let mut best_folder: Option<(i32, &'a WindowInfo)> = None;
        for win in candidates {
            let raw_hwnd = win.hwnd.0 as isize;
            if claimed.contains(&raw_hwnd) || !win.process_name.eq_ignore_ascii_case("explorer.exe")
            {
                continue;
            }
            if let Some(open_dir) = explorer_folders.get(&raw_hwnd) {
                if normalize_path_key(open_dir) == target_key {
                    let mut score = 200;
                    if vd_filter.is_on_current_desktop(win.hwnd) {
                        score += 20;
                    }
                    if best_folder.map_or(true, |(bs, _)| score > bs) {
                        best_folder = Some((score, win));
                    }
                }
            }
        }
        return best_folder.map(|(_, w)| w);
    }

    let target_proc = if !app.process_name.is_empty() {
        app.process_name.to_ascii_lowercase()
    } else {
        Path::new(&app.exe_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let target_exe = app.exe_path.to_ascii_lowercase();
    let target_title = app.title_hint.to_ascii_lowercase();

    let mut best: Option<(i32, &'a WindowInfo)> = None;
    for win in candidates {
        if claimed.contains(&(win.hwnd.0 as isize)) {
            continue;
        }
        let mut score = 0i32;
        if !target_exe.is_empty() && win.exe_path.to_ascii_lowercase() == target_exe {
            score += 100;
        } else if !target_proc.is_empty() && win.process_name.to_ascii_lowercase() == target_proc {
            score += 80;
        } else {
            continue;
        }

        // 2. 带具体项目路径的 IDE / 编辑器：强校验项目叶名，避免把 Project B 窗口误复用给 Project A！
        if !target_project.is_empty() {
            if window_title_matches_project(&win.title, &target_project) {
                score += 120;
            } else {
                continue;
            }
        } else if !target_title.is_empty() && win.title.to_ascii_lowercase().contains(&target_title)
        {
            score += 25;
        }

        // 优先复用当前虚拟桌面的已有窗口
        if vd_filter.is_on_current_desktop(win.hwnd) {
            score += 15;
        }
        if best.map_or(true, |(b_score, _)| score > b_score) {
            best = Some((score, win));
        }
    }
    best.map(|(_, w)| w)
}

/// 精确计算并放置工作区单个应用窗口（支持 4 级缺屏折叠、SnapZones 单/多区槽位、归一化自适应）
pub fn resolve_workspace_app_target_rect(
    app: &WorkspaceAppEntry,
    profile: &WorkspaceProfile,
    cfg: &WindowKitConfig,
    monitors: &[MonitorInfo],
) -> Option<RectI> {
    let matched = match_monitor_with_fallback(
        &app.monitor_id,
        &app.monitor_friendly,
        app.monitor_orientation,
        app.monitor_index,
        monitors,
    )?;
    let mon = matched.monitor;

    // 1. 若绑定了 SnapZones 分区槽位（单区或跨多区），优先贴合工作区关联布局或当前屏布局
    let zone_indices: Vec<usize> = if !app.zone_indices.is_empty() {
        app.zone_indices.clone()
    } else if let Some(zi) = app.zone_index {
        vec![zi]
    } else {
        Vec::new()
    };
    if !zone_indices.is_empty() {
        let layout = if !profile.bound_layout_id.trim().is_empty() {
            cfg.find_layout(&profile.bound_layout_id)
                .unwrap_or_else(|| cfg.resolve_layout_for_monitor(mon, None))
        } else {
            cfg.resolve_layout_for_monitor(mon, None)
        };
        if layout.layout_type != ZoneLayoutType::None {
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            if zone_indices.len() == 1 {
                if let Some(r) = resolve_zone_by_index(&zones, zone_indices[0]) {
                    return Some(r);
                }
            } else if let Some(merged) = merge_zone_rects(&zones, &zone_indices) {
                return Some(merged);
            }
        }
    }

    // 2. 缺屏/换屏/换分辨率时优先用归一化相对坐标按比例安全落地，绝不飞出屏幕外！
    if matches!(
        matched.quality,
        MonitorMatchQuality::HardwareFingerprint
            | MonitorMatchQuality::IndexFallback
            | MonitorMatchQuality::PrimaryFallback
    ) {
        if let Some(rel) = app.rel_rect {
            return Some(rel.resolve_in_work_area(mon.work_rect, 240, 160));
        }
    }

    // 3. 精确同屏且有绝对矩形 -> 钳制在当前有效工作区内防止分辨率变小后溢屏
    if let Some(raw) = app.rect {
        if matched.quality == MonitorMatchQuality::ExactId && mon.work_rect.intersect(&raw).is_some()
        {
            return Some(clamp_rect_inside_work(raw, mon.work_rect));
        }
    }

    // 4. 最终回退归一化相对坐标
    app.rel_rect
        .map(|rel| rel.resolve_in_work_area(mon.work_rect, 240, 160))
        .or_else(|| app.rect.map(|r| clamp_rect_inside_work(r, mon.work_rect)))
}

fn clamp_rect_inside_work(rect: RectI, work: RectI) -> RectI {
    let w = rect.width().clamp(240.min(work.width()), work.width());
    let h = rect.height().clamp(160.min(work.height()), work.height());
    let x = rect.left.clamp(work.left, (work.right - w).max(work.left));
    let y = rect.top.clamp(work.top, (work.bottom - h).max(work.top));
    RectI::from_xywh(x, y, w, h)
}

fn apply_workspace_app_placement(
    hwnd: HWND,
    app: &WorkspaceAppEntry,
    profile: &WorkspaceProfile,
    cfg: &WindowKitConfig,
    monitors: &[MonitorInfo],
) -> bool {
    // 若窗口在其他虚拟桌面，自动迁回当前活动虚拟桌面
    if !is_window_on_current_virtual_desktop(hwnd) {
        let _ = move_window_to_current_virtual_desktop(hwnd);
    }

    if app.minimized {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        return true;
    }

    let desired_rect = resolve_workspace_app_target_rect(app, profile, cfg, monitors);
    let mut ok = true;
    if let Some(rect) = desired_rect {
        ok = place_window_visual_rect(hwnd, rect);
    }
    if app.maximized {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
    ok
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 原生轻量工作区启动进度浮窗（右下角 Direct2D 分层透明窗，完成后自动销毁归零）
// ─────────────────────────────────────────────────────────────────────────────

pub struct WorkspaceProgressOverlay {
    visible: bool,
}

impl WorkspaceProgressOverlay {
    pub fn new() -> Self {
        Self { visible: false }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn show_progress(
        &mut self,
        workspace_name: &str,
        placed: usize,
        total: usize,
        collapsed_screens: usize,
        finished: bool,
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
    ) {
        let monitors = enumerate_monitors();
        let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) else {
            return;
        };
        let lang = cfg.resolved_language();
        let s = (primary.dpi as f32 / 96.0).max(1.0);
        let ratio = if total == 0 {
            1.0
        } else {
            (placed as f32 / total as f32).clamp(0.0, 1.0)
        };
        let status_text = if collapsed_screens > 0 {
            lang.ws_progress_collapsed(placed, total, collapsed_screens)
        } else if finished {
            lang.ws_progress_ready(placed, total)
        } else {
            format!("{placed}/{total}")
        };
        let base_w_dip = if status_text.chars().count() > 22 {
            436.0
        } else {
            380.0
        };
        let w = (base_w_dip * s).round() as i32;
        let h = (86.0 * s).round() as i32;
        let margin = (18.0 * s).round() as i32;
        let x = primary.work_rect.right - w - margin;
        let y = primary.work_rect.bottom - h - margin;
        crate::ui_slint::show_or_update_workspace_progress(
            crate::ui_slint::WorkspaceProgressViewState {
                theme: crate::ui_slint::SlintThemeSpec {
                    dark: cfg.is_dark_theme(),
                    accent_hex: cfg.accent_color.clone(),
                    lang,
                },
                window_rect: RectI::from_xywh(x, y, w, h),
                workspace_name: workspace_name.to_string(),
                status_text,
                progress: ratio,
            },
        );
        self.visible = true;
    }

    pub fn hide_and_destroy(&mut self) {
        if self.visible {
            self.visible = false;
            crate::ui_slint::hide_workspace_progress();
        }
    }
}

impl Drop for WorkspaceProgressOverlay {
    fn drop(&mut self) {
        self.hide_and_destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_secondary_monitor_collapses_gracefully_onto_primary_via_normalized_rect() {
        let primary = MonitorInfo {
            hmonitor: 1,
            id: "DISPLAY#PRIMARY".to_string(),
            device_name: r"\\.\DISPLAY1".to_string(),
            friendly_name: "Laptop 1080p".to_string(),
            physical_rect: RectI::new(0, 0, 1920, 1080),
            work_rect: RectI::new(0, 0, 1920, 1040),
            dpi: 120,
            scale_percent: 125,
            is_primary: true,
        };
        let app = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: String::new(),
            app_name: "VS Code".to_string(),
            process_name: "Code.exe".to_string(),
            exe_path: r"C:\VSCode\Code.exe".to_string(),
            args: String::new(),
            title_hint: String::new(),
            aumid: String::new(),
            icon_data_url: String::new(),
            monitor_id: "DISPLAY#OFFLINE_4K".to_string(),
            monitor_friendly: "Dell 4K".to_string(),
            monitor_orientation: Some(MonitorOrientation::Landscape),
            monitor_index: Some(1),
            rect: Some(RectI::new(3840, 0, 5760, 2100)), // 离线副屏绝对坐标
            rel_rect: Some(NormalizedWorkRect {
                rel_x: 0.0,
                rel_y: 0.0,
                rel_w: 0.5,
                rel_h: 1.0,
            }),
            zone_index: None,
            zone_indices: Vec::new(),
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };
        let profile = WorkspaceProfile {
            id: "ws1".to_string(),
            name: "Dev".to_string(),
            bound_layout_id: String::new(),
            desktop_id: String::new(),
            desktop_name: String::new(),
            move_existing_windows: true,
            minimize_unrelated: None,
            unrelated_action: None,
            create_desktop_shortcut: false,
            last_launched_at: None,
            apps: vec![app.clone()],
        };
        let cfg = WindowKitConfig::default();
        let resolved = resolve_workspace_app_target_rect(&app, &profile, &cfg, &[primary]).unwrap();
        // 自动折叠到 1080p 主屏左半边，绝不飞出屏幕外！
        assert_eq!(resolved.left, 0);
        assert_eq!(resolved.right, 960);
        assert_eq!(resolved.bottom, 1040);
    }
}
