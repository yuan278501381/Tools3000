//! 录屏准备栏动态枚举（真实可见顶层窗口 Top 20 / 物理显示器 / WASAPI 麦克风）与配置回写助手。
//!
//! 1:1 对照 `main:CaptureDropdownMenu.cpp` 与 `main:PluginEntry.cpp`：
//! - 范围下拉动态列出真实可见顶层窗口（Top 20，选中更新选区与 `record_target_window_hwnd`）
//!   及物理显示器（含主屏标识与分辨率，选中适配全屏选区）；
//! - 麦克风下拉调用 `t3k_capture_record::enumerate_audio_devices()` 列出真实 `eCapture` 设备友好名；
//! - 更多设置补齐「记住默认录后模式（默认进演播室 / 默认直接保存）」持久化回写 `/recording/studioMode`；
//! - 非单次准备栏参数变更即时局部持久化回写 `/recording/*`，单次演播室开关严禁写盘。

use std::ffi::c_void;
use std::mem::size_of;

use serde_json::json;
use t3k_capture_markup::DropdownType;
use t3k_graphics::RectI;
use t3k_screen_selector::ScreenRect;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetCursorPos, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible, SM_CXSCREEN, SM_CYSCREEN,
    WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::popover_types::PopoverHitAction;
use crate::capture::live_window::prefs_io::{
    persist_recording_config_patch, record_format_idx_to_str,
};
use crate::native_win::now_epoch_ms;
use crate::overlay_i18n::OverlayI18n;

#[derive(Debug, Clone)]
pub struct RecordWindowCandidate {
    pub hwnd_raw: usize,
    pub title: String,
    pub rect: RectI,
}

#[derive(Debug, Clone)]
pub struct RecordMonitorCandidate {
    pub index: usize,
    pub label: String,
    pub rect: RectI,
    pub is_primary: bool,
}

#[derive(Debug, Clone)]
pub struct RecordDropdownRowSpec {
    pub label: String,
    pub action: PopoverHitAction,
    pub selected: bool,
    pub has_child: bool,
    pub children: Vec<(String, PopoverHitAction, bool)>,
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

/// 枚举 Z-Order 靠前的真实可见顶层窗口 Top 20（过滤隐身 UWP、工具窗、最小化与自身浮层）。
pub fn enumerate_visible_top_windows(exclude_hwnd_raw: usize) -> Vec<RecordWindowCandidate> {
    struct EnumCtx {
        exclude: usize,
        out: Vec<RecordWindowCandidate>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        if ctx.out.len() >= 20 {
            return BOOL(0);
        }
        let raw = hwnd.0 as usize;
        if raw == 0 || raw == ctx.exclude {
            return BOOL(1);
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            let mut cloaked: u32 = 0;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return BOOL(1);
            }
            let title_len = GetWindowTextLengthW(hwnd);
            if title_len <= 0 {
                return BOOL(1);
            }
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_err() {
                return BOOL(1);
            }
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w < 80 || h < 60 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (title_len as usize + 1).min(256)];
            let got = GetWindowTextW(hwnd, &mut buf);
            if got <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&buf[..got as usize]).trim().to_string();
            if title.is_empty()
                || title.starts_with("Tools3000_")
                || title.eq_ignore_ascii_case("Program Manager")
            {
                return BOOL(1);
            }
            ctx.out.push(RecordWindowCandidate {
                hwnd_raw: raw,
                title: truncate_label(&title, 26),
                rect: RectI::new(rc.left, rc.top, rc.right, rc.bottom),
            });
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        exclude: exclude_hwnd_raw,
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut EnumCtx) as isize));
    }
    ctx.out
}

/// 枚举真实物理显示器列表（含主屏标记与物理分辨率）。
pub fn enumerate_physical_monitors() -> Vec<RecordMonitorCandidate> {
    struct MonCtx {
        raw: Vec<(RectI, bool)>,
    }
    unsafe extern "system" fn mon_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut MonCtx) };
        let mut mi = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, (&mut mi as *mut MONITORINFOEXW).cast()).as_bool() } {
            let r = mi.monitorInfo.rcMonitor;
            let is_primary = (mi.monitorInfo.dwFlags & 1) != 0; // MONITORINFOF_PRIMARY
            ctx.raw.push((RectI::new(r.left, r.top, r.right, r.bottom), is_primary));
        }
        BOOL(1)
    }

    let mut ctx = MonCtx { raw: Vec::new() };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(mon_proc),
            LPARAM((&mut ctx as *mut MonCtx) as isize),
        );
    }
    if ctx.raw.is_empty() {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
        ctx.raw.push((RectI::new(0, 0, sw, sh), true));
    }
    let i18n = OverlayI18n::global();
    ctx.raw
        .into_iter()
        .enumerate()
        .map(|(i, (rect, is_primary))| {
            let tag = if is_primary {
                i18n.tr("主屏", "Primary")
            } else {
                format!("{}", i + 1)
            };
            let label = format!(
                "{} {} ({}x{})",
                i18n.tr("显示器", "Display"),
                tag,
                rect.width(),
                rect.height()
            );
            RecordMonitorCandidate {
                index: i,
                label,
                rect,
                is_primary,
            }
        })
        .collect()
}

/// 获取当前光标所在物理显示器的完整矩形（供快速全屏录屏直录使用）。
pub fn resolve_cursor_monitor_rect() -> RectI {
    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        let r = mi.rcMonitor;
        RectI::new(r.left, r.top, r.right, r.bottom)
    } else {
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
        RectI::new(0, 0, sw, sh)
    }
}

/// 枚举真实 WASAPI `eCapture` 麦克风设备 `(id, friendly_name)` 列表。
pub fn enumerate_capture_mic_devices() -> Vec<(String, String)> {
    t3k_capture_record::enumerate_audio_devices()
        .into_iter()
        .filter(|d| !d.system_audio && !d.id.trim().is_empty())
        .map(|d| (d.id, truncate_label(&d.name, 30)))
        .collect()
}

/// 构建录屏范围下拉菜单（区域 / 独立窗口 Top 20 / 物理显示器全屏）。
pub fn build_record_scope_rows(
    ov: &CaptureOverlayMultiMonitor,
    kind: DropdownType,
) -> Vec<RecordDropdownRowSpec> {
    let i18n = OverlayI18n::global();
    let mut rows = Vec::new();
    let wins = enumerate_visible_top_windows(ov.hwnd_raw);
    let mons = enumerate_physical_monitors();

    if kind == DropdownType::RecordWindowPicker {
        if wins.is_empty() {
            rows.push(RecordDropdownRowSpec {
                label: i18n.tr("暂无可选窗口", "No Capturable Windows"),
                action: PopoverHitAction::DropdownRecordScope(1),
                selected: ov.record_scope_idx == 1,
                has_child: false,
                children: Vec::new(),
            });
        } else {
            for w in wins {
                let sel = ov.record_scope_idx == 1 && ov.record_target_window_hwnd == w.hwnd_raw;
                rows.push(RecordDropdownRowSpec {
                    label: w.title,
                    action: PopoverHitAction::DropdownRecordWindow(
                        w.hwnd_raw,
                        w.rect.left,
                        w.rect.top,
                        w.rect.right,
                        w.rect.bottom,
                    ),
                    selected: sel,
                    has_child: false,
                    children: Vec::new(),
                });
            }
        }
        return rows;
    }

    if kind == DropdownType::RecordMonitorPicker {
        for m in mons {
            let sel = ov.record_scope_idx == 2
                && ov
                    .selector
                    .selection
                    .is_some_and(|s| s.x == m.rect.left && s.y == m.rect.top && s.width == m.rect.width());
            rows.push(RecordDropdownRowSpec {
                label: m.label,
                action: PopoverHitAction::DropdownRecordMonitor(
                    m.rect.left,
                    m.rect.top,
                    m.rect.right,
                    m.rect.bottom,
                ),
                selected: sel,
                has_child: false,
                children: Vec::new(),
            });
        }
        return rows;
    }

    // RecordScopePicker：主菜单项 + 级联窗口/显示器子菜单
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("区域录制", "Region Capture"),
        action: PopoverHitAction::DropdownRecordScope(0),
        selected: ov.record_scope_idx == 0,
        has_child: false,
        children: Vec::new(),
    });

    let win_parent_idx = rows.len();
    let win_children: Vec<(String, PopoverHitAction, bool)> = if wins.is_empty() {
        vec![(
            i18n.tr("当前无可选窗口", "No Available Windows"),
            PopoverHitAction::DropdownRecordScope(1),
            ov.record_scope_idx == 1,
        )]
    } else {
        wins.into_iter()
            .map(|w| {
                let sel = ov.record_scope_idx == 1 && ov.record_target_window_hwnd == w.hwnd_raw;
                (
                    w.title,
                    PopoverHitAction::DropdownRecordWindow(
                        w.hwnd_raw,
                        w.rect.left,
                        w.rect.top,
                        w.rect.right,
                        w.rect.bottom,
                    ),
                    sel,
                )
            })
            .collect()
    };
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("独立窗口录制 (WGC)", "Window Capture (WGC)"),
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx: win_parent_idx,
        },
        selected: ov.record_scope_idx == 1,
        has_child: true,
        children: win_children,
    });

    let mon_parent_idx = rows.len();
    let mon_children: Vec<(String, PopoverHitAction, bool)> = mons
        .into_iter()
        .map(|m| {
            let sel = ov.record_scope_idx == 2
                && ov
                    .selector
                    .selection
                    .is_some_and(|s| s.x == m.rect.left && s.y == m.rect.top && s.width == m.rect.width());
            (
                m.label,
                PopoverHitAction::DropdownRecordMonitor(
                    m.rect.left,
                    m.rect.top,
                    m.rect.right,
                    m.rect.bottom,
                ),
                sel,
            )
        })
        .collect();
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("全屏录制", "Full Screen Capture"),
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx: mon_parent_idx,
        },
        selected: ov.record_scope_idx == 2,
        has_child: true,
        children: mon_children,
    });

    rows
}

/// 构建麦克风设备下拉行（系统默认 + 默认通信 + 真实 `eCapture` WASAPI 麦克风友好名）。
pub fn build_record_mic_rows(ov: &CaptureOverlayMultiMonitor) -> Vec<RecordDropdownRowSpec> {
    let i18n = OverlayI18n::global();
    let cur_id = ov.record_mic_device_id.as_str();
    let mut rows = vec![
        RecordDropdownRowSpec {
            label: i18n.tr("系统默认麦克风", "System Default Microphone"),
            action: PopoverHitAction::DropdownRecordMicSource(
                String::new(),
                i18n.tr("系统默认麦克风", "System Default Microphone"),
            ),
            selected: cur_id.is_empty(),
            has_child: false,
            children: Vec::new(),
        },
        RecordDropdownRowSpec {
            label: i18n.tr("默认通信设备", "Default Communications Device"),
            action: PopoverHitAction::DropdownRecordMicSource(
                "communications".to_string(),
                i18n.tr("默认通信设备", "Default Communications Device"),
            ),
            selected: cur_id == "communications",
            has_child: false,
            children: Vec::new(),
        },
    ];
    for (id, name) in enumerate_capture_mic_devices() {
        let sel = cur_id == id;
        rows.push(RecordDropdownRowSpec {
            label: name.clone(),
            action: PopoverHitAction::DropdownRecordMicSource(id, name),
            selected: sel,
            has_child: false,
            children: Vec::new(),
        });
    }
    rows
}

/// 构建录屏「更多设置」下拉行（含 `#565` 记住默认录后模式 id 50/51 持久化 `/recording/studioMode`）。
pub fn build_record_more_settings_rows(
    ov: &CaptureOverlayMultiMonitor,
) -> Vec<RecordDropdownRowSpec> {
    let i18n = OverlayI18n::global();
    let mut rows = Vec::new();
    let kind = DropdownType::RecordMoreSettings;

    // 0. 记住默认录后模式（id 50 = 默认进入演播室, id 51 = 默认原样直出）
    let mode_idx = rows.len();
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("记住默认录后模式", "Default Post-Record Mode"),
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx: mode_idx,
        },
        selected: false,
        has_child: true,
        children: vec![
            (
                i18n.tr("默认进入演播室", "Open Studio by Default"),
                PopoverHitAction::DropdownRecordMoreSetting(50),
                ov.record_default_studio_mode,
            ),
            (
                i18n.tr("默认原样直接保存", "Direct Save by Default"),
                PopoverHitAction::DropdownRecordMoreSetting(51),
                !ov.record_default_studio_mode,
            ),
        ],
    });

    // 1. 自动运镜模式
    let zoom_idx = rows.len();
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("自动运镜模式", "Auto Zoom Mode"),
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx: zoom_idx,
        },
        selected: false,
        has_child: true,
        children: vec![
            (
                i18n.tr("关闭", "Off"),
                PopoverHitAction::DropdownRecordMoreSetting(100),
                ov.record_zoom_effect_mode == 0,
            ),
            (
                i18n.tr("2D 平滑运镜", "2D Smooth Zoom"),
                PopoverHitAction::DropdownRecordMoreSetting(101),
                ov.record_zoom_effect_mode == 1,
            ),
            (
                i18n.tr("3D 景深运镜", "3D Depth Motion"),
                PopoverHitAction::DropdownRecordMoreSetting(102),
                ov.record_zoom_effect_mode == 2,
            ),
        ],
    });

    // 2. 录制倒计时
    let cd_idx = rows.len();
    rows.push(RecordDropdownRowSpec {
        label: i18n.tr("录制倒计时", "Countdown"),
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx: cd_idx,
        },
        selected: false,
        has_child: true,
        children: vec![
            (
                i18n.tr("无倒计时", "Off"),
                PopoverHitAction::DropdownRecordMoreSetting(200),
                ov.record_countdown_sec == 0,
            ),
            (
                i18n.tr("3 秒", "3 seconds"),
                PopoverHitAction::DropdownRecordMoreSetting(203),
                ov.record_countdown_sec == 3,
            ),
            (
                i18n.tr("5 秒", "5 seconds"),
                PopoverHitAction::DropdownRecordMoreSetting(205),
                ov.record_countdown_sec == 5,
            ),
        ],
    });

    for (id, zh, en, sel) in [
        (301, "隐藏桌面图标", "Hide Desktop Icons", ov.record_hide_desktop_icons),
        (302, "隐藏系统任务栏", "Hide Taskbar", ov.record_hide_taskbar),
        (303, "打字自动运镜", "Auto Zoom on Typing", ov.record_typing_auto_zoom),
        (304, "麦克风人声降噪", "Mic Noise Suppression", ov.record_voice_enhance),
        (305, "仅录目标窗口声音", "Target App Audio Only", ov.record_target_app_audio_only),
        (306, "录完自动复制文件", "Auto Copy File on Finish", ov.record_copy_to_clipboard),
    ] {
        rows.push(RecordDropdownRowSpec {
            label: i18n.tr(zh, en),
            action: PopoverHitAction::DropdownRecordMoreSetting(id),
            selected: sel,
            has_child: false,
            children: Vec::new(),
        });
    }
    rows
}

/// 将选区更新为指定屏幕矩形（同步更新 `selector`、`drag_start`/`drag_end` 与解锁工具栏锚点）。
pub fn apply_overlay_selection_rect(ov: &mut CaptureOverlayMultiMonitor, rect: RectI) {
    let clamped_l = rect.left.clamp(ov.virtual_bounds.left, ov.virtual_bounds.right - 16);
    let clamped_t = rect.top.clamp(ov.virtual_bounds.top, ov.virtual_bounds.bottom - 16);
    let clamped_r = rect.right.clamp(clamped_l + 16, ov.virtual_bounds.right);
    let clamped_b = rect.bottom.clamp(clamped_t + 16, ov.virtual_bounds.bottom);
    let w = (clamped_r - clamped_l).max(16);
    let h = (clamped_b - clamped_t).max(16);
    let _ = ov
        .selector
        .set_selection_clamped(ScreenRect::new(clamped_l, clamped_t, w, h), 4);
    ov.scene.drag_start = (clamped_l, clamped_t);
    ov.scene.drag_end = (clamped_l + w, clamped_t + h);
    ov.scene.lifecycle = t3k_capture_grab::OverlayLifecycleState::Selected;
    ov.locked_toolbar_anchor = None;
}

/// 应用从 `recording.startOverlay` 传入的初始范围预设（`"region"` / `"window"` / `"fullscreen"`）。
pub fn apply_recording_scope_preset(ov: &mut CaptureOverlayMultiMonitor, scope: &str) {
    match scope.trim().to_ascii_lowercase().as_str() {
        "window" | "wgc" => {
            ov.record_scope_idx = 1;
            if let Some(first) = enumerate_visible_top_windows(ov.hwnd_raw).into_iter().next() {
                ov.record_target_window_hwnd = first.hwnd_raw;
                apply_overlay_selection_rect(ov, first.rect);
            }
        }
        "fullscreen" | "full" | "screen" | "monitor" => {
            ov.record_scope_idx = 2;
            ov.record_target_window_hwnd = 0;
            let mon = resolve_cursor_monitor_rect();
            apply_overlay_selection_rect(ov, mon);
        }
        _ => {
            ov.record_scope_idx = 0;
            ov.record_target_window_hwnd = 0;
        }
    }
}

/// 统一处理所有录屏下拉点击动作，并即时持久化非单次配置项至 `/recording/*`。
/// 返回 `true` 表示命中录屏动作并已处理。
pub fn apply_record_dropdown_action(
    ov: &mut CaptureOverlayMultiMonitor,
    action: &PopoverHitAction,
) -> bool {
    let i18n = OverlayI18n::global();
    match action {
        PopoverHitAction::DropdownRecordScope(idx) => {
            ov.record_scope_idx = *idx;
            if *idx == 0 {
                ov.record_target_window_hwnd = 0;
            } else if *idx == 2 {
                ov.record_target_window_hwnd = 0;
                let mon = resolve_cursor_monitor_rect();
                apply_overlay_selection_rect(ov, mon);
            }
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordWindow(hwnd_raw, l, t, r, b) => {
            ov.record_scope_idx = 1;
            ov.record_target_window_hwnd = *hwnd_raw;
            apply_overlay_selection_rect(ov, RectI::new(*l, *t, *r, *b));
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordMonitor(l, t, r, b) => {
            ov.record_scope_idx = 2;
            ov.record_target_window_hwnd = 0;
            apply_overlay_selection_rect(ov, RectI::new(*l, *t, *r, *b));
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordFormat(idx) => {
            ov.record_format_idx = (*idx).min(3);
            let fmt_str = record_format_idx_to_str(ov.record_format_idx);
            if ov.record_format_idx == 3 {
                // GIF 模式自动禁用演播室，但不改写全局默认 /recording/studioMode
                if ov.record_zoom_effect_mode > 0 {
                    ov.record_saved_zoom_effect_mode = ov.record_zoom_effect_mode;
                }
                ov.record_studio_mode = false;
                ov.record_zoom_effect_mode = 0;
                persist_recording_config_patch(&[("/recording/format", json!(fmt_str))]);
            } else {
                ov.record_preferred_video_format_idx = ov.record_format_idx;
                if ov.record_default_studio_mode && !ov.record_studio_mode {
                    ov.record_studio_mode = true;
                    if ov.record_saved_zoom_effect_mode > 0 {
                        ov.record_zoom_effect_mode = ov.record_saved_zoom_effect_mode;
                    }
                }
                persist_recording_config_patch(&[
                    ("/recording/format", json!(fmt_str)),
                    ("/recording/preferredVideoFormat", json!(fmt_str)),
                ]);
            }
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordFps(fps) => {
            ov.record_fps = (*fps).clamp(15, 120);
            persist_recording_config_patch(&[("/recording/fps", json!(ov.record_fps))]);
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordQuality(mbps) => {
            ov.record_bitrate_mbps = (*mbps).clamp(2, 60);
            persist_recording_config_patch(&[("/recording/bitrate", json!(ov.record_bitrate_mbps))]);
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordClickEffect(mode) => {
            match *mode {
                0 => {
                    ov.record_show_click_effects = false;
                    ov.record_zoom_effect_mode = 0;
                }
                1 => {
                    ov.record_show_click_effects = true;
                    ov.record_zoom_effect_mode = 0;
                }
                2 => {
                    if ov.record_format_idx != 3 {
                        ov.record_studio_mode = true;
                        ov.record_zoom_effect_mode = 1;
                        ov.record_saved_zoom_effect_mode = 1;
                    }
                    ov.record_show_click_effects = false;
                }
                _ => {
                    if ov.record_format_idx != 3 {
                        ov.record_studio_mode = true;
                        ov.record_zoom_effect_mode = 1;
                        ov.record_saved_zoom_effect_mode = 1;
                    }
                    ov.record_show_click_effects = true;
                }
            }
            persist_recording_config_patch(&[
                ("/recording/showClickEffects", json!(ov.record_show_click_effects)),
                ("/recording/studioAutoZoom", json!(ov.record_zoom_effect_mode != 0)),
                ("/recording/studioZoomMode", json!(ov.record_zoom_effect_mode)),
            ]);
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordMicSource(id, lbl) => {
            ov.record_mic_device_id = id.clone();
            ov.record_mic_device_label = lbl.clone();
            ov.record_mic = true;
            persist_recording_config_patch(&[
                ("/recording/microphoneDeviceId", json!(id)),
                ("/recording/captureMicrophone", json!(true)),
            ]);
            ov.loupe_toast_text = format!("{}: {}", i18n.tr("麦克风", "Mic"), lbl);
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
            ov.close_all_popups(false);
            true
        }
        PopoverHitAction::DropdownRecordMoreSetting(id) => {
            match *id {
                // #565：记住默认录后模式（持久化回写全局 /recording/studioMode）
                50 => {
                    ov.record_default_studio_mode = true;
                    if ov.record_format_idx != 3 {
                        ov.record_studio_mode = true;
                        if ov.record_saved_zoom_effect_mode > 0 {
                            ov.record_zoom_effect_mode = ov.record_saved_zoom_effect_mode;
                        }
                    }
                    persist_recording_config_patch(&[("/recording/studioMode", json!(true))]);
                    ov.loupe_toast_text = i18n.tr(
                        "已设为默认：录完进入演播室",
                        "Default set: Open Studio after recording",
                    );
                    ov.loupe_toast_until_ms = now_epoch_ms() + 1500;
                }
                51 => {
                    ov.record_default_studio_mode = false;
                    ov.record_studio_mode = false;
                    ov.record_zoom_effect_mode = 0;
                    persist_recording_config_patch(&[("/recording/studioMode", json!(false))]);
                    ov.loupe_toast_text = i18n.tr(
                        "已设为默认：录完直接保存",
                        "Default set: Save directly after recording",
                    );
                    ov.loupe_toast_until_ms = now_epoch_ms() + 1500;
                }
                100..=102 => {
                    let zm = *id - 100;
                    ov.record_zoom_effect_mode = zm;
                    if zm != 0 && ov.record_format_idx != 3 {
                        ov.record_studio_mode = true;
                        ov.record_saved_zoom_effect_mode = zm;
                    }
                    persist_recording_config_patch(&[
                        ("/recording/studioAutoZoom", json!(zm != 0)),
                        ("/recording/studioZoomMode", json!(zm)),
                    ]);
                }
                200 | 203 | 205 => {
                    ov.record_countdown_sec = (*id - 200) as u32;
                    persist_recording_config_patch(&[(
                        "/recording/countdownSeconds",
                        json!(ov.record_countdown_sec),
                    )]);
                }
                301 => {
                    ov.record_hide_desktop_icons = !ov.record_hide_desktop_icons;
                    persist_recording_config_patch(&[(
                        "/recording/hideDesktopIcons",
                        json!(ov.record_hide_desktop_icons),
                    )]);
                }
                302 => {
                    ov.record_hide_taskbar = !ov.record_hide_taskbar;
                    persist_recording_config_patch(&[(
                        "/recording/hideTaskbar",
                        json!(ov.record_hide_taskbar),
                    )]);
                }
                303 => {
                    ov.record_typing_auto_zoom = !ov.record_typing_auto_zoom;
                    persist_recording_config_patch(&[(
                        "/recording/typingAutoZoom",
                        json!(ov.record_typing_auto_zoom),
                    )]);
                }
                304 => {
                    ov.record_voice_enhance = !ov.record_voice_enhance;
                    persist_recording_config_patch(&[(
                        "/recording/voiceEnhance",
                        json!(ov.record_voice_enhance),
                    )]);
                }
                305 => {
                    ov.record_target_app_audio_only = !ov.record_target_app_audio_only;
                    persist_recording_config_patch(&[(
                        "/recording/targetAppAudioOnly",
                        json!(ov.record_target_app_audio_only),
                    )]);
                }
                306 => {
                    ov.record_copy_to_clipboard = !ov.record_copy_to_clipboard;
                    persist_recording_config_patch(&[(
                        "/recording/copyToClipboard",
                        json!(ov.record_copy_to_clipboard),
                    )]);
                }
                _ => {}
            }
            true
        }
        _ => false,
    }
}
