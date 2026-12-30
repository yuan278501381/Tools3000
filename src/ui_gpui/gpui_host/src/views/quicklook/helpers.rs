// ─────────────────────────────────────────────────────────────────────────────
// quicklook/helpers.rs — QuickLook 工具按钮原语、纯文本/目录回退解析与滑窗节拍纯策略
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;
use std::time::Duration;

use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, icon_chevron_back, icon_chevron_forward, ltr_isolate};
use crate::theme_bridge::GpuiPalette;
use crate::ui_primitives::{kbd_cap_compact, R_CHIP};
use crate::views::quicklook::code_markdown::CodeLang;
use crate::views::quicklook::scroll_view::reset_scroll_handle;
use crate::views::quicklook::types::{FolderChild, QuickLookPayload};

use super::{AsyncQlMsg, QuickLookAppView};

pub(super) const QUICKLOOK_PDF_CACHE_RADIUS: u32 = 2;
pub(super) const QUICKLOOK_POLL_ACTIVE_MS: u64 = 16;
pub(super) const QUICKLOOK_POLL_IDLE_VISIBLE_MS: u64 = 120;
pub(super) const QUICKLOOK_POLL_HIDDEN_MS: u64 = 500;
const QUICKLOOK_PPT_SIDEBAR_WIDTH_PX: f32 = 208.0;
const QUICKLOOK_FLOAT_NAV_EDGE_INSET_PX: f32 = 10.0;
const QUICKLOOK_PPT_FLOAT_OFFSET_MIN_VP_W: f32 = 460.0;

/// 画面左右居中大悬浮 `<` / `>` 按钮的导航目标语义
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuickLookFloatNavKind {
    /// 切换同目录上一个/下一个文件（单页内容：图片、文本、代码、音视频、单页 PDF/PPT 等）
    SiblingFile,
    /// 原生 PDF 多页翻页
    PdfPage,
    /// Office 高清原版 PDF 多页翻页
    OfficePdfPage,
    /// PPTX 幻灯片大纲视图多页翻页
    PresentationSlide,
}

/// 悬浮左右大按钮语义裁决的纯数据输入快照
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct QuickLookFloatNavInput<'a> {
    pub file_type: &'a str,
    pub loading: bool,
    pub exists: bool,
    pub safe_notice_only: bool,
    pub office_native_mode: bool,
    pub pdf_password_protected: bool,
    pub pdf_page_count: u32,
    pub pdf_active_page: u32,
    pub office_pdf_stage_active: bool,
    pub office_pdf_page_count: u32,
    pub office_pdf_active_page: u32,
    pub presentation_slide_count: usize,
    pub presentation_active_slide: usize,
}

/// 悬浮左右大按钮语义与边界可用态裁决结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct QuickLookFloatNavState {
    pub kind: QuickLookFloatNavKind,
    pub can_prev: bool,
    pub can_next: bool,
}

impl QuickLookFloatNavState {
    pub(super) const fn is_page_mode(self) -> bool {
        !matches!(self.kind, QuickLookFloatNavKind::SiblingFile)
    }
}

/// 纯函数：根据当前预览类型与页数裁决左右大悬浮按钮是「页内翻页」还是「切换同目录文件」，
/// 并精确计算首页/末页边界可用态。
pub(super) fn resolve_quicklook_float_nav(
    input: QuickLookFloatNavInput<'_>,
) -> QuickLookFloatNavState {
    let sibling_default = QuickLookFloatNavState {
        kind: QuickLookFloatNavKind::SiblingFile,
        can_prev: true,
        can_next: true,
    };

    if input.loading || !input.exists || input.safe_notice_only || input.office_native_mode {
        return sibling_default;
    }

    if input.file_type == "pdf" {
        if !input.pdf_password_protected && input.pdf_page_count > 1 {
            let cur = input.pdf_active_page.min(input.pdf_page_count - 1);
            return QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PdfPage,
                can_prev: cur > 0,
                can_next: cur + 1 < input.pdf_page_count,
            };
        }
        return sibling_default;
    }

    if matches!(input.file_type, "presentation" | "office_legacy") && input.office_pdf_stage_active
    {
        if input.office_pdf_page_count > 1 {
            let cur = input.office_pdf_active_page.min(input.office_pdf_page_count - 1);
            return QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::OfficePdfPage,
                can_prev: cur > 0,
                can_next: cur + 1 < input.office_pdf_page_count,
            };
        }
        return sibling_default;
    }

    if input.file_type == "presentation" {
        if input.presentation_slide_count > 1 {
            let cur = input
                .presentation_active_slide
                .min(input.presentation_slide_count - 1);
            return QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PresentationSlide,
                can_prev: cur > 0,
                can_next: cur + 1 < input.presentation_slide_count,
            };
        }
        return sibling_default;
    }

    sibling_default
}

/// 纯函数：构造多语种翻页 Tooltip（复用 zh.json 已有「上一页」「下一页」键并隔离快捷键令牌）
pub(super) fn format_page_nav_tooltip(is_next: bool) -> SharedString {
    let label = if is_next {
        i18n::tr_zh_str("下一页")
    } else {
        i18n::tr_zh_str("上一页")
    };
    let key = if is_next { "PageDown" } else { "PageUp" };
    let key_iso = ltr_isolate(key);
    SharedString::from(format!("{label} ({key_iso})"))
}

/// 纯函数：计算逻辑起始端悬浮按钮的边距（PPTX 大纲视图下自动避让 208px 缩略导航栏）
pub(super) fn compute_float_prev_inset_px(kind: QuickLookFloatNavKind, viewport_w: f32) -> f32 {
    if kind == QuickLookFloatNavKind::PresentationSlide
        && viewport_w >= QUICKLOOK_PPT_FLOAT_OFFSET_MIN_VP_W
    {
        QUICKLOOK_PPT_SIDEBAR_WIDTH_PX + QUICKLOOK_FLOAT_NAV_EDGE_INSET_PX
    } else {
        QUICKLOOK_FLOAT_NAV_EDGE_INSET_PX
    }
}

/// 纯函数：比较两个路径是否处于同一父目录（用于切文件时平滑保留底栏切文件控件可见态防闪烁）
pub(super) fn same_parent_dir(a: &str, b: &str) -> bool {
    let Some(pa) = Path::new(a).parent().and_then(|p| p.to_str()) else {
        return false;
    };
    let Some(pb) = Path::new(b).parent().and_then(|p| p.to_str()) else {
        return false;
    };
    !pa.is_empty() && pa.eq_ignore_ascii_case(pb)
}

/// 轻量检测当前路径所在父目录是否存在至少 1 个其他可切换同级条目（命中即短路返回，绝不遍历大目录）
pub(super) fn has_multiple_local_siblings(base_path: &str) -> bool {
    let p = Path::new(base_path);
    let Some(parent) = p.parent() else {
        return false;
    };
    let Some(cur_name) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if cur_name.is_empty() {
        return false;
    }
    let cur_lower = cur_name.to_lowercase();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return false;
    };
    for ent in entries.flatten() {
        let name = ent.file_name();
        if let Some(name_str) = name.to_str() {
            if !name_str.is_empty() && name_str.to_lowercase() != cur_lower {
                return true;
            }
        } else if !name.is_empty() {
            return true;
        }
    }
    false
}

impl QuickLookAppView {
    /// 后台轻量探测同目录是否存在多个可切换文件（最多读取 2 项即短路，绝不阻塞 UI 渲染）
    pub(super) fn spawn_sibling_availability_probe(&mut self, seq: u64) {
        if self.payload.exists && !self.payload.path.is_empty() {
            self.sibling_probe_pending = true;
            let probe_path = self.payload.path.clone();
            let tx = self.async_tx.clone();
            std::thread::spawn(move || {
                let has_siblings = has_multiple_local_siblings(&probe_path);
                let _ = tx.send(AsyncQlMsg::SiblingAvailabilityReady { seq, has_siblings });
            });
        } else {
            self.has_sibling_files = false;
            self.sibling_probe_pending = false;
        }
    }

    pub(super) fn current_float_nav_state(&self) -> QuickLookFloatNavState {
        let presentation_slide_count = self
            .payload
            .presentation
            .as_ref()
            .map(|p| p.slides.len())
            .unwrap_or(0);
        resolve_quicklook_float_nav(QuickLookFloatNavInput {
            file_type: self.payload.file_type.as_str(),
            loading: self.loading,
            exists: self.payload.exists,
            safe_notice_only: self.payload.is_safe_notice_only(),
            office_native_mode: self.office_native_mode,
            pdf_password_protected: self.payload.pdf_password_protected,
            pdf_page_count: self.payload.pdf_page_count,
            pdf_active_page: self.pdf_active_page,
            office_pdf_stage_active: self.is_office_pdf_stage_active(),
            office_pdf_page_count: self.office_pdf.page_count,
            office_pdf_active_page: self.office_pdf.active_page,
            presentation_slide_count,
            presentation_active_slide: self.active_slide_idx,
        })
    }

    pub(super) fn step_float_nav(
        &mut self,
        kind: QuickLookFloatNavKind,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        match kind {
            QuickLookFloatNavKind::SiblingFile => self.step_sibling(delta, cx),
            QuickLookFloatNavKind::PdfPage => {
                if delta < 0 {
                    if self.pdf_active_page > 0 {
                        self.go_pdf_page(self.pdf_active_page - 1, cx);
                    }
                } else if self.pdf_active_page + 1 < self.payload.pdf_page_count {
                    self.go_pdf_page(self.pdf_active_page + 1, cx);
                }
            }
            QuickLookFloatNavKind::OfficePdfPage => {
                if delta < 0 {
                    if self.office_pdf.active_page > 0 {
                        self.go_office_pdf_page(self.office_pdf.active_page - 1, cx);
                    }
                } else if self.office_pdf.active_page + 1 < self.office_pdf.page_count {
                    self.go_office_pdf_page(self.office_pdf.active_page + 1, cx);
                }
            }
            QuickLookFloatNavKind::PresentationSlide => {
                let total = self
                    .payload
                    .presentation
                    .as_ref()
                    .map(|p| p.slides.len())
                    .unwrap_or(0);
                if delta < 0 {
                    if self.active_slide_idx > 0 {
                        self.active_slide_idx -= 1;
                        reset_scroll_handle(&self.content_scroll);
                        cx.notify();
                    }
                } else if self.active_slide_idx + 1 < total {
                    self.active_slide_idx += 1;
                    reset_scroll_handle(&self.content_scroll);
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn footer_meta_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.payload.formatted_size.is_empty() {
            parts.push(ltr_isolate(&self.payload.formatted_size).to_string());
        }
        if !self.payload.modified.is_empty() && self.payload.modified != "-" {
            parts.push(ltr_isolate(&self.payload.modified).to_string());
        }
        if self.is_image_like() {
            if let Some(ref f) = self.loaded_image
                && f.width > 0 && f.height > 0 {
                    parts.push(ltr_isolate(&format!("{}×{}", f.width, f.height)).to_string());
                }
            parts.push(ltr_isolate(&format!("{:.0}%", self.image_scale * 100.0)).to_string());
            if self.image_rotate_deg != 0 {
                parts.push(ltr_isolate(&format!("{}°", self.image_rotate_deg)).to_string());
            }
            if !self.payload.design_meta.is_empty() {
                parts.push(self.payload.design_meta.clone());
            }
        } else if matches!(self.payload.file_type.as_str(), "code" | "markdown" | "html") {
            if !self.payload.encoding.is_empty() {
                parts.push(ltr_isolate(&self.payload.encoding).to_string());
            }
            let lines_s = self.code_lines.len().to_string();
            parts.push(i18n::tr_zh_fmt_str(
                "{{count}} 行",
                &[("count", lines_s.as_str())],
            ));
            let lang_label = if self.payload.file_type == "markdown" {
                "Markdown"
            } else {
                CodeLang::from_ext(&self.payload.extension).display_name()
            };
            parts.push(ltr_isolate(lang_label).to_string());
        } else if self.payload.file_type == "pdf" && self.payload.pdf_page_count > 0 {
            let p_s = (self.pdf_active_page + 1).to_string();
            let t_s = self.payload.pdf_page_count.to_string();
            parts.push(i18n::tr_zh_fmt_str(
                "第 {{page}} / {{total}} 页",
                &[("page", p_s.as_str()), ("total", t_s.as_str())],
            ));
            parts.push(ltr_isolate(&format!("{:.0}%", self.pdf_zoom * 100.0)).to_string());
        } else if self.is_office_pdf_stage_active() && self.office_pdf.page_count > 0 {
            let p_s = (self.office_pdf.active_page + 1).to_string();
            let t_s = self.office_pdf.page_count.to_string();
            parts.push(i18n::tr_zh_fmt_str(
                "第 {{page}} / {{total}} 页",
                &[("page", p_s.as_str()), ("total", t_s.as_str())],
            ));
            parts.push(ltr_isolate(&format!("{:.0}%", self.office_pdf.zoom * 100.0)).to_string());
        } else if self.payload.file_type == "presentation"
            && let Some(ref pres) = self.payload.presentation {
                let total = pres.slides.len();
                if total > 0 {
                    let p_s = (self.active_slide_idx + 1).min(total).to_string();
                    let t_s = pres.total_slide_count.max(total).to_string();
                    parts.push(i18n::tr_zh_fmt_str(
                        "第 {{page}} / {{total}} 页",
                        &[("page", p_s.as_str()), ("total", t_s.as_str())],
                    ));
                }
            }
        parts.join("  ·  ")
    }

    /// 渲染画面左右居中大悬浮 `<` / `>` 按钮（多页文档=上一页/下一页，单页内容=上一个/下一个文件，RTL 自动镜像）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_float_nav_button(
        &self,
        is_next: bool,
        float_nav: QuickLookFloatNavState,
        eff_vp_w: f32,
        stage_h: f32,
        rtl: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let kind = float_nav.kind;
        let is_page = float_nav.is_page_mode();
        let enabled = if is_next {
            float_nav.can_next
        } else {
            float_nav.can_prev
        };
        let delta = if is_next { 1 } else { -1 };
        let inset = if is_next {
            QUICKLOOK_FLOAT_NAV_EDGE_INSET_PX
        } else {
            compute_float_prev_inset_px(kind, eff_vp_w)
        };
        let icon = if is_next {
            icon_chevron_forward()
        } else {
            icon_chevron_back()
        };
        let id = if is_next {
            "ql-float-next"
        } else {
            "ql-float-prev"
        };
        let anchor_right = is_next ^ rtl;

        div()
            .id(id)
            .absolute()
            .when(!anchor_right, |d| d.left(px(inset)))
            .when(anchor_right, |d| d.right(px(inset)))
            .top(px((stage_h * 0.5 - 18.0).max(16.0)))
            .size(px(34.0))
            .rounded(px(99.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if enabled {
                pal.border_subtle
            } else {
                pal.border_hairline
            })
            .when(enabled, |d| {
                d.shadow_md()
                    .opacity(0.68)
                    .cursor_pointer()
                    .hover(|s| s.opacity(1.0).bg(pal.accent_soft))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.step_float_nav(kind, delta, cx);
                    }))
            })
            .when(!enabled, |d| d.opacity(0.28).cursor_default())
            .flex()
            .items_center()
            .justify_center()
            .tooltip(move |w, cx| {
                let tip = if is_page {
                    format_page_nav_tooltip(is_next)
                } else if is_next {
                    i18n::tr_zh("下一个文件 (Alt+↓)")
                } else {
                    i18n::tr_zh("上一个文件 (Alt+↑)")
                };
                Tooltip::new(tip).build(w, cx)
            })
            .child(lucide_svg(icon, 16.0).text_color(if enabled {
                pal.text_primary
            } else {
                pal.text_muted
            }))
            .into_any_element()
    }

    /// 渲染底栏紧凑「上一文件 / 下一文件」分段按钮组（仅在多页文档且同目录存在多个文件时展示）
    pub(super) fn render_footer_sibling_switcher(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        h_dir()
            .flex_shrink_0()
            .gap(px(10.0))
            .items_center()
            .child(
                h_dir()
                    .h(px(22.0))
                    .flex_shrink_0()
                    .rounded(px(R_CHIP))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .overflow_hidden()
                    .items_center()
                    .child(
                        div()
                            .id("ql-footer-prev-file")
                            .h_full()
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("上一个文件 (Alt+↑)")).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.step_sibling(-1, cx)))
                            .child(
                                lucide_svg(icon_chevron_back(), 12.5).text_color(pal.text_primary),
                            ),
                    )
                    .child(div().w(px(1.0)).h(px(12.0)).bg(pal.border_hairline))
                    .child(
                        div()
                            .px(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_svg("file", 11.5).text_color(pal.text_muted)),
                    )
                    .child(div().w(px(1.0)).h(px(12.0)).bg(pal.border_hairline))
                    .child(
                        div()
                            .id("ql-footer-next-file")
                            .h_full()
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("下一个文件 (Alt+↓)")).build(w, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.step_sibling(1, cx)))
                            .child(
                                lucide_svg(icon_chevron_forward(), 12.5)
                                    .text_color(pal.text_primary),
                            ),
                    ),
            )
            .child(div().w(px(1.0)).h(px(14.0)).bg(pal.border_hairline))
            .into_any_element()
    }
}

/// 纯函数：围绕当前激活 PDF 页码计算允许保留的滑窗区间（±2 共 5 页，防百页 PDF 位图无限膨胀）
pub(super) fn should_keep_pdf_cached_page(page_idx: u32, active_page: u32) -> bool {
    page_idx.abs_diff(active_page) <= QUICKLOOK_PDF_CACHE_RADIUS
}

/// 纯函数：根据当前交互活跃度计算后台消息泵自适应休眠周期（彻底消灭 16ms 永久 60Hz 空转）
pub(super) fn compute_quicklook_poll_interval(visible: bool, has_active_work: bool) -> Duration {
    if !visible {
        Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
    } else if has_active_work {
        Duration::from_millis(QUICKLOOK_POLL_ACTIVE_MS)
    } else {
        Duration::from_millis(QUICKLOOK_POLL_IDLE_VISIBLE_MS)
    }
}

pub(super) fn ql_icon_btn(
    id: &'static str,
    icon_name: &'static str,
    active: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .relative()
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
        .border_1()
        .border_color(if active { pal.accent } else { gpui_kit::transparent_black() })
        .hover(move |s| s.bg(if active { pal.accent_soft } else { pal.wash_strong }))
        .child(lucide_svg(icon_name, 13.5).text_color(if active {
            pal.accent_text
        } else {
            pal.text_secondary
        }))
        // 开启态底部 2px 主题强调亮条，确保「自动换行 / 行号 / 置顶」等开关状态一眼高对比可辨
        .when(active, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(1.5))
                    .left(px(6.0))
                    .right(px(6.0))
                    .h(px(2.0))
                    .rounded(px(99.0))
                    .bg(pal.accent),
            )
        })
}

pub(super) fn ql_tool_pill(
    id: &'static str,
    icon_name: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    pal: GpuiPalette,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    h_dir()
        .id(id)
        .flex_shrink_0()
        .h(px(26.0))
        .px(px(8.0))
        .gap(px(4.5))
        .rounded(px(R_CHIP))
        .items_center()
        .cursor_pointer()
        .bg(if active { pal.accent_soft } else { pal.surface_bg })
        .border_1()
        .border_color(if active { pal.accent_border } else { pal.border_subtle })
        .hover(|s| s.bg(pal.wash_strong))
        .child(
            lucide_svg(icon_name, 12.5)
                .flex_shrink_0()
                .text_color(if active {
                    pal.accent_text
                } else {
                    pal.text_secondary
                }),
        )
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { pal.accent_text } else { pal.text_primary })
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(super) fn footer_key_hint(
    key: &str,
    label: impl Into<SharedString>,
    pal: GpuiPalette,
) -> impl IntoElement {
    h_dir()
        .gap(px(4.0))
        .items_center()
        .child(kbd_cap_compact(key, pal))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .text_color(pal.text_muted)
                .whitespace_nowrap()
                .child(label.into()),
        )
}

pub(super) fn strip_html_tags_readable(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn resolve_local_sibling(base_path: &str, delta: i32) -> Option<String> {
    let p = Path::new(base_path);
    let parent = p.parent()?;
    let mut entries: Vec<String> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok().map(|x| x.path().to_string_lossy().to_string()))
        .collect();
    entries.sort_by_key(|s| s.to_lowercase());
    let idx = entries.iter().position(|x| x.eq_ignore_ascii_case(base_path))?;
    let next = ((idx as isize + delta as isize).rem_euclid(entries.len() as isize)) as usize;
    entries.get(next).cloned()
}

/// 独立脱机模式下的本地直接预览回退（支持命令行 `--quicklook <path>` 单独验证！）
pub(super) fn build_offline_fallback_payload(path: &str) -> QuickLookPayload {
    let p = Path::new(path);
    let Ok(meta) = std::fs::metadata(p) else {
        return QuickLookPayload {
            exists: false,
            path: path.to_string(),
            error: "file_not_found".into(),
            ..Default::default()
        };
    };
    let is_dir = meta.is_dir();
    let name = p.file_name().and_then(|s| s.to_str()).unwrap_or(path).to_string();
    let ext = if is_dir {
        String::new()
    } else {
        p.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let size = if is_dir { 0 } else { meta.len() };
    let file_type = if is_dir {
        "folder"
    } else if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "tif" | "tiff") {
        "image"
    } else if matches!(ext.as_str(), "md" | "markdown") {
        "markdown"
    } else if matches!(ext.as_str(), "csv" | "tsv") {
        "csv"
    } else if matches!(ext.as_str(), "html" | "htm") {
        "html"
    } else if matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac") {
        "audio"
    } else if matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "avi" | "webm") {
        "video"
    } else if ext == "pdf" {
        "pdf"
    } else {
        "code"
    }
    .to_string();

    let mut payload = QuickLookPayload {
        exists: true,
        loading: false,
        path: path.to_string(),
        name,
        extension: ext,
        file_type: file_type.clone(),
        is_directory: is_dir,
        size,
        formatted_size: if is_dir {
            i18n::tr_zh_str("文件夹")
        } else {
            format!("{size} B")
        },
        modified: "-".into(),
        ..Default::default()
    };

    if is_dir {
        if let Ok(rd) = std::fs::read_dir(p) {
            for ent in rd.flatten().take(500) {
                let is_d = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let sz = if is_d { 0 } else { ent.metadata().map(|m| m.len()).unwrap_or(0) };
                if is_d {
                    payload.folder_total_dirs += 1;
                } else {
                    payload.folder_total_files += 1;
                }
                payload.folder_children.push(FolderChild {
                    name: ent.file_name().to_string_lossy().to_string(),
                    path: ent.path().to_string_lossy().to_string(),
                    is_directory: is_d,
                    extension: String::new(),
                    size: sz,
                    formatted_size: if is_d { "-".into() } else { format!("{sz} B") },
                    modified: "-".into(),
                });
            }
        }
    } else if matches!(file_type.as_str(), "code" | "markdown" | "csv" | "html")
        && let Ok(raw) = std::fs::read(p) {
            let take = raw.len().min(262144);
            if let Ok(txt) = std::str::from_utf8(&raw[..take]) {
                payload.encoding = "UTF-8".into();
                payload.content = txt.to_string();
                payload.truncated = raw.len() > take;
            } else {
                payload.file_type = "binary".into();
            }
        }

    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_sliding_window_keeps_active_page_plus_minus_two() {
        assert!(!should_keep_pdf_cached_page(0, 5));
        assert!(!should_keep_pdf_cached_page(2, 5));
        assert!(should_keep_pdf_cached_page(3, 5));
        assert!(should_keep_pdf_cached_page(5, 5));
        assert!(should_keep_pdf_cached_page(7, 5));
        assert!(!should_keep_pdf_cached_page(8, 5));
        assert!(should_keep_pdf_cached_page(0, 0));
        assert!(should_keep_pdf_cached_page(2, 0));
        assert!(!should_keep_pdf_cached_page(3, 0));
    }

    #[test]
    fn quicklook_poll_interval_scales_down_when_idle_or_hidden() {
        assert_eq!(
            compute_quicklook_poll_interval(true, true),
            Duration::from_millis(QUICKLOOK_POLL_ACTIVE_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(true, false),
            Duration::from_millis(QUICKLOOK_POLL_IDLE_VISIBLE_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(false, true),
            Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
        );
        assert_eq!(
            compute_quicklook_poll_interval(false, false),
            Duration::from_millis(QUICKLOOK_POLL_HIDDEN_MS)
        );
    }

    fn base_float_nav_input(file_type: &str) -> QuickLookFloatNavInput<'_> {
        QuickLookFloatNavInput {
            file_type,
            loading: false,
            exists: true,
            safe_notice_only: false,
            office_native_mode: false,
            pdf_password_protected: false,
            pdf_page_count: 0,
            pdf_active_page: 0,
            office_pdf_stage_active: false,
            office_pdf_page_count: 0,
            office_pdf_active_page: 0,
            presentation_slide_count: 0,
            presentation_active_slide: 0,
        }
    }

    #[test]
    fn float_nav_keeps_sibling_file_switch_for_single_page_media_and_docs() {
        for ft in ["image", "code", "markdown", "video", "audio", "spreadsheet", "folder"] {
            let st = resolve_quicklook_float_nav(base_float_nav_input(ft));
            assert_eq!(
                st,
                QuickLookFloatNavState {
                    kind: QuickLookFloatNavKind::SiblingFile,
                    can_prev: true,
                    can_next: true,
                },
                "file_type={ft} should keep sibling file switching"
            );
            assert!(!st.is_page_mode());
        }

        // 单页 PDF / 0 页 PDF / 加密多页 PDF 均回落切文件，不误入翻页
        let mut single_pdf = base_float_nav_input("pdf");
        single_pdf.pdf_page_count = 1;
        assert_eq!(
            resolve_quicklook_float_nav(single_pdf).kind,
            QuickLookFloatNavKind::SiblingFile
        );

        let mut locked_pdf = base_float_nav_input("pdf");
        locked_pdf.pdf_page_count = 12;
        locked_pdf.pdf_password_protected = true;
        assert_eq!(
            resolve_quicklook_float_nav(locked_pdf).kind,
            QuickLookFloatNavKind::SiblingFile
        );

        // 单页 PPTX 与单页 Office PDF 同样保持切文件
        let mut single_ppt = base_float_nav_input("presentation");
        single_ppt.presentation_slide_count = 1;
        assert_eq!(
            resolve_quicklook_float_nav(single_ppt).kind,
            QuickLookFloatNavKind::SiblingFile
        );

        let mut single_office_pdf = base_float_nav_input("presentation");
        single_office_pdf.office_pdf_stage_active = true;
        single_office_pdf.office_pdf_page_count = 1;
        single_office_pdf.presentation_slide_count = 5;
        assert_eq!(
            resolve_quicklook_float_nav(single_office_pdf).kind,
            QuickLookFloatNavKind::SiblingFile
        );
    }

    #[test]
    fn float_nav_switches_to_page_mode_with_first_middle_last_bounds_for_multipage_pdf() {
        let mut pdf = base_float_nav_input("pdf");
        pdf.pdf_page_count = 5;

        // 首页：左禁右可用
        pdf.pdf_active_page = 0;
        assert_eq!(
            resolve_quicklook_float_nav(pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PdfPage,
                can_prev: false,
                can_next: true,
            }
        );

        // 中间页：左右均可用
        pdf.pdf_active_page = 2;
        assert_eq!(
            resolve_quicklook_float_nav(pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PdfPage,
                can_prev: true,
                can_next: true,
            }
        );

        // 末页及越界页码：左可用右禁
        pdf.pdf_active_page = 4;
        assert_eq!(
            resolve_quicklook_float_nav(pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PdfPage,
                can_prev: true,
                can_next: false,
            }
        );
        pdf.pdf_active_page = 99;
        assert_eq!(
            resolve_quicklook_float_nav(pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PdfPage,
                can_prev: true,
                can_next: false,
            }
        );

        // 加载态 / 云占位 / 原生 COM 模式自动回退切文件
        let mut loading_pdf = pdf;
        loading_pdf.loading = true;
        assert!(!resolve_quicklook_float_nav(loading_pdf).is_page_mode());

        let mut notice_pdf = pdf;
        notice_pdf.safe_notice_only = true;
        assert!(!resolve_quicklook_float_nav(notice_pdf).is_page_mode());
    }

    #[test]
    fn float_nav_handles_multipage_pptx_outline_and_office_pdf_modes() {
        // PPTX 大纲模式（多幻灯片）
        let mut ppt = base_float_nav_input("presentation");
        ppt.presentation_slide_count = 3;
        ppt.presentation_active_slide = 0;
        assert_eq!(
            resolve_quicklook_float_nav(ppt),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PresentationSlide,
                can_prev: false,
                can_next: true,
            }
        );
        ppt.presentation_active_slide = 1;
        assert_eq!(
            resolve_quicklook_float_nav(ppt),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PresentationSlide,
                can_prev: true,
                can_next: true,
            }
        );
        ppt.presentation_active_slide = 2;
        assert_eq!(
            resolve_quicklook_float_nav(ppt),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::PresentationSlide,
                can_prev: true,
                can_next: false,
            }
        );

        // Office 高清原版 PDF 模式（PPTX / 旧版 Office 共用）
        let mut office_pdf = base_float_nav_input("office_legacy");
        office_pdf.office_pdf_stage_active = true;
        office_pdf.office_pdf_page_count = 4;
        office_pdf.office_pdf_active_page = 0;
        assert_eq!(
            resolve_quicklook_float_nav(office_pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::OfficePdfPage,
                can_prev: false,
                can_next: true,
            }
        );
        office_pdf.office_pdf_active_page = 3;
        assert_eq!(
            resolve_quicklook_float_nav(office_pdf),
            QuickLookFloatNavState {
                kind: QuickLookFloatNavKind::OfficePdfPage,
                can_prev: true,
                can_next: false,
            }
        );

        // 切至本机 Office COM 原生视图时回落切文件
        office_pdf.office_native_mode = true;
        assert_eq!(
            resolve_quicklook_float_nav(office_pdf).kind,
            QuickLookFloatNavKind::SiblingFile
        );
    }

    #[test]
    fn float_nav_inset_and_tooltip_format_respect_layout_and_locale() {
        assert_eq!(
            compute_float_prev_inset_px(QuickLookFloatNavKind::PdfPage, 1040.0),
            10.0
        );
        assert_eq!(
            compute_float_prev_inset_px(QuickLookFloatNavKind::PresentationSlide, 1040.0),
            218.0
        );
        assert_eq!(
            compute_float_prev_inset_px(QuickLookFloatNavKind::PresentationSlide, 420.0),
            10.0
        );

        let prev_tip = format_page_nav_tooltip(false);
        let next_tip = format_page_nav_tooltip(true);
        assert!(prev_tip.contains("PageUp"), "prev_tip={prev_tip}");
        assert!(next_tip.contains("PageDown"), "next_tip={next_tip}");
        assert_ne!(prev_tip, next_tip);
    }

    #[test]
    fn has_multiple_local_siblings_distinguishes_single_vs_multi_file_dirs() {
        let base = std::env::temp_dir().join(format!(
            "tools3000_ql_sib_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&base);
        let f1 = base.join("report.pdf");
        let _ = std::fs::write(&f1, b"%PDF-1.4");
        assert!(!has_multiple_local_siblings(&f1.to_string_lossy()));

        let f2 = base.join("slides.pptx");
        let _ = std::fs::write(&f2, b"PK");
        assert!(has_multiple_local_siblings(&f1.to_string_lossy()));
        assert!(same_parent_dir(&f1.to_string_lossy(), &f2.to_string_lossy()));
        assert!(!has_multiple_local_siblings(""));

        let _ = std::fs::remove_dir_all(&base);
    }
}
