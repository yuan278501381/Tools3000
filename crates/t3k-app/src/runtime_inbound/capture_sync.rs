//! 截图跨进程配置同步、旧 `"shape"` 工具兼容迁移、P3 重标注回写 (`capture.reannotatedImage`)
//! 与自定义工具栏跳转设置中心 (`settings.navigate` / `openSettings`) 闭环中枢 (`capture_sync.rs`)。
//!
//! 严格对齐：
//! - `main:src/capture/CaptureToolbarConfig.h`（25 项可定制工具、`"shape"` 3 项顺序展开与 4 项隐藏展开）
//! - `main:src/capture/MarkupSidecarStore.h`（`replace_base` / `append` 剪贴板重标注回写策略）
//! - Audit [3.3] [3.14] & [R-1]：消除设置页 <-> P3 配置断链、逆向覆写与重标注幽灵重复条目。

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use t3k_capture_markup::constants::CONFIG_REANNOTATE_CLIPBOARD_POLICY;
use t3k_clipboard::{ReannotatedImageIngestRequest, SameBaseImagePolicy};
use t3k_config::{ConfigStore, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::{t3k_info, t3k_warn};

use crate::clipboard_ui_bridge::sidecar_probe;
use crate::input_exec::decode_base64_bytes;
use crate::managed_registry::{ManagedChildRegistry, ResidentRole};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetClipboardSequenceNumber() -> u32;
}

/// 25 项可定制截图主工具栏按钮默认顺序（1:1 对齐 `main:CaptureToolbarConfig.h:76-82`）。
pub const DEFAULT_CAPTURE_TOOLBAR_ORDER: &[&str] = &[
    "rect",
    "ellipse",
    "line",
    "pen",
    "arrow",
    "text",
    "number",
    "magnifier",
    "mosaic",
    "spotlight",
    "inpaint",
    "eraser",
    "undo",
    "redo",
    "ocr",
    "translate",
    "qrcode",
    "pin",
    "scroll",
    "record",
    "beauty",
    "watermark",
    "aspect_ratio",
    "copy",
    "save",
];

/// 标准精选预设默认隐藏项（1:1 对齐 `main:CaptureToolbarConfig.h:180-183`）。
pub const STANDARD_CAPTURE_TOOLBAR_HIDDEN: &[&str] = &[
    "spotlight",
    "magnifier",
    "inpaint",
    "eraser",
    "qrcode",
    "beauty",
    "watermark",
];

/// 防回声守卫：P1 消费 P3 上行 `capture.toolbarConfigChanged` 写回 `ConfigStore` 期间，
/// 禁止 `on_change` 反向广播回 P3 形成回环。
static SUPPRESS_CAPTURE_ECHO_TO_OVERLAY: AtomicBool = AtomicBool::new(false);

struct ScopedEchoSuppress;

impl ScopedEchoSuppress {
    fn enter() -> Self {
        SUPPRESS_CAPTURE_ECHO_TO_OVERLAY.store(true, Ordering::Release);
        Self
    }
}

impl Drop for ScopedEchoSuppress {
    fn drop(&mut self) {
        SUPPRESS_CAPTURE_ECHO_TO_OVERLAY.store(false, Ordering::Release);
    }
}

#[inline]
pub fn is_customizable_capture_toolbar_tool_id(id: &str) -> bool {
    DEFAULT_CAPTURE_TOOLBAR_ORDER.contains(&id)
}

/// 归一化工具栏顺序（1:1 对齐 `main:normalizeCaptureToolbarOrder`）：
/// - 历史复合项 `"shape"` 原地无损展开为 `["rect", "ellipse", "line"]`（3 项）；
/// - 去重并过滤非法/锁定项（`customize` / `cancel` / `confirm`）；
/// - 按 `DEFAULT_CAPTURE_TOOLBAR_ORDER` 补齐缺失项。
pub fn normalize_capture_toolbar_order(raw: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(DEFAULT_CAPTURE_TOOLBAR_ORDER.len());
    let mut seen = HashSet::with_capacity(DEFAULT_CAPTURE_TOOLBAR_ORDER.len() * 2);
    let mut push_if_new = |id: &str| {
        if is_customizable_capture_toolbar_tool_id(id) && seen.insert(id.to_string()) {
            result.push(id.to_string());
        }
    };
    for id in raw {
        let trimmed = id.trim();
        if trimmed == "shape" {
            push_if_new("rect");
            push_if_new("ellipse");
            push_if_new("line");
            continue;
        }
        push_if_new(trimmed);
    }
    for &id in DEFAULT_CAPTURE_TOOLBAR_ORDER {
        push_if_new(id);
    }
    result
}

/// 归一化工具栏隐藏列表（1:1 对齐 `main:normalizeCaptureToolbarHidden`）：
/// - 历史复合项 `"shape"` 原地无损展开为 `["rect", "ellipse", "line", "spotlight"]`（4 项）；
/// - 去重且过滤非法/锁定项。
pub fn normalize_capture_toolbar_hidden(raw: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(raw.len() + 4);
    let mut seen = HashSet::with_capacity(raw.len() * 2 + 8);
    let mut push_if_new = |id: &str| {
        if is_customizable_capture_toolbar_tool_id(id) && seen.insert(id.to_string()) {
            result.push(id.to_string());
        }
    };
    for id in raw {
        let trimmed = id.trim();
        if trimmed == "shape" {
            push_if_new("rect");
            push_if_new("ellipse");
            push_if_new("line");
            push_if_new("spotlight");
            continue;
        }
        push_if_new(trimmed);
    }
    result
}

fn parse_string_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 判断变更的配置键是否需要触发向活跃 P3 `OverlayHost` 广播 `capture.toolbarConfigChanged`。
pub fn is_capture_toolbar_sync_config_key(key: &str) -> bool {
    if key == WILDCARD_NOTIFICATION_KEY
        || key == "/capture"
        || key == "/screenshot/cornerRadius"
        || key == "/recording"
        || key == "/recording/hideIndicatorInCapture"
    {
        return true;
    }
    let Some(sub) = key.strip_prefix("/capture/") else {
        return false;
    };
    if sub.starts_with("regionHistory") {
        return false;
    }
    sub.starts_with("toolbar")
        || sub.starts_with("markup")
        || sub.starts_with("beautyShell")
        || sub.starts_with("actionShortcuts")
        || sub.starts_with("keys")
        || sub.starts_with("shortcut")
        || matches!(
            sub,
            "showCrosshair"
                | "copyColorAutoExit"
                | "reannotateClipboardPolicy"
                | "keepEditableLayers"
                | "sizeUnit"
                | "cornerRadius"
                | "watermarkEnabled"
                | "afterSelectionAction"
                | "detectGranularity"
                | "elementDetectGranularity"
                | "copyToClipboard"
                | "saveToFile"
                | "includeCursor"
                | "format"
                | "quality"
                | "filenameTemplate"
                | "floatingOverlayStyle"
                | "hideAnnotatorToolbarInCapture"
                | "hideGestureTrailInCapture"
                | "hideCaptureAndAssistOverlaysInCapture"
        )
        || sub.starts_with("watermark")
        || sub.starts_with("pin")
}

/// 从 `ConfigStore` 读取并归一化 `/capture` 工具栏与标注/美壳/快捷键配置载荷；
/// 若检测到旧配置 `"shape"` 复合工具，同步自动回写迁移后的规范数组。
pub fn build_capture_toolbar_config_payload(
    cfg: &ConfigStore,
    changed_key: Option<&str>,
) -> Value {
    let mut capture_obj = cfg
        .get_value("/capture")
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}));

    let has_order = capture_obj.get("toolbarOrder").is_some();
    let has_hidden = capture_obj.get("toolbarHidden").is_some();
    let raw_order = parse_string_array(capture_obj.get("toolbarOrder"));
    let raw_hidden = if !has_order && !has_hidden {
        STANDARD_CAPTURE_TOOLBAR_HIDDEN
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        parse_string_array(capture_obj.get("toolbarHidden"))
    };

    let norm_order = normalize_capture_toolbar_order(&raw_order);
    let norm_hidden = normalize_capture_toolbar_hidden(&raw_hidden);

    // 检测到旧 "shape" 项时就地幂等迁移回写，防止下次重启回退丢项
    let order_had_legacy_shape = raw_order.iter().any(|s| s.trim() == "shape");
    let hidden_had_legacy_shape = raw_hidden.iter().any(|s| s.trim() == "shape");
    if order_had_legacy_shape || hidden_had_legacy_shape {
        let _guard = ScopedEchoSuppress::enter();
        if order_had_legacy_shape {
            let _ = cfg.set_value("/capture/toolbarOrder", json!(norm_order));
        }
        if hidden_had_legacy_shape {
            let _ = cfg.set_value("/capture/toolbarHidden", json!(norm_hidden));
        }
    }

    if let Some(obj) = capture_obj.as_object_mut() {
        obj.insert("toolbarOrder".to_string(), json!(norm_order));
        obj.insert("toolbarHidden".to_string(), json!(norm_hidden));
    }

    let markup = capture_obj
        .get("markup")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let beauty_shell = capture_obj
        .get("beautyShell")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let show_crosshair = capture_obj
        .get("showCrosshair")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let copy_color_auto_exit = capture_obj
        .get("copyColorAutoExit")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut action_shortcuts = capture_obj
        .get("actionShortcuts")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut keys = capture_obj
        .get("keys")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    // 镜像前端扁平 `/capture/shortcut{Pin,Ocr,Translate,QrCode,ScrollCapture}`（含 MouseMiddle/MouseX1/MouseX2）
    for (flat_key, nested_key) in [
        ("shortcutPin", "pin"),
        ("shortcutOcr", "ocr"),
        ("shortcutTranslate", "translate"),
        ("shortcutQrCode", "qrCode"),
        ("shortcutScrollCapture", "scrollCapture"),
    ] {
        let flat_val = capture_obj
            .get(flat_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(raw_sc) = flat_val {
            if let Some(obj) = action_shortcuts.as_object_mut() {
                obj.entry(nested_key.to_string())
                    .or_insert_with(|| json!(raw_sc));
            }
            if let Some(obj) = keys.as_object_mut() {
                obj.entry(nested_key.to_string())
                    .or_insert_with(|| json!(raw_sc));
            }
        }
    }
    if let Some(cap_map) = capture_obj.as_object_mut() {
        cap_map.insert("actionShortcuts".to_string(), action_shortcuts.clone());
        cap_map.insert("keys".to_string(), keys.clone());
    }
    let corner_radius = capture_obj
        .get("cornerRadius")
        .and_then(Value::as_i64)
        .or_else(|| cfg.get_value("/screenshot/cornerRadius").and_then(|v| v.as_i64()))
        .unwrap_or(0)
        .clamp(0, 64);
    let detect_granularity = capture_obj
        .get("elementDetectGranularity")
        .or_else(|| capture_obj.get("detectGranularity"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("element")
        .to_string();
    if let Some(cap_map) = capture_obj.as_object_mut() {
        cap_map.insert("cornerRadius".to_string(), json!(corner_radius));
        cap_map.insert("detectGranularity".to_string(), json!(&detect_granularity));
        cap_map.insert(
            "elementDetectGranularity".to_string(),
            json!(&detect_granularity),
        );
    }
    let reannotate_policy = capture_obj
        .get("reannotateClipboardPolicy")
        .and_then(Value::as_str)
        .map(|s| {
            if s.trim().eq_ignore_ascii_case("replace_base") {
                "replace_base"
            } else {
                "append"
            }
        })
        .unwrap_or("append");
    let keep_editable_layers = capture_obj
        .get("keepEditableLayers")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let hide_rec_indicator = cfg
        .get_value("/recording/hideIndicatorInCapture")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let hide_annotator_tb = capture_obj
        .get("hideAnnotatorToolbarInCapture")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let hide_gesture_trail = capture_obj
        .get("hideGestureTrailInCapture")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let hide_capture_assist = capture_obj
        .get("hideCaptureAndAssistOverlaysInCapture")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut payload = json!({
        "toolbarOrder": norm_order,
        "toolbarHidden": norm_hidden,
        "markup": markup,
        "beautyShell": beauty_shell,
        "showCrosshair": show_crosshair,
        "copyColorAutoExit": copy_color_auto_exit,
        "cornerRadius": corner_radius,
        "detectGranularity": detect_granularity,
        "elementDetectGranularity": detect_granularity,
        "actionShortcuts": action_shortcuts,
        "keys": keys,
        "reannotateClipboardPolicy": reannotate_policy,
        "keepEditableLayers": keep_editable_layers,
        "overlayCaptureVisibility": {
            "hideIndicatorInCapture": hide_rec_indicator,
            "hideAnnotatorToolbarInCapture": hide_annotator_tb,
            "hideGestureTrailInCapture": hide_gesture_trail,
            "hideCaptureAndAssistOverlaysInCapture": hide_capture_assist,
        },
        "capture": capture_obj,
    });
    if let Some(k) = changed_key {
        payload["changedKey"] = json!(k);
    }
    payload
}

/// 若 P3 `OverlayHost` 当前活跃，向其广播 `("capture", "toolbarConfigChanged", payload)`。
pub(crate) fn broadcast_capture_toolbar_config_to_overlay(
    cfg: &ConfigStore,
    registry: &ManagedChildRegistry,
    changed_key: Option<&str>,
) -> bool {
    if registry.resident_pid(ResidentRole::OverlayHost).is_none() {
        return false;
    }
    let payload = build_capture_toolbar_config_payload(cfg, changed_key);
    registry.send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("capture", "toolbarConfigChanged", payload),
        OutboundPriority::ControlHigh,
    )
}

/// 在 `ConfigStore` 挂载 `/capture/*` 配置变更监听器：
/// 1. 自动同步 `/capture/reannotateClipboardPolicy` 至 `ClipboardManager`；
/// 2. 实时向活跃 P3 `OverlayHost` 广播 `("capture", "toolbarConfigChanged", payload)`（含 `"shape"` 迁移）。
pub(crate) fn attach_capture_config_sync_watcher(
    cfg: Arc<ConfigStore>,
    registry: Arc<ManagedChildRegistry>,
    coord: Arc<P1RuntimeCoordinator>,
) {
    // 冷启挂载时同步一次已有 /capture/reannotateClipboardPolicy 到 ClipboardManager
    sync_reannotate_policy_into_clipboard_mgr(&cfg, &coord);

    let cfg_cb = Arc::clone(&cfg);
    let _ = cfg.on_change(move |key| {
        if key == WILDCARD_NOTIFICATION_KEY
            || key == "/capture"
            || key == CONFIG_REANNOTATE_CLIPBOARD_POLICY
        {
            sync_reannotate_policy_into_clipboard_mgr(&cfg_cb, &coord);
        }
        if !is_capture_toolbar_sync_config_key(key) {
            return;
        }
        if SUPPRESS_CAPTURE_ECHO_TO_OVERLAY.load(Ordering::Acquire) {
            return;
        }
        let _ = broadcast_capture_toolbar_config_to_overlay(&cfg_cb, &registry, Some(key));
    });
}

fn sync_reannotate_policy_into_clipboard_mgr(cfg: &ConfigStore, coord: &P1RuntimeCoordinator) {
    let want = if sidecar_probe::is_replace_base_reannotate_policy(cfg) {
        SameBaseImagePolicy::ReplaceBase
    } else {
        SameBaseImagePolicy::Append
    };
    let mut s = coord.clipboard_mgr().get_settings();
    if s.same_base_image_policy != want {
        s.same_base_image_policy = want;
        let _ = coord.clipboard_mgr().update_settings(s);
    }
}

/// 解析合法 PNG 字节流与其 IHDR 宽高 `(bytes, width, height)`。
fn resolve_png_bytes_and_dims(payload: &Value) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = if let Some(b64) = payload
        .get("pngBase64")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        decode_base64_bytes(b64).ok()?
    } else {
        let path = payload
            .get("imagePath")
            .or_else(|| payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        std::fs::read(path).ok()?
    };
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let ihdr_w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let ihdr_h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let w = if ihdr_w > 0 {
        ihdr_w
    } else {
        payload.get("width").and_then(Value::as_u64).unwrap_or(0) as u32
    };
    let h = if ihdr_h > 0 {
        ihdr_h
    } else {
        payload.get("height").and_then(Value::as_u64).unwrap_or(0) as u32
    };
    if w == 0 || h == 0 {
        return None;
    }
    Some((bytes, w, h))
}

/// 解析入库策略：优先载荷 `replaceSameBase` / `replaceSameGroup`，缺省读取 `/capture/reannotateClipboardPolicy`。
fn resolve_effective_reannotate_policy(
    coord: &P1RuntimeCoordinator,
    payload: &Value,
) -> SameBaseImagePolicy {
    if let Some(explicit) = payload
        .get("replaceSameBase")
        .or_else(|| payload.get("replaceSameGroup"))
        .and_then(Value::as_bool)
    {
        return if explicit {
            SameBaseImagePolicy::ReplaceBase
        } else {
            SameBaseImagePolicy::Append
        };
    }
    if sidecar_probe::is_replace_base_reannotate_policy(coord.config_store()) {
        SameBaseImagePolicy::ReplaceBase
    } else {
        SameBaseImagePolicy::Append
    }
}

/// 统一处理 P3 重标注完成 (`capture.reannotatedImage`) 与截图复制入库 (`capture.clipboardImageCopied`)。
fn handle_capture_image_clipboard_ingest(
    coord: &Arc<P1RuntimeCoordinator>,
    payload: &Value,
    is_reannotated: bool,
) {
    let Some((bytes, w, h)) = resolve_png_bytes_and_dims(payload) else {
        return;
    };

    let source_app = payload
        .get("sourceApp")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Tools3000.exe");

    let explicit_group = payload
        .get("baseGroupKey")
        .or_else(|| payload.get("sourceGroupKey"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let effective_group_key = explicit_group
        .or_else(|| {
            sidecar_probe::probe_sidecar_base_hash_from_png_bytes(coord.data_dir(), &bytes)
        })
        .unwrap_or_default();

    let source_clipboard_id = payload
        .get("sourceClipboardId")
        .or_else(|| payload.get("clipboardItemId"))
        .or_else(|| payload.get("itemId"))
        .and_then(Value::as_u64)
        .filter(|&id| id != 0);

    let policy = resolve_effective_reannotate_policy(coord, payload);
    let fallback_same_base_ids = if policy.should_replace_same_group() && !effective_group_key.is_empty()
    {
        sidecar_probe::find_same_base_clipboard_image_ids(coord, &effective_group_key, true)
    } else {
        Vec::new()
    };

    let res = coord
        .clipboard_mgr()
        .ingest_reannotated_image_png(ReannotatedImageIngestRequest {
            png_bytes: &bytes,
            width: w,
            height: h,
            source_app,
            base_group_key: &effective_group_key,
            source_clipboard_id,
            fallback_same_base_ids: &fallback_same_base_ids,
            policy,
        });

    if res.item_id != 0 {
        let explicit_seq = payload
            .get("sequenceNumber")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .filter(|&v| v != 0);
        let skip_bypass = payload
            .get("skipClipboardBypass")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let seq = if let Some(s) = explicit_seq {
            s
        } else if !skip_bypass {
            #[cfg(windows)]
            {
                unsafe { GetClipboardSequenceNumber() }
            }
            #[cfg(not(windows))]
            {
                0
            }
        } else {
            0
        };
        if seq != 0 {
            coord.clipboard_mgr().begin_internal_clipboard_bypass();
            coord.clipboard_mgr().end_internal_clipboard_bypass(seq);
        }

        // 若 GpuiHost 活跃，主动将含真实 hasSidecar 的最新详情同步给 P2，确保缩略图与徽章即时更新
        if coord
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            .is_some()
            && let Some(mut item) = coord.clipboard_mgr().get_item_json(res.item_id)
        {
            let has_sc = payload
                .get("hasSidecar")
                .and_then(Value::as_bool)
                .filter(|&flag| flag)
                .unwrap_or_else(|| sidecar_probe::sidecar_exists_for_image_item(coord, &item));
            if let Some(obj) = item.as_object_mut() {
                obj.insert("hasSidecar".to_string(), json!(has_sc));
            }
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(
                    "clipboard",
                    "setItemDetail",
                    json!({ "id": res.item_id, "item": item }),
                ),
                OutboundPriority::ControlHigh,
            );
        }

        if is_reannotated {
            t3k_info!(
                "P3 重标注成品已回写剪贴板: id={}, policy={}, replaced={}, removedDups={}, groupKeyLen={}",
                res.item_id,
                policy.as_str(),
                res.replaced_existing,
                res.removed_duplicate_count,
                effective_group_key.len()
            );
        }
    }
}

/// 处理 P3 上行 `capture.toolbarConfigChanged`（或 `capture.settingsChanged` / `capture.prefsChanged`）：
/// 归一化（含 `"shape"` 3/4 项展开）持久化至 P1 `ConfigStore`，并广播 `capture:toolbarConfigChanged` 刷新 P2 设置页。
fn handle_overlay_toolbar_config_changed(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let _echo_guard = ScopedEchoSuppress::enter();
    let cfg = coord.config_store();
    let mut norm_order_out: Option<Vec<String>> = None;
    let mut norm_hidden_out: Option<Vec<String>> = None;

    if let Some(arr) = payload.get("toolbarOrder").and_then(Value::as_array) {
        let raw: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let norm = normalize_capture_toolbar_order(&raw);
        let _ = cfg.set_value("/capture/toolbarOrder", json!(norm));
        norm_order_out = Some(norm);
    }
    if let Some(arr) = payload.get("toolbarHidden").and_then(Value::as_array) {
        let raw: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let norm = normalize_capture_toolbar_hidden(&raw);
        let _ = cfg.set_value("/capture/toolbarHidden", json!(norm));
        norm_hidden_out = Some(norm);
    }

    for sub_key in [
        "markup",
        "beautyShell",
        "showCrosshair",
        "copyColorAutoExit",
        "sizeUnit",
        "cornerRadius",
        "detectGranularity",
        "elementDetectGranularity",
        "shortcutPin",
        "shortcutOcr",
        "shortcutTranslate",
        "shortcutQrCode",
        "shortcutScrollCapture",
        "actionShortcuts",
        "keys",
        "toolbarCustomizerHintSeen",
        "toolbarShortcutsHintSeen",
    ] {
        if let Some(val) = payload.get(sub_key) {
            let ptr = format!("/capture/{sub_key}");
            if let Err(err) = cfg.set_value(&ptr, val.clone()) {
                t3k_warn!("同步 P3 截图配置子键失败: ptr={ptr}, err={err}");
            }
            if sub_key == "cornerRadius" {
                let _ = cfg.set_value("/screenshot/cornerRadius", val.clone());
            } else if sub_key == "detectGranularity" {
                let _ = cfg.set_value("/capture/elementDetectGranularity", val.clone());
            } else if sub_key == "elementDetectGranularity" {
                let _ = cfg.set_value("/capture/detectGranularity", val.clone());
            }
        }
    }

    coord.flush_persisted_config_now();

    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        let mut ev_payload = json!({});
        if let Some(order) = norm_order_out {
            ev_payload["toolbarOrder"] = json!(order);
        }
        if let Some(hidden) = norm_hidden_out {
            ev_payload["toolbarHidden"] = json!(hidden);
        }
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("capture", "capture:toolbarConfigChanged", ev_payload),
            OutboundPriority::Normal,
        );
    }
}

/// 构造发往 P2 `GpuiHost` 的设置页跳转命令载荷（完整保留 `page` 与可选 `subTab`）。
pub(crate) fn build_settings_navigate_payload(
    target: &str,
    method: &str,
    payload: &Value,
) -> Value {
    let default_page = if target == "capture" || method.starts_with("capture.") {
        "capture"
    } else if target == "translate" || method.starts_with("translate.") {
        "translate"
    } else if target == "dialog" || method.starts_with("dialog.") {
        "dialog_enhancer"
    } else {
        "capture"
    };
    let page = payload
        .get("page")
        .or_else(|| payload.get("navId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_page);

    let default_sub_tab = if method == "capture.editShortcuts"
        || (target == "capture" && method == "editShortcuts")
    {
        Some("shortcuts")
    } else {
        None
    };
    let sub_tab = payload
        .get("subTab")
        .or_else(|| payload.get("sub_tab"))
        .or_else(|| payload.get("tab"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(default_sub_tab);

    let mut out = json!({ "page": page });
    if let Some(st) = sub_tab {
        out["subTab"] = json!(st);
    }
    out
}

/// 拦截并处理来自 P3 `OverlayHost` 的截图重标注、工具栏配置回传与跳转设置中心上行事件。
pub(crate) fn try_handle_capture_sync_inbound(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();

    // 1. P3 独立重标注完成回写事件 `capture.reannotatedImage`
    if method == "capture.reannotatedImage"
        || (target == "capture" && method == "reannotatedImage")
    {
        handle_capture_image_clipboard_ingest(coord, &env.payload, true);
        return true;
    }

    // 2. 截屏复制图片直通入库（升级支持 baseGroupKey / sourceClipboardId / replaceSameBase / policy）
    if method == "capture.clipboardImageCopied"
        || (target == "capture" && method == "clipboardImageCopied")
    {
        handle_capture_image_clipboard_ingest(coord, &env.payload, false);
        return true;
    }

    // 3. P3 现场修改工具栏排序/显隐/标注偏好回传 -> 写盘 + 通知 P2 设置页热刷
    if matches!(
        method,
        "capture.toolbarConfigChanged" | "capture.settingsChanged" | "capture.prefsChanged"
    ) || (target == "capture"
        && matches!(
            method,
            "toolbarConfigChanged" | "settingsChanged" | "prefsChanged"
        ))
    {
        handle_overlay_toolbar_config_changed(coord, &env.payload);
        return true;
    }

    // 4. P3 自定义工具栏「编辑快捷键」/ 各类打开设置请求 -> 拉起 P2 GPUI 设置中心并直达对应 page + subTab
    let is_settings_nav = matches!(
        method,
        "settings.navigate"
            | "settings.openSettings"
            | "settings.show"
            | "settings.openPage"
            | "capture.openSettings"
            | "capture.editShortcuts"
            | "openSettings"
            | "ui.openSettings"
    ) || (target == "settings"
        && matches!(method, "navigate" | "openSettings" | "show" | "openPage"))
        || (target == "capture" && matches!(method, "openSettings" | "editShortcuts"))
        || (target == "ui" && method == "openSettings");

    if is_settings_nav {
        let now_ms = monotonic_ms();
        let nav_payload = build_settings_navigate_payload(target, method, &env.payload);
        let _ = coord.registry().ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(coord.bridge())),
            None,
            false,
            now_ms,
        );
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd("settings", "navigate", nav_payload),
            OutboundPriority::ControlHigh,
        );
        return true;
    }

    false
}
