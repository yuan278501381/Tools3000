// ─────────────────────────────────────────────────────────────────────────────
// features/workspaces/win_host.rs — Workspaces v2 Win32 快照捕获、异步编排与进度浮窗宿主
// ─────────────────────────────────────────────────────────────────────────────

use super::{
    evaluate_post_placement_correction, monotonic_ms_now, push_runtime_event,
    resolve_workspace_app_target_rect, PostPlacementCorrection, SingleLaunchMode,
    WorkspaceLaunchSuppression, WorkspaceRuntimeEvent, SUPPRESSION_FAST_DEADLINE_MS,
};
use crate::core::config::{
    UnrelatedWindowAction, WindowKitConfig, WorkspaceAppEntry, WorkspaceProfile, ZoneLayoutType,
};
use crate::core::constants::{
    WM_WK_INTERNAL_WORKSPACE_DONE, WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS,
    WORKSPACE_MATCH_TIMEOUT_MS, WORKSPACE_POLL_INTERVAL_MS, WORKSPACE_POST_VERIFY_STAGE1_MS,
    WORKSPACE_POST_VERIFY_STAGE2_MS,
};
use crate::core::geometry::{clamp_finite_f32, detect_strict_snapped_zone_indices, RectI};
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
    get_window_normal_placement_rect, get_window_process_info, get_window_visual_rect,
    is_process_elevated, minimize_window_async, monitor_for_hwnd, open_directory_in_terminal,
    place_window_visual_rect, query_process_command_line_args,
    spawn_process_with_elevation_policy, MonitorInfo, WindowInfo,
};
use crate::pal::{
    overlay_ui_host, SharedGraphics,
};
use crate::{wk_info, wk_warn};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, IsWindow, IsZoomed, PostMessageW, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE,
};

fn global_launch_suppression() -> &'static Mutex<WorkspaceLaunchSuppression> {
    static INSTANCE: OnceLock<Mutex<WorkspaceLaunchSuppression>> = OnceLock::new();
    INSTANCE.get_or_init(|| Mutex::new(WorkspaceLaunchSuppression::new()))
}

fn collect_profile_suppression_processes(profile: &WorkspaceProfile) -> (Vec<String>, bool) {
    let mut procs = Vec::new();
    let mut has_uwp_without_proc = false;
    for app in &profile.apps {
        let mut added_for_app = false;
        let pn = app.process_name.trim();
        if !pn.is_empty() {
            procs.push(pn.to_ascii_lowercase());
            added_for_app = true;
        }
        if let Some(file_name) = Path::new(app.exe_path.trim())
            .file_name()
            .and_then(|s| s.to_str())
            && !file_name.trim().is_empty() {
                procs.push(file_name.trim().to_ascii_lowercase());
                added_for_app = true;
            }
        let (eff_exe, _) = build_effective_launch_command(app);
        if let Some(file_name) = Path::new(eff_exe.trim())
            .file_name()
            .and_then(|s| s.to_str())
            && !file_name.trim().is_empty() {
                procs.push(file_name.trim().to_ascii_lowercase());
                added_for_app = true;
            }
        if is_folder_workspace_entry(app) {
            procs.push("explorer.exe".to_string());
            added_for_app = true;
        }
        if !added_for_app && !app.aumid.trim().is_empty() {
            has_uwp_without_proc = true;
        }
    }
    (procs, has_uwp_without_proc)
}

struct WorkspaceLaunchSuppressionGuard;

impl WorkspaceLaunchSuppressionGuard {
    fn enter(profile: &WorkspaceProfile) -> Self {
        let (procs, has_uwp_without_proc) = collect_profile_suppression_processes(profile);
        let now = Instant::now();
        // 原子快路径截止时间设为最大可能活跃期 + 宽限期，确保整个启动轮询期间快速命中；退出时精确回写为 now + 2500ms
        let active_horizon = monotonic_ms_now()
            .saturating_add(WORKSPACE_MATCH_TIMEOUT_MS)
            .saturating_add(WORKSPACE_POST_VERIFY_STAGE2_MS)
            .saturating_add(WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS)
            .saturating_add(2000);
        if let Ok(mut guard) = global_launch_suppression().lock() {
            guard.begin_launch(procs, has_uwp_without_proc, now);
            SUPPRESSION_FAST_DEADLINE_MS.store(active_horizon, Ordering::Release);
        }
        Self
    }

    fn register_hwnd(&self, hwnd: HWND, process_name: Option<&str>) {
        if hwnd.0.is_null() {
            return;
        }
        let now = Instant::now();
        if let Ok(mut guard) = global_launch_suppression().lock() {
            guard.register_hwnd(hwnd.0 as isize, process_name, now);
        }
    }
}

impl Drop for WorkspaceLaunchSuppressionGuard {
    fn drop(&mut self) {
        let now = Instant::now();
        let grace = Duration::from_millis(WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS);
        if let Ok(mut guard) = global_launch_suppression().lock() {
            guard.finish_launch(now, grace);
            if guard.active_launches == 0 {
                let deadline_ms =
                    monotonic_ms_now().saturating_add(WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS);
                SUPPRESSION_FAST_DEADLINE_MS.store(deadline_ms, Ordering::Release);
            }
        }
    }
}

/// 供主线程 `EVENT_OBJECT_SHOW` 调用的高速抑制门禁：
/// 非工作区启动期仅做 1 次原子整数读取即刻返回 `false`（零锁、零 Win32 调用）；
/// 启动期 + 2500ms 宽限期内命中被工作区接管的进程或 HWND 返回 `true`，彻底阻止 `rememberLastZone` 与 `centerNewWindows` 抢跑移位缩放！
pub fn is_hwnd_suppressed_by_workspace_launch(hwnd: HWND) -> bool {
    let deadline = SUPPRESSION_FAST_DEADLINE_MS.load(Ordering::Acquire);
    if deadline == 0 {
        return false;
    }
    let now_ms = monotonic_ms_now();
    if now_ms >= deadline {
        // 延迟清理过期状态并重置原子哨兵
        if let Ok(mut guard) = global_launch_suppression().lock() {
            if !guard.is_active(Instant::now()) {
                SUPPRESSION_FAST_DEADLINE_MS.store(0, Ordering::Release);
                return false;
            }
        } else {
            return false;
        }
    }
    let raw = hwnd.0 as isize;
    let (_, proc_name, _) = get_window_process_info(hwnd);
    let now = Instant::now();
    if let Ok(mut guard) = global_launch_suppression().lock() {
        let suppressed = guard.is_suppressed(raw, &proc_name, now);
        if !guard.is_active(now) {
            SUPPRESSION_FAST_DEADLINE_MS.store(0, Ordering::Release);
        }
        suppressed
    } else {
        false
    }
}



struct PlacedWindowVerification {
    hwnd: HWND,
    target_rect: Option<RectI>,
    expected_maximized: bool,
    expected_minimized: bool,
    placed_at: Instant,
    verify_stage: u8, // 0 -> 待 +350ms 复核, 1 -> 待 +850ms 复核, 2 -> 完成
}

fn run_due_post_placement_verifications(
    items: &mut [PlacedWindowVerification],
    now: Instant,
    trace_id: &str,
) {
    let user_dragging = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
    for item in items.iter_mut() {
        if item.verify_stage >= 2 {
            continue;
        }
        let target_delay_ms = if item.verify_stage == 0 {
            WORKSPACE_POST_VERIFY_STAGE1_MS
        } else {
            WORKSPACE_POST_VERIFY_STAGE2_MS
        };
        if now.saturating_duration_since(item.placed_at).as_millis() < target_delay_ms as u128 {
            continue;
        }
        let stage = item.verify_stage + 1;
        item.verify_stage = stage;

        if !unsafe { IsWindow(Some(item.hwnd)).as_bool() } {
            item.verify_stage = 2;
            continue;
        }
        if user_dragging {
            continue;
        }
        let actual_max = unsafe { IsZoomed(item.hwnd).as_bool() };
        let actual_min = unsafe { IsIconic(item.hwnd).as_bool() };
        let actual_rect = if actual_min {
            None
        } else {
            get_window_visual_rect(item.hwnd)
        };
        let correction = evaluate_post_placement_correction(
            item.target_rect,
            item.expected_maximized,
            item.expected_minimized,
            actual_rect,
            actual_max,
            actual_min,
            false,
        );
        match correction {
            PostPlacementCorrection::None => {}
            PostPlacementCorrection::Minimize => {
                unsafe {
                    let _ = ShowWindow(item.hwnd, SW_MINIMIZE);
                }
                wk_info!(
                    trace_id,
                    "workspaces",
                    "re-verified hwnd=0x{:x} stage={} action=minimize",
                    item.hwnd.0 as isize,
                    stage
                );
            }
            PostPlacementCorrection::Maximize => {
                if let Some(rect) = item.target_rect {
                    let _ = place_window_visual_rect(item.hwnd, rect);
                }
                unsafe {
                    let _ = ShowWindow(item.hwnd, SW_MAXIMIZE);
                }
                wk_info!(
                    trace_id,
                    "workspaces",
                    "re-verified hwnd=0x{:x} stage={} action=maximize",
                    item.hwnd.0 as isize,
                    stage
                );
            }
            PostPlacementCorrection::RestoreAndReposition => {
                if let Some(rect) = item.target_rect {
                    let ok = place_window_visual_rect(item.hwnd, rect);
                    wk_info!(
                        trace_id,
                        "workspaces",
                        "re-verified hwnd=0x{:x} stage={} action=reposition ok={} target=({},{},{},{}) actual={:?}",
                        item.hwnd.0 as isize,
                        stage,
                        ok,
                        rect.left,
                        rect.top,
                        rect.right,
                        rect.bottom,
                        actual_rect
                    );
                }
            }
        }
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
    if cfg.features.snap_zones
        && let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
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
        if let Some(ex) = exclude_hwnd
            && w.hwnd == ex {
                continue;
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

        // 最小化/最大化窗优先读取 GetWindowPlacement 还原坐标（换算为屏幕坐标），确保最大化窗还原尺寸也精准保留；
        // 普通自由窗口严格记录真实视觉矩形（DWMWA_EXTENDED_FRAME_BOUNDS）。
        let effective_rect = if w.is_minimized || w.is_maximized {
            let normal_screen = get_window_normal_placement_rect(w.hwnd).and_then(|nr| {
                if let Some(m) = mon_opt {
                    let dx = m.work_rect.left - m.physical_rect.left;
                    let dy = m.work_rect.top - m.physical_rect.top;
                    let shifted = RectI::new(nr.left + dx, nr.top + dy, nr.right + dx, nr.bottom + dy);
                    if shifted.intersect(&m.work_rect).is_some() {
                        Some(shifted)
                    } else if nr.intersect(&m.work_rect).is_some() {
                        Some(nr)
                    } else {
                        None
                    }
                } else {
                    Some(nr)
                }
            });
            normal_screen
                .or_else(|| get_window_visual_rect(w.hwnd))
                .unwrap_or(w.rect)
        } else {
            get_window_visual_rect(w.hwnd).unwrap_or(w.rect)
        };
        let rel_rect = mon_opt
            .and_then(|m| NormalizedWorkRect::from_rect_in_work_area(effective_rect, m.work_rect));

        // 仅当 SnapZones 磁吸分屏已启用且窗口达到严苛贴合（IoU >= 0.94 且四边最大误差 <= 16px）时才绑定槽位；
        // 普通自由摆放窗口绝不因巧合 IoU 被误绑 zone_indices 而被篡改尺寸与位置！
        let mut matched_zones: Vec<usize> = Vec::new();
        if cfg.features.snap_zones && !w.is_minimized && !w.is_maximized
            && let Some(mon) = mon_opt {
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
                    matched_zones = detect_strict_snapped_zone_indices(effective_rect, &zones);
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
                    Some(HWND(ctrl_raw as *mut c_void)),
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
                    Some(HWND(ctrl_raw as *mut c_void)),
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

    // 根因 1 根治：立即进入工作区启动抑制窗口（整个启动编排期 + 结束后 2500ms 宽限期），
    // 阻断 EVENT_OBJECT_SHOW 中的 rememberLastZone 与 centerNewWindows 对工作区窗口的抢跑移位缩放！
    let suppression_guard = WorkspaceLaunchSuppressionGuard::enter(profile);

    let monitors = enumerate_monitors();
    let total = profile.apps.len();
    let mut collapsed_screens = 0usize;
    let mut seen_collapsed_ids: HashSet<String> = HashSet::new();

    // 预检是否有绑定到离线显示器的应用（统计缺屏折叠数，用于右下角原生进度条提示）
    for app in &profile.apps {
        if !app.minimized && !app.monitor_id.trim().is_empty()
            && let Some(m) = match_monitor_with_fallback(
                &app.monitor_id,
                &app.monitor_friendly,
                app.monitor_orientation,
                app.monitor_index,
                &monitors,
            )
                && matches!(
                    m.quality,
                    MonitorMatchQuality::IndexFallback | MonitorMatchQuality::PrimaryFallback
                ) && seen_collapsed_ids.insert(app.monitor_id.to_ascii_lowercase())
                {
                    collapsed_screens += 1;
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
        && let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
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

    // 4. 先安置已经就绪的既有窗口 + 施加场景态置顶与透明度 + 登记二次稳态复核
    let mut placed_count = 0usize;
    let mut verifications: Vec<PlacedWindowVerification> = Vec::with_capacity(total);
    for (idx, maybe_hwnd) in assigned.iter().enumerate() {
        if let Some(hwnd) = *maybe_hwnd {
            let app = &profile.apps[idx];
            suppression_guard.register_hwnd(hwnd, Some(&app.process_name));
            let (ok, desired_rect) =
                apply_workspace_app_placement(hwnd, app, profile, cfg, &monitors);
            if ok {
                placed_count += 1;
                verifications.push(PlacedWindowVerification {
                    hwnd,
                    target_rect: desired_rect,
                    expected_maximized: app.maximized,
                    expected_minimized: app.minimized,
                    placed_at: Instant::now(),
                    verify_stage: 0,
                });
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

    // 5. 最长轮询 8 秒匹配新启动进程出现的主窗口并自动就位（期间交错推进已安置窗口的 +350ms/+850ms 稳态复核）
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
                suppression_guard.register_hwnd(win.hwnd, Some(&win.process_name));
                let (ok, desired_rect) =
                    apply_workspace_app_placement(win.hwnd, app, profile, cfg, &monitors);
                if ok {
                    placed_count += 1;
                    verifications.push(PlacedWindowVerification {
                        hwnd: win.hwnd,
                        target_rect: desired_rect,
                        expected_maximized: app.maximized,
                        expected_minimized: app.minimized,
                        placed_at: Instant::now(),
                        verify_stage: 0,
                    });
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
        run_due_post_placement_verifications(&mut verifications, Instant::now(), trace_id);
    }

    // 6. 根因 3 根治：对所有已安置窗口完成全部 +350ms / +850ms 二次稳态复核补偿（专治 Chrome/Edge/VS Code/Electron 冷启自我复位）
    while verifications.iter().any(|v| v.verify_stage < 2) {
        let now = Instant::now();
        run_due_post_placement_verifications(&mut verifications, now, trace_id);
        if !verifications.iter().any(|v| v.verify_stage < 2) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    drop(suppression_guard);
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
            if let Some(open_dir) = explorer_folders.get(&raw_hwnd)
                && normalize_path_key(open_dir) == target_key {
                    let mut score = 200;
                    if vd_filter.is_on_current_desktop(win.hwnd) {
                        score += 20;
                    }
                    if best_folder.is_none_or(|(bs, _)| score > bs) {
                        best_folder = Some((score, win));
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
        if best.is_none_or(|(b_score, _)| score > b_score) {
            best = Some((score, win));
        }
    }
    best.map(|(_, w)| w)
}


fn apply_workspace_app_placement(
    hwnd: HWND,
    app: &WorkspaceAppEntry,
    profile: &WorkspaceProfile,
    cfg: &WindowKitConfig,
    monitors: &[MonitorInfo],
) -> (bool, Option<RectI>) {
    // 若窗口在其他虚拟桌面，自动迁回当前活动虚拟桌面
    if !is_window_on_current_virtual_desktop(hwnd) {
        let _ = move_window_to_current_virtual_desktop(hwnd);
    }

    if app.minimized {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        return (true, None);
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
    (ok, desired_rect)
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

    #[allow(clippy::too_many_arguments)]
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
        let s = cfg.effective_ui_scale(primary);
        let ratio = if total == 0 {
            1.0
        } else {
            clamp_finite_f32(placed as f32 / total as f32, 0.0, 1.0)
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
        let margin = (18.0 * s).round() as i32;
        let w = ((base_w_dip * s).round() as i32).min((primary.work_rect.width() - margin * 2).max(260));
        let h = ((86.0 * s).round() as i32).min((primary.work_rect.height() - margin * 2).max(64));
        let x = primary.work_rect.right - w - margin;
        let y = primary.work_rect.bottom - h - margin;
        overlay_ui_host().show_or_update_workspace_progress(
            crate::pal::WorkspaceProgressViewState {
                theme: crate::pal::SlintThemeSpec {
                    dark: cfg.is_dark_theme(),
                    accent_hex: cfg.accent_color.clone(),
                    lang,
                    ui_scale: cfg.user_ui_scale_multiplier(primary),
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
            overlay_ui_host().hide_workspace_progress();
        }
    }
}

impl Default for WorkspaceProgressOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WorkspaceProgressOverlay {
    fn drop(&mut self) {
        self.hide_and_destroy();
    }
}
