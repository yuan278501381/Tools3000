//! P1 <-> P3 贴图轻量元数据上账与录屏按键回显联动桥接 (`pin_ledger_bridge.rs`)。
//!
//! 职责边界（对齐 SPEC §2.2.4 & §3）：
//! - 处理 `pin.updateMetadata`：增量更新 `OverlaySessionLedger` 贴图位置、缩放、透明度、
//!   折叠/锁定/穿透、分组、备注与旋转/翻转/灰度/反色/翻译态字段，保留 BGRA SHM 不重传；
//! - 处理 `recording.keycastToggle`：同步 `KeycastStateMachine` 与 `AuxiliaryOverlayState::keycast_active`。

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use t3k_capture_pin::PinSessionStore;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::constants::WM_TOOLS3000_SYNC_CAPTURE_MODAL;
use super::managed_registry::ResidentRole;
use super::pin_session_ssot::{LedgerRect, PinSessionRecord};
use super::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

/// 将截图/录屏模态热键挂起状态同步投递至拥有 `HostMessageWindow` 的主线程执行：
/// - 在 Windows 上 `RegisterHotKey` / `UnregisterHotKey` 具有严格线程亲和性，绝不能在 `t3k-ipc-reader`
///   后台线程跨线程调用；存在宿主消息窗时经 `PostMessageW` 零阻塞投递；
/// - 无宿主消息窗（如离线单测/探针环境 `bound_hwnd == 0`）直接同步调用，保持单测语义一致。
pub(crate) fn sync_capture_modal_suspended_on_host_thread(
    coord: &Arc<P1RuntimeCoordinator>,
    suspended: bool,
) {
    let hwnd_raw = coord.bound_hwnd_raw();
    if hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                WM_TOOLS3000_SYNC_CAPTURE_MODAL,
                WPARAM(usize::from(suspended)),
                LPARAM(0),
            );
        }
    } else {
        let _ = coord.hotkeys().set_capture_modal_suspended(suspended);
    }
}

/// 在主线程处理 `WM_TOOLS3000_SYNC_CAPTURE_MODAL` 时，直接以 `arbitrator` 的
/// `CAPTURE_OVERLAY` 位作为唯一权威事实源同步 `HotkeyManager::set_capture_modal_suspended(...)`，
/// 避免消费 Win32 消息队列中可能已陈旧的 `wparam` 布尔快照。
pub fn sync_capture_modal_from_arbitrator(coord: &P1RuntimeCoordinator) -> Option<u32> {
    let authoritative_suspended =
        (coord.arbitrator().context_bits() & t3k_hooks::input_context_bits::CAPTURE_OVERLAY) != 0;
    coord.hotkey_manager().and_then(|mgr| {
        let sum = mgr.set_capture_modal_suspended(authoritative_suspended);
        if sum.retry_scheduled && sum.next_retry_delay_ms > 0 {
            Some(sum.next_retry_delay_ms)
        } else {
            None
        }
    })
}

/// 查询 `/capture/restorePinsOnStartup`（严格默认 `true`，与 `schema.rs` 一致）。
pub fn should_restore_pins_on_startup(coord: &P1RuntimeCoordinator) -> bool {
    coord
        .config_store()
        .get_value("/capture/restorePinsOnStartup")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

type MonitorWorkAreaTuple = (i32, i32, i32, i32);
type MonitorWorkAreaSet = (Vec<MonitorWorkAreaTuple>, MonitorWorkAreaTuple);

/// 收集当前可用显示器工作区列表与主屏工作区（供 `PinSessionStore` 多屏安全钳位）。
fn collect_monitor_work_areas_for_pin_restore() -> MonitorWorkAreaSet {
    let mons = super::settings_compat_rpc::enumerate_system_monitors();
    let mut areas = Vec::with_capacity(mons.len());
    let mut primary = None;
    for m in &mons {
        if let Some(wa) = m.get("workArea") {
            let x = wa.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
            let y = wa.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
            let w = wa.get("w").and_then(Value::as_i64).unwrap_or(0) as i32;
            let h = wa.get("h").and_then(Value::as_i64).unwrap_or(0) as i32;
            if w > 0 && h > 0 {
                let rect = (x, y, x + w, y + h);
                if m.get("isPrimary").and_then(Value::as_bool) == Some(true) {
                    primary = Some(rect);
                }
                areas.push(rect);
            }
        }
    }
    let fallback = primary
        .or_else(|| areas.first().copied())
        .unwrap_or((0, 0, 1920, 1040));
    if areas.is_empty() {
        areas.push(fallback);
    }
    (areas, fallback)
}

/// 退出前持久化贴图会话（受 `/capture/restorePinsOnStartup` 与启动恢复完成态守卫控制：
/// 尚未完成启动恢复或被停机中止且本轮未产生贴图变更时，严禁以空账本覆写清空磁盘会话）。
pub fn persist_pin_session_on_shutdown(coord: &P1RuntimeCoordinator) -> usize {
    let restore_done = coord.pin_startup_restore_done().load(Ordering::Acquire);
    let dirty = coord.ledger().has_pin_session_dirty();
    let aborted = coord.ledger().is_pin_startup_restore_aborted();
    if (!restore_done || aborted) && !dirty {
        return 0;
    }
    if !should_restore_pins_on_startup(coord) {
        if let Err(err) = coord.ledger().clear_persisted_pin_session() {
            t3k_warn!("clear persisted pin session failed: {err}");
        }
        return 0;
    }
    match coord.ledger().persist_pin_session_to_disk(restore_done) {
        Ok(cnt) => {
            if cnt > 0 {
                t3k_info!("persisted {cnt} pin(s) to PinSessionStore on shutdown");
            }
            cnt
        }
        Err(err) => {
            t3k_warn!("persist PinSessionStore on shutdown failed: {err}");
            0
        }
    }
}

/// 正常启动恢复闭环：若 `/capture/restorePinsOnStartup == true` 且存在磁盘会话，
/// 在入口、读盘后与唤醒 P3 前连续校验 `!coord.is_shutting_down()`，
/// 并在全部退出路径标记 `pin_startup_restore_done = true`。
pub fn restore_pins_on_startup_if_enabled(
    coord: &Arc<P1RuntimeCoordinator>,
    now_ms: u64,
) -> usize {
    struct StartupRestoreDoneGuard<'a> {
        coord: &'a P1RuntimeCoordinator,
    }
    impl Drop for StartupRestoreDoneGuard<'_> {
        fn drop(&mut self) {
            self.coord
                .pin_startup_restore_done()
                .store(true, Ordering::Release);
        }
    }
    let _done_guard = StartupRestoreDoneGuard { coord };

    if coord.is_shutting_down() {
        coord.ledger().mark_pin_startup_restore_aborted(true);
        return 0;
    }
    if !should_restore_pins_on_startup(coord) {
        return 0;
    }
    let Some(session_dir) = coord.ledger().pin_session_dir() else {
        return 0;
    };
    if !PinSessionStore::new(session_dir).has_persisted_session() {
        return 0;
    }
    if coord.is_shutting_down() {
        coord.ledger().mark_pin_startup_restore_aborted(true);
        return 0;
    }

    let (work_areas, primary_work) = collect_monitor_work_areas_for_pin_restore();
    let restored = match coord
        .ledger()
        .restore_pin_session_from_disk(&work_areas, primary_work, now_ms)
    {
        Ok(cnt) => cnt,
        Err(err) => {
            t3k_warn!("restore_pin_session_from_disk failed: {err}");
            return 0;
        }
    };
    if restored == 0 {
        return 0;
    }

    if coord.is_shutting_down() {
        coord.ledger().mark_pin_startup_restore_aborted(true);
        return 0;
    }

    if let Err(err) = coord.registry().ensure_resident(
        ResidentRole::OverlayHost,
        Some(Arc::clone(coord.bridge())),
        None,
        true,
        now_ms,
    ) {
        t3k_warn!("wake OverlayHost for startup pin restore failed: {err}");
        return restored;
    }

    if coord.is_shutting_down() {
        return restored;
    }

    let restore_env = coord.ledger().build_restore_ledger_envelope();
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &restore_env,
        OutboundPriority::ControlHigh,
    );
    t3k_info!("restored {restored} desktop pin(s) on startup via PinSessionStore");
    restored
}

/// 若信封属于 `pin.updateMetadata` 或 `recording.keycastToggle`，处理并返回 `true`。
pub(crate) fn try_handle_inbound(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();

    if method == "pin.updateMetadata" || (target == "pin" && method == "updateMetadata") {
        handle_pin_update_metadata(coord, env);
        return true;
    }

    if method == "recording.keycastToggle" || (target == "recording" && method == "keycastToggle") {
        handle_recording_keycast_toggle(coord, env);
        return true;
    }

    false
}

/// 统一 `ClipboardNoteSync`（贴图 -> 剪贴板及同源兄弟贴图双向回流）：
/// 优先按 `clipboard_item_id` 更新，找不到条目时回退按 `content_hash` 批量匹配，并同步同源其余屏幕贴图。
pub(crate) fn sync_pin_note_to_clipboard_and_siblings(
    coord: &P1RuntimeCoordinator,
    origin_pin_id: u64,
    clip_id: u64,
    content_hash: &str,
    note: &str,
) {
    let mut synced_clip = false;
    if clip_id != 0 {
        let already_same = coord
            .clipboard_mgr()
            .get_item_json(clip_id)
            .and_then(|it| it.get("note").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|n| n == note);
        if already_same || coord.clipboard_mgr().set_item_note(clip_id, note) {
            synced_clip = true;
        }
    }
    if !synced_clip && !content_hash.trim().is_empty() {
        let _ = coord
            .clipboard_mgr()
            .set_note_by_content_hash(content_hash, note);
    }

    // 同步其余共享同一剪贴板来源或内容哈希的同屏贴图
    let now = monotonic_ms();
    for mut sibling in coord.ledger().snapshot().pins {
        if sibling.pin_id == origin_pin_id || sibling.note_text == note {
            continue;
        }
        let matched = (clip_id != 0 && sibling.clipboard_item_id == clip_id)
            || (!content_hash.trim().is_empty() && sibling.content_hash == content_hash);
        if !matched {
            continue;
        }
        let pid = sibling.pin_id;
        sibling.note_text = note.to_string();
        let _ = coord.ledger().update_pin_metadata(sibling, now);
        if coord
            .registry()
            .resident_pid(ResidentRole::OverlayHost)
            .is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("pin", "setNote", json!({ "pinId": pid, "noteText": note })),
                OutboundPriority::Normal,
            );
        }
    }
}

/// 处理 `pin.updateMetadata` 轻量上账（合并现有 SHM 与未传入字段）。
pub(crate) fn handle_pin_update_metadata(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) {
    let p = &env.payload;
    let pin_id = p.get("pinId").and_then(Value::as_u64).unwrap_or(0);
    if pin_id == 0 {
        return;
    }

    let now = monotonic_ms();
    let mut rec = coord
        .ledger()
        .snapshot()
        .pins
        .into_iter()
        .find(|r| r.pin_id == pin_id)
        .unwrap_or_else(|| PinSessionRecord {
            pin_id,
            ..Default::default()
        });

    if let Some(rv) = p.get("rect") {
        rec.rect = LedgerRect {
            x: rv.get("x").and_then(Value::as_i64).unwrap_or(i64::from(rec.rect.x)) as i32,
            y: rv.get("y").and_then(Value::as_i64).unwrap_or(i64::from(rec.rect.y)) as i32,
            width: rv
                .get("width")
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(rec.rect.width)) as i32,
            height: rv
                .get("height")
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(rec.rect.height)) as i32,
        };
    }
    if let Some(v) = p.get("dpi").and_then(Value::as_u64) {
        rec.dpi = v as u32;
    }
    if let Some(v) = p.get("opacity").and_then(Value::as_f64) {
        rec.opacity = v as f32;
    }
    if let Some(v) = p.get("zoomScale").and_then(Value::as_f64) {
        rec.zoom_scale = v as f32;
    }
    if let Some(v) = p.get("collapsed").and_then(Value::as_bool) {
        rec.collapsed = v;
    }
    if let Some(v) = p.get("locked").and_then(Value::as_bool) {
        rec.locked = v;
    }
    if let Some(v) = p.get("clickThrough").and_then(Value::as_bool) {
        rec.click_through = v;
    }
    let prev_note = rec.note_text.clone();
    let mut note_updated = false;
    if let Some(v) = p.get("groupId").and_then(Value::as_str) {
        rec.group_id = v.to_string();
    }
    if let Some(v) = p.get("noteText").and_then(Value::as_str) {
        if rec.note_text != v {
            note_updated = true;
        }
        rec.note_text = v.to_string();
    }
    if let Some(v) = p.get("clipboardItemId").and_then(Value::as_u64)
        && v != 0
    {
        rec.clipboard_item_id = v;
    }
    if let Some(v) = p.get("contentHash").and_then(Value::as_str)
        && !v.trim().is_empty()
    {
        rec.content_hash = v.trim().to_string();
    }
    if let Some(v) = p.get("sidecarKey").and_then(Value::as_str) {
        rec.sidecar_key = v.to_string();
    }
    if let Some(v) = p.get("rotationDeg").and_then(Value::as_i64) {
        rec.rotation_deg = v as i32;
    }
    if let Some(v) = p.get("flipH").and_then(Value::as_bool) {
        rec.flip_h = v;
    }
    if let Some(v) = p.get("flipV").and_then(Value::as_bool) {
        rec.flip_v = v;
    }
    if let Some(v) = p.get("grayscale").and_then(Value::as_bool) {
        rec.grayscale = v;
    }
    if let Some(v) = p.get("inverted").and_then(Value::as_bool) {
        rec.inverted = v;
    }
    if let Some(v) = p.get("translateMode").and_then(Value::as_str) {
        rec.translate_mode = v.to_string();
    }
    if let Some(v) = p.get("translateTargetLang").and_then(Value::as_str) {
        rec.translate_target_lang = v.to_string();
    }

    let has_note_field = p.get("noteText").and_then(Value::as_str).is_some();
    let sync_clip_id = rec.clipboard_item_id;
    let sync_hash = rec.content_hash.clone();
    let sync_note = rec.note_text.clone();
    let existed = coord.ledger().update_pin_metadata(rec, now);

    // ClipboardNoteSync（贴图 -> 剪贴板双向备注同步）：即使先前已通过 upsertBgraFrame 刷新账本，
    // 只要本次载荷显式携带 noteText 且存在剪贴板关联，均以幂等比对写回剪贴板与同源兄弟贴图。
    if (note_updated && sync_note != prev_note)
        || (has_note_field && (sync_clip_id != 0 || !sync_hash.is_empty()))
    {
        sync_pin_note_to_clipboard_and_siblings(coord, pin_id, sync_clip_id, &sync_hash, &sync_note);
    }
    if env.kind == "rpc" && env.id != 0 {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope {
                kind: "rpc_resp".to_string(),
                id: env.id,
                target: env.target.clone(),
                method: env.method.clone(),
                payload: json!({ "ok": true, "pinId": pin_id, "existed": existed }),
                trace_id: env.trace_id.clone(),
            },
            OutboundPriority::ControlHigh,
        );
    }
}

/// 处理 `recording.keycastToggle`：同步按键回显开关、写盘、广播 P2/P3 与账本辅助状态。
pub(crate) fn handle_recording_keycast_toggle(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) {
    let explicit = env.payload.get("enabled").and_then(Value::as_bool);
    let next_settings = if let Ok(mut kc) = coord.keycast_state().lock() {
        let mut settings = kc.settings().clone();
        settings.enabled = explicit.unwrap_or(!settings.enabled);
        kc.update_settings(settings);
        kc.settings().clone()
    } else {
        let mut settings = crate::keycast_bridge::hydrate_keycast_settings_from_config(
            coord.config_store(),
        );
        settings.enabled = explicit.unwrap_or(!settings.enabled);
        settings
    };
    let next_enabled = next_settings.enabled;

    crate::keycast_bridge::persist_and_broadcast_keycast_settings(
        coord,
        &next_settings,
        false,
        None,
        None,
    );

    if env.kind == "rpc" && env.id != 0 {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope {
                kind: "rpc_resp".to_string(),
                id: env.id,
                target: env.target.clone(),
                method: env.method.clone(),
                payload: json!({ "ok": true, "enabled": next_enabled }),
                trace_id: env.trace_id.clone(),
            },
            OutboundPriority::ControlHigh,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{HostBootConfig, HostCompositionRoot};
    use t3k_isolation::RuntimeNamespace;

    #[test]
    fn pin_update_metadata_and_keycast_toggle_sync_ledger_without_losing_shm() {
        let dir = std::env::temp_dir().join(format!("t3k_pin_bridge_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kPinBridge_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 先通过 pin.upsertBgraFrame 建账并分配 SHM
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "upsertBgraFrame",
                json!({
                    "pinId": 55,
                    "width": 2,
                    "height": 2,
                    "stride": 8,
                    "bgraBase64": "AAAAAAAAAAAAAAAAAAAAAA==",
                    "noteText": "init",
                }),
            ),
        );
        let shm_before = coord.ledger().snapshot().pins[0].shm_mapping_name.clone();
        assert!(!shm_before.is_empty());

        // 增量更新元数据（旋转、翻转、灰度、翻译态）不得丢掉原 SHM 名
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "updateMetadata",
                json!({
                    "pinId": 55,
                    "opacity": 0.75,
                    "zoomScale": 1.25,
                    "rotationDeg": 90,
                    "flipH": true,
                    "grayscale": true,
                    "translateMode": "bilingual",
                    "translateTargetLang": "ja-JP"
                }),
            ),
        );
        let snap = coord.ledger().snapshot();
        assert_eq!(snap.pins.len(), 1);
        assert_eq!(snap.pins[0].shm_mapping_name, shm_before);
        assert_eq!(snap.pins[0].rotation_deg, 90);
        assert!(snap.pins[0].flip_h);
        assert!(snap.pins[0].grayscale);
        assert_eq!(snap.pins[0].translate_mode, "bilingual");
        assert_eq!(snap.pins[0].translate_target_lang, "ja-JP");

        // 联动录屏按键回显开关
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("recording", "keycastToggle", json!({ "enabled": true })),
        );
        assert!(coord.ledger().snapshot().auxiliary_overlays.keycast_active);
        assert!(coord.keycast_state().lock().unwrap().settings().enabled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_capture_modal_suspended_falls_back_synchronously_when_unbound() {
        let dir = std::env::temp_dir().join(format!("t3k_modal_sync_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kModalSync_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();
        assert_eq!(coord.bound_hwnd_raw(), 0);

        sync_capture_modal_suspended_on_host_thread(&coord, true);
        let snap_suspended = coord
            .hotkeys()
            .snapshot_all()
            .into_iter()
            .find(|s| s.name == "Screenshot")
            .expect("Screenshot hotkey present");
        assert!(!snap_suspended.registered);

        sync_capture_modal_suspended_on_host_thread(&coord, false);
        let snap_restored = coord
            .hotkeys()
            .snapshot_all()
            .into_iter()
            .find(|s| s.name == "Screenshot")
            .expect("Screenshot hotkey present");
        assert!(snap_restored.registered);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rapid_capture_open_close_and_arbitrator_authoritative_sync_converges() {
        let dir = std::env::temp_dir().join(format!("t3k_modal_conv_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kModalConv_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 连续 4 轮快速 capture.opened -> capture.closed 往返
        for round in 0..4 {
            coord.handle_resident_inbound(
                ResidentRole::OverlayHost,
                &HostEnvelope::event("overlay", "capture.opened", json!({ "recording": round >= 2 })),
            );
            assert_ne!(
                coord.arbitrator().context_bits() & t3k_hooks::input_context_bits::CAPTURE_OVERLAY,
                0
            );
            assert!(
                !coord
                    .hotkeys()
                    .snapshot_entry("Toggle Search")
                    .expect("Toggle Search present")
                    .registered
            );

            coord.handle_resident_inbound(
                ResidentRole::OverlayHost,
                &HostEnvelope::event("overlay", "capture.closed", json!({ "reason": "esc" })),
            );
            assert_eq!(
                coord.arbitrator().context_bits() & t3k_hooks::input_context_bits::CAPTURE_OVERLAY,
                0
            );
            assert!(
                coord
                    .hotkeys()
                    .snapshot_entry("Toggle Search")
                    .expect("Toggle Search present")
                    .registered
            );
        }

        // 模拟多线程 PostMessageW 投递滞后/陈旧时，主线程直接从 arbitrator 权威状态同步，
        // 即使先前热键被错置为挂起态，只要 arbitrator 已清位，调用 sync_capture_modal_from_arbitrator 立即自愈恢复
        let _ = coord.hotkeys().set_capture_modal_suspended(true);
        assert!(
            !coord
                .hotkeys()
                .snapshot_entry("Toggle Search")
                .unwrap()
                .registered
        );
        let _ = sync_capture_modal_from_arbitrator(&coord);
        assert!(
            coord
                .hotkeys()
                .snapshot_entry("Toggle Search")
                .unwrap()
                .registered
        );
        assert!(
            coord
                .hotkeys()
                .snapshot_entry("Screenshot")
                .unwrap()
                .registered
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_message_window_sync_capture_modal_ignores_stale_wparam_and_converges() {
        use crate::message_loop::{HostMessageContext, HostMessageExtensions, HostMessageWindow};
        use crate::shutdown::HostShutdownController;
        use t3k_config::ConfigDomainSyncBridge;
        use t3k_system::RuntimeCapabilitiesHub;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
        };

        let dir = std::env::temp_dir().join(format!("t3k_modal_win_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kModalWin_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns.clone(), dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let ctx = Arc::new(HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: Arc::clone(coord.hotkeys()),
            on_emergency_input_flush: None,
            on_soft_input_flush: None,
            on_cancel_transient_ui: None,
            on_power_suspended_changed: None,
            on_session_locked_changed: None,
            has_active_input_state: None,
            on_activate_intent: None,
            on_fast_shutdown_detach: None,
            on_fast_shutdown_flush: None,
            fast_shutdown_terminate_override: None,
        });
        let c_modal = Arc::clone(&coord);
        let win = HostMessageWindow::create_with_extensions(
            &ns,
            "ModalConvTest",
            ctx,
            HostMessageExtensions {
                on_sync_capture_modal: Some(Arc::new(move |_stale_wparam| {
                    sync_capture_modal_from_arbitrator(&c_modal)
                })),
                ..Default::default()
            },
        )
        .expect("create HostMessageWindow");

        let raw_hwnd = win.hwnd().0 as isize;
        let c_bg = Arc::clone(&coord);
        std::thread::spawn(move || {
            // 模拟高速连续 4 轮 capture.opened -> capture.closed 后队列里还残余陈旧 WPARAM(1)
            for _ in 0..4 {
                c_bg.handle_resident_inbound(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::event("overlay", "capture.opened", json!({ "recording": false })),
                );
                c_bg.handle_resident_inbound(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::event("overlay", "capture.closed", json!({ "reason": "esc" })),
                );
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw_hwnd as *mut _)),
                    WM_TOOLS3000_SYNC_CAPTURE_MODAL,
                    WPARAM(1),
                    LPARAM(0),
                );
            }
        })
        .join()
        .unwrap();

        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, Some(win.hwnd()), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        assert_eq!(
            coord.arbitrator().context_bits() & t3k_hooks::input_context_bits::CAPTURE_OVERLAY,
            0
        );
        assert!(
            coord
                .hotkeys()
                .snapshot_entry("Toggle Search")
                .expect("Toggle Search present")
                .registered
        );
        assert!(
            coord
                .hotkeys()
                .snapshot_entry("Screenshot")
                .expect("Screenshot present")
                .registered
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_restore_honors_restore_pins_on_startup_config_and_persists_roundtrip() {
        let dir = std::env::temp_dir().join(format!("t3k_pin_startup_restore_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kPinRestoreA_{}", std::process::id());
        ns.allow_scm_service = false;
        let mut cfg = HostBootConfig::for_probe(ns.clone(), dir.clone());
        cfg.probe_mode = false;
        let root = HostCompositionRoot::bootstrap(cfg).expect("bootstrap");
        let coord = root.coordinator();

        assert!(should_restore_pins_on_startup(&coord));

        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "upsertBgraFrame",
                json!({
                    "pinId": 77,
                    "rect": { "x": 160, "y": 180, "width": 4, "height": 2 },
                    "width": 4,
                    "height": 2,
                    "stride": 16,
                    // 32 字节 (4x2x4 BGRA): 43 个 Base64 字符 + 1 个 '='
                    "bgraBase64": "AQIDBAUGBwgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                    "noteText": "keep-across-restart",
                    "groupId": "2",
                    "collapsed": true
                }),
            ),
        );
        assert_eq!(persist_pin_session_on_shutdown(&coord), 1);
        assert!(dir.join("pin_session").join("session.json").is_file());

        // 模拟重新启动：先测试 /capture/restorePinsOnStartup = false 严禁恢复
        let mut ns_off = ns.clone();
        ns_off.prefix = format!("T3kPinRestoreB_{}", std::process::id());
        let mut cfg2 = HostBootConfig::for_probe(ns_off, dir.clone());
        cfg2.probe_mode = false;
        let root_off = HostCompositionRoot::bootstrap(cfg2).expect("bootstrap off");
        let coord_off = root_off.coordinator();
        coord_off
            .config_store()
            .set_value("/capture/restorePinsOnStartup", json!(false))
            .unwrap();
        assert!(!should_restore_pins_on_startup(&coord_off));
        assert_eq!(restore_pins_on_startup_if_enabled(&coord_off, 5000), 0);
        assert!(coord_off.ledger().snapshot().pins.is_empty());

        // 再测试 /capture/restorePinsOnStartup = true 时从 PinSessionStore 恢复至新账本并分配 BGRA SHM
        let mut ns_on = ns;
        ns_on.prefix = format!("T3kPinRestoreC_{}", std::process::id());
        let mut cfg3 = HostBootConfig::for_probe(ns_on, dir.clone());
        cfg3.probe_mode = false;
        let root_on = HostCompositionRoot::bootstrap(cfg3).expect("bootstrap on");
        let coord_on = root_on.coordinator();
        coord_on
            .config_store()
            .set_value("/capture/restorePinsOnStartup", json!(true))
            .unwrap();
        let restored = coord_on
            .ledger()
            .restore_pin_session_from_disk(&[(0, 0, 1920, 1040)], (0, 0, 1920, 1040), 6000)
            .unwrap();
        assert_eq!(restored, 1);
        let snap = coord_on.ledger().snapshot();
        assert_eq!(snap.pins.len(), 1);
        assert_eq!(snap.pins[0].pin_id, 77);
        assert_eq!(snap.pins[0].note_text, "keep-across-restart");
        assert_eq!(snap.pins[0].group_id, "2");
        assert!(snap.pins[0].collapsed);
        assert!(coord_on.ledger().is_pin_shm_alive(77));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_restart_and_shutdown_guard_never_wipes_session_or_spawns_overlay_host() {
        let dir = std::env::temp_dir().join(format!("t3k_pin_race_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kPinRaceSeed_{}", std::process::id());
        ns.allow_scm_service = false;
        let mut cfg_seed = HostBootConfig::for_probe(ns.clone(), dir.clone());
        cfg_seed.probe_mode = false;
        let root_seed = HostCompositionRoot::bootstrap(cfg_seed).expect("bootstrap seed");
        let coord_seed = root_seed.coordinator();
        coord_seed.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "upsertBgraFrame",
                json!({
                    "pinId": 88,
                    "rect": { "x": 100, "y": 120, "width": 4, "height": 2 },
                    "width": 4,
                    "height": 2,
                    "stride": 16,
                    "bgraBase64": "AQIDBAUGBwgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                    "noteText": "must-survive-fast-restart"
                }),
            ),
        );
        assert_eq!(persist_pin_session_on_shutdown(&coord_seed), 1);
        drop(coord_seed);
        drop(root_seed);

        let session_json_path = dir.join("pin_session").join("session.json");
        let media_png_path = dir.join("pin_session").join("pin_88_v1.png");
        assert!(session_json_path.is_file());
        assert!(media_png_path.is_file());
        let saved_json_before = std::fs::read_to_string(&session_json_path).unwrap();

        // 场景 A：启动恢复尚未完成（pin_startup_restore_done == false 且 pin_session_dirty == false）即调用退出持久化
        let mut ns_fast = ns.clone();
        ns_fast.prefix = format!("T3kPinRaceFast_{}", std::process::id());
        let mut cfg_fast = HostBootConfig::for_probe(ns_fast, dir.clone());
        cfg_fast.probe_mode = false;
        let root_fast = HostCompositionRoot::bootstrap(cfg_fast).expect("bootstrap fast");
        let coord_fast = root_fast.coordinator();
        assert!(!coord_fast.pin_startup_restore_done().load(Ordering::Acquire));
        assert!(!coord_fast.ledger().has_pin_session_dirty());
        assert_eq!(persist_pin_session_on_shutdown(&coord_fast), 0);
        assert_eq!(
            coord_fast.ledger().persist_pin_session_to_disk(false).unwrap(),
            0
        );
        assert_eq!(
            std::fs::read_to_string(&session_json_path).unwrap(),
            saved_json_before
        );
        assert!(media_png_path.is_file());
        drop(coord_fast);
        drop(root_fast);

        // 场景 B：停机标志已置位时进入 restore_pins_on_startup_if_enabled，绝不唤醒 OverlayHost 且不清空磁盘会话
        let mut ns_shut = ns;
        ns_shut.prefix = format!("T3kPinRaceShut_{}", std::process::id());
        let mut cfg_shut = HostBootConfig::for_probe(ns_shut, dir.clone());
        cfg_shut.probe_mode = false;
        let root_shut = HostCompositionRoot::bootstrap(cfg_shut).expect("bootstrap shut");
        let coord_shut = root_shut.coordinator();
        coord_shut.shutdown_and_flush(false);
        assert!(coord_shut.is_shutting_down());
        assert_eq!(restore_pins_on_startup_if_enabled(&coord_shut, 7000), 0);
        assert!(coord_shut.pin_startup_restore_done().load(Ordering::Acquire));
        assert!(
            coord_shut
                .registry()
                .resident_pid(ResidentRole::OverlayHost)
                .is_none(),
            "shutting down host must never spawn OverlayHost"
        );
        assert_eq!(persist_pin_session_on_shutdown(&coord_shut), 0);
        assert_eq!(
            std::fs::read_to_string(&session_json_path).unwrap(),
            saved_json_before
        );
        assert!(media_png_path.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
