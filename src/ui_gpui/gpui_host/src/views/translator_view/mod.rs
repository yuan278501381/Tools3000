// ─────────────────────────────────────────────────────────────────────────────
// translator_view.rs — Tools3000 原生 GPUI 独立多引擎翻译工作台 (TranslatorAppView)
//
// 设计基准（对标 Bob / Pot / DeepL Desktop × Tools3000 Quiet Precision 微晶玻璃体系）：
//   - 无边框自定义玻璃标题栏：品牌徽标 + 翻译工作台 + 5 档场景预设紧凑芯片 +
//     剪贴板自动监听（650ms 轻轮询 + 防自触发去重）+ 窗口置顶 + 历史/生词本抽屉切换；
//   - 源/目标语种微晶选择器 + 一键智能互换 + 多引擎并行对照芯片条（1..=4 家持久化）；
//   - 多行原文输入卡（Ctrl+Enter 即刻翻译 + 450ms 自动防抖 + 字符计数 + TTS 朗读/粘贴/清空）；
//   - 单词词典增强卡（美/英音标 + 朗读 + 暖金星标生词本 + 词性分组释义 + 双语例句 + 词态）
//     与多引擎并行对照卡片流（耗时胶囊 / 复制 / 朗读 / 收藏 / 单引擎失败温和提示与直跳配置）；
//   - 右侧可展开「历史与生词本」抽屉（默认收起保持纤巧，支持点击回填、清空历史、导出 CSV / Anki）；
//   - 100% 接入深浅主题、动态主题色、5 档 DWM 材质、RTL 逻辑镜像与内存治理空闲回收。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, Disableable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, rgb, AnyElement, AppContext as _, ClipboardItem, Context, Div, Entity,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, cached_mono_font_family, current_surface_material, hex_alpha, GpuiPalette,
    SurfaceMaterial,
};
use crate::typography::{
    TypographyExt, LH_CAPTION, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_SUBHEAD,
};
use crate::ui_primitives::{
    elevated_card, flat_divider, floating_shadows,
    opaque_popover_shell, pill_shadows, segmented_item, segmented_track, t3k_btn_icon, t3k_button,
    t3k_input, t3k_textarea, titlebar_clickable, titlebar_safe_content_row, tools3000_brand_logo,
    BTN_H_COMPACT, BTN_H_STANDARD, R_CHIP, R_CONTROL, R_OVERLAY, TITLEBAR_H,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, save_translator_window_placement,
    set_own_window_topmost, sync_color_profile_for_window_title, sync_own_window_backdrop_by_title,
    sync_ui_scale_for_window_title,
};

pub const TRANSLATOR_WINDOW_TITLE: &str = "Tools3000 翻译";
pub const TRANSLATOR_DEFAULT_WIDTH_DIP: f32 = 680.0;
pub const TRANSLATOR_DEFAULT_HEIGHT_DIP: f32 = 720.0;
pub const TRANSLATOR_MIN_WIDTH_DIP: f32 = 460.0;
pub const TRANSLATOR_MIN_HEIGHT_DIP: f32 = 480.0;

const DEBOUNCE_MS: u64 = 450;
const CLIPBOARD_POLL_MS: u64 = 650;
const MAX_CLIPBOARD_AUTO_CHARS: usize = 8000;
#[allow(unused_imports)]
pub use super::translator_profiles::{
    normalize_compare_engines, normalize_compare_engines_with_allowed,
    parse_multi_translate_response, toggle_compare_engine, toggle_compare_engine_with_allowed,
    EngineToggleGuard, EngineTranslationItem,
};
use super::translator_profiles::{
    default_compare_engines, engine_display_name, engine_needs_key, merge_single_engine_result,
    parse_enabled_profiles, COMPARE_ENGINES, MAX_COMPARE_ENGINES,
};

// ═════════════════════════════════════════════════════════════════════════════
// 领域常量与静态元数据（单一事实源）
// ═════════════════════════════════════════════════════════════════════════════

mod actions;
mod model;
mod render;
mod render_cards;

pub use model::*;

pub struct TranslatorAppView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    focus_handle: FocusHandle,

    // 语言对、引擎与风格配置
    source_lang: String,
    target_lang: String,
    configured_target_lang: String,
    secondary_target_lang: String,
    detected_source_lang: String,
    effective_target_lang: String,
    prompt_preset: String,
    selected_engines: Vec<String>,
    /// 已配置且启用的多服务槽位 `(profile.id, display_name)`（为空时自动回退 COMPARE_ENGINES）
    configured_profiles: Vec<(String, String)>,
    settings_loaded: bool,
    pending_auto_translate_after_settings: bool,
    lang_dropdown: Option<LangDropdownTarget>,
    lang_dropdown_scroll_handle: ScrollHandle,

    // 输入与翻译请求状态
    source_input: Entity<TextareaState>,
    drawer_filter_input: Entity<InputState>,
    source_text_cache: String,
    debounce_seq: u64,
    translate_seq: u64,
    translating: bool,
    dict_loading: bool,
    engine_pending: Vec<String>,
    engine_results: Vec<EngineTranslationItem>,
    dict_result: Option<DictLookupData>,

    // 标题栏功能态
    always_on_top: bool,
    clipboard_watch: ClipboardWatchState,
    drawer_open: bool,
    drawer_tab: DrawerTab,
    drawer_filter_query: String,

    // 历史与生词本
    history_items: Vec<TranslateHistoryEntry>,
    vocab_items: Vec<VocabEntry>,

    // 交互反馈状态（复制勾选 / TTS 朗读 / Toast）
    copied_tag: Option<(String, Instant)>,
    speaking_tag: Option<String>,
    toast: Option<(String, bool, Instant)>,
    toast_seq: u64,
    last_locale_code: String,

    // 零轮询事件驱动异步队列
    async_tx: Sender<TranslatorAsyncMsg>,
    async_rx: Receiver<TranslatorAsyncMsg>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TranslatorAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TranslatorAppView {
    pub fn new(
        initial_text: Option<String>,
        auto_translate: bool,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let source_placeholder = i18n::t_or(
            "",
            "输入或粘贴任意文本，Ctrl+Enter 立即翻译；输入单个英文词自动查词典...",
            "Type or paste text (Ctrl+Enter to translate; single English word opens dictionary)...",
        );
        let source_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(source_placeholder)
                .soft_wrap(true)
                .auto_grow(3, 7)
        });
        let drawer_filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t_or(
                "",
                "筛选历史或生词...",
                "Filter history or vocab...",
            ))
        });

        let (async_tx, async_rx) = mpsc::channel::<TranslatorAsyncMsg>();
        let mut subs = Vec::new();

        // 1. 监听原文多行输入变更 -> 450ms 自动防抖翻译
        subs.push(cx.subscribe_in(
            &source_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let next = state.read(cx).value().to_string();
                    if next != this.source_text_cache {
                        this.source_text_cache = next.clone();
                        this.schedule_debounced_translate(cx);
                        cx.notify();
                    }
                }
            },
        ));

        // 2. 监听抽屉筛选框变化
        subs.push(cx.subscribe_in(
            &drawer_filter_input,
            window,
            |this, state, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.drawer_filter_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        // 3. 拦截窗口级按键（Ctrl+Enter 立即翻译 / Esc 逐级关闭下拉、抽屉或隐藏）
        let win_handle = window.window_handle();
        let weak_keys = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if key.eq_ignore_ascii_case("enter") && mods.control && !mods.alt {
                let _ = weak_keys.update(cx, |this, cx| {
                    this.trigger_translate_now(cx);
                });
                cx.stop_propagation();
                return;
            }
            if key.eq_ignore_ascii_case("escape") && !mods.control && !mods.alt && !mods.platform {
                let mut consumed = false;
                let _ = weak_keys.update(cx, |this, cx| {
                    if this.lang_dropdown.is_some() {
                        this.lang_dropdown = None;
                        consumed = true;
                        cx.notify();
                    } else if this.drawer_open {
                        this.drawer_open = false;
                        consumed = true;
                        cx.notify();
                    } else if is_ipc_connected() {
                        this.hide_self(cx);
                        consumed = true;
                    }
                });
                if consumed {
                    cx.stop_propagation();
                }
            }
        }));

        // 4. 跨屏拖动实时同步 ICC 色彩与高分屏 UI 缩放；失焦时冷路径持久化跨屏几何位置与尺寸
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            let color_changed = sync_color_profile_for_window_title(TRANSLATOR_WINDOW_TITLE);
            let scale_changed = sync_ui_scale_for_window_title(TRANSLATOR_WINDOW_TITLE);
            if color_changed || scale_changed {
                apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                cx.notify();
            }
        }));
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let color_changed = sync_color_profile_for_window_title(TRANSLATOR_WINDOW_TITLE);
                let scale_changed = sync_ui_scale_for_window_title(TRANSLATOR_WINDOW_TITLE);
                if color_changed || scale_changed {
                    apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                    cx.notify();
                }
            } else {
                save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
            }
        }));

        // 5. 拦截关闭按钮：托管模式先落盘跨屏位置再温和隐藏并停掉朗读（0ms 秒开复用 + 纳入内存空闲回收）；独立预览模式正常关闭退出
        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
            if !is_ipc_connected() {
                return true;
            }
            if let Some(ent) = weak_close.upgrade() {
                ent.update(cx, |this, cx| {
                    this.hide_self(cx);
                });
                return false;
            }
            true
        });

        let mut view = Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            focus_handle,
            source_lang: "auto".to_string(),
            target_lang: "zh-Hans".to_string(),
            configured_target_lang: "zh-Hans".to_string(),
            secondary_target_lang: "en".to_string(),
            detected_source_lang: String::new(),
            effective_target_lang: String::new(),
            prompt_preset: "accurate".to_string(),
            selected_engines: default_compare_engines(),
            configured_profiles: Vec::new(),
            settings_loaded: !is_ipc_connected(),
            pending_auto_translate_after_settings: false,
            lang_dropdown: None,
            lang_dropdown_scroll_handle: ScrollHandle::new(),
            source_input,
            drawer_filter_input,
            source_text_cache: String::new(),
            debounce_seq: 0,
            translate_seq: 0,
            translating: false,
            dict_loading: false,
            engine_pending: Vec::new(),
            engine_results: Vec::new(),
            dict_result: None,
            always_on_top: false,
            clipboard_watch: ClipboardWatchState::default(),
            drawer_open: false,
            drawer_tab: DrawerTab::History,
            drawer_filter_query: String::new(),
            history_items: Vec::new(),
            vocab_items: Vec::new(),
            copied_tag: None,
            speaking_tag: None,
            toast: None,
            toast_seq: 0,
            last_locale_code: i18n::locale_code(),
            async_tx,
            async_rx,
            _subscriptions: subs,
        };

        // 拉取后端设置、历史与生词本（独立预览模式填充演示数据）
        view.refresh_initial_state(cx);

        // 注入初始文本（如划词/快捷键传参或独立预览默认展示）
        let init_seed = initial_text
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(text) = init_seed {
            view.apply_external_text(text, auto_translate, window, cx);
        } else if !is_ipc_connected() {
            // 独立直开预览：预载演示单词与示例历史/生词，一屏呈现完整高定效果
            view.seed_standalone_preview(window, cx);
        } else {
            view.focus_source_input(window, cx);
        }

        // 启动轻量后台协程：每 120ms 消化异步回包 + 剪贴板监听开启时 650ms 轻轮询
        view.start_background_pump(window, cx);
        view
    }

    fn seed_standalone_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_items = vec![
            TranslateHistoryEntry {
                id: 1,
                source_text: "serendipity".to_string(),
                translated_text: "机缘巧合；意外发现美好事物的运气".to_string(),
                source_lang: "en".to_string(),
                target_lang: "zh-Hans".to_string(),
                provider_id: "index_translate".to_string(),
                timestamp: "12:30".to_string(),
            },
            TranslateHistoryEntry {
                id: 2,
                source_text: "Zero-latency native desktop workflow".to_string(),
                translated_text: "零延迟原生桌面工作流".to_string(),
                source_lang: "en".to_string(),
                target_lang: "zh-Hans".to_string(),
                provider_id: "edge_free".to_string(),
                timestamp: "12:18".to_string(),
            },
        ];
        self.vocab_items = vec![VocabEntry {
            id: 1,
            word: "ephemeral".to_string(),
            phonetic: "/ɪˈfem.ər.əl/".to_string(),
            translation: "adj. 短暂的；瞬息的".to_string(),
            note: String::new(),
            timestamp: "12:10".to_string(),
        }];
        self.apply_external_text("serendipity".to_string(), true, window, cx);
    }

    fn start_background_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
        let win_handle = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let mut last_clip_poll = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let Some(entity) = weak.upgrade() else {
                    break;
                };
                let do_clip = last_clip_poll.elapsed() >= Duration::from_millis(CLIPBOARD_POLL_MS);
                if do_clip {
                    last_clip_poll = Instant::now();
                }
                let ok = cx.update(|app| {
                    win_handle
                        .update(app, |_, window, app| {
                            entity.update(app, |view, cx| {
                                let mut dirty = view.drain_async_messages(cx);
                                if do_clip
                                    && view.clipboard_watch.enabled
                                    && is_own_window_visible(TRANSLATOR_WINDOW_TITLE)
                                    && let Some(text) =
                                        cx.read_from_clipboard().and_then(|item| item.text())
                                        && let Some(accepted) = view
                                            .clipboard_watch
                                            .accept_polled_text(&text, &view.source_text_cache)
                                        {
                                            view.apply_external_text(accepted, true, window, cx);
                                            dirty = true;
                                        }
                                if let Some((_, at)) = &view.copied_tag
                                    && at.elapsed() >= Duration::from_millis(1600) {
                                        view.copied_tag = None;
                                        dirty = true;
                                    }
                                if dirty {
                                    cx.notify();
                                }
                            });
                        })
                        .is_ok()
                });
                if !ok {
                    break;
                }
            }
        })
        .detach();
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
        let _ = sync_own_window_backdrop_by_title(TRANSLATOR_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    pub fn handle_host_event(&mut self, event: &str, payload: &Value, cx: &mut Context<Self>) {
        if is_translate_settings_dirty_event(event, payload) {
            self.refresh_settings_only(cx);
        } else if matches!(event, "translate:historyChanged" | "translate:vocabChanged") {
            self.refresh_history_and_vocab();
        }
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        self.lang_dropdown = None;
        self.copied_tag = None;
        self.toast = None;
        cx.notify();
    }

    pub fn hide_self(&mut self, cx: &mut Context<Self>) {
        save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
        self.lang_dropdown = None;
        if self.speaking_tag.is_some() {
            self.stop_tts(cx);
        }
        let _ = hide_own_window_by_title(TRANSLATOR_WINDOW_TITLE);
        cx.notify();
    }

    pub fn focus_source_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.source_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
    }

    pub fn apply_external_text(
        &mut self,
        text: String,
        auto_translate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            self.source_text_cache = trimmed.clone();
            self.source_input.update(cx, |st, cx| {
                st.set_value(trimmed, window, cx);
            });
            if auto_translate {
                self.trigger_translate_now(cx);
            }
        }
        self.focus_source_input(window, cx);
        cx.notify();
    }

    pub fn on_reshown(
        &mut self,
        initial_text: Option<String>,
        auto_translate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_initial_state(cx);
        if let Some(txt) = initial_text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            self.apply_external_text(txt, auto_translate, window, cx);
        } else {
            self.focus_source_input(window, cx);
        }
        cx.notify();
    }

    fn compute_lang_dropdown_align_right(target: LangDropdownTarget, rtl: bool) -> bool {
        let is_src = target == LangDropdownTarget::Source;
        (is_src && rtl) || (!is_src && !rtl)
    }

    pub(super) fn compute_lang_dropdown_heights(option_count: usize) -> (f32, f32, usize, bool) {
        crate::floating_dropdown::snap_popover_list_height(option_count, 29.0, 2.0, 10.0, 2.0, 9)
    }
}

fn compute_lang_dropdown_align_right(target: LangDropdownTarget, rtl: bool) -> bool {
    TranslatorAppView::compute_lang_dropdown_align_right(target, rtl)
}

fn compute_lang_dropdown_heights(option_count: usize) -> (f32, f32, usize, bool) {
    TranslatorAppView::compute_lang_dropdown_heights(option_count)
}

#[cfg(test)]
mod tests;
