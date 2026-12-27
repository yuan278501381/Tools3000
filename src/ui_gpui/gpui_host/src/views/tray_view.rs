// ─────────────────────────────────────────────────────────────────────────────
// tray_view.rs — Tools3000 原生 GPUI 托盘右键控制中心 (TrayMenuView)
//
// 视觉与体验基准（对标 macOS Control Center × Windows 11 Flyout × Arke）：
//   - 338×560 一屏优雅纯中性浮层（38px 精巧顶栏 + 4×3 无蓝框快控瓷砖 + 2 条扁平 Switch +
//     高频快捷动作流 + 44px 克制中性底栏，常态零溢出、零滚动条、零刺眼大蓝条）；
//   - 完整保留 14 模块实时启停、快捷工具动作流（附真实键帽）、贴图分组管理与二次确认防误触；
//   - 300ms 宽限期后 80ms 外点/失焦自动收起看门狗（豁免任务栏/托盘溢出区）+ Esc 即刻收起。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, rgb, AnyElement, AppContext as _, Bounds, Context, Entity,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::default_active_plugins;
use tools3000_win32_shell::probe_backdrop_capabilities;

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{
    current_surface_material, detect_system_dark_mode, hex_alpha, normalize_accent_id,
    set_current_surface_material, GpuiPalette, SurfaceMaterial,
};
use crate::ui_primitives::{
    animated_popup_enter, flat_divider, floating_shadows, kbd_combo_compact, pill_shadows,
    t3k_button, t3k_input_bare, tools3000_brand_logo, truncated_text_with_tooltip, BTN_H_COMPACT,
    R_CARD, R_CONTROL, R_OVERLAY,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, resize_popup_keeping_bottom_anchor_dip,
    should_auto_dismiss_popup, sync_own_popup_backdrop_by_title,
};

pub const TRAY_WINDOW_TITLE: &str = "Tools3000 托盘菜单";
pub const TRAY_DEFAULT_WIDTH_DIP: f32 = 356.0;
pub const TRAY_DEFAULT_HEIGHT_DIP: f32 = 684.0;
const WATCHDOG_INTERVAL_MS: u64 = 80;
const AUTO_DISMISS_GRACE_MS: u64 = 300;

#[derive(Debug, Clone, Copy)]
struct TrayModuleSpec {
    id: &'static str,
    plugin_id: &'static str,
    aliases: &'static [&'static str],
    label: &'static str,
    label_key: &'static str,
    desc_key: &'static str,
    icon: &'static str,
    wide: bool,
}

const TRAY_MODULES: &[TrayModuleSpec] = &[
    TrayModuleSpec {
        id: "capture",
        plugin_id: "capture",
        aliases: &[],
        label: "截图",
        label_key: "tray.pillCapture",
        desc_key: "tray.pillCaptureFullDesc",
        icon: "camera",
        wide: false,
    },
    TrayModuleSpec {
        id: "clipboard",
        plugin_id: "clipboard",
        aliases: &[],
        label: "剪贴板",
        label_key: "tray.pillClipboard",
        desc_key: "tray.pillClipboardFullDesc",
        icon: "clipboard-list",
        wide: false,
    },
    TrayModuleSpec {
        id: "gesture",
        plugin_id: "gesture",
        aliases: &[],
        label: "手势",
        label_key: "tray.pillGesture",
        desc_key: "tray.pillGestureFullDesc",
        icon: "mouse",
        wide: false,
    },
    TrayModuleSpec {
        id: "text_expander",
        plugin_id: "text_expander",
        aliases: &["textexpander"],
        label: "短语",
        label_key: "tray.pillTextExpander",
        desc_key: "tray.pillTextExpanderFullDesc",
        icon: "text-cursor-input",
        wide: false,
    },
    TrayModuleSpec {
        id: "window_manager",
        plugin_id: "window_manager",
        aliases: &["windowmanager"],
        label: "窗口",
        label_key: "tray.pillWindowManager",
        desc_key: "tray.pillWindowManagerFullDesc",
        icon: "layout-grid",
        wide: false,
    },
    TrayModuleSpec {
        id: "keyboard_remapper",
        plugin_id: "keyboard_remapper",
        aliases: &["keyboardremapper"],
        label: "改键",
        label_key: "tray.pillKeyboardRemapper",
        desc_key: "tray.pillKeyboardRemapperFullDesc",
        icon: "keyboard-remap",
        wide: false,
    },
    TrayModuleSpec {
        id: "search",
        plugin_id: "search",
        aliases: &[],
        label: "搜索",
        label_key: "tray.pillSearch",
        desc_key: "tray.pillSearchFullDesc",
        icon: "search",
        wide: false,
    },
    TrayModuleSpec {
        id: "dialogenhancer",
        plugin_id: "dialogenhancer",
        aliases: &["dialog_enhancer"],
        label: "跳转",
        label_key: "tray.pillDialog",
        desc_key: "tray.pillDialogFullDesc",
        icon: "folder-symlink",
        wide: false,
    },
    TrayModuleSpec {
        id: "file_locksmith",
        plugin_id: "file_locksmith",
        aliases: &["filelocksmith"],
        label: "解锁",
        label_key: "tray.pillFileLocksmith",
        desc_key: "tray.pillFileLocksmithFullDesc",
        icon: "lock-open",
        wide: false,
    },
    TrayModuleSpec {
        id: "quick_look",
        plugin_id: "quick_look",
        aliases: &["quicklook"],
        label: "预览",
        label_key: "tray.pillQuickLook",
        desc_key: "tray.pillQuickLookFullDesc",
        icon: "eye",
        wide: false,
    },
    TrayModuleSpec {
        id: "keycast",
        plugin_id: "keycast",
        aliases: &[],
        label: "回显",
        label_key: "tray.pillKeycast",
        desc_key: "tray.pillKeycastFullDesc",
        icon: "keyboard",
        wide: false,
    },
    TrayModuleSpec {
        id: "spotlight",
        plugin_id: "spotlight",
        aliases: &[],
        label: "特效",
        label_key: "tray.pillSpotlight",
        desc_key: "tray.pillSpotlightFullDesc",
        icon: "sparkles",
        wide: false,
    },
    TrayModuleSpec {
        id: "todo",
        plugin_id: "todo",
        aliases: &[],
        label: "待办清单",
        label_key: "tray.openTodo",
        desc_key: "",
        icon: "square-check",
        wide: true,
    },
    TrayModuleSpec {
        id: "remote_boost",
        plugin_id: "remote_boost",
        aliases: &["remote"],
        label: "远控增强",
        label_key: "tray.pillRemoteBoost",
        desc_key: "tray.pillRemoteBoostFullDesc",
        icon: "cast",
        wide: true,
    },
];

#[derive(Debug, Clone)]
struct TrayShortcuts {
    todo: String,
    screenshot: String,
    delayed_capture: String,
    recording: String,
    screen_annotator: String,
    pin_paste: String,
    pin_undo_close: String,
    translator: String,
    search: String,
    clipboard: String,
    emergency_flush: String,
}

impl Default for TrayShortcuts {
    fn default() -> Self {
        Self {
            todo: String::new(),
            screenshot: String::new(),
            delayed_capture: String::new(),
            recording: String::new(),
            screen_annotator: "Ctrl+Alt+D".to_string(),
            pin_paste: String::new(),
            pin_undo_close: "Shift+F3".to_string(),
            translator: "Alt+Shift+T".to_string(),
            search: String::new(),
            clipboard: String::new(),
            emergency_flush: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct TrayUpdateBanner {
    has_update: bool,
    badge_visible: bool,
    status: String,
    latest_version: String,
    progress: u32,
    ready_to_install: bool,
}

#[derive(Debug, Clone)]
struct TrayPinGroupPresetColor {
    slot: i32,
    hex: u32,
    hex_str: String,
    name: String,
}

const DEFAULT_PIN_GROUP_PRESETS: &[(i32, u32, &str, &str)] = &[
    (0, 0x0EA5E9, "#0EA5E9", "capture.pinColorSapphire"),
    (1, 0x10B981, "#10B981", "capture.pinColorEmerald"),
    (2, 0xF59E0B, "#F59E0B", "capture.pinColorAmber"),
    (3, 0xEC4899, "#EC4899", "capture.pinColorRose"),
    (4, 0x8B5CF6, "#8B5CF6", "capture.pinColorViolet"),
    (5, 0x06B6D4, "#06B6D4", "capture.pinColorCyan"),
    (6, 0xF97316, "#F97316", "capture.pinColorCoral"),
    (7, 0x84CC16, "#84CC16", "capture.pinColorLime"),
    (8, 0x6366F1, "#6366F1", "capture.pinColorIndigo"),
    (9, 0xEF4444, "#EF4444", "capture.pinColorCrimson"),
    (10, 0x14B8A6, "#14B8A6", "capture.pinColorTeal"),
    (11, 0xD946EF, "#D946EF", "capture.pinColorMagenta"),
];

fn default_pin_palette_presets() -> Vec<TrayPinGroupPresetColor> {
    DEFAULT_PIN_GROUP_PRESETS
        .iter()
        .map(|&(slot, hex, hex_str, name_key)| TrayPinGroupPresetColor {
            slot,
            hex,
            hex_str: hex_str.to_string(),
            name: i18n::t_str(name_key),
        })
        .collect()
}

fn localize_pin_color_name(raw_name: &str, hex: u32) -> String {
    match raw_name.trim().to_ascii_lowercase().as_str() {
        "sapphire" | "capture.pincolorsapphire" => return i18n::t_str("capture.pinColorSapphire"),
        "emerald" | "capture.pincoloremerald" => return i18n::t_str("capture.pinColorEmerald"),
        "amber" | "capture.pincoloramber" => return i18n::t_str("capture.pinColorAmber"),
        "rose" | "capture.pincolorrose" => return i18n::t_str("capture.pinColorRose"),
        "violet" | "capture.pincolorviolet" => return i18n::t_str("capture.pinColorViolet"),
        "cyan" | "capture.pincolorcyan" => return i18n::t_str("capture.pinColorCyan"),
        "coral" | "capture.pincolorcoral" => return i18n::t_str("capture.pinColorCoral"),
        "lime" | "capture.pincolorlime" => return i18n::t_str("capture.pinColorLime"),
        "indigo" | "capture.pincolorindigo" => return i18n::t_str("capture.pinColorIndigo"),
        "crimson" | "capture.pincolorcrimson" => return i18n::t_str("capture.pinColorCrimson"),
        "teal" | "capture.pincolorteal" => return i18n::t_str("capture.pinColorTeal"),
        "magenta" | "capture.pincolormagenta" => return i18n::t_str("capture.pinColorMagenta"),
        _ => {}
    }
    for &(_, phex, _, key) in DEFAULT_PIN_GROUP_PRESETS {
        if phex == hex {
            return i18n::t_str(key);
        }
    }
    if raw_name.trim().is_empty() {
        format!("#{hex:06X}")
    } else {
        i18n::tr_zh_str(raw_name.trim())
    }
}

#[derive(Debug, Clone)]
struct TrayPinGroupEntry {
    id: i32,
    count: usize,
    short_label: String,
    full_label: String,
    custom_name: String,
    custom_color_hex: String,
    color_hex: u32,
    has_customization: bool,
}

impl TrayPinGroupEntry {
    fn fallback_for_id(id: i32) -> Self {
        let idx = ((id.max(1) - 1) as usize) % DEFAULT_PIN_GROUP_PRESETS.len();
        let (_, hex, _, name_key) = DEFAULT_PIN_GROUP_PRESETS[idx];
        let color_name = i18n::t_str(name_key);
        Self {
            id,
            count: 0,
            short_label: format!("G{id}"),
            full_label: i18n::tr_zh_fmt_str(
                "分组 {{id}} ({{name}})",
                &[("id", &id.to_string()), ("name", &color_name)],
            ),
            custom_name: String::new(),
            custom_color_hex: String::new(),
            color_hex: hex,
            has_customization: false,
        }
    }

    fn has_custom_meta(&self) -> bool {
        self.has_customization
            || !self.custom_name.trim().is_empty()
            || !self.custom_color_hex.trim().is_empty()
    }
}

#[derive(Debug, Clone)]
struct TrayPinGroupState {
    total_count: usize,
    ungrouped_count: usize,
    active_filter: i32,
    all_hidden: bool,
    next_available_group_id: i32,
    groups: Vec<TrayPinGroupEntry>,
    catalog: Vec<TrayPinGroupEntry>,
    palette_presets: Vec<TrayPinGroupPresetColor>,
}

impl Default for TrayPinGroupState {
    fn default() -> Self {
        Self {
            total_count: 0,
            ungrouped_count: 0,
            active_filter: -1,
            all_hidden: false,
            next_available_group_id: 1,
            groups: Vec::new(),
            catalog: Vec::new(),
            palette_presets: default_pin_palette_presets(),
        }
    }
}

impl TrayPinGroupState {
    fn editable_catalog(&self) -> Vec<TrayPinGroupEntry> {
        if !self.catalog.is_empty() {
            return self.catalog.clone();
        }
        let mut by_id: HashMap<i32, TrayPinGroupEntry> = HashMap::new();
        for id in 1..=6 {
            by_id.insert(id, TrayPinGroupEntry::fallback_for_id(id));
        }
        for grp in &self.groups {
            by_id.insert(grp.id, grp.clone());
        }
        let mut out: Vec<TrayPinGroupEntry> = by_id.into_values().collect();
        out.sort_by_key(|g| g.id);
        out
    }

    fn active_target_entry(&self, editing_group_id: i32) -> TrayPinGroupEntry {
        let target_id = if self.active_filter >= 1 {
            self.active_filter
        } else {
            editing_group_id.max(1)
        };
        if let Some(g) = self.groups.iter().find(|g| g.id == target_id) {
            return g.clone();
        }
        if let Some(g) = self.editable_catalog().into_iter().find(|g| g.id == target_id) {
            return g;
        }
        TrayPinGroupEntry::fallback_for_id(target_id)
    }

    fn resolved_presets(&self) -> Vec<TrayPinGroupPresetColor> {
        if self.palette_presets.is_empty() {
            default_pin_palette_presets()
        } else {
            self.palette_presets.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingPinConfirm {
    CloseGroup(i32),
    CloseAll,
}

enum TrayAsyncPatch {
    Plugins {
        active: HashSet<String>,
        pending_restart: Option<bool>,
    },
    GestureState {
        enabled: bool,
        paused: bool,
    },
    RemoteSettings {
        enabled: bool,
        emergency_shortcut: Option<String>,
    },
    ScreenAnnotatorState {
        enabled: bool,
    },
    GeneralSettings {
        elevated: bool,
        theme: Option<String>,
        accent_color: Option<String>,
        surface_material: Option<String>,
    },
    UpdateState(TrayUpdateBanner),
    Hotkeys(HashMap<String, String>),
    PinGroups(TrayPinGroupState),
    TogglePluginDone {
        id: String,
        aliases: Vec<String>,
        will_enable: bool,
        ok: bool,
        restart_required: bool,
    },
    GestureMutated {
        enabled: Option<bool>,
        paused: Option<bool>,
    },
    RemoteMutated {
        enabled: bool,
    },
    ElevateFinished {
        ok: bool,
    },
}

fn expand_plugin_aliases(id: &str) -> Vec<&'static str> {
    match id {
        "dialogenhancer" | "dialog_enhancer" => vec!["dialogenhancer", "dialog_enhancer"],
        "file_locksmith" | "filelocksmith" => vec!["file_locksmith", "filelocksmith"],
        "remote_boost" | "remote" => vec!["remote_boost", "remote"],
        "text_expander" | "textexpander" => vec!["text_expander", "textexpander"],
        "window_manager" | "windowmanager" => vec!["window_manager", "windowmanager"],
        "keyboard_remapper" | "keyboardremapper" => vec!["keyboard_remapper", "keyboardremapper"],
        "quick_look" | "quicklook" => vec!["quick_look", "quicklook"],
        "capture" => vec!["capture"],
        "clipboard" => vec!["clipboard"],
        "gesture" => vec!["gesture"],
        "search" => vec!["search"],
        "keycast" => vec!["keycast"],
        "spotlight" => vec!["spotlight"],
        "todo" => vec!["todo"],
        _ => Vec::new(),
    }
}

fn format_compact_shortcut(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .split('+')
        .map(|part| {
            let tok = part.trim();
            match tok.to_ascii_lowercase().as_str() {
                "control" => "Ctrl".to_string(),
                // 保留标准协议词 "Backspace"，交由 ui_primitives::kbd_cap_compact 统一渲染实体退格矢量图标 ⌫，绝不输出晦涩缩写 "Bksp"
                "backspace" | "bksp" => "Backspace".to_string(),
                "delete" => "Del".to_string(),
                "escape" => "Esc".to_string(),
                "printscreen" | "snapshot" => "PrtSc".to_string(),
                "pageup" => "PgUp".to_string(),
                "pagedown" => "PgDn".to_string(),
                _ => tok.to_string(),
            }
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("+")
}

fn parse_hex_color(raw: &str, fallback: u32) -> u32 {
    let cleaned = raw.trim().trim_start_matches('#');
    if cleaned.len() == 6 {
        u32::from_str_radix(cleaned, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}

fn parse_update_banner(val: &Value) -> Option<TrayUpdateBanner> {
    let obj = val.as_object()?;
    let has_update_field = obj.get("hasUpdate").and_then(Value::as_bool);
    let badge_field = obj.get("badgeVisible").and_then(Value::as_bool);
    if has_update_field.is_none() && badge_field.is_none() {
        return None;
    }
    let has_update = has_update_field.unwrap_or(false);
    let dismissed = obj.get("dismissed").and_then(Value::as_bool).unwrap_or(false);
    let badge_visible = badge_field.unwrap_or(has_update && !dismissed);
    let status = obj
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("idle")
        .to_string();
    let latest_version = obj
        .get("latestVersion")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let progress = obj
        .get("progress")
        .and_then(Value::as_u64)
        .map(|n| n.min(100) as u32)
        .unwrap_or(0);
    let ready_to_install = obj
        .get("readyToInstall")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(TrayUpdateBanner {
        has_update,
        badge_visible,
        status,
        latest_version,
        progress,
        ready_to_install,
    })
}

fn parse_pin_group_entry(g: &Value) -> Option<TrayPinGroupEntry> {
    let id = g.get("id").and_then(Value::as_i64)? as i32;
    let count = g.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    let custom_name = g
        .get("customName")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let custom_color_hex = g
        .get("customColorHex")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let short_label = if !custom_name.is_empty() {
        custom_name.clone()
    } else {
        g.get("shortLabel")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("G{id}"))
    };
    let idx = ((id.max(1) - 1) as usize) % DEFAULT_PIN_GROUP_PRESETS.len();
    let (_, fallback_hex, _, fallback_name) = DEFAULT_PIN_GROUP_PRESETS[idx];
    let color_hex = g
        .get("colorHex")
        .and_then(Value::as_str)
        .map(|s| parse_hex_color(s, fallback_hex))
        .unwrap_or(fallback_hex);
    let full_label = if !custom_name.is_empty() {
        format!("{custom_name} (#{id})")
    } else {
        let color_name = localize_pin_color_name(fallback_name, color_hex);
        g.get("fullLabel")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| {
                i18n::tr_zh_fmt_str(
                    "分组 {{id}} ({{name}})",
                    &[("id", &id.to_string()), ("name", &color_name)],
                )
            })
    };
    let has_customization = g
        .get("hasCustomization")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || !custom_name.is_empty()
        || !custom_color_hex.is_empty();
    Some(TrayPinGroupEntry {
        id,
        count,
        short_label,
        full_label,
        custom_name,
        custom_color_hex,
        color_hex,
        has_customization,
    })
}

fn parse_pin_group_state(val: &Value) -> TrayPinGroupState {
    let Some(obj) = val.as_object() else {
        return TrayPinGroupState::default();
    };
    let groups = obj
        .get("groups")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_pin_group_entry).collect())
        .unwrap_or_default();
    let catalog = obj
        .get("catalog")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(parse_pin_group_entry).collect())
        .unwrap_or_default();
    let palette_presets = obj
        .get("palettePresets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let raw_hex = p.get("hex").and_then(Value::as_str)?;
                    let fallback = DEFAULT_PIN_GROUP_PRESETS[i % DEFAULT_PIN_GROUP_PRESETS.len()].1;
                    let hex = parse_hex_color(raw_hex, fallback);
                    let slot = p
                        .get("slot")
                        .and_then(Value::as_i64)
                        .unwrap_or(i as i64) as i32;
                    let raw_name = p.get("name").and_then(Value::as_str).unwrap_or("");
                    Some(TrayPinGroupPresetColor {
                        slot,
                        hex,
                        hex_str: format!("#{hex:06X}"),
                        name: localize_pin_color_name(raw_name, hex),
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(default_pin_palette_presets);

    TrayPinGroupState {
        total_count: obj.get("totalCount").and_then(Value::as_u64).unwrap_or(0) as usize,
        ungrouped_count: obj.get("ungroupedCount").and_then(Value::as_u64).unwrap_or(0) as usize,
        active_filter: obj.get("activeFilter").and_then(Value::as_i64).unwrap_or(-1) as i32,
        all_hidden: obj.get("allHidden").and_then(Value::as_bool).unwrap_or(false),
        next_available_group_id: obj
            .get("nextAvailableGroupId")
            .and_then(Value::as_i64)
            .unwrap_or(1) as i32,
        groups,
        catalog,
        palette_presets,
    }
}

#[derive(Clone)]
struct TrayPatchQueue {
    items: Arc<Mutex<Vec<TrayAsyncPatch>>>,
    wake_tx: std::sync::mpsc::Sender<()>,
}

impl TrayPatchQueue {
    fn new() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        (
            Self {
                items: Arc::new(Mutex::new(Vec::new())),
                wake_tx,
            },
            wake_rx,
        )
    }

    fn push(&self, patch: TrayAsyncPatch) {
        if let Ok(mut g) = self.items.lock() {
            g.push(patch);
        }
        let _ = self.wake_tx.send(());
    }

    fn push_batch(&self, patches: Vec<TrayAsyncPatch>) {
        if patches.is_empty() {
            return;
        }
        if let Ok(mut g) = self.items.lock() {
            g.extend(patches);
        }
        let _ = self.wake_tx.send(());
    }

    fn drain_all(&self) -> Vec<TrayAsyncPatch> {
        self.items
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }
}

fn parse_toggle_plugin_response(val: &Value) -> (bool, bool) {
    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
    let restart_required = val
        .get("restartRequired")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    (ok, restart_required)
}

fn parse_plugins_patch(val: &Value) -> Option<TrayAsyncPatch> {
    let arr = val.as_array()?;
    let mut active = HashSet::new();
    let mut has_restart_flag = false;
    let mut any_restart = false;
    for p in arr {
        if let Some(rr) = p.get("restartRequired").and_then(Value::as_bool) {
            has_restart_flag = true;
            if rr {
                any_restart = true;
            }
        }
        let enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let is_active = p.get("active").and_then(Value::as_bool).unwrap_or(false);
        if enabled && is_active
            && let Some(id) = p.get("id").and_then(Value::as_str) {
                active.insert(id.to_string());
                for a in expand_plugin_aliases(id) {
                    active.insert(a.to_string());
                }
            }
    }
    Some(TrayAsyncPatch::Plugins {
        active,
        pending_restart: if has_restart_flag {
            Some(any_restart)
        } else {
            None
        },
    })
}

fn parse_gesture_state_patch(val: &Value) -> Option<TrayAsyncPatch> {
    if !val.is_object() {
        return None;
    }
    let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let paused = val.get("paused").and_then(Value::as_bool).unwrap_or(false);
    Some(TrayAsyncPatch::GestureState { enabled, paused })
}

fn parse_remote_settings_patch(val: &Value) -> Option<TrayAsyncPatch> {
    if !val.is_object() {
        return None;
    }
    let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let sc = val
        .get("emergencyShortcut")
        .and_then(Value::as_str)
        .map(format_compact_shortcut);
    Some(TrayAsyncPatch::RemoteSettings {
        enabled,
        emergency_shortcut: sc,
    })
}

fn parse_screen_annotator_state_patch(val: &Value) -> Option<TrayAsyncPatch> {
    let enabled = val.get("enabled").and_then(Value::as_bool)?;
    Some(TrayAsyncPatch::ScreenAnnotatorState { enabled })
}

fn parse_general_settings_patch(val: &Value) -> Option<TrayAsyncPatch> {
    if !val.is_object() {
        return None;
    }
    let elevated = val.get("elevated").and_then(Value::as_bool).unwrap_or(false);
    let theme = val.get("theme").and_then(Value::as_str).map(String::from);
    let accent_color = val.get("accentColor").and_then(Value::as_str).map(String::from);
    let surface_material = val
        .get("surfaceMaterial")
        .and_then(Value::as_str)
        .map(String::from);
    Some(TrayAsyncPatch::GeneralSettings {
        elevated,
        theme,
        accent_color,
        surface_material,
    })
}

fn parse_hotkeys_patch(val: &Value) -> Option<TrayAsyncPatch> {
    let arr = val.as_array()?;
    let mut map = HashMap::new();
    for item in arr {
        if let (Some(name), Some(sc)) = (
            item.get("name").and_then(Value::as_str),
            item.get("shortcut").and_then(Value::as_str),
        ) {
            map.insert(name.to_string(), format_compact_shortcut(sc));
        }
    }
    Some(TrayAsyncPatch::Hotkeys(map))
}

/// 解析合并批量 RPC `tray.getSnapshot` 回包（1 次 IPC 拿齐托盘首屏全部 7 域状态）。
/// 若后端未实现或返回错误/空壳对象，返回 `None` 触发调用方平滑回退原 7 路独立 RPC。
fn parse_tray_snapshot_patches(val: &Value) -> Option<Vec<TrayAsyncPatch>> {
    let obj = val.as_object()?;
    if obj.get("success").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    if obj
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let has_core_field = obj.contains_key("plugins")
        || obj.contains_key("general")
        || obj.contains_key("hotkeys")
        || obj.contains_key("gestureState")
        || obj.contains_key("updateState")
        || obj.contains_key("pinGroups");
    if !has_core_field {
        return None;
    }

    let mut patches = Vec::with_capacity(7);
    if let Some(p) = obj.get("plugins").and_then(parse_plugins_patch) {
        patches.push(p);
    }
    if let Some(g) = obj.get("gestureState").and_then(parse_gesture_state_patch) {
        patches.push(g);
    }
    if let Some(r) = obj
        .get("remoteSettings")
        .or_else(|| obj.get("remote"))
        .and_then(parse_remote_settings_patch)
    {
        patches.push(r);
    }
    if let Some(general) = obj.get("general").and_then(parse_general_settings_patch) {
        patches.push(general);
    }
    if let Some(upd) = obj.get("updateState").and_then(parse_update_banner) {
        patches.push(TrayAsyncPatch::UpdateState(upd));
    }
    if let Some(hks) = obj.get("hotkeys").and_then(parse_hotkeys_patch) {
        patches.push(hks);
    }
    if let Some(pg) = obj.get("pinGroups").filter(|v| v.is_object()) {
        patches.push(TrayAsyncPatch::PinGroups(parse_pin_group_state(pg)));
    }
    if let Some(sa) = obj
        .get("screenAnnotator")
        .and_then(parse_screen_annotator_state_patch)
    {
        patches.push(sa);
    }
    if patches.is_empty() {
        None
    } else {
        Some(patches)
    }
}

pub struct TrayMenuView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    invoker_dock_hwnd: i64,
    shown_at: Instant,
    show_gen: u64,
    watchdog_gen: u64,

    active_plugins: HashSet<String>,
    gesture_enabled: bool,
    gesture_paused: bool,
    remote_boost_enabled: bool,
    screen_annotator_enabled: bool,
    elevated: bool,
    elevating: bool,
    pending_restart: bool,
    shortcuts: TrayShortcuts,
    update_banner: TrayUpdateBanner,
    pin_groups: TrayPinGroupState,
    pin_expanded: bool,
    pin_customize_open: bool,
    pin_editing_group_id: i32,
    pin_name_input: Entity<InputState>,
    pin_name_synced_group: i32,
    pin_name_synced_server: String,
    pin_name_draft: String,
    pin_skip_blur_commit: bool,
    pending_pin_confirm: Option<PendingPinConfirm>,
    last_synced_height_dip: f32,
    last_synced_scale_bits: u32,
    last_locale_code: String,

    pending_patches: TrayPatchQueue,
    _subscriptions: Vec<Subscription>,
}

impl TrayMenuView {
    pub fn new(
        dark: bool,
        accent: String,
        invoker_dock_hwnd: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pin_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入分组名称..."))
        });

        let mut subs = Vec::new();
        let win_handle = window.window_handle();
        let pin_input_esc = pin_name_input.clone();
        let view_weak_esc = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() == win_handle
                && ev.keystroke.key.eq_ignore_ascii_case("escape")
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.platform
            {
                let input_focused = pin_input_esc.read(cx).focus_handle(cx).is_focused(window);
                if input_focused {
                    let _ = view_weak_esc.update(cx, |this, cx| {
                        this.cancel_pin_name_draft(window, cx);
                    });
                    cx.stop_propagation();
                    return;
                }
                hide_own_window_by_title(TRAY_WINDOW_TITLE);
                cx.stop_propagation();
            }
        }));

        subs.push(cx.subscribe_in(
            &pin_name_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.pin_name_draft = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.commit_pin_name_draft(window, cx);
                }
                InputEvent::Blur => {
                    if this.pin_skip_blur_commit {
                        this.pin_skip_blur_commit = false;
                        return;
                    }
                    this.commit_pin_name_draft(window, cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && crate::window_shell::sync_window_color_and_scale_on_event(TRAY_WINDOW_TITLE, this.dark, &this.accent, window, cx) {
                cx.notify();
            }
        }));

        let mut init_pin_groups = TrayPinGroupState::default();
        let mut init_pin_expanded = false;
        let mut init_pin_customize_open = false;
        if !is_ipc_connected() {
            let expand_preview = std::env::args().any(|a| a == "--tray-pin-expanded");
            let style_preview = std::env::args().any(|a| a == "--tray-pin-style");
            if expand_preview || style_preview {
                init_pin_expanded = true;
                init_pin_customize_open = style_preview;
                init_pin_groups = parse_pin_group_state(&json!({
                    "totalCount": if style_preview { 3 } else { 0 },
                    "ungroupedCount": 0,
                    "activeFilter": if style_preview { 1 } else { -1 },
                    "allHidden": false,
                    "nextAvailableGroupId": 2,
                    "groups": [
                        { "id": 1, "count": if style_preview { 2 } else { 0 }, "shortLabel": "G1", "colorHex": "#0EA5E9" },
                        { "id": 6, "count": if style_preview { 1 } else { 0 }, "shortLabel": "G6", "colorHex": "#06B6D4" }
                    ]
                }));
            }
        }

        let (pending_patches, patch_wake_rx) = TrayPatchQueue::new();
        {
            let rx_shared = Arc::new(Mutex::new(patch_wake_rx));
            cx.spawn(async move |this, cx| loop {
                let rx_bg = rx_shared.clone();
                let woken = cx
                    .background_executor()
                    .spawn(async move {
                        let Ok(guard) = rx_bg.lock() else {
                            return false;
                        };
                        if guard.recv().is_err() {
                            return false;
                        }
                        while guard.try_recv().is_ok() {}
                        true
                    })
                    .await;
                if !woken {
                    break;
                }
                let ok = this
                    .update(cx, |view, cx| {
                        if view.drain_patches() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            })
            .detach();
        }

        let mut view = Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            invoker_dock_hwnd,
            shown_at: Instant::now(),
            show_gen: 1,
            watchdog_gen: 0,
            active_plugins: default_active_plugins(),
            gesture_enabled: true,
            gesture_paused: false,
            remote_boost_enabled: true,
            screen_annotator_enabled: true,
            elevated: false,
            elevating: false,
            pending_restart: false,
            shortcuts: TrayShortcuts::default(),
            update_banner: TrayUpdateBanner::default(),
            pin_groups: init_pin_groups,
            pin_expanded: init_pin_expanded,
            pin_customize_open: init_pin_customize_open,
            pin_editing_group_id: 1,
            pin_name_input,
            pin_name_synced_group: -1,
            pin_name_synced_server: String::new(),
            pin_name_draft: String::new(),
            pin_skip_blur_commit: false,
            pending_pin_confirm: None,
            last_synced_height_dip: TRAY_DEFAULT_HEIGHT_DIP,
            last_synced_scale_bits: crate::typography::current_ui_scale_factor().to_bits(),
            last_locale_code: i18n::locale_code(),
            pending_patches,
            _subscriptions: subs,
        };
        view.on_shown(invoker_dock_hwnd, cx);
        view
    }

    /// 精确计算当前托盘菜单所需逻辑高度 (DIP)，驱动贴底向上无缝动态伸展，零截断零跳动
    pub fn desired_height_dip(&self) -> f32 {
        let capture_active = self.active_plugins.contains("capture");
        let search_active = self.active_plugins.contains("search");
        let clipboard_active = self.active_plugins.contains("clipboard");
        let todo_active = self.active_plugins.contains("todo");

        let mut h = if probe_backdrop_capabilities().supports_win11_backdrop {
            18.0
        } else {
            20.0
        }; // 外壳 padding (9*2) + 非 Win11 软件边框 (2)
        h += 30.0; // 顶栏
        if self.update_banner.badge_visible
            || (self.update_banner.has_update && self.update_banner.ready_to_install)
        {
            h += 54.0;
        }
        if self.pending_restart {
            h += 42.0;
        }

        // Bento 控制舱：4 行 3 列 (4*29 + 3*4 = 128) + 1 行 2 列 (gap 4 + 30 = 34) + 槽内边距与边框 11 + 下间距 6
        h += 179.0;

        // 快捷动作列表
        let mut action_rows = 1usize; // 偏好设置
        if todo_active {
            action_rows += 1;
        }
        if capture_active {
            action_rows += 6;
        }
        if self.screen_annotator_enabled {
            action_rows += 1;
        }
        if search_active {
            action_rows += 1;
        }
        if clipboard_active {
            action_rows += 1;
        }
        if self.remote_boost_enabled {
            action_rows += 1;
        }
        h += 4.0 + (action_rows as f32) * 28.5 + (action_rows.saturating_sub(1) as f32) * 1.5;

        // 贴图与分组 Bento 抽屉
        if capture_active {
            h += 5.0; // 顶部分隔线
            h += 43.0; // 收起态 Bento 外框 + 触发头
            if self.pin_expanded {
                let st = &self.pin_groups;
                let has_any = st.total_count > 0 || !st.groups.is_empty();
                let is_group_selected = st.active_filter >= 1;
                let show_meta_editor = is_group_selected || self.pin_customize_open;

                h += 41.0; // 抽屉顶边分隔 + 内边距 + 顶部工具条（提示 + 样式 + 新建分组）
                if has_any {
                    let chip_count = 1
                        + st.groups.len()
                        + usize::from(st.ungrouped_count > 0 || st.active_filter == 0);
                    let chip_rows = chip_count.div_ceil(4).clamp(1, 4);
                    h += (chip_rows as f32) * 27.0 + 4.0;
                }
                if show_meta_editor {
                    h += 10.0; // 分隔线与留白
                    if !is_group_selected {
                        let cat_len = st.editable_catalog().len().max(6);
                        let target_rows = cat_len.div_ceil(6).clamp(1, 2);
                        h += (target_rows as f32) * 25.0 + 4.0;
                    }
                    h += 32.0; // #id + 名称输入框 + 保存/重置按钮
                    h += 24.0; // 12 色预设圆点色板
                }
                if is_group_selected {
                    h += 33.0; // 整理本组 / 解散分组 / 关闭本组
                }
                if st.total_count > 0 {
                    h += 33.0; // 整理全部 / 隐藏全部 / 关闭全部
                }
                if self.pending_pin_confirm.is_some() {
                    h += 38.0; // 二次确认警示条
                }
            }
        }

        // 底栏（权限 + 退出）+ 抗舍入防滚动条余量
        h += 43.0 + 2.0;
        h.ceil()
    }

    fn maybe_sync_tray_height(&mut self, cx: &mut Context<Self>) {
        let target_h = self.desired_height_dip();
        let cur_scale_bits = crate::typography::current_ui_scale_factor().to_bits();
        if (target_h - self.last_synced_height_dip).abs() < 2.0
            && cur_scale_bits == self.last_synced_scale_bits
        {
            return;
        }
        self.last_synced_height_dip = target_h;
        self.last_synced_scale_bits = cur_scale_bits;
        // 延后至下一事件循环执行贴底向上调高，严禁在 render/on_click 借用内同步触发 WM_SIZE 重入
        cx.spawn(async move |_, _| {
            resize_popup_keeping_bottom_anchor_dip(
                TRAY_WINDOW_TITLE,
                TRAY_DEFAULT_WIDTH_DIP,
                target_h,
            );
        })
        .detach();
    }

    fn sync_pin_name_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur_locale = i18n::locale_code();
        let locale_changed = self.last_locale_code != cur_locale;
        if locale_changed {
            self.last_locale_code = cur_locale;
        }
        let target = self.pin_groups.active_target_entry(self.pin_editing_group_id);
        let server_name = target.custom_name.clone();
        if locale_changed
            || self.pin_name_synced_group != target.id
            || self.pin_name_synced_server != server_name
        {
            self.pin_name_synced_group = target.id;
            self.pin_name_synced_server = server_name.clone();
            self.pin_name_draft = server_name.clone();
            let placeholder = i18n::tf(
                "tray.pinGroupNamePlaceholder",
                &[("id", &target.id.to_string())],
            );
            self.pin_name_input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
                state.set_value(server_name, window, cx);
            });
        }
    }

    fn commit_pin_name_draft(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let target = self.pin_groups.active_target_entry(self.pin_editing_group_id);
        let trimmed: String = self.pin_name_draft.trim().chars().take(24).collect();
        let prev = target.custom_name.trim().to_string();
        if trimmed == prev {
            return;
        }
        self.pin_name_synced_server = trimmed.clone();
        self.pin_name_draft = trimmed.clone();
        self.send_pin_group_control(
            json!({
                "updateGroupMeta": {
                    "id": target.id,
                    "name": trimmed,
                }
            }),
            cx,
        );
    }

    fn cancel_pin_name_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.pin_groups.active_target_entry(self.pin_editing_group_id);
        let server_name = target.custom_name.clone();
        self.pin_skip_blur_commit = true;
        self.pin_name_draft = server_name.clone();
        self.pin_name_input.update(cx, |state, cx| {
            state.set_value(server_name, window, cx);
        });
        window.blur(cx);
        cx.notify();
    }

    fn select_pin_group_color(&mut self, group_id: i32, hex_str: &str, cx: &mut Context<Self>) {
        let normalized = hex_str.trim().to_ascii_uppercase();
        let target = self.pin_groups.active_target_entry(group_id);
        if format!("#{:06X}", target.color_hex) == normalized {
            return;
        }
        self.send_pin_group_control(
            json!({
                "updateGroupMeta": {
                    "id": group_id,
                    "colorHex": normalized,
                }
            }),
            cx,
        );
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        let _ = sync_own_popup_backdrop_by_title(TRAY_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    pub fn on_shown(&mut self, invoker_dock_hwnd: i64, cx: &mut Context<Self>) {
        self.invoker_dock_hwnd = invoker_dock_hwnd;
        self.shown_at = Instant::now();
        self.show_gen = self.show_gen.wrapping_add(1);
        self.pending_pin_confirm = None;
        self.refresh_from_ipc(cx);
        self.start_auto_dismiss_watchdog(cx);
        cx.notify();
    }

    /// 处理主进程推送的实时事件（若宿主路由层转发 HostEvent 可直接同步）
    pub fn handle_host_event(&mut self, event: &str, payload: &Value, cx: &mut Context<Self>) {
        match event {
            "update.state" => {
                if let Some(banner) = parse_update_banner(payload) {
                    self.update_banner = banner;
                    cx.notify();
                }
            }
            "pin:groupsChanged" => {
                self.pin_groups = parse_pin_group_state(payload);
                if self.pin_groups.total_count == 0 {
                    self.pending_pin_confirm = None;
                }
                cx.notify();
            }
            "gesture:stateChanged" | "gesture.stateChanged" => {
                if let Some(en) = payload.get("enabled").and_then(Value::as_bool) {
                    self.gesture_enabled = en;
                }
                if let Some(pa) = payload.get("paused").and_then(Value::as_bool) {
                    self.gesture_paused = pa;
                }
                cx.notify();
            }
            "remote:stateChanged" => {
                if let Some(en) = payload.get("enabled").and_then(Value::as_bool) {
                    self.remote_boost_enabled = en;
                    if en {
                        self.active_plugins.insert("remote_boost".into());
                        self.active_plugins.insert("remote".into());
                    } else {
                        self.active_plugins.remove("remote_boost");
                        self.active_plugins.remove("remote");
                    }
                    cx.notify();
                }
            }
            "screenAnnotator:stateChanged" => {
                if let Some(en) = payload.get("enabled").and_then(Value::as_bool) {
                    self.screen_annotator_enabled = en;
                    cx.notify();
                }
            }
            "plugins:changed" => {
                if payload
                    .get("restartRequired")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    self.pending_restart = true;
                }
                if let (Some(id), Some(enabled)) = (
                    payload.get("id").and_then(Value::as_str),
                    payload.get("enabled").and_then(Value::as_bool),
                ) {
                    let aliases = expand_plugin_aliases(id);
                    if enabled {
                        self.active_plugins.insert(id.to_string());
                        for a in aliases {
                            self.active_plugins.insert(a.to_string());
                        }
                    } else {
                        self.active_plugins.remove(id);
                        for a in aliases {
                            self.active_plugins.remove(a);
                        }
                    }
                    if id == "remote_boost" || id == "remote" {
                        self.remote_boost_enabled = enabled;
                    }
                    if id == "gesture" {
                        self.gesture_enabled = enabled;
                        self.gesture_paused = false;
                    }
                    cx.notify();
                } else {
                    self.refresh_from_ipc(cx);
                }
            }
            _ => {}
        }
    }

    fn start_auto_dismiss_watchdog(&mut self, cx: &mut Context<Self>) {
        // 独立 --standalone=tray 预览模式无宿主托盘焦点接力，保留 Esc 关闭但不因失焦 300ms 自藏
        if !is_ipc_connected() {
            return;
        }
        self.watchdog_gen = self.watchdog_gen.wrapping_add(1);
        let my_gen = self.watchdog_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(WATCHDOG_INTERVAL_MS))
                .await;
            let mut should_continue = false;
            let ok = this
                .update(cx, |view, cx| {
                    if view.watchdog_gen != my_gen {
                        return;
                    }
                    if view.drain_patches() {
                        cx.notify();
                    }
                    if !is_own_window_visible(TRAY_WINDOW_TITLE) {
                        return;
                    }
                    if view.shown_at.elapsed() >= Duration::from_millis(AUTO_DISMISS_GRACE_MS)
                        && should_auto_dismiss_popup(TRAY_WINDOW_TITLE, view.invoker_dock_hwnd)
                    {
                        hide_own_window_by_title(TRAY_WINDOW_TITLE);
                        return;
                    }
                    should_continue = true;
                })
                .is_ok();
            if !ok || !should_continue {
                break;
            }
        })
        .detach();
    }

    fn push_patch(queue: &TrayPatchQueue, patch: TrayAsyncPatch) {
        queue.push(patch);
    }

    /// 兼容已有调用点：已全面升级为 `TrayPatchQueue` 零轮询事件驱动通道，入队 <0.1ms 瞬间唤醒主线程。
    fn schedule_patch_drain(&self, _cx: &mut Context<Self>) {}

    fn drain_patches(&mut self) -> bool {
        let patches = self.pending_patches.drain_all();
        if patches.is_empty() {
            return false;
        }
        for patch in patches {
            match patch {
                TrayAsyncPatch::Plugins {
                    active,
                    pending_restart,
                } => {
                    self.active_plugins = active;
                    if let Some(pr) = pending_restart {
                        self.pending_restart = pr;
                    }
                    if !self.active_plugins.contains("gesture") {
                        self.gesture_enabled = false;
                        self.gesture_paused = false;
                    }
                    if !self.active_plugins.contains("capture") {
                        self.pin_groups = TrayPinGroupState::default();
                    }
                }
                TrayAsyncPatch::GestureState { enabled, paused } => {
                    self.gesture_enabled = enabled;
                    self.gesture_paused = paused;
                }
                TrayAsyncPatch::RemoteSettings {
                    enabled,
                    emergency_shortcut,
                } => {
                    self.remote_boost_enabled = enabled;
                    if let Some(sc) = emergency_shortcut {
                        self.shortcuts.emergency_flush = sc;
                    }
                }
                TrayAsyncPatch::ScreenAnnotatorState { enabled } => {
                    self.screen_annotator_enabled = enabled;
                }
                TrayAsyncPatch::GeneralSettings {
                    elevated,
                    theme,
                    accent_color,
                    surface_material,
                } => {
                    self.elevated = elevated;
                    self.elevating = false;
                    let mut need_backdrop_sync = false;
                    if let Some(th) = theme {
                        self.dark = match th.as_str() {
                            "dark" => true,
                            "light" => false,
                            _ => detect_system_dark_mode(),
                        };
                        need_backdrop_sync = true;
                    }
                    if let Some(ac) = accent_color
                        && !ac.trim().is_empty() {
                            self.accent = normalize_accent_id(&ac).to_string();
                        }
                    if let Some(mat) = surface_material {
                        let parsed = SurfaceMaterial::from_id(&mat);
                        self.surface_material = parsed;
                        set_current_surface_material(parsed);
                        need_backdrop_sync = true;
                    }
                    if need_backdrop_sync {
                        let _ = sync_own_popup_backdrop_by_title(
                            TRAY_WINDOW_TITLE,
                            self.dark,
                            self.surface_material,
                        );
                    }
                }
                TrayAsyncPatch::UpdateState(banner) => {
                    self.update_banner = banner;
                }
                TrayAsyncPatch::Hotkeys(map) => {
                    if let Some(s) = map.get("Open To Do") {
                        self.shortcuts.todo = s.clone();
                    }
                    if let Some(s) = map.get("Screenshot") {
                        self.shortcuts.screenshot = s.clone();
                    }
                    if let Some(s) = map.get("Delayed Capture") {
                        self.shortcuts.delayed_capture = s.clone();
                    }
                    if let Some(s) = map.get("Record") {
                        self.shortcuts.recording = s.clone();
                    }
                    if let Some(s) = map.get("Toggle Screen Annotator") {
                        self.shortcuts.screen_annotator = s.clone();
                    }
                    if let Some(s) = map.get("Pin Paste") {
                        self.shortcuts.pin_paste = s.clone();
                    }
                    if let Some(s) = map.get("Pin Undo Close") {
                        self.shortcuts.pin_undo_close = s.clone();
                    }
                    if let Some(s) = map.get("Open Translator") {
                        self.shortcuts.translator = s.clone();
                    }
                    if let Some(s) = map.get("Toggle Search") {
                        self.shortcuts.search = s.clone();
                    }
                    if let Some(s) = map.get("Toggle Clipboard") {
                        self.shortcuts.clipboard = s.clone();
                    }
                }
                TrayAsyncPatch::PinGroups(state) => {
                    self.pin_groups = state;
                    if self.pin_groups.total_count == 0 {
                        self.pending_pin_confirm = None;
                    }
                }
                TrayAsyncPatch::TogglePluginDone {
                    id,
                    aliases,
                    will_enable,
                    ok,
                    restart_required,
                } => {
                    if restart_required {
                        self.pending_restart = true;
                    }
                    if !ok {
                        // 失败回滚乐观更新
                        if will_enable {
                            self.active_plugins.remove(&id);
                            for a in &aliases {
                                self.active_plugins.remove(a);
                            }
                        } else {
                            self.active_plugins.insert(id);
                            for a in aliases {
                                self.active_plugins.insert(a);
                            }
                        }
                    }
                }
                TrayAsyncPatch::GestureMutated { enabled, paused } => {
                    if let Some(e) = enabled {
                        self.gesture_enabled = e;
                    }
                    if let Some(p) = paused {
                        self.gesture_paused = p;
                    }
                }
                TrayAsyncPatch::RemoteMutated { enabled } => {
                    self.remote_boost_enabled = enabled;
                    if enabled {
                        self.active_plugins.insert("remote_boost".into());
                        self.active_plugins.insert("remote".into());
                    } else {
                        self.active_plugins.remove("remote_boost");
                        self.active_plugins.remove("remote");
                    }
                }
                TrayAsyncPatch::ElevateFinished { ok } => {
                    if !ok {
                        self.elevating = false;
                    }
                }
            }
        }
        true
    }

    /// 兼容旧版后端的 7 路独立 RPC 回退刷新路径
    fn refresh_from_ipc_legacy(q: TrayPatchQueue) {
        let q1 = q.clone();
        call_rpc("tray", "plugins.getAll", json!({}), move |val| {
            if let Some(patch) = parse_plugins_patch(&val) {
                Self::push_patch(&q1, patch);
            }
        });

        let q2 = q.clone();
        call_rpc("tray", "gesture.getState", json!({}), move |val| {
            if let Some(patch) = parse_gesture_state_patch(&val) {
                Self::push_patch(&q2, patch);
            }
        });

        let q3 = q.clone();
        call_rpc("tray", "remote.getSettings", json!({}), move |val| {
            if let Some(patch) = parse_remote_settings_patch(&val) {
                Self::push_patch(&q3, patch);
            }
        });

        let q4 = q.clone();
        call_rpc("tray", "general.getSettings", json!({}), move |val| {
            if let Some(patch) = parse_general_settings_patch(&val) {
                Self::push_patch(&q4, patch);
            }
        });

        let q5 = q.clone();
        call_rpc("tray", "app.getUpdateState", json!({}), move |val| {
            if let Some(banner) = parse_update_banner(&val) {
                Self::push_patch(&q5, TrayAsyncPatch::UpdateState(banner));
            }
        });

        let q6 = q.clone();
        call_rpc("tray", "hotkey.getAll", json!({}), move |val| {
            if let Some(patch) = parse_hotkeys_patch(&val) {
                Self::push_patch(&q6, patch);
            }
        });

        let q7 = q.clone();
        call_rpc("tray", "capture.pinGroupControl", json!({}), move |val| {
            if val.is_object() {
                Self::push_patch(&q7, TrayAsyncPatch::PinGroups(parse_pin_group_state(&val)));
            }
        });

        let q8 = q.clone();
        call_rpc("tray", "screenAnnotator.getSettings", json!({}), move |val| {
            if let Some(patch) = parse_screen_annotator_state_patch(&val) {
                Self::push_patch(&q8, patch);
            }
        });
    }

    pub fn refresh_from_ipc(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.pending_patches.clone();
        // 优先调用合并批量 RPC `tray.getSnapshot`（1 次 IPC 拿齐 7 域状态大幅压缩冷启首帧延迟）；
        // 若后端尚未实现或返回异常，自动平滑回退原 7 路独立 RPC。
        call_rpc("tray", "tray.getSnapshot", json!({}), move |val| {
            if let Some(patches) = parse_tray_snapshot_patches(&val) {
                q.push_batch(patches);
            } else {
                Self::refresh_from_ipc_legacy(q);
            }
        });
        self.schedule_patch_drain(cx);
    }

    fn is_module_active(&self, spec: &TrayModuleSpec) -> bool {
        // 全部 14 项模块严格以 self.active_plugins（来自 plugins.getAll / plugins:changed）为唯一事实源，
        // 彻底杜绝托盘与「功能模块」/ 左侧边栏状态脑裂。
        match spec.id {
            "gesture" => self.active_plugins.contains("gesture") && !self.gesture_paused,
            "remote_boost" => {
                self.active_plugins.contains("remote_boost")
                    || self.active_plugins.contains("remote")
            }
            _ => {
                self.active_plugins.contains(spec.plugin_id)
                    || spec
                        .aliases
                        .iter()
                        .any(|a| self.active_plugins.contains(*a))
            }
        }
    }

    fn is_gesture_paused_visual(&self) -> bool {
        self.active_plugins.contains("gesture") && self.gesture_paused
    }

    fn active_module_count(&self) -> usize {
        TRAY_MODULES
            .iter()
            .filter(|m| self.is_module_active(m))
            .count()
    }

    fn toggle_module(&mut self, spec: TrayModuleSpec, cx: &mut Context<Self>) {
        if spec.id == "gesture" {
            self.toggle_gesture(cx);
            return;
        }
        if spec.id == "remote_boost" {
            self.toggle_remote_boost(!self.remote_boost_enabled, cx);
            return;
        }
        let currently_active = self.is_module_active(&spec);
        let will_enable = !currently_active;

        if will_enable {
            self.active_plugins.insert(spec.plugin_id.to_string());
            for a in spec.aliases {
                self.active_plugins.insert((*a).to_string());
            }
        } else {
            self.active_plugins.remove(spec.plugin_id);
            for a in spec.aliases {
                self.active_plugins.remove(*a);
            }
        }
        cx.notify();

        if is_ipc_connected() {
            let q = self.pending_patches.clone();
            let id_owned = spec.plugin_id.to_string();
            let aliases_owned: Vec<String> = spec.aliases.iter().map(|s| (*s).to_string()).collect();
            call_rpc(
                "tray",
                "plugins.setEnabled",
                json!({ "id": spec.plugin_id, "enabled": will_enable }),
                move |val| {
                    let (ok, rr) = parse_toggle_plugin_response(&val);
                    Self::push_patch(
                        &q,
                        TrayAsyncPatch::TogglePluginDone {
                            id: id_owned,
                            aliases: aliases_owned,
                            will_enable,
                            ok,
                            restart_required: rr,
                        },
                    );
                },
            );
            self.schedule_patch_drain(cx);
        }
    }

    fn toggle_gesture(&mut self, cx: &mut Context<Self>) {
        // 1. 模块处于开启且被热键临时暂停 -> 单击托盘先恢复运行而不卸载模块
        if self.active_plugins.contains("gesture") && self.gesture_paused {
            self.gesture_paused = false;
            cx.notify();
            if is_ipc_connected() {
                let q = self.pending_patches.clone();
                call_rpc(
                    "tray",
                    "gesture.setPaused",
                    json!({ "paused": false }),
                    move |val| {
                        let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
                        if !ok {
                            Self::push_patch(
                                &q,
                                TrayAsyncPatch::GestureMutated {
                                    enabled: None,
                                    paused: Some(true),
                                },
                            );
                        }
                    },
                );
                self.schedule_patch_drain(cx);
            }
            return;
        }

        // 2. 开启 / 关闭模块：100% 收敛至 plugins.setEnabled 单一事实源，
        //    由 C++ MessageBridge 原子联动 /plugins/gesture/enabled、/gesture/enabled、
        //    Plugin_Gesture 启停（含屏幕触发角）并广播 plugins:changed 同步设置中心与左侧菜单！
        let will_enable = !self.active_plugins.contains("gesture");
        if will_enable {
            self.active_plugins.insert("gesture".into());
        } else {
            self.active_plugins.remove("gesture");
        }
        self.gesture_enabled = will_enable;
        self.gesture_paused = false;
        cx.notify();
        if is_ipc_connected() {
            let q = self.pending_patches.clone();
            call_rpc(
                "tray",
                "plugins.setEnabled",
                json!({ "id": "gesture", "enabled": will_enable }),
                move |val| {
                    let (ok, rr) = parse_toggle_plugin_response(&val);
                    Self::push_patch(
                        &q,
                        TrayAsyncPatch::TogglePluginDone {
                            id: "gesture".into(),
                            aliases: Vec::new(),
                            will_enable,
                            ok,
                            restart_required: rr,
                        },
                    );
                    if !ok {
                        Self::push_patch(
                            &q,
                            TrayAsyncPatch::GestureMutated {
                                enabled: Some(!will_enable),
                                paused: Some(false),
                            },
                        );
                    }
                },
            );
            self.schedule_patch_drain(cx);
        }
    }

    fn toggle_remote_boost(&mut self, next: bool, cx: &mut Context<Self>) {
        // 统一走 plugins.setEnabled 单一事实源，确保与「功能模块」和左侧菜单 100% 同步
        self.remote_boost_enabled = next;
        if next {
            self.active_plugins.insert("remote_boost".into());
            self.active_plugins.insert("remote".into());
        } else {
            self.active_plugins.remove("remote_boost");
            self.active_plugins.remove("remote");
        }
        cx.notify();
        if is_ipc_connected() {
            let q = self.pending_patches.clone();
            call_rpc(
                "tray",
                "plugins.setEnabled",
                json!({ "id": "remote_boost", "enabled": next }),
                move |val| {
                    let (ok, rr) = parse_toggle_plugin_response(&val);
                    Self::push_patch(
                        &q,
                        TrayAsyncPatch::TogglePluginDone {
                            id: "remote_boost".into(),
                            aliases: vec!["remote".into()],
                            will_enable: next,
                            ok,
                            restart_required: rr,
                        },
                    );
                    if !ok {
                        Self::push_patch(&q, TrayAsyncPatch::RemoteMutated { enabled: !next });
                    }
                },
            );
            self.schedule_patch_drain(cx);
        }
    }

    fn run_tray_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        if !is_ipc_connected() {
            match action {
                "openSettings" => push_host_command(HostUiCommand::ShowSettings {
                    page: None,
                    sub_tab: None,
                }),
                "openAbout" => push_host_command(HostUiCommand::ShowSettings {
                    page: Some("about".into()),
                    sub_tab: None,
                }),
                "todo" => push_host_command(HostUiCommand::ShowTodo {
                    view: None,
                    task_id: None,
                }),
                "search" => push_host_command(HostUiCommand::ShowSearch {
                    initial_query: None,
                    folder_scope: None,
                    is_toggle: false,
                }),
                "exit" => push_host_command(HostUiCommand::Shutdown),
                _ => {}
            }
            return;
        }
        call_rpc("tray", "tray.action", json!({ "action": action }), move |val| {
            let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
            if !ok && action == "todo" {
                // 若主进程旧版未显式登记 todo 动作，直接本地拉起原生 GPUI 待办工作台
                push_host_command(HostUiCommand::ShowTodo {
                    view: None,
                    task_id: None,
                });
            }
        });
        cx.notify();
    }

    fn run_pin_paste(&mut self, cx: &mut Context<Self>) {
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc("tray", "capture.pasteAsPin", json!({}), |_| {});
        }
        cx.notify();
    }

    fn run_delayed_capture(&mut self, delay_seconds: i64, cx: &mut Context<Self>) {
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc(
                "tray",
                "capture.triggerDelayed",
                json!({ "delaySeconds": delay_seconds }),
                |_| {},
            );
        }
        cx.notify();
    }

    fn run_undo_close_pin(&mut self, cx: &mut Context<Self>) {
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc("tray", "capture.undoClosePin", json!({}), |_| {});
        }
        cx.notify();
    }

    fn run_open_translator(&mut self, cx: &mut Context<Self>) {
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc("tray", "translate.openWindow", json!({}), |_| {});
        } else {
            push_host_command(HostUiCommand::ShowTranslator {
                initial_text: None,
                auto_translate: false,
            });
        }
        cx.notify();
    }

    fn send_pin_group_control(&mut self, payload: Value, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.pending_patches.clone();
        call_rpc("tray", "capture.pinGroupControl", payload, move |val| {
            if val.is_object() {
                Self::push_patch(&q, TrayAsyncPatch::PinGroups(parse_pin_group_state(&val)));
            }
        });
        self.schedule_patch_drain(cx);
        cx.notify();
    }

    fn toggle_elevated(&mut self, cx: &mut Context<Self>) {
        if self.elevating {
            return;
        }
        self.elevating = true;
        let action = if self.elevated {
            "restartDemoted"
        } else {
            "restartElevated"
        };
        hide_own_window_by_title(TRAY_WINDOW_TITLE);
        cx.notify();
        if is_ipc_connected() {
            let q = self.pending_patches.clone();
            call_rpc("tray", "tray.action", json!({ "action": action }), move |val| {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                Self::push_patch(&q, TrayAsyncPatch::ElevateFinished { ok });
            });
            self.schedule_patch_drain(cx);
        } else {
            self.elevating = false;
        }
    }

    fn render_update_banner(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let downloading = self.update_banner.status == "downloading";
        let ready = self.update_banner.ready_to_install;
        let ver = if self.update_banner.latest_version.is_empty() {
            i18n::tr_zh_str("新版本")
        } else {
            self.update_banner.latest_version.clone()
        };
        let title_text = if downloading {
            i18n::tf_str(
                "about.downloadingProgress",
                &[("progress", &self.update_banner.progress.to_string())],
            )
        } else if ready {
            i18n::tf_str("about.updateReadyShort", &[("version", &ver)])
        } else {
            i18n::tf_str("about.updateAvailableShort", &[("version", &ver)])
        };
        let btn_label = if downloading {
            ltr_isolate(&format!("{}%", self.update_banner.progress))
        } else if ready {
            i18n::t("about.installNowShort")
        } else {
            i18n::t("about.downloadShort")
        };

        v_flex()
            .w_full()
            .mb(crate::typography::spx(6.0))
            .p(crate::typography::spx(8.0))
            .rounded(crate::typography::spx(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(if ready {
                hex_alpha(0x16803C, if pal.dark { 0x55 } else { 0x3A })
            } else {
                pal.border_subtle
            })
            .gap(crate::typography::spx(6.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(crate::typography::spx(8.0))
                    .child(
                        h_dir()
                            .id("tray-update-open-about")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(crate::typography::spx(7.0))
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_tray_action("openAbout", cx);
                            }))
                            .child(div().flex_shrink_0().child(if downloading {
                                Spinner::new().color(pal.accent).into_any_element()
                            } else if ready {
                                lucide_svg("check", crate::typography::scale_dim(14.0))
                                    .text_color(pal.success)
                                    .into_any_element()
                            } else {
                                lucide_svg("download", crate::typography::scale_dim(14.0))
                                    .text_color(pal.accent_text)
                                    .into_any_element()
                            }))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_start_dir()
                                    .gap(px(1.0))
                                    .child(
                                        truncated_text_with_tooltip(
                                            "tray-update-title",
                                            title_text,
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .w_full()
                                        .text_start_dir(),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("点击查看更新日志")),
                                    ),
                            ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            t3k_button("tray-update-action", btn_label, BTN_H_COMPACT)
                                .when(ready, |b| b.primary())
                                .when(!ready, |b| b.outline())
                                .px(crate::typography::spx(10.0))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if downloading {
                                        return;
                                    }
                                    if ready {
                                        hide_own_window_by_title(TRAY_WINDOW_TITLE);
                                        if is_ipc_connected() {
                                            call_rpc("tray", "app.installUpdate", json!({}), |_| {});
                                        }
                                    } else {
                                        this.update_banner.status = "downloading".into();
                                        cx.notify();
                                        if is_ipc_connected() {
                                            call_rpc("tray", "app.downloadUpdate", json!({}), |_| {});
                                        }
                                    }
                                })),
                        ),
                    ),
            )
            .when(downloading, |col| {
                col.child(
                    Progress::new("tray-update-progress")
                        .value(self.update_banner.progress.max(4) as f32)
                        .color(pal.accent),
                )
            })
    }

    fn render_restart_banner(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let banner_msg = i18n::t_str("tray.restartToApply");
        h_dir()
            .w_full()
            .flex_wrap()
            .mb(crate::typography::spx(6.0))
            .px(crate::typography::spx(9.0))
            .py(crate::typography::spx(6.0))
            .rounded(crate::typography::spx(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3D }))
            .items_center()
            .justify_between()
            .gap(crate::typography::spx(8.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(crate::typography::spx(6.0))
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(lucide_svg("refresh-cw", crate::typography::scale_dim(13.5)).text_color(pal.warning)),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            "tray-restart-banner-msg",
                            banner_msg,
                            crate::typography::TYPE_CAPTION,
                            FontWeight::MEDIUM,
                            pal.text_primary,
                        )
                        .flex_1()
                        .w_full()
                        .text_start_dir(),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    t3k_button("tray-restart-now", i18n::t("tray.restartNow"), BTN_H_COMPACT)
                        .outline()
                        .px(crate::typography::spx(9.0))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending_restart = false;
                            hide_own_window_by_title(TRAY_WINDOW_TITLE);
                            if is_ipc_connected() {
                                call_rpc("tray", "app.restart", json!({}), |_| {});
                            }
                            cx.notify();
                        })),
                ),
            )
    }

    /// 托盘起始角柔和单色氛围微光（1:1 对标 WebView2 `--surface-sheen`，联动全部 6 款宝石色与 RTL）
    fn render_tray_ambient_sheen(pal: GpuiPalette) -> AnyElement {
        let accent = pal.accent;
        let is_dark = pal.dark;
        let rtl = is_rtl();
        canvas(
            |_bounds, _w, _cx| (),
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                let x0 = f32::from(bounds.origin.x);
                let y0 = f32::from(bounds.origin.y);
                let w = f32::from(bounds.size.width).max(1.0);
                let h = f32::from(bounds.size.height).max(1.0);
                let cx = x0 + w * if rtl { 0.80 } else { 0.20 };
                let cy = y0 - h * 0.20;

                const LAYERS: usize = 16;
                const SEGMENTS: usize = 44;
                let per_layer_alpha = if is_dark { 0.0068 } else { 0.0040 };
                for layer in 0..LAYERS {
                    let t = layer as f32 / (LAYERS - 1) as f32;
                    let frac = 1.0 - t * 0.84;
                    let rx = w * 0.72 * frac;
                    let ry = h * 1.15 * frac;
                    let mut pb = PathBuilder::fill();
                    for s in 0..=SEGMENTS {
                        let theta = (s as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
                        let pt = point(px(cx + rx * theta.cos()), px(cy + ry * theta.sin()));
                        if s == 0 {
                            pb.move_to(pt);
                        } else {
                            pb.line_to(pt);
                        }
                    }
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, hsla(accent.h, accent.s, accent.l, per_layer_alpha));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(140.0))
        .into_any_element()
    }

    /// WebView2 Bento 同款 28×16px 微晶精致拨杆开关（支持 RTL 逻辑镜像）
    fn render_micro_switch(active: bool, pal: GpuiPalette) -> impl IntoElement {
        let track_bg = if active {
            pal.accent
        } else if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.16)
        } else {
            hex_alpha(0x18181B, 0x26)
        };
        let knob_left = if active ^ is_rtl() { 14.0 } else { 2.0 };
        div()
            .relative()
            .w(crate::typography::spx(28.0))
            .h(crate::typography::spx(16.0))
            .rounded(px(99.0))
            .flex_shrink_0()
            .bg(track_bg)
            .child(
                div()
                    .absolute()
                    .top(crate::typography::spx(2.0))
                    .left(crate::typography::spx(knob_left))
                    .size(crate::typography::spx(12.0))
                    .rounded(px(99.0))
                    .bg(Hsla::from(rgb(0xFFFFFF)))
                    .shadow(pill_shadows(pal.dark)),
            )
    }

    /// 托盘专用紧凑 3D PBT 实体键帽组（始终保持 LTR 顺序，与全站快捷键语言 100% 统一）
    fn render_tray_shortcut_badge(text: String, pal: GpuiPalette) -> impl IntoElement {
        kbd_combo_compact(&text, pal)
    }

    fn render_bento_controls(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let grid_items: Vec<TrayModuleSpec> =
            TRAY_MODULES.iter().copied().filter(|m| !m.wide).collect();
        let wide_items: Vec<TrayModuleSpec> =
            TRAY_MODULES.iter().copied().filter(|m| m.wide).collect();

        // 精致下凹 Bento 托盘槽 + 随材质呼吸的微晶瓷片胶囊（直接消费 GpuiPalette 语义令牌，零材质枚举硬编码）
        let well_bg = pal.tray_well_bg;
        let well_border = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.065)
        } else {
            hex_alpha(0x18181B, 0x10)
        };
        let active_tile_bg = pal.surface_bg;
        let active_tile_border = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.095)
        } else {
            hex_alpha(0x18181B, 0x13)
        };

        // 1. 3 列 × 4 行精致横向白瓷胶囊（强调色图标 + 清透单行标签 + 强调色微光小圆点）
        let mut well = v_flex()
            .w_full()
            .p(crate::typography::spx(4.5))
            .rounded(crate::typography::spx(10.0))
            .bg(well_bg)
            .border_1()
            .border_color(well_border)
            .gap(crate::typography::spx(4.0));

        for row_chunk in grid_items.chunks(3) {
            let mut row = h_dir().gap(crate::typography::spx(4.0)).w_full();
            for spec in row_chunk {
                let spec_copy = *spec;
                let active = self.is_module_active(spec);
                let paused = spec.id == "gesture" && self.is_gesture_paused_visual();
                let tile_label = if paused {
                    i18n::t("search.liveWatchOff")
                } else {
                    i18n::t_or(spec.label_key, spec.label, spec.label)
                };
                let tile_tip = if !spec.desc_key.is_empty() {
                    i18n::t(spec.desc_key)
                } else {
                    tile_label.clone()
                };

                let dot_color = if paused {
                    pal.warning
                } else if active {
                    pal.accent
                } else if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.16)
                } else {
                    hex_alpha(0x18181B, 0x24)
                };
                let dot_halo = if paused {
                    hex_alpha(0xD97706, if pal.dark { 0x33 } else { 0x22 })
                } else if active {
                    pal.accent_soft
                } else {
                    gpui_kit::transparent_black()
                };

                let tile = h_dir()
                    .id(SharedString::from(format!("tray-mod-{}", spec.id)))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .h(crate::typography::spx(29.0))
                    .px(crate::typography::spx(6.0))
                    .rounded(crate::typography::spx(7.0))
                    .items_center()
                    .justify_between()
                    .gap(crate::typography::spx(3.5))
                    .cursor_pointer()
                    .tooltip(move |w, cx| Tooltip::new(tile_tip.clone()).build(w, cx))
                    .when(active || paused, |el| {
                        el.bg(active_tile_bg)
                            .border_1()
                            .border_color(if paused {
                                hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3D })
                            } else {
                                active_tile_border
                            })
                            .shadow(pill_shadows(pal.dark))
                    })
                    .when(!active && !paused, |el| {
                        el.bg(gpui_kit::transparent_black())
                            .border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |s| s.bg(pal.tray_row_hover_bg))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_module(spec_copy, cx);
                    }))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .items_center()
                            .gap(crate::typography::spx(4.5))
                            .child(div().flex_shrink_0().child(lucide_svg(spec.icon, crate::typography::scale_dim(13.5)).text_color(if paused {
                                pal.warning
                            } else if active {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            })))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if paused {
                                        pal.warning
                                    } else if active {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(tile_label),
                            ),
                    )
                    .child(
                        div()
                            .size(crate::typography::spx(9.5))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(dot_halo)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(crate::typography::spx(5.0)).rounded(px(99.0)).bg(dot_color)),
                    );

                row = row.child(tile);
            }
            for _ in row_chunk.len()..3 {
                row = row.child(div().flex_1().min_w_0());
            }
            well = well.child(row);
        }

        // 2. 同一 Bento 槽底部的双列并行开关行（待办清单 | 远控增强 + 28×16 微晶拨杆开关）
        if !wide_items.is_empty() {
            let mut wide_row = h_dir().gap(crate::typography::spx(4.0)).w_full();
            for spec in wide_items {
                let spec_copy = spec;
                let active = self.is_module_active(&spec);
                let tip_text = if spec.id == "todo" {
                    i18n::tr_zh("独立任务栏待办，支持同步导入 MS To Do")
                } else {
                    i18n::t(spec.desc_key)
                };
                let wide_label = i18n::t_or(spec.label_key, spec.label, spec.label);
                wide_row = wide_row.child(
                    h_dir()
                        .id(SharedString::from(format!("tray-wide-{}", spec.id)))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .h(crate::typography::spx(30.0))
                        .px(crate::typography::spx(7.5))
                        .rounded(crate::typography::spx(7.0))
                        .items_center()
                        .justify_between()
                        .gap(crate::typography::spx(5.0))
                        .cursor_pointer()
                        .tooltip(move |w, cx| Tooltip::new(tip_text.clone()).build(w, cx))
                        .when(active, |el| {
                            el.bg(active_tile_bg)
                                .border_1()
                                .border_color(active_tile_border)
                                .shadow(pill_shadows(pal.dark))
                        })
                        .when(!active, |el| {
                            el.bg(gpui_kit::transparent_black())
                                .border_1()
                                .border_color(gpui_kit::transparent_black())
                                .hover(move |s| s.bg(pal.tray_row_hover_bg))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if spec_copy.id == "remote_boost" {
                                this.toggle_remote_boost(!this.remote_boost_enabled, cx);
                            } else {
                                this.toggle_module(spec_copy, cx);
                            }
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(crate::typography::spx(5.5))
                                .items_center()
                                .child(div().flex_shrink_0().child(lucide_svg(spec.icon, crate::typography::scale_dim(13.5)).text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                })))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .truncate()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if active {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(wide_label),
                                ),
                        )
                        .child(Self::render_micro_switch(active, pal)),
                );
            }
            well = well.child(wide_row);
        }

        div().w_full().pb(crate::typography::spx(6.0)).child(well)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_action_row(
        &self,
        id: &'static str,
        icon: &'static str,
        label: SharedString,
        shortcut: &str,
        pal: GpuiPalette,
        on_click: impl Fn(&mut Self, &gpui_kit::ClickEvent, &mut Window, &mut Context<Self>)
            + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sc = shortcut.trim().to_string();
        h_dir()
            .id(SharedString::from(format!("tray-act-{id}")))
            .w_full()
            .h(crate::typography::spx(28.5))
            .px(crate::typography::spx(8.0))
            .rounded(crate::typography::spx(7.0))
            .items_center()
            .justify_between()
            .gap(crate::typography::spx(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(pal.wash))
            .on_click(cx.listener(on_click))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(crate::typography::spx(9.0))
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(lucide_svg(icon, crate::typography::scale_dim(14.0)).text_color(pal.text_secondary)),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("tray-act-lbl-{id}")),
                            label.to_string(),
                            crate::typography::TYPE_BODY,
                            FontWeight::MEDIUM,
                            pal.text_primary,
                        )
                        .flex_1()
                        .w_full()
                        .text_start_dir(),
                    ),
            )
            .when(!sc.is_empty(), |row| row.child(Self::render_tray_shortcut_badge(sc, pal)))
    }

    fn render_pin_group_section(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let st = &self.pin_groups;
        let group_count = st.groups.len();
        let has_any = st.total_count > 0 || group_count > 0;
        let is_group_selected = st.active_filter >= 1;
        let can_create_more = st.next_available_group_id > 0;
        let show_meta_editor = is_group_selected || self.pin_customize_open;
        let editable_catalog = st.editable_catalog();
        let palette_presets = st.resolved_presets();
        let target_entry = st.active_target_entry(self.pin_editing_group_id);
        let target_id = target_entry.id;
        let target_color = Hsla::from(rgb(target_entry.color_hex));
        let server_custom_name = target_entry.custom_name.trim().to_string();
        let name_dirty = self.pin_name_draft.trim() != server_custom_name;
        let has_custom_meta = target_entry.has_custom_meta();

        let summary_badge = if group_count > 0 {
            Some(i18n::tf(
                "tray.pinGroupSummary",
                &[
                    ("count", &st.total_count.to_string()),
                    ("groups", &group_count.to_string()),
                ],
            ))
        } else if st.total_count > 0 {
            Some(i18n::tf(
                "tray.pinCountSummary",
                &[("count", &st.total_count.to_string())],
            ))
        } else {
            None
        };

        let preview_dots: Vec<u32> = if !st.groups.is_empty() {
            st.groups.iter().take(4).map(|g| g.color_hex).collect()
        } else {
            editable_catalog.iter().take(4).map(|g| g.color_hex).collect()
        };

        let well_bg = pal.tray_pill_bg;
        let well_bd = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.065)
        } else {
            hex_alpha(0x18181B, 0x10)
        };
        let tile_bg = pal.tray_pill_surface;
        let tile_bd = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.095)
        } else {
            hex_alpha(0x18181B, 0x13)
        };
        let chip_idle_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.04)
        } else {
            hex_alpha(0xFFFFFF, 0x99)
        };
        let chip_bd = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.09)
        } else {
            hex_alpha(0x18181B, 0x14)
        };
        let pill_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.055)
        } else {
            hex_alpha(0x18181B, 0x0A)
        };
        let danger_hover_bg = hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x15 });
        let danger_hover_bd = hex_alpha(0xE11D48, if pal.dark { 0x48 } else { 0x38 });

        let hint_text = if !has_any {
            i18n::t("tray.pinEmptyHint")
        } else if !can_create_more {
            i18n::t("tray.pinMaxReached")
        } else {
            i18n::tf(
                "tray.pinCountSummary",
                &[("count", &st.total_count.to_string())],
            )
        };
        let pin_groups_title = i18n::t("tray.pinGroups");

        div().w_full().py(crate::typography::spx(2.0)).child(
            v_flex()
                .w_full()
                .p(crate::typography::spx(3.5))
                .rounded(crate::typography::spx(10.0))
                .bg(well_bg)
                .border_1()
                .border_color(if self.pin_expanded { tile_bd } else { well_bd })
                // 1. Bento 浮起白瓷触发头（1:1 WebView2 tray-pin-card__trigger）
                .child(
                    h_dir()
                        .id("tray-pin-toggle-expand")
                        .w_full()
                        .h(crate::typography::spx(30.0))
                        .px(crate::typography::spx(7.5))
                        .rounded(crate::typography::spx(7.0))
                        .bg(tile_bg)
                        .border_1()
                        .border_color(if self.pin_expanded {
                            hex_alpha(pal.accent_hex, if pal.dark { 0x55 } else { 0x40 })
                        } else {
                            tile_bd
                        })
                        .shadow(pill_shadows(pal.dark))
                        .items_center()
                        .justify_between()
                        .gap(crate::typography::spx(6.0))
                        .cursor_pointer()
                        .hover(move |s| {
                            s.border_color(hex_alpha(
                                pal.accent_hex,
                                if pal.dark { 0x66 } else { 0x4D },
                            ))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pin_expanded = !this.pin_expanded;
                            if !this.pin_expanded {
                                this.pending_pin_confirm = None;
                            }
                            cx.notify();
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(crate::typography::spx(7.5))
                                .items_center()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(lucide_svg("layers", crate::typography::scale_dim(13.5)).text_color(pal.accent_text)),
                                )
                                .child(
                                    truncated_text_with_tooltip(
                                        "tray-pin-groups-title",
                                        pin_groups_title.to_string(),
                                        crate::typography::TYPE_CAPTION,
                                        FontWeight::SEMIBOLD,
                                        pal.text_primary,
                                    )
                                    .flex_1()
                                    .w_full()
                                    .text_start_dir(),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(crate::typography::spx(5.0))
                                .items_center()
                                .child(if let Some(summary) = summary_badge {
                                    div()
                                        .px(crate::typography::spx(6.5))
                                        .py(crate::typography::spx(1.5))
                                        .rounded(px(99.0))
                                        .bg(pill_bg)
                                        .border_1()
                                        .border_color(chip_bd)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(summary)
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .px(crate::typography::spx(6.0))
                                        .py(crate::typography::spx(3.5))
                                        .rounded(px(99.0))
                                        .bg(pill_bg)
                                        .border_1()
                                        .border_color(chip_bd)
                                        .gap(crate::typography::spx(3.0))
                                        .items_center()
                                        .children(preview_dots.into_iter().map(|hex| {
                                            div()
                                                .size(crate::typography::spx(5.5))
                                                .rounded(px(99.0))
                                                .bg(Hsla::from(rgb(hex)))
                                        }))
                                        .into_any_element()
                                })
                                .child(
                                    lucide_svg(
                                        if self.pin_expanded {
                                            "chevron-down"
                                        } else {
                                            icon_chevron_forward()
                                        },
                                        13.0,
                                    )
                                    .text_color(if self.pin_expanded {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }),
                                ),
                        ),
                )
                // 2. 展开内联 Bento 抽屉（1:1 复刻 WebView2 TrayPinGroupPanel 全量逻辑与微视觉）
                .when(self.pin_expanded, |col| {
                    let style_active = self.pin_customize_open && !is_group_selected;
                    let tip_customize = i18n::t("tray.pinCustomizeGroupTip");
                    let btn_customize = i18n::t("tray.pinCustomizeBtn");
                    let btn_new_group = i18n::t("tray.pinNewGroup");
                    let btn_auto_group = i18n::t("tray.pinAutoGroup");
                    let tip_save_name = i18n::t("tray.pinSaveGroupName");
                    let tip_reset_meta = i18n::t("tray.pinResetGroupMeta");
                    col.child(
                        v_flex()
                            .w_full()
                            .mt(crate::typography::spx(4.0))
                            .pt(crate::typography::spx(6.0))
                            .px(crate::typography::spx(5.0))
                            .pb(crate::typography::spx(4.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .gap(crate::typography::spx(6.0))
                            // 2.1 顶部紧凑工具条：状态提示 + 「样式」 + 「+ 新建分组」 + 条件「自动归组」
                            .child(
                                h_dir()
                                    .w_full()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(crate::typography::spx(5.0))
                                    .child(
                                        truncated_text_with_tooltip(
                                            "tray-pin-hint",
                                            hint_text.to_string(),
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .flex_1()
                                        .min_w(crate::typography::spx(72.0))
                                        .text_start_dir(),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(crate::typography::spx(4.0))
                                            // 「样式」自定义分组名称与颜色开关
                                            .child(
                                                h_dir()
                                                    .id("tray-pin-style-toggle")
                                                    .h(crate::typography::spx(23.0))
                                                    .px(crate::typography::spx(7.0))
                                                    .rounded(crate::typography::spx(6.0))
                                                    .gap(crate::typography::spx(3.5))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(tile_bg)
                                                    .border_1()
                                                    .border_color(if style_active {
                                                        pal.accent
                                                    } else {
                                                        chip_bd
                                                    })
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(tip_customize.clone())
                                                            .build(w, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pin_customize_open =
                                                            !this.pin_customize_open;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div().flex_shrink_0().child(
                                                            lucide_svg("palette", crate::typography::scale_dim(11.5)).text_color(
                                                                if style_active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                },
                                                            ),
                                                        ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if style_active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            })
                                                            .child(btn_customize),
                                                    ),
                                            )
                                            // 「+ 新建分组」柔和主题强调胶囊
                                            .child(
                                                h_dir()
                                                    .id("tray-pin-new-group")
                                                    .h(crate::typography::spx(23.0))
                                                    .px(crate::typography::spx(7.5))
                                                    .rounded(crate::typography::spx(6.0))
                                                    .gap(crate::typography::spx(3.0))
                                                    .items_center()
                                                    .when(can_create_more, |el| el.cursor_pointer())
                                                    .when(!can_create_more, |el| el.opacity(0.48))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(hex_alpha(
                                                        pal.accent_hex,
                                                        if pal.dark { 0x62 } else { 0x52 },
                                                    ))
                                                    .when(can_create_more, |el| {
                                                        el.hover(move |s| {
                                                            s.bg(hex_alpha(
                                                                pal.accent_hex,
                                                                if pal.dark { 0x38 } else { 0x26 },
                                                            ))
                                                        })
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if can_create_more {
                                                            this.send_pin_group_control(
                                                                json!({ "createNewGroup": true }),
                                                                cx,
                                                            );
                                                        }
                                                    }))
                                                    .child(
                                                        div().flex_shrink_0().child(
                                                            lucide_svg("plus", crate::typography::scale_dim(11.5))
                                                                .text_color(pal.accent_text),
                                                        ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(btn_new_group),
                                                    ),
                                            )
                                            // 「自动归组」（存在未分组贴图时显现）
                                            .when(st.ungrouped_count >= 1, |btns| {
                                                btns.child(
                                                    h_dir()
                                                        .id("tray-pin-auto-group")
                                                        .h(crate::typography::spx(23.0))
                                                        .px(crate::typography::spx(7.0))
                                                        .rounded(crate::typography::spx(6.0))
                                                        .gap(crate::typography::spx(3.5))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(tile_bg)
                                                        .border_1()
                                                        .border_color(chip_bd)
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.send_pin_group_control(
                                                                json!({ "autoGroupUngrouped": true }),
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            div().flex_shrink_0().child(
                                                                lucide_svg("folder-plus", crate::typography::scale_dim(11.5))
                                                                    .text_color(pal.text_secondary),
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(btn_auto_group),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            // 2.2 分组筛选药丸芯片行（1:1 WebView2 tray-pin-chips）
                            .when(has_any, |inner| {
                                let all_active = st.active_filter == -1;
                                let ungrouped_active = st.active_filter == 0;
                                inner.child(
                                    h_dir()
                                        .w_full()
                                        .gap(crate::typography::spx(4.5))
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .id("tray-pin-filter-all")
                                                .h(crate::typography::spx(23.0))
                                                .px(crate::typography::spx(8.0))
                                                .rounded(px(99.0))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if all_active { tile_bg } else { chip_idle_bg })
                                                .border_1()
                                                .border_color(if all_active {
                                                    pal.accent
                                                } else {
                                                    chip_bd
                                                })
                                                .when(all_active, |el| {
                                                    el.shadow(pill_shadows(pal.dark))
                                                })
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(if all_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if all_active {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pending_pin_confirm = None;
                                                    this.send_pin_group_control(
                                                        json!({ "filterGroup": -1 }),
                                                        cx,
                                                    );
                                                }))
                                                .child(i18n::tf(
                                                    "tray.pinViewAll",
                                                    &[("count", &st.total_count.to_string())],
                                                )),
                                        )
                                        .children(st.groups.iter().map(|grp| {
                                            let gid = grp.id;
                                            let active = st.active_filter == gid;
                                            let dot = Hsla::from(rgb(grp.color_hex));
                                            let tip = grp.full_label.clone();
                                            h_dir()
                                                .id(SharedString::from(format!(
                                                    "tray-pin-grp-{gid}"
                                                )))
                                                .h(crate::typography::spx(23.0))
                                                .px(crate::typography::spx(8.0))
                                                .rounded(px(99.0))
                                                .gap(crate::typography::spx(4.5))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if active { tile_bg } else { chip_idle_bg })
                                                .border_1()
                                                .border_color(if active {
                                                    pal.accent
                                                } else {
                                                    chip_bd
                                                })
                                                .when(active, |el| {
                                                    el.shadow(pill_shadows(pal.dark))
                                                })
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip.clone()).build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pending_pin_confirm = None;
                                                    this.pin_editing_group_id = gid;
                                                    let next = if active { -1 } else { gid };
                                                    this.send_pin_group_control(
                                                        json!({ "filterGroup": next }),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .size(crate::typography::spx(6.5))
                                                        .rounded(px(99.0))
                                                        .bg(dot),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .child(grp.short_label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        })
                                                        .child(grp.count.to_string()),
                                                )
                                        }))
                                        .when(st.ungrouped_count > 0 || ungrouped_active, |row| {
                                            row.child(
                                                div()
                                                    .id("tray-pin-filter-ungrouped")
                                                    .h(crate::typography::spx(23.0))
                                                    .px(crate::typography::spx(8.0))
                                                    .rounded(px(99.0))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if ungrouped_active {
                                                        tile_bg
                                                    } else {
                                                        chip_idle_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if ungrouped_active {
                                                        pal.accent
                                                    } else {
                                                        chip_bd
                                                    })
                                                    .when(ungrouped_active, |el| {
                                                        el.shadow(pill_shadows(pal.dark))
                                                    })
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(if ungrouped_active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if ungrouped_active {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.pending_pin_confirm = None;
                                                        let next =
                                                            if ungrouped_active { -1 } else { 0 };
                                                        this.send_pin_group_control(
                                                            json!({ "filterGroup": next }),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(i18n::tf(
                                                        "tray.pinViewUngrouped",
                                                        &[(
                                                            "count",
                                                            &st.ungrouped_count.to_string(),
                                                        )],
                                                    )),
                                            )
                                        }),
                                )
                            })
                            // 2.3 内联分组名称与 12 色盘样式编辑器（1:1 WebView2 tray-pin-meta-editor）
                            .when(show_meta_editor, |inner| {
                                inner.child(
                                    v_flex()
                                        .w_full()
                                        .pt(crate::typography::spx(6.0))
                                        .border_t_1()
                                        .border_color(pal.divider)
                                        .gap(crate::typography::spx(6.0))
                                        // 未选定单一分组时，展示可切换的目标组目录药丸 (#1..#6 + 已建组)
                                        .when(!is_group_selected, |ed| {
                                            ed.child(
                                                h_dir()
                                                    .w_full()
                                                    .gap(crate::typography::spx(4.0))
                                                    .flex_wrap()
                                                    .children(editable_catalog.iter().map(|grp| {
                                                        let gid = grp.id;
                                                        let selected = gid == target_id;
                                                        let dot = Hsla::from(rgb(grp.color_hex));
                                                        h_dir()
                                                            .id(SharedString::from(format!(
                                                                "tray-pin-target-{gid}"
                                                            )))
                                                            .h(crate::typography::spx(21.0))
                                                            .px(crate::typography::spx(6.5))
                                                            .rounded(px(99.0))
                                                            .gap(crate::typography::spx(4.0))
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .bg(if selected {
                                                                tile_bg
                                                            } else {
                                                                chip_idle_bg
                                                            })
                                                            .border_1()
                                                            .border_color(if selected {
                                                                pal.accent
                                                            } else {
                                                                chip_bd
                                                            })
                                                            .hover(|s| s.bg(pal.wash_strong))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.pin_editing_group_id = gid;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .size(crate::typography::spx(6.0))
                                                                    .rounded(px(99.0))
                                                                    .bg(dot),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(if selected {
                                                                        FontWeight::SEMIBOLD
                                                                    } else {
                                                                        FontWeight::MEDIUM
                                                                    })
                                                                    .text_color(if selected {
                                                                        pal.text_primary
                                                                    } else {
                                                                        pal.text_secondary
                                                                    })
                                                                    .child(grp.short_label.clone()),
                                                            )
                                                    })),
                                            )
                                        })
                                        // 组号徽章 + 分组名称输入框 + 保存/重置图标钮
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .gap(crate::typography::spx(4.5))
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .h(crate::typography::spx(24.0))
                                                        .px(crate::typography::spx(5.5))
                                                        .rounded(crate::typography::spx(5.0))
                                                        .bg(pill_bg)
                                                        .border_1()
                                                        .border_color(target_color)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(target_color)
                                                        .child(ltr_isolate(&format!("#{target_id}"))),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .h(crate::typography::spx(24.0))
                                                        .px(crate::typography::spx(6.0))
                                                        .rounded(crate::typography::spx(6.0))
                                                        .bg(tile_bg)
                                                        .border_1()
                                                        .border_color(chip_bd)
                                                        .flex()
                                                        .items_center()
                                                        .text_start_dir()
                                                        .child(
                                                            t3k_input_bare(&self.pin_name_input)
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("tray-pin-save-name")
                                                        .size(crate::typography::spx(24.0))
                                                        .flex_shrink_0()
                                                        .rounded(crate::typography::spx(6.0))
                                                        .bg(if name_dirty {
                                                            pal.accent_soft
                                                        } else {
                                                            chip_idle_bg
                                                        })
                                                        .border_1()
                                                        .border_color(if name_dirty {
                                                            pal.accent
                                                        } else {
                                                            chip_bd
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when(name_dirty, |el| el.cursor_pointer())
                                                        .when(!name_dirty, |el| el.opacity(0.45))
                                                        .tooltip(move |w, cx| {
                                                            Tooltip::new(tip_save_name.clone())
                                                                .build(w, cx)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                if name_dirty {
                                                                    this.commit_pin_name_draft(
                                                                        window, cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(lucide_svg("check", crate::typography::scale_dim(12.0)).text_color(
                                                            if name_dirty {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        )),
                                                )
                                                .when(has_custom_meta, |row| {
                                                    row.child(
                                                        div()
                                                            .id("tray-pin-reset-meta")
                                                            .size(crate::typography::spx(24.0))
                                                            .flex_shrink_0()
                                                            .rounded(crate::typography::spx(6.0))
                                                            .bg(chip_idle_bg)
                                                            .border_1()
                                                            .border_color(chip_bd)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(pal.wash_strong))
                                                            .tooltip(move |w, cx| {
                                                                Tooltip::new(tip_reset_meta.clone())
                                                                    .build(w, cx)
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.pin_name_synced_group = -1;
                                                                    this.send_pin_group_control(
                                                                        json!({ "resetGroupMeta": target_id }),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                lucide_svg("rotate-ccw", crate::typography::scale_dim(11.5))
                                                                    .text_color(pal.text_secondary),
                                                            ),
                                                    )
                                                }),
                                        )
                                        // 12 色官方预设圆点色板
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .py(px(1.0))
                                                .items_center()
                                                .justify_between()
                                                .children(palette_presets.into_iter().map(
                                                    |preset| {
                                                        let selected =
                                                            preset.hex == target_entry.color_hex;
                                                        let hex_str = preset.hex_str.clone();
                                                        let color_disp = localize_pin_color_name(
                                                            &preset.name,
                                                            preset.hex,
                                                        );
                                                        let tip = format!(
                                                            "{} ({})",
                                                            color_disp,
                                                            ltr_isolate(&preset.hex_str)
                                                        );
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "tray-pin-swatch-{}",
                                                                preset.slot
                                                            )))
                                                            .size(crate::typography::spx(18.0))
                                                            .rounded(px(99.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .when(selected, |el| {
                                                                el.border_2()
                                                                    .border_color(pal.accent)
                                                            })
                                                            .when(!selected, |el| {
                                                                el.border_1()
                                                                    .border_color(gpui_kit::transparent_black())
                                                                    .hover(|s| {
                                                                        s.border_color(
                                                                            pal.border_strong,
                                                                        )
                                                                    })
                                                            })
                                                            .tooltip(move |w, cx| {
                                                                Tooltip::new(tip.clone())
                                                                    .build(w, cx)
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.select_pin_group_color(
                                                                        target_id, &hex_str, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .size(crate::typography::spx(13.0))
                                                                    .rounded(px(99.0))
                                                                    .bg(Hsla::from(rgb(preset.hex)))
                                                                    .border_1()
                                                                    .border_color(if selected {
                                                                        Hsla::from(rgb(0xFFFFFF))
                                                                    } else {
                                                                        hsla(0.0, 0.0, 1.0, 0.25)
                                                                    }),
                                                            )
                                                    },
                                                )),
                                        ),
                                )
                            })
                            // 2.4 选中组专属 3 列操作条（整理本组 | 解散本组 | 关闭本组）
                            .when(is_group_selected, |inner| {
                                let target_gid = st.active_filter;
                                let lbl_arrange_grp = i18n::t("tray.pinArrangeGroup");
                                let lbl_dissolve_grp = i18n::t("tray.pinDissolveGroup");
                                let lbl_close_grp = i18n::t("tray.pinCloseGroup");
                                let tip_arrange_grp = lbl_arrange_grp.clone();
                                let tip_dissolve_grp = lbl_dissolve_grp.clone();
                                let tip_close_grp = lbl_close_grp.clone();
                                inner.child(
                                    h_dir()
                                        .w_full()
                                        .pt(crate::typography::spx(5.0))
                                        .border_t_1()
                                        .border_color(pal.divider)
                                        .gap(crate::typography::spx(4.0))
                                        .child(
                                            h_dir()
                                                .id("tray-pin-arrange-grp")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(pal.wash_strong).border_color(chip_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_arrange_grp.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.send_pin_group_control(
                                                        json!({ "arrangeGroup": target_gid }),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg("layout-grid", crate::typography::scale_dim(11.5))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(lbl_arrange_grp),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .id("tray-pin-dissolve-grp")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(pal.wash_strong).border_color(chip_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_dissolve_grp.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pending_pin_confirm = None;
                                                    this.send_pin_group_control(
                                                        json!({ "dissolveGroup": target_gid }),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg("unlink", crate::typography::scale_dim(11.5))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(lbl_dissolve_grp),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .id("tray-pin-close-grp")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(danger_hover_bg)
                                                        .border_color(danger_hover_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_close_grp.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pending_pin_confirm =
                                                        Some(PendingPinConfirm::CloseGroup(
                                                            target_gid,
                                                        ));
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg("trash-2", crate::typography::scale_dim(11.5))
                                                            .text_color(pal.danger),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.danger)
                                                        .child(lbl_close_grp),
                                                ),
                                        ),
                                )
                            })
                            // 2.5 全部贴图 3 列全局操作条（整理全部 | 隐藏/显示全部 | 关闭全部）
                            .when(st.total_count > 0, |inner| {
                                let hide_label = if st.all_hidden {
                                    i18n::t("tray.pinShowAll")
                                } else {
                                    i18n::t("tray.pinHideAll")
                                };
                                let lbl_arrange_all = i18n::t("tray.pinArrangeAll");
                                let lbl_close_all = i18n::t("tray.pinCloseAll");
                                let tip_arrange_all = lbl_arrange_all.clone();
                                let tip_hide_all = hide_label.clone();
                                let tip_close_all = lbl_close_all.clone();
                                let hide_icon = if st.all_hidden { "eye" } else { "eye-off" };
                                inner.child(
                                    h_dir()
                                        .w_full()
                                        .pt(crate::typography::spx(5.0))
                                        .border_t_1()
                                        .border_color(pal.divider)
                                        .gap(crate::typography::spx(4.0))
                                        .child(
                                            h_dir()
                                                .id("tray-pin-arrange-all")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(pal.wash_strong).border_color(chip_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_arrange_all.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.send_pin_group_control(
                                                        json!({ "arrangeAll": true }),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg("layout-grid", crate::typography::scale_dim(11.5))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(lbl_arrange_all),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .id("tray-pin-toggle-hide")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(pal.wash_strong).border_color(chip_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_hide_all.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.send_pin_group_control(
                                                        json!({ "toggleHideAll": true }),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg(hide_icon, crate::typography::scale_dim(11.5))
                                                            .text_color(pal.text_secondary),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(hide_label),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .id("tray-pin-close-all")
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .h(crate::typography::spx(25.0))
                                                .px(crate::typography::spx(4.0))
                                                .rounded(crate::typography::spx(6.0))
                                                .gap(crate::typography::spx(4.0))
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(gpui_kit::transparent_black())
                                                .hover(move |s| {
                                                    s.bg(danger_hover_bg)
                                                        .border_color(danger_hover_bd)
                                                })
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(tip_close_all.clone())
                                                        .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pending_pin_confirm =
                                                        Some(PendingPinConfirm::CloseAll);
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div().flex_shrink_0().child(
                                                        lucide_svg("trash-2", crate::typography::scale_dim(11.5))
                                                            .text_color(pal.danger),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.danger)
                                                        .child(lbl_close_all),
                                                ),
                                        ),
                                )
                            })
                            // 2.6 二次点击确认防误触警示条
                            .when_some(self.pending_pin_confirm.clone(), |inner, confirm| {
                                let (prompt, payload) = match confirm {
                                    PendingPinConfirm::CloseGroup(gid) => (
                                        i18n::tr_zh_fmt_str(
                                            "确认关闭第 {{id}} 组全部贴图？",
                                            &[("id", &gid.to_string())],
                                        ),
                                        json!({ "closeGroup": gid }),
                                    ),
                                    PendingPinConfirm::CloseAll => (
                                        i18n::t_str("tray.confirmCloseAll"),
                                        json!({ "closeAll": true }),
                                    ),
                                };
                                inner.child(
                                    h_dir()
                                        .w_full()
                                        .flex_wrap()
                                        .px(crate::typography::spx(8.0))
                                        .py(crate::typography::spx(5.0))
                                        .rounded(crate::typography::spx(6.0))
                                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x20 } else { 0x11 }))
                                        .border_1()
                                        .border_color(hex_alpha(
                                            0xE11D48,
                                            if pal.dark { 0x4E } else { 0x3A },
                                        ))
                                        .items_center()
                                        .justify_between()
                                        .gap(crate::typography::spx(6.0))
                                        .child(
                                            truncated_text_with_tooltip(
                                                "tray-pin-confirm-prompt",
                                                prompt,
                                                crate::typography::TYPE_CAPTION,
                                                FontWeight::SEMIBOLD,
                                                pal.text_primary,
                                            )
                                            .flex_1()
                                            .min_w(crate::typography::spx(120.0))
                                            .text_start_dir(),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(crate::typography::spx(4.0))
                                                .child(
                                                    div()
                                                        .id("tray-pin-confirm-ok")
                                                        .px(crate::typography::spx(8.0))
                                                        .py(crate::typography::spx(2.5))
                                                        .rounded(crate::typography::spx(5.0))
                                                        .bg(pal.danger)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(Hsla::from(rgb(0xFFFFFF)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.pending_pin_confirm = None;
                                                                this.send_pin_group_control(
                                                                    payload.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(i18n::t("common.confirm")),
                                                )
                                                .child(
                                                    div()
                                                        .id("tray-pin-confirm-cancel")
                                                        .px(crate::typography::spx(7.0))
                                                        .py(crate::typography::spx(2.5))
                                                        .rounded(crate::typography::spx(5.0))
                                                        .bg(chip_idle_bg)
                                                        .border_1()
                                                        .border_color(chip_bd)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.pending_pin_confirm = None;
                                                            cx.notify();
                                                        }))
                                                        .child(i18n::t("common.cancel")),
                                                ),
                                        ),
                                )
                            }),
                    )
                }),
        )
    }
}

impl Render for TrayMenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let _ = self.drain_patches();
        self.sync_pin_name_input(window, cx);
        self.maybe_sync_tray_height(cx);
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let active_cnt = self.active_module_count();
        let total_cnt = TRAY_MODULES.len();
        let capture_active = self.active_plugins.contains("capture");
        let search_active = self.active_plugins.contains("search");
        let clipboard_active = self.active_plugins.contains("clipboard");
        let todo_active = self.active_plugins.contains("todo");
        let settings_tip = i18n::t("tray.settings");
        let elevate_label = if self.elevating {
            i18n::t("tray.elevating")
        } else if self.elevated {
            i18n::t("tray.adminActive")
        } else {
            i18n::t("tray.restartElevated")
        };
        let elevate_tip = if self.elevated {
            i18n::t("tray.adminActiveDesc")
        } else {
            i18n::t("tray.restartElevated")
        };
        let exit_label = i18n::t("tray.exit");
        let exit_tip = exit_label.clone();

        // 全站统一 5 档材质：半透态使用 pal.floating_glass_bg 释放真 Win11 DWM 云母/深层云母/Fluent 2 乳白磨砂亚克力；
        // 实体态（纯净瓷纸 / 护眼暖纸）100% 实底覆盖零透底。
        let win11_hw_chrome = probe_backdrop_capabilities().supports_win11_backdrop;
        let tray_bg = pal.floating_glass_bg;
        let footer_well_bg = if pal.translucent_active {
            pal.surface_bg
        } else if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.055)
        } else {
            hex_alpha(0x18181B, 0x0A)
        };
        let footer_well_bd = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.085)
        } else {
            hex_alpha(0x18181B, 0x12)
        };
        let exit_tint_bg = if pal.translucent_active && !pal.dark {
            hex_alpha(0xFFF1F2, 0xCE)
        } else {
            hex_alpha(0xE11D48, if pal.dark { 0x1F } else { 0x10 })
        };
        let exit_tint_bd = hex_alpha(0xE11D48, if pal.dark { 0x42 } else { 0x36 });

        let panel = v_flex()
            .id("tray-menu-shell")
            .relative()
            .size_full()
            .p(crate::typography::spx(9.0))
            .rounded(crate::typography::spx(if win11_hw_chrome { 8.0 } else { R_OVERLAY }))
            .bg(tray_bg)
            .when(!win11_hw_chrome, |el| {
                el.border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
            })
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 0. 起始角柔和主题氛围微光（底层非交互）
            .child(Self::render_tray_ambient_sheen(pal))
            // 1. 精巧无切线顶栏（30px，品牌标识 + 中性计数芯片 + 偏好直达齿轮）
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(
                        h_dir()
                            .w_full()
                            .h(crate::typography::spx(30.0))
                            .px(crate::typography::spx(3.0))
                            .pb(crate::typography::spx(4.0))
                            .items_center()
                            .justify_between()
                            .child(
                                h_dir()
                                    .gap(crate::typography::spx(6.5))
                                    .items_center()
                                    .child(tools3000_brand_logo(17.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t("tray.brandName")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(crate::typography::spx(5.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(crate::typography::spx(7.0))
                                            .py(crate::typography::spx(1.5))
                                            .rounded(crate::typography::spx(6.0))
                                            .bg(footer_well_bg)
                                            .border_1()
                                            .border_color(footer_well_bd)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&format!("{active_cnt}/{total_cnt}"))),
                                    )
                                    .child(
                                        div()
                                            .id("tray-header-settings")
                                            .size(crate::typography::spx(24.0))
                                            .rounded(crate::typography::spx(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(settings_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.run_tray_action("openSettings", cx);
                                            }))
                                            .child(
                                                lucide_svg("settings", crate::typography::scale_dim(13.5))
                                                    .text_color(pal.text_secondary),
                                            ),
                                    ),
                            ),
                    )
                    .when(
                        self.update_banner.badge_visible
                            || (self.update_banner.has_update
                                && self.update_banner.ready_to_install),
                        |hdr| hdr.child(self.render_update_banner(pal, cx)),
                    )
                    .when(self.pending_restart, |hdr| {
                        hdr.child(self.render_restart_banner(pal, cx))
                    }),
            )
            // 2. 中央一屏主体（Bento 凹槽控制中心 + 高频快捷动作流 + 贴图分组折叠行）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // 3×4 白瓷横向胶囊 + 2 条宽幅微晶拨杆卡（统一收纳于精致凹槽）
                    .child(self.render_bento_controls(pal, cx))
                    // 高频快捷动作流（字阶轻盈、末端纤细快捷键徽标）
                    .child(
                        v_flex()
                            .w_full()
                            .py(crate::typography::spx(2.0))
                            .gap(crate::typography::spx(1.5))
                            .child(self.render_action_row(
                                "settings",
                                "settings",
                                i18n::t("tray.settings"),
                                "",
                                pal,
                                |this, _, _, cx| this.run_tray_action("openSettings", cx),
                                cx,
                            ))
                            .when(capture_active, |col| {
                                col.child(self.render_action_row(
                                    "screenshot",
                                    "camera",
                                    i18n::t("tray.capture"),
                                    &self.shortcuts.screenshot,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("screenshot", cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "delayed-capture",
                                    "alarm-clock",
                                    i18n::t_or("", "延时截图 (3秒)", "Delayed Capture (3s)"),
                                    &self.shortcuts.delayed_capture,
                                    pal,
                                    |this, _, _, cx| this.run_delayed_capture(3, cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "recording",
                                    "video",
                                    i18n::t("tray.recording"),
                                    &self.shortcuts.recording,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("recording", cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "pin-paste",
                                    "pin",
                                    i18n::t("tray.pinPaste"),
                                    &self.shortcuts.pin_paste,
                                    pal,
                                    |this, _, _, cx| this.run_pin_paste(cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "pin-undo-close",
                                    "undo-2",
                                    i18n::t_or("", "恢复误关贴图", "Restore Closed Pin"),
                                    &self.shortcuts.pin_undo_close,
                                    pal,
                                    |this, _, _, cx| this.run_undo_close_pin(cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "open-translator",
                                    "globe",
                                    i18n::t_or("", "独立翻译窗", "Translator Window"),
                                    &self.shortcuts.translator,
                                    pal,
                                    |this, _, _, cx| this.run_open_translator(cx),
                                    cx,
                                ))
                            })
                            .when(self.screen_annotator_enabled, |col| {
                                col.child(self.render_action_row(
                                    "screen-annotator",
                                    "pencil",
                                    i18n::t("tray.screenAnnotator"),
                                    &self.shortcuts.screen_annotator,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("screenAnnotator", cx),
                                    cx,
                                ))
                            })
                            .when(search_active, |col| {
                                col.child(self.render_action_row(
                                    "search",
                                    "search",
                                    i18n::t("tray.search"),
                                    &self.shortcuts.search,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("search", cx),
                                    cx,
                                ))
                            })
                            .when(clipboard_active, |col| {
                                col.child(self.render_action_row(
                                    "clipboard",
                                    "clipboard-list",
                                    i18n::t("tray.clipboard"),
                                    &self.shortcuts.clipboard,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("clipboard", cx),
                                    cx,
                                ))
                            })
                            .when(todo_active, |col| {
                                col.child(self.render_action_row(
                                    "todo",
                                    "square-check",
                                    i18n::t("tray.openTodo"),
                                    &self.shortcuts.todo,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("todo", cx),
                                    cx,
                                ))
                            })
                            .when(self.remote_boost_enabled, |col| {
                                col.child(self.render_action_row(
                                    "emergency-flush",
                                    "rotate-ccw",
                                    i18n::t("tray.emergencyFlush"),
                                    &self.shortcuts.emergency_flush,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("emergencyFlush", cx),
                                    cx,
                                ))
                            }),
                    )
                    // 贴图与分组管理专区（极细隔线 + 扁平折叠行）
                    .when(capture_active, |col| {
                        col.child(div().my(crate::typography::spx(2.0)).child(flat_divider(pal)))
                            .child(self.render_pin_group_section(pal, cx))
                    })
                    .overflow_y_scrollbar(),
            )
            // 3. 精致底栏（柔和凹槽权限钮 + 弹性自适应退出胶囊）
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .pt(crate::typography::spx(5.0))
                    .gap(crate::typography::spx(6.0))
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_h(crate::typography::spx(31.0))
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("tray-elevate-toggle")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .h(crate::typography::spx(31.0))
                                    .px(crate::typography::spx(10.0))
                                    .rounded(crate::typography::spx(7.0))
                                    .bg(footer_well_bg)
                                    .border_1()
                                    .border_color(footer_well_bd)
                                    .gap(crate::typography::spx(6.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(elevate_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_elevated(cx);
                                    }))
                                    .child(
                                        div().flex_shrink_0().child(
                                            lucide_svg(
                                                if self.elevated {
                                                    "shield-check"
                                                } else {
                                                    "shield"
                                                },
                                                13.5,
                                            )
                                            .text_color(if self.elevated {
                                                pal.success
                                            } else {
                                                pal.text_secondary
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(elevate_label),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("tray-quit-btn")
                                    .min_w(crate::typography::spx(74.0))
                                    .max_w(crate::typography::spx(124.0))
                                    .flex_shrink_0()
                                    .h(crate::typography::spx(31.0))
                                    .px(crate::typography::spx(10.0))
                                    .rounded(crate::typography::spx(7.0))
                                    .bg(exit_tint_bg)
                                    .border_1()
                                    .border_color(exit_tint_bd)
                                    .gap(crate::typography::spx(5.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(exit_tip.clone()).build(w, cx)
                                    })
                                    .hover(|s| {
                                        s.bg(hex_alpha(0xE11D48, if pal.dark { 0x2B } else { 0x1A }))
                                            .border_color(hex_alpha(
                                                0xE11D48,
                                                if pal.dark { 0x52 } else { 0x42 },
                                            ))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_tray_action("exit", cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg("log-out", crate::typography::scale_dim(13.0)).text_color(pal.danger)),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.danger)
                                            .child(exit_label),
                                    ),
                            ),
                    ),
            );

        animated_popup_enter(SharedString::from(format!("tray-enter-{}", self.show_gen)), panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_modules_cover_exact_14_registry_items_including_todo() {
        assert_eq!(TRAY_MODULES.len(), 14);
        assert!(TRAY_MODULES.iter().any(|m| m.id == "todo"));
        let grid_count = TRAY_MODULES.iter().filter(|m| !m.wide).count();
        let wide_count = TRAY_MODULES.iter().filter(|m| m.wide).count();
        assert_eq!(grid_count, 12);
        assert_eq!(wide_count, 2);
    }

    #[test]
    fn compact_shortcut_normalizes_verbose_names() {
        assert_eq!(format_compact_shortcut("Control+Shift+PrintScreen"), "Ctrl+Shift+PrtSc");
        assert_eq!(format_compact_shortcut("Alt+Escape"), "Alt+Esc");
        assert_eq!(format_compact_shortcut("Ctrl+Alt+Bksp"), "Ctrl+Alt+Backspace");
        assert_eq!(format_compact_shortcut("  "), "");
    }

    #[test]
    fn update_banner_and_pin_group_parsers_handle_json_payloads() {
        let banner = parse_update_banner(&json!({
            "hasUpdate": true,
            "badgeVisible": true,
            "status": "downloading",
            "latestVersion": "v2.8.0",
            "progress": 64,
            "readyToInstall": false
        }))
        .expect("banner parsed");
        assert!(banner.badge_visible);
        assert_eq!(banner.progress, 64);

        let pins = parse_pin_group_state(&json!({
            "totalCount": 3,
            "ungroupedCount": 1,
            "activeFilter": 1,
            "allHidden": false,
            "nextAvailableGroupId": 2,
            "groups": [{
                "id": 1,
                "count": 2,
                "shortLabel": "设计稿",
                "customName": "设计稿",
                "customColorHex": "#10B981",
                "colorHex": "#10B981",
                "hasCustomization": true
            }]
        }));
        assert_eq!(pins.total_count, 3);
        assert_eq!(pins.groups.len(), 1);
        assert_eq!(pins.groups[0].color_hex, 0x10B981);
        assert_eq!(pins.groups[0].short_label, "设计稿");
        assert!(pins.groups[0].has_custom_meta());
        assert_eq!(pins.editable_catalog().len(), 6);
        assert_eq!(pins.resolved_presets().len(), 12);
    }

    #[test]
    fn tray_module_toggles_enforce_plugins_set_enabled_single_source_of_truth() {
        let src = include_str!("tray_view.rs");
        assert!(
            !src.contains("\"gesture.updateSettings\""),
            "tray gesture toggle must route through plugins.setEnabled SSOT, never gesture.updateSettings"
        );
        assert!(
            !src.contains("\"remote.updateSettings\""),
            "tray remote_boost toggle must route through plugins.setEnabled SSOT, never remote.updateSettings"
        );
        assert!(
            TRAY_MODULES.iter().any(|m| m.id == "search" && m.label == "搜索"),
            "tray search label must stay unified as 搜索"
        );
    }

    #[test]
    fn tray_snapshot_parser_unpacks_all_7_domains_and_falls_back_on_error() {
        let snap = json!({
            "success": true,
            "general": { "elevated": true, "theme": "dark", "accentColor": "emerald" },
            "plugins": [
                { "id": "capture", "enabled": true, "active": true },
                { "id": "search", "enabled": true, "active": true }
            ],
            "hotkeys": [
                { "name": "Toggle Search", "shortcut": "Alt+Space" },
                { "name": "Screenshot", "shortcut": "F1" }
            ],
            "updateState": { "hasUpdate": false, "badgeVisible": false },
            "gestureState": { "enabled": true, "paused": true },
            "pinGroups": { "totalCount": 2, "ungroupedCount": 2, "groups": [] },
            "remoteSettings": { "enabled": true, "emergencyShortcut": "Ctrl+Alt+F12" }
        });
        let patches = parse_tray_snapshot_patches(&snap).expect("valid snapshot");
        assert_eq!(patches.len(), 7);

        // 后端未实现 / 报错 -> 返回 None 触发平滑回退 7 路独立 RPC
        assert!(parse_tray_snapshot_patches(&json!({ "error": "unknown method" })).is_none());
        assert!(parse_tray_snapshot_patches(&json!({ "success": false })).is_none());
        assert!(parse_tray_snapshot_patches(&json!({})).is_none());
    }

    #[test]
    fn tray_shortcuts_default_and_hotkey_patch_cover_delayed_capture_and_pin_undo() {
        let dft = TrayShortcuts::default();
        assert_eq!(dft.pin_undo_close, "Shift+F3");
        assert_eq!(dft.translator, "Alt+Shift+T");
        assert_eq!(dft.screen_annotator, "Ctrl+Alt+D");
        assert!(dft.delayed_capture.is_empty());

        let patch = parse_hotkeys_patch(&json!([
            { "name": "Delayed Capture", "shortcut": "Ctrl+Shift+F1" },
            { "name": "Pin Undo Close", "shortcut": "Shift+F3" },
            { "name": "Open Translator", "shortcut": "Alt+Shift+T" },
            { "name": "Toggle Screen Annotator", "shortcut": "Ctrl+Alt+D" }
        ]))
        .expect("hotkeys patch parsed");
        match patch {
            TrayAsyncPatch::Hotkeys(map) => {
                assert_eq!(map.get("Delayed Capture").map(String::as_str), Some("Ctrl+Shift+F1"));
                assert_eq!(map.get("Pin Undo Close").map(String::as_str), Some("Shift+F3"));
                assert_eq!(map.get("Open Translator").map(String::as_str), Some("Alt+Shift+T"));
                assert_eq!(
                    map.get("Toggle Screen Annotator").map(String::as_str),
                    Some("Ctrl+Alt+D")
                );
            }
            _ => panic!("expected Hotkeys patch"),
        }
        let sa_patch = parse_screen_annotator_state_patch(&json!({ "enabled": false }))
            .expect("screenAnnotator patch parsed");
        assert!(matches!(
            sa_patch,
            TrayAsyncPatch::ScreenAnnotatorState { enabled: false }
        ));
        // 核验默认托盘高度已为「独立翻译窗 + 屏幕画图」行留足空间（绝不溢出截断）
        const { assert!(TRAY_DEFAULT_HEIGHT_DIP >= 684.0); }
    }

    #[test]
    fn tray_hot_toggle_keeps_restart_banner_hidden_unless_extension_needs_restart() {
        assert_eq!(parse_toggle_plugin_response(&json!({ "success": true, "restartRequired": false })), (true, false));
        assert_eq!(parse_toggle_plugin_response(&json!({ "success": true, "restartRequired": true })), (true, true));
        let hot_off = parse_plugins_patch(&json!([
            { "id": "gesture", "enabled": false, "active": false, "restartRequired": false },
            { "id": "capture", "enabled": true, "active": true, "restartRequired": false }
        ])).expect("plugins patch");
        assert!(matches!(hot_off, TrayAsyncPatch::Plugins { ref active, pending_restart: Some(false) } if !active.contains("gesture") && active.contains("capture")));
        let ext_pending = parse_plugins_patch(&json!([
            { "id": "gesture", "enabled": false, "active": false, "restartRequired": false },
            { "id": "third_party_ext", "enabled": false, "active": false, "restartRequired": true }
        ])).expect("plugins patch");
        assert!(matches!(ext_pending, TrayAsyncPatch::Plugins { pending_restart: Some(true), .. }));
    }
}
