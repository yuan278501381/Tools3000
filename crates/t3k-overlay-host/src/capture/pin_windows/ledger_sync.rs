//! P1 `OverlaySessionLedger` <-> P3 贴图双向同步与 50ms 零丢帧原地重建 (`pin_windows/ledger_sync.rs`)。

use std::collections::VecDeque;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use std::time::Instant;

use serde_json::{Value, json};
use t3k_capture_pin::{PinSessionRecord as DiskPinSessionRecord, PinSessionStore};
use t3k_graphics::RectI;
use t3k_ipc::{FrameShmHeader, SharedMemoryMapping};
use t3k_logging::t3k_warn;
use t3k_system::encode_base64;

use super::{
    NEXT_PIN_ID, PinHostDefaults, PinHostInstance, build_pin_host_instance_with_defaults,
    pin_registry,
};
use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
#[allow(unused_imports)]
use crate::capture::pin_window_native::{
    PinBatchRestoreCtx, note_and_group::sync_pin_note_caption_window_fast_batch_ctx,
    refresh_global_group_bar_window_fast, register_hwnd_pin_ids_batch, sync_pin_main_window_fast,
    sync_pin_main_window_fast_batch_ctx,
    translate_bar::sync_pin_translate_bar_window_fast_batch_ctx,
};
use crate::capture::pin_windows::query_work_area_for_rect;
use crate::surface_host::mark_layered_windows_visible_batch;
use crate::ipc_client::OverlayIpcClient;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{load_sandbox_config, now_epoch_ms};
use crate::theme_sync::OverlayThemeHub;

const METADATA_SYNC_THROTTLE_MS: u64 = 120;
const PIN_UPSERT_INLINE_B64_LIMIT_BYTES: usize = 2 * 1024 * 1024;
const MAX_STAGING_SHM_SLOTS: usize = 32;
const STAGING_SHM_TTL: Duration = Duration::from_secs(15);

static NEXT_STAGING_SHM_SEQ: AtomicU64 = AtomicU64::new(1);

struct StagingShmEntry {
    shm_name: String,
    _mapping: SharedMemoryMapping,
    created_at: Instant,
}

fn staging_shm_pool() -> &'static Mutex<VecDeque<StagingShmEntry>> {
    static POOL: OnceLock<Mutex<VecDeque<StagingShmEntry>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_STAGING_SHM_SLOTS)))
}

/// 收到 P1 回传 `pin.shmSynced` 后按 `stagingShmName` 精准释放跨进程在途共享内存句柄。
#[allow(dead_code)]
pub fn release_pin_staging_shm(staging_shm_name: &str) {
    let trimmed = staging_shm_name.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(mut pool) = staging_shm_pool().lock() {
        pool.retain(|entry| entry.shm_name != trimmed);
    }
}

fn resolve_runtime_namespace() -> String {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--namespace"
            && let Some(val) = args.next()
            && !val.trim().is_empty()
        {
            return val;
        }
    }
    std::env::var("TOOLS3000_RUNTIME_NS")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Tools3000".to_string())
}

#[inline]
pub(crate) fn should_use_staging_shm_for_bgra(byte_len: usize) -> bool {
    byte_len > PIN_UPSERT_INLINE_B64_LIMIT_BYTES
}

pub(crate) fn write_pin_staging_shm(
    pin_id: u64,
    width: u32,
    height: u32,
    stride: u32,
    dpi: u32,
    pixels: &[u8],
) -> Result<String, String> {
    let expected = (stride as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "staging SHM pixel byte size overflow".to_string())?;
    if expected == 0 || pixels.len() < expected {
        return Err(format!(
            "staging SHM pixel buffer mismatch: expected={expected}, got={}",
            pixels.len()
        ));
    }
    let total = size_of::<FrameShmHeader>()
        .checked_add(expected)
        .ok_or_else(|| "staging SHM total byte size overflow".to_string())?;

    let ns = resolve_runtime_namespace();
    let pid = std::process::id();
    let seq = NEXT_STAGING_SHM_SEQ.fetch_add(1, Ordering::Relaxed);
    let shm_name = format!("Local\\{ns}_pin_stage_{pid}_{pin_id}_{seq}");

    let mut mapping = SharedMemoryMapping::create_named_rw_exclusive(&shm_name, total)
        .map_err(|e| format!("create_named_rw_exclusive({shm_name}) failed: {e}"))?;
    let base = mapping
        .as_mut_ptr()
        .ok_or_else(|| format!("staging SHM null pointer for {shm_name}"))?;
    unsafe {
        let hdr = &mut *(base as *mut FrameShmHeader);
        hdr.init_bgra(width, height, stride, dpi.max(96), dpi.max(96), 0);
        let dst = base.add(size_of::<FrameShmHeader>());
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), dst, expected);
    }

    let now = Instant::now();
    let mut pool = staging_shm_pool().lock().unwrap_or_else(|p| p.into_inner());
    pool.retain(|entry| now.duration_since(entry.created_at) < STAGING_SHM_TTL);
    while pool.len() >= MAX_STAGING_SHM_SLOTS {
        pool.pop_front();
    }
    pool.push_back(StagingShmEntry {
        shm_name: shm_name.clone(),
        _mapping: mapping,
        created_at: now,
    });

    Ok(shm_name)
}

#[inline]
fn translate_mode_str(mode: InPlaceTranslateMode) -> &'static str {
    match mode {
        InPlaceTranslateMode::Source => "source",
        InPlaceTranslateMode::Translated => "translated",
        InPlaceTranslateMode::Bilingual => "bilingual",
    }
}

#[inline]
fn parse_translate_mode(raw: &str) -> InPlaceTranslateMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "source" => InPlaceTranslateMode::Source,
        "bilingual" => InPlaceTranslateMode::Bilingual,
        _ => InPlaceTranslateMode::Translated,
    }
}

/// 通知 P1 将新建/更新的贴图 BGRA 像素上账至 `OverlaySessionLedger` 持久化 SHM，并同步扩展变换/翻译字段。
///
/// 大图（`> 2 MiB`，例如 4K `3840x2160` BGRA 33.18 MB）改走命名 `FrameShmHeader` 暂存段 `stagingShmName`，
/// 避免 `encode_base64` 膨胀越过 `FrameLimit::Ui32MiB`（32 MiB）导致管道断连。
pub fn notify_host_upsert_pin_bgra(inst: &PinHostInstance) {
    if !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let w = inst.image.width();
    let h = inst.image.height();
    let stride = inst.image.stride() as u32;
    let raw_bytes = inst.image.as_bytes();

    let mut payload = json!({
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
        "clipboardItemId": inst.clipboard_item_id,
        "contentHash": inst.content_hash,
        "width": w,
        "height": h,
        "stride": stride,
        "colorProfileCrc": 0u32,
    });

    if should_use_staging_shm_for_bgra(raw_bytes.len()) {
        match write_pin_staging_shm(inst.pin_id, w, h, stride, inst.dpi, raw_bytes) {
            Ok(shm_name) => {
                payload["stagingShmName"] = json!(shm_name);
            }
            Err(err) => {
                t3k_warn!(
                    "pin {} staging SHM failed ({} bytes), skip oversized IPC frame: {err}",
                    inst.pin_id,
                    raw_bytes.len()
                );
                return;
            }
        }
    } else {
        payload["bgraBase64"] = json!(encode_base64(raw_bytes));
    }

    let _ = OverlayIpcClient::global().notify_host("pin.upsertBgraFrame", payload);
    if inst.rotation_deg != 0
        || inst.flip_h
        || inst.flip_v
        || inst.grayscale
        || inst.inverted
        || inst.translate_bar.visible
    {
        notify_host_update_pin_metadata(inst, true);
    }
}

/// 经防抖/节流发送轻量 `pin.updateMetadata` 同步 P1 账本（不重传 BGRA 像素）。
pub fn notify_host_update_pin_metadata(inst: &PinHostInstance, force: bool) {
    if !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let tr_mode = if inst.translate_bar.visible || !inst.translate_state.translated_lines.is_empty()
    {
        translate_mode_str(inst.translate_state.mode)
    } else {
        ""
    };
    let tr_lang = if !inst.translate_bar.target_lang.is_empty() {
        inst.translate_bar.target_lang.as_str()
    } else {
        inst.translate_state.target_lang.as_str()
    };

    if !force {
        let now = now_epoch_ms();
        if inst.last_metadata_sync_ms != 0
            && now.saturating_sub(inst.last_metadata_sync_ms) < METADATA_SYNC_THROTTLE_MS
        {
            return;
        }
    }

    let _ = OverlayIpcClient::global().notify_host(
        "pin.updateMetadata",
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
            "clipboardItemId": inst.clipboard_item_id,
            "contentHash": inst.content_hash,
            "rotationDeg": inst.rotation_deg,
            "flipH": inst.flip_h,
            "flipV": inst.flip_v,
            "grayscale": inst.grayscale,
            "inverted": inst.inverted,
            "translateMode": tr_mode,
            "translateTargetLang": tr_lang
        }),
    );
}

/// 辅助：在持有可变实例引用的热路径触发节流上账并更新时间戳。
pub(crate) fn sync_pin_metadata_throttled(inst: &mut PinHostInstance, force: bool) {
    let now = now_epoch_ms();
    if !force
        && inst.last_metadata_sync_ms != 0
        && now.saturating_sub(inst.last_metadata_sync_ms) < METADATA_SYNC_THROTTLE_MS
    {
        inst.metadata_dirty = true;
        return;
    }
    inst.last_metadata_sync_ms = now;
    inst.metadata_dirty = false;
    notify_host_update_pin_metadata(inst, true);
}

/// 收到 `overlay.restoreLedger` 后 0 磁盘 PNG 解码批量原地重建真实贴图 HWND（`SWP_NOACTIVATE` 不抢焦，耗时 `< 50ms`）。
pub fn apply_restored_pins_from_ledger(entries: &[RestoredPinEntry]) {
    if entries.is_empty() {
        let _ = PinHostDefaults::load_once();
        let _ = PinBatchRestoreCtx::new(0);
        let _ = crate::native_win::compute_effective_ui_scale_for_point((0, 0));
        return;
    }
    let defaults = PinHostDefaults::load_once();
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let mut batch_ctx = PinBatchRestoreCtx::new(entries.len()).ok();
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    if !reg.global_group_bar.mode_initialized {
        reg.global_group_bar.mode = defaults.group_bar_mode;
        reg.global_group_bar.mode_initialized = true;
    }

    let mut cached_work: Option<(t3k_graphics::RectI, t3k_graphics::RectI)> = None;
    let mut visible_tags = Vec::with_capacity(entries.len());
    for entry in entries {
        let rec = &entry.record;
        NEXT_PIN_ID.fetch_max(rec.pin_id.saturating_add(1), Ordering::AcqRel);
        let rect = rec.rect.to_rect_i();
        let existing_hwnd = reg
            .instances
            .get(&rec.pin_id)
            .map(|old| old.hwnd_raw)
            .unwrap_or(0);
        let mut inst = build_pin_host_instance_with_defaults(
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
            &defaults,
        );
        inst.hwnd_raw = existing_hwnd;
        inst.clipboard_item_id = rec.clipboard_item_id;
        inst.content_hash = rec.content_hash.clone();
        inst.rotation_deg = rec.rotation_deg.rem_euclid(360);
        inst.flip_h = rec.flip_h;
        inst.flip_v = rec.flip_v;
        inst.grayscale = rec.grayscale;
        inst.inverted = rec.inverted;
        if !rec.translate_target_lang.is_empty() {
            inst.translate_bar.target_lang = rec.translate_target_lang.clone();
            inst.translate_state.target_lang = rec.translate_target_lang.clone();
        }
        if !rec.translate_mode.is_empty() {
            inst.translate_state.mode = parse_translate_mode(&rec.translate_mode);
            let show_tr = !matches!(inst.translate_state.mode, InPlaceTranslateMode::Source);
            inst.translate_bar.showing_translation = show_tr;
            inst.translate_bar.visible = show_tr;
        }
        if inst.rotation_deg != 0 || inst.flip_h || inst.flip_v || inst.grayscale || inst.inverted {
            inst.rebuild_transformed_cache();
        }
        if rec.collapsed {
            inst.border_chrome.visible = false;
            let uw = ((inst.base_width.max(1) as f32) * rec.zoom_scale.max(0.05))
                .round()
                .max(40.0) as i32;
            let uh = ((inst.base_height.max(1) as f32) * rec.zoom_scale.max(0.05))
                .round()
                .max(40.0) as i32;
            let cx = rect.left + rect.width() / 2;
            let cy = rect.top + rect.height() / 2;
            inst.unfolded_rect = Some(RectI::from_xywh(cx - uw / 2, cy - uh / 2, uw, uh));
        }
        let main_res = if let Some(ctx) = batch_ctx.as_mut() {
            sync_pin_main_window_fast_batch_ctx(&mut inst, ctx)
        } else {
            Err("batch ctx init failed".to_string())
        };
        if let Err(err) = main_res {
            t3k_warn!("restore pin {} HWND failed: {err}", rec.pin_id);
        } else if !inst.all_hidden {
            visible_tags.push(format!("pin_{}", rec.pin_id));
        }
        let need_note = !inst.collapsed
            && inst.note_caption.visible
            && !inst.note_caption.caption.trim().is_empty();
        let need_tr = !inst.collapsed && inst.translate_bar.visible;
        let work_opt = if need_note || need_tr {
            let cx = rect.left + rect.width() / 2;
            let cy = rect.top + rect.height() / 2;
            let work = if let Some((last_r, last_w)) = cached_work
                && cx >= last_r.left
                && cx < last_r.right
                && cy >= last_r.top
                && cy < last_r.bottom
            {
                last_w
            } else {
                let w = query_work_area_for_rect(rect);
                cached_work = Some((w, w));
                w
            };
            Some(work)
        } else {
            None
        };
        if need_note && let Some(ctx) = batch_ctx.as_mut() {
            let _ = sync_pin_note_caption_window_fast_batch_ctx(&mut inst, work_opt, ctx);
        }
        if need_tr && let Some(ctx) = batch_ctx.as_mut() {
            let _ = sync_pin_translate_bar_window_fast_batch_ctx(&mut inst, work_opt, ctx);
        }
        reg.instances.insert(rec.pin_id, inst);
    }
    drop(reg);
    if let Some(ctx) = batch_ctx.as_ref() {
        register_hwnd_pin_ids_batch(&ctx.hwnd_pins);
    }
    if !visible_tags.is_empty() {
        mark_layered_windows_visible_batch(&visible_tags, now_epoch_ms());
    }
    refresh_global_group_bar_window_fast();
}

/// 查询当前配置是否启用开机/启动恢复贴图 (`/capture/restorePinsOnStartup`, 默认 `true`)。
#[allow(dead_code)]
pub fn is_restore_pins_on_startup_enabled() -> bool {
    load_sandbox_config()
        .get("capture")
        .and_then(|c| c.get("restorePinsOnStartup"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// 将 P3 当前活跃贴图实例直接原子持久化至 `PinSessionStore`。
#[allow(dead_code)]
pub fn save_live_pins_to_session_store(session_dir: &Path) -> Result<usize, String> {
    let entries: Vec<(DiskPinSessionRecord, t3k_graphics::ImageBuf)> = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let active_filter = reg.global_group_bar.active_filter;
        let all_hidden = reg.all_hidden_flag;
        let mut out = Vec::with_capacity(reg.instances.len());
        for inst in reg.instances.values_mut() {
            inst.ensure_hot_image_materialized();
            let tr_mode = if inst.translate_bar.visible
                || !inst.translate_state.translated_lines.is_empty()
            {
                translate_mode_str(inst.translate_state.mode).to_string()
            } else {
                String::new()
            };
            let tr_lang = if !inst.translate_bar.target_lang.is_empty() {
                inst.translate_bar.target_lang.clone()
            } else {
                inst.translate_state.target_lang.clone()
            };
            let rec = DiskPinSessionRecord {
                id: inst.pin_id.to_string(),
                media_file: String::new(),
                rect: inst.rect,
                orig_width: inst.image.width(),
                orig_height: inst.image.height(),
                scale: inst.zoom_scale,
                opacity: inst.opacity,
                group_id: inst.group_id.trim().parse::<i32>().unwrap_or(0),
                collapsed: inst.collapsed,
                always_on_top: inst.always_on_top,
                click_through: inst.click_through,
                show_shadow: inst.border_chrome.show_shadow,
                show_border: inst.border_chrome.show_border,
                inverted: inst.inverted,
                grayscale: inst.grayscale,
                note: inst.note_caption.caption.clone(),
                source_text: inst.pinned_source_text.clone(),
                dpi: inst.dpi,
                locked: inst.locked,
                sidecar_key: inst.sidecar_key.clone(),
                clipboard_item_id: inst.clipboard_item_id,
                content_hash: inst.content_hash.clone(),
                rotation_deg: inst.rotation_deg,
                flip_h: inst.flip_h,
                flip_v: inst.flip_v,
                translate_mode: tr_mode,
                translate_target_lang: tr_lang,
            };
            out.push((rec, inst.image.clone()));
        }
        let _ = (active_filter, all_hidden);
        out
    };
    let (active_filter, all_hidden) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        (reg.global_group_bar.active_filter, reg.all_hidden_flag)
    };
    PinSessionStore::new(session_dir.to_path_buf()).save_session_entries(
        &entries,
        active_filter,
        all_hidden,
    )
}

/// 从指定 `PinSessionStore` 目录加载会话（遵循 `/capture/restorePinsOnStartup` 开关）并重建桌面贴图。
#[allow(dead_code)]
pub fn restore_pins_from_session_store(
    session_dir: &Path,
    monitor_work_areas: &[RectI],
    primary_work_area: RectI,
) -> Result<usize, String> {
    if !is_restore_pins_on_startup_enabled() {
        return Ok(0);
    }
    let store = PinSessionStore::new(session_dir.to_path_buf());
    let Some(loaded) = store.load_session(monitor_work_areas, primary_work_area)? else {
        return Ok(0);
    };
    let items = loaded.items;
    if items.is_empty() {
        return Ok(0);
    }
    let mut next_id = NEXT_PIN_ID.load(Ordering::Acquire).max(100);
    let mut restored_entries = Vec::with_capacity(items.len());
    for (rec, img) in items {
        let pin_id = rec
            .id
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&v| v != 0)
            .unwrap_or_else(|| {
                let id = next_id;
                next_id = next_id.saturating_add(1);
                id
            });
        next_id = next_id.max(pin_id.saturating_add(1));
        restored_entries.push(RestoredPinEntry {
            record: LedgerPinRecord {
                pin_id,
                rect: LedgerRectDto {
                    x: rec.rect.left,
                    y: rec.rect.top,
                    width: rec.rect.width().max(1),
                    height: rec.rect.height().max(1),
                },
                dpi: rec.dpi.max(96),
                opacity: rec.opacity,
                zoom_scale: rec.scale,
                collapsed: rec.collapsed,
                locked: rec.locked,
                click_through: rec.click_through,
                group_id: if rec.group_id > 0 {
                    rec.group_id.to_string()
                } else {
                    String::new()
                },
                note_text: rec.note,
                shm_mapping_name: String::new(),
                sidecar_key: rec.sidecar_key,
                width: img.width(),
                height: img.height(),
                stride: img.stride() as u32,
                color_profile_crc: 0,
                rotation_deg: rec.rotation_deg,
                flip_h: rec.flip_h,
                flip_v: rec.flip_v,
                grayscale: rec.grayscale,
                inverted: rec.inverted,
                translate_mode: rec.translate_mode,
                translate_target_lang: rec.translate_target_lang,
                clipboard_item_id: rec.clipboard_item_id,
                content_hash: rec.content_hash,
            },
            image: img,
            no_activate: true,
        });
    }
    let count = restored_entries.len();
    apply_restored_pins_from_ledger(&restored_entries);
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_shm_write_and_header_offset_readback_and_pool_bounds() {
        assert!(!should_use_staging_shm_for_bgra(1024 * 1024));
        assert!(should_use_staging_shm_for_bgra(3840 * 2160 * 4));
        staging_shm_pool().lock().unwrap().clear();

        let w = 640u32;
        let h = 480u32;
        let stride = w * 4;
        let byte_len = (stride * h) as usize;
        let mut pixels = vec![0u8; byte_len];
        for (i, b) in pixels.iter_mut().enumerate() {
            *b = ((i * 13 + 7) & 0xFF) as u8;
        }

        let shm_name =
            write_pin_staging_shm(99_001, w, h, stride, 144, &pixels).expect("write staging shm");
        let total = size_of::<FrameShmHeader>() + byte_len;
        let opened = SharedMemoryMapping::open_named(&shm_name, total, false)
            .expect("open_named staging shm");
        let ptr = opened.as_ptr();
        let hdr = unsafe { &*(ptr as *const FrameShmHeader) };
        assert_eq!(hdr.width, w);
        assert_eq!(hdr.height, h);
        assert_eq!(hdr.stride, stride);
        assert!(u64::from(hdr.payload_bytes) >= byte_len as u64);

        let mut readback = vec![0u8; byte_len];
        unsafe {
            std::ptr::copy_nonoverlapping(
                ptr.add(size_of::<FrameShmHeader>()),
                readback.as_mut_ptr(),
                byte_len,
            );
        }
        assert_eq!(readback, pixels);

        // 1) 突发 8 个不同 pin_id 均保留在池内（槽 0 未被提前淘汰）
        let tiny = vec![42u8; 64];
        let mut burst_names = Vec::new();
        for pid in 99_002..=99_009 {
            let n = write_pin_staging_shm(pid, 4, 4, 16, 96, &tiny).expect("burst pool insert");
            burst_names.push(n);
        }
        {
            let pool = staging_shm_pool().lock().unwrap();
            assert!(pool.iter().any(|e| e.shm_name == shm_name));
            for n in &burst_names {
                assert!(pool.iter().any(|e| &e.shm_name == n));
            }
            assert_eq!(pool.len(), 9);
        }

        // 2) 同 pin_id 连续两次写入均保留各自 seq 槽位
        let s1 = write_pin_staging_shm(99_010, 4, 4, 16, 96, &tiny).expect("same pin seq1");
        let s2 = write_pin_staging_shm(99_010, 4, 4, 16, 96, &tiny).expect("same pin seq2");
        assert_ne!(s1, s2);
        {
            let pool = staging_shm_pool().lock().unwrap();
            assert!(pool.iter().any(|e| e.shm_name == s1));
            assert!(pool.iter().any(|e| e.shm_name == s2));
        }

        // 3) release_pin_staging_shm 精准释放对应槽位
        release_pin_staging_shm(&s1);
        {
            let pool = staging_shm_pool().lock().unwrap();
            assert!(!pool.iter().any(|e| e.shm_name == s1));
            assert!(pool.iter().any(|e| e.shm_name == s2));
        }

        // 4) 超出 32 条上限兜底裁剪，严格稳定在 MAX_STAGING_SHM_SLOTS (32)
        for pid in 99_100..99_140 {
            let _ = write_pin_staging_shm(pid, 4, 4, 16, 96, &tiny).expect("cap insert");
        }
        assert_eq!(staging_shm_pool().lock().unwrap().len(), MAX_STAGING_SHM_SLOTS);
        staging_shm_pool().lock().unwrap().clear();
    }
}
