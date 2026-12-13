// ─────────────────────────────────────────────────────────────────────────────
// tray_view.rs — Tools3000 原生 GPUI 托盘右键控制中心 (TrayMenuView)
//
// 视觉与体验基准：
//   - 332px 精巧三段式高定浮层（吸顶状态头 + 弹性滚动主体 + 吸底权限/退出栏）；
//   - 14 模块克制单色 Bento 控制舱（13 枚紧凑胶囊 + 满宽远控增强 Switch 卡，含独立待办模块）；
//   - 完整快捷工具动作流（附真实快捷键键帽）+ 贴图分组管理专区（带二次确认防误触）；
//   - 300ms 宽限期后 80ms 外点/失焦自动收起看门狗（豁免任务栏/托盘溢出区）+ Esc 即刻收起。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    animated_popup_enter, brand_logo_badge, floating_shadows, kbd_cap, BTN_H_COMFORT,
    BTN_H_COMPACT, BTN_H_STANDARD,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, should_auto_dismiss_popup,
};

pub const TRAY_WINDOW_TITLE: &str = "Tools3000 托盘菜单";
const WATCHDOG_INTERVAL_MS: u64 = 80;
const AUTO_DISMISS_GRACE_MS: u64 = 300;

#[derive(Debug, Clone, Copy)]
struct TrayModuleSpec {
    id: &'static str,
    plugin_id: &'static str,
    aliases: &'static [&'static str],
    label: &'static str,
    sub_label: Option<&'static str>,
    icon: &'static str,
    wide: bool,
}

const TRAY_MODULES: &[TrayModuleSpec] = &[
    TrayModuleSpec {
        id: "capture",
        plugin_id: "capture",
        aliases: &[],
        label: "截图录屏",
        sub_label: None,
        icon: "camera",
        wide: false,
    },
    TrayModuleSpec {
        id: "clipboard",
        plugin_id: "clipboard",
        aliases: &[],
        label: "剪贴板",
        sub_label: None,
        icon: "clipboard-list",
        wide: false,
    },
    TrayModuleSpec {
        id: "gesture",
        plugin_id: "gesture",
        aliases: &[],
        label: "鼠标手势",
        sub_label: None,
        icon: "mouse",
        wide: false,
    },
    TrayModuleSpec {
        id: "text_expander",
        plugin_id: "text_expander",
        aliases: &["textexpander"],
        label: "快捷短语",
        sub_label: None,
        icon: "text-cursor-input",
        wide: false,
    },
    TrayModuleSpec {
        id: "window_manager",
        plugin_id: "window_manager",
        aliases: &["windowmanager"],
        label: "窗口管理",
        sub_label: None,
        icon: "layout-grid",
        wide: false,
    },
    TrayModuleSpec {
        id: "keyboard_remapper",
        plugin_id: "keyboard_remapper",
        aliases: &["keyboardremapper"],
        label: "按键改键",
        sub_label: None,
        icon: "keyboard-remap",
        wide: false,
    },
    TrayModuleSpec {
        id: "search",
        plugin_id: "search",
        aliases: &[],
        label: "全局秒搜",
        sub_label: None,
        icon: "search",
        wide: false,
    },
    TrayModuleSpec {
        id: "dialogenhancer",
        plugin_id: "dialogenhancer",
        aliases: &["dialog_enhancer"],
        label: "文件跳转",
        sub_label: None,
        icon: "folder-symlink",
        wide: false,
    },
    TrayModuleSpec {
        id: "file_locksmith",
        plugin_id: "file_locksmith",
        aliases: &["filelocksmith"],
        label: "解锁占用",
        sub_label: None,
        icon: "lock-open",
        wide: false,
    },
    TrayModuleSpec {
        id: "quick_look",
        plugin_id: "quick_look",
        aliases: &["quicklook"],
        label: "空格预览",
        sub_label: None,
        icon: "eye",
        wide: false,
    },
    TrayModuleSpec {
        id: "keycast",
        plugin_id: "keycast",
        aliases: &[],
        label: "按键回显",
        sub_label: None,
        icon: "keyboard",
        wide: false,
    },
    TrayModuleSpec {
        id: "spotlight",
        plugin_id: "spotlight",
        aliases: &[],
        label: "鼠标特效",
        sub_label: None,
        icon: "sparkles",
        wide: false,
    },
    TrayModuleSpec {
        id: "todo",
        plugin_id: "todo",
        aliases: &[],
        label: "待办清单",
        sub_label: Some("My Day 每日待办与 Microsoft To Do 导入"),
        icon: "square-check",
        wide: true,
    },
    TrayModuleSpec {
        id: "remote_boost",
        plugin_id: "remote_boost",
        aliases: &["remote"],
        label: "远控增强",
        sub_label: Some("远程桌面热键透传与防卡键"),
        icon: "cast",
        wide: true,
    },
];

#[derive(Debug, Clone, Default)]
struct TrayShortcuts {
    screenshot: String,
    recording: String,
    pin_paste: String,
    search: String,
    clipboard: String,
    emergency_flush: String,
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
struct TrayPinGroupEntry {
    id: i32,
    count: usize,
    short_label: String,
    color_hex: u32,
}

#[derive(Debug, Clone)]
struct TrayPinGroupState {
    total_count: usize,
    ungrouped_count: usize,
    active_filter: i32,
    all_hidden: bool,
    next_available_group_id: i32,
    groups: Vec<TrayPinGroupEntry>,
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
    GeneralSettings {
        elevated: bool,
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
                "backspace" => "Bksp".to_string(),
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

fn parse_pin_group_state(val: &Value) -> TrayPinGroupState {
    let Some(obj) = val.as_object() else {
        return TrayPinGroupState::default();
    };
    const PRESET_COLORS: &[u32] = &[
        0x0EA5E9, 0x10B981, 0xF59E0B, 0xEC4899, 0x8B5CF6, 0x06B6D4,
        0xF97316, 0x84CC16, 0x6366F1, 0xEF4444, 0x14B8A6, 0xD946EF,
    ];
    let groups = obj
        .get("groups")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    let id = g.get("id").and_then(Value::as_i64)? as i32;
                    let count = g.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let custom = g
                        .get("customName")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    let short = if !custom.is_empty() {
                        custom.to_string()
                    } else {
                        g.get("shortLabel")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("G{id}"))
                    };
                    let fallback = PRESET_COLORS[((id.max(1) - 1) as usize) % PRESET_COLORS.len()];
                    let color_hex = g
                        .get("colorHex")
                        .and_then(Value::as_str)
                        .map(|s| parse_hex_color(s, fallback))
                        .unwrap_or(fallback);
                    Some(TrayPinGroupEntry {
                        id,
                        count,
                        short_label: short,
                        color_hex,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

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
    }
}

fn default_active_plugins() -> HashSet<String> {
    [
        "capture",
        "search",
        "clipboard",
        "text_expander",
        "textexpander",
        "gesture",
        "keycast",
        "spotlight",
        "dialogenhancer",
        "dialog_enhancer",
        "file_locksmith",
        "filelocksmith",
        "quick_look",
        "quicklook",
        "todo",
        "remote_boost",
        "remote",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
}

pub struct TrayMenuView {
    dark: bool,
    accent: String,
    invoker_dock_hwnd: i64,
    shown_at: Instant,
    show_gen: u64,
    watchdog_gen: u64,

    active_plugins: HashSet<String>,
    gesture_enabled: bool,
    gesture_paused: bool,
    remote_boost_enabled: bool,
    elevated: bool,
    elevating: bool,
    pending_restart: bool,
    shortcuts: TrayShortcuts,
    update_banner: TrayUpdateBanner,
    pin_groups: TrayPinGroupState,
    pin_expanded: bool,
    pending_pin_confirm: Option<PendingPinConfirm>,

    pending_patches: Arc<Mutex<Vec<TrayAsyncPatch>>>,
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
        let mut subs = Vec::new();
        let win_handle = window.window_handle();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() == win_handle
                && ev.keystroke.key.eq_ignore_ascii_case("escape")
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.platform
            {
                hide_own_window_by_title(TRAY_WINDOW_TITLE);
                cx.stop_propagation();
            }
        }));

        let mut view = Self {
            dark,
            accent,
            invoker_dock_hwnd,
            shown_at: Instant::now(),
            show_gen: 1,
            watchdog_gen: 0,
            active_plugins: default_active_plugins(),
            gesture_enabled: true,
            gesture_paused: false,
            remote_boost_enabled: true,
            elevated: false,
            elevating: false,
            pending_restart: false,
            shortcuts: TrayShortcuts::default(),
            update_banner: TrayUpdateBanner::default(),
            pin_groups: TrayPinGroupState::default(),
            pin_expanded: false,
            pending_pin_confirm: None,
            pending_patches: Arc::new(Mutex::new(Vec::new())),
            _subscriptions: subs,
        };
        view.on_shown(invoker_dock_hwnd, cx);
        view
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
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
    #[allow(dead_code)]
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
                if self.pin_groups.total_count > 0 {
                    self.pin_expanded = true;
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

    fn push_patch(queue: &Arc<Mutex<Vec<TrayAsyncPatch>>>, patch: TrayAsyncPatch) {
        if let Ok(mut g) = queue.lock() {
            g.push(patch);
        }
    }

    fn schedule_patch_drain(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for _ in 0..35 {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let mut drained = false;
                let ok = this
                    .update(cx, |view, cx| {
                        if view.drain_patches() {
                            drained = true;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                if drained {
                    // 再宽容观察 2 轮收拢并发 RPC 返回
                    continue;
                }
            }
        })
        .detach();
    }

    fn drain_patches(&mut self) -> bool {
        let patches: Vec<TrayAsyncPatch> = self
            .pending_patches
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();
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
                TrayAsyncPatch::GeneralSettings { elevated } => {
                    self.elevated = elevated;
                    self.elevating = false;
                }
                TrayAsyncPatch::UpdateState(banner) => {
                    self.update_banner = banner;
                }
                TrayAsyncPatch::Hotkeys(map) => {
                    if let Some(s) = map.get("Screenshot") {
                        self.shortcuts.screenshot = s.clone();
                    }
                    if let Some(s) = map.get("Record") {
                        self.shortcuts.recording = s.clone();
                    }
                    if let Some(s) = map.get("Pin Paste") {
                        self.shortcuts.pin_paste = s.clone();
                    }
                    if let Some(s) = map.get("Toggle Search") {
                        self.shortcuts.search = s.clone();
                    }
                    if let Some(s) = map.get("Toggle Clipboard") {
                        self.shortcuts.clipboard = s.clone();
                    }
                }
                TrayAsyncPatch::PinGroups(state) => {
                    let had_pins = self.pin_groups.total_count > 0;
                    self.pin_groups = state;
                    if self.pin_groups.total_count > 0 && !had_pins {
                        self.pin_expanded = true;
                    }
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

    pub fn refresh_from_ipc(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.pending_patches.clone();

        // 1. plugins.getAll
        let q1 = q.clone();
        call_rpc("tray", "plugins.getAll", json!({}), move |val| {
            let Some(arr) = val.as_array() else {
                return;
            };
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
                if enabled && is_active {
                    if let Some(id) = p.get("id").and_then(Value::as_str) {
                        active.insert(id.to_string());
                        for a in expand_plugin_aliases(id) {
                            active.insert(a.to_string());
                        }
                    }
                }
            }
            Self::push_patch(
                &q1,
                TrayAsyncPatch::Plugins {
                    active,
                    pending_restart: if has_restart_flag {
                        Some(any_restart)
                    } else {
                        None
                    },
                },
            );
        });

        // 2. gesture.getState
        let q2 = q.clone();
        call_rpc("tray", "gesture.getState", json!({}), move |val| {
            if val.is_object() {
                let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let paused = val.get("paused").and_then(Value::as_bool).unwrap_or(false);
                Self::push_patch(&q2, TrayAsyncPatch::GestureState { enabled, paused });
            }
        });

        // 3. remote.getSettings
        let q3 = q.clone();
        call_rpc("tray", "remote.getSettings", json!({}), move |val| {
            if val.is_object() {
                let enabled = val.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                let sc = val
                    .get("emergencyShortcut")
                    .and_then(Value::as_str)
                    .map(format_compact_shortcut);
                Self::push_patch(
                    &q3,
                    TrayAsyncPatch::RemoteSettings {
                        enabled,
                        emergency_shortcut: sc,
                    },
                );
            }
        });

        // 4. general.getSettings
        let q4 = q.clone();
        call_rpc("tray", "general.getSettings", json!({}), move |val| {
            if let Some(elevated) = val.get("elevated").and_then(Value::as_bool) {
                Self::push_patch(&q4, TrayAsyncPatch::GeneralSettings { elevated });
            }
        });

        // 5. app.getUpdateState
        let q5 = q.clone();
        call_rpc("tray", "app.getUpdateState", json!({}), move |val| {
            if let Some(banner) = parse_update_banner(&val) {
                Self::push_patch(&q5, TrayAsyncPatch::UpdateState(banner));
            }
        });

        // 6. hotkey.getAll
        let q6 = q.clone();
        call_rpc("tray", "hotkey.getAll", json!({}), move |val| {
            let Some(arr) = val.as_array() else {
                return;
            };
            let mut map = HashMap::new();
            for item in arr {
                if let (Some(name), Some(sc)) = (
                    item.get("name").and_then(Value::as_str),
                    item.get("shortcut").and_then(Value::as_str),
                ) {
                    map.insert(name.to_string(), format_compact_shortcut(sc));
                }
            }
            Self::push_patch(&q6, TrayAsyncPatch::Hotkeys(map));
        });

        // 7. capture.pinGroupControl
        let q7 = q.clone();
        call_rpc("tray", "capture.pinGroupControl", json!({}), move |val| {
            if val.is_object() {
                Self::push_patch(&q7, TrayAsyncPatch::PinGroups(parse_pin_group_state(&val)));
            }
        });

        self.schedule_patch_drain(cx);
    }

    fn is_module_active(&self, spec: &TrayModuleSpec) -> bool {
        match spec.id {
            "gesture" => {
                self.active_plugins.contains("gesture")
                    && self.gesture_enabled
                    && !self.gesture_paused
            }
            "remote_boost" => self.remote_boost_enabled,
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
        self.active_plugins.contains("gesture") && self.gesture_enabled && self.gesture_paused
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
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
                    let rr = val
                        .get("restartRequired")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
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
        // 1. 插件本身未启用 -> 启用手势插件
        if !self.active_plugins.contains("gesture") {
            self.active_plugins.insert("gesture".into());
            self.gesture_enabled = true;
            self.gesture_paused = false;
            cx.notify();
            if is_ipc_connected() {
                let q = self.pending_patches.clone();
                call_rpc(
                    "tray",
                    "plugins.setEnabled",
                    json!({ "id": "gesture", "enabled": true }),
                    move |val| {
                        let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
                        let rr = val
                            .get("restartRequired")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        Self::push_patch(
                            &q,
                            TrayAsyncPatch::TogglePluginDone {
                                id: "gesture".into(),
                                aliases: Vec::new(),
                                will_enable: true,
                                ok,
                                restart_required: rr,
                            },
                        );
                        if !ok {
                            Self::push_patch(
                                &q,
                                TrayAsyncPatch::GestureMutated {
                                    enabled: Some(false),
                                    paused: Some(false),
                                },
                            );
                        }
                    },
                );
                self.schedule_patch_drain(cx);
            }
            return;
        }

        // 2. 已启用且临时暂停 -> 恢复运行而不改持久化开关
        if self.gesture_enabled && self.gesture_paused {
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

        // 3. 常规启停持久化开关
        let next = !self.gesture_enabled;
        self.gesture_enabled = next;
        self.gesture_paused = false;
        cx.notify();
        if is_ipc_connected() {
            let q = self.pending_patches.clone();
            call_rpc(
                "tray",
                "gesture.updateSettings",
                json!({ "enabled": next }),
                move |val| {
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
                    if !ok {
                        Self::push_patch(
                            &q,
                            TrayAsyncPatch::GestureMutated {
                                enabled: Some(!next),
                                paused: None,
                            },
                        );
                    }
                },
            );
            self.schedule_patch_drain(cx);
        }
    }

    fn toggle_remote_boost(&mut self, next: bool, cx: &mut Context<Self>) {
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
                "remote.updateSettings",
                json!({ "enabled": next }),
                move |val| {
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(true);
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
                "todo" => push_host_command(HostUiCommand::ShowTodo { view: None }),
                "search" => push_host_command(HostUiCommand::ShowSearch {
                    initial_query: None,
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
                push_host_command(HostUiCommand::ShowTodo { view: None });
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
            "新版本".to_string()
        } else {
            self.update_banner.latest_version.clone()
        };
        let title_text = if downloading {
            format!("正在下载更新 {}%", self.update_banner.progress)
        } else if ready {
            format!("{ver} 已就绪，可立即安装")
        } else {
            format!("发现新版本 {ver}")
        };
        let btn_label = if downloading {
            format!("{}%", self.update_banner.progress)
        } else if ready {
            "安装".to_string()
        } else {
            "下载".to_string()
        };

        v_flex()
            .mt(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(if ready {
                hex_alpha(0x10B981, if pal.dark { 0x24 } else { 0x14 })
            } else {
                pal.accent_soft
            })
            .border_1()
            .border_color(if ready {
                hex_alpha(0x10B981, if pal.dark { 0x60 } else { 0x45 })
            } else {
                pal.accent_border
            })
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .id("tray-update-open-about")
                            .flex_1()
                            .overflow_hidden()
                            .gap(px(8.0))
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_tray_action("openAbout", cx);
                            }))
                            .child(if downloading {
                                Spinner::new().color(pal.accent).into_any_element()
                            } else if ready {
                                lucide_svg("check", 15.0)
                                    .text_color(pal.success)
                                    .into_any_element()
                            } else {
                                lucide_svg("download", 15.0)
                                    .text_color(pal.accent)
                                    .into_any_element()
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(title_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_secondary)
                                            .child("点击查看更新日志"),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("tray-update-action")
                            .primary()
                            .h(px(BTN_H_COMPACT))
                            .px(px(12.0))
                            .label(btn_label)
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
        h_flex()
            .mt(px(8.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(10.0))
            .bg(hex_alpha(0xD97706, if pal.dark { 0x26 } else { 0x14 }))
            .border_1()
            .border_color(hex_alpha(0xD97706, if pal.dark { 0x60 } else { 0x45 }))
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                h_flex()
                    .gap(px(7.0))
                    .items_center()
                    .child(lucide_svg("refresh-cw", 14.0).text_color(pal.warning))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child("模块变更需重启生效"),
                    ),
            )
            .child(
                Button::new("tray-restart-now")
                    .outline()
                    .h(px(BTN_H_COMPACT))
                    .px(px(10.0))
                    .label("立即重启")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_restart = false;
                        hide_own_window_by_title(TRAY_WINDOW_TITLE);
                        if is_ipc_connected() {
                            call_rpc("tray", "app.restart", json!({}), |_| {});
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_bento_controls(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let grid_items: Vec<TrayModuleSpec> =
            TRAY_MODULES.iter().copied().filter(|m| !m.wide).collect();
        let wide_items: Vec<TrayModuleSpec> =
            TRAY_MODULES.iter().copied().filter(|m| m.wide).collect();

        let mut grid_rows = v_flex().gap(px(6.0));
        for row_chunk in grid_items.chunks(3) {
            let mut row = h_flex().gap(px(6.0)).w_full();
            for spec in row_chunk {
                let spec_copy = *spec;
                let active = self.is_module_active(spec);
                let paused = spec.id == "gesture" && self.is_gesture_paused_visual();
                let dot_color: Hsla = if paused {
                    pal.warning
                } else if active {
                    pal.success
                } else {
                    pal.border_strong
                };

                row = row.child(
                    v_flex()
                        .id(SharedString::from(format!("tray-mod-{}", spec.id)))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(54.0))
                        .px(px(7.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .justify_between()
                        .cursor_pointer()
                        .bg(if active {
                            pal.accent_soft
                        } else if paused {
                            hex_alpha(0xD97706, if pal.dark { 0x20 } else { 0x12 })
                        } else {
                            pal.surface_elevated
                        })
                        .border_1()
                        .border_color(if active {
                            pal.accent_border
                        } else if paused {
                            hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x42 })
                        } else {
                            pal.border_hairline
                        })
                        .hover(|s| {
                            s.bg(if active {
                                pal.accent_soft
                            } else {
                                pal.surface_hover
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_module(spec_copy, cx);
                        }))
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    lucide_svg(spec.icon, 15.0).text_color(if active {
                                        pal.accent
                                    } else if paused {
                                        pal.warning
                                    } else {
                                        pal.text_muted
                                    }),
                                )
                                .child(div().size(px(6.5)).rounded(px(99.0)).bg(dot_color)),
                        )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.0))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                pal.text_primary
                            } else if paused {
                                pal.warning
                            } else {
                                pal.text_secondary
                            })
                            .truncate()
                            .child(if paused { "手势已停" } else { spec.label }),
                    ),
                );
            }
            for _ in row_chunk.len()..3 {
                row = row.child(div().flex_1().min_w(px(0.0)));
            }
            grid_rows = grid_rows.child(row);
        }

        for spec in wide_items {
            let active = self.is_module_active(&spec);
            grid_rows = grid_rows.child(
                h_flex()
                    .id(SharedString::from(format!("tray-wide-{}", spec.id)))
                    .w_full()
                    .px(px(11.0))
                    .py(px(9.0))
                    .rounded(px(11.0))
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .bg(if active {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border_1()
                    .border_color(if active {
                        pal.accent_border
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| {
                        s.bg(if active {
                            pal.accent_soft
                        } else {
                            pal.surface_hover
                        })
                    })
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("tray-wide-body-{}", spec.id)))
                            .flex_1()
                            .overflow_hidden()
                            .gap(px(9.0))
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_remote_boost(!active, cx);
                            }))
                            .child(
                                div()
                                    .size(px(30.0))
                                    .rounded(px(8.0))
                                    .bg(if active {
                                        pal.surface_bg
                                    } else {
                                        pal.surface_hover
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(spec.icon, 15.0).text_color(if active {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(spec.label),
                                    )
                                    .when_some(spec.sub_label, |col, sub| {
                                        col.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(pal.text_muted)
                                                .truncate()
                                                .child(sub),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        Switch::new("tray-remote-boost-switch")
                            .checked(active)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle_remote_boost(*checked, cx);
                            })),
                    ),
            );
        }

        grid_rows
    }

    fn render_action_row(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        shortcut: &str,
        pal: GpuiPalette,
        on_click: impl Fn(&mut Self, &gpui_kit::ClickEvent, &mut Window, &mut Context<Self>)
            + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sc = shortcut.trim().to_string();
        h_flex()
            .id(SharedString::from(format!("tray-act-{id}")))
            .w_full()
            .h(px(BTN_H_COMFORT))
            .px(px(10.0))
            .rounded(px(9.0))
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(pal.surface_hover))
            .on_click(cx.listener(on_click))
            .child(
                h_flex()
                    .flex_1()
                    .overflow_hidden()
                    .gap(px(9.0))
                    .items_center()
                    .child(lucide_svg(icon, 15.5).text_color(pal.text_secondary))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(label),
                    ),
            )
            .when(!sc.is_empty(), |row| row.child(kbd_cap(sc, pal)))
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

        let summary = if group_count > 0 {
            format!("{} 张 · {} 组", st.total_count, group_count)
        } else if st.total_count > 0 {
            format!("{} 张贴图", st.total_count)
        } else {
            "暂无贴图".to_string()
        };

        v_flex()
            .w_full()
            .rounded(px(11.0))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .p(px(8.0))
            .gap(px(8.0))
            // 折叠头
            .child(
                h_flex()
                    .id("tray-pin-toggle-expand")
                    .w_full()
                    .h(px(BTN_H_COMPACT))
                    .px(px(6.0))
                    .rounded(px(8.0))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.surface_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pin_expanded = !this.pin_expanded;
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("layers", 15.0).text_color(pal.accent))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("贴图与分组"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(99.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(summary),
                            )
                            .child(
                                lucide_svg(
                                    if self.pin_expanded {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    14.0,
                                )
                                .text_color(pal.text_muted),
                            ),
                    ),
            )
            // 展开详情区
            .when(self.pin_expanded, |col| {
                col.child(
                    v_flex()
                        .gap(px(8.0))
                        // 顶部新建 / 自动归组行
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    Button::new("tray-pin-new-group")
                                        .primary()
                                        .flex_1()
                                        .h(px(BTN_H_COMPACT))
                                        .px(px(10.0))
                                        .icon(t3k_btn_icon("plus"))
                                        .label(if can_create_more {
                                            "新建分组"
                                        } else {
                                            "已达上限"
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if can_create_more {
                                                this.send_pin_group_control(
                                                    json!({ "createNewGroup": true }),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .when(st.ungrouped_count >= 1, |row| {
                                    row.child(
                                        Button::new("tray-pin-auto-group")
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(10.0))
                                            .icon(t3k_btn_icon("layers"))
                                            .label("自动归组")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_pin_group_control(
                                                    json!({ "autoGroupUngrouped": true }),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                        // 分组筛选胶囊
                        .when(has_any, |inner| {
                            let all_active = st.active_filter == -1;
                            let ungrouped_active = st.active_filter == 0;
                            inner.child(
                                h_flex()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .id("tray-pin-filter-all")
                                            .px(px(9.0))
                                            .py(px(4.5))
                                            .rounded(px(99.0))
                                            .cursor_pointer()
                                            .bg(if all_active {
                                                pal.accent
                                            } else {
                                                pal.surface_bg
                                            })
                                            .border_1()
                                            .border_color(if all_active {
                                                pal.accent
                                            } else {
                                                pal.border_hairline
                                            })
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if all_active {
                                                pal.on_accent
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
                                            .child(format!("全部 {}", st.total_count)),
                                    )
                                    .children(st.groups.iter().map(|grp| {
                                        let gid = grp.id;
                                        let active = st.active_filter == gid;
                                        let dot = Hsla::from(rgb(grp.color_hex));
                                        h_flex()
                                            .id(SharedString::from(format!("tray-pin-grp-{gid}")))
                                            .px(px(9.0))
                                            .py(px(4.5))
                                            .rounded(px(99.0))
                                            .gap(px(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                pal.accent_soft
                                            } else {
                                                pal.surface_bg
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                pal.accent_border
                                            } else {
                                                pal.border_hairline
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_pin_confirm = None;
                                                let next = if active { -1 } else { gid };
                                                this.send_pin_group_control(
                                                    json!({ "filterGroup": next }),
                                                    cx,
                                                );
                                            }))
                                            .child(div().size(px(7.0)).rounded(px(99.0)).bg(dot))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(format!("{} {}", grp.short_label, grp.count)),
                                            )
                                    }))
                                    .when(st.ungrouped_count > 0 || ungrouped_active, |row| {
                                        row.child(
                                            div()
                                                .id("tray-pin-filter-ungrouped")
                                                .px(px(9.0))
                                                .py(px(4.5))
                                                .rounded(px(99.0))
                                                .cursor_pointer()
                                                .bg(if ungrouped_active {
                                                    pal.accent_soft
                                                } else {
                                                    pal.surface_bg
                                                })
                                                .border_1()
                                                .border_color(if ungrouped_active {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if ungrouped_active {
                                                    pal.accent
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pending_pin_confirm = None;
                                                    let next = if ungrouped_active { -1 } else { 0 };
                                                    this.send_pin_group_control(
                                                        json!({ "filterGroup": next }),
                                                        cx,
                                                    );
                                                }))
                                                .child(format!("未分组 {}", st.ungrouped_count)),
                                        )
                                    }),
                            )
                        })
                        // 选中组专属操作栏
                        .when(is_group_selected, |inner| {
                            let target_gid = st.active_filter;
                            inner.child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(
                                        Button::new("tray-pin-arrange-grp")
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label("整理本组")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send_pin_group_control(
                                                    json!({ "arrangeGroup": target_gid }),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("tray-pin-dissolve-grp")
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label("解散分组")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_pin_confirm = None;
                                                this.send_pin_group_control(
                                                    json!({ "dissolveGroup": target_gid }),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("tray-pin-close-grp")
                                            .danger()
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label("关闭本组")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.pending_pin_confirm =
                                                    Some(PendingPinConfirm::CloseGroup(target_gid));
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        // 全部贴图全局操作栏
                        .when(st.total_count > 0, |inner| {
                            let hide_label = if st.all_hidden {
                                "显示全部"
                            } else {
                                "隐藏全部"
                            };
                            inner.child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(
                                        Button::new("tray-pin-arrange-all")
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label("整理全部")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_pin_group_control(
                                                    json!({ "arrangeAll": true }),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("tray-pin-toggle-hide")
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label(hide_label)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_pin_group_control(
                                                    json!({ "toggleHideAll": true }),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("tray-pin-close-all")
                                            .danger()
                                            .outline()
                                            .flex_1()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label("关闭全部")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pending_pin_confirm =
                                                    Some(PendingPinConfirm::CloseAll);
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        // 二次点击确认防误触条
                        .when_some(self.pending_pin_confirm.clone(), |inner, confirm| {
                            let (prompt, payload) = match confirm {
                                PendingPinConfirm::CloseGroup(gid) => (
                                    format!("确认关闭第 {gid} 组全部贴图？"),
                                    json!({ "closeGroup": gid }),
                                ),
                                PendingPinConfirm::CloseAll => (
                                    "确认关闭桌面全部贴图？".to_string(),
                                    json!({ "closeAll": true }),
                                ),
                            };
                            inner.child(
                                h_flex()
                                    .p(px(8.0))
                                    .rounded(px(9.0))
                                    .bg(hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x12 }))
                                    .border_1()
                                    .border_color(hex_alpha(
                                        0xE11D48,
                                        if pal.dark { 0x5A } else { 0x45 },
                                    ))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.danger)
                                            .child(prompt),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(4.0))
                                            .child(
                                                Button::new("tray-pin-confirm-ok")
                                                    .danger()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(10.0))
                                                    .label("确认")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.pending_pin_confirm = None;
                                                        this.send_pin_group_control(
                                                            payload.clone(),
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new("tray-pin-confirm-cancel")
                                                    .ghost()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(8.0))
                                                    .label("取消")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pending_pin_confirm = None;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                        }),
                )
            })
    }
}

impl Render for TrayMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = self.drain_patches();
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let active_cnt = self.active_module_count();
        let total_cnt = TRAY_MODULES.len();
        let capture_active = self.active_plugins.contains("capture");
        let search_active = self.active_plugins.contains("search");
        let clipboard_active = self.active_plugins.contains("clipboard");
        let todo_active = self.active_plugins.contains("todo");

        let panel = v_flex()
            .id("tray-menu-shell")
            .size_full()
            .rounded(px(14.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if pal.dark {
                pal.border_subtle
            } else {
                pal.border_strong
            })
            .shadow(floating_shadows(pal.dark))
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 吸顶固定头部
            .child(
                v_flex()
                    .w_full()
                    .px(px(12.0))
                    .pt(px(12.0))
                    .pb(px(10.0))
                    .bg(pal.titlebar_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(brand_logo_badge(pal, "T", 22.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child("Tools3000"),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent)
                                    .child(format!("{active_cnt} / {total_cnt}")),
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
            // 2. 中央弹性可滚动区
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .p(px(10.0))
                    .gap(px(10.0))
                    // 13 模块 Bento 控制舱
                    .child(self.render_bento_controls(pal, cx))
                    // 细分隔线
                    .child(div().h(px(1.0)).w_full().bg(pal.border_hairline))
                    // 快捷工具动作区
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(self.render_action_row(
                                "settings",
                                "settings",
                                "偏好设置",
                                "",
                                pal,
                                |this, _, _, cx| this.run_tray_action("openSettings", cx),
                                cx,
                            ))
                            .when(todo_active, |col| {
                                col.child(self.render_action_row(
                                    "todo",
                                    "square-check",
                                    "待办清单 To Do",
                                    "",
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("todo", cx),
                                    cx,
                                ))
                            })
                            .when(capture_active, |col| {
                                col.child(self.render_action_row(
                                    "screenshot",
                                    "camera",
                                    "区域截图",
                                    &self.shortcuts.screenshot,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("screenshot", cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "recording",
                                    "video",
                                    "屏幕录制",
                                    &self.shortcuts.recording,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("recording", cx),
                                    cx,
                                ))
                                .child(self.render_action_row(
                                    "pin-paste",
                                    "pin",
                                    "剪贴板贴图",
                                    &self.shortcuts.pin_paste,
                                    pal,
                                    |this, _, _, cx| this.run_pin_paste(cx),
                                    cx,
                                ))
                            })
                            .when(search_active, |col| {
                                col.child(self.render_action_row(
                                    "search",
                                    "search",
                                    "全局秒搜",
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
                                    "历史剪贴板",
                                    &self.shortcuts.clipboard,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("clipboard", cx),
                                    cx,
                                ))
                            })
                            .when(self.remote_boost_enabled, |col| {
                                col.child(self.render_action_row(
                                    "emergency-flush",
                                    "rotate-ccw",
                                    "释放远控卡键",
                                    &self.shortcuts.emergency_flush,
                                    pal,
                                    |this, _, _, cx| this.run_tray_action("emergencyFlush", cx),
                                    cx,
                                ))
                            }),
                    )
                    // 贴图与分组管理专区
                    .when(capture_active, |col| {
                        col.child(div().h(px(1.0)).w_full().bg(pal.border_hairline))
                            .child(self.render_pin_group_section(pal, cx))
                    })
                    .overflow_y_scrollbar(),
            )
            // 3. 吸底固定底栏
            .child(
                h_flex()
                    .w_full()
                    .px(px(10.0))
                    .py(px(10.0))
                    .bg(pal.titlebar_bg)
                    .border_t_1()
                    .border_color(pal.border_hairline)
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        Button::new("tray-elevate-toggle")
                            .when(self.elevated, |b| b.primary())
                            .when(!self.elevated, |b| b.outline())
                            .flex_1()
                            .h(px(BTN_H_STANDARD))
                            .px(px(10.0))
                            .icon(t3k_btn_icon("shield"))
                            .label(if self.elevating {
                                "正在切换权限..."
                            } else if self.elevated {
                                "降权标准运行"
                            } else {
                                "以管理员重启"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_elevated(cx);
                            })),
                    )
                    .child(
                        Button::new("tray-quit-btn")
                            .danger()
                            .outline()
                            .h(px(BTN_H_STANDARD))
                            .px(px(12.0))
                            .icon(t3k_btn_icon("log-out"))
                            .label("退出")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.run_tray_action("exit", cx);
                            })),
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
            "groups": [{ "id": 1, "count": 2, "shortLabel": "G1", "colorHex": "#10B981" }]
        }));
        assert_eq!(pins.total_count, 3);
        assert_eq!(pins.groups.len(), 1);
        assert_eq!(pins.groups[0].color_hex, 0x10B981);
    }
}
