//! P1 <-> P3 贴图轻量元数据上账与录屏按键回显联动桥接 (`pin_ledger_bridge.rs`)。
//!
//! 职责边界（对齐 SPEC §2.2.4 & §3）：
//! - 处理 `pin.updateMetadata`：增量更新 `OverlaySessionLedger` 贴图位置、缩放、透明度、
//!   折叠/锁定/穿透、分组、备注与旋转/翻转/灰度/反色/翻译态字段，保留 BGRA SHM 不重传；
//! - 处理 `recording.keycastToggle`：同步 `KeycastStateMachine` 与 `AuxiliaryOverlayState::keycast_active`。

use std::sync::Arc;

use serde_json::{Value, json};
use t3k_ipc::{HostEnvelope, OutboundPriority};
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
    if let Some(v) = p.get("groupId").and_then(Value::as_str) {
        rec.group_id = v.to_string();
    }
    if let Some(v) = p.get("noteText").and_then(Value::as_str) {
        rec.note_text = v.to_string();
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

    let existed = coord.ledger().update_pin_metadata(rec, now);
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

/// 处理 `recording.keycastToggle`：同步按键回显开关与账本辅助状态。
pub(crate) fn handle_recording_keycast_toggle(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) {
    let explicit = env.payload.get("enabled").and_then(Value::as_bool);
    let next_enabled = if let Ok(mut kc) = coord.keycast_state().lock() {
        let mut settings = kc.settings().clone();
        settings.enabled = explicit.unwrap_or(!settings.enabled);
        let eff = settings.enabled;
        kc.update_settings(settings);
        eff
    } else {
        explicit.unwrap_or(false)
    };

    let now = monotonic_ms();
    let mut aux = coord.ledger().snapshot().auxiliary_overlays;
    aux.keycast_active = next_enabled;
    coord.ledger().set_auxiliary_state(aux, now);

    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd(
            "keycast",
            "updateSettings",
            json!({ "enabled": next_enabled }),
        ),
        OutboundPriority::Normal,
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
}
