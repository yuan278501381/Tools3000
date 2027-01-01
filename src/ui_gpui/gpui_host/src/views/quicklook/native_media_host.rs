// ─────────────────────────────────────────────────────────────────────────────
// quicklook/native_media_host.rs — Office 高清原版 PDF 幻灯片管线、原生 COM 视口同步、
//   受保护/降级 Office 友好卡片与 Windows MFPlay 硬解视频内嵌播放工作台
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, Context, FontWeight, Image, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, GpuiPalette};
use crate::ui_primitives::{
    segmented_item, segmented_track, titlebar_clickable, R_CARD, R_CHIP, R_CONTROL,
};
use crate::views::quicklook::office_pdf::render_pdf_pages_view;
use crate::views::quicklook::scroll_view::reset_scroll_handle;
use crate::views::quicklook::structured_views::{
    render_audio_player_view, render_video_preview_view,
};
use crate::views::quicklook::types::{decode_data_uri_to_gpui_image, format_duration_sec};
use crate::window_shell::{compute_own_window_stage_screen_rect, find_own_window_hwnd_u64};

use super::{should_keep_pdf_cached_page, AsyncQlMsg, QuickLookAppView, QUICKLOOK_WINDOW_TITLE};

/// 顶部标题栏占位高度与底部状态栏占位高度（DIP），用于计算中间纯净舞台矩形
const QL_TITLEBAR_INSET_TOP_DIP: f32 = 42.0;
const QL_FOOTER_INSET_BOTTOM_DIP: f32 = 30.0;
/// 视频模式底部现代播控条占位高度（含上下内边距，DIP）
const QL_VIDEO_CONTROLS_BAR_H_DIP: f32 = 104.0;

#[derive(Default)]
pub(super) struct OfficePdfPreviewState {
    pub loading: bool,
    pub active_pdf_mode: bool,
    pub pdf_path: String,
    pub engine_name: String,
    pub from_cache: bool,
    pub page_count: u32,
    pub active_page: u32,
    pub zoom: f32,
    pub page_cache: HashMap<u32, Arc<Image>>,
    pub loading_pages: HashSet<u32>,
    pub error: Option<String>,
}

impl OfficePdfPreviewState {
    pub fn new() -> Self {
        Self {
            zoom: 1.0,
            ..Self::default()
        }
    }

    pub fn reset(&mut self) {
        self.loading = false;
        self.active_pdf_mode = false;
        self.pdf_path.clear();
        self.engine_name.clear();
        self.from_cache = false;
        self.page_count = 0;
        self.active_page = 0;
        self.zoom = 1.0;
        self.page_cache.clear();
        self.page_cache.shrink_to_fit();
        self.loading_pages.clear();
        self.error = None;
    }

    pub fn is_ready(&self) -> bool {
        !self.pdf_path.is_empty() && self.page_count > 0
    }
}

pub(super) struct NativeVideoPlaybackState {
    /// true = 内嵌原生硬解播放视图；false = FFmpeg 5 帧关键帧胶片视图
    pub use_native_player: bool,
    pub started: bool,
    pub active: bool,
    pub ready: bool,
    pub failed: bool,
    pub ended: bool,
    pub playing: bool,
    pub muted: bool,
    pub volume_pct: u32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub video_width: u32,
    pub video_height: u32,
    pub poll_in_flight: bool,
    pub last_synced_rect: Option<(i32, i32, i32, i32, bool)>,
}

impl Default for NativeVideoPlaybackState {
    fn default() -> Self {
        Self {
            use_native_player: true,
            started: false,
            active: false,
            ready: false,
            failed: false,
            ended: false,
            playing: false,
            muted: false,
            volume_pct: 80,
            position_ms: 0,
            duration_ms: 0,
            video_width: 0,
            video_height: 0,
            poll_in_flight: false,
            last_synced_rect: None,
        }
    }
}

impl NativeVideoPlaybackState {
    pub fn reset_for_new_file(&mut self) {
        let saved_vol = self.volume_pct;
        let saved_muted = self.muted;
        *self = Self {
            volume_pct: saved_vol,
            muted: saved_muted,
            ..Self::default()
        };
    }
}

/// 纯函数：计算进度条填充比例（安全防除零与越界）
pub(crate) fn compute_video_progress_ratio(position_ms: u64, duration_ms: u64) -> f32 {
    if duration_ms == 0 {
        return 0.0;
    }
    ((position_ms as f64) / (duration_ms as f64)).clamp(0.0, 1.0) as f32
}

/// 纯函数：计算快退/快进目标毫秒位置
pub(crate) fn compute_video_step_target_ms(
    position_ms: u64,
    duration_ms: u64,
    delta_ms: i64,
) -> u64 {
    let raw = if delta_ms < 0 {
        position_ms.saturating_sub(delta_ms.unsigned_abs())
    } else {
        position_ms.saturating_add(delta_ms as u64)
    };
    if duration_ms > 0 {
        raw.min(duration_ms)
    } else {
        raw
    }
}

impl QuickLookAppView {
    /// 切文件或隐藏窗口时统一停止全部隔离原生宿主（Office COM / 视频 MFPlay）并清空缓存
    pub(super) fn stop_and_reset_native_media_hosts(&mut self) {
        if self.office_native_mode {
            self.office_native_mode = false;
            let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.setOfficeViewModeForHwnd",
                json!({ "native": false, "hwnd": hwnd, "path": "" }),
            );
        }
        if self.video_native.started || self.video_native.active {
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.videoControl",
                json!({ "action": "stop" }),
            );
        }
        self.video_native.reset_for_new_file();
        self.office_pdf.reset();
    }

    pub(super) fn has_active_native_media_work(&self) -> bool {
        self.office_pdf.loading
            || !self.office_pdf.loading_pages.is_empty()
            || self.office_native_mode
            || (self.payload.file_type == "video"
                && self.video_native.use_native_player
                && (self.video_native.active || self.video_native.started)
                && !self.video_native.failed)
    }

    pub(super) fn is_office_pdf_stage_active(&self) -> bool {
        self.office_pdf.active_pdf_mode && self.office_pdf.is_ready() && !self.office_native_mode
    }

    /// 文件详情就绪后自动拉起对应的增强渲染链路（Office 高清 PDF 缓存 / CAD 与旧版 Office 原生宿主 / 原生视频 MFPlay）
    pub(super) fn on_payload_ready_native_media(&mut self, seq: u64, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.payload.is_safe_notice_only() {
            return;
        }
        let is_video = self.payload.file_type == "video";
        let is_office_like = matches!(self.payload.file_type.as_str(), "presentation" | "office_legacy")
            || (self.payload.file_type == "document" && self.payload.office_fallback);
        let encrypted = self.payload.encrypted;
        let has_pdf_engine = !self.payload.office_pdf_engine.is_empty();
        let should_auto_native = self.payload.should_auto_enter_native_preview();
        let native_video_playable = self.payload.native_video_playable;

        // 1. PPT/PPTX/旧版 Office：优先后台静默转缓存 PDF 实现 100% 原版排版幻灯片翻页
        if is_office_like && !encrypted && has_pdf_engine {
            self.start_office_pdf_conversion(seq, cx);
        } else if should_auto_native {
            // 若旧版 Office 或 CAD 图纸未内嵌可解码预览且本机注册了 Shell IPreviewHandler，自动启用隔离原生 COM 预览
            self.toggle_office_native_mode(cx);
        }

        // 2. 主流视频：立即拉起隔离 MFPlay GPU 硬解播放（同时允许下方异步 5 帧探针就绪供随时切换/降级）
        if is_video && native_video_playable {
            self.start_native_video_playback(cx);
        } else if is_video {
            self.video_native.use_native_player = false;
            self.video_native.failed = true;
        }
    }

    pub(super) fn toggle_office_native_mode(&mut self, cx: &mut Context<Self>) {
        self.office_native_mode = !self.office_native_mode;
        let enabled = self.office_native_mode;
        let hwnd = find_own_window_hwnd_u64(QUICKLOOK_WINDOW_TITLE);
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.setOfficeViewModeForHwnd",
            json!({ "native": enabled, "hwnd": hwnd, "path": self.current_path }),
        );
        self.video_native.last_synced_rect = None;
        if enabled {
            self.sync_native_host_stage_rect_now(false);
        }
        let is_cad = self.payload.is_cad_preview();
        self.push_toast(if enabled {
            if is_cad {
                i18n::tr_zh_str("已切换至本机 CAD 隔离原生渲染视图")
            } else {
                i18n::tr_zh_str("已切换至本机 Office/WPS 隔离原生渲染视图")
            }
        } else {
            i18n::tr_zh_str("已切回 Tools3000 零依赖极速预览视图")
        });
        cx.notify();
    }

    pub(super) fn start_office_pdf_conversion(&mut self, seq: u64, cx: &mut Context<Self>) {
        if self.office_pdf.loading || !is_ipc_connected() {
            return;
        }
        self.office_pdf.loading = true;
        self.office_pdf.error = None;
        let path = self.payload.path.clone();
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "quicklook.renderOfficePdf",
            json!({ "path": path }),
            move |val| {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let pdf_path = val
                    .get("pdfPath")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let engine_name = val
                    .get("engineName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let from_cache = val.get("fromCache").and_then(Value::as_bool).unwrap_or(false);
                let total_pages = val
                    .get("totalPageCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let first_page = val
                    .get("firstPageDataUri")
                    .and_then(Value::as_str)
                    .and_then(decode_data_uri_to_gpui_image);
                let err = val
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let _ = tx.send(AsyncQlMsg::OfficePdfReady {
                    seq,
                    ok,
                    pdf_path,
                    engine_name,
                    from_cache,
                    total_pages,
                    first_page,
                    error: err,
                });
            },
        );
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_office_pdf_ready(
        &mut self,
        ok: bool,
        pdf_path: String,
        engine_name: String,
        from_cache: bool,
        total_pages: u32,
        first_page: Option<Arc<Image>>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.office_pdf.loading = false;
        if ok && !pdf_path.is_empty() && total_pages > 0 {
            self.office_pdf.pdf_path = pdf_path;
            self.office_pdf.engine_name = engine_name;
            self.office_pdf.from_cache = from_cache;
            self.office_pdf.page_count = total_pages;
            self.office_pdf.active_page = 0;
            self.office_pdf.zoom = 1.0;
            self.office_pdf.page_cache.clear();
            if let Some(img_arc) = first_page {
                self.office_pdf.page_cache.insert(0, img_arc);
            } else {
                self.request_office_pdf_page(0, cx);
            }
            if total_pages > 1 {
                self.request_office_pdf_page(1, cx);
            }
            if !self.office_native_mode {
                self.office_pdf.active_pdf_mode = true;
                reset_scroll_handle(&self.content_scroll);
            }
        } else {
            self.office_pdf.error = error;
        }
    }

    pub(super) fn request_office_pdf_page(&mut self, page_idx: u32, cx: &mut Context<Self>) {
        if self.office_pdf.pdf_path.is_empty()
            || self.office_pdf.page_cache.contains_key(&page_idx)
            || self.office_pdf.loading_pages.contains(&page_idx)
            || !is_ipc_connected()
        {
            return;
        }
        self.office_pdf.loading_pages.insert(page_idx);
        let seq = self.load_seq;
        let path = self.office_pdf.pdf_path.clone();
        let width_px = ((1360.0 * self.office_pdf.zoom.clamp(1.0, 1.8)).round() as u32).clamp(1200, 2400);
        let tx = self.async_tx.clone();
        call_rpc(
            "quicklook",
            "quicklook.renderPdfPage",
            json!({ "path": path, "pageIndex": page_idx, "targetWidthPx": width_px }),
            move |val| {
                let total = val
                    .get("totalPageCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let decoded_img = val
                    .get("pageDataUri")
                    .and_then(Value::as_str)
                    .and_then(decode_data_uri_to_gpui_image);
                let _ = tx.send(AsyncQlMsg::OfficePdfPageReady {
                    seq,
                    page_idx,
                    image: decoded_img,
                    total_pages: total,
                });
            },
        );
        cx.notify();
    }

    pub(super) fn handle_office_pdf_page_ready(
        &mut self,
        page_idx: u32,
        image: Option<Arc<Image>>,
        total_pages: u32,
    ) {
        self.office_pdf.loading_pages.remove(&page_idx);
        if total_pages > 0 {
            self.office_pdf.page_count = total_pages;
        }
        if let Some(arc) = image {
            self.office_pdf.page_cache.insert(page_idx, arc);
            let active = self.office_pdf.active_page;
            self.office_pdf
                .page_cache
                .retain(|&page, _| should_keep_pdf_cached_page(page, active));
        }
    }

    pub(super) fn go_office_pdf_page(&mut self, page_idx: u32, cx: &mut Context<Self>) {
        let max_idx = self.office_pdf.page_count.max(1).saturating_sub(1);
        let clamped = page_idx.min(max_idx);
        self.office_pdf.active_page = clamped;
        reset_scroll_handle(&self.content_scroll);
        self.office_pdf
            .page_cache
            .retain(|&page, _| should_keep_pdf_cached_page(page, clamped));
        self.request_office_pdf_page(clamped, cx);
        if clamped < max_idx {
            self.request_office_pdf_page(clamped + 1, cx);
        }
        cx.notify();
    }

    /// 标题栏：Office 高清原版 PDF <-> 结构化大纲切换胶囊
    pub(super) fn render_office_pdf_mode_pill(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let ft = self.payload.file_type.as_str();
        if !matches!(ft, "presentation" | "office_legacy") && !self.office_pdf.is_ready() {
            return None;
        }
        if self.office_pdf.is_ready() {
            let pdf_on = self.office_pdf.active_pdf_mode && !self.office_native_mode;
            let engine_tip = self.office_pdf.engine_name.clone();
            return Some(
                titlebar_clickable(
                    segmented_track(pal)
                        .flex_row_dir()
                        .child(
                            segmented_item(
                                "ql-ppt-mode-pdf",
                                i18n::tr_zh_str("高清原版"),
                                pdf_on,
                                22.0,
                                pal,
                            )
                            .tooltip(move |w, cx| {
                                Tooltip::new(if engine_tip.is_empty() {
                                    i18n::tr_zh("使用高清原版排版幻灯片视图")
                                } else {
                                    i18n::tr_zh_fmt(
                                        "由本机 {{engine}} 渲染的高清原版排版视图",
                                        &[("engine", engine_tip.as_str())],
                                    )
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.office_native_mode {
                                    this.toggle_office_native_mode(cx);
                                }
                                this.office_pdf.active_pdf_mode = true;
                                reset_scroll_handle(&this.content_scroll);
                                cx.notify();
                            })),
                        )
                        .child(
                            segmented_item(
                                "ql-ppt-mode-outline",
                                i18n::tr_zh_str("大纲"),
                                !pdf_on && !self.office_native_mode,
                                22.0,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.office_native_mode {
                                    this.toggle_office_native_mode(cx);
                                }
                                this.office_pdf.active_pdf_mode = false;
                                reset_scroll_handle(&this.content_scroll);
                                cx.notify();
                            })),
                        ),
                )
                .into_any_element(),
            );
        }
        if self.office_pdf.loading {
            return Some(
                h_dir()
                    .h(px(24.0))
                    .px(px(8.0))
                    .gap(px(5.0))
                    .rounded(px(R_CHIP))
                    .items_center()
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(
                        lucide_svg("loader-circle", 12.0)
                            .flex_shrink_0()
                            .text_color(pal.accent_text),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .whitespace_nowrap()
                            .child(i18n::tr_zh("正在生成高清原版视图…")),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    /// 渲染已就绪的 Office 高清原版 PDF 幻灯片页面（复用 WinRT 无限页高清渲染器）
    pub(super) fn render_office_pdf_stage(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ent_go = cx.entity().downgrade();
        let ent_open = cx.entity().downgrade();
        render_pdf_pages_view(
            self.office_pdf.page_count,
            self.office_pdf.active_page,
            self.office_pdf.zoom,
            false,
            &self.office_pdf.page_cache,
            &self.office_pdf.loading_pages,
            &self.content_scroll,
            pal,
            move |p, cx| {
                if let Some(ent) = ent_go.upgrade() {
                    ent.update(cx, |this, cx| this.go_office_pdf_page(p, cx));
                }
            },
            move |cx| {
                if let Some(ent) = ent_open.upgrade() {
                    ent.update(cx, |this, cx| this.open_default_and_hide(cx));
                }
            },
        )
        .into_any_element()
    }

    /// 渲染受保护/加密或无法离线解析的 Office 文档友好提示卡（彻底杜绝跌落成 Binary 十六进制卡）
    pub(super) fn render_office_fallback_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let encrypted = self.payload.encrypted;
        let can_native = self.payload.native_preview_available && !encrypted;
        let converting = self.office_pdf.loading;
        let ext_upper = self.payload.extension.to_ascii_uppercase();
        let title_str = if encrypted {
            i18n::tr_zh("该文档已受密码保护")
        } else if converting {
            i18n::tr_zh("正在调用本机办公套件生成高清预览…")
        } else {
            i18n::tr_zh("暂无法离线解析此旧版办公文档")
        };
        let desc_str = if encrypted {
            i18n::tr_zh("受保护的加密文档无法在预览窗口中直接读取正文，请按 Enter 使用关联办公软件输入密码打开。")
        } else if converting {
            i18n::tr_zh("首次转换完成后将自动缓存，后续再次空格预览可毫秒秒开。")
        } else {
            i18n::tr_zh("可按 Enter 使用系统默认办公软件打开，或安装 PowerPoint / WPS / LibreOffice 后自动获得高清原版预览。")
        };

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .child(
                v_flex()
                    .w(px(500.0))
                    .max_w(gpui_kit::relative(0.92))
                    .min_w(px(0.0))
                    .p(px(24.0))
                    .gap(px(14.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .items_center()
                    .child(
                        div()
                            .size(px(54.0))
                            .rounded(px(14.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                lucide_svg(
                                    if encrypted {
                                        "lock"
                                    } else if converting {
                                        "loader-circle"
                                    } else {
                                        "presentation"
                                    },
                                    26.0,
                                )
                                .text_color(pal.accent_text),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(title_str),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(desc_str),
                    )
                    .child(
                        h_dir()
                            .flex_wrap()
                            .justify_center()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(R_CHIP))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(ltr_isolate(&ext_upper)),
                            )
                            .child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&self.payload.formatted_size)),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .flex_wrap()
                            .justify_center()
                            .when(can_native, |r| {
                                r.child(
                                    h_dir()
                                        .id("ql-office-fallback-native")
                                        .h(px(34.0))
                                        .px(px(14.0))
                                        .gap(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_office_native_mode(cx);
                                        }))
                                        .child(
                                            lucide_svg("app-window", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.text_primary),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .whitespace_nowrap()
                                                .child(i18n::tr_zh("使用本机原生视图")),
                                        ),
                                )
                            })
                            .child(
                                h_dir()
                                    .id("ql-office-fallback-open")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.accent)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_default_and_hide(cx);
                                    }))
                                    .child(
                                        lucide_svg("external-link", 14.0)
                                            .flex_shrink_0()
                                            .text_color(gpui_kit::white()),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(gpui_kit::white())
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("默认程序打开 (Enter)")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 渲染无内嵌缩略图 CAD 图纸友好降级提示卡（准确说明 THUMBSAVE=0 与系统 CAD 预览组件状态）
    pub(super) fn render_cad_fallback_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let can_native = self.payload.native_preview_available;
        let ext_upper = self.payload.extension.to_ascii_uppercase();
        let meta_label = self.payload.design_meta.clone();
        let desc_str = if can_native {
            i18n::tr_zh(
                "该 CAD 图纸未内嵌预览缩略图（如保存时设置了 THUMBSAVE=0），可点击上方「原生」或下方按钮使用系统 CAD 预览组件，或按 Enter 使用默认 CAD 软件打开",
            )
        } else {
            i18n::tr_zh(
                "该 CAD 图纸未内嵌预览缩略图（如保存时设置了 THUMBSAVE=0），且系统未注册可用 CAD 预览组件；请按 Enter 使用默认 CAD 软件打开",
            )
        };

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .child(
                v_flex()
                    .w(px(520.0))
                    .max_w(gpui_kit::relative(0.92))
                    .min_w(px(0.0))
                    .p(px(24.0))
                    .gap(px(14.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .items_center()
                    .child(
                        div()
                            .size(px(54.0))
                            .rounded(px(14.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_svg("compass", 26.0).text_color(pal.accent_text)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("该 CAD 图纸未内嵌预览缩略图")),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(desc_str),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .justify_center()
                            .when(!ext_upper.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&ext_upper)),
                                )
                            })
                            .when(!meta_label.is_empty(), |r| {
                                r.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .text_color(pal.text_secondary)
                                        .child(ltr_isolate(&meta_label)),
                                )
                            })
                            .child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&self.payload.formatted_size)),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .flex_wrap()
                            .justify_center()
                            .when(can_native, |r| {
                                r.child(
                                    h_dir()
                                        .id("ql-cad-fallback-native")
                                        .h(px(34.0))
                                        .px(px(14.0))
                                        .gap(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_office_native_mode(cx);
                                        }))
                                        .child(
                                            lucide_svg("app-window", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.text_primary),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .whitespace_nowrap()
                                                .child(i18n::tr_zh("使用本机原生视图")),
                                        ),
                                )
                            })
                            .child(
                                h_dir()
                                    .id("ql-cad-fallback-open")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.accent)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_default_and_hide(cx);
                                    }))
                                    .child(
                                        lucide_svg("external-link", 14.0)
                                            .flex_shrink_0()
                                            .text_color(gpui_kit::white()),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(gpui_kit::white())
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("默认程序打开 (Enter)")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Windows 原生 MFPlay 视频内嵌播放控制与视口坐标同步
    // ─────────────────────────────────────────────────────────────────────────

    pub(super) fn start_native_video_playback(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.payload.path.is_empty() {
            return;
        }
        let Some((hwnd, left, top, right, bottom, vis)) = compute_own_window_stage_screen_rect(
            QUICKLOOK_WINDOW_TITLE,
            14.0,
            QL_TITLEBAR_INSET_TOP_DIP + 10.0,
            14.0,
            QL_FOOTER_INSET_BOTTOM_DIP + QL_VIDEO_CONTROLS_BAR_H_DIP,
        ) else {
            self.video_native.failed = true;
            self.video_native.use_native_player = false;
            return;
        };

        self.video_native.use_native_player = true;
        self.video_native.started = true;
        self.video_native.active = true;
        self.video_native.ready = false;
        self.video_native.failed = false;
        self.video_native.ended = false;
        self.video_native.last_synced_rect = Some((left, top, right, bottom, vis));

        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.videoStart",
            json!({
                "hwnd": hwnd,
                "path": self.payload.path,
                "left": left,
                "top": top,
                "right": right,
                "bottom": bottom,
                "autoPlay": true,
                "volumePct": self.video_native.volume_pct,
                "muted": self.video_native.muted
            }),
        );
        cx.notify();
    }

    pub(super) fn send_video_control(
        &mut self,
        action: &str,
        seek_ms: Option<u64>,
        volume_pct: Option<u32>,
        muted: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        match action {
            "play" => {
                self.video_native.playing = true;
                self.video_native.ended = false;
            }
            "pause" => {
                self.video_native.playing = false;
            }
            "toggle" => {
                self.video_native.playing = !self.video_native.playing;
                if self.video_native.playing {
                    self.video_native.ended = false;
                }
            }
            "seek" => {
                if let Some(ms) = seek_ms {
                    self.video_native.position_ms = ms;
                    self.video_native.ended = false;
                }
            }
            "volume" => {
                if let Some(v) = volume_pct {
                    self.video_native.volume_pct = v.min(100);
                    if v > 0 {
                        self.video_native.muted = false;
                    }
                }
            }
            "mute" => {
                if let Some(m) = muted {
                    self.video_native.muted = m;
                }
            }
            _ => {}
        }
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.videoControl",
            json!({
                "action": action,
                "seekMs": seek_ms.unwrap_or(self.video_native.position_ms),
                "volumePct": volume_pct.unwrap_or(self.video_native.volume_pct),
                "muted": muted.unwrap_or(self.video_native.muted)
            }),
        );
        cx.notify();
    }

    pub(super) fn toggle_video_view_mode(&mut self, use_native: bool, cx: &mut Context<Self>) {
        if use_native == self.video_native.use_native_player {
            return;
        }
        self.video_native.use_native_player = use_native;
        if use_native {
            if !self.video_native.started || (!self.video_native.active && !self.video_native.failed) {
                self.start_native_video_playback(cx);
            } else if !self.video_native.failed {
                self.video_native.last_synced_rect = None;
                self.sync_native_host_stage_rect_now(true);
                self.send_video_control("show", None, None, None, cx);
            }
        } else if self.video_native.active {
            self.send_video_control("pause", None, None, None, cx);
            self.send_video_control("hide", None, None, None, cx);
        }
        cx.notify();
    }

    /// 同步 GPUI 窗口当前客户区物理屏幕矩形到活跃中的原生 Office / MFPlay 视频子进程
    pub(super) fn sync_native_host_stage_rect_now(&mut self, is_video: bool) {
        if !is_ipc_connected() {
            return;
        }
        let (l_pad, t_pad, r_pad, b_pad) = if is_video {
            (
                14.0,
                QL_TITLEBAR_INSET_TOP_DIP + 10.0,
                14.0,
                QL_FOOTER_INSET_BOTTOM_DIP + QL_VIDEO_CONTROLS_BAR_H_DIP,
            )
        } else {
            (
                2.0,
                QL_TITLEBAR_INSET_TOP_DIP + if self.find_bar_open { 38.0 } else { 0.0 },
                2.0,
                QL_FOOTER_INSET_BOTTOM_DIP,
            )
        };
        let Some((hwnd, left, top, right, bottom, win_vis)) =
            compute_own_window_stage_screen_rect(QUICKLOOK_WINDOW_TITLE, l_pad, t_pad, r_pad, b_pad)
        else {
            return;
        };
        let want_vis = win_vis
            && self.visible
            && if is_video {
                self.video_native.use_native_player
                    && self.video_native.active
                    && !self.video_native.failed
            } else {
                self.office_native_mode
            };
        let next_key = (left, top, right, bottom, want_vis);
        if self.video_native.last_synced_rect == Some(next_key) {
            return;
        }
        self.video_native.last_synced_rect = Some(next_key);
        call_rpc_fire_and_forget(
            "quicklook",
            "quicklook.syncNativeHostRect",
            json!({
                "hwnd": hwnd,
                "left": left,
                "top": top,
                "right": right,
                "bottom": bottom,
                "visible": want_vis
            }),
        );
    }

    /// 周期性同步原生宿主坐标 + 拉取视频播放进度/时长/失败回退
    pub(super) fn poll_native_hosts_and_video_state(&mut self, cx: &mut Context<Self>) {
        if !self.visible || !is_ipc_connected() {
            return;
        }
        if self.office_native_mode {
            self.sync_native_host_stage_rect_now(false);
        }
        if self.payload.file_type == "video"
            && self.video_native.started
            && !self.video_native.failed
        {
            self.sync_native_host_stage_rect_now(true);
            if !self.video_native.poll_in_flight {
                self.video_native.poll_in_flight = true;
                let seq = self.load_seq;
                let tx = self.async_tx.clone();
                call_rpc("quicklook", "quicklook.videoState", json!({}), move |val| {
                    let _ = tx.send(AsyncQlMsg::VideoStatePolled { seq, state: val });
                });
            }
        }
        let _ = cx;
    }

    pub(super) fn apply_polled_video_state(&mut self, val: &Value) -> bool {
        self.video_native.poll_in_flight = false;
        if !val.is_object() {
            return false;
        }
        let active = val.get("active").and_then(Value::as_bool).unwrap_or(false);
        let ready = val.get("ready").and_then(Value::as_bool).unwrap_or(false);
        let failed = val.get("failed").and_then(Value::as_bool).unwrap_or(false);
        let ended = val.get("ended").and_then(Value::as_bool).unwrap_or(false);
        let playing = val.get("playing").and_then(Value::as_bool).unwrap_or(false);
        let muted = val.get("muted").and_then(Value::as_bool).unwrap_or(self.video_native.muted);
        let volume_pct = val
            .get("volumePct")
            .and_then(Value::as_u64)
            .map(|v| (v as u32).min(100))
            .unwrap_or(self.video_native.volume_pct);
        let position_ms = val.get("positionMs").and_then(Value::as_u64).unwrap_or(0);
        let duration_ms = val.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
        let video_width = val.get("videoWidth").and_then(Value::as_u64).unwrap_or(0) as u32;
        let video_height = val.get("videoHeight").and_then(Value::as_u64).unwrap_or(0) as u32;

        let changed = self.video_native.active != active
            || self.video_native.ready != ready
            || self.video_native.failed != failed
            || self.video_native.ended != ended
            || self.video_native.playing != playing
            || self.video_native.muted != muted
            || self.video_native.volume_pct != volume_pct
            || self.video_native.position_ms != position_ms
            || self.video_native.duration_ms != duration_ms
            || self.video_native.video_width != video_width
            || self.video_native.video_height != video_height;

        self.video_native.active = active;
        self.video_native.ready = ready;
        self.video_native.ended = ended;
        self.video_native.playing = playing;
        self.video_native.muted = muted;
        self.video_native.volume_pct = volume_pct;
        self.video_native.position_ms = position_ms;
        if duration_ms > 0 {
            self.video_native.duration_ms = duration_ms;
        }
        if video_width > 0 && video_height > 0 {
            self.video_native.video_width = video_width;
            self.video_native.video_height = video_height;
        }
        if failed && !self.video_native.failed {
            // 系统缺解码器或生僻封装加载失败：零闪烁无缝切回 FFmpeg 5 帧胶片视图
            self.video_native.failed = true;
            self.video_native.use_native_player = false;
            return true;
        }
        changed
    }

    /// 快捷键增强：高清 Office-PDF 翻页缩放 + 原生视频 P/K 播停、J/L 快进退 5 秒、M 静音
    pub(super) fn try_handle_native_media_key_down(
        &mut self,
        key: &str,
        ctrl: bool,
        alt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_office_pdf_stage_active() && !ctrl && !alt {
            match key {
                "left" | "pageup" => {
                    let cur = self.office_pdf.active_page;
                    if cur > 0 {
                        self.go_office_pdf_page(cur - 1, cx);
                    }
                    return true;
                }
                "right" | "pagedown" => {
                    self.go_office_pdf_page(self.office_pdf.active_page + 1, cx);
                    return true;
                }
                "home" => {
                    self.go_office_pdf_page(0, cx);
                    return true;
                }
                "end" => {
                    let last = self.office_pdf.page_count.max(1).saturating_sub(1);
                    self.go_office_pdf_page(last, cx);
                    return true;
                }
                "=" | "+" => {
                    self.office_pdf.zoom = (self.office_pdf.zoom + 0.2).clamp(0.5, 2.5);
                    cx.notify();
                    return true;
                }
                "-" => {
                    self.office_pdf.zoom = (self.office_pdf.zoom - 0.2).clamp(0.5, 2.5);
                    cx.notify();
                    return true;
                }
                "0" => {
                    self.office_pdf.zoom = 1.0;
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }

        if self.payload.file_type == "video"
            && self.video_native.use_native_player
            && self.video_native.ready
            && !self.video_native.failed
            && !ctrl
            && !alt
        {
            match key {
                "p" | "k" => {
                    self.send_video_control("toggle", None, None, None, cx);
                    return true;
                }
                "j" => {
                    let target = compute_video_step_target_ms(
                        self.video_native.position_ms,
                        self.video_native.duration_ms,
                        -5000,
                    );
                    self.send_video_control("seek", Some(target), None, None, cx);
                    return true;
                }
                "l" => {
                    let target = compute_video_step_target_ms(
                        self.video_native.position_ms,
                        self.video_native.duration_ms,
                        5000,
                    );
                    self.send_video_control("seek", Some(target), None, None, cx);
                    return true;
                }
                "m" => {
                    let next_mute = !self.video_native.muted;
                    self.send_video_control("mute", None, None, Some(next_mute), cx);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// 渲染原生音频播放舞台（抽离自 mod.rs 保持主模块高内聚精炼）
    pub(super) fn render_audio_stage_view(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ent_tog = cx.entity().downgrade();
        let ent_seek = cx.entity().downgrade();
        let ent_mute = cx.entity().downgrade();
        let ent_vol = cx.entity().downgrade();
        render_audio_player_view(
            &self.payload.name,
            &self.payload.extension,
            self.payload.media_meta.as_ref(),
            self.audio_player.is_opened(),
            self.audio_playing,
            self.audio_pos_ms,
            self.audio_dur_ms,
            self.audio_player.volume_pct(),
            self.audio_player.is_muted(),
            self.audio_player.last_error(),
            pal,
            move |cx| {
                if let Some(ent) = ent_tog.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.audio_playing = this.audio_player.toggle();
                        this.sync_state_to_cpp();
                        cx.notify();
                    });
                }
            },
            move |ratio, cx| {
                if let Some(ent) = ent_seek.upgrade() {
                    ent.update(cx, |this, cx| {
                        let target = (this.audio_dur_ms as f32 * ratio).round() as u64;
                        this.audio_player.seek_ms(target);
                        this.audio_pos_ms = target;
                        cx.notify();
                    });
                }
            },
            move |cx| {
                if let Some(ent) = ent_mute.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.audio_player.toggle_mute();
                        cx.notify();
                    });
                }
            },
            move |vol, cx| {
                if let Some(ent) = ent_vol.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.audio_player.set_volume_pct(vol);
                        cx.notify();
                    });
                }
            },
        )
        .into_any_element()
    }

    /// 渲染统一视频视图：支持原生 MFPlay 影院播控舞台，并可随时与 FFmpeg 5 帧胶片互切
    pub(super) fn render_video_unified_view(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if !self.video_native.use_native_player || self.video_native.failed {
            let ent_sel = cx.entity().downgrade();
            let ent_open = cx.entity().downgrade();
            let can_switch_native = self.payload.native_video_playable && !self.video_native.failed;
            return v_flex()
                .size_full()
                .overflow_hidden()
                .when(can_switch_native, |col| {
                    col.child(
                        h_dir()
                            .w_full()
                            .px(px(14.0))
                            .py(px(6.0))
                            .flex_shrink_0()
                            .bg(pal.surface_elevated)
                            .border_b_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("当前处于 5 帧关键帧胶片总览")),
                            )
                            .child(
                                h_dir()
                                    .id("ql-vid-back-to-native")
                                    .h(px(26.0))
                                    .px(px(10.0))
                                    .gap(px(5.0))
                                    .rounded(px(R_CHIP))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_video_view_mode(true, cx);
                                    }))
                                    .child(
                                        lucide_svg("play", 12.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("返回内嵌播放")),
                                    ),
                            ),
                    )
                })
                .child(
                    div().flex_1().min_h_0().w_full().child(render_video_preview_view(
                        self.video_probe.as_ref(),
                        self.payload.media_meta.as_ref(),
                        self.video_poster_image.clone(),
                        &self.video_frame_images,
                        self.video_selected_frame,
                        self.video_probing,
                        &self.content_scroll,
                        pal,
                        move |idx, cx| {
                            if let Some(ent) = ent_sel.upgrade() {
                                ent.update(cx, |this, cx| {
                                    this.video_selected_frame = idx;
                                    cx.notify();
                                });
                            }
                        },
                        move |cx| {
                            if let Some(ent) = ent_open.upgrade() {
                                ent.update(cx, |this, cx| this.open_default_and_hide(cx));
                            }
                        },
                    )),
                )
                .into_any_element();
        }

        // 原生 MFPlay 硬解视频影院舞台 + 底部现代播控条
        let dur_ms = self.video_native.duration_ms.max(
            self.payload
                .media_meta
                .as_ref()
                .map(|m| (m.duration_sec * 1000.0).round() as u64)
                .unwrap_or(0),
        );
        let pos_ms = self.video_native.position_ms.min(if dur_ms > 0 { dur_ms } else { u64::MAX });
        let progress = compute_video_progress_ratio(pos_ms, dur_ms);
        let is_playing = self.video_native.playing;
        let is_muted = self.video_native.muted;
        let vol_pct = self.video_native.volume_pct;
        let is_ready = self.video_native.ready;
        let vw = self.video_native.video_width.max(
            self.payload
                .media_meta
                .as_ref()
                .map(|m| m.width)
                .unwrap_or(0),
        );
        let vh = self.video_native.video_height.max(
            self.payload
                .media_meta
                .as_ref()
                .map(|m| m.height)
                .unwrap_or(0),
        );

        v_flex()
            .size_full()
            .overflow_hidden()
            .p(px(10.0))
            .gap(px(10.0))
            // 上方纯黑影院画布占位（MFPlay 隔离视频窗精准贴合于此；加载中先展首帧海报防黑闪）
            .child(
                div()
                    .flex_1()
                    .min_h(px(160.0))
                    .w_full()
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .bg(gpui_kit::black())
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!is_ready, |box_el| {
                        box_el.child(if let Some(ref poster) = self.video_poster_image {
                            img(poster.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                                .into_any_element()
                        } else {
                            v_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    lucide_svg("loader-circle", 28.0)
                                        .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("正在启动原生硬解视频播放…")),
                                )
                                .into_any_element()
                        })
                    }),
            )
            // 下方固定高度现代播控工作条（进度条严格保持 LTR，控制区遵循 RTL 逻辑）
            .child(
                v_flex()
                    .w_full()
                    .h(px(QL_VIDEO_CONTROLS_BAR_H_DIP - 14.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(10.0))
                    .gap(px(8.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_subtle)
                    // 1. 40 段可点击时间轴 + 等宽数字时间
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                div()
                                    .w(px(52.0))
                                    .flex_shrink_0()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(ltr_isolate(&format_duration_sec(
                                        pos_ms as f64 / 1000.0,
                                    ))),
                            )
                            .child(
                                h_flex()
                                    .flex_1()
                                    .h(px(10.0))
                                    .rounded(px(99.0))
                                    .bg(pal.control_track)
                                    .overflow_hidden()
                                    .children((0..40usize).map(|seg| {
                                        let seg_ratio = (seg as f32 + 0.5) / 40.0;
                                        let filled = seg_ratio <= progress + 0.008;
                                        div()
                                            .id(SharedString::from(format!("ql-vid-seek-{seg}")))
                                            .flex_1()
                                            .h_full()
                                            .cursor_pointer()
                                            .bg(if filled { pal.accent } else { pal.control_track })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if dur_ms > 0 {
                                                    let target = ((dur_ms as f64)
                                                        * (seg as f64 / 40.0))
                                                        .round()
                                                        as u64;
                                                    this.send_video_control(
                                                        "seek",
                                                        Some(target),
                                                        None,
                                                        None,
                                                        cx,
                                                    );
                                                }
                                            }))
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(52.0))
                                    .flex_shrink_0()
                                    .text_right()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&format_duration_sec(
                                        dur_ms as f64 / 1000.0,
                                    ))),
                            ),
                    )
                    // 2. 播停 / ±5s / 音量静音 / 5 帧胶片 / 外部打开
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        h_dir()
                                            .id("ql-vid-toggle-play")
                                            .h(px(30.0))
                                            .px(px(14.0))
                                            .gap(px(6.0))
                                            .rounded(px(99.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.accent)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_video_control(
                                                    "toggle", None, None, None, cx,
                                                );
                                            }))
                                            .child(
                                                lucide_svg(
                                                    if is_playing { "pause" } else { "play" },
                                                    13.5,
                                                )
                                                .flex_shrink_0()
                                                .text_color(gpui_kit::white()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(gpui_kit::white())
                                                    .whitespace_nowrap()
                                                    .child(if is_playing {
                                                        i18n::tr_zh("暂停 (P)")
                                                    } else {
                                                        i18n::tr_zh("播放 (P)")
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("ql-vid-back-5s")
                                            .h(px(28.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CHIP))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("快退 5 秒 (J)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let target = compute_video_step_target_ms(
                                                    this.video_native.position_ms,
                                                    this.video_native.duration_ms,
                                                    -5000,
                                                );
                                                this.send_video_control(
                                                    "seek",
                                                    Some(target),
                                                    None,
                                                    None,
                                                    cx,
                                                );
                                            }))
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child("-5s"),
                                    )
                                    .child(
                                        div()
                                            .id("ql-vid-fwd-5s")
                                            .h(px(28.0))
                                            .px(px(8.0))
                                            .rounded(px(R_CHIP))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("快进 5 秒 (L)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let target = compute_video_step_target_ms(
                                                    this.video_native.position_ms,
                                                    this.video_native.duration_ms,
                                                    5000,
                                                );
                                                this.send_video_control(
                                                    "seek",
                                                    Some(target),
                                                    None,
                                                    None,
                                                    cx,
                                                );
                                            }))
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child("+5s"),
                                    )
                                    .child(
                                        div()
                                            .id("ql-vid-mute")
                                            .size(px(28.0))
                                            .rounded(px(R_CHIP))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("静音切换 (M)")).build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let next = !this.video_native.muted;
                                                this.send_video_control(
                                                    "mute",
                                                    None,
                                                    None,
                                                    Some(next),
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                lucide_svg(
                                                    if is_muted || vol_pct == 0 {
                                                        "volume-x"
                                                    } else {
                                                        "volume-2"
                                                    },
                                                    14.5,
                                                )
                                                .text_color(pal.text_secondary),
                                            ),
                                    )
                                    .children([25u32, 50, 75, 100].into_iter().map(|v| {
                                        let active = !is_muted && vol_pct >= v;
                                        div()
                                            .id(SharedString::from(format!("ql-vid-vol-{v}")))
                                            .w(px(12.0))
                                            .h(px(8.0 + (v as f32 / 100.0) * 10.0))
                                            .rounded(px(2.5))
                                            .cursor_pointer()
                                            .bg(if active { pal.accent } else { pal.control_track })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send_video_control(
                                                    "volume",
                                                    None,
                                                    Some(v),
                                                    Some(false),
                                                    cx,
                                                );
                                            }))
                                    })),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .when(vw > 0 && vh > 0, |r| {
                                        r.child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(R_CHIP))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .text_color(pal.text_muted)
                                                .child(ltr_isolate(&format!("{vw}×{vh}"))),
                                        )
                                    })
                                    .child(
                                        h_dir()
                                            .id("ql-vid-storyboard-mode")
                                            .h(px(28.0))
                                            .px(px(9.0))
                                            .gap(px(5.0))
                                            .rounded(px(R_CHIP))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_video_view_mode(false, cx);
                                            }))
                                            .child(
                                                lucide_svg("film", 12.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .whitespace_nowrap()
                                                    .child(i18n::tr_zh("5 帧胶片")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("ql-vid-open-ext-native")
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .gap(px(5.0))
                                            .rounded(px(R_CHIP))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_default_and_hide(cx);
                                            }))
                                            .child(
                                                lucide_svg("external-link", 12.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_primary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .whitespace_nowrap()
                                                    .child(i18n::tr_zh("外部播放器")),
                                            ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_progress_ratio_handles_zero_and_clamps_bounds() {
        assert_eq!(compute_video_progress_ratio(0, 0), 0.0);
        assert_eq!(compute_video_progress_ratio(500, 0), 0.0);
        assert!((compute_video_progress_ratio(5000, 10000) - 0.5).abs() < 1e-6);
        assert_eq!(compute_video_progress_ratio(15000, 10000), 1.0);
    }

    #[test]
    fn video_step_target_clamps_within_duration() {
        assert_eq!(compute_video_step_target_ms(2000, 60000, -5000), 0);
        assert_eq!(compute_video_step_target_ms(10000, 60000, -5000), 5000);
        assert_eq!(compute_video_step_target_ms(58000, 60000, 5000), 60000);
        assert_eq!(compute_video_step_target_ms(1000, 0, 5000), 6000);
    }

    #[test]
    fn video_state_reset_preserves_user_volume_and_mute_prefs() {
        let mut st = NativeVideoPlaybackState {
            volume_pct: 45,
            muted: true,
            playing: true,
            failed: true,
            position_ms: 12345,
            ..Default::default()
        };
        st.reset_for_new_file();
        assert_eq!(st.volume_pct, 45);
        assert!(st.muted);
        assert!(!st.playing);
        assert!(!st.failed);
        assert_eq!(st.position_ms, 0);
    }
}
