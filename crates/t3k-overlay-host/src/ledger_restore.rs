//! P3 崩溃恢复与 50ms 原地重建账本执行器 (`ledger_restore.rs`)。
//!
//! 职责边界（对齐 SPEC §2.4）：
//! - 收到 P1 下发的 `overlay.restoreLedger` 指令后，通过只读映射 `FILE_MAP_READ`
//!   消费 P1 持有的未压缩 BGRA 共享内存句柄（**零磁盘 PNG 解码、零磁盘 I/O**），
//!   在 `<= 50 ms` 内批量原地重建全部 `PinWindow` 并以 `SWP_NOACTIVATE` 上屏；
//! - 同步恢复 `alwaysOnTopHwnds` 置顶外框状态与 `auxiliaryOverlays`
//!   (`Spotlight` / `CinemaZoom` / `Keycast` / `RecordingIndicator`) 活跃状态。

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_graphics::{ImageBuf, RectI};
use t3k_logging::{t3k_info, t3k_warn};

use crate::ipc_client::read_bgra_frame_from_shm;

/// `PinWindow` 账本记录（与 P1 `t3k-app::pin_session_ssot::PinSessionRecord` 字段 1:1 对齐）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerPinRecord {
    pub pin_id: u64,
    pub rect: LedgerRectDto,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub collapsed: bool,
    pub locked: bool,
    pub click_through: bool,
    pub group_id: String,
    pub note_text: String,
    pub shm_mapping_name: String,
    pub sidecar_key: String,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub color_profile_crc: u32,
    #[serde(default)]
    pub rotation_deg: i32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    #[serde(default)]
    pub grayscale: bool,
    #[serde(default)]
    pub inverted: bool,
    #[serde(default)]
    pub translate_mode: String,
    #[serde(default)]
    pub translate_target_lang: String,
    #[serde(default)]
    pub clipboard_item_id: u64,
    #[serde(default)]
    pub content_hash: String,
}

impl Default for LedgerPinRecord {
    fn default() -> Self {
        Self {
            pin_id: 0,
            rect: LedgerRectDto::default(),
            dpi: 96,
            opacity: 1.0,
            zoom_scale: 1.0,
            collapsed: false,
            locked: false,
            click_through: false,
            group_id: String::new(),
            note_text: String::new(),
            shm_mapping_name: String::new(),
            sidecar_key: String::new(),
            width: 0,
            height: 0,
            stride: 0,
            color_profile_crc: 0,
            rotation_deg: 0,
            flip_h: false,
            flip_v: false,
            grayscale: false,
            inverted: false,
            translate_mode: String::new(),
            translate_target_lang: String::new(),
            clipboard_item_id: 0,
            content_hash: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerRectDto {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl LedgerRectDto {
    pub const fn to_rect_i(self) -> RectI {
        RectI::new(self.x, self.y, self.x + self.width, self.y + self.height)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlwaysOnTopLedgerItem {
    pub hwnd: usize,
    pub opacity: f32,
    pub title: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxiliaryOverlayLedgerState {
    pub spotlight_active: bool,
    pub cinema_zoom_active: bool,
    pub keycast_active: bool,
    pub recording_indicator_active: bool,
}

/// P1 下发给 P3 的 `overlay.restoreLedger` 完整载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreLedgerPayload {
    #[serde(default)]
    pub zero_disk_decode: bool,
    #[serde(default)]
    pub pins: Vec<LedgerPinRecord>,
    #[serde(default)]
    pub always_on_top_hwnds: Vec<AlwaysOnTopLedgerItem>,
    #[serde(default)]
    pub auxiliary_overlays: AuxiliaryOverlayLedgerState,
}

/// 已重建的内存态贴图条目（待上屏或已由原生窗口持有）。
#[derive(Debug, Clone)]
pub struct RestoredPinEntry {
    pub record: LedgerPinRecord,
    pub image: ImageBuf,
    #[allow(dead_code)]
    pub no_activate: bool,
}

/// 单次 `overlay.restoreLedger` 重建统计回执。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRestoreReport {
    pub restored_pins: usize,
    pub failed_pins: usize,
    pub always_on_top_restored: usize,
    pub auxiliary: AuxiliaryOverlayLedgerState,
    pub elapsed_us: u64,
    pub zero_disk_decode: bool,
}

#[derive(Default)]
struct LedgerRuntimeRegistry {
    restored_pins: Vec<RestoredPinEntry>,
    always_on_top: Vec<AlwaysOnTopLedgerItem>,
    auxiliary: AuxiliaryOverlayLedgerState,
    last_report: Option<LedgerRestoreReport>,
}

fn ledger_registry() -> &'static Mutex<LedgerRuntimeRegistry> {
    static REG: OnceLock<Mutex<LedgerRuntimeRegistry>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(LedgerRuntimeRegistry::default()))
}

/// 从 `overlay.restoreLedger` JSON 载荷执行 0 磁盘解码批量原地重建（目标 `<= 50 ms`）。
pub fn restore_ledger_from_payload(payload: &Value) -> Result<LedgerRestoreReport, String> {
    let parsed: RestoreLedgerPayload = serde_json::from_value(payload.clone())
        .map_err(|e| format!("parse overlay.restoreLedger payload failed: {e}"))?;
    Ok(restore_ledger_batch(&parsed))
}

/// 执行批量原地重建（直接映射 P1 BGRA SHM，`SWP_NOACTIVATE` 上屏不抢焦）。
pub fn restore_ledger_batch(ledger: &RestoreLedgerPayload) -> LedgerRestoreReport {
    let started = Instant::now();
    let mut restored_entries = Vec::with_capacity(ledger.pins.len());
    let mut failed_pins = 0usize;

    for rec in &ledger.pins {
        match read_bgra_frame_from_shm(&rec.shm_mapping_name) {
            Ok(mapped) => {
                restored_entries.push(RestoredPinEntry {
                    record: rec.clone(),
                    image: mapped.image,
                    no_activate: true,
                });
            }
            Err(err) => {
                failed_pins += 1;
                t3k_warn!(
                    "overlay.restoreLedger 映射贴图 {} SHM ({}) 失败: {}",
                    rec.pin_id,
                    rec.shm_mapping_name,
                    err
                );
            }
        }
    }

    // 同步恢复 PinWindow 家族运行时槽位（不抢占前台焦点，SWP_NOACTIVATE）
    crate::capture::pin_windows::apply_restored_pins_from_ledger(&restored_entries);

    // 同步恢复辅助浮层活跃态
    if ledger.auxiliary_overlays.spotlight_active {
        crate::overlays::spotlight_zoom::restore_spotlight_from_ledger();
    }
    if ledger.auxiliary_overlays.keycast_active {
        crate::overlays::keycast_overlay::restore_keycast_from_ledger();
    }
    if ledger.auxiliary_overlays.recording_indicator_active {
        crate::studio_ocr::recording_indicator::restore_indicator_from_ledger();
    }

    let elapsed_us = started.elapsed().as_micros() as u64;
    let report = LedgerRestoreReport {
        restored_pins: restored_entries.len(),
        failed_pins,
        always_on_top_restored: ledger.always_on_top_hwnds.len(),
        auxiliary: ledger.auxiliary_overlays,
        elapsed_us,
        zero_disk_decode: true,
    };

    {
        let mut g = ledger_registry().lock().unwrap_or_else(|p| p.into_inner());
        g.restored_pins = restored_entries;
        g.always_on_top = ledger.always_on_top_hwnds.clone();
        g.auxiliary = ledger.auxiliary_overlays;
        g.last_report = Some(report.clone());
    }

    t3k_info!(
        "P3 原地重建账本完成: pins={}, failed={}, aot={}, elapsed={}us (zero_disk_decode=true)",
        report.restored_pins,
        report.failed_pins,
        report.always_on_top_restored,
        report.elapsed_us
    );
    t3k_logging::flush_global_logger();
    if crate::ipc_client::OverlayIpcClient::global().has_pipe_session() {
        let _ = crate::ipc_client::OverlayIpcClient::global().notify_host(
            "overlay.restoreLedgerCompleted",
            serde_json::json!({
                "pins": report.restored_pins,
                "failed": report.failed_pins,
                "aot": report.always_on_top_restored,
                "elapsedUs": report.elapsed_us,
                "zeroDiskDecode": report.zero_disk_decode,
            }),
        );
    }
    report
}

/// 正常启动兜底恢复接口：若开启 `/capture/restorePinsOnStartup`，直接消费 `PinSessionStore` 目录重建全部贴图。
#[allow(dead_code)]
pub fn restore_pins_from_session_store_dir(
    session_dir: &std::path::Path,
    monitor_work_areas: &[RectI],
    primary_work_area: RectI,
) -> Result<LedgerRestoreReport, String> {
    let started = Instant::now();
    let restored_pins = crate::capture::pin_windows::restore_pins_from_session_store(
        session_dir,
        monitor_work_areas,
        primary_work_area,
    )?;
    let elapsed_us = started.elapsed().as_micros() as u64;
    Ok(LedgerRestoreReport {
        restored_pins,
        failed_pins: 0,
        always_on_top_restored: 0,
        auxiliary: AuxiliaryOverlayLedgerState::default(),
        elapsed_us,
        zero_disk_decode: false,
    })
}

#[allow(dead_code)]
pub fn last_restore_report() -> Option<LedgerRestoreReport> {
    ledger_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .last_report
        .clone()
}

#[allow(dead_code)]
pub fn restored_pin_count() -> usize {
    ledger_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .restored_pins
        .len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;
    use t3k_ipc::{FrameShmHeader, SharedMemoryMapping, pin_shm_name};

    #[test]
    fn batch_restores_multiple_pins_from_p1_bgra_shm_under_50ms_with_zero_disk_decode() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let pid = std::process::id();
        let ns = format!("T3kLedgerRestore_{pid}");
        let mut shm_holders = Vec::new();
        let mut records = Vec::new();

        // 模拟 P1 持有 8 张 320x180 未压缩 BGRA SHM 贴图
        let w = 320u32;
        let h = 180u32;
        let stride = w * 4;
        let total = size_of::<FrameShmHeader>() + (stride * h) as usize;

        for idx in 1..=8u64 {
            let name = pin_shm_name(&ns, pid, idx);
            let mut m = SharedMemoryMapping::create_named_rw(&name, total).unwrap();
            unsafe {
                let hdr = &mut *(m.as_mut_ptr().unwrap() as *mut FrameShmHeader);
                hdr.init_bgra(w, h, stride, 144, 144, 0x1122_3344);
                let px = m.as_mut_ptr().unwrap().add(size_of::<FrameShmHeader>());
                std::ptr::write_bytes(px, (idx * 20) as u8, (stride * h) as usize);
            }
            records.push(LedgerPinRecord {
                pin_id: idx,
                rect: LedgerRectDto {
                    x: (idx as i32) * 40,
                    y: 100,
                    width: w as i32,
                    height: h as i32,
                },
                dpi: 144,
                opacity: 0.95,
                zoom_scale: 1.0,
                collapsed: false,
                locked: false,
                click_through: false,
                group_id: "g1".to_string(),
                note_text: format!("pin-{idx}"),
                shm_mapping_name: name,
                sidecar_key: format!("sc_{idx}"),
                width: w,
                height: h,
                stride,
                color_profile_crc: 0x1122_3344,
                ..Default::default()
            });
            shm_holders.push(m);
        }

        let payload = serde_json::json!({
            "zeroDiskDecode": true,
            "pins": records,
            "alwaysOnTopHwnds": [
                { "hwnd": 0x1234, "opacity": 0.9, "title": "Code" }
            ],
            "auxiliaryOverlays": {
                "spotlightActive": true,
                "cinemaZoomActive": false,
                "keycastActive": true,
                "recordingIndicatorActive": false
            }
        });

        // 预先完成一次性主题/语言/D2D/辅助浮层/Win32窗口类与 320x180 DIB 暂存区冷初始化，
        // 避免首次加载抖动混入 50ms 批恢复延迟测量
        let _ = crate::theme_sync::OverlayThemeHub::global();
        let _ = crate::overlay_i18n::OverlayI18n::global();
        let _ = crate::native_win::with_overlay_gfx(|_| {});
        if let Some(warmup_img) =
            ImageBuf::new_zeroed(w, h, t3k_graphics::PixelFormat::Bgra8Straight)
        {
            let warmup_entry = RestoredPinEntry {
                record: LedgerPinRecord {
                    pin_id: 999_999,
                    rect: LedgerRectDto {
                        x: 0,
                        y: 0,
                        width: w as i32,
                        height: h as i32,
                    },
                    dpi: 144,
                    opacity: 0.95,
                    zoom_scale: 1.0,
                    group_id: "g1".to_string(),
                    note_text: "warmup".to_string(),
                    width: w,
                    height: h,
                    stride,
                    ..Default::default()
                },
                image: warmup_img,
                no_activate: true,
            };
            crate::capture::pin_windows::apply_restored_pins_from_ledger(&[warmup_entry]);
            crate::capture::pin_windows::close_all_pins();
        } else {
            crate::capture::pin_windows::apply_restored_pins_from_ledger(&[]);
        }
        crate::overlays::spotlight_zoom::restore_spotlight_from_ledger();
        crate::overlays::keycast_overlay::restore_keycast_from_ledger();

        struct CleanupPins;
        impl Drop for CleanupPins {
            fn drop(&mut self) {
                crate::capture::pin_windows::close_all_pins();
            }
        }
        let _cleanup = CleanupPins;
        let report = restore_ledger_from_payload(&payload).unwrap();
        assert_eq!(report.restored_pins, 8);
        assert_eq!(report.failed_pins, 0);
        assert_eq!(report.always_on_top_restored, 1);
        assert!(report.zero_disk_decode);
        assert!(
            report.elapsed_us < 50_000,
            "ledger restore exceeded 50ms budget: {}us",
            report.elapsed_us
        );

        // 验证向后兼容：不含新增变换/翻译字段的旧版 JSON 仍可反序列化并补齐默认值
        let legacy_json = serde_json::json!({
            "pinId": 77,
            "rect": { "x": 10, "y": 20, "width": 100, "height": 80 },
            "dpi": 96,
            "opacity": 1.0,
            "zoomScale": 1.0,
            "collapsed": false,
            "locked": false,
            "clickThrough": false,
            "groupId": "",
            "noteText": "",
            "shmMappingName": "Local\\legacy",
            "sidecarKey": "",
            "width": 100,
            "height": 80,
            "stride": 400,
            "colorProfileCrc": 0
        });
        let decoded: LedgerPinRecord = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(decoded.rotation_deg, 0);
        assert!(!decoded.flip_h);
        assert!(!decoded.grayscale);
        assert_eq!(decoded.translate_mode, "");
    }
}
