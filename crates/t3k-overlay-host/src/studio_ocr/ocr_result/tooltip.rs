//! OCR 结果工作台全局悬停轻浮提示气泡 (`studio_ocr/ocr_result/tooltip.rs`)。
//!
//! 1:1 对齐 `main:src/ocr/OcrResultWindow.cpp:2078-2142` 与 `OcrResultViewMath.h:496-517`：
//! - 覆盖顶栏全部动作胶囊、原生三连控、底栏微晶缩放条、画布上下文条、右工作台次级工具栏、
//!   底栏表格与离线升级引导胶囊以及多行 `status_detail` 引擎状态详情；
//! - 经 DirectWrite 自动测量多行排版并严格钳制在窗口内边界内，绝不溢出裁切。

use t3k_graphics::{FloatingOverlayStyle, GlassPanelStyle, RectF, ThemePalette, draw_glass_panel};
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::OcrZoomBarButton;
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows_numerics::Vector2;

use super::{
    CanvasBarAction, FooterButton, HEADER_HEIGHT_BASE, HeaderAction, OcrResultWindow, SubBarAction,
    canvas_view,
};
use crate::native_win::color_to_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::studio_ocr::glass_tooltip::{draw_glass_tooltip_bubble, measure_glass_tooltip};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

struct TooltipCandidate {
    anchor: FloatRect,
    text: String,
    prefer_above: bool,
    multiline: bool,
}

fn resolve_active_tooltip(win: &OcrResultWindow) -> Option<TooltipCandidate> {
    if win.is_panning_canvas
        || win.is_marquee_selecting
        || win.is_selecting_text
        || win.is_selecting_rows
        || win.is_char_selecting_canvas
        || win.dragging_scrollbar
    {
        return None;
    }
    let i18n = OverlayI18n::global();

    // 1. 引擎状态徽章多行详情气泡
    if win.hover_status_badge
        && !win.is_loading_state
        && !win.status_detail.trim().is_empty()
        && win.cached_status_badge_rect.is_valid()
    {
        return Some(TooltipCandidate {
            anchor: win.cached_status_badge_rect,
            text: win.status_detail.trim().to_string(),
            prefer_above: false,
            multiline: true,
        });
    }

    // 2. 顶栏动作胶囊与原生三连控
    if let Some(act) = win.hover_header_action
        && let Some(item) = win.cached_header_items.iter().find(|i| i.action == act)
    {
        let tip = match act {
            HeaderAction::Minimize => i18n.tr("最小化", "Minimize"),
            HeaderAction::MaximizeRestore => {
                if win.is_window_zoomed_or_maximized() {
                    i18n.tr("还原 (Alt+Enter / F11)", "Restore (Alt+Enter / F11)")
                } else {
                    i18n.tr("最大化 (Alt+Enter / F11)", "Maximize (Alt+Enter / F11)")
                }
            }
            HeaderAction::Close => i18n.tr("关闭 (Esc / Ctrl+W)", "Close (Esc / Ctrl+W)"),
            HeaderAction::PinTop => {
                if win.always_on_top {
                    i18n.tr("取消窗口置顶", "Unpin Window")
                } else {
                    i18n.tr("窗口置顶", "Always on Top")
                }
            }
            HeaderAction::HistoryMenu => i18n.tr("回看最近 20 条识别记录", "Browse recent 20 OCR records"),
            HeaderAction::ViewInPlace => i18n.tr("原位识别画布视图", "In-Place image canvas"),
            HeaderAction::ViewSplit => i18n.tr("左右图文对照编辑视图", "Side-by-side Split view"),
            HeaderAction::ViewText => i18n.tr("纯文本精修视图", "Plain Text editor"),
            HeaderAction::ToggleInPlaceStyle => i18n.tr("切换底图叠加 / 纯净版面还原", "Toggle Overlay / Clean Layout"),
            HeaderAction::MergeLines => i18n.tr("切换智能合并段落 / 保留换行 (Ctrl+M)", "Toggle Merge Lines (Ctrl+M)"),
            HeaderAction::Translate => i18n.tr("原位翻译 / 切换译图 (Tab)", "In-place translate / toggle (Tab)"),
            HeaderAction::Pin => i18n.tr("贴图到桌面常驻参考", "Pin to desktop"),
            HeaderAction::ToggleFindReplace => i18n.tr("查找与正则替换 (Ctrl+F / Ctrl+H)", "Find & Regex Replace (Ctrl+F)"),
            HeaderAction::ToggleTable => i18n.tr("切换二维表格重建预览", "Toggle Table Grid Preview"),
            HeaderAction::CopyAll => i18n.tr("复制选区或全文 (Ctrl+C)", "Copy selection or all (Ctrl+C)"),
            HeaderAction::ExportMd => i18n.tr("导出为 Markdown / TXT / CSV", "Export as Markdown / TXT / CSV"),
            HeaderAction::ExportCsv => i18n.tr("导出表格为 UTF-8 BOM CSV", "Export table as CSV"),
        };
        return Some(TooltipCandidate {
            anchor: item.rect,
            text: tip,
            prefer_above: false,
            multiline: false,
        });
    }

    // 3. 画布 30px 上下文工具条
    if let Some(act) = win.hover_canvas_bar
        && let Some(item) = win.cached_canvas_bar_items.iter().find(|i| i.action == act)
    {
        let tip = match act {
            CanvasBarAction::RoiReOcr => i18n.tr("拖拽框选局部区域高精度重识", "Drag ROI region to re-OCR"),
            CanvasBarAction::VlmOcr => i18n.tr("调用多模态 AI 视觉识图并可撤销回填", "Run AI Vision OCR (undoable)"),
            CanvasBarAction::SpeakTts => i18n.tr("朗读当前选中或全文内容", "Speak selected or full text"),
            CanvasBarAction::LookupSearch => i18n.tr("查询当前选中词句释义", "Look up selected word or phrase"),
            CanvasBarAction::CopyTranslatedImg => i18n.tr("复制译图到剪贴板 (PNG + DIB)", "Copy translated image (PNG + DIB)"),
            CanvasBarAction::SaveTranslatedImg => i18n.tr("另存译图为 PNG / JPEG 图片", "Save translated image as PNG / JPEG"),
        };
        return Some(TooltipCandidate {
            anchor: item.rect,
            text: tip,
            prefer_above: false,
            multiline: false,
        });
    }

    // 4. 底部悬浮微晶缩放条
    if win.hover_zoom_btn != OcrZoomBarButton::None {
        let cp = canvas_view::canvas_pane_rect(win);
        let zbar = canvas_view::zoom_bar_layout_for_pane(win, cp);
        if zbar.visible {
            let (anchor, tip) = match win.hover_zoom_btn {
                OcrZoomBarButton::ZoomOut => (zbar.zoom_out_rect, i18n.tr("缩小 (Ctrl+-)", "Zoom Out (Ctrl+-)")),
                OcrZoomBarButton::Reset => (zbar.reset_rect, i18n.tr("重置缩放 100% (Ctrl+0)", "Reset Zoom 100% (Ctrl+0)")),
                OcrZoomBarButton::ZoomIn => (zbar.zoom_in_rect, i18n.tr("放大 (Ctrl++)", "Zoom In (Ctrl++)")),
                OcrZoomBarButton::Fit => (zbar.fit_rect, i18n.tr("适配窗口", "Fit to Window")),
                OcrZoomBarButton::None => return None,
            };
            return Some(TooltipCandidate {
                anchor: FloatRect::new(anchor.left, zbar.bar_rect.top - 2.0, anchor.right, zbar.bar_rect.bottom),
                text: tip,
                prefer_above: true,
                multiline: false,
            });
        }
    }

    // 5. 右侧工作台次级工具栏与查找替换按钮
    if let Some(act) = win.hover_sub_action
        && let Some(item) = win.cached_sub_items.iter().find(|i| i.action == act)
    {
        let tip = match act {
            SubBarAction::Undo => i18n.tr("撤销上一步 (Ctrl+Z)", "Undo (Ctrl+Z)"),
            SubBarAction::Redo => i18n.tr("重做 (Ctrl+Y / Ctrl+Shift+Z)", "Redo (Ctrl+Y)"),
            SubBarAction::RestoreOriginal => i18n.tr("还原为初始识别原文", "Restore original OCR text"),
            SubBarAction::StripBlanks => i18n.tr("一键去除多余空行", "Remove blank lines"),
            SubBarAction::CollapseSpaces => {
                i18n.tr("智能去除多余空格（保留英文单空格与代码缩进）", "Smart trim extra spaces")
            }
            SubBarAction::ConvertChineseScript => i18n.tr("简体/繁体中文互转", "Convert Simplified / Traditional"),
            SubBarAction::CleanCopy => i18n.tr("净化格式后复制到剪贴板", "Clean whitespace & copy"),
            SubBarAction::ToggleTextTranslation => {
                if win.document.translation_pane.showing_translated {
                    i18n.tr("当前显示译文，点击切回原文", "Showing translation - click for original")
                } else {
                    i18n.tr("就地翻译当前文本（原/译双文档隔离）", "Translate text in place")
                }
            }
            SubBarAction::SpeakTts => i18n.tr("朗读当前选中或全文", "Speak selected or full text"),
            SubBarAction::LookupSearch => i18n.tr("查询当前选中词句释义", "Look up selected word or phrase"),
            SubBarAction::ToggleTable => i18n.tr("切换二维表格预览", "Toggle Table Grid Preview"),
            SubBarAction::CopyTableTsv => i18n.tr("复制表格 (HTML + TSV)", "Copy Table (HTML + TSV)"),
            SubBarAction::CopyTableMd => i18n.tr("复制为 Markdown 表格", "Copy as Markdown Table"),
            SubBarAction::ExportCsv => i18n.tr("导出 UTF-8 BOM CSV 表格", "Export CSV Spreadsheet"),
            SubBarAction::ToggleFindReplace => i18n.tr("查找与正则替换 (Ctrl+F / Ctrl+H)", "Find & Replace (Ctrl+F)"),
            SubBarAction::ToggleRegexMode => i18n.tr("切换正则表达式匹配模式 (支持 $1 捕获替换)", "Toggle Regex Mode ($1 supported)"),
            SubBarAction::FindPrev => i18n.tr("上一个匹配 (Shift+F3)", "Previous Match (Shift+F3)"),
            SubBarAction::FindNext => i18n.tr("下一个匹配 (F3)", "Next Match (F3)"),
            SubBarAction::ReplaceOne => i18n.tr("替换当前匹配项 (Enter)", "Replace Current (Enter)"),
            SubBarAction::ReplaceAll => i18n.tr("替换全部匹配项", "Replace All Matches"),
            SubBarAction::CloseFind => i18n.tr("关闭查找替换栏 (Esc)", "Close Find Bar (Esc)"),
            SubBarAction::CopyBlock(_) => return None,
        };
        return Some(TooltipCandidate {
            anchor: item.rect,
            text: tip,
            prefer_above: false,
            multiline: false,
        });
    }

    // 6. 底栏升级胶囊 / 表格按钮
    match win.hover_footer_btn {
        FooterButton::OfflineGuide if win.cached_footer_guide_rect.is_valid() => {
            return Some(TooltipCandidate {
                anchor: win.cached_footer_guide_rect,
                text: i18n.tr(
                    "一键下载本地高精度离线 OCR 模型 (~30MB)，下完自动重识当前图片",
                    "Download offline HD OCR model (~30MB) and auto re-recognize",
                ),
                prefer_above: true,
                multiline: true,
            });
        }
        FooterButton::OfflineGuideDismiss if win.cached_footer_guide_dismiss_rect.is_valid() => {
            return Some(TooltipCandidate {
                anchor: win.cached_footer_guide_dismiss_rect,
                text: i18n.tr("不再提示离线模型引导", "Dismiss offline OCR suggestion"),
                prefer_above: true,
                multiline: false,
            });
        }
        FooterButton::CopyTableTsv if win.cached_footer_table_tsv_rect.is_valid() => {
            return Some(TooltipCandidate {
                anchor: win.cached_footer_table_tsv_rect,
                text: i18n.tr("复制表格（含 HTML 富表格与 TSV，粘贴 Excel/Word 自动分列）", "Copy Table (CF_HTML + TSV)"),
                prefer_above: true,
                multiline: false,
            });
        }
        FooterButton::CopyTableMd if win.cached_footer_table_md_rect.is_valid() => {
            return Some(TooltipCandidate {
                anchor: win.cached_footer_table_md_rect,
                text: i18n.tr("复制为 GFM Markdown 表格", "Copy as Markdown Table"),
                prefer_above: true,
                multiline: false,
            });
        }
        FooterButton::ExportCsv if win.cached_footer_table_csv_rect.is_valid() => {
            return Some(TooltipCandidate {
                anchor: win.cached_footer_table_csv_rect,
                text: i18n.tr("导出为 Excel 兼容 UTF-8 BOM CSV 文件", "Export UTF-8 BOM CSV file"),
                prefer_above: true,
                multiline: false,
            });
        }
        _ => {}
    }

    None
}

/// 在整个工作台顶层绘制自适应轻浮提示气泡（自动避让窗口四边，兼容深浅主题与高对比度）。
#[allow(clippy::too_many_arguments)]
pub fn draw_active_tooltip_bubble(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    total_w: f32,
    total_h: f32,
    win: &OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let Some(cand) = resolve_active_tooltip(win) else {
        return;
    };
    if cand.text.is_empty() || !cand.anchor.is_valid() {
        return;
    }

    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let floating_style: FloatingOverlayStyle = hub.current_floating_style();
    let material = to_graphics_material(snap.surface_material);
    let transparency_enabled = snap.capabilities.transparency_enabled;

    let bounds_left = 10.0 * s;
    let bounds_top = 6.0 * s;
    let gap = 5.0 * s;

    if !cand.multiline {
        // 单行悬停提示：统一走微晶玻璃气泡 + 快捷键键帽胶囊分离 + 真实 DirectWrite 度量
        let metrics = measure_glass_tooltip(gfx, &cand.text, s, false);
        let max_bubble_w = (total_w - 28.0 * s).clamp(120.0 * s, 320.0 * s);
        let bw = metrics.total_w.clamp(48.0 * s, max_bubble_w);
        let bh = metrics.total_h.clamp(24.0 * s, 44.0 * s);

        let bounds_right = (total_w - 10.0 * s).max(bounds_left + bw);
        let bounds_bottom = (total_h - 6.0 * s).max(bounds_top + bh);

        let anchor_cx = (cand.anchor.left + cand.anchor.right) * 0.5;
        let left = (anchor_cx - bw * 0.5).clamp(bounds_left, (bounds_right - bw).max(bounds_left));
        let mut top = if cand.prefer_above {
            cand.anchor.top - bh - gap
        } else {
            cand.anchor.bottom + gap
        };
        if top < bounds_top {
            top = (cand.anchor.bottom + gap).min(bounds_bottom - bh);
        } else if top + bh > bounds_bottom {
            top = (cand.anchor.top - bh - gap).max(bounds_top);
        }
        top = top.clamp(bounds_top, (bounds_bottom - bh).max(bounds_top));

        let tip_rc = RectF::new(left, top, left + bw, top + bh);
        draw_glass_tooltip_bubble(
            gfx,
            rt,
            tip_rc,
            &cand.text,
            s,
            pal,
            floating_style,
            material,
            transparency_enabled,
            None,
            false,
        );
        return;
    }

    // 多行详情气泡（引擎状态详情 / 离线升级引导）：微晶玻璃面板 + DirectWrite 多行排版
    let i18n = OverlayI18n::global();
    let pad_x = 9.0 * s;
    let pad_y = 6.0 * s;
    let font_px = (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX);
    let max_bubble_w = (total_w - 28.0 * s).clamp(140.0 * s, 380.0 * s);
    let max_text_w = (max_bubble_w - pad_x * 2.0).max(48.0 * s);
    let max_text_h = 96.0 * s;

    let Ok(fmt) = gfx.create_text_format_styled_raw(
        i18n.preferred_font_family(),
        i18n.dwrite_locale(),
        font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Near,
        i18n.is_rtl(),
        true,
        false,
    ) else {
        return;
    };
    let wide: Vec<u16> = cand.text.encode_utf16().collect();
    let Ok(layout) = (unsafe {
        gfx.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_text_w, max_text_h)
    }) else {
        return;
    };
    let mut tm = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut tm) }.is_err() {
        return;
    }

    let bw = (tm.widthIncludingTrailingWhitespace.ceil() + pad_x * 2.0 + 2.0 * s)
        .clamp(48.0 * s, max_bubble_w);
    let bh = (tm.height.ceil() + pad_y * 2.0).clamp(24.0 * s, max_text_h + pad_y * 2.0);

    let bounds_right = (total_w - 10.0 * s).max(bounds_left + bw);
    let bounds_bottom = (total_h - 6.0 * s).max(bounds_top + bh);

    let anchor_cx = (cand.anchor.left + cand.anchor.right) * 0.5;
    let left = (anchor_cx - bw * 0.5).clamp(bounds_left, (bounds_right - bw).max(bounds_left));

    let mut top = if cand.prefer_above {
        cand.anchor.top - bh - gap
    } else if win.hover_status_badge {
        HEADER_HEIGHT_BASE * s + 4.0 * s
    } else {
        cand.anchor.bottom + gap
    };
    if top < bounds_top {
        top = (cand.anchor.bottom + gap).min(bounds_bottom - bh);
    } else if top + bh > bounds_bottom {
        top = (cand.anchor.top - bh - gap).max(bounds_top);
    }
    top = top.clamp(bounds_top, (bounds_bottom - bh).max(bounds_top));

    let gp_style = GlassPanelStyle {
        overlay_style: floating_style,
        material,
        is_dark: pal.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
    };
    draw_glass_panel(
        rt,
        RectF::new(left, top, left + bw, top + bh),
        7.5 * s,
        &gp_style,
        pal,
        None,
        transparency_enabled,
    );
    unsafe {
        brush.SetColor(&color_to_d2d(pal.primary_text));
        rt.DrawTextLayout(
            Vector2 {
                x: left + pad_x,
                y: top + pad_y,
            },
            &layout,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}
