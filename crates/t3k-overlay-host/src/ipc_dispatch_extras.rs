//! IPC 分发增量扩展与兼容适配辅助 (`ipc_dispatch_extras.rs`)。
//!
//! 从 `ipc_dispatch.rs` 外抽体积控制与跨契约适配逻辑，保障 `ipc_dispatch.rs` 严守
//! `<= 2200` 行架构红线：
//! - `P0-12`：`history.editMarkup` 支持仅传 `id` 时反查 `capture_memory_history.json`；
//! - `P0-13`：选区/矩形解析全兼容 `l/t/r/b`、`left/top/right/bottom` 与 `x/y/width/height`；
//! - `P1`：`ocr.resultReady` 遵守 `/ocr/copyResult`、`/ocr/capturePresentation` 与 `/ocr/inPlaceCanvasStyle`。

use std::path::{Path, PathBuf};

use serde_json::Value;
use t3k_graphics::RectI;
use t3k_ocr::types::{OcrPageExtraction, OcrResult};
use t3k_ocr::ui::result_window::OcrInPlaceStyle;

use crate::capture::live_window::hud_renderer::copy_text_to_clipboard;
use crate::native_win::{load_sandbox_config, query_primary_work_area};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_overlay::query_active_monitor_work_area;
use crate::overlays::toast_and_queue::global_toast_overlay;
use crate::studio_ocr::ocr_result::extras::{
    build_ocr_image_from_payload, parse_ocr_show_result_payload,
};
use crate::studio_ocr::ocr_result::global_ocr_result_window;
use crate::studio_ocr::transient_overlay::TransientResultOverlay;

/// 全兼容解析 `l/t/r/b`、`left/top/right/bottom` 或 `x/y/w/h` / `width/height` 矩形（含多屏负坐标）。
pub(crate) fn parse_ltrb_or_xywh_rect_opt(v: Option<&Value>) -> Option<RectI> {
    let r = v?;
    let left = r
        .get("left")
        .or_else(|| r.get("l"))
        .or_else(|| r.get("x"))
        .and_then(Value::as_i64)? as i32;
    let top = r
        .get("top")
        .or_else(|| r.get("t"))
        .or_else(|| r.get("y"))
        .and_then(Value::as_i64)? as i32;
    let right = if let Some(rt) = r.get("right").or_else(|| r.get("r")).and_then(Value::as_i64) {
        rt as i32
    } else {
        let w = r
            .get("width")
            .or_else(|| r.get("w"))
            .and_then(Value::as_i64)?;
        left + (w as i32).max(1)
    };
    let bottom = if let Some(bt) = r
        .get("bottom")
        .or_else(|| r.get("b"))
        .and_then(Value::as_i64)
    {
        bt as i32
    } else {
        let h = r
            .get("height")
            .or_else(|| r.get("h"))
            .and_then(Value::as_i64)?;
        top + (h as i32).max(1)
    };
    let rect = RectI::new(left, top, right, bottom);
    rect.is_valid().then_some(rect)
}

/// 兼容默认值回退的矩形解析。
pub(crate) fn parse_rect_with_fallback(v: Option<&Value>, fallback: RectI) -> RectI {
    if let Some(exact) = parse_ltrb_or_xywh_rect_opt(v) {
        return exact;
    }
    let Some(r) = v else {
        return fallback;
    };
    let left = r
        .get("x")
        .or_else(|| r.get("left"))
        .or_else(|| r.get("l"))
        .and_then(Value::as_i64)
        .unwrap_or(fallback.left as i64) as i32;
    let top = r
        .get("y")
        .or_else(|| r.get("top"))
        .or_else(|| r.get("t"))
        .and_then(Value::as_i64)
        .unwrap_or(fallback.top as i64) as i32;
    let w = r
        .get("width")
        .or_else(|| r.get("w"))
        .and_then(Value::as_i64)
        .unwrap_or(fallback.width() as i64) as i32;
    let h = r
        .get("height")
        .or_else(|| r.get("h"))
        .and_then(Value::as_i64)
        .unwrap_or(fallback.height() as i64) as i32;
    RectI::new(left, top, left + w.max(1), top + h.max(1))
}

fn value_id_matches(item_id: Option<&Value>, target: &str) -> bool {
    let Some(v) = item_id else {
        return false;
    };
    if let Some(s) = v.as_str() {
        return s.trim() == target;
    }
    if let Some(n) = v.as_i64() {
        return n.to_string() == target;
    }
    if let Some(u) = v.as_u64() {
        return u.to_string() == target;
    }
    false
}

/// 从指定数据目录的历史文件中按 `id` 反查截图路径。
pub(crate) fn lookup_history_image_path_in_dir(data_dir: &Path, target_id: &str) -> Option<String> {
    let needle = target_id.trim();
    if needle.is_empty() {
        return None;
    }
    for file_name in ["capture_memory_history.json", "capture_history.json"] {
        let path = data_dir.join(file_name);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        for item in items {
            if value_id_matches(item.get("id"), needle)
                && let Some(p) = item
                    .get("imagePath")
                    .or_else(|| item.get("path"))
                    .or_else(|| item.get("filePath"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                return Some(p.to_string());
            }
        }
    }
    None
}

/// 解析 `history.editMarkup` / `capture.editImageWithSidecar`：同时识别 `id` / `imagePath` / `path`。
pub(crate) fn resolve_edit_markup_payload_in_dir(payload: &Value, data_dir: &Path) -> Value {
    let has_path = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_path {
        return payload.clone();
    }

    let id_str = payload.get("id").and_then(|v| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| v.as_i64().map(|n| n.to_string()))
            .or_else(|| v.as_u64().map(|u| u.to_string()))
    });
    let mut out = if payload.is_object() {
        payload.clone()
    } else {
        serde_json::json!({})
    };
    if let Some(id_val) = id_str
        && let Some(found_path) = lookup_history_image_path_in_dir(data_dir, &id_val)
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("imagePath".to_string(), Value::String(found_path.clone()));
        obj.insert("path".to_string(), Value::String(found_path));
    }
    out
}

/// 默认沙箱目录版本的 `history.editMarkup` 载荷归一化入口。
pub(crate) fn resolve_edit_markup_payload(payload: &Value) -> Value {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir: PathBuf = t3k_system::resolve_app_data_directory(&ns).path;
    resolve_edit_markup_payload_in_dir(payload, &app_dir)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OcrDispatchPrefs {
    pub copy_result: bool,
    pub capture_presentation: String,
    pub inplace_canvas_style: OcrInPlaceStyle,
}

/// 从配置节点读取 `/ocr/copyResult`、`/ocr/capturePresentation`、`/ocr/inPlaceCanvasStyle`。
pub(crate) fn read_ocr_dispatch_prefs_from_cfg(cfg: &Value) -> OcrDispatchPrefs {
    let ocr = cfg.get("ocr");
    let copy_result = ocr
        .and_then(|o| o.get("copyResult"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let capture_presentation = ocr
        .and_then(|o| o.get("capturePresentation"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "workbench".to_string());
    let style_raw = ocr
        .and_then(|o| o.get("inPlaceCanvasStyle"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "overlay".to_string());
    let inplace_canvas_style = match style_raw.as_str() {
        "clean" | "white" | "paper" => OcrInPlaceStyle::CleanLayout,
        _ => OcrInPlaceStyle::Overlay,
    };
    OcrDispatchPrefs {
        copy_result,
        capture_presentation,
        inplace_canvas_style,
    }
}

/// 主线程处理 `ocr.resultReady`：按 `copyResult` / `capturePresentation` / `inPlaceCanvasStyle` 精准分流。
pub(crate) fn dispatch_ocr_result_ready_on_main_thread(payload: &Value) {
    let cfg = load_sandbox_config();
    let prefs = read_ocr_dispatch_prefs_from_cfg(&cfg);
    let presentation = payload
        .get("capturePresentation")
        .or_else(|| payload.get("presentation"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or(prefs.capture_presentation);
    let copy_result = payload
        .get("copyResult")
        .and_then(Value::as_bool)
        .unwrap_or(prefs.copy_result);

    let parsed = parse_ocr_show_result_payload(payload);
    let final_lines: Vec<OcrResult> = if !parsed.lines.is_empty() {
        parsed.lines
    } else if !parsed.text.is_empty() {
        parsed
            .text
            .lines()
            .map(|ln| OcrResult {
                text: ln.to_string(),
                ..Default::default()
            })
            .collect()
    } else {
        Vec::new()
    };

    let full_text = if !parsed.text.trim().is_empty() {
        parsed.text.clone()
    } else {
        final_lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    if (copy_result || presentation == "silent_copy") && !full_text.is_empty() {
        let _ = copy_text_to_clipboard(&full_text);
    }

    if presentation == "silent_copy" {
        let i18n = OverlayI18n::global();
        let msg = if full_text.is_empty() {
            i18n.tr("未检测到文字", "No text recognized")
        } else {
            i18n.tr("已识别并复制文字到剪贴板", "OCR text copied to clipboard")
        };
        if let Ok(mut toast) = global_toast_overlay().lock() {
            let work = query_active_monitor_work_area(query_primary_work_area());
            let _ = toast.show(&msg, work);
        }
        return;
    }

    if presentation == "ephemeral" {
        let _ = TransientResultOverlay::global().spawn_overlay_from_ipc_payload(payload);
        return;
    }

    if let Ok(mut g) = global_ocr_result_window().lock() {
        let img = build_ocr_image_from_payload(
            parsed.width,
            parsed.height,
            &parsed.image_path,
            &parsed.image_base64,
        );
        let page = OcrPageExtraction {
            lines: final_lines,
            active_engine: parsed.active_engine,
            elapsed_ms: parsed.elapsed_ms,
            ..Default::default()
        };
        g.set_inplace_style(prefs.inplace_canvas_style);
        let _ = g.open_with_extraction_extras(img, page, parsed.extras);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ltrb_short_aliases_and_history_edit_markup_id_lookup_work() {
        let r = parse_ltrb_or_xywh_rect_opt(Some(&json!({
            "l": -120,
            "t": 40,
            "r": 480,
            "b": 340
        })))
        .expect("l/t/r/b short keys must parse");
        assert_eq!(r, RectI::new(-120, 40, 480, 340));

        let dir = std::env::temp_dir().join(format!("t3k_ipc_extras_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("capture_memory_history.json"),
            serde_json::to_string(&json!([
                { "id": "shot-99", "imagePath": "C:\\shots\\shot_99.png" }
            ]))
            .unwrap(),
        )
        .unwrap();

        let resolved = resolve_edit_markup_payload_in_dir(&json!({ "id": "shot-99" }), &dir);
        assert_eq!(resolved["imagePath"], json!("C:\\shots\\shot_99.png"));
        assert_eq!(resolved["path"], json!("C:\\shots\\shot_99.png"));

        let prefs = read_ocr_dispatch_prefs_from_cfg(&json!({
            "ocr": {
                "copyResult": false,
                "capturePresentation": "ephemeral",
                "inPlaceCanvasStyle": "clean"
            }
        }));
        assert!(!prefs.copy_result);
        assert_eq!(prefs.capture_presentation, "ephemeral");
        assert_eq!(prefs.inplace_canvas_style, OcrInPlaceStyle::CleanLayout);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
