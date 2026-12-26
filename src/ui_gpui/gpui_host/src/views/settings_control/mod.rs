// ─────────────────────────────────────────────────────────────────────────────
// settings_control/mod.rs — 操控、窗口、搜索与系统增强 10 页专属工作台入口与共享底层辅助
//
// 职责切分：
//   - async_queue.rs       : 私有异步回包队列、窗口拾取与内联录键结果消费
//   - builtin_commands.rs  : 57 项内置命令目录映射与交互式命令选择器
//   - search.rs            : 全局快速搜索设置工作台（索引诊断 / 驱动器 / 排除 / 扩展名）
//   - search_folders.rs    : 网络路径 (UNC / NAS) 与自定义目录索引卡片与辅助
//   - search_integration.rs: CLI / MCP 接入工作台、访问白名单与 Everything IPC 状态卡
//   - search_syntax.rs     : 3 大表全量搜索语法与正则表达式速查手册
//   - gesture_helpers.rs   : 鼠标手势编码解析、冲突检测、摇杆预设与沙盒匹配
//   - gesture_editor.rs    : 鼠标手势新建/编辑悬浮模态窗与规则导入导出
//   - gesture_rules.rs     : 鼠标手势规则 Master-Detail 目标树与规则表
//   - gesture.rs           : 鼠标手势主工作台、外观轨迹预览与防误触避让
//   - trigger_corners.rs   : 屏幕触发角 5 模式交互式显示器工作台
//   - window_manager.rs    : 窗口管理（分屏布局 / 工作区 / 快捷键）工作台
//   - keyboard_remapper.rs : 键盘映射、冲突保护与 CapsLock 超键层工作台
//   - dialog_enhancer.rs   : 文件对话框增强工作台
//   - file_locksmith.rs    : 文件占用解锁诊断工作台
//   - keycast.rs           : 按键回显 3x3 九宫格实时定位工作台
//   - spotlight.rs         : 聚光灯与鼠标特效工作台
//   - remote_boost.rs      : 远程控制增强工作台
// ─────────────────────────────────────────────────────────────────────────────

pub(in self) use std::sync::atomic::Ordering;
pub(in self) use std::sync::{Mutex, OnceLock};
pub(in self) use std::time::Duration;

pub(in self) use gpui_kit::component::button::ButtonVariants;
pub(in self) use gpui_kit::component::scroll::ScrollableElement;
pub(in self) use gpui_kit::component::switch::Switch;
pub(in self) use gpui_kit::component::tooltip::Tooltip;
pub(in self) use gpui_kit::component::{h_flex, v_flex, Disableable, Sizable};
pub(in self) use gpui_kit::prelude::FluentBuilder;
pub(in self) use gpui_kit::{
    div, hsla, px, rgb, AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
pub(in self) use serde_json::{json, Value};
pub(in self) use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
pub(in self) use tools3000_settings_model::{
    builtin_command_label as catalog_builtin_command_label, builtin_content_format_count,
    filter_builtin_commands, is_window_management_command, rocker_quick_actions_for,
    write_dotted_value, BuiltinCmdGroup, RockerActionTemplate, RockerPresetRule,
    RockerScenarioPreset, BUILTIN_CMD_GROUP_ORDER, BUILTIN_COMMANDS, COMMON_APP_PRESETS,
    ROCKER_SCENARIO_PRESETS, SEARCH_CONTENT_FORMAT_CATEGORIES,
};

pub(in self) use super::gesture_studio::{
    paint_sandbox_trail_canvas, recognize_sandbox_stroke, render_gesture_stroke_preview,
    GesturePreviewOptions, GestureSandboxResult, SandboxTrailStyle,
};
pub(in self) use super::settings_modals;
pub(in self) use super::{
    canonical_wm_action, default_demo_snap_layouts, extract_snap_layouts_array, fmt_bilingual,
    format_bytes_human, icon_button, parse_hex_color, resolve_snap_layout_zones, selectable_chip,
    std_button, LazyInputSlot, SettingsAppView, SnapLayoutModel,
};
pub(in self) use crate::assets_icons::lucide_svg;
pub(in self) use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
pub(in self) use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
pub(in self) use crate::ipc_errors::friendly_backend_error;
pub(in self) use crate::theme_bridge::{
    cached_mono_font_family, calibrated_rgb, find_accent_spec, hex_alpha, GpuiPalette,
};
pub(in self) use crate::typography::TypographyExt;
pub(in self) use crate::ui_primitives::{
    aluminum_monitor_mockup, app_icon_badge, calm_dot_badge, compute_monitor_mockup_size,
    elevated_card, entity_chip_remove_btn, flat_divider, floating_shadows,
    format_monitor_aspect_badge, get_cached_process_icon, hotkey_empty_prompt,
    hotkey_recorder_slot, hotkey_recording_prompt, kbd_cap, kbd_combo, kbd_combo_compact,
    micro_tag, notice_banner, pulsing_status_pill, removable_entity_chip,
    removable_entity_chip_custom_icon, segmented_item, segmented_track, status_pill, t3k_btn_icon,
    t3k_input, t3k_textarea, truncated_text_with_tooltip, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD,
    R_CHIP, R_CONTROL,
    R_OVERLAY,
};

mod async_queue;
mod builtin_commands;
mod dialog_enhancer;
mod file_locksmith;
mod gesture;
mod gesture_editor;
mod gesture_helpers;
mod gesture_rules;
mod gesture_shapes;
mod keycast;
mod keyboard_remapper;
mod keyboard_remapper_groups;
mod keyboard_remapper_macro;
mod mouse_remapper;
mod mouse_remapper_editor;
mod remote_boost;
mod search;
mod search_folders;
mod search_integration;
mod search_syntax;
mod spotlight;
mod trigger_corners;
mod trigger_corners_model;
mod trigger_corners_stage;
mod window_manager;
mod wm_layout_preview;
mod wm_layout_support;

pub(super) use wm_layout_support::friendly_snap_layout_name;
pub(super) use gesture_shapes::GestureShapesState;
pub(in crate::views::settings_view) use keyboard_remapper_macro::RemapperMacroUiState;

pub(in self) use builtin_commands::{
    builtin_command_label, resolve_builtin_param_display, MAX_BUILTIN_COMMAND_ID,
};
pub(in self) use gesture_helpers::*;
pub(in self) use remote_boost::{
    normalize_remote_process_name, DEFAULT_REMOTE_CLASSES, DEFAULT_REMOTE_PROCESSES,
};
pub(in self) use search::MAX_CUSTOM_EXCLUDED_PATHS;
#[cfg(test)]
use trigger_corners::{
    format_hotcorner_action_label, parse_hotcorner_action, HotCornerActionKind,
};
#[cfg(test)]
use wm_layout_support::friendly_wm_scope_summary;

/// 支持动态多语言 Tooltip 的扁平删除按钮
fn ctrl_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

/// 轻盈透明托盘式可点击快捷预设：静息态零“框套框”冗余边界，让 3D PBT 实体键帽成为唯一视觉主角，
/// 悬停时柔和浮现微晶高亮框并留足四周呼吸缓冲，彻底防止底部 3D 键壁与柔影被裁切
fn clickable_kbd_preset_pill(
    id: SharedString,
    combo_or_key: &str,
    single_cap: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let hover_bg = pal.accent_soft;
    let hover_border = pal.accent_border;
    div()
        .id(id)
        .px(px(5.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(hsla(0.0, 0.0, 0.0, 0.0))
        .border_1()
        .border_color(hsla(0.0, 0.0, 0.0, 0.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
        .child(if single_cap {
            kbd_cap(combo_or_key, pal).into_any_element()
        } else {
            kbd_combo(combo_or_key, pal).into_any_element()
        })
}

// ═════════════════════════════════════════════════════════════════════════════
// 0. 常量单一事实源 & 局部异步回包队列（零改动 settings_view.rs）
// ═════════════════════════════════════════════════════════════════════════════

static CONTROL_ASYNC_QUEUE: OnceLock<Mutex<Vec<(String, Value)>>> = OnceLock::new();

pub(super) fn push_control_async(tag: impl Into<String>, val: Value, dirty: &super::AsyncWakeFlag) {
    let q = CONTROL_ASYNC_QUEUE.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut guard) = q.lock() {
        guard.push((tag.into(), val));
    }
    dirty.store(true, Ordering::Release);
}


/// 标准化进程名（去引号与目录前缀，小写归一）
pub(super) fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_ascii_lowercase()
}

/// 按分号 / 英文逗号 / 中文逗号 / 换行拆分多个进程名并去重归一
fn parse_multi_process_names(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in raw.split([';', ',', '，', '\r', '\n']) {
        let norm = normalize_exe_name(seg);
        if !norm.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}


/// Windows 路径归一化（去引号、统一反斜杠、去除末尾多余反斜杠但保留根盘符 `C:\`）
fn normalize_windows_path(raw: &str) -> String {
    let mut s = raw.trim();
    while s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s = s[1..s.len() - 1].trim();
    }
    if s.is_empty() {
        return String::new();
    }
    let replaced = s.replace('/', "\\");
    let is_unc = replaced.starts_with("\\\\");
    let mut collapsed = String::with_capacity(replaced.len());
    let mut prev_bs = false;
    for (idx, ch) in replaced.chars().enumerate() {
        if ch == '\\' {
            if is_unc && idx < 2 {
                collapsed.push('\\');
                prev_bs = true;
            } else if !prev_bs {
                collapsed.push('\\');
                prev_bs = true;
            }
        } else {
            collapsed.push(ch);
            prev_bs = false;
        }
    }
    let mut out = collapsed.trim().to_string();
    // 盘符大写归一，如 c:\foo -> C:\foo
    if out.len() >= 2 && out.as_bytes()[1] == b':' {
        if let Some(first) = out.chars().next() {
            if first.is_ascii_alphabetic() {
                out.replace_range(0..1, &first.to_ascii_uppercase().to_string());
            }
        }
    }
    // 根盘符 C: -> C:\；非根路径去掉末尾 \
    if out.len() == 2 && out.as_bytes()[1] == b':' {
        out.push('\\');
    } else if out.len() > 3 && out.ends_with('\\') {
        while out.len() > 3 && out.ends_with('\\') {
            out.pop();
        }
    }
    out
}

/// 解析分号或换行批量粘贴的多条路径
fn parse_multi_windows_paths(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for seg in raw.split([';', '\r', '\n']) {
        let norm = normalize_windows_path(seg);
        if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
            out.push(norm);
        }
    }
    out
}

/// 将归一化后的路径列表重新拼接为分号分隔字符串（兼容 C++ CLI / MCP 协议）
fn join_semicolon_paths(paths: &[String]) -> String {
    paths.join(";")
}

/// 合并排除路径列表（大小写不敏感去重 + 上限保护）
fn merge_excluded_paths(
    existing: &[String],
    candidates: &[String],
    limit: usize,
) -> (Vec<String>, usize, usize, bool) {
    let mut next = existing.to_vec();
    let mut added = 0usize;
    let mut dup = 0usize;
    let mut capped = false;
    for raw in candidates {
        let norm = normalize_windows_path(raw);
        if norm.is_empty() {
            continue;
        }
        if next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            dup += 1;
            continue;
        }
        if next.len() >= limit {
            capped = true;
            break;
        }
        next.push(norm);
        added += 1;
    }
    (next, added, dup, capped)
}

/// 将 Unix 时间戳（兼容秒级或毫秒级）格式化为本地近似可读字符串 YYYY-MM-DD HH:MM
pub(super) fn format_unix_timestamp(ts_raw: i64) -> String {
    if ts_raw <= 0 {
        return String::new();
    }
    let secs = if ts_raw > 10_000_000_000 {
        ts_raw / 1000
    } else {
        ts_raw
    };
    // 采用 UTC+8 本地常用偏移展示，纯整数 Howard Hinnant 历法转换零依赖
    let local_secs = secs.saturating_add(8 * 3600);
    let days = local_secs.div_euclid(86_400);
    let rem = local_secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

/// WCAG 相对亮度高对比反色（用于 Keycast modifierTextColor == "auto" 实时预览）
pub(super) fn contrast_text_hex_for_bg(bg_hex: u32) -> u32 {
    let r = ((bg_hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((bg_hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (bg_hex & 0xFF) as f32 / 255.0;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    if luma > 0.58 {
        0x111827
    } else {
        0xFFFFFF
    }
}

/// 校验是否为系统安全保留快捷键（严禁键盘映射绑定）
fn is_protected_system_combo(raw: &str) -> bool {
    let parts: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return false;
    }
    let has_ctrl = parts.iter().any(|p| p == "ctrl" || p == "control" || p == "lctrl" || p == "rctrl");
    let has_alt = parts.iter().any(|p| p == "alt" || p == "lalt" || p == "ralt");
    let has_win = parts.iter().any(|p| p == "win" || p == "lwin" || p == "rwin" || p == "meta" || p == "super");
    let has_del = parts.iter().any(|p| p == "delete" || p == "del");
    let has_l = parts.iter().any(|p| p == "l");
    (has_ctrl && has_alt && has_del) || (has_win && has_l && parts.len() == 2)
}

/// 判断组合键字符串是否包含至少 1 个修饰键 (Ctrl / Alt / Shift / Win)
fn combo_has_modifier(raw: &str) -> bool {
    let parts: Vec<String> = raw
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().any(|p| {
        matches!(
            p.as_str(),
            "ctrl" | "control" | "lctrl" | "rctrl" | "alt" | "lalt" | "ralt" | "shift" | "lshift"
                | "rshift" | "win" | "lwin" | "rwin" | "meta" | "super"
        )
    })
}

/// 从 `window.getOpenWindows` 返回中去重提取运行中应用进程列表（统一复用全套件过滤 SSOT）
fn unique_running_processes(open_windows: &[Value]) -> Vec<(String, String)> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<(String, String)> = Vec::new();
    for w in open_windows {
        let raw_proc = w
            .get("processName")
            .or_else(|| w.get("exeName"))
            .or_else(|| w.get("exe"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let proc_norm = normalize_exe_name(raw_proc);
        if proc_norm.is_empty() || super::settings_modals::is_tools3000_suite_process(&proc_norm) {
            continue;
        }
        if seen.iter().any(|x| x == &proc_norm) {
            continue;
        }
        let title = w
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        seen.push(proc_norm.clone());
        out.push((proc_norm, title));
        if out.len() >= 14 {
            break;
        }
    }
    out
}


/// 同步一次后端文本值到非受控输入（仅当后端值变化且用户尚未手改时回刷）
fn sync_input_from_backend(
    map: &mut std::collections::HashMap<String, String>,
    key: &str,
    backend_val: &str,
    input: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
    window: &mut Window,
    cx: &mut Context<SettingsAppView>,
) {
    let prev = map.get(key).map(String::as_str).unwrap_or("");
    if prev != backend_val {
        let cur = input.read(cx).value().to_string();
        if cur == prev || (prev.is_empty() && cur.is_empty()) {
            let owned = backend_val.to_string();
            input.update(cx, |s, cx| s.set_value(owned, window, cx));
        }
        map.insert(key.to_string(), backend_val.to_string());
    }
}

/// 同步一次后端多行文本值到非受控 Textarea（仅当后端值变化且用户尚未手改时回刷）
fn sync_textarea_from_backend(
    map: &mut std::collections::HashMap<String, String>,
    key: &str,
    backend_val: &str,
    input: &gpui_kit::Entity<gpui_kit::component::input::TextareaState>,
    window: &mut Window,
    cx: &mut Context<SettingsAppView>,
) {
    let prev = map.get(key).map(String::as_str).unwrap_or("");
    if prev != backend_val {
        let cur = input.read(cx).value().to_string();
        if cur == prev || (prev.is_empty() && cur.is_empty()) {
            let owned = backend_val.to_string();
            input.update(cx, |s, cx| s.set_value(owned, window, cx));
        }
        map.insert(key.to_string(), backend_val.to_string());
    }
}


#[cfg(test)]
mod control_page_tests {
    use super::*;

    #[test]
    fn snap_layout_friendly_names_map_builtin_english_and_preserve_custom() {
        assert_eq!(friendly_snap_layout_name("Priority Grid", 3), "主次三栏");
        assert_eq!(friendly_snap_layout_name("Columns", 2), "左右双列");
        assert_eq!(friendly_snap_layout_name("Columns", 3), "等宽三列");
        assert_eq!(friendly_snap_layout_name("Rows", 2), "上下横排");
        assert_eq!(friendly_snap_layout_name("Grid", 4), "均匀网格");
        assert_eq!(friendly_snap_layout_name("Focus", 3), "聚焦居中");
        assert_eq!(friendly_snap_layout_name("我的代码布局", 2), "我的代码布局");
    }

    #[test]
    fn wm_scope_summary_never_leaks_raw_hardware_display_guid() {
        let monitors = vec![json!({
            "id": "DISPLAY#SDC414D#4&37B76432&0&UID8388688#{E6F07B5F-EE97-4A90-B076-33F57BF4EAA7}",
            "name": "Display 1",
            "width": 3456,
            "height": 2160,
            "isPrimary": true,
        })];
        let vdesktops = vec![json!({
            "id": "{GUID-DESKTOP-01}",
            "name": "常规",
            "isCurrent": true,
        })];

        let summary = friendly_wm_scope_summary(
            &monitors,
            "DISPLAY#SDC414D#4&37B76432&0&UID8388688#{E6F07B5F-EE97-4A90-B076-33F57BF4EAA7}",
            &vdesktops,
            "{GUID-DESKTOP-01}",
            true,
        );
        assert!(summary.contains("Display 1"));
        assert!(summary.contains("主屏"));
        assert!(summary.contains("3456×2160"));
        assert!(summary.contains("常规"));
        assert!(!summary.contains("DISPLAY#"));
        assert!(!summary.contains("UID"));
        assert!(!summary.contains("E6F07B5F"));
        assert!(!summary.contains("{GUID"));
    }

    #[test]
    fn gesture_builtin_action_summary_hides_internal_numeric_command_ids() {
        let domains = std::collections::HashMap::new();
        let action = json!({
            "type": 2,
            "name": "上一个虚拟桌面",
            "builtinCmd": 25,
        });
        let (name, badge, detail) = format_gesture_action_summary(&action, &domains);
        assert_eq!(name, "上一个虚拟桌面");
        assert_eq!(badge, "内置命令");
        assert!(!detail.contains("#25"), "detail should not expose internal numeric ID: {detail}");
    }

    #[test]
    fn gesture_none_action_summary_renders_neutral_disable_badge() {
        let domains = std::collections::HashMap::new();
        let unnamed = json!({
            "type": 5,
            "name": "",
        });
        let (name, badge, detail) = format_gesture_action_summary(&unnamed, &domains);
        assert_eq!(name, "已禁用 · 屏蔽全局");
        assert_eq!(badge, "已禁用 · 屏蔽全局");
        assert!(detail.is_empty());

        let named = json!({
            "type": 5,
            "name": "禁用此手势",
        });
        let (name2, badge2, detail2) = format_gesture_action_summary(&named, &domains);
        assert_eq!(name2, "禁用此手势");
        assert_eq!(badge2, "已禁用 · 屏蔽全局");
        assert!(detail2.is_empty());
    }

    #[test]
    fn gesture_prefix_conflict_only_warns_when_shorter_stroke_uses_instant_execute() {
        let mappings = vec![
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D",
                "action": { "type": 2, "name": "最小化", "builtinCmd": 3 }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D-R",
                "action": { "type": 0, "name": "关闭标签页", "keyStroke": "Ctrl+W" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D-R-D",
                "action": { "type": 2, "name": "屏幕截图", "builtinCmd": 10 }
            }),
        ];

        // 双方都未开启即时触发时，编辑 D-R 不得误报前缀冲突
        let (exact, prefixes) = detect_gesture_conflicts("D-R", &mappings, Some(1), false);
        assert!(exact.is_none());
        assert!(prefixes.is_empty(), "non-instant coexistence must not warn: {prefixes:?}");

        // 若当前编辑的短轨迹 D-R 开启了即时触发，则会抢占更长的 D-R-D，必须精准提示
        let (_, prefixes_when_editing_instant) =
            detect_gesture_conflicts("D-R", &mappings, Some(1), true);
        assert_eq!(prefixes_when_editing_instant.len(), 1);
        assert!(prefixes_when_editing_instant[0].contains("屏幕截图"));

        // 若更短的 D 开启了即时触发，编辑 D-R 时必须精准提示 D 会抢占
        let mut instant_short = mappings.clone();
        instant_short[0]["instantExecute"] = json!(true);
        let (_, prefixes_when_other_instant) =
            detect_gesture_conflicts("D-R", &instant_short, Some(1), false);
        assert_eq!(prefixes_when_other_instant.len(), 1);
        assert!(prefixes_when_other_instant[0].contains("最小化"));

        // 精确重复轨迹无论是否即时触发都必须报红
        let (exact_dup, _) = detect_gesture_conflicts("D-R", &mappings, None, false);
        assert_eq!(exact_dup.as_deref(), Some("关闭标签页"));
    }

    #[test]
    fn builtin_command_picker_count_and_semantic_icons_are_accurate_and_embedded() {
        use gpui_kit::AssetSource as _;
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};

        let active_cmds = filter_builtin_commands("", None);
        assert_eq!(
            SettingsAppView::active_builtin_command_count(),
            active_cmds.len(),
            "active builtin command count must match non-deprecated filtered commands"
        );
        assert_eq!(active_cmds.len(), 61);

        // 锁定屏幕、区域截图、切换虚拟桌面及新增 #51~#62 扩展命令必须使用语义图标而非硬编码闪电 zap
        assert_eq!(SettingsAppView::builtin_command_icon(8), "lock");
        assert_eq!(SettingsAppView::builtin_command_icon(10), "camera");
        assert_eq!(SettingsAppView::builtin_command_icon(24), "volume-x");
        assert_eq!(SettingsAppView::builtin_command_icon(51), "globe");
        assert_eq!(SettingsAppView::builtin_command_icon(52), "sparkles");
        assert_eq!(SettingsAppView::builtin_command_icon(53), "scan-text");
        assert_eq!(SettingsAppView::builtin_command_icon(54), "globe");
        assert_eq!(SettingsAppView::builtin_command_icon(55), "play");
        assert_eq!(SettingsAppView::builtin_command_icon(56), "square-check");
        assert_eq!(SettingsAppView::builtin_command_icon(57), "pencil");
        assert_eq!(SettingsAppView::builtin_command_icon(58), "globe");
        assert_eq!(SettingsAppView::builtin_command_icon(59), "scan-text");
        assert_eq!(SettingsAppView::builtin_command_icon(60), "camera");
        assert_eq!(SettingsAppView::builtin_command_icon(61), "scan-text");
        assert_eq!(SettingsAppView::builtin_command_icon(62), "monitor");

        let mut distinct_icons = std::collections::HashSet::new();
        for cmd in &active_cmds {
            let icon = SettingsAppView::builtin_command_icon(cmd.index);
            assert!(
                icon != "zap",
                "builtin command #{} ({}) must not fall back to misleading generic zap icon",
                cmd.index,
                cmd.label_zh
            );
            distinct_icons.insert(icon);
            let path = t3k_icon_path(icon);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("asset load ok");
            assert!(
                loaded.is_some(),
                "builtin command #{} icon '{}' ({}) missing from Tools3000Assets",
                cmd.index,
                icon,
                path
            );
        }
        assert!(distinct_icons.len() >= 15, "expected rich semantic icon diversity");
    }

    #[test]
    fn running_window_filter_excludes_all_tools3000_suite_processes() {
        let open_windows = vec![
            json!({ "processName": "Tools3000.exe", "title": "Tools3000" }),
            json!({ "processName": "Tools3000_GpuiHost.exe", "title": "Tools3000 设置" }),
            json!({ "processName": "tools3000_windowkit.exe", "title": "WindowKit" }),
            json!({ "processName": "Tools3000_Todo.exe", "title": "To Do" }),
            json!({ "processName": "Tools3000_Viewer.exe", "title": "QuickLook" }),
            json!({ "processName": "chrome.exe", "title": "GitHub - Google Chrome" }),
            json!({ "processName": "Code.exe", "title": "settings.rs - Tools3000 - Visual Studio Code" }),
        ];
        let filtered = unique_running_processes(&open_windows);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].0, "chrome.exe");
        assert_eq!(filtered[1].0, "code.exe");
        assert!(super::super::settings_modals::is_tools3000_suite_process("C:\\Program Files\\Tools3000\\Tools3000_GpuiHost.exe"));
        assert!(!super::super::settings_modals::is_tools3000_suite_process("chrome.exe"));
    }

    #[test]
    fn friendly_app_label_prefers_human_readable_names_over_raw_exe() {
        use super::super::settings_modals::friendly_app_label_for_window;
        assert_eq!(friendly_app_label_for_window("chrome.exe", "Any Tab - Google Chrome"), "Chrome");
        assert_eq!(friendly_app_label_for_window("Code.exe", "main.rs - VS Code"), "VS Code");
        assert_eq!(friendly_app_label_for_window("explorer.exe", "下载"), "文件资源管理器");
        assert_eq!(friendly_app_label_for_window("typora.exe", "README.md - Typora"), "Typora");
        assert_eq!(friendly_app_label_for_window("argus-admin.exe", ""), "Argus-admin");
    }

    #[test]
    fn external_api_semicolon_paths_roundtrip_normalizes_and_deduplicates() {
        let initial = parse_multi_windows_paths("\"d:/Projects/\"; C:\\Secrets; d:\\projects");
        assert_eq!(initial, vec!["D:\\Projects", "C:\\Secrets"]);
        let (merged, added, dup, capped) = merge_excluded_paths(
            &initial,
            &parse_multi_windows_paths("c:/secrets/; E:\\Docs\\"),
            usize::MAX,
        );
        assert_eq!(added, 1);
        assert_eq!(dup, 1);
        assert!(!capped);
        assert_eq!(join_semicolon_paths(&merged), "D:\\Projects;C:\\Secrets;E:\\Docs");
    }

    #[test]
    fn search_content_format_categories_align_with_shared_ssot() {
        assert_eq!(SEARCH_CONTENT_FORMAT_CATEGORIES.len(), 4);
        assert_eq!(builtin_content_format_count(), 155);
    }

    #[test]
    fn default_lua_permissions_match_cpp_lua_engine_exactly() {
        assert_eq!(
            DEFAULT_LUA_PERMISSIONS,
            &[
                "keyboard",
                "mouse",
                "clipboard",
                "window",
                "shell",
                "fs",
                "ui",
                "url",
                "screen",
                "log",
            ]
        );
        // 旧版错拼权限名应被过滤并在全无效时安全回退默认 10 项
        let legacy = json!(["input", "file", "process", "notify", "tools3000"]);
        assert_eq!(extract_lua_permissions(Some(&legacy)), DEFAULT_LUA_PERMISSIONS);
        // 合法子集应无损保留
        let subset = json!(["ui", "clipboard"]);
        assert_eq!(extract_lua_permissions(Some(&subset)), vec!["ui", "clipboard"]);
    }

    #[test]
    fn scope_rule_match_mode_supports_regex_wildcard_exact_and_string_echo() {
        assert_eq!(parse_scope_match_mode(Some(&json!(0))), 0);
        assert_eq!(parse_scope_match_mode(Some(&json!(1))), 1);
        assert_eq!(parse_scope_match_mode(Some(&json!(2))), 2);
        assert_eq!(parse_scope_match_mode(Some(&json!("exact"))), 0);
        assert_eq!(parse_scope_match_mode(Some(&json!("wildcard"))), 1);
        assert_eq!(parse_scope_match_mode(Some(&json!("regex"))), 2);
        assert_eq!(parse_scope_match_mode(Some(&json!("REGEX"))), 2);

        assert_eq!(resolve_scope_match_mode(true, "^(chrome|msedge)\\.exe$", ""), 2);
        assert_eq!(resolve_scope_match_mode(false, "*chrome*.exe", ""), 1);
        assert_eq!(resolve_scope_match_mode(false, "chrome.exe", "Chrome_WidgetWin_?"), 1);
        assert_eq!(resolve_scope_match_mode(false, "chrome.exe", ""), 0);
        assert_eq!(
            resolve_scope_match_mode_with_title(false, "chrome.exe", "", "*YouTube*"),
            1
        );
        assert_eq!(
            resolve_scope_match_mode_with_title(true, "chrome.exe", "", "YouTube|Figma"),
            2
        );
        assert_eq!(
            resolve_scope_match_mode_with_title(false, "chrome.exe", "", "Figma"),
            0
        );
        assert_eq!(sanitize_scope_rule_key_seed("^(chrome|msedge)\\.exe$"), "chrome_msedge_exe");
    }

    #[test]
    fn rocker_gestures_format_cleanly_without_raw_codes_and_detect_exact_conflicts() {
        assert!(is_rocker_gesture_code("RButton+LClick"));
        assert!(is_rocker_gesture_code("LButton+RClick"));
        assert!(is_rocker_gesture_code("RButton+MClick"));
        assert!(!is_rocker_gesture_code("D-R"));
        assert!(!is_rocker_gesture_code("Middle+Click"));

        let (pfx_rl, track_rl) = format_gesture_code_pretty("RButton+LClick");
        assert!(pfx_rl.is_empty());
        assert_eq!(track_rl, "右键+左点");
        assert!(!track_rl.contains("LClick"));

        let (pfx_lr, track_lr) = format_gesture_code_pretty("LButton+RClick");
        assert!(pfx_lr.is_empty());
        assert_eq!(track_lr, "左键+右点");
        assert!(!track_lr.contains("RClick"));

        let (pfx_rm, track_rm) = format_gesture_code_pretty("RButton+MClick");
        assert!(pfx_rm.is_empty());
        assert_eq!(track_rm, "右键+中点");
        assert!(!track_rm.contains("MClick"));

        // set_gesture_code_prefix 对三摇杆无损保留正确按键前缀与大小写
        assert_eq!(
            set_gesture_code_prefix("RButton+MClick", None, None, None),
            "RButton+MClick"
        );
        assert_eq!(
            set_gesture_code_prefix("RButton+LClick", None, None, None),
            "RButton+LClick"
        );
        assert_eq!(
            set_gesture_code_prefix("LButton+RClick", None, None, None),
            "LButton+RClick"
        );

        let mappings = vec![
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "RButton+LClick",
                "action": { "type": 0, "name": "浏览器后退", "keyStroke": "Alt+Left" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "RButton+MClick",
                "action": { "type": 0, "name": "关闭标签页", "keyStroke": "Ctrl+W" }
            }),
        ];
        let (exact, prefixes) = detect_gesture_conflicts("RButton+LClick", &mappings, None, false);
        assert_eq!(exact.as_deref(), Some("浏览器后退"));
        assert!(prefixes.is_empty());

        let (exact_rm, prefixes_rm) =
            detect_gesture_conflicts("RButton+MClick", &mappings, None, false);
        assert_eq!(exact_rm.as_deref(), Some("关闭标签页"));
        assert!(prefixes_rm.is_empty());
    }

    #[test]
    fn rocker_category_filter_is_disjoint_from_right_drag_and_covers_all_three_rockers() {
        for code in ["RButton+LClick", "LButton+RClick", "RButton+MClick"] {
            assert!(gesture_mapping_matches_category(code, "all"));
            assert!(
                gesture_mapping_matches_category(code, "rocker"),
                "{code} must match rocker category"
            );
            assert!(
                !gesture_mapping_matches_category(code, "right"),
                "{code} must not overlap with right-drag category"
            );
            assert!(!gesture_mapping_matches_category(code, "wheel"));
            assert!(!gesture_mapping_matches_category(code, "edge"));
        }

        // 普通右键轨迹属于 right 而非 rocker
        assert!(gesture_mapping_matches_category("D-R", "right"));
        assert!(!gesture_mapping_matches_category("D-R", "rocker"));
        assert!(gesture_mapping_matches_category("Right+WheelUp", "wheel"));
        assert!(!gesture_mapping_matches_category("Right+WheelUp", "rocker"));
        assert!(!gesture_mapping_matches_category("Right+WheelUp", "right"));
    }

    #[test]
    fn rocker_scenario_preset_upsert_preserves_non_rocker_mappings_and_matches_accurately() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        // 校验全部 4 套场景预设图标均已内嵌于 Tools3000Assets
        for preset in ROCKER_SCENARIO_PRESETS {
            let path = t3k_icon_path(preset.icon);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "rocker preset '{}' icon '{}' missing from Tools3000Assets",
                preset.id,
                preset.icon
            );
        }

        // 原始映射包含普通右键手势、边缘手势和 1 条旧摇杆规则
        let initial = vec![
            json!({
                "enabled": true,
                "instantExecute": false,
                "silentToast": false,
                "gestureCode": "D-R",
                "action": { "type": 0, "name": "关闭标签页", "keyStroke": "Ctrl+W" }
            }),
            json!({
                "enabled": true,
                "instantExecute": true,
                "silentToast": true,
                "gestureCode": "RButton+LClick",
                "action": { "type": 0, "name": "旧动作", "keyStroke": "Ctrl+A" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "silentToast": false,
                "gestureCode": "TopEdge+WheelUp",
                "action": { "type": 2, "name": "调高音量", "builtinCmd": 22 }
            }),
        ];

        // 1. 套用「经典导航流」：upsert 现有 RButton+LClick、新增 LButton+RClick & RButton+MClick，非摇杆条目纹丝不动
        let nav = ROCKER_SCENARIO_PRESETS
            .iter()
            .find(|p| p.id == "navigation")
            .expect("navigation preset");
        let (after_nav, has_enabled_nav) =
            apply_rocker_scenario_preset_to_mappings(&initial, nav);
        assert!(has_enabled_nav);
        assert_eq!(after_nav.len(), 5);
        assert_eq!(after_nav[0], initial[0], "non-rocker D-R must remain intact");
        assert_eq!(after_nav[2], initial[2], "non-rocker TopEdge+WheelUp must remain intact");
        assert_eq!(after_nav[1]["gestureCode"], "RButton+LClick");
        assert_eq!(after_nav[1]["action"]["keyStroke"], "Alt+Left");
        assert_eq!(after_nav[1]["instantExecute"], true, "existing per-rule flags preserved");
        assert_eq!(after_nav[1]["silentToast"], true);
        assert!(matches_rocker_scenario_preset(&after_nav, nav));

        // 2. 切换为「零误触单边流」：原地更新 3 个旧摇杆位并同步禁用新增左中摇杆 LButton+MClick，不重复追加，且绑定内置全局搜索 #16
        let right_only = ROCKER_SCENARIO_PRESETS
            .iter()
            .find(|p| p.id == "right_only")
            .expect("right_only preset");
        let (after_ro, has_enabled_ro) =
            apply_rocker_scenario_preset_to_mappings(&after_nav, right_only);
        assert!(has_enabled_ro);
        assert_eq!(after_ro.len(), 6, "upsert must not duplicate existing rocker slots");
        assert_eq!(after_ro[0], initial[0]);
        assert_eq!(after_ro[2], initial[2]);
        assert!(matches_rocker_scenario_preset(&after_ro, right_only));
        assert!(!matches_rocker_scenario_preset(&after_ro, nav));
        let left_rocker = after_ro
            .iter()
            .find(|m| m["gestureCode"] == "LButton+RClick")
            .expect("left rocker entry");
        assert_eq!(left_rocker["enabled"], false);
        let left_mid_rocker = after_ro
            .iter()
            .find(|m| m["gestureCode"] == "LButton+MClick")
            .expect("left-middle rocker entry");
        assert_eq!(left_mid_rocker["enabled"], false);
        let mid_rocker = after_ro
            .iter()
            .find(|m| m["gestureCode"] == "RButton+MClick")
            .expect("mid rocker entry");
        assert_eq!(mid_rocker["action"]["type"], 2);
        assert_eq!(mid_rocker["action"]["builtinCmd"], 16);

        // 3. 停用全部摇杆：仅停用启用的摇杆规则，非摇杆规则继续保持启用
        let (after_dis, disabled_cnt) = disable_all_rocker_mappings(&after_ro);
        assert_eq!(disabled_cnt, 2);
        assert_eq!(after_dis[0]["enabled"], true);
        assert_eq!(after_dis[2]["enabled"], true);
        for m in &after_dis {
            let c = m["gestureCode"].as_str().unwrap_or("");
            if is_rocker_gesture_code(c) {
                assert_eq!(m["enabled"], false);
            }
        }

        // 4. ensure_right_trigger_not_disabled 恢复被关的 right，同时绝不误开 left 拖拽触发
        let trigs = json!({ "right": "disabled", "left": "default" });
        let fixed_trigs = ensure_right_trigger_not_disabled(&trigs);
        assert_eq!(fixed_trigs["right"], "enabled");
        assert_eq!(fixed_trigs["left"], "default");
        let rock_trigs = ensure_trigger_enabled_for_code(&json!({ "left": "default" }), "LButton+RClick");
        assert_eq!(rock_trigs["left"], "default");
    }

    #[test]
    fn send_text_action_summary_normalizes_multiline_and_handles_empty() {
        let domains = std::collections::HashMap::new();
        let action = json!({
            "type": 6,
            "name": "签名回复",
            "text": "Best regards,\nTools3000"
        });
        let (name, badge, detail) = format_gesture_action_summary(&action, &domains);
        assert_eq!(name, "签名回复");
        assert_eq!(badge, "键入文本");
        assert_eq!(detail, "Best regards, ↵ Tools3000");

        let empty_act = json!({ "type": 6, "name": "", "text": "" });
        let (_, badge2, detail2) = format_gesture_action_summary(&empty_act, &domains);
        assert_eq!(badge2, "键入文本");
        assert_eq!(detail2, "未配置文本");
    }

    #[test]
    fn timed_pause_and_ignore_next_status_and_countdown_format_accurately() {
        let now = 1_700_000_000_000u64;
        let dom_sec = json!({ "paused": true, "pauseRemainingSeconds": 860, "ignoreNext": false });
        let (paused, rem, ign) = resolve_gesture_pause_status(Some(&dom_sec), now - 5_000, now);
        assert!(paused);
        assert_eq!(rem, 855);
        assert!(!ign);
        assert_eq!(format_countdown_mmss(860), "剩余 14 分 20 秒");
        assert_eq!(format_countdown_mmss(45), "剩余 45 秒");

        let dom_until = json!({ "paused": true, "pausedUntilMs": now + 90_000 });
        let (p2, rem2, _) = resolve_gesture_pause_status(Some(&dom_until), now, now);
        assert!(p2);
        assert_eq!(rem2, 90);

        let dom_ign = json!({ "paused": false, "ignoreNext": true });
        let (p3, rem3, ign3) = resolve_gesture_pause_status(Some(&dom_ign), now, now);
        assert!(!p3);
        assert_eq!(rem3, 0);
        assert!(ign3);
    }

    #[test]
    fn sandbox_local_match_checks_target_profile_then_falls_back_to_default() {
        let domains = std::collections::HashMap::new();
        let profiles = vec![
            json!({
                "name": "default",
                "mappings": [
                    {
                        "enabled": true,
                        "gestureCode": "D-R",
                        "action": { "type": 0, "name": "关闭标签页", "keyStroke": "Ctrl+W" }
                    }
                ]
            }),
            json!({
                "name": "browser",
                "mappings": [
                    {
                        "enabled": true,
                        "gestureCode": "L",
                        "action": { "type": 0, "name": "后退", "keyStroke": "Alt+Left" }
                    }
                ]
            }),
        ];

        let hit_browser = lookup_local_gesture_match(&profiles, &domains, "browser", "L");
        assert!(hit_browser.matched);
        assert_eq!(hit_browser.action_name, "后退");
        assert_eq!(hit_browser.profile_name, "browser");

        let hit_fallback = lookup_local_gesture_match(&profiles, &domains, "browser", "D-R");
        assert!(hit_fallback.matched);
        assert_eq!(hit_fallback.action_name, "关闭标签页");
        assert_eq!(hit_fallback.profile_name, "default");

        let miss = lookup_local_gesture_match(&profiles, &domains, "browser", "U-R-D");
        assert!(!miss.matched);
        assert_eq!(miss.code, "U-R-D");
    }

    #[test]
    fn hotcorner_action_parser_supports_legacy_and_extended_run_shell_lua_modes() {
        let mut domains = std::collections::HashMap::new();
        domains.insert(
            "hotcorner".to_string(),
            json!({
                "corners": {
                    "topLeft": "builtin:10",
                    "topRight": "keys:Win+Tab",
                    "bottomLeft": "run:C:\\Windows\\notepad.exe",
                    "bottomRight": "shell:wt.exe -w 0"
                },
                "bottomLeftParam": "--new-window"
            }),
        );

        let tl = parse_hotcorner_action(&domains, "topLeft");
        assert_eq!(tl.kind, HotCornerActionKind::Builtin);
        assert_eq!(tl.builtin_idx, 10);

        let tr = parse_hotcorner_action(&domains, "topRight");
        assert_eq!(tr.kind, HotCornerActionKind::Hotkey);
        assert_eq!(tr.hotkey, "Win+Tab");

        let bl = parse_hotcorner_action(&domains, "bottomLeft");
        assert_eq!(bl.kind, HotCornerActionKind::Run);
        assert_eq!(bl.program_path, "C:\\Windows\\notepad.exe");
        assert_eq!(bl.param, "--new-window");
        assert_eq!(format_hotcorner_action_label(&domains, &bl), "启动 · notepad.exe");

        let br = parse_hotcorner_action(&domains, "bottomRight");
        assert_eq!(br.kind, HotCornerActionKind::Shell);
        assert_eq!(br.shell_cmd, "wt.exe -w 0");
        assert!(format_hotcorner_action_label(&domains, &br).contains("wt.exe"));

        domains.insert(
            "hotcorner".to_string(),
            json!({ "corners": { "topLeft": "lua:easy.ui.toast('ok')" } }),
        );
        let lua_act = parse_hotcorner_action(&domains, "topLeft");
        assert_eq!(lua_act.kind, HotCornerActionKind::Lua);
        assert_eq!(lua_act.lua_script, "easy.ui.toast('ok')");
        assert!(format_hotcorner_action_label(&domains, &lua_act).starts_with("Lua · "));
    }

    #[test]
    fn stroke_suffix_modifiers_parse_format_edit_and_avoid_false_conflicts() {
        // 1. split_gesture_suffix 严格区分带轨迹后缀与纯摇杆 / 纯滚轮
        assert_eq!(split_gesture_suffix("U+LCLICK"), ("U", Some("LClick")));
        assert_eq!(split_gesture_suffix("D-R+WHEELUP"), ("D-R", Some("WheelUp")));
        assert_eq!(split_gesture_suffix("U+X1CLICK"), ("U", Some("X1Click")));
        assert_eq!(split_gesture_suffix("LCLICK"), ("LCLICK", None));
        assert_eq!(split_gesture_suffix("RCLICK"), ("RCLICK", None));
        assert_eq!(split_gesture_suffix("MCLICK"), ("MCLICK", None));
        assert_eq!(split_gesture_suffix("WHEELUP"), ("WHEELUP", None));
        assert_eq!(split_gesture_suffix("WHEELDOWN"), ("WHEELDOWN", None));
        assert!(!is_rocker_gesture_code("U+LClick"));
        assert!(!is_rocker_gesture_code("Middle+R+LClick"));

        // 2. format_gesture_code_pretty 零 Emoji 优雅排版
        assert_eq!(format_gesture_code_pretty("U+LClick"), ("".to_string(), "↑ + 左键".to_string()));
        assert_eq!(
            format_gesture_code_pretty("D-R+WheelUp"),
            ("".to_string(), "↓ → + 滚轮上".to_string())
        );
        assert_eq!(
            format_gesture_code_pretty("Middle+R+LClick"),
            ("中键".to_string(), "→ + 左键".to_string())
        );
        assert_eq!(
            format_gesture_code_pretty("U+X1Click"),
            ("".to_string(), "↑ + 侧键X1".to_string())
        );
        assert_eq!(
            format_gesture_code_pretty("TopEdge+Ctrl+U+WheelDown"),
            ("上边缘 + Ctrl".to_string(), "↑ + 滚轮下".to_string())
        );

        // 3. set_gesture_code_suffix 设置 / 替换 / 清除与同键防自叠
        assert_eq!(set_gesture_code_suffix("U", Some("LClick")), "U+LClick");
        assert_eq!(set_gesture_code_suffix("U+LClick", Some("WheelUp")), "U+WheelUp");
        assert_eq!(set_gesture_code_suffix("U+LClick", None), "U");
        // 右键手势禁止叠 +RClick
        assert_eq!(set_gesture_code_suffix("U", Some("RClick")), "U");
        assert!(stroke_suffix_conflicts_with_trigger("right", "RClick"));
        assert!(stroke_suffix_conflicts_with_trigger("middle", "MClick"));
        assert!(stroke_suffix_conflicts_with_trigger("left", "LClick"));
        assert!(stroke_suffix_conflicts_with_trigger("x1", "X1Click"));
        assert!(stroke_suffix_conflicts_with_trigger("x2", "X2Click"));
        assert!(!stroke_suffix_conflicts_with_trigger("right", "LClick"));
        assert!(!stroke_suffix_conflicts_with_trigger("middle", "LClick"));
        assert!(!stroke_suffix_conflicts_with_trigger("middle", "WheelUp"));
        // 非方向轨迹（纯摇杆 / 纯滚轮）不可叠后缀
        assert_eq!(set_gesture_code_suffix("RButton+LClick", Some("WheelUp")), "RButton+LClick");
        assert_eq!(set_gesture_code_suffix("TopEdge+WheelUp", Some("LClick")), "TopEdge+WheelUp");

        // 4. 切换主触发键前缀自动保留兼容后缀、剥离冲突后缀；方向追加/退格保持后缀完整
        assert_eq!(set_gesture_code_prefix("U+LClick", None, Some("middle"), None), "Middle+U+LClick");
        assert_eq!(set_gesture_code_prefix("U+LClick", None, Some("left"), None), "Left+U");
        assert_eq!(set_gesture_code_prefix("U+WheelUp", Some(Some("top")), None, Some("Ctrl")), "TopEdge+Ctrl+U+WheelUp");
        assert_eq!(append_gesture_direction("U+LClick", "R").unwrap(), "U-R+LClick");
        assert_eq!(pop_gesture_direction("U-R+LClick"), "U+LClick");
        assert_eq!(pop_gesture_direction("U+LClick"), "");

        // 5. 冲突检测：U 与 U+LClick 绝不报精确冲突，无 instantExecute 时也绝不误报前缀冲突
        let mappings = vec![
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "U",
                "action": { "type": 0, "name": "复制", "keyStroke": "Ctrl+C" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "U+LClick",
                "action": { "type": 0, "name": "剪切", "keyStroke": "Ctrl+X" }
            }),
            json!({
                "enabled": true,
                "instantExecute": false,
                "gestureCode": "D",
                "action": { "type": 0, "name": "粘贴", "keyStroke": "Ctrl+V" }
            }),
        ];
        let (ex1, pfx1) = detect_gesture_conflicts("U+LClick", &mappings, Some(1), false);
        assert!(ex1.is_none());
        assert!(pfx1.is_empty());

        let (ex2, pfx2) = detect_gesture_conflicts("D+LClick", &mappings, None, false);
        assert!(ex2.is_none());
        assert!(pfx2.is_empty());

        let (ex_dup, _) = detect_gesture_conflicts("U+LClick", &mappings, None, false);
        assert_eq!(ex_dup.as_deref(), Some("剪切"));

        // 无后缀 U 开启 instantExecute 时，应警告其会抢占 U+LClick
        let mut instant_u = mappings.clone();
        instant_u[0]["instantExecute"] = json!(true);
        let (ex3, pfx3) = detect_gesture_conflicts("U+LClick", &instant_u, Some(1), false);
        assert!(ex3.is_none());
        assert_eq!(pfx3.len(), 1);
        assert!(pfx3[0].contains("复制"));

        // 6. 分类筛选（含新增 suffix 末端组合 Tab）、LButton+MClick 格式化重建与触发器依赖推导
        assert!(gesture_mapping_matches_category("U+LClick", "right"));
        assert!(gesture_mapping_matches_category("U+LClick", "suffix"));
        assert!(gesture_mapping_matches_category("U+WheelUp", "suffix"));
        assert!(!gesture_mapping_matches_category("U+LClick", "rocker"));
        assert!(!gesture_mapping_matches_category("U+LClick", "wheel"));
        assert!(gesture_mapping_matches_category("U+WheelUp", "right"));
        assert!(gesture_mapping_matches_category("U+WheelUp", "wheel"));
        assert!(gesture_mapping_matches_category("Middle+R+LClick", "middle"));
        assert!(gesture_mapping_matches_category("LButton+MClick", "rocker"));
        assert!(!gesture_mapping_matches_category("LButton+MClick", "suffix"));
        assert_eq!(rebuild_gesture_code(None, "left", &[], "MCLICK", None), "LButton+MClick");
        assert_eq!(rebuild_gesture_code(None, "right", &[], "MCLICK", None), "RButton+MClick");
        let (_, pretty_lm) = format_gesture_code_pretty("LButton+MClick");
        let (_, pretty_rm) = format_gesture_code_pretty("RButton+MClick");
        assert_ne!(pretty_lm, pretty_rm);
        assert_eq!(gesture_required_trigger_key("U+LClick"), "right");
        assert_eq!(gesture_required_trigger_key("Middle+R+LClick"), "middle");
        assert_eq!(gesture_required_trigger_key("TopEdge+U+WheelUp"), "edge_top_slide");
        assert_eq!(gesture_required_trigger_key("BottomEdge+WheelUp"), "edge_bottom_wheel");
        assert_eq!(gesture_required_trigger_key("TopEdge+WheelUp"), "edge_top_wheel");
        assert_eq!(gesture_required_trigger_key("Middle+U"), "middle");
    }

    #[test]
    fn normalize_prog_run_mode_handles_all_three_states_and_defaults() {
        use super::keyboard_remapper::normalize_prog_run_mode;
        assert_eq!(normalize_prog_run_mode(None), "activate_or_run");
        assert_eq!(normalize_prog_run_mode(Some("")), "activate_or_run");
        assert_eq!(normalize_prog_run_mode(Some("unknown")), "activate_or_run");
        assert_eq!(normalize_prog_run_mode(Some("activate_or_run")), "activate_or_run");
        assert_eq!(normalize_prog_run_mode(Some("toggle_or_run")), "toggle_or_run");
        assert_eq!(normalize_prog_run_mode(Some("always_new")), "always_new");
    }
}
