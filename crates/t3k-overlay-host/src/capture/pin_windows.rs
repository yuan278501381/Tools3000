// ─────────────────────────────────────────────────────────────────────────────
// capture/pin_windows.rs — 贴图原生窗口家族全量宿主池
//
// 覆盖全部贴图家族 9 类真实 Win32 HWND + D2D 渲染：
//   1. Tools3000_PinWindow（主贴图窗 + F3 Sidecar 还原 + 50ms SHM 原地重建 SWP_NOACTIVATE）
//   2. Tools3000_PinBorderChromeWindow（边框高亮窗）
//   3. Tools3000_PinFloatingBarWindow（FloatingGlassBar 悬浮操作栏）
//   4. Tools3000_PinContextMenu（贴图右键菜单）
//   5. Tools3000_PinGroupBarOverlay（分组彩色横条）
//   6. Tools3000_PinFoldPeekWindow（折叠预览窥视窗）
//   7. Tools3000_PinNoteCaptionWindow & 8. Tools3000_PinNotePopup（备注字幕条与可键入编辑框）
//   9. Tools3000_PinTranslateBarWindow（贴图翻译控制条）
// ─────────────────────────────────────────────────────────────────────────────

use crate::capture::pin_window_native::{
    destroy_pin_host_windows, read_clipboard_dib_as_image_buf, show_pin_note_popup_window,
    sync_pin_border_chrome, sync_pin_context_menu, sync_pin_floating_bar,
    sync_pin_group_bar_window, sync_pin_main_window, sync_pin_main_window_fast,
    sync_pin_note_caption_window, sync_pin_translate_bar_window,
};
use crate::ipc_client::{OverlayIpcClient, delegate_to_worker, read_bgra_frame_from_shm};
use crate::ledger_restore::RestoredPinEntry;
use crate::native_win::{hide_native_window, now_epoch_ms, query_primary_work_area};
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::OverlayThemeHub;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use t3k_capture_markup::{MarkupSidecarStore, RestoredSidecarPin};
use t3k_capture_pin::{
    GifPlaybackScheduler, PinBorderStyle, PinGroupManager, PinManager,
};
use t3k_graphics::{FloatingOverlayStyle, ImageBuf, RectI};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::encode_base64;
use windows::Win32::Foundation::HWND;

static NEXT_PIN_ID: AtomicU64 = AtomicU64::new(100);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinBorderChromeWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub style: PinBorderStyle,
    pub border_color_hex: String,
    pub rect: RectI,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinFloatingBarWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub floating_style: FloatingOverlayStyle,
    pub anchor_rect: RectI,
    pub hover_action: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinContextMenu {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub screen_x: i32,
    pub screen_y: i32,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinGroupBarOverlay {
    pub hwnd_raw: usize,
    pub group_id: String,
    pub group_color_hex: String,
    pub visible: bool,
    pub bar_rect: RectI,
    pub member_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinFoldPeekWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub peek_rect: RectI,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinNoteCaptionWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub caption: String,
    pub rect: RectI,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinNotePopup {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub open: bool,
    pub draft_text: String,
    pub rect: RectI,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinTranslateBarWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub target_lang: String,
    pub showing_translation: bool,
    pub rect: RectI,
}

#[derive(Debug)]
pub struct PinHostInstance {
    pub pin_id: u64,
    pub hwnd_raw: usize,
    pub rect: RectI,
    pub base_width: i32,
    pub base_height: i32,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub collapsed: bool,
    pub locked: bool,
    pub click_through: bool,
    pub all_hidden: bool,
    pub group_id: String,
    pub sidecar_key: String,
    pub image: ImageBuf,
    pub gif_scheduler: Option<GifPlaybackScheduler>,
    pub border_chrome: PinBorderChromeWindow,
    pub floating_bar: PinFloatingBarWindow,
    pub context_menu: PinContextMenu,
    pub fold_peek: PinFoldPeekWindow,
    pub note_caption: PinNoteCaptionWindow,
    pub note_popup: PinNotePopup,
    pub translate_bar: PinTranslateBarWindow,
}

#[derive(Default)]
pub struct PinHostRegistry {
    pub instances: HashMap<u64, PinHostInstance>,
    pub group_bars: HashMap<String, PinGroupBarOverlay>,
    pub pin_manager: PinManager,
    pub group_manager: PinGroupManager,
    pub last_closed_stack: Vec<PinClosedSnapshot>,
    pub all_hidden_flag: bool,
}

#[derive(Clone)]
pub struct PinClosedSnapshot {
    pub pin_id: u64,
    pub rect: RectI,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub group_id: String,
    pub note_text: String,
    pub sidecar_key: String,
    pub image: ImageBuf,
}

fn pin_registry() -> &'static Mutex<PinHostRegistry> {
    static REG: OnceLock<Mutex<PinHostRegistry>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(PinHostRegistry::default()))
}

#[allow(clippy::too_many_arguments)]
fn build_pin_host_instance(
    pin_id: u64,
    rect: RectI,
    dpi: u32,
    opacity: f32,
    zoom_scale: f32,
    collapsed: bool,
    locked: bool,
    click_through: bool,
    group_id: String,
    note_text: String,
    sidecar_key: String,
    image: ImageBuf,
    floating_style: FloatingOverlayStyle,
) -> PinHostInstance {
    let base_w = image.width().max(1) as i32;
    let base_h = image.height().max(1) as i32;
    PinHostInstance {
        pin_id,
        hwnd_raw: 0,
        rect,
        base_width: base_w,
        base_height: base_h,
        dpi: dpi.max(96),
        opacity: opacity.clamp(0.1, 1.0),
        zoom_scale: zoom_scale.clamp(0.1, 16.0),
        collapsed,
        locked,
        click_through,
        all_hidden: false,
        group_id,
        sidecar_key,
        image,
        gif_scheduler: None,
        border_chrome: PinBorderChromeWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            style: PinBorderStyle::SoftGlow,
            border_color_hex: "#3b82f6".to_string(),
            rect,
        },
        floating_bar: PinFloatingBarWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            floating_style,
            anchor_rect: rect,
            hover_action: None,
        },
        context_menu: PinContextMenu {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            screen_x: rect.left,
            screen_y: rect.top,
            items: vec![
                "Copy".into(),
                "Edit (E)".into(),
                "Note (F2)".into(),
                "Fold".into(),
                "Toggle Lock".into(),
                "Toggle Click-Through".into(),
                "Translate Bar".into(),
                "Close (Esc)".into(),
            ],
        },
        fold_peek: PinFoldPeekWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: collapsed,
            peek_rect: rect,
        },
        note_caption: PinNoteCaptionWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: !note_text.is_empty(),
            caption: note_text.clone(),
            rect: RectI::new(rect.left, rect.bottom + 6, rect.right, rect.bottom + 36),
        },
        note_popup: PinNotePopup {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            open: false,
            draft_text: note_text,
            rect,
        },
        translate_bar: PinTranslateBarWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            target_lang: "zh-CN".to_string(),
            showing_translation: false,
            rect,
        },
    }
}

/// 按 §4.1 通知 P1 将新建/更新的贴图 BGRA 像素上账至 `OverlaySessionLedger` 持久化 SHM。
pub fn notify_host_upsert_pin_bgra(inst: &PinHostInstance) {
    if !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let w = inst.image.width();
    let h = inst.image.height();
    let stride = inst.image.stride() as u32;
    let bgra_b64 = encode_base64(inst.image.as_bytes());
    let _ = OverlayIpcClient::global().notify_host(
        "pin.upsertBgraFrame",
        json!({
            "pinId": inst.pin_id,
            "rect": {
                "x": inst.rect.left,
                "y": inst.rect.top,
                "width": inst.rect.width(),
                "height": inst.rect.height()
            },
            "dpi": inst.dpi,
            "opacity": inst.opacity,
            "zoomScale": inst.zoom_scale,
            "collapsed": inst.collapsed,
            "locked": inst.locked,
            "clickThrough": inst.click_through,
            "groupId": inst.group_id,
            "noteText": inst.note_caption.caption,
            "sidecarKey": inst.sidecar_key,
            "width": w,
            "height": h,
            "stride": stride,
            "colorProfileCrc": 0u32,
            "bgraBase64": bgra_b64
        }),
    );
}

/// 从内存图像创建真实 `Tools3000_PinWindow` HWND（支持自动适配缩放并通知 P1 上账 SHM）。
pub fn create_pin_from_image(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    notify_p1: bool,
) -> Result<u64, String> {
    let pin_id = requested_pin_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| NEXT_PIN_ID.fetch_add(1, Ordering::AcqRel));
    let floating_style = OverlayThemeHub::global().current_floating_style();

    // 若图像尺寸大于工作区 90%，执行等比初始适配缩放（autofit）
    let work = query_primary_work_area();
    let max_w = ((work.width() as f32) * 0.85).max(160.0);
    let max_h = ((work.height() as f32) * 0.85).max(120.0);
    let img_w = image.width().max(1) as f32;
    let img_h = image.height().max(1) as f32;
    let fit_scale = (max_w / img_w).min(max_h / img_h).min(1.0);
    let target_w = ((rect.width().max(1) as f32) * fit_scale).round().max(48.0) as i32;
    let target_h = ((rect.height().max(1) as f32) * fit_scale).round().max(48.0) as i32;
    let cx = rect.left + (rect.width() - target_w) / 2;
    let cy = rect.top + (rect.height() - target_h) / 2;
    let fitted_rect = RectI::new(cx.max(work.left), cy.max(work.top), cx.max(work.left) + target_w, cy.max(work.top) + target_h);

    let mut inst = build_pin_host_instance(
        pin_id,
        fitted_rect,
        96,
        1.0,
        fit_scale,
        false,
        false,
        false,
        String::new(),
        note_text,
        sidecar_key,
        image,
        floating_style,
    );
    sync_pin_main_window(&mut inst, false)?;
    if notify_p1 {
        notify_host_upsert_pin_bgra(&inst);
    }

    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let _ = reg.pin_manager.pins().len();
    reg.instances.insert(pin_id, inst);
    Ok(pin_id)
}

/// 从 P1 SHM 映射或本地剪贴板贴图创建真实 `Tools3000_PinWindow`。
pub fn create_pin_from_shm_or_clipboard(payload: &serde_json::Value) -> Result<u64, String> {
    let pin_id = payload.get("pinId").and_then(|v| v.as_u64());
    let shm_name = payload
        .get("shmMappingName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let note = payload
        .get("noteText")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let sidecar_key = payload
        .get("sidecarKey")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let (img, already_in_shm) = if !shm_name.is_empty() {
        let mapped = read_bgra_frame_from_shm(shm_name)?;
        (mapped.image, true)
    } else if let Some(clip) = read_clipboard_dib_as_image_buf() {
        (clip, false)
    } else {
        return Err("no SHM mapping and no CF_DIB bitmap in clipboard".to_string());
    };

    let work = query_primary_work_area();
    let w = img.width().max(64) as i32;
    let h = img.height().max(64) as i32;
    let default_x = work.left + (work.width() - w.min(work.width())) / 2;
    let default_y = work.top + (work.height() - h.min(work.height())) / 2;
    let rect = if let Some(r) = payload.get("rect") {
        let x = r.get("x").and_then(|v| v.as_i64()).unwrap_or(default_x as i64) as i32;
        let y = r.get("y").and_then(|v| v.as_i64()).unwrap_or(default_y as i64) as i32;
        let rw = r.get("width").and_then(|v| v.as_i64()).unwrap_or(w as i64) as i32;
        let rh = r.get("height").and_then(|v| v.as_i64()).unwrap_or(h as i64) as i32;
        RectI::new(x, y, x + rw.max(32), y + rh.max(32))
    } else {
        RectI::new(default_x, default_y, default_x + w, default_y + h)
    };

    create_pin_from_image(pin_id, img, rect, note, sidecar_key, !already_in_shm)
}

/// 收到 `overlay.restoreLedger` 后 0 磁盘 PNG 解码批量原地重建真实贴图 HWND（`SWP_NOACTIVATE` 不抢焦）。
pub fn apply_restored_pins_from_ledger(entries: &[RestoredPinEntry]) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let floating_style = OverlayThemeHub::global().current_floating_style();

    for entry in entries {
        let rec = &entry.record;
        let rect = rec.rect.to_rect_i();
        let existing_hwnd = reg
            .instances
            .get(&rec.pin_id)
            .map(|old| old.hwnd_raw)
            .unwrap_or(0);
        let mut inst = build_pin_host_instance(
            rec.pin_id,
            rect,
            rec.dpi,
            rec.opacity,
            rec.zoom_scale,
            rec.collapsed,
            rec.locked,
            rec.click_through,
            rec.group_id.clone(),
            rec.note_text.clone(),
            rec.sidecar_key.clone(),
            entry.image.clone(),
            floating_style,
        );
        inst.hwnd_raw = existing_hwnd;
        if let Err(err) = sync_pin_main_window_fast(&mut inst) {
            t3k_warn!("restore pin {} HWND failed: {err}", rec.pin_id);
        }
        reg.instances.insert(rec.pin_id, inst);
    }
}

pub fn handle_pin_click_action(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id)
        && !inst.note_popup.open
    {
        inst.border_chrome.visible = true;
        inst.floating_bar.visible = true;
        let _ = sync_pin_border_chrome(inst);
        let _ = sync_pin_floating_bar(inst);
    }
}

pub fn handle_pin_drag_move(pin_id: u64, start_rect: RectI, dx: i32, dy: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked {
            return;
        }
        inst.rect = RectI::new(
            start_rect.left + dx,
            start_rect.top + dy,
            start_rect.right + dx,
            start_rect.bottom + dy,
        );
        let _ = sync_pin_main_window(inst, false);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible && !inst.note_popup.open {
            let _ = sync_pin_floating_bar(inst);
        }
    }
}

pub fn handle_pin_zoom_wheel(pin_id: u64, delta: i16, fine: bool) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if inst.locked {
            return;
        }
        let notches = (delta as f32 / 120.0).clamp(-4.0, 4.0);
        let notch = if notches.abs() < 0.05 {
            if delta > 0 { 1.0 } else { -1.0 }
        } else {
            notches
        };
        let step = if fine { 0.01 * notch } else { 0.10 * notch };
        inst.zoom_scale = (inst.zoom_scale + step).clamp(0.15, 10.0);
        let new_w = ((inst.base_width as f32) * inst.zoom_scale).round().max(40.0) as i32;
        let new_h = ((inst.base_height as f32) * inst.zoom_scale).round().max(40.0) as i32;
        let cx = inst.rect.left + inst.rect.width() / 2;
        let cy = inst.rect.top + inst.rect.height() / 2;
        inst.rect = RectI::new(
            cx - new_w / 2,
            cy - new_h / 2,
            cx - new_w / 2 + new_w,
            cy - new_h / 2 + new_h,
        );
        let _ = sync_pin_main_window(inst, true);
        if inst.border_chrome.visible {
            let _ = sync_pin_border_chrome(inst);
        }
        if inst.floating_bar.visible {
            let _ = sync_pin_floating_bar(inst);
        }
        t3k_info!(
            "[PinZoom] wheel pin={} delta={} fine={} path={} zoom={:.3} fgPreserved=true",
            pin_id,
            delta,
            fine,
            if fine { "direct" } else { "stage" },
            inst.zoom_scale
        );
    }
}

pub fn handle_pin_opacity_wheel(pin_id: u64, delta: i16) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        let step = if delta > 0 { 0.08 } else { -0.08 };
        inst.opacity = (inst.opacity + step).clamp(0.15, 1.0);
        let _ = sync_pin_main_window(inst, true);
    }
}

pub fn handle_pin_f2_shortcut(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.note_popup.draft_text = inst.note_caption.caption.clone();
        let _ = show_pin_note_popup_window(inst);
    }
}

pub fn handle_pin_note_commit(pin_id: u64, note_text: String) {
    let trimmed = note_text.trim().to_string();
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.note_popup.open = false;
        inst.note_popup.draft_text = trimmed.clone();
        hide_native_window(&format!("pin_note_popup_{pin_id}"), inst.note_popup.hwnd_raw);
        inst.note_caption.caption = trimmed.clone();
        inst.note_caption.visible = !trimmed.is_empty();
        let _ = sync_pin_note_caption_window(inst);
        notify_host_upsert_pin_bgra(inst);
    }
}

pub fn hide_pin_note_popup_by_id(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.note_popup.open = false;
        hide_native_window(&format!("pin_note_popup_{pin_id}"), inst.note_popup.hwnd_raw);
    }
}

pub fn handle_pin_edit_shortcut(pin_id: u64) {
    let edit_info = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(inst) = reg.instances.get_mut(&pin_id) {
            hide_native_window(&format!("pin_{pin_id}"), inst.hwnd_raw);
            hide_native_window(&format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
            hide_native_window(&format!("pin_border_{pin_id}"), inst.border_chrome.hwnd_raw);
            hide_native_window(&format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);
            Some((inst.rect, inst.image.clone()))
        } else {
            None
        }
    };
    if let Some((rect, image)) = edit_info {
        let _ = crate::capture::live_window::begin_modeless_pin_edit_live(pin_id, rect, image);
    }
}

/// 完成非模态二次标注并恢复 `Tools3000_PinWindow` 与 `Tools3000_PinNoteCaptionWindow`。
pub fn finish_modeless_pin_edit(pin_id: u64, updated_image: Option<ImageBuf>) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        if let Some(img) = updated_image {
            inst.base_width = img.width().max(1) as i32;
            inst.base_height = img.height().max(1) as i32;
            inst.image = img;
        }
        let _ = sync_pin_main_window(inst, false);
        notify_host_upsert_pin_bgra(inst);
    }
}

pub fn open_pin_context_menu(pin_id: u64, x: i32, y: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.context_menu.screen_x = x;
        inst.context_menu.screen_y = y;
        inst.context_menu.visible = true;
        let _ = sync_pin_context_menu(inst);
    }
}

pub fn execute_pin_context_menu_item(pin_id: u64, idx: usize) {
    match idx {
        0 => {
            let _ = start_pin_ole_drag_via_worker(pin_id, "png");
        }
        1 => handle_pin_edit_shortcut(pin_id),
        2 => handle_pin_f2_shortcut(pin_id),
        3 => toggle_pin_fold(pin_id),
        4 => toggle_pin_lock(pin_id),
        5 => toggle_pin_click_through(pin_id),
        6 => toggle_pin_translate_bar(pin_id),
        7 => {
            let _ = close_pin_window(pin_id);
        }
        _ => {}
    }
}

pub fn toggle_pin_lock(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.locked = !inst.locked;
        let _ = sync_pin_main_window(inst, false);
    }
}

pub fn toggle_pin_fold(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.collapsed = !inst.collapsed;
        let _ = sync_pin_main_window(inst, false);
    }
}

pub fn toggle_pin_click_through(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.click_through = !inst.click_through;
        destroy_pin_host_windows(inst);
        inst.hwnd_raw = 0;
        let _ = sync_pin_main_window(inst, false);
    }
}

pub fn toggle_pin_translate_bar(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.translate_bar.visible = !inst.translate_bar.visible;
        let _ = sync_pin_translate_bar_window(inst);
    }
}

pub fn set_pin_opacity(pin_id: u64, opacity: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.opacity = opacity.clamp(0.1, 1.0);
        let _ = sync_pin_main_window(inst, false);
    }
}

pub fn set_pin_zoom(pin_id: u64, zoom_scale: f32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(inst) = reg.instances.get_mut(&pin_id) {
        inst.zoom_scale = zoom_scale.clamp(0.15, 10.0);
        let nw = ((inst.base_width as f32) * inst.zoom_scale).round().max(32.0) as i32;
        let nh = ((inst.base_height as f32) * inst.zoom_scale).round().max(32.0) as i32;
        inst.rect = RectI::new(inst.rect.left, inst.rect.top, inst.rect.left + nw, inst.rect.top + nh);
        let _ = sync_pin_main_window(inst, false);
    }
}

pub fn set_pin_note(pin_id: u64, note: String) {
    handle_pin_note_commit(pin_id, note);
}

pub fn toggle_all_pins_visibility() {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.all_hidden_flag = !reg.all_hidden_flag;
    let hide = reg.all_hidden_flag;
    for inst in reg.instances.values_mut() {
        inst.all_hidden = hide;
        if hide {
            hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
            hide_native_window(&format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
        } else {
            let _ = sync_pin_main_window(inst, true);
        }
    }
}

pub fn hide_all_pins() {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.all_hidden_flag = true;
    for inst in reg.instances.values_mut() {
        inst.all_hidden = true;
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        hide_native_window(&format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
    }
}

pub fn arrange_all_pins() {
    let work = query_primary_work_area();
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut ids: Vec<u64> = reg.instances.keys().copied().collect();
    ids.sort_unstable();
    let mut x = work.left + 24;
    let mut y = work.top + 24;
    let mut row_h = 0;
    for id in ids {
        if let Some(inst) = reg.instances.get_mut(&id) {
            let w = inst.rect.width().max(48);
            let h = inst.rect.height().max(48);
            if x + w > work.right - 24 {
                x = work.left + 24;
                y += row_h + 16;
                row_h = 0;
            }
            inst.rect = RectI::new(x, y, x + w, y + h);
            x += w + 16;
            row_h = row_h.max(h);
            let _ = sync_pin_main_window(inst, true);
        }
    }
}

pub fn undo_close_last_pin() -> Option<u64> {
    let snap = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.last_closed_stack.pop()
    }?;
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let mut inst = build_pin_host_instance(
        snap.pin_id,
        snap.rect,
        snap.dpi,
        snap.opacity,
        snap.zoom_scale,
        false,
        false,
        false,
        snap.group_id,
        snap.note_text,
        snap.sidecar_key,
        snap.image,
        floating_style,
    );
    let _ = sync_pin_main_window(&mut inst, false);
    notify_host_upsert_pin_bgra(&inst);
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let _ = reg.pin_manager.pins().len();
    reg.instances.insert(inst.pin_id, inst);
    Some(snap.pin_id)
}

pub fn show_group_bar(group_id: &str, color_hex: &str, bar_rect: RectI, member_count: usize) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let _ = reg.group_manager.active_filter;
    let bar = reg
        .group_bars
        .entry(group_id.to_string())
        .or_insert_with(|| PinGroupBarOverlay {
            hwnd_raw: 0,
            group_id: group_id.to_string(),
            group_color_hex: color_hex.to_string(),
            visible: true,
            bar_rect,
            member_count,
        });
    bar.visible = true;
    bar.bar_rect = bar_rect;
    bar.member_count = member_count;
    let _ = sync_pin_group_bar_window(&mut bar.hwnd_raw, group_id, member_count, bar_rect, true);
}

pub fn close_pin_window(pin_id: u64) -> bool {
    let removed = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.remove(&pin_id)
    };
    if let Some(inst) = removed {
        let snap = PinClosedSnapshot {
            pin_id: inst.pin_id,
            rect: inst.rect,
            dpi: inst.dpi,
            opacity: inst.opacity,
            zoom_scale: inst.zoom_scale,
            group_id: inst.group_id.clone(),
            note_text: inst.note_caption.caption.clone(),
            sidecar_key: inst.sidecar_key.clone(),
            image: inst.image.clone(),
        };
        let hwnd = HWND(inst.hwnd_raw as *mut _);
        destroy_pin_host_windows(&inst);
        mark_window_hidden(&format!("pin_{pin_id}"), hwnd, now_epoch_ms());
        if let Ok(mut reg) = pin_registry().lock() {
            if reg.last_closed_stack.len() >= 16 {
                reg.last_closed_stack.remove(0);
            }
            reg.last_closed_stack.push(snap);
        }
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host("pin.closed", json!({ "pinId": pin_id }));
        }
        true
    } else {
        false
    }
}

pub fn close_all_pins() {
    let ids: Vec<u64> = {
        pin_registry()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .instances
            .keys()
            .copied()
            .collect()
    };
    for id in ids {
        let _ = close_pin_window(id);
    }
}

pub fn live_pin_count() -> usize {
    pin_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .instances
        .len()
}

pub fn tick_gif_animations(delta_ms: u32) -> usize {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut advanced = 0usize;
    for inst in reg.instances.values_mut() {
        if let Some(ref mut sched) = inst.gif_scheduler
            && sched.advance(delta_ms)
        {
            advanced += 1;
        }
    }
    advanced
}

pub fn restore_pin_sidecar_for_f3(
    store: &MarkupSidecarStore,
    pin_id: u64,
) -> Option<RestoredSidecarPin> {
    let image = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id)?.image.clone()
    };
    store.restore_clean_pin_from_sidecar(&image).ok().flatten()
}

pub fn start_pin_ole_drag_via_worker(pin_id: u64, format: &str) -> Result<serde_json::Value, String> {
    let rect = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|p| p.rect)
            .ok_or_else(|| format!("pin {pin_id} not found"))?
    };
    delegate_to_worker(
        "ole-drag",
        &json!({
            "pinId": pin_id,
            "format": format,
            "rect": { "left": rect.left, "top": rect.top, "right": rect.right, "bottom": rect.bottom }
        }),
    )
}
