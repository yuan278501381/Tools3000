//! 无损贴图二次标注、独立无贴图 Sidecar 重标注与长截图/拼图 1:1 独立标注中枢 (`standalone_session.rs`)。
//!
//! 彻底根治审计条目 `[R-1/R-2/R-3/R-4/R-5/R-6/R-13/R-16 P0]`：
//! 1. 强类型拆分 `ModelessEditTarget { None, Pin(u64), StandaloneSidecar(..), StandaloneImage(..) }`，
//!    彻底消灭 `pin_id = 0` 导致 `is_modeless == false` 拉伸全屏并裁烂底图的历史顽疾；
//! 2. 贴图按 `E` 非模态编辑经 `prepare_pin_reedit_payload(pin_id)` 载入未压平 `clean_base_image`
//!    与全部可编辑矢量 `markup_elements`，按 1:1 `base_canvas_rect` 对齐（超屏切长画布），
//!    提交经 `compose_expanded_output` 产出 `(clean_base, composited, shifted_elements)` 回写 `apply_edited_markup`；
//! 3. 剪贴板/文件重新标注 (`capture.editImageWithSidecar` 无 `pinId`) 走独立 `StandaloneSidecar` 会话，
//!    **绝不在桌面创建临时贴图**；Esc 干净退出；确认后落盘 Sidecar、按 `reannotateClipboardPolicy`
//!    写入剪贴板并向 P1 回发 `capture.reannotatedImage` 事件；
//! 4. 长截图与拼图工作台点「标注」经 `register_standalone_edit_launcher` 自动直达 `begin_standalone_image_edit_live`，
//!    以 1:1 长画布/居中独立会话完成标注并严格沿用其格式/质量/命名模板/保存目录出口。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use t3k_capture_grab::history::{CaptureHistory, CaptureRegionHistory};
use t3k_capture_grab::{CaptureRegion, OverlayModeKind};
use t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME;
use t3k_capture_markup::expand_canvas::compose_expanded_output;
use t3k_capture_markup::{
    MarkupElement, MarkupSidecarStore, PointI, ReannotateClipboardPolicy,
};
use t3k_config::ConfigStore;
use t3k_graphics::{ImageBuf, RectI};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SW_SHOW, ShowWindow};

use crate::capture::capture_overlay::{
    CaptureOverlayMultiMonitor, ModelessEditTarget, StandaloneImageSessionMeta,
    StandaloneSidecarSessionMeta,
};
use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::collage_editor::export::{
    CaptureExportConfig, emit_overlay_completion_toast, encode_image_for_path_with_quality,
    format_capture_export_filename, normalize_capture_format, notify_clipboard_image_copied_if_png,
    resolve_non_colliding_path, save_image_with_export_config,
};
use crate::capture::live_window::input_handler::{CaptureInteractionState, current_selection_rect};
use crate::capture::live_window::prefs_io::{
    apply_toolbar_config_changed_payload, load_all_capture_prefs_into_overlay,
};
use crate::capture::live_window::screen_grab::enumerate_monitor_topology;
use crate::capture::live_window::toolbar_layout::load_toolbar_custom_config;
use crate::capture::pin_windows::{
    apply_edited_markup, cancel_modeless_pin_edit, create_pin_from_image, create_pin_sidecar_store,
    prepare_pin_reedit_payload, restore_pin_sidecar_for_f3, save_pin_sidecar_with_store,
};
use crate::capture::scroll_overlay::StandaloneEditLaunchRequest;
use crate::ipc_client::OverlayIpcClient;
use crate::layered_presenter::LayeredPresenter;
use crate::native_win::{
    full_virtual_screen_rect, load_sandbox_config_from_dir, now_epoch_ms,
    query_primary_work_area, resolve_capture_save_dir, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::surface_host::{UnifiedSurfacePresenter, mark_window_visible};

use super::{
    CAPTURE_FLIP_DIRTY_TRACKER, CAPTURE_OVERLAY_ACTIVE, CAPTURE_PRESENTER, DCOMP_PRESENTED_ONCE,
    INTERACTION_STATE, LAST_SPRING_TICK_MS, LAYERED_PRESENTED_ONCE, MODELESS_PIN_ID, NEEDS_RENDER,
    PENDING_DIRTY_RECT, PENDING_FORCE_FULL_DIRTY, RECORDING_MODE_FLAG, ReentrancyGuard,
    close_capture_overlay_with_reason, create_or_recreate_capture_hwnd,
    ensure_capture_class_registered, ensure_presenter_for_capture, render_capture_overlay_frame,
    resolve_capture_transparent_per_pixel, sync_capture_ime_state,
    sync_shortcut_hint_for_current_state,
};

/// 独立重标注或非模态贴图编辑的出口提交动作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelessCommitAction {
    Confirm,
    Copy,
    QuickSave,
    Pin,
    SaveAs,
}

/// 构造指定目录的 `MarkupSidecarStore`（若 `dir_override` 为空则严格使用与 P1 一致的 `<app_dir>/capture_sidecars`）。
pub fn build_sidecar_store(dir_override: Option<&Path>) -> (MarkupSidecarStore, PathBuf) {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let sidecar_dir = dir_override
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| app_dir.join(SIDECAR_SUBDIR_NAME));
    let cfg_val = load_sandbox_config_from_dir(&app_dir);
    let cfg_store = Arc::new(ConfigStore::from_value(cfg_val));
    (MarkupSidecarStore::new(sidecar_dir.clone(), cfg_store), sidecar_dir)
}

/// 查询当前光标所在物理显示器的工作区（回退主屏工作区）。
fn query_cursor_monitor_work_area() -> RectI {
    let mut pt = windows::Win32::Foundation::POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if !hmon.is_invalid() {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            return RectI::new(
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            );
        }
    }
    query_primary_work_area()
}

/// 计算 1:1 图像在目标工作区内的初始编辑画布矩形及是否需要启用长画布滚卷视口。
pub fn compute_standalone_canvas_rect(
    img_w: i32,
    img_h: i32,
    work_area: RectI,
    prefer_long_canvas: bool,
) -> (RectI, bool) {
    let w = img_w.max(16);
    let h = img_h.max(16);
    let work_w = work_area.width().max(320);
    let work_h = work_area.height().max(240);
    let exceeds = w > work_w.saturating_sub(24) || h > work_h.saturating_sub(110);
    let use_long_canvas = prefer_long_canvas || exceeds;

    if use_long_canvas {
        // 1:1 长画布：横向居中（超出则留 20px 边），纵向保留顶部/底部工具栏安全边距
        let vis_w = w.min(work_w.saturating_sub(40).max(200));
        let vis_h = h.min(work_h.saturating_sub(140).max(200));
        let left = work_area.left + (work_w - vis_w) / 2;
        let top = work_area.top + ((work_h - vis_h) / 2).max(24);
        (RectI::from_xywh(left, top, vis_w, vis_h), true)
    } else {
        let left = work_area.left + (work_w - w) / 2;
        let top = work_area.top + (work_h - h) / 2;
        (RectI::from_xywh(left, top, w, h), false)
    }
}

/// 启动任意非模态编辑会话的底层公共宿主激活流程（统一复用于 Pin / StandaloneSidecar / StandaloneImage）。
fn launch_modeless_overlay_session(
    target: ModelessEditTarget,
    canvas_rect: RectI,
    clean_base: ImageBuf,
    existing_elements: Vec<MarkupElement>,
    use_long_canvas: bool,
    toast_hint: Option<String>,
) -> Result<(), String> {
    let Some(_guard) = ReentrancyGuard::try_enter() else {
        return Ok(());
    };
    let hinst = ensure_capture_class_registered()?;
    RECORDING_MODE_FLAG.store(false, Ordering::Release);
    let pin_id = target.pin_id().unwrap_or(0);
    MODELESS_PIN_ID.store(pin_id, Ordering::Release);

    let bounds = full_virtual_screen_rect();
    let topology = enumerate_monitor_topology(bounds);

    // 非模态独立标注（拼图进标注 / 长图进标注 / 贴图按 E / 剪贴板重标注）与常规截图同构启用
    // DirectComposition 硬件透明直通 (DXGI_ALPHA_MODE_PREMULTIPLIED)，彻底消灭 4K 30MB/帧 CPU Layered 拷帧；
    // 若运行环境不支持 DComp 或协商失败，则自动无感回退 LayeredPresenter。
    let prefer_dcomp = crate::dcomp_presenter::DCompPresenter::should_prefer_dcomp();
    let transparent_per_pixel = resolve_capture_transparent_per_pixel(false, true);
    let mut cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, prefer_dcomp)?;
    DCOMP_PRESENTED_ONCE.with(|c| c.set(false));
    LAYERED_PRESENTED_ONCE.with(|c| c.set(false));
    CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
    NEEDS_RENDER.store(false, Ordering::Release);
    PENDING_FORCE_FULL_DIRTY.with(|c| c.set(false));
    PENDING_DIRTY_RECT.with(|c| *c.borrow_mut() = None);
    crate::capture::live_window::scene_render::clear_toolbar_layout_cache();
    crate::capture::live_window::scene_render::clear_modeless_base_bitmap_cache();
    super::wndproc::reset_modeless_region_cache();
    ensure_presenter_for_capture(cap_hwnd, bounds, transparent_per_pixel);
    let fell_back_to_layered = CAPTURE_PRESENTER.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|p| p.kind() == crate::surface_host::SurfacePresenterKind::LayeredFallback)
    });
    if prefer_dcomp && fell_back_to_layered {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
                cap_hwnd,
            )));
        });
    }

    let (tb_order, tb_hidden) = load_toolbar_custom_config();
    let phys_dpi = topology.physical_dpi_scale_for_rect(canvas_rect.to_rect_f());

    if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
        guard.hwnd_raw = cap_hwnd.0 as usize;
        guard.virtual_bounds = bounds;
        guard.monitor_works = topology.monitor_works.clone();
        guard.monitor_topology = Some(topology);
        guard.toolbar_order = tb_order;
        guard.toolbar_hidden = tb_hidden;
        load_all_capture_prefs_into_overlay(&mut guard, false);
        guard.scene.dpi_scale = phys_dpi.clamp(1.0, 4.0);
        guard.begin_modeless_edit_with_elements(
            target,
            canvas_rect,
            clean_base,
            existing_elements,
            use_long_canvas,
        );
        if let Some(msg) = toast_hint {
            guard.loupe_toast_text = msg;
            guard.loupe_toast_until_ms = now_epoch_ms() + 2400;
        }
    }
    CAPTURE_OVERLAY_ACTIVE.store(true, Ordering::Release);

    INTERACTION_STATE.with(|s| {
        *s.borrow_mut() = CaptureInteractionState::default();
    });
    LAST_SPRING_TICK_MS.with(|c| c.set(now_epoch_ms()));

    render_capture_overlay_frame();
    let downgraded_during_first_frame = prefer_dcomp
        && CAPTURE_PRESENTER.with(|c| {
            c.borrow()
                .as_ref()
                .is_some_and(|p| p.kind() == crate::surface_host::SurfacePresenterKind::LayeredFallback)
        });
    if downgraded_during_first_frame {
        cap_hwnd = create_or_recreate_capture_hwnd(hinst, bounds, false)?;
        super::wndproc::reset_modeless_region_cache();
        CAPTURE_PRESENTER.with(|c| {
            *c.borrow_mut() = Some(UnifiedSurfacePresenter::Layered(LayeredPresenter::new(
                cap_hwnd,
            )));
        });
        if let Ok(mut guard) = CaptureOverlayMultiMonitor::global().lock() {
            guard.hwnd_raw = cap_hwnd.0 as usize;
        }
        render_capture_overlay_frame();
    }
    sync_capture_ime_state(cap_hwnd, false, true);
    super::sync_render_timer(cap_hwnd);

    mark_window_visible(
        "capture_overlay",
        cap_hwnd,
        bounds.width(),
        bounds.height(),
        0,
        now_epoch_ms(),
    );

    unsafe {
        let _ = ShowWindow(cap_hwnd, SW_SHOW);
    }
    let _ = crate::native_win::claim_modal_overlay_foreground(cap_hwnd);
    sync_shortcut_hint_for_current_state();
    Ok(())
}

/// 贴图按 `E` 入口升级：优先走 `prepare_pin_reedit_payload(pin_id)` 恢复未压平 `clean_base_image` 与全部可编辑矢量。
pub fn begin_modeless_pin_edit_from_pin_id(
    pin_id: u64,
    fallback_rect: Option<RectI>,
    fallback_image: Option<ImageBuf>,
) -> Result<(), String> {
    let i18n = OverlayI18n::global();
    if let Some(payload) = prepare_pin_reedit_payload(pin_id) {
        let has_elems = !payload.markup_elements.is_empty();
        let toast = if has_elems {
            i18n.tr(
                "已恢复可编辑矢量图层 · 拖动选区边缘可扩展画布",
                "Editable vector layers restored · Drag edges to expand canvas",
            )
        } else {
            i18n.tr(
                "非模态标注模式 · 拖动选区边缘可扩展画布",
                "Modeless Annotate · Drag edges to expand canvas",
            )
        };
        let work = query_cursor_monitor_work_area();
        let (canvas_rect, use_long) = if payload.requires_long_canvas {
            compute_standalone_canvas_rect(
                payload.clean_base_image.width() as i32,
                payload.clean_base_image.height() as i32,
                work,
                true,
            )
        } else {
            (payload.base_canvas_rect, false)
        };
        let launch_res = launch_modeless_overlay_session(
            ModelessEditTarget::Pin(pin_id),
            canvas_rect,
            payload.clean_base_image,
            payload.markup_elements,
            use_long,
            Some(toast),
        );
        if launch_res.is_err() && pin_id != 0 {
            cancel_modeless_pin_edit(pin_id);
        }
        return launch_res;
    }
    // 回退路径：无贴图注册项时使用调用方传入的图与矩形
    let rect = fallback_rect.ok_or_else(|| format!("pin {pin_id} not found"))?;
    let img = fallback_image.ok_or_else(|| format!("pin {pin_id} missing image"))?;
    let target = if pin_id != 0 {
        ModelessEditTarget::Pin(pin_id)
    } else {
        ModelessEditTarget::StandaloneImage(StandaloneImageSessionMeta::default())
    };
    launch_modeless_overlay_session(target, rect, img, Vec::new(), false, None)
}

/// 剪贴板/文件独立无贴图重标注入口（1:1 复刻 `main:CaptureOverlay::startEditImageFileWithSidecar`）：
/// **绝不在桌面新建临时贴图**！按 Esc 干净退出，确认后写盘 Sidecar + 剪贴板 + 发 `capture.reannotatedImage`。
pub fn begin_standalone_sidecar_edit_live(payload: &Value) -> Result<(), String> {
    let image_path_str = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "editImageWithSidecar missing imagePath".to_string())?;

    let loaded = decode_image_file_wic(image_path_str)
        .ok_or_else(|| format!("failed to decode image file: {image_path_str}"))?;

    let sidecar_dir_override = payload
        .get("sidecarDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let (store, sidecar_dir) = build_sidecar_store(sidecar_dir_override.as_deref());

    let restored = store.restore_clean_pin_from_sidecar(&loaded).ok().flatten();
    let (clean_base, existing_elements, has_sidecar, restored_base_hash) = match restored {
        Some(r) => (
            r.clean_base,
            r.elements,
            true,
            r.base_hash,
        ),
        None => (
            loaded,
            Vec::new(),
            false,
            String::new(),
        ),
    };

    let base_group_key = payload
        .get("baseGroupKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(restored_base_hash);
    let source_clipboard_id = payload.get("sourceClipboardId").and_then(Value::as_u64);
    let replace_same_base = payload
        .get("replaceSameBase")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            store.configured_reannotate_policy() == ReannotateClipboardPolicy::ReplaceBase
        });

    let work = query_cursor_monitor_work_area();
    let (canvas_rect, use_long) = compute_standalone_canvas_rect(
        clean_base.width() as i32,
        clean_base.height() as i32,
        work,
        false,
    );

    let meta = StandaloneSidecarSessionMeta {
        source_image_path: PathBuf::from(image_path_str),
        sidecar_dir,
        base_group_key,
        source_clipboard_id,
        replace_same_base,
    };

    let i18n = OverlayI18n::global();
    let toast = if has_sidecar {
        i18n.tr(
            "已恢复可编辑矢量图层 · 拖动选区边缘可扩展画布",
            "Editable vector layers restored · Drag edges to expand canvas",
        )
    } else {
        i18n.tr(
            "独立重标注模式 · 拖动选区边缘可扩展画布",
            "Standalone Re-annotate · Drag edges to expand canvas",
        )
    };
    launch_modeless_overlay_session(
        ModelessEditTarget::StandaloneSidecar(meta),
        canvas_rect,
        clean_base,
        existing_elements,
        use_long,
        Some(toast),
    )
}

/// 长截图 / 拼图工作台独立标注注册入口（经 `register_standalone_edit_launcher` 自动接通）。
pub fn begin_standalone_image_edit_live(req: StandaloneEditLaunchRequest) -> Result<(), String> {
    let work = if req.anchor_work_area.is_valid() {
        req.anchor_work_area
    } else {
        query_cursor_monitor_work_area()
    };

    // 若携带无损 initial_crop，先行裁切出用户微调的精准范围再进 1:1 标注
    let base_img = if let Some(crop) = req.initial_crop {
        let w = req.image.width() as i32;
        let h = req.image.height() as i32;
        let l = crop.left_col.clamp(0, w.saturating_sub(1));
        let t = crop.top_row.clamp(0, h.saturating_sub(1));
        let r = crop.right_col.clamp(l + 1, w);
        let b = crop.bottom_row.clamp(t + 1, h);
        crate::native_win::crop_image_buf(&req.image, RectI::new(l, t, r, b)).unwrap_or(req.image)
    } else {
        req.image
    };

    let (canvas_rect, use_long) = compute_standalone_canvas_rect(
        base_img.width() as i32,
        base_img.height() as i32,
        work,
        req.prefer_long_canvas,
    );

    let meta = StandaloneImageSessionMeta {
        source_kind: req.source_kind,
        source_app: req.source_app,
        window_title: req.window_title,
        export_format: normalize_capture_format(&req.export_format),
        export_quality: req.export_quality.clamp(1, 100),
        filename_template: req.filename_template,
        save_dir: req.save_dir,
        frame_count: req.frame_count,
    };
    let i18n = OverlayI18n::global();
    let toast = if use_long {
        i18n.tr(
            "1:1 长画布标注模式 · 滚轮上下滚动 · Enter 确认",
            "1:1 Long Canvas Annotate · Scroll to pan · Enter to confirm",
        )
    } else {
        i18n.tr(
            "独立标注模式 · Enter 确认 · Esc 取消",
            "Standalone Annotate · Enter to confirm · Esc to cancel",
        )
    };
    launch_modeless_overlay_session(
        ModelessEditTarget::StandaloneImage(meta),
        canvas_rect,
        base_img,
        Vec::new(),
        use_long,
        Some(toast),
    )
}

/// 构造非模态编辑会话的完整无损产出：`(clean_base, composited, local_elements, sel)`。
pub fn compose_modeless_lossless_output(
    ov: &CaptureOverlayMultiMonitor,
) -> Option<(ImageBuf, ImageBuf, Vec<MarkupElement>, RectI)> {
    let sel = current_selection_rect(ov)?;
    let base = ov.frozen_canvas.as_deref()?;
    let brc = ov.modeless_base_rect.unwrap_or(sel);
    let local_target = RectI::new(0, 0, sel.width(), sel.height());
    let base_origin = PointI::new(brc.left - sel.left, brc.top - sel.top);
    let mut local_elements = ov.document.elements().to_vec();
    for el in &mut local_elements {
        el.translate(-sel.left, -sel.top);
    }
    let out = compose_expanded_output(base, base_origin, local_target, &local_elements)?;
    Some((out.clean_base, out.composited, local_elements, sel))
}

/// 为独立 Sidecar 重标注落盘最新成图 PNG（确保向 P1 发送的 `capture.reannotatedImage` 恒有可读 `imagePath`）。
fn write_reannotated_cache_png(img: &ImageBuf) -> Option<PathBuf> {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let dir = t3k_system::resolve_app_data_directory(&ns)
        .path
        .join("cache")
        .join("reannotate");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("reannotated_{}.png", now_epoch_ms()));
    let bytes = t3k_capture_markup::encode_image_png_default(img).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// 统一构造 `capture.reannotatedImage` 跨进程载荷（严格对齐 P1 `wire-reedit-ipc` 契约）。
pub fn build_reannotated_image_event_payload(
    image_path: &Path,
    base_group_key: &str,
    source_clipboard_id: Option<u64>,
    replace_same_base: bool,
    sidecar_dir: &Path,
    has_sidecar: bool,
    width: u32,
    height: u32,
) -> Value {
    json!({
        "imagePath": image_path.display().to_string(),
        "baseGroupKey": base_group_key,
        "sourceClipboardId": source_clipboard_id,
        "replaceSameBase": replace_same_base,
        "sidecarDir": sidecar_dir.display().to_string(),
        "hasSidecar": has_sidecar,
        "width": width,
        "height": height,
    })
}

/// 将常规或独立截图纳入 `CaptureHistory` 与 `CaptureRegionHistory`（持久化防重启丢记录）。
pub fn record_capture_into_histories(
    img: &ImageBuf,
    sel: RectI,
    saved_path: Option<&Path>,
    source_app: &str,
    window_title: &str,
    record_region: bool,
) {
    let ts_ms = now_epoch_ms();
    if let Ok(mut hist) = CaptureHistory::global().lock() {
        let region = CaptureRegion::new(sel.left, sel.top, sel.width(), sel.height());
        let path_str = saved_path
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        hist.push(
            Arc::new(img.clone()),
            region,
            ts_ms.to_string(),
            path_str,
            source_app.to_string(),
            window_title.to_string(),
        );
    }
    if record_region
        && let Ok(mut rh) = CaptureRegionHistory::global().lock()
        && rh.record(sel, ts_ms as i64)
    {
        let cfg_path = super::prefs_io::resolve_sandbox_config_path();
        let _ = rh.save_to_sandbox_config_file(&cfg_path);
    }
}

/// 提交非模态会话（统一处理 `Pin(id)`、`StandaloneSidecar`、`StandaloneImage` 的全部出口动作）。
pub fn commit_modeless_session(
    action: ModelessCommitAction,
    explicit_save_path: Option<PathBuf>,
) -> bool {
    let snapshot = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .and_then(|mut g| {
            if !g.is_modeless_session() {
                return None;
            }
            // 导出前自动提交正在编辑的内联文本框（空框静默清除）
            super::text_ime::commit_inline_text_edit(&mut g);
            let target = g.modeless_target.clone();
            let lossless = compose_modeless_lossless_output(&g)?;
            let post_composited =
                super::toolbar_dispatch::apply_capture_export_post_effects_pub(&g, lossless.1.clone());
            let baked = g.beauty_shell.enabled || g.scene.corner_radius > 0.5;
            let keep_layers = g.runtime_prefs.keep_editable_layers;
            let copy_to_clip = g.runtime_prefs.copy_to_clipboard;
            let save_to_file = g.runtime_prefs.save_to_file;
            let reannotate_replace =
                g.runtime_prefs.reannotate_clipboard_policy == "replace_base";
            Some((
                target,
                lossless.0,
                post_composited,
                lossless.2,
                lossless.3,
                baked,
                keep_layers,
                copy_to_clip,
                save_to_file,
                reannotate_replace,
            ))
        });

    let Some((
        target,
        clean_base,
        final_img,
        local_elements,
        sel,
        baked,
        keep_layers,
        copy_to_clip,
        save_to_file,
        reannotate_replace,
    )) = snapshot
    else {
        return false;
    };

    close_capture_overlay_with_reason("commit");
    let i18n = OverlayI18n::global();

    match target {
        ModelessEditTarget::None => false,
        ModelessEditTarget::Pin(pin_id) => {
            let (out_clean, out_elems) = if baked {
                (final_img.clone(), Vec::new())
            } else {
                (clean_base.clone(), local_elements.clone())
            };
            let _ = apply_edited_markup(
                pin_id,
                out_clean,
                Some(final_img.clone()),
                out_elems,
                Some(sel),
            );
            let want_copy = matches!(action, ModelessCommitAction::Copy)
                || (matches!(action, ModelessCommitAction::Confirm) && copy_to_clip);
            let want_save = matches!(
                action,
                ModelessCommitAction::QuickSave | ModelessCommitAction::SaveAs
            );
            let mut saved_path: Option<PathBuf> = None;
            if want_save {
                if let Some(p) = explicit_save_path {
                    if let Ok(bytes) = encode_image_for_path_with_quality(&final_img, &p, 92)
                        && std::fs::write(&p, bytes).is_ok()
                    {
                        saved_path = Some(p);
                    }
                } else {
                    let cfg = CaptureExportConfig::load_current();
                    saved_path = save_image_with_export_config(
                        &final_img,
                        &cfg,
                        "Tools3000_Pin",
                    )
                    .ok();
                }
                if saved_path.is_some() {
                    emit_overlay_completion_toast(&i18n.tr("贴图已保存", "Pin saved"), sel);
                }
            }
            if want_copy {
                let copied = write_image_to_clipboard_dib(&final_img);
                if matches!(action, ModelessCommitAction::Copy) {
                    emit_overlay_completion_toast(
                        &if copied {
                            i18n.tr("已复制编辑后的贴图到剪贴板", "Copied edited pin to clipboard")
                        } else {
                            i18n.tr("复制到剪贴板失败", "Failed to copy to clipboard")
                        },
                        sel,
                    );
                }
            }
            if keep_layers && !baked && !local_elements.is_empty() {
                let store = create_pin_sidecar_store();
                let _ = save_pin_sidecar_with_store(&store, &final_img, &clean_base, &local_elements);
            }
            record_capture_into_histories(&final_img, sel, saved_path.as_deref(), "Tools3000", "Pin", false);
            true
        }
        ModelessEditTarget::StandaloneSidecar(meta) => {
            let (store, sidecar_dir) = build_sidecar_store(Some(&meta.sidecar_dir));
            let sidecar_res = if keep_layers && !baked && !local_elements.is_empty() {
                save_pin_sidecar_with_store(&store, &final_img, &clean_base, &local_elements)
            } else {
                None
            };
            let has_sidecar = sidecar_res.as_ref().is_some_and(|r| r.saved);
            let base_key = sidecar_res
                .as_ref()
                .map(|r| r.base_hash.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| meta.base_group_key.clone());

            let mut saved_path: Option<PathBuf> = None;
            let want_save = matches!(
                action,
                ModelessCommitAction::QuickSave | ModelessCommitAction::SaveAs
            ) || (matches!(action, ModelessCommitAction::Confirm) && save_to_file);
            if want_save {
                if let Some(p) = explicit_save_path {
                    if let Ok(bytes) = encode_image_for_path_with_quality(&final_img, &p, 92)
                        && std::fs::write(&p, bytes).is_ok()
                    {
                        saved_path = Some(p);
                    }
                } else {
                    let cfg = CaptureExportConfig::load_current();
                    saved_path = save_image_with_export_config(
                        &final_img,
                        &cfg,
                        "Tools3000_Reannotated",
                    )
                    .ok();
                }
            }

            let event_path = saved_path
                .clone()
                .or_else(|| write_reannotated_cache_png(&final_img))
                .unwrap_or_else(|| meta.source_image_path.clone());
            // 先通知 P1 `capture.reannotatedImage` 注册剪贴板防重 bypass 与原地替换，再写系统剪贴板
            let _ = reannotate_replace;
            let replace_flag = meta.replace_same_base;
            if OverlayIpcClient::global().has_pipe_session() {
                let payload = build_reannotated_image_event_payload(
                    &event_path,
                    &base_key,
                    meta.source_clipboard_id,
                    replace_flag,
                    &sidecar_dir,
                    has_sidecar,
                    final_img.width(),
                    final_img.height(),
                );
                let _ = OverlayIpcClient::global().notify_host("capture.reannotatedImage", payload);
            }

            let want_copy = matches!(
                action,
                ModelessCommitAction::Copy | ModelessCommitAction::Confirm | ModelessCommitAction::Pin
            );
            if want_copy {
                let _ = write_image_to_clipboard_dib(&final_img);
            }
            if matches!(action, ModelessCommitAction::Pin) {
                let _ = create_pin_from_image(
                    None,
                    final_img.clone(),
                    sel,
                    String::new(),
                    format!("sc_{}", now_epoch_ms()),
                    true,
                );
            }
            emit_overlay_completion_toast(
                &i18n.tr("重新标注已更新到剪贴板", "Re-annotated image updated"),
                sel,
            );
            record_capture_into_histories(
                &final_img,
                sel,
                saved_path.as_deref(),
                "Tools3000",
                "Reannotate",
                false,
            );
            true
        }
        ModelessEditTarget::StandaloneImage(meta) => {
            let mut saved_path: Option<PathBuf> = None;
            let want_save = matches!(
                action,
                ModelessCommitAction::QuickSave | ModelessCommitAction::SaveAs
            ) || (matches!(action, ModelessCommitAction::Confirm) && save_to_file);
            let want_copy = matches!(action, ModelessCommitAction::Copy)
                || (matches!(action, ModelessCommitAction::Confirm) && copy_to_clip);

            if want_save {
                if let Some(p) = explicit_save_path {
                    if let Ok(bytes) = encode_image_for_path_with_quality(
                        &final_img,
                        &p,
                        meta.export_quality,
                    ) && std::fs::write(&p, bytes).is_ok()
                    {
                        saved_path = Some(p);
                    }
                } else {
                    let dir = meta
                        .save_dir
                        .clone()
                        .unwrap_or_else(resolve_capture_save_dir);
                    let _ = std::fs::create_dir_all(&dir);
                    let fname = format_capture_export_filename(
                        &meta.filename_template,
                        meta.source_kind.default_filename_prefix(),
                        &meta.export_format,
                        final_img.width(),
                        final_img.height(),
                        None,
                    );
                    let dst = resolve_non_colliding_path(&dir, &fname);
                    if let Ok(bytes) = encode_image_for_path_with_quality(
                        &final_img,
                        &dst,
                        meta.export_quality,
                    ) && std::fs::write(&dst, bytes).is_ok()
                    {
                        saved_path = Some(dst);
                    }
                }
            }
            let copied = if want_copy {
                write_image_to_clipboard_dib(&final_img)
            } else {
                false
            };
            if copied {
                notify_clipboard_image_copied_if_png(
                    saved_path.as_deref(),
                    copied,
                    &meta.source_app,
                );
            }
            if matches!(action, ModelessCommitAction::Pin) {
                let _ = create_pin_from_image(
                    None,
                    final_img.clone(),
                    sel,
                    String::new(),
                    format!("sc_{}", now_epoch_ms()),
                    true,
                );
            }
            if keep_layers && !baked && !local_elements.is_empty() {
                let store = create_pin_sidecar_store();
                let _ = save_pin_sidecar_with_store(&store, &final_img, &clean_base, &local_elements);
            }
            let toast_msg = if matches!(action, ModelessCommitAction::Pin) {
                i18n.tr("已贴图到桌面", "Pinned to desktop")
            } else if saved_path.is_some() && copied {
                i18n.tr("已保存并复制到剪贴板", "Saved and copied to clipboard")
            } else if saved_path.is_some() {
                i18n.tr("图片已保存", "Image saved")
            } else {
                i18n.tr("已复制到剪贴板", "Copied to clipboard")
            };
            emit_overlay_completion_toast(&toast_msg, sel);
            record_capture_into_histories(
                &final_img,
                sel,
                saved_path.as_deref(),
                &meta.source_app,
                &meta.window_title,
                false,
            );
            true
        }
    }
}

/// 取消当前非模态编辑会话：仅当目标是 `Pin(pin_id)` 时恢复贴图显示，独立会话绝不触碰贴图池！
pub fn cancel_modeless_session_if_any() {
    let target = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .map(|g| g.modeless_target.clone())
        .unwrap_or(ModelessEditTarget::None);
    close_capture_overlay_with_reason("cancel");
    if let ModelessEditTarget::Pin(pin_id) = target {
        cancel_modeless_pin_edit(pin_id);
    }
}

/// IPC `("capture", "editImageWithSidecar")` 统一入口（供 `ipc_dispatch.rs` 单行调用，严控行数）。
pub fn handle_ipc_edit_image_with_sidecar(payload: &Value) {
    if let Some(pin_id) = payload.get("pinId").and_then(Value::as_u64).filter(|&id| id != 0) {
        let dir_override = payload
            .get("sidecarDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let (store, _) = build_sidecar_store(dir_override.as_deref());
        // restore_pin_sidecar_for_f3 已在 Sub-wave 1A 自动写回 PinHostInstance
        let _ = restore_pin_sidecar_for_f3(&store, pin_id);
        if let Err(err) = begin_modeless_pin_edit_from_pin_id(pin_id, None, None) {
            t3k_logging::t3k_warn!("P3 editImageWithSidecar(pinId={pin_id}) failed: {err}");
        }
        return;
    }

    if payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        if let Err(err) = begin_standalone_sidecar_edit_live(payload) {
            t3k_logging::t3k_warn!("P3 standalone sidecar re-annotate failed: {err}");
        }
        return;
    }

    let _ = super::show_capture_overlay_live_for_role(false, false);
}

/// IPC `("capture", "toolbarConfigChanged")` 跨进程实时热刷入口（供 `ipc_dispatch.rs` 单行调用）。
pub fn handle_ipc_toolbar_config_changed(payload: &Value) {
    crate::capture_visibility::apply_from_ipc_payload(payload);
    let active = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .is_some_and(|mut g| {
            apply_toolbar_config_changed_payload(&mut g, payload);
            g.active && g.scene.mode == OverlayModeKind::Screenshot
        });
    if active {
        render_capture_overlay_frame();
        sync_shortcut_hint_for_current_state();
    }
}
