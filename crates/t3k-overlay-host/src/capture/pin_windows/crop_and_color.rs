//! 贴图局部裁剪 (`K`)、像素吸色取色 (`C`) 与 8 向边缘拖拽缩放 (`pin_windows/crop_and_color.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinWindow.cpp:3587-3919` 与 `PinWindowInput.cpp:594-637`：
//! - `K` 进入原地局部裁剪，同步裁剪 `clean_base_image`、平移全部 `markup_elements`、精准屏幕对齐并支持 `Ctrl+Z` 撤销裁剪；
//! - `C` / `Shift+C` 精准采样贴图坐标像素（`#RRGGBB` / `rgb(r, g, b)`），写入剪贴板并展示带色块的瞬态 HUD + Toast；
//! - 8 向边缘/角点等比缩放围绕反向锚点零抖动调整贴图尺寸并同步边框/浮条/备注。

use t3k_capture_markup::MarkupElement;
use t3k_capture_pin::PinResizeDrag;
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectI};
use t3k_logging::t3k_info;

use super::actions::{show_pin_hud, show_pin_toast};
use super::ledger_sync::{notify_host_upsert_pin_bgra, sync_pin_metadata_throttled};
use super::{PinHideBatch, PinHostInstance, pin_registry, query_work_area_for_rect};
use crate::capture::pin_window_native::{
    sync_pin_border_chrome, sync_pin_floating_bar, sync_pin_main_window,
    sync_pin_note_caption_window, sync_pin_note_caption_window_fast, sync_pin_translate_bar_window,
    write_unicode_text_to_clipboard,
};
use crate::native_win::crop_image_buf;
use crate::overlay_i18n::OverlayI18n;

/// 贴图局部裁剪前状态快照（用于 `Ctrl+Z` 一键撤销最近一次局部裁剪并还原原窗口坐标与缩放）。
#[derive(Debug, Clone)]
pub struct PinPreCropSnapshot {
    pub image: ImageBuf,
    pub clean_base_image: Option<ImageBuf>,
    pub markup_elements: Vec<MarkupElement>,
    pub rect: RectI,
    pub zoom_scale: f32,
    pub base_width: i32,
    pub base_height: i32,
    pub rotation_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
}

fn translate_markup_elements_in_place(elements: &mut [MarkupElement], dx: i32, dy: i32) {
    for el in elements {
        el.start_pt.x += dx;
        el.start_pt.y += dy;
        el.end_pt.x += dx;
        el.end_pt.y += dy;
        for pt in &mut el.pen_points {
            pt.x += dx;
            pt.y += dy;
        }
        for sp in &mut el.text_spans {
            sp.left += dx;
            sp.top += dy;
            sp.right += dx;
            sp.bottom += dy;
        }
    }
}

/// 计算贴图客户区裁剪框映射回底图 1:1 像素坐标系的裁剪矩形。
pub fn client_crop_rect_to_image_rect(
    inst: &PinHostInstance,
    client_start: (i32, i32),
    client_end: (i32, i32),
) -> Option<RectI> {
    let cw = inst.rect.width().max(1);
    let ch = inst.rect.height().max(1);
    let img_w = inst.base_width.max(1);
    let img_h = inst.base_height.max(1);

    let l = client_start.0.min(client_end.0).clamp(0, cw);
    let r = client_start.0.max(client_end.0).clamp(0, cw);
    let t = client_start.1.min(client_end.1).clamp(0, ch);
    let b = client_start.1.max(client_end.1).clamp(0, ch);
    if r - l < 4 || b - t < 4 {
        return None;
    }

    let x1 = (((l as f64) * (img_w as f64) / (cw as f64)).floor() as i32).clamp(0, img_w - 1);
    let y1 = (((t as f64) * (img_h as f64) / (ch as f64)).floor() as i32).clamp(0, img_h - 1);
    let x2 = (((r as f64) * (img_w as f64) / (cw as f64)).ceil() as i32).clamp(x1 + 1, img_w);
    let y2 = (((b as f64) * (img_h as f64) / (ch as f64)).ceil() as i32).clamp(y1 + 1, img_h);
    if x2 - x1 < 4 || y2 - y1 < 4 {
        return None;
    }
    Some(RectI::new(x1, y1, x2, y2))
}

/// 进入/切换贴图局部裁剪模式 (`K`)。
pub fn start_pin_crop_mode(pin_id: u64) {
    let need_unfold = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id).is_some_and(|i| i.collapsed)
    };
    if need_unfold {
        super::actions::toggle_pin_fold(pin_id);
    }

    let mut hide_batch = PinHideBatch::default();
    let should_cancel = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get_mut(&pin_id) else {
            return;
        };
        if inst.crop_mode {
            true
        } else {
            inst.ensure_hot_image_materialized();
            inst.text_replace_mode = false;
            inst.ocr_selection_mode = false;
            inst.ocr_selected_rects.clear();
            inst.ocr_selected_text.clear();
            hide_batch.push_pin_text_replace_edit(inst);
            hide_batch.push_pin_context_menu(inst);
            inst.floating_bar.visible = false;
            inst.floating_bar.sticky = false;
            hide_batch.push(format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
            hide_batch.push(format!("pin_tr_{pin_id}"), inst.translate_bar.hwnd_raw);
            hide_batch.push(format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);

            inst.crop_mode = true;
            inst.crop_dragging = false;
            inst.crop_client_start = None;
            inst.crop_client_end = None;
            let i18n = OverlayI18n::global();
            show_pin_hud(
                inst,
                i18n.tr(
                    "框选裁剪区 · Enter/双击确认 · Esc取消",
                    "Drag to crop · Enter/DblClick confirm · Esc cancel",
                ),
                2400,
            );
            let _ = sync_pin_main_window(inst, false);
            false
        }
    };
    if should_cancel {
        cancel_pin_crop_mode(pin_id);
        return;
    }
    hide_batch.execute_unlocked();
}

/// 取消并退出贴图局部裁剪模式。
pub fn cancel_pin_crop_mode(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if !inst.crop_mode {
        return;
    }
    inst.crop_mode = false;
    inst.crop_dragging = false;
    inst.crop_client_start = None;
    inst.crop_client_end = None;
    let _ = sync_pin_main_window(inst, false);
    if !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window(inst);
    }
}

/// 实时更新贴图裁剪拖选框（客户区像素坐标）。
pub fn update_pin_crop_drag(pin_id: u64, start_client: (i32, i32), cur_client: (i32, i32)) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if !inst.crop_mode {
        return;
    }
    inst.crop_dragging = true;
    inst.crop_client_start = Some(start_client);
    inst.crop_client_end = Some(cur_client);
    let _ = sync_pin_main_window(inst, true);
}

/// 提交贴图局部裁剪：同步裁切底图与无损干净底图、平移矢量标注、精准保留屏幕原位与缩放倍率。
pub fn commit_pin_crop(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    if !inst.crop_mode {
        return false;
    }
    let (Some(c_start), Some(c_end)) = (inst.crop_client_start, inst.crop_client_end) else {
        inst.crop_mode = false;
        inst.crop_dragging = false;
        let _ = sync_pin_main_window(inst, false);
        return false;
    };
    let Some(crop_rect) = client_crop_rect_to_image_rect(inst, c_start, c_end) else {
        return false;
    };
    inst.ensure_hot_image_materialized();

    // 若存在旋转/翻转，先将几何变换规范化进工作底图（绝不烘焙灰度/反色与译图）
    let (work_img, work_clean_base) = if inst.rotation_deg.rem_euclid(360) != 0
        || inst.flip_h
        || inst.flip_v
    {
        let rot_img = t3k_capture_pin::apply_image_transforms_bgra(
            &inst.image,
            inst.rotation_deg,
            inst.flip_h,
            inst.flip_v,
            false,
            false,
        )
        .unwrap_or_else(|| inst.image.clone());
        let rot_clean = inst.clean_base_image.as_ref().and_then(|cb| {
            t3k_capture_pin::apply_image_transforms_bgra(
                cb,
                inst.rotation_deg,
                inst.flip_h,
                inst.flip_v,
                false,
                false,
            )
        });
        (rot_img, rot_clean)
    } else {
        (inst.image.clone(), inst.clean_base_image.clone())
    };

    let Some(cropped_img) = crop_image_buf(&work_img, crop_rect) else {
        return false;
    };
    let cropped_clean = work_clean_base.and_then(|cb| crop_image_buf(&cb, crop_rect));

    // 保存裁剪前快照供 Ctrl+Z 无损撤销裁剪
    inst.pre_crop_undo = Some(PinPreCropSnapshot {
        image: inst.image.clone(),
        clean_base_image: inst.clean_base_image.clone(),
        markup_elements: inst.markup_elements.clone(),
        rect: inst.rect,
        zoom_scale: inst.zoom_scale,
        base_width: inst.base_width,
        base_height: inst.base_height,
        rotation_deg: inst.rotation_deg,
        flip_h: inst.flip_h,
        flip_v: inst.flip_v,
    });

    let old_rect = inst.rect;
    let old_bw = inst.base_width.max(1);
    let old_bh = inst.base_height.max(1);

    inst.crop_mode = false;
    inst.crop_dragging = false;
    inst.crop_client_start = None;
    inst.crop_client_end = None;

    inst.image = cropped_img;
    inst.clean_base_image = cropped_clean;
    inst.rotation_deg = 0;
    inst.flip_h = false;
    inst.flip_v = false;
    translate_markup_elements_in_place(&mut inst.markup_elements, -crop_rect.left, -crop_rect.top);

    inst.sync_hot_image_slot();
    inst.rebuild_transformed_cache();
    inst.ocr_lines.clear();
    inst.ocr_selected_rects.clear();
    inst.ocr_selected_text.clear();
    inst.translate_state = Default::default();
    inst.translate_bar.visible = false;
    inst.translate_bar.showing_translation = false;

    // 精准对齐屏幕几何位置，使裁剪结果留在原选区位置
    let sx = (old_rect.width().max(1) as f64) / (old_bw as f64);
    let sy = (old_rect.height().max(1) as f64) / (old_bh as f64);
    let new_left = old_rect.left + ((crop_rect.left as f64) * sx).round() as i32;
    let new_top = old_rect.top + ((crop_rect.top as f64) * sy).round() as i32;
    let new_w = ((inst.base_width as f32) * inst.zoom_scale)
        .round()
        .max(16.0) as i32;
    let new_h = ((inst.base_height as f32) * inst.zoom_scale)
        .round()
        .max(16.0) as i32;
    inst.rect = RectI::from_xywh(new_left, new_top, new_w, new_h);

    show_pin_hud(inst, format!("{} x {}", inst.base_width, inst.base_height), 1000);
    let _ = sync_pin_main_window(inst, false);
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(inst);
    }
    if !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window(inst);
    }
    notify_host_upsert_pin_bgra(inst);
    sync_pin_metadata_throttled(inst, true);
    t3k_info!(
        "PinWindow committed local crop: pin={} {}x{}",
        pin_id,
        inst.base_width,
        inst.base_height
    );
    true
}

/// 撤销最近一次局部裁剪，完整还原裁剪前图像、矢量图层、窗口坐标与缩放倍率。
pub fn undo_last_pin_crop(pin_id: u64) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    let Some(prev) = inst.pre_crop_undo.take() else {
        return false;
    };
    inst.crop_mode = false;
    inst.crop_dragging = false;
    inst.crop_client_start = None;
    inst.crop_client_end = None;
    inst.image = prev.image;
    inst.clean_base_image = prev.clean_base_image;
    inst.markup_elements = prev.markup_elements;
    inst.zoom_scale = prev.zoom_scale;
    inst.rotation_deg = prev.rotation_deg;
    inst.flip_h = prev.flip_h;
    inst.flip_v = prev.flip_v;
    inst.sync_hot_image_slot();
    inst.rebuild_transformed_cache();
    let work = query_work_area_for_rect(prev.rect);
    let rw = prev.rect.width().max(16);
    let rh = prev.rect.height().max(16);
    let x = prev
        .rect
        .left
        .clamp(work.left - rw + 32.min(rw), work.right - 32.min(rw));
    let y = prev
        .rect
        .top
        .clamp(work.top - rh + 32.min(rh), work.bottom - 32.min(rh));
    inst.rect = RectI::from_xywh(x, y, rw, rh);

    show_pin_hud(
        inst,
        OverlayI18n::global().tr("已撤销裁剪", "Crop undone"),
        1000,
    );
    let _ = sync_pin_main_window(inst, false);
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(inst);
    }
    if !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window(inst);
    }
    notify_host_upsert_pin_bgra(inst);
    sync_pin_metadata_throttled(inst, true);
    true
}

/// 纯采样函数：从图像中按客户区比例坐标采样 RGB (0..=255)。
pub fn sample_pin_pixel_rgb(
    img: &ImageBuf,
    win_w: i32,
    win_h: i32,
    client_pt: (i32, i32),
) -> Option<(u8, u8, u8)> {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return None;
    }
    let straight = img.convert_to(PixelFormat::Bgra8Straight);
    let cw = win_w.max(1) as f64;
    let ch = win_h.max(1) as f64;
    let px = (((client_pt.0 as f64) * (w as f64) / cw).floor() as i64)
        .clamp(0, (w - 1) as i64) as u32;
    let py = (((client_pt.1 as f64) * (h as f64) / ch).floor() as i64)
        .clamp(0, (h - 1) as i64) as u32;
    let row = straight.row(py);
    let off = (px as usize) * 4;
    let b = row[off];
    let g = row[off + 1];
    let r = row[off + 2];
    Some((r, g, b))
}

/// 吸取贴图客户区某像素的颜色值 (`C` 复制 `#RRGGBB`，`Shift+C` 复制 `rgb(r, g, b)`) 并弹带色块 HUD 与 Toast。
pub fn pick_pin_color_at_client_point(
    pin_id: u64,
    client_pt: (i32, i32),
    rgb_format: bool,
) -> Option<String> {
    let picked = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id)?;
        if inst.collapsed {
            return None;
        }
        inst.ensure_hot_image_materialized();
        let display = inst.active_render_image();
        let (r, g, b) = sample_pin_pixel_rgb(
            &display,
            inst.rect.width().max(1),
            inst.rect.height().max(1),
            client_pt,
        )?;
        let text = if rgb_format {
            format!("rgb({r}, {g}, {b})")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}")
        };
        inst.color_pick_swatch = Some(ColorF::rgb_u8(r, g, b, 1.0));
        show_pin_hud(inst, text.clone(), 1600);
        let _ = sync_pin_main_window(inst, true);
        text
    };

    let _ = write_unicode_text_to_clipboard(&picked);
    let msg = OverlayI18n::global().tr_fmt("已复制颜色 {0}", "Copied color {0}", &[&picked]);
    show_pin_toast(&msg);
    Some(picked)
}

/// 执行 8 向边缘/角点等比缩放（围绕反向锚点零抖动更新窗口矩形、边框、悬浮条与翻译条）。
pub fn apply_pin_resize_drag_scale(
    pin_id: u64,
    drag: PinResizeDrag,
    new_scale: f32,
    commit: bool,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.locked || inst.collapsed {
        return;
    }
    inst.ensure_hot_image_materialized();
    let clamped_scale = new_scale.clamp(0.1, 5.0);
    inst.zoom_scale = clamped_scale;
    inst.rect = drag.compute_resized_rect(clamped_scale, inst.base_width, inst.base_height);

    let pct = (clamped_scale * 100.0).round() as i32;
    let hud_txt = format!(
        "{pct}%  {}x{}",
        inst.rect.width().max(1),
        inst.rect.height().max(1)
    );
    inst.color_pick_swatch = None;
    show_pin_hud(inst, hud_txt, 900);

    let _ = sync_pin_main_window(inst, true);
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(inst);
    }
    if inst.floating_bar.visible && !inst.note_popup.open {
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible {
        let _ = sync_pin_translate_bar_window(inst);
    }
    if inst.note_caption.visible && !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window_fast(inst);
    }
    sync_pin_metadata_throttled(inst, commit);
}
