//! 演播室导出弹窗、非破坏性交付结果卡片、未保存关闭确认与 P4 导出调度。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use t3k_capture_record::{
    StudioExportFormat, StudioExportJobPayload, StudioExportQuality, StudioExportResolution,
    estimate_export_size_bytes, resolve_export_dimensions, safe_clamp_f32,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, ID2D1SolidColorBrush};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{load_sandbox_config, resolve_recording_save_dir};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

use super::drawers::draw_text_field_box_with_sel;
use super::render::{
    StudioIcon, StudioUiPalette, draw_studio_icon, draw_studio_text, fill_pill, fill_stroke_pill,
    rect_xywh,
};
use super::timeline::{compute_cut_segments_from_clips, hit_rect};
use super::{
    HoverPart, InlineEditTarget, ShellPickTarget, StudioPreviewSnapshot, StudioPreviewWindow,
    WM_STUDIO_WORKER_EVENT, WorkerWakeEvent,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModalAction {
    CloseExportModal,
    EditFilename,
    BrowseSaveDir,
    SelectFormat(StudioExportFormat),
    SelectResolution(StudioExportResolution),
    SelectFps(u32),
    SelectQuality(StudioExportQuality),
    ToggleGifProgressBar,
    ToggleGifNoLoop,
    ToggleSavePrefs,
    ToggleAutoClose,
    StartExport,
    DeliveryCopyFile,
    DeliveryOpenFile,
    DeliveryShowInFolder,
    DeliveryExportAnother,
    DeliveryDoneClose,
    CloseConfirmCancel,
    CloseConfirmDiscard,
    CloseConfirmSaveExit,
    CloseConfirmToggleSkip,
}

#[derive(Debug, Clone)]
pub(crate) struct ModalControlHit {
    pub rect: D2D_RECT_F,
    pub action: ModalAction,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModalHitLayout {
    pub modal_rect: D2D_RECT_F,
    pub controls: Vec<ModalControlHit>,
}

pub(crate) fn compute_modal_layout(
    total_w: f32,
    total_h: f32,
    snap: &StudioPreviewSnapshot,
) -> ModalHitLayout {
    let mut lo = ModalHitLayout::default();
    if snap.close_confirm_open {
        let mw = 420.0f32.min(total_w - 40.0);
        let mh = 216.0;
        let mx = (total_w - mw) * 0.5;
        let my = (total_h - mh) * 0.5;
        lo.modal_rect = rect_xywh(mx, my, mw, mh);

        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 22.0, my + 108.0, mw - 44.0, 30.0),
            action: ModalAction::CloseConfirmToggleSkip,
            enabled: true,
        });
        let bw = (mw - 60.0) / 3.0;
        let by = my + mh - 52.0;
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 20.0, by, bw, 34.0),
            action: ModalAction::CloseConfirmCancel,
            enabled: true,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 30.0 + bw, by, bw, 34.0),
            action: ModalAction::CloseConfirmDiscard,
            enabled: true,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 40.0 + bw * 2.0, by, bw, 34.0),
            action: ModalAction::CloseConfirmSaveExit,
            enabled: true,
        });
        return lo;
    }

    if !snap.export_modal_open {
        return lo;
    }

    if snap.export_completed_card {
        let mw = 476.0f32.min(total_w - 40.0);
        let mh = 290.0;
        let mx = (total_w - mw) * 0.5;
        let my = (total_h - mh) * 0.5;
        lo.modal_rect = rect_xywh(mx, my, mw, mh);
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + mw - 40.0, my + 12.0, 28.0, 28.0),
            action: ModalAction::CloseExportModal,
            enabled: true,
        });
        let bw3 = (mw - 56.0) / 3.0;
        let r1y = my + 150.0;
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 20.0, r1y, bw3, 34.0),
            action: ModalAction::DeliveryCopyFile,
            enabled: true,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 28.0 + bw3, r1y, bw3, 34.0),
            action: ModalAction::DeliveryOpenFile,
            enabled: true,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 36.0 + bw3 * 2.0, r1y, bw3, 34.0),
            action: ModalAction::DeliveryShowInFolder,
            enabled: true,
        });
        let bw2 = (mw - 52.0) / 2.0;
        let r2y = my + mh - 54.0;
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 20.0, r2y, bw2, 36.0),
            action: ModalAction::DeliveryExportAnother,
            enabled: true,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(mx + 32.0 + bw2, r2y, bw2, 36.0),
            action: ModalAction::DeliveryDoneClose,
            enabled: true,
        });
        return lo;
    }

    let mw = 500.0f32.min(total_w - 40.0);
    let mh = 516.0f32.min(total_h - 40.0);
    let mx = (total_w - mw) * 0.5;
    let my = (total_h - mh) * 0.5;
    lo.modal_rect = rect_xywh(mx, my, mw, mh);

    lo.controls.push(ModalControlHit {
        rect: rect_xywh(mx + mw - 40.0, my + 12.0, 28.0, 28.0),
        action: ModalAction::CloseExportModal,
        enabled: true,
    });

    let lx = mx + 22.0;
    let cw = mw - 44.0;
    let mut y = my + 56.0;

    lo.controls.push(ModalControlHit {
        rect: rect_xywh(lx + 92.0, y, cw - 92.0, 30.0),
        action: ModalAction::EditFilename,
        enabled: !snap.export_active,
    });
    y += 38.0;

    lo.controls.push(ModalControlHit {
        rect: rect_xywh(mx + mw - 22.0 - 82.0, y, 82.0, 30.0),
        action: ModalAction::BrowseSaveDir,
        enabled: !snap.export_active,
    });
    y += 40.0;

    // 全部 6 种正式版格式（恢复 WebM VP9 + 补齐微信聊天动图 GIF_WeChat），2 行 x 3 列排布
    let formats = [
        StudioExportFormat::Mp4H264,
        StudioExportFormat::Mp4Hevc,
        StudioExportFormat::WebmVp9,
        StudioExportFormat::GifWeChat,
        StudioExportFormat::GifHd,
        StudioExportFormat::WebpAnimated,
    ];
    let fw = (cw - 8.0) / 3.0;
    for (i, fmt) in formats.iter().enumerate() {
        let row = (i / 3) as f32;
        let col = (i % 3) as f32;
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(lx + col * (fw + 4.0), y + 20.0 + row * 32.0, fw, 28.0),
            action: ModalAction::SelectFormat(*fmt),
            enabled: !snap.export_active,
        });
    }
    y += 88.0;

    let resolutions = [
        StudioExportResolution::Original,
        StudioExportResolution::Res720p,
        StudioExportResolution::Res1080p,
        StudioExportResolution::Res1440p,
        StudioExportResolution::Res2160p,
    ];
    let rw = (cw - 16.0) / 5.0;
    for (i, res) in resolutions.iter().enumerate() {
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(lx + i as f32 * (rw + 4.0), y + 20.0, rw, 28.0),
            action: ModalAction::SelectResolution(*res),
            enabled: !snap.export_active,
        });
    }
    y += 56.0;

    let fps_opts = [24u32, 30, 60];
    let fbw = ((cw * 0.45) - 8.0) / 3.0;
    for (i, fps) in fps_opts.iter().enumerate() {
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(lx + i as f32 * (fbw + 4.0), y + 20.0, fbw, 28.0),
            action: ModalAction::SelectFps(*fps),
            enabled: !snap.export_active,
        });
    }
    let quals = [
        StudioExportQuality::Compact,
        StudioExportQuality::Recommended,
        StudioExportQuality::High,
    ];
    let qx = lx + cw * 0.49;
    let qbw = ((cw * 0.51) - 8.0) / 3.0;
    for (i, q) in quals.iter().enumerate() {
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(qx + i as f32 * (qbw + 4.0), y + 20.0, qbw, 28.0),
            action: ModalAction::SelectQuality(*q),
            enabled: !snap.export_active,
        });
    }
    y += 56.0;

    let half_w = (cw - 10.0) * 0.5;
    if matches!(
        snap.export_opts.format,
        StudioExportFormat::GifWeChat
            | StudioExportFormat::GifHd
            | StudioExportFormat::WebpAnimated
    ) {
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(lx, y, half_w, 28.0),
            action: ModalAction::ToggleGifProgressBar,
            enabled: !snap.export_active,
        });
        lo.controls.push(ModalControlHit {
            rect: rect_xywh(lx + half_w + 10.0, y, half_w, 28.0),
            action: ModalAction::ToggleGifNoLoop,
            enabled: !snap.export_active,
        });
        y += 34.0;
    }

    lo.controls.push(ModalControlHit {
        rect: rect_xywh(lx, y, half_w, 28.0),
        action: ModalAction::ToggleSavePrefs,
        enabled: true,
    });
    lo.controls.push(ModalControlHit {
        rect: rect_xywh(lx + half_w + 10.0, y, half_w, 28.0),
        action: ModalAction::ToggleAutoClose,
        enabled: true,
    });

    let by = my + mh - 50.0;
    lo.controls.push(ModalControlHit {
        rect: rect_xywh(lx, by, 108.0, 36.0),
        action: ModalAction::CloseExportModal,
        enabled: true,
    });
    lo.controls.push(ModalControlHit {
        rect: rect_xywh(mx + mw - 22.0 - 196.0, by, 196.0, 36.0),
        action: ModalAction::StartExport,
        enabled: !snap.export_active,
    });

    lo
}

pub(crate) fn hit_test_modal(lo: &ModalHitLayout, x: f32, y: f32) -> Option<HoverPart> {
    if lo.modal_rect.right <= lo.modal_rect.left {
        return None;
    }
    for (idx, ctrl) in lo.controls.iter().enumerate() {
        if hit_rect(ctrl.rect, x, y) {
            return Some(HoverPart::ModalControl(idx));
        }
    }
    if hit_rect(lo.modal_rect, x, y) {
        return Some(HoverPart::ModalBackdrop);
    }
    None
}

// ── 弹窗 D2D 渲染 ─────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_modals(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    lo: &ModalHitLayout,
    total_w: f32,
    total_h: f32,
    hovered: &HoverPart,
    inline_target: InlineEditTarget,
    inline_buf: &str,
    inline_sel: Option<(usize, usize)>,
) {
    if lo.modal_rect.right <= lo.modal_rect.left {
        return;
    }
    let i18n = OverlayI18n::global();

    fill_pill(rt, brush, rect_xywh(0.0, 0.0, total_w, total_h), 0.0, pal.scrim);
    fill_stroke_pill(rt, brush, lo.modal_rect, 14.0, pal.card_bg, pal.border, 1.2);

    let mx = lo.modal_rect.left;
    let my = lo.modal_rect.top;
    let mw = lo.modal_rect.right - lo.modal_rect.left;

    if snap.close_confirm_open {
        draw_studio_text(
            gfx,
            rt,
            &i18n.tr("放弃未保存的编辑？", "Discard Unsaved Studio Edits?"),
            rect_xywh(mx + 22.0, my + 20.0, mw - 44.0, 28.0),
            16.0,
            pal.text_primary,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::Bold,
            false,
        );
        draw_studio_text(
            gfx,
            rt,
            &i18n.tr(
                "当前时间轴包含未导出的剪辑与运镜参数。退出将清理本次未导出草稿。",
                "Your timeline contains unexported edits. Closing now discards unsaved studio adjustments.",
            ),
            rect_xywh(mx + 22.0, my + 54.0, mw - 44.0, 44.0),
            12.5,
            pal.text_secondary,
            TextAlign::Leading,
            TextParaAlign::Near,
            TextWeight::Medium,
            false,
        );
        for (idx, ctrl) in lo.controls.iter().enumerate() {
            let is_hov = *hovered == HoverPart::ModalControl(idx);
            match ctrl.action {
                ModalAction::CloseConfirmToggleSkip => {
                    draw_checkbox_pill(
                        gfx,
                        rt,
                        brush,
                        pal,
                        ctrl.rect,
                        &i18n.tr("下次录屏后跳过 Studio 直接保存", "Skip Studio next time"),
                        snap.skip_studio_next_time,
                        is_hov,
                    );
                }
                ModalAction::CloseConfirmCancel => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("取消", "Cancel"), false, true, is_hov);
                }
                ModalAction::CloseConfirmDiscard => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("不保存退出", "Discard & Exit"), false, true, is_hov);
                }
                ModalAction::CloseConfirmSaveExit => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("去导出", "Export Now"), true, true, is_hov);
                }
                _ => {}
            }
        }
        return;
    }

    if snap.export_completed_card {
        draw_studio_icon(
            gfx,
            rt,
            brush,
            StudioIcon::Check,
            rect_xywh(mx + 22.0, my + 18.0, 28.0, 28.0),
            20.0,
            pal.ok,
        );
        draw_studio_text(
            gfx,
            rt,
            &i18n.tr("导出已完成", "Export Completed"),
            rect_xywh(mx + 56.0, my + 18.0, mw - 104.0, 28.0),
            16.0,
            pal.text_primary,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::Bold,
            false,
        );
        let file_name = Path::new(&snap.export_result_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&snap.export_result_path);
        draw_studio_text(
            gfx,
            rt,
            file_name,
            rect_xywh(mx + 22.0, my + 60.0, mw - 44.0, 24.0),
            13.5,
            pal.text_primary,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            false,
        );
        let size_kb = (snap.export_result_bytes as f64) / 1024.0;
        let size_str = if size_kb >= 1024.0 {
            format!("{:.2} MB", size_kb / 1024.0)
        } else {
            format!("{:.0} KB", size_kb.max(1.0))
        };
        let (out_w, out_h) = resolve_export_dimensions(
            snap.source_width,
            snap.source_height,
            &snap.export_opts,
            snap.render_config.aspect_ratio,
        );
        let spec = format!(
            "{}  |  {}x{}  |  {} FPS  |  {}",
            format_label(snap.export_opts.format),
            out_w,
            out_h,
            snap.export_opts.fps,
            size_str
        );
        fill_pill(rt, brush, rect_xywh(mx + 22.0, my + 92.0, mw - 44.0, 32.0), 8.0, pal.track_bg);
        draw_studio_text(
            gfx,
            rt,
            &spec,
            rect_xywh(mx + 30.0, my + 92.0, mw - 60.0, 32.0),
            12.0,
            pal.text_secondary,
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::Medium,
            true,
        );

        for (idx, ctrl) in lo.controls.iter().enumerate() {
            let is_hov = *hovered == HoverPart::ModalControl(idx);
            match ctrl.action {
                ModalAction::CloseExportModal => {
                    fill_pill(rt, brush, ctrl.rect, 6.0, if is_hov { pal.hover_bg } else { pal.control_bg });
                    draw_studio_icon(gfx, rt, brush, StudioIcon::Close, ctrl.rect, 13.0, pal.text_primary);
                }
                ModalAction::DeliveryCopyFile => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("复制文件", "Copy File"), false, true, is_hov);
                }
                ModalAction::DeliveryOpenFile => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("打开文件", "Open File"), false, true, is_hov);
                }
                ModalAction::DeliveryShowInFolder => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("定位文件夹", "Show in Folder"), false, true, is_hov);
                }
                ModalAction::DeliveryExportAnother => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("再导一份", "Export Another Format"), false, true, is_hov);
                }
                ModalAction::DeliveryDoneClose => {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("完成并关闭 (Enter)", "Done & Close (Enter)"), true, true, is_hov);
                }
                _ => {}
            }
        }
        return;
    }

    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("导出高清视频 / 动图", "Export Studio Media"),
        rect_xywh(mx + 22.0, my + 14.0, mw - 72.0, 28.0),
        16.0,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    let lx = mx + 22.0;
    let cw = mw - 44.0;
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("文件名", "Name"),
        rect_xywh(lx, my + 58.0, 88.0, 30.0),
        12.5,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("保存至", "Save To"),
        rect_xywh(lx, my + 98.0, 88.0, 30.0),
        12.5,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    let save_dir_disp = if snap.export_dir.is_empty() {
        i18n.tr("默认录屏目录", "Default Recordings Folder")
    } else {
        snap.export_dir.clone()
    };
    fill_pill(rt, brush, rect_xywh(lx + 92.0, my + 98.0, cw - 180.0, 30.0), 6.0, pal.track_bg);
    draw_studio_text(
        gfx,
        rt,
        &save_dir_disp,
        rect_xywh(lx + 100.0, my + 98.0, cw - 196.0, 30.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );

    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("导出格式（全 6 种格式支持）", "Export Format (All 6 Formats)"),
        rect_xywh(lx, my + 134.0, cw, 18.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("输出分辨率", "Resolution"),
        rect_xywh(lx, my + 222.0, cw, 18.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("帧率", "Frame Rate"),
        rect_xywh(lx, my + 278.0, cw * 0.45, 18.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("编码画质", "Quality"),
        rect_xywh(lx + cw * 0.49, my + 278.0, cw * 0.51, 18.0),
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_hov = *hovered == HoverPart::ModalControl(idx) && ctrl.enabled;
        match ctrl.action {
            ModalAction::CloseExportModal => {
                if hit_rect(rect_xywh(mx + mw - 50.0, my, 50.0, 50.0), ctrl.rect.left + 2.0, ctrl.rect.top + 2.0) {
                    fill_pill(rt, brush, ctrl.rect, 6.0, if is_hov { pal.hover_bg } else { pal.control_bg });
                    draw_studio_icon(gfx, rt, brush, StudioIcon::Close, ctrl.rect, 13.0, pal.text_primary);
                } else {
                    draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("取消", "Cancel"), false, true, is_hov);
                }
            }
            ModalAction::EditFilename => {
                let editing = inline_target == InlineEditTarget::ExportFilename;
                let txt = if editing {
                    format!("{inline_buf}|")
                } else {
                    snap.export_name.clone()
                };
                draw_text_field_box_with_sel(
                    gfx,
                    rt,
                    brush,
                    pal,
                    ctrl.rect,
                    &txt,
                    editing,
                    is_hov,
                    if editing { inline_sel } else { None },
                );
            }
            ModalAction::BrowseSaveDir => {
                draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("浏览...", "Browse"), false, ctrl.enabled, is_hov);
            }
            ModalAction::SelectFormat(fmt) => {
                let sel = snap.export_opts.format == fmt;
                let bg = if sel {
                    pal.accent_soft
                } else if is_hov {
                    pal.hover_bg
                } else {
                    pal.control_bg
                };
                let bd = if sel { pal.accent } else { pal.border };
                fill_stroke_pill(rt, brush, ctrl.rect, 6.0, bg, bd, if sel { 1.4 } else { 1.0 });
                let lbl = format_label(fmt);
                draw_studio_text(
                    gfx,
                    rt,
                    &lbl,
                    ctrl.rect,
                    11.8,
                    if sel {
                        pal.accent_text
                    } else {
                        pal.text_primary
                    },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    if sel { TextWeight::Bold } else { TextWeight::Medium },
                    false,
                );
            }
            ModalAction::SelectResolution(res) => {
                let sel = snap.export_opts.resolution == res;
                let lbl = match res {
                    StudioExportResolution::Original => i18n.tr("自动", "Auto"),
                    StudioExportResolution::Res480p => "480p".to_string(),
                    StudioExportResolution::Res640p => "640p".to_string(),
                    StudioExportResolution::Res720p => "720p".to_string(),
                    StudioExportResolution::Res1080p => "1080p".to_string(),
                    StudioExportResolution::Res1440p => "2K".to_string(),
                    StudioExportResolution::Res2160p => "4K".to_string(),
                };
                draw_modal_chip(gfx, rt, brush, pal, ctrl.rect, &lbl, sel, is_hov);
            }
            ModalAction::SelectFps(fps) => {
                draw_modal_chip(gfx, rt, brush, pal, ctrl.rect, &format!("{fps}"), snap.export_opts.fps == fps, is_hov);
            }
            ModalAction::SelectQuality(q) => {
                let lbl = match q {
                    StudioExportQuality::Compact => i18n.tr("轻量", "Compact"),
                    StudioExportQuality::Recommended => i18n.tr("推荐", "Rec"),
                    StudioExportQuality::High => i18n.tr("高画质", "High"),
                };
                draw_modal_chip(gfx, rt, brush, pal, ctrl.rect, &lbl, snap.export_opts.quality == q, is_hov);
            }
            ModalAction::ToggleGifProgressBar => {
                draw_checkbox_pill(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("底部进度条", "Progress Bar"), snap.export_opts.gif_show_progress_bar, is_hov);
            }
            ModalAction::ToggleGifNoLoop => {
                draw_checkbox_pill(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("禁用循环播放", "No Loop"), snap.export_opts.gif_loop_count == 1, is_hov);
            }
            ModalAction::ToggleSavePrefs => {
                draw_checkbox_pill(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("记住导出参数", "Save Prefs"), snap.export_save_prefs, is_hov);
            }
            ModalAction::ToggleAutoClose => {
                draw_checkbox_pill(gfx, rt, brush, pal, ctrl.rect, &i18n.tr("完成后自动关闭", "Auto-Close"), snap.export_auto_close, is_hov);
            }
            ModalAction::StartExport => {
                let lbl = if snap.export_active {
                    format!(
                        "{} {:.0}%",
                        i18n.tr("导出中", "Exporting"),
                        safe_clamp_f32(snap.export_percent, 0.0, 100.0)
                    )
                } else {
                    i18n.tr("开始导出 (Enter)", "Start Export (Enter)")
                };
                draw_modal_btn(gfx, rt, brush, pal, ctrl.rect, &lbl, true, ctrl.enabled, is_hov);
            }
            _ => {}
        }
    }

    let bar_y = lo.modal_rect.bottom - 94.0;
    if snap.export_active {
        let pct = safe_clamp_f32(snap.export_percent / 100.0, 0.0, 1.0);
        fill_pill(rt, brush, rect_xywh(lx, bar_y, cw, 6.0), 3.0, pal.track_bg);
        fill_pill(rt, brush, rect_xywh(lx, bar_y, (cw * pct).max(8.0), 6.0), 3.0, pal.accent);
        draw_studio_text(
            gfx,
            rt,
            &snap.export_stage_text,
            rect_xywh(lx, bar_y + 10.0, cw, 20.0),
            12.0,
            pal.text_secondary,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::Medium,
            false,
        );
    } else if !snap.export_toast_text.is_empty() {
        draw_studio_text(
            gfx,
            rt,
            &snap.export_toast_text,
            rect_xywh(lx, bar_y + 4.0, cw, 24.0),
            12.0,
            pal.coral,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            false,
        );
    } else {
        let (out_w, out_h) = resolve_export_dimensions(
            snap.source_width.max(16),
            snap.source_height.max(16),
            &snap.export_opts,
            snap.render_config.aspect_ratio,
        );
        let est_bytes = estimate_export_size_bytes(
            out_w,
            out_h,
            snap.duration_sec.max(0.1),
            &snap.export_opts,
        );
        let est_txt = if est_bytes >= 1024 * 1024 {
            format!(
                "{}: ~{:.2} MB ({}x{}, {} FPS)",
                i18n.tr("预估体积", "Est. Size"),
                (est_bytes as f64) / (1024.0 * 1024.0),
                out_w,
                out_h,
                snap.export_opts.fps
            )
        } else {
            format!(
                "{}: ~{:.0} KB ({}x{}, {} FPS)",
                i18n.tr("预估体积", "Est. Size"),
                ((est_bytes as f64) / 1024.0).max(1.0),
                out_w,
                out_h,
                snap.export_opts.fps
            )
        };
        draw_studio_text(
            gfx,
            rt,
            &est_txt,
            rect_xywh(lx, bar_y + 4.0, cw, 24.0),
            12.0,
            pal.text_muted,
            TextAlign::Leading,
            TextParaAlign::Center,
            TextWeight::Medium,
            true,
        );
    }
}

fn format_label(fmt: StudioExportFormat) -> String {
    let i18n = OverlayI18n::global();
    match fmt {
        StudioExportFormat::Mp4H264 => "MP4 H264".to_string(),
        StudioExportFormat::Mp4Hevc => "MP4 H265".to_string(),
        StudioExportFormat::WebmVp9 => "WebM VP9".to_string(),
        StudioExportFormat::GifWeChat => i18n.tr("微信 GIF", "GIF WeChat"),
        StudioExportFormat::GifHd => i18n.tr("高清 GIF", "GIF HD"),
        StudioExportFormat::WebpAnimated => "WebP".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_modal_chip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    lbl: &str,
    sel: bool,
    hov: bool,
) {
    let bg = if sel {
        pal.accent_soft
    } else if hov {
        pal.hover_bg
    } else {
        pal.control_bg
    };
    let bd = if sel { pal.accent } else { pal.border };
    fill_stroke_pill(rt, brush, r, 6.0, bg, bd, if sel { 1.3 } else { 1.0 });
    draw_studio_text(
        gfx,
        rt,
        lbl,
        r,
        12.0,
        if sel { pal.accent_text } else { pal.text_primary },
        TextAlign::Center,
        TextParaAlign::Center,
        if sel { TextWeight::Bold } else { TextWeight::Medium },
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_modal_btn(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    lbl: &str,
    primary: bool,
    enabled: bool,
    hov: bool,
) {
    let bg = if !enabled {
        pal.track_bg
    } else if primary {
        if hov { pal.accent_hover } else { pal.accent }
    } else if hov {
        pal.hover_bg
    } else {
        pal.control_bg
    };
    let bd = if primary && enabled { pal.accent } else { pal.border };
    fill_stroke_pill(rt, brush, r, 8.0, bg, bd, 1.0);
    let fg = if !enabled {
        pal.text_muted
    } else if primary {
        pal.on_accent
    } else {
        pal.text_primary
    };
    draw_studio_text(
        gfx,
        rt,
        lbl,
        r,
        12.5,
        fg,
        TextAlign::Center,
        TextParaAlign::Center,
        if primary { TextWeight::Bold } else { TextWeight::SemiBold },
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_checkbox_pill(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    lbl: &str,
    checked: bool,
    hov: bool,
) {
    fill_stroke_pill(
        rt,
        brush,
        r,
        6.0,
        if hov { pal.hover_bg } else { pal.control_bg },
        pal.border,
        1.0,
    );
    let box_r = rect_xywh(r.left + 8.0, (r.top + r.bottom - 14.0) * 0.5, 14.0, 14.0);
    fill_stroke_pill(
        rt,
        brush,
        box_r,
        4.0,
        if checked { pal.accent } else { pal.track_bg },
        if checked { pal.accent } else { pal.border },
        1.0,
    );
    draw_studio_text(
        gfx,
        rt,
        lbl,
        rect_xywh(r.left + 28.0, r.top, (r.right - r.left - 34.0).max(16.0), r.bottom - r.top),
        12.0,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );
}

// ── 导出调度、文件对话框委托与交付动作 ─────────────────────────────────────────

impl StudioPreviewWindow {
    pub(crate) fn resolve_effective_export_dir(&self) -> PathBuf {
        if !self.export_dir.trim().is_empty() {
            return PathBuf::from(self.export_dir.trim());
        }
        let cfg = load_sandbox_config();
        if let Some(dir) = cfg
            .get("recording")
            .and_then(|r| r.get("studioExport"))
            .and_then(|se| se.get("directory"))
            .and_then(|v| v.as_str())
            && !dir.trim().is_empty()
        {
            return PathBuf::from(dir.trim());
        }
        let rec_dir = resolve_recording_save_dir();
        if !rec_dir.as_os_str().is_empty() {
            return rec_dir;
        }
        Path::new(&self.raw_video_path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub(crate) fn resolved_export_output_path(&self) -> String {
        let dir = self.resolve_effective_export_dir();
        let mut base = self.export_name.trim().to_string();
        if base.is_empty() {
            base = default_export_stem(&self.raw_video_path);
        }
        let ext = self.export_opts.format.extension();
        if !base.to_ascii_lowercase().ends_with(ext) {
            base.push_str(ext);
        }
        dir.join(base).display().to_string()
    }

    pub(crate) fn build_export_payload(&self, output_path: &str) -> StudioExportJobPayload {
        let opts = self.export_opts;
        let mut timeline = self.timeline.clone();
        let dur_ms = timeline
            .duration_ms
            .max((self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64);
        timeline.duration_ms = dur_ms;
        timeline.source_width = self.source_width.max(16);
        timeline.source_height = self.source_height.max(16);
        if timeline.fps == 0 {
            timeline.fps = 30;
        }
        timeline.cut_segments = compute_cut_segments_from_clips(&self.video_clips, dur_ms);
        let mut cfg = self.render_config.clone();
        cfg.audio_volume = self.audio_gain.clamp(0.0, 2.0);
        cfg.mic_volume = self.mic_gain.clamp(0.0, 2.0);
        cfg.audio_muted = self.preview_muted;
        StudioExportJobPayload {
            raw_input_path_utf8: self.raw_video_path.clone(),
            final_output_path_utf8: output_path.to_string(),
            trace_id: format!("studio_exp_{}", now_millis()),
            timeline,
            config: cfg,
            export_opts: opts,
        }
    }

    pub(crate) fn start_async_export(&mut self) -> u64 {
        let i18n = OverlayI18n::global();
        super::persistence::persist_studio_export_prefs(self);
        let out_path = self.resolved_export_output_path();
        if let Some(parent) = Path::new(&out_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        self.export_completed_card = false;
        self.export_result_path = out_path.clone();
        self.export_result_bytes = 0;
        self.export_toast_text.clear();
        self.export_active = true;
        self.export_progress = t3k_capture_record::ExportProgressState::Running;
        self.export_percent = 0.0;
        self.export_stage_text = i18n.tr("正在派发渲染导出...", "Dispatching studio export...");

        let payload = self.build_export_payload(&out_path);
        let params = serde_json::to_value(&payload).unwrap_or_else(|_| json!({}));
        let generation = self.generation_token.load(Ordering::Acquire);
        let token = std::sync::Arc::clone(&self.generation_token);
        let events = std::sync::Arc::clone(&self.pending_worker_events);
        let hwnd_raw = self.hwnd_raw;

        OverlayIpcClient::global().delegate_to_worker("studio-export", "export", params, move |resp| {
            if token.load(Ordering::Acquire) != generation {
                return;
            }
            let ok = resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
                || resp.get("success").and_then(|v| v.as_bool()).unwrap_or(false);
            let final_path = resp
                .get("outputPath")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&out_path)
                .to_string();
            let bytes = resp
                .get("fileBytes")
                .and_then(|v| v.as_u64())
                .unwrap_or_else(|| std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0));
            let err = resp
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let canceled = resp
                .get("canceled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || resp
                    .get("cancelled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                || (!ok
                    && matches!(
                        err.trim().to_ascii_lowercase().as_str(),
                        "canceled" | "cancelled"
                    ));
            {
                let mut q = events.lock().unwrap_or_else(|e| e.into_inner());
                q.push(WorkerWakeEvent::ExportFinished {
                    generation,
                    success: ok,
                    canceled,
                    output_path: final_path,
                    file_bytes: bytes,
                    error: err,
                });
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_STUDIO_WORKER_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        })
    }

    /// 导出进行中时异步通知 P1 置位 `NamedCancelEvent`（不阻塞 UI 线程）。
    pub(crate) fn cancel_active_export_async(&self) {
        if !self.export_active {
            return;
        }
        let ipc = OverlayIpcClient::global();
        if !ipc.has_pipe_session() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("studio-export-cancel".to_string())
            .spawn(move || {
                let _ = OverlayIpcClient::global().call_host_rpc_sync(
                    "host",
                    "overlay.cancelStudioExport",
                    json!({}),
                    3000,
                );
            });
    }

    pub(crate) fn request_shell_dialog_async(&self, target: ShellPickTarget) {
        let i18n = OverlayI18n::global();
        let generation = self.generation_token.load(Ordering::Acquire);
        let token = std::sync::Arc::clone(&self.generation_token);
        let events = std::sync::Arc::clone(&self.pending_worker_events);
        let hwnd_raw = self.hwnd_raw;

        let temp_out = std::env::temp_dir()
            .join(format!("t3k_studio_dlg_{}_{}.json", generation, now_millis()))
            .display()
            .to_string();

        let (action, params) = match target {
            ShellPickTarget::ExportFolder => (
                "pickFolder",
                json!({
                    "mode": "pick_folder",
                    "outputPath": temp_out,
                    "ownerHwnd": hwnd_raw as u64,
                    "title": i18n.tr("选择导出保存目录", "Select Export Folder"),
                    "initialDirectory": self.resolve_effective_export_dir().display().to_string(),
                }),
            ),
            ShellPickTarget::CustomBackdrop | ShellPickTarget::WatermarkLogo => (
                "openFile",
                json!({
                    "mode": "open_file",
                    "outputPath": temp_out,
                    "ownerHwnd": hwnd_raw as u64,
                    "title": i18n.tr("选择图片文件", "Select Image File"),
                    "filters": [
                        { "label": "Images", "pattern": "*.png;*.jpg;*.jpeg;*.webp;*.bmp" }
                    ],
                }),
            ),
        };

        let _ = OverlayIpcClient::global().delegate_to_worker("shell-dialog", action, params, move |resp| {
            if token.load(Ordering::Acquire) != generation {
                return;
            }
            let picked = resp
                .get("selectedPath")
                .and_then(|v| v.as_str())
                .or_else(|| resp.get("path").and_then(|v| v.as_str()))
                .unwrap_or("")
                .trim()
                .to_string();
            if picked.is_empty() {
                return;
            }
            {
                let mut q = events.lock().unwrap_or_else(|e| e.into_inner());
                q.push(WorkerWakeEvent::ShellDialogPicked {
                    generation,
                    target,
                    path: picked,
                });
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_STUDIO_WORKER_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
    }

    pub(crate) fn finish_exported_session_and_close(&mut self) {
        self.has_unsaved_edits = false;
        self.export_modal_open = false;
        self.export_completed_card = false;
        if let Some(ref dir) = self.last_recovery_dir {
            t3k_capture_record::StudioSessionStore::clear_recovery_directory(dir);
        }
        self.close_window();
    }

    pub(crate) fn perform_delivery_action(&mut self, action: ModalAction) {
        let i18n = OverlayI18n::global();
        match action {
            ModalAction::DeliveryCopyFile => {
                if copy_file_hdrop_to_clipboard(&self.export_result_path) {
                    self.export_toast_text = i18n.tr("已复制文件到剪贴板", "File copied to clipboard");
                }
            }
            ModalAction::DeliveryOpenFile => {
                let _ = OverlayIpcClient::global().delegate_to_worker(
                    "shell-menu",
                    "openDefault",
                    json!({ "path": self.export_result_path }),
                    |_| {},
                );
            }
            ModalAction::DeliveryShowInFolder => {
                let arg = format!("/select,{}", self.export_result_path);
                let _ = Command::new("explorer.exe").arg(arg).spawn();
            }
            ModalAction::DeliveryExportAnother => {
                self.export_completed_card = false;
                self.export_active = false;
            }
            ModalAction::DeliveryDoneClose => {
                self.finish_exported_session_and_close();
            }
            _ => {}
        }
    }
}

pub(crate) fn default_export_stem(raw_video_path: &str) -> String {
    Path::new(raw_video_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("{s}_studio"))
        .unwrap_or_else(|| "Tools3000_Studio".to_string())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn copy_file_hdrop_to_clipboard(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    #[repr(C)]
    struct DropFilesHeader {
        p_files: u32,
        pt_x: i32,
        pt_y: i32,
        f_nc: i32,
        f_wide: i32,
    }
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    wide.push(0);
    let hdr_size = std::mem::size_of::<DropFilesHeader>();
    let total_bytes = hdr_size + wide.len() * 2;
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total_bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let hdr = DropFilesHeader {
            p_files: hdr_size as u32,
            pt_x: 0,
            pt_y: 0,
            f_nc: 0,
            f_wide: 1,
        };
        std::ptr::copy_nonoverlapping(&hdr as *const DropFilesHeader as *const u8, ptr, hdr_size);
        std::ptr::copy_nonoverlapping(
            wide.as_ptr() as *const u8,
            ptr.add(hdr_size),
            wide.len() * 2,
        );
        let _ = GlobalUnlock(hmem);
        const CF_HDROP: u32 = 15;
        let ok = SetClipboardData(CF_HDROP, Some(windows::Win32::Foundation::HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        ok
    }
}
