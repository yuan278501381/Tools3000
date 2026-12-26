// ─────────────────────────────────────────────────────────────────────────────
// todo/quick_add.rs — Tools3000 独立轻量「极速添加待办」悬浮录入框 (#279)
//
// 体验基准（对标 Things 3 Quick Entry / Todoist Quick Add）：
//   - 无边框置顶居中微晶浮窗（540 x 156 DIP，多屏混合 DPI 自动缩放，5 档材质 + 深浅色 + RTL）；
//   - 呼出瞬间自动聚焦单行录入框，支持零鼠标键盘盲打或系统语音输入；
//   - Enter 原子写入 TodoStore 并广播 ReloadTodo 毫秒级刷新主窗，同时立即收起绝不打断工作流；
//   - Shift+Enter 连续录入不收起，支持灵感连发；
//   - 底部快捷一行：目标清单切换胶囊（我的一天 / 收集箱 / 自定义清单）、今日截止、重要星标、打开完整待办；
//   - 按 Esc 或点击窗外（且非中文 IME 选词态）自动优雅收起，闲置由内存治理自动回收。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use tools3000_todo_engine::{
    parse_natural_todo_at, parse_natural_todo_now, today_iso_date, QuickAddParams, TodoStore,
    LIST_MY_DAY, LIST_TASKS,
};
use super::ai_panel::render_nlp_preview_chips;
use tools3000_win32_shell::{
    apply_window_rect_two_stage, force_foreground_window, is_ime_composing,
    probe_backdrop_capabilities, window_dpi_scale,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{current_surface_material, hex_alpha, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    animated_popup_enter, flat_divider, floating_shadows, fpx, kbd_combo_compact, spx, t3k_button,
    t3k_input_bare, tools3000_brand_logo, BTN_H_COMPACT, R_CONTROL, R_OVERLAY, TYPE_SUBHEAD,
};
use crate::window_shell::{
    find_own_window_by_title, hide_own_window_by_title, is_own_window_visible,
    should_auto_dismiss_popup, sync_own_popup_backdrop_by_title,
};

pub const QUICK_ADD_WINDOW_TITLE: &str = "Tools3000 Quick Add";
pub const QUICK_ADD_WIDTH_DIP: f32 = 540.0;
pub const QUICK_ADD_HEIGHT_DIP: f32 = 156.0;

const WATCHDOG_INTERVAL_MS: u64 = 80;
const AUTO_DISMISS_GRACE_MS: u64 = 280;
const GOLDEN_TOP_RATIO: f64 = 0.30;

/// 极速录入目标清单（单一事实源：我的一天 / 收集箱 / 任意用户自定义清单）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickAddTarget {
    MyDay,
    Tasks,
    CustomList { id: String, name: String },
}

impl QuickAddTarget {
    pub fn display_label(&self) -> String {
        match self {
            QuickAddTarget::MyDay => i18n::tr_zh_str("我的一天"),
            QuickAddTarget::Tasks => i18n::tr_zh_str("收集箱"),
            QuickAddTarget::CustomList { name, .. } => name.clone(),
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            QuickAddTarget::MyDay => "sun",
            QuickAddTarget::Tasks => "layers",
            QuickAddTarget::CustomList { .. } => "list",
        }
    }

    pub fn view_id(&self) -> String {
        match self {
            QuickAddTarget::MyDay => LIST_MY_DAY.to_string(),
            QuickAddTarget::Tasks => LIST_TASKS.to_string(),
            QuickAddTarget::CustomList { id, .. } => id.clone(),
        }
    }
}

/// 纯函数：根据输入标题、目标清单、快捷开关及 0ms 离线自然语言解析构造 `QuickAddParams`（空标题返回 `None`）
pub fn build_quick_add_params(
    raw_title: &str,
    target: &QuickAddTarget,
    due_today: bool,
    important: bool,
    today_iso: &str,
) -> Option<QuickAddParams> {
    let normalized = raw_title
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    if normalized.is_empty() {
        return None;
    }
    let anchor = chrono::NaiveDate::parse_from_str(today_iso.trim(), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(9, 0, 0))
        .and_then(|ndt| chrono::TimeZone::from_local_datetime(&chrono::Local, &ndt).earliest())
        .unwrap_or_else(chrono::Local::now);
    let parsed = parse_natural_todo_at(&normalized, anchor, &[]);
    let title = if parsed.clean_title.trim().is_empty() {
        normalized
    } else {
        parsed.clean_title
    };
    let (list_id, in_my_day) = match target {
        QuickAddTarget::MyDay => (LIST_TASKS.to_string(), true),
        QuickAddTarget::Tasks => (LIST_TASKS.to_string(), false),
        QuickAddTarget::CustomList { id, .. } => (id.clone(), false),
    };
    let due_date = if !parsed.due_date.is_empty() {
        parsed.due_date
    } else if due_today {
        today_iso.trim().to_string()
    } else {
        String::new()
    };
    Some(QuickAddParams {
        title,
        list_id,
        in_my_day: in_my_day || parsed.in_my_day,
        important: important || parsed.important,
        due_date,
        reminder_at: parsed.reminder_at,
        recurrence: parsed.recurrence,
        recurrence_interval: parsed.recurrence_interval.max(1),
        recurrence_weekdays: parsed.recurrence_weekdays,
        extra_tags: parsed.tags,
        ..Default::default()
    })
}

/// 纯函数：在目标清单列表中按步进 `delta`（+1 / -1）安全循环切换索引
pub fn cycle_target_index(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let cur = current.min(len - 1) as isize;
    (cur + delta).rem_euclid(len as isize) as usize
}

/// 纯函数：按目标视图名匹配默认目标清单索引（默认回退索引 0「我的一天」）
pub fn resolve_initial_target_index(targets: &[QuickAddTarget], view: Option<&str>) -> usize {
    let Some(raw) = view.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "my_day" | "myday") {
        return 0;
    }
    if matches!(lower.as_str(), "tasks" | "inbox") {
        return targets
            .iter()
            .position(|t| matches!(t, QuickAddTarget::Tasks))
            .unwrap_or(0);
    }
    targets
        .iter()
        .position(|t| matches!(t, QuickAddTarget::CustomList { id, .. } if id == raw))
        .unwrap_or(0)
}

/// 纯函数：计算极速录入浮窗在目标显示器工作区内的物理像素落位矩形 `(x, y, phys_w, phys_h)`
/// - 水平严格居中，垂直位于工作区上方 30% 黄金录入高度；
/// - 全程自动乘以显示器 DPI 缩放并严格夹紧工作区边界，零越界裁切。
pub fn compute_quick_add_centered_rect_phys(
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    width_dip: f32,
    height_dip: f32,
    scale: f64,
) -> (i32, i32, i32, i32) {
    let s = scale.clamp(1.0, 4.0);
    let work_w = (work_right - work_left).max(360);
    let work_h = (work_bottom - work_top).max(200);
    let margin = (12.0 * s).round() as i32;
    let max_w = (work_w - margin * 2).max(320).min(work_w);
    let max_h = (work_h - margin * 2).max(140).min(work_h);
    let phys_w = ((width_dip as f64 * s).round() as i32).clamp(320.min(max_w), max_w);
    let phys_h = ((height_dip as f64 * s).round() as i32).clamp(140.min(max_h), max_h);

    let slack_x = (work_w - phys_w).max(0);
    let slack_y = (work_h - phys_h).max(0);
    let raw_x = work_left + slack_x / 2;
    let raw_y = work_top + ((slack_y as f64) * GOLDEN_TOP_RATIO).round() as i32;

    let min_x = work_left + margin.min(slack_x / 2);
    let max_x = (work_right - phys_w - margin).max(work_left);
    let min_y = work_top + margin.min(slack_y / 2);
    let max_y = (work_bottom - phys_h - margin).max(work_top);
    let x = raw_x.clamp(min_x.min(max_x), max_x);
    let y = raw_y.clamp(min_y.min(max_y), max_y);
    (x, y, phys_w, phys_h)
}

/// 预计算建窗瞬间的逻辑 DIP 初始坐标，避免冷启先闪现别处再跳回居中位置
pub fn predict_quick_add_origin_dip(width_dip: f32, height_dip: f32) -> Option<(f32, f32)> {
    let ui_scale = crate::window_shell::sync_ui_scale_for_cursor_monitor();
    let scaled_w = (width_dip * ui_scale).round();
    let scaled_h = (height_dip * ui_scale).round();
    let (wl, wt, wr, wb, scale) =
        crate::window_shell::cursor_or_point_monitor_work_and_scale(0, 0);
    let s = if scale.is_finite() && scale > 0.0 {
        scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let (x_phys, y_phys, _, _) =
        compute_quick_add_centered_rect_phys(wl, wt, wr, wb, scaled_w, scaled_h, s);
    Some(((x_phys as f64 / s) as f32, (y_phys as f64 / s) as f32))
}

/// 将极速录入浮窗居中落位至当前鼠标所在显示器（自动乘以 DPI 与全局 UI 缩放），并强破前台锁置顶聚焦
pub fn place_and_focus_quick_add_centered(width_dip: f32, height_dip: f32) -> bool {
    let Some(hwnd) = find_own_window_by_title(QUICK_ADD_WINDOW_TITLE) else {
        return false;
    };
    let ui_scale = crate::window_shell::sync_ui_scale_for_cursor_monitor();
    let scaled_w = (width_dip * ui_scale).round();
    let scaled_h = (height_dip * ui_scale).round();
    let (wl, wt, wr, wb, mon_scale) =
        crate::window_shell::cursor_or_point_monitor_work_and_scale(0, 0);
    let win_scale = window_dpi_scale(hwnd) as f64;
    let eff_scale = if mon_scale.is_finite() && mon_scale >= 1.0 {
        mon_scale.clamp(1.0, 4.0)
    } else {
        win_scale.max(1.0)
    };
    let (x, y, phys_w, phys_h) =
        compute_quick_add_centered_rect_phys(wl, wt, wr, wb, scaled_w, scaled_h, eff_scale);
    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, true, false);
    force_foreground_window(hwnd, false, true)
}

pub struct TodoQuickAddView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    last_locale_code: String,

    targets: Vec<QuickAddTarget>,
    target_idx: usize,
    due_today: bool,
    important: bool,

    added_in_session: usize,
    feedback_notice: Option<String>,
    error_notice: Option<String>,

    shown_at: Instant,
    show_gen: u64,
    watchdog_gen: u64,
    /// #474 非组字态已提交文本快照（IME 组字期间冻结 NLP 预览与输入框高度，防止候选框跳闪）
    committed_nlp_text: String,

    title_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl TodoQuickAddView {
    pub fn new(
        initial_view: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh("记一条待办... Enter 立即添加，Esc 取消"))
        });

        let mut subs = Vec::new();
        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();

        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            // #474 最高优先级 IME 组字态放行：绝不在拼音组字/候选选词期间抢走 Enter 或 Esc
            if let Some(ent) = weak_self.upgrade() {
                if ent.read(cx).is_input_ime_composing(cx) {
                    return;
                }
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if key.eq_ignore_ascii_case("escape") && !mods.control && !mods.alt && !mods.platform {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.dismiss_window(cx));
                } else {
                    let _ = hide_own_window_by_title(QUICK_ADD_WINDOW_TITLE);
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("enter")
                && !mods.control
                && !mods.alt
                && !mods.platform
            {
                let keep_open = mods.shift;
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.submit_task(keep_open, window, cx));
                }
                cx.stop_propagation();
            }
        }));

        subs.push(cx.subscribe_in(
            &title_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let st = state.read(cx);
                    if !st.is_composing() {
                        this.committed_nlp_text = st.value().to_string();
                        this.error_notice = None;
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active()
                && crate::window_shell::sync_window_color_and_scale_on_event(
                    QUICK_ADD_WINDOW_TITLE,
                    this.dark,
                    &this.accent,
                    window,
                    cx,
                )
            {
                cx.notify();
            }
        }));

        let mut view = Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            last_locale_code: i18n::locale_code(),
            targets: vec![QuickAddTarget::MyDay, QuickAddTarget::Tasks],
            target_idx: 0,
            due_today: false,
            important: false,
            added_in_session: 0,
            feedback_notice: None,
            error_notice: None,
            shown_at: Instant::now(),
            show_gen: 0,
            watchdog_gen: 0,
            committed_nlp_text: String::new(),
            title_input,
            _subscriptions: subs,
        };
        view.on_shown(initial_view, window, cx);
        view
    }

    /// 双保险检测极速添加输入框是否处于 IME 组字态（纯内存状态 + 零 ImmGetContext 窗口追踪）
    fn is_input_ime_composing(&self, cx: &gpui_kit::App) -> bool {
        self.title_input.read(cx).is_composing()
            || find_own_window_by_title(QUICK_ADD_WINDOW_TITLE).is_some_and(is_ime_composing)
    }

    /// 刷新目标清单列表（我的一天 + 收集箱 + TodoStore 中最新的自定义清单）
    fn reload_targets_from_store(&mut self, preferred_view: Option<&str>) {
        let mut list = vec![QuickAddTarget::MyDay, QuickAddTarget::Tasks];
        if let Ok(store) = TodoStore::open_with_lock_timeout(
            TodoStore::default_data_dir(),
            tools3000_todo_engine::store::UI_LOCK_RETRY_DEADLINE_MS,
        ) {
            for custom in &store.database().lists {
                if !custom.id.trim().is_empty() && !custom.name.trim().is_empty() {
                    list.push(QuickAddTarget::CustomList {
                        id: custom.id.clone(),
                        name: custom.name.clone(),
                    });
                }
            }
        }
        self.targets = list;
        self.target_idx = resolve_initial_target_index(&self.targets, preferred_view);
    }

    pub fn on_shown(
        &mut self,
        initial_view: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_at = Instant::now();
        self.show_gen = self.show_gen.wrapping_add(1);
        self.added_in_session = 0;
        self.feedback_notice = None;
        self.error_notice = None;
        self.due_today = false;
        self.important = false;
        self.committed_nlp_text.clear();
        self.reload_targets_from_store(initial_view.as_deref());
        self.title_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.start_auto_dismiss_watchdog(cx);
        cx.notify();
    }

    /// 窗口完成 Win32 前台置顶激活后二次确认聚焦输入框，确保首键直落
    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.title_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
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
        let _ = sync_own_popup_backdrop_by_title(QUICK_ADD_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    fn current_target(&self) -> &QuickAddTarget {
        self.targets
            .get(self.target_idx)
            .unwrap_or(&QuickAddTarget::MyDay)
    }

    fn step_target(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.target_idx = cycle_target_index(self.target_idx, self.targets.len(), delta);
        self.title_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn dismiss_window(&mut self, cx: &mut Context<Self>) {
        self.watchdog_gen = self.watchdog_gen.wrapping_add(1);
        self.error_notice = None;
        let _ = hide_own_window_by_title(QUICK_ADD_WINDOW_TITLE);
        cx.notify();
    }

    fn open_full_todo(&mut self, cx: &mut Context<Self>) {
        let view_id = self.current_target().view_id();
        self.dismiss_window(cx);
        push_host_command(HostUiCommand::ShowTodo {
            view: Some(view_id),
            task_id: None,
        });
    }

    fn submit_task(&mut self, keep_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.title_input.read(cx).value().to_string();
        let known_lists: Vec<String> = self
            .targets
            .iter()
            .filter_map(|t| match t {
                QuickAddTarget::CustomList { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let parsed_live = parse_natural_todo_now(&raw, &known_lists);
        let mut target = self.current_target().clone();
        if let Some(hint) = parsed_live.target_list_name.as_deref() {
            let h_low = hint.trim().to_ascii_lowercase();
            if h_low == "my_day" || hint.trim() == "我的一天" {
                target = QuickAddTarget::MyDay;
            } else if h_low == "tasks" || h_low == "inbox" || hint.trim() == "收集箱" {
                target = QuickAddTarget::Tasks;
            } else if let Some(found) = self.targets.iter().find(|t| match t {
                QuickAddTarget::CustomList { name, .. } => {
                    name.eq_ignore_ascii_case(hint.trim())
                        || name.to_ascii_lowercase().contains(&h_low)
                }
                _ => false,
            }) {
                target = found.clone();
            }
        }
        let Some(params) =
            build_quick_add_params(&raw, &target, self.due_today, self.important, &today_iso_date())
        else {
            self.error_notice = Some(i18n::tr_zh_str("请先输入任务标题"));
            self.title_input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        };

        let store_res = TodoStore::open_with_lock_timeout(
            TodoStore::default_data_dir(),
            tools3000_todo_engine::store::UI_LOCK_RETRY_DEADLINE_MS,
        )
        .and_then(|mut store| {
            store.add_task(params)?;
            Ok(())
        });

        match store_res {
            Ok(()) => {
                // 广播热刷新指令，让已打开的 To Do 主窗口毫秒级同步显示新任务
                push_host_command(HostUiCommand::ReloadTodo);
                self.title_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.committed_nlp_text.clear();
                self.error_notice = None;
                if keep_open {
                    self.added_in_session += 1;
                    let cnt = self.added_in_session.to_string();
                    self.feedback_notice = Some(i18n::tr_zh_fmt_str(
                        "已添加 {{count}} 条，可继续输入下一条",
                        &[("count", cnt.as_str())],
                    ));
                    self.title_input.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                } else {
                    self.dismiss_window(cx);
                }
            }
            Err(err) => {
                let friendly = friendly_backend_error(&err);
                self.error_notice = Some(if friendly == err.trim() {
                    i18n::tr_zh_str("保存失败")
                } else {
                    friendly
                });
                cx.notify();
            }
        }
    }

    fn start_auto_dismiss_watchdog(&mut self, cx: &mut Context<Self>) {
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
                    if !is_own_window_visible(QUICK_ADD_WINDOW_TITLE) {
                        return;
                    }
                    if view.shown_at.elapsed() >= Duration::from_millis(AUTO_DISMISS_GRACE_MS) {
                        // #474 性能优化与抗抖动：仅当外部点击或焦点离开即将触发自动关闭时，
                        // 才按需检查一次 IME 组字态作最后把关，正常打字期间 0 次多余 IME 探测！
                        if should_auto_dismiss_popup(QUICK_ADD_WINDOW_TITLE, 0)
                            && !view.is_input_ime_composing(cx)
                        {
                            view.dismiss_window(cx);
                            return;
                        }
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
}

impl Render for TodoQuickAddView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_locale = i18n::locale_code();
        if self.last_locale_code != cur_locale {
            self.last_locale_code = cur_locale;
            self.title_input.update(cx, |s, cx| {
                s.set_placeholder(
                    i18n::tr_zh("记一条待办... Enter 立即添加，Esc 取消"),
                    window,
                    cx,
                );
            });
        }

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let win11_hw_chrome = probe_backdrop_capabilities().supports_win11_backdrop;
        // #474 抗抖动：IME 组字态下冻结 NLP 预览和输入框行高，待上屏后再刷新
        {
            let st = self.title_input.read(cx);
            if !st.is_composing() {
                self.committed_nlp_text = st.value().to_string();
            }
        }
        let current_raw = self.committed_nlp_text.clone();
        let has_text = !current_raw.trim().is_empty();
        let known_lists: Vec<String> = self
            .targets
            .iter()
            .filter_map(|t| match t {
                QuickAddTarget::CustomList { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let live_nlp = if has_text {
            Some(parse_natural_todo_now(&current_raw, &known_lists))
        } else {
            None
        };
        let has_nlp_chips = live_nlp
            .as_ref()
            .is_some_and(|p| !p.chips.is_empty() || p.is_ai_command);
        let input_focused = self.title_input.focus_handle(cx).is_focused(window);
        let target = self.current_target().clone();
        let target_label = target.display_label();
        let target_icon = target.icon_name();
        let target_idx_display = (self.target_idx + 1).to_string();
        let target_total_display = self.targets.len().max(1).to_string();
        let target_tip = i18n::tr_zh_fmt(
            "切换目标清单（{{current}}/{{total}}）",
            &[
                ("current", target_idx_display.as_str()),
                ("total", target_total_display.as_str()),
            ],
        );

        let shell_inner_r =
            crate::typography::spx(if win11_hw_chrome { 8.0 } else { R_OVERLAY - 1.0 });
        let panel = v_flex()
            .id("todo-quick-add-shell")
            .size_full()
            .rounded(crate::typography::spx(if win11_hw_chrome { 8.0 } else { R_OVERLAY }))
            .bg(pal.floating_glass_bg)
            .when(!win11_hw_chrome, |el| {
                el.border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
            })
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 顶部极简抬头与连续录入微提示
            .child(
                h_dir()
                    .w_full()
                    .h(crate::typography::spx(34.0))
                    .flex_shrink_0()
                    .px(crate::typography::spx(14.0))
                    .gap(crate::typography::spx(8.0))
                    .items_center()
                    .justify_between()
                    .bg(pal.titlebar_bg)
                    .rounded_t(shell_inner_r)
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(crate::typography::spx(7.0))
                            .items_center()
                            .child(tools3000_brand_logo(15.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("极速添加待办")),
                            )
                            .when_some(self.error_notice.clone(), |row, err| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.danger)
                                        .text_start_dir()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(err),
                                )
                            })
                            .when(self.error_notice.is_none(), |row| {
                                row.when_some(self.feedback_notice.clone(), |r2, msg| {
                                    r2.child(
                                        h_dir()
                                            .min_w_0()
                                            .px(crate::typography::spx(7.0))
                                            .py(crate::typography::spx(1.5))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(0x16A34A, if pal.dark { 0x26 } else { 0x14 }))
                                            .gap(crate::typography::spx(4.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("check", crate::typography::scale_dim(11.0))
                                                    .flex_shrink_0()
                                                    .text_color(pal.success),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.success)
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(msg),
                                            ),
                                    )
                                })
                            }),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .gap(crate::typography::spx(4.0))
                                    .items_center()
                                    .child(kbd_combo_compact("Shift+Enter", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("连录")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("todo-qa-close-btn")
                                    .size(crate::typography::spx(22.0))
                                    .rounded(crate::typography::spx(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("取消 (Esc)")).build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_window(cx);
                                    }))
                                    .child(lucide_svg("x", crate::typography::scale_dim(13.0)).text_color(pal.text_secondary)),
                            ),
                    ),
            )
            // 2. 核心单行极速录入区（打开即获焦，支持 0ms 自然语言识别预览胶囊）
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .px(crate::typography::spx(14.0))
                    .py(crate::typography::spx(if has_nlp_chips { 5.0 } else { 10.0 }))
                    .gap(crate::typography::spx(4.0))
                    .justify_center()
                    .child(
                        h_dir()
                            .w_full()
                            .h(crate::typography::spx(if has_nlp_chips { 38.0 } else { 42.0 }))
                            .px(crate::typography::spx(12.0))
                            .gap(crate::typography::spx(9.0))
                            .items_center()
                            .rounded(crate::typography::spx(8.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if input_focused {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .child(
                                lucide_svg("plus", crate::typography::scale_dim(16.0))
                                    .flex_shrink_0()
                                    .text_color(if input_focused || has_text {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .child(
                                        t3k_input_bare(&self.title_input)
                                            .text_size(fpx(TYPE_SUBHEAD)),
                                    ),
                            )
                            .child({
                                let add_btn = t3k_button(
                                    "todo-qa-submit-btn",
                                    i18n::tr_zh("添加"),
                                    BTN_H_COMPACT,
                                )
                                .px(spx(12.0))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_task(false, window, cx);
                                }));
                                if has_text {
                                    add_btn.primary()
                                } else {
                                    add_btn.outline()
                                }
                            }),
                    )
                    .when_some(live_nlp.as_ref().and_then(|p| render_nlp_preview_chips(p, pal)), |col, chips| {
                        col.child(div().px(crate::typography::spx(2.0)).child(chips))
                    }),
            )
            .child(flat_divider(pal))
            // 3. 底部轻量快捷一行（目标清单切换 + 今日截止 + 重要星标 + 打开完整待办）
            .child(
                h_dir()
                    .w_full()
                    .h(crate::typography::spx(44.0))
                    .flex_shrink_0()
                    .px(crate::typography::spx(14.0))
                    .gap(crate::typography::spx(6.0))
                    .items_center()
                    .justify_between()
                    .bg(pal.surface_elevated)
                    .rounded_b(shell_inner_r)
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(crate::typography::spx(6.0))
                            .items_center()
                            .overflow_hidden()
                            // 目标清单切换胶囊（点击循环切换：我的一天 / 收集箱 / 自定义清单）
                            .child(
                                h_dir()
                                    .id("todo-qa-target-list")
                                    .max_w(crate::typography::spx(172.0))
                                    .min_w_0()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(9.0))
                                    .rounded(crate::typography::spx(R_CONTROL))
                                    .gap(crate::typography::spx(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(target_tip.clone()).build(w, cx)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.step_target(-1, window, cx);
                                        }),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.step_target(1, window, cx);
                                    }))
                                    .child(
                                        lucide_svg(target_icon, crate::typography::scale_dim(13.0))
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .overflow_x_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(target_label),
                                    )
                                    .when(self.targets.len() > 1, |pill| {
                                        pill.child(
                                            lucide_svg("chevron-down", crate::typography::scale_dim(11.5))
                                                .flex_shrink_0()
                                                .text_color(pal.text_muted),
                                        )
                                    }),
                            )
                            // 一键「今日截止」开关
                            .child(
                                h_dir()
                                    .id("todo-qa-due-today")
                                    .flex_shrink_0()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(9.0))
                                    .rounded(crate::typography::spx(R_CONTROL))
                                    .gap(crate::typography::spx(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if self.due_today {
                                        hex_alpha(0x2563EB, if pal.dark { 0x28 } else { 0x14 })
                                    } else {
                                        pal.surface_bg
                                    })
                                    .border_1()
                                    .border_color(if self.due_today {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.due_today = !this.due_today;
                                        this.title_input.update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg("calendar", crate::typography::scale_dim(13.0)).flex_shrink_0().text_color(
                                            if self.due_today {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if self.due_today {
                                                pal.accent_text
                                            } else {
                                                pal.text_primary
                                            })
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("今日截止")),
                                    ),
                            )
                            // 一键「重要」星标开关
                            .child(
                                h_dir()
                                    .id("todo-qa-important")
                                    .flex_shrink_0()
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(crate::typography::spx(9.0))
                                    .rounded(crate::typography::spx(R_CONTROL))
                                    .gap(crate::typography::spx(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if self.important {
                                        hex_alpha(0xD97706, if pal.dark { 0x26 } else { 0x14 })
                                    } else {
                                        pal.surface_bg
                                    })
                                    .border_1()
                                    .border_color(if self.important {
                                        pal.warning
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.important = !this.important;
                                        this.title_input.update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg("star", crate::typography::scale_dim(13.0)).flex_shrink_0().text_color(
                                            if self.important {
                                                pal.warning
                                            } else {
                                                pal.text_secondary
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if self.important {
                                                pal.warning
                                            } else {
                                                pal.text_primary
                                            })
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("重要")),
                                    ),
                            ),
                    )
                    // 「打开完整待办」小按钮
                    .child(
                        h_dir()
                            .id("todo-qa-open-full")
                            .flex_shrink_0()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(9.0))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .gap(crate::typography::spx(5.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_full_todo(cx);
                            }))
                            .child(
                                lucide_svg("external-link", crate::typography::scale_dim(12.5))
                                    .flex_shrink_0()
                                    .text_color(pal.text_secondary),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh("打开完整待办")),
                            ),
                    ),
            );

        animated_popup_enter(format!("todo-qa-enter-{}", self.show_gen), panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_quick_add_params_maps_targets_flags_and_rejects_blank_titles() {
        assert!(build_quick_add_params("   ", &QuickAddTarget::MyDay, false, false, "2026-12-17").is_none());

        let my_day = build_quick_add_params(
            "  提交版本发布说明  ",
            &QuickAddTarget::MyDay,
            true,
            true,
            "2026-12-17",
        )
        .expect("my_day params");
        assert_eq!(my_day.title, "提交版本发布说明");
        assert_eq!(my_day.list_id, LIST_TASKS);
        assert!(my_day.in_my_day);
        assert!(my_day.important);
        assert_eq!(my_day.due_date, "2026-12-17");

        let tasks = build_quick_add_params(
            "整理周报",
            &QuickAddTarget::Tasks,
            false,
            false,
            "2026-12-17",
        )
        .expect("tasks params");
        assert_eq!(tasks.list_id, LIST_TASKS);
        assert!(!tasks.in_my_day);
        assert!(!tasks.important);
        assert!(tasks.due_date.is_empty());

        let custom = build_quick_add_params(
            "准备客户演示",
            &QuickAddTarget::CustomList {
                id: "list_work".into(),
                name: "工作".into(),
            },
            true,
            false,
            "2026-12-17",
        )
        .expect("custom list params");
        assert_eq!(custom.list_id, "list_work");
        assert!(!custom.in_my_day);
        assert_eq!(custom.due_date, "2026-12-17");

        // 0ms 自然语言识别融合：截止日/提醒/循环/星标/标签自动剥离并落入结构化字段
        let nlp = build_quick_add_params(
            "明天下午3点 提醒我每周交周报 ! #办公",
            &QuickAddTarget::MyDay,
            false,
            false,
            "2026-12-17",
        )
        .expect("nlp params");
        assert_eq!(nlp.due_date, "2026-12-18");
        assert_eq!(nlp.reminder_at, "2026-12-18 15:00");
        assert_eq!(nlp.recurrence, tools3000_todo_engine::RecurrenceRule::Weekly);
        assert!(nlp.important);
        assert_eq!(nlp.extra_tags, vec!["办公"]);
        assert!(nlp.title.contains("交周报"));
    }

    #[test]
    fn quick_add_target_cycling_and_initial_resolution_work() {
        let targets = vec![
            QuickAddTarget::MyDay,
            QuickAddTarget::Tasks,
            QuickAddTarget::CustomList {
                id: "list_1".into(),
                name: "研发".into(),
            },
        ];
        assert_eq!(resolve_initial_target_index(&targets, None), 0);
        assert_eq!(resolve_initial_target_index(&targets, Some("my_day")), 0);
        assert_eq!(resolve_initial_target_index(&targets, Some("tasks")), 1);
        assert_eq!(resolve_initial_target_index(&targets, Some("list_1")), 2);
        assert_eq!(resolve_initial_target_index(&targets, Some("missing")), 0);

        assert_eq!(cycle_target_index(0, 3, 1), 1);
        assert_eq!(cycle_target_index(2, 3, 1), 0);
        assert_eq!(cycle_target_index(0, 3, -1), 2);
        assert_eq!(cycle_target_index(0, 0, 1), 0);
    }

    #[test]
    fn compute_quick_add_centered_rect_scales_across_dpis_and_clamps_on_small_displays() {
        // 2560x1392 @ 150% DPI
        let (x, y, w, h) = compute_quick_add_centered_rect_phys(
            0,
            0,
            2560,
            1392,
            QUICK_ADD_WIDTH_DIP,
            QUICK_ADD_HEIGHT_DIP,
            1.5,
        );
        assert_eq!(w, 810);
        assert_eq!(h, 234);
        assert_eq!(x, (2560 - 810) / 2);
        assert!(y >= 300 && y <= 400);

        // 副屏负坐标（左侧 1920x1040 @ 100%）
        let (x2, y2, w2, h2) = compute_quick_add_centered_rect_phys(
            -1920,
            0,
            0,
            1040,
            QUICK_ADD_WIDTH_DIP,
            QUICK_ADD_HEIGHT_DIP,
            1.0,
        );
        assert_eq!((w2, h2), (540, 156));
        assert!(x2 >= -1920 && x2 + w2 <= 0);
        assert!(y2 >= 0 && y2 + h2 <= 1040);

        // 极窄小屏自动夹紧防越界
        let (x3, y3, w3, h3) = compute_quick_add_centered_rect_phys(
            0,
            0,
            480,
            320,
            QUICK_ADD_WIDTH_DIP,
            QUICK_ADD_HEIGHT_DIP,
            1.0,
        );
        assert!(x3 >= 0 && x3 + w3 <= 480);
        assert!(y3 >= 0 && y3 + h3 <= 320);
    }
}
