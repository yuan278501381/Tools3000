//! 4 段式动作流 (`ActionPipelineEngine`) 跨领域步骤、选区触发、输入采集与 10 项输出分发接线。
//!
//! 对照 `main:ActionPipelineEngine.cpp` + `main:InPlaceTextReplacer.cpp` 实现完整闭环：
//! - 全量跨领域步骤：`translate`、`zh_convert`/`zh_toggle`/`zh_to_traditional|zh_s2t`/`zh_to_simplified|zh_t2s`、
//!   `ocr`/`ocr_extract`、`ocr_vlm`、`qr_decode`、`image_translate`、`image_copy`、`image_save`、
//!   `lua_inline`、`lua:<name>`、`external_script`、`file_hash`；
//! - `input_source == "region_capture"` 选区工作流派发钩子；
//! - 段 2 实时输入采集（选区文本 / 前台选中文件 / 剪贴板文本与图像）；
//! - 段 4 全量输出分发（含 `replace_inplace` 5 道只读护栏无缝降级浮窗、`open_translator`、`web_search`、
//!   `pin_clipboard`、`save_file`、`toast` 等）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use t3k_actions::{ActionPipelineEngine, DetectedContextSnapshot, WorkflowDefinition};
use t3k_extension_sdk::RpcRequest;
use t3k_logging::t3k_info;
use t3k_translate::TranslateService;

use crate::managed_registry::WorkerMode;
use crate::runtime_wiring::P1RuntimeCoordinator;

use super::action_script_runner::{
    HostTextExpanderLuaEvaluator, run_named_lua_step, run_trusted_lua_inline,
    run_workflow_external_script,
};
use super::{
    build_quicklook_adapter_settings, is_zh_ui, read_current_clipboard_unicode_text,
    resolve_foreground_selected_file, send_gpui_cmd, send_overlay_cmd, show_osd_toast,
};

static WORKFLOW_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn is_vision_workflow(wf: &WorkflowDefinition) -> bool {
    wf.steps.iter().any(|s| {
        matches!(
            s.trim(),
            "ocr"
                | "ocr_extract"
                | "ocr_vlm"
                | "qr_decode"
                | "image_translate"
                | "image_copy"
                | "image_save"
        )
    })
}

fn is_image_file_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| {
            matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff" | "ico" | "avif"
            )
        })
}

/// 若给定文本为已存在的图片文件路径则直接返回；否则尝试把当前系统剪贴板图像写入临时 PNG 返回路径。
fn resolve_image_input_path(raw_input: &str, data_dir: &Path) -> Result<(PathBuf, bool), String> {
    let candidate = raw_input
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"');
    if !candidate.is_empty() {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Ok((p, false));
        }
    }

    if let Some(clip_img) = crate::input_exec::read_clipboard_image_png()
        && !clip_img.png_bytes.is_empty()
    {
        let tmp_dir = data_dir.join("tmp_worker_jobs");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let seq = WORKFLOW_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = tmp_dir.join(format!("wf_img_{}_{}.png", std::process::id(), seq));
        std::fs::write(&tmp_path, &clip_img.png_bytes)
            .map_err(|e| format!("write_clipboard_image_failed:{e}"))?;
        return Ok((tmp_path, true));
    }

    Err("vision_step_requires_image_path_or_clipboard_image".to_string())
}

fn run_local_ocr_step(
    input: &str,
    coord: &P1RuntimeCoordinator,
) -> Result<String, String> {
    let (img_path, is_tmp) = resolve_image_input_path(input, coord.data_dir())?;
    let cfg = coord.config_store();
    let res = crate::rpc_domains::dispatch_p4_worker_job(
        coord.registry(),
        coord.data_dir(),
        WorkerMode::Ocr,
        json!({
            "imagePath": img_path.display().to_string(),
            "language": "auto",
            "modelDir": coord.data_dir().join("models").join("ocr").display().to_string(),
            "computeBackend": cfg.get_or("/ocr/computeBackend", "auto".to_string()),
            "safeCpuMode": cfg.get_or("/ocr/safeCpuMode", false),
            "modelTier": cfg.get_or("/ocr/modelTier", "mobile".to_string()),
            "scriptMode": cfg.get_or("/ocr/scriptMode", "auto".to_string()),
        }),
    );
    if is_tmp {
        let _ = std::fs::remove_file(&img_path);
    }
    if let Some(txt) = res
        .get("mergedText")
        .or_else(|| res.get("text"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        Ok(txt.to_string())
    } else {
        Err(res
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("ocr_step_empty_result")
            .to_string())
    }
}

fn run_chinese_convert_step(
    input: &str,
    wf: &WorkflowDefinition,
    cfg: &t3k_config::ConfigStore,
    forced_dir: Option<crate::opencc::ChineseConvertDirection>,
) -> Result<String, String> {
    let profile_raw = cfg.get_or("/translate/zhConvertProfile", "standard".to_string());
    let profile = crate::opencc::ChineseConvertProfile::parse(&profile_raw);
    let dir = forced_dir.unwrap_or_else(|| {
        if wf.target_lang.eq_ignore_ascii_case("zh-TW")
            || wf.target_lang.eq_ignore_ascii_case("s2t")
        {
            crate::opencc::ChineseConvertDirection::ToTraditional
        } else if wf.target_lang.eq_ignore_ascii_case("zh-CN")
            || wf.target_lang.eq_ignore_ascii_case("t2s")
        {
            crate::opencc::ChineseConvertDirection::ToSimplified
        } else {
            crate::opencc::ChineseConvertDirection::Auto
        }
    });
    Ok(crate::opencc::convert_chinese_script(input, dir, profile).text)
}

fn resolve_capture_save_dir(coord: &P1RuntimeCoordinator) -> PathBuf {
    coord
        .config_store()
        .get_value("/capture/savePath")
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| coord.data_dir().join("captures"))
}

fn format_timestamp_slug() -> String {
    let dt = crate::input_exec::current_local_datetime();
    let seq = WORKFLOW_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}_{}",
        dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second, seq
    )
}

fn sanitize_file_stem(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "workflow".to_string()
    } else {
        trimmed.chars().take(40).collect()
    }
}

// ── 原位替换 5 道只读护栏（1:1 对照 main:ui/InPlaceTextReplacer.cpp） ──────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FocusFingerprint {
    foreground_hwnd: isize,
    gui_thread_id: u32,
    focus_control_hwnd: isize,
}

#[cfg(windows)]
mod inplace_guard {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_ButtonControlTypeId,
        UIA_DocumentControlTypeId, UIA_HeaderItemControlTypeId, UIA_HyperlinkControlTypeId,
        UIA_ImageControlTypeId, UIA_IsReadOnlyAttributeId, UIA_IsValuePatternAvailablePropertyId,
        UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_StatusBarControlTypeId,
        UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TextPatternId,
        UIA_TreeItemControlTypeId, UIA_ValueIsReadOnlyPropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
        GetWindowLongPtrW, GetWindowThreadProcessId, IsWindow,
    };

    use super::FocusFingerprint;

    const ES_READONLY: isize = 0x0800;
    const VT_BOOL_RAW: u16 = 11;

    /// 从 Win32 `VARIANT` 内存布局安全提取 `VT_BOOL` 值（offset 0 = vt, offset 8 = VARIANT_BOOL）。
    fn variant_as_bool(v: &VARIANT) -> Option<bool> {
        unsafe {
            let base = (v as *const VARIANT).cast::<u8>();
            let vt = std::ptr::read_unaligned(base.cast::<u16>());
            if vt == VT_BOOL_RAW {
                let raw_bool = std::ptr::read_unaligned(base.add(8).cast::<i16>());
                Some(raw_bool != 0)
            } else {
                None
            }
        }
    }

    pub fn capture_focus_fingerprint(preferred_hwnd: isize) -> FocusFingerprint {
        let mut fp = FocusFingerprint::default();
        unsafe {
            let cand = HWND(preferred_hwnd as *mut c_void);
            let fg = if !cand.0.is_null() && IsWindow(Some(cand)).as_bool() {
                cand
            } else {
                GetForegroundWindow()
            };
            if fg.0.is_null() || !IsWindow(Some(fg)).as_bool() {
                return fp;
            }
            fp.foreground_hwnd = fg.0 as isize;
            let mut pid = 0u32;
            fp.gui_thread_id = GetWindowThreadProcessId(fg, Some(&mut pid));
            let mut gti = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..GUITHREADINFO::default()
            };
            if fp.gui_thread_id != 0 && GetGUIThreadInfo(fp.gui_thread_id, &mut gti).is_ok() {
                let focus = if !gti.hwndFocus.0.is_null() {
                    gti.hwndFocus
                } else {
                    gti.hwndActive
                };
                fp.focus_control_hwnd = focus.0 as isize;
            }
        }
        fp
    }

    fn is_likely_readonly_control_type(ctrl_id: i32) -> bool {
        ctrl_id == UIA_TextControlTypeId.0
            || ctrl_id == UIA_HyperlinkControlTypeId.0
            || ctrl_id == UIA_ImageControlTypeId.0
            || ctrl_id == UIA_ButtonControlTypeId.0
            || ctrl_id == UIA_ListItemControlTypeId.0
            || ctrl_id == UIA_TreeItemControlTypeId.0
            || ctrl_id == UIA_MenuItemControlTypeId.0
            || ctrl_id == UIA_TabItemControlTypeId.0
            || ctrl_id == UIA_HeaderItemControlTypeId.0
            || ctrl_id == UIA_StatusBarControlTypeId.0
    }

    /// 5 道只读护栏探测当前焦点控件是否可编辑：
    /// 1. 捕获 `FocusFingerprint`；
    /// 2. 经典 Win32 `Edit` / `RichEdit` 快速检查 `ES_READONLY`；
    /// 3. UIA `ValuePattern` 检查 `ValueIsReadOnly`；
    /// 4. 无 `ValuePattern` 时检查 `IsEnabled` / `IsKeyboardFocusable` / 10 类只读控件类型；
    /// 5. `UIA_DocumentControlTypeId` 检查 `TextPattern` 选区或文档范围的 `UIA_IsReadOnlyAttributeId == FALSE`。
    ///
    /// 返回 `(editable, confirmed_readonly, focus_fingerprint)`。
    pub fn probe_focused_control_editable(preferred_hwnd: isize) -> (bool, bool, FocusFingerprint) {
        let fp = capture_focus_fingerprint(preferred_hwnd);

        // 护栏 2：Win32 Edit / RichEdit 零 COM 快速探测
        if fp.focus_control_hwnd != 0 {
            let focus_hwnd = HWND(fp.focus_control_hwnd as *mut c_void);
            unsafe {
                if IsWindow(Some(focus_hwnd)).as_bool() {
                    let mut buf = [0u16; 64];
                    let len = GetClassNameW(focus_hwnd, &mut buf);
                    if len > 0 {
                        let cls = String::from_utf16_lossy(&buf[..len as usize]);
                        let cls_low = cls.to_ascii_lowercase();
                        if cls_low == "edit" || cls_low.contains("richedit") {
                            let style = GetWindowLongPtrW(focus_hwnd, GWL_STYLE);
                            let ro = (style & ES_READONLY) != 0;
                            return (!ro, ro, fp);
                        }
                    }
                }
            }
        }

        // 护栏 3/4/5：UIA 通用只读探测
        unsafe {
            let co_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let need_uninit = co_hr.is_ok();
            let mut editable = true;
            let mut confirmed_readonly = false;

            if let Ok(uia) =
                CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                && let Ok(focused) = uia.GetFocusedElement()
            {
                let ctrl_type = focused.CurrentControlType().map(|c| c.0).unwrap_or(0);
                let has_value_pattern = focused
                    .GetCurrentPropertyValue(UIA_IsValuePatternAvailablePropertyId)
                    .ok()
                    .and_then(|v| variant_as_bool(&v))
                    .unwrap_or(false);

                if has_value_pattern {
                    if focused
                        .GetCurrentPropertyValue(UIA_ValueIsReadOnlyPropertyId)
                        .ok()
                        .and_then(|v| variant_as_bool(&v))
                        == Some(true)
                    {
                        confirmed_readonly = true;
                        editable = false;
                    }
                } else {
                    let is_enabled = focused
                        .CurrentIsEnabled()
                        .map(|b| b.as_bool())
                        .unwrap_or(true);
                    let is_focusable = focused
                        .CurrentIsKeyboardFocusable()
                        .map(|b| b.as_bool())
                        .unwrap_or(true);

                    if !is_enabled || !is_focusable || is_likely_readonly_control_type(ctrl_type) {
                        confirmed_readonly = true;
                        editable = false;
                    } else if ctrl_type == UIA_DocumentControlTypeId.0 {
                        let mut document_confirmed_editable = false;
                        if let Ok(text_pat) =
                            focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                        {
                            let probe_range = text_pat
                                .GetSelection()
                                .ok()
                                .and_then(|sel| {
                                    let len = sel.Length().unwrap_or(0);
                                    if len > 0 { sel.GetElement(0).ok() } else { None }
                                })
                                .or_else(|| text_pat.DocumentRange().ok());

                            if let Some(range) = probe_range
                                && range
                                    .GetAttributeValue(UIA_IsReadOnlyAttributeId)
                                    .ok()
                                    .and_then(|v| variant_as_bool(&v))
                                    == Some(false)
                            {
                                document_confirmed_editable = true;
                            }
                        }
                        if !document_confirmed_editable {
                            confirmed_readonly = true;
                            editable = false;
                        }
                    }
                }
            }

            if need_uninit {
                CoUninitialize();
            }
            (editable, confirmed_readonly, fp)
        }
    }

    pub fn verify_focus_fingerprint(before: FocusFingerprint, after: FocusFingerprint) -> bool {
        if before.foreground_hwnd == 0 || after.foreground_hwnd == 0 {
            return false;
        }
        if before.foreground_hwnd != after.foreground_hwnd {
            return false;
        }
        if before.gui_thread_id != 0
            && after.gui_thread_id != 0
            && before.gui_thread_id != after.gui_thread_id
        {
            return false;
        }
        true
    }
}

#[cfg(not(windows))]
mod inplace_guard {
    use super::FocusFingerprint;

    pub fn capture_focus_fingerprint(_preferred_hwnd: isize) -> FocusFingerprint {
        FocusFingerprint::default()
    }

    pub fn probe_focused_control_editable(_preferred_hwnd: isize) -> (bool, bool, FocusFingerprint) {
        (true, false, FocusFingerprint::default())
    }

    pub fn verify_focus_fingerprint(_before: FocusFingerprint, _after: FocusFingerprint) -> bool {
        true
    }
}

/// 为 `ActionPipelineEngine` 注入全量跨领域步骤、选区触发钩子、段 2 输入采集器与段 4 全量输出分发器，
/// 并为 `TextExpanderManager` 注入 Lua + 外部脚本动态模板求值器。
pub fn wire_action_pipeline_and_text_expander_extensions(
    pipeline: &Arc<ActionPipelineEngine>,
    coord: &Arc<P1RuntimeCoordinator>,
    translate_svc: &Arc<TranslateService>,
) {
    // 1. TextExpander Lua + ExternalScript 动态模板求值器
    coord
        .text_expander_mgr()
        .set_dynamic_evaluator(Arc::new(HostTextExpanderLuaEvaluator));

    // 2. ActionPipeline 跨领域步骤注册
    let tr_svc = Arc::clone(translate_svc);
    let cfg_tr = Arc::clone(coord.config_store());
    pipeline.register_text_step("translate", move |input, wf, _vars| {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty_input".to_string());
        }
        let settings = tr_svc.load_settings();
        let ui_lang = cfg_tr.get_or("/general/language", "zh-CN".to_string());
        let dst = if wf.target_lang.trim().is_empty() || wf.target_lang.eq_ignore_ascii_case("auto") {
            t3k_translate::resolve_effective_target_language(
                &[trimmed.to_string()],
                &settings.target_lang,
                &settings.secondary_target_lang,
                &ui_lang,
            )
        } else {
            wf.target_lang.trim().to_string()
        };
        let res = tr_svc.engine_executor().translate_single(
            &settings.active_profile_id,
            trimmed,
            "auto",
            &dst,
            &settings,
        );
        if res.success && !res.translated_text.is_empty() {
            Ok(res.translated_text)
        } else {
            Err(if res.error_detail.is_empty() {
                res.error_code
            } else {
                res.error_detail
            })
        }
    });

    // 简繁转换全系别名（直连 OpenCC 词典引擎与用户档位配置）
    for (step_name, forced_dir) in [
        ("zh_convert", None),
        (
            "zh_toggle",
            Some(crate::opencc::ChineseConvertDirection::Auto),
        ),
        (
            "zh_to_traditional",
            Some(crate::opencc::ChineseConvertDirection::ToTraditional),
        ),
        (
            "zh_s2t",
            Some(crate::opencc::ChineseConvertDirection::ToTraditional),
        ),
        (
            "zh_to_simplified",
            Some(crate::opencc::ChineseConvertDirection::ToSimplified),
        ),
        (
            "zh_t2s",
            Some(crate::opencc::ChineseConvertDirection::ToSimplified),
        ),
    ] {
        let cfg_zh = Arc::clone(coord.config_store());
        pipeline.register_text_step(step_name, move |input, wf, _vars| {
            run_chinese_convert_step(input, wf, &cfg_zh, forced_dir)
        });
    }

    // 本地 OCR (`ocr` / `ocr_extract`)：同时支持图片路径与剪贴板图片
    for step_name in ["ocr", "ocr_extract"] {
        let coord_ocr = Arc::downgrade(coord);
        pipeline.register_text_step(step_name, move |input, _wf, _vars| {
            let Some(c) = coord_ocr.upgrade() else {
                return Err("host_coordinator_dropped".to_string());
            };
            run_local_ocr_step(input, &c)
        });
    }

    // 云端 VLM 视觉识别 (`ocr_vlm`)：复走已注册 `ocr.recognizeVlm`（含 Airgap 守卫与本地 P4 OCR 自动回退）
    let coord_vlm = Arc::downgrade(coord);
    pipeline.register_text_step("ocr_vlm", move |input, _wf, _vars| {
        let Some(c) = coord_vlm.upgrade() else {
            return Err("host_coordinator_dropped".to_string());
        };
        let (img_path, is_tmp) = resolve_image_input_path(input, c.data_dir())?;
        let resp = c.bridge().dispatch_sync(RpcRequest {
            method: "ocr.recognizeVlm".to_string(),
            trace_id: "workflow-ocr-vlm".to_string(),
            payload: json!({
                "path": img_path.display().to_string(),
                "imagePath": img_path.display().to_string(),
                "fallbackLocal": true,
            }),
        });
        if is_tmp {
            let _ = std::fs::remove_file(&img_path);
        }
        if resp.ok
            && let Some(data) = resp.data
            && let Some(txt) = data
                .get("mergedText")
                .or_else(|| data.get("text"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        {
            return Ok(txt.to_string());
        }
        Err(resp
            .error
            .map(|e| e.message)
            .unwrap_or_else(|| "ocr_vlm_empty_result".to_string()))
    });

    // 二维码/条码解析 (`qr_decode`)：复走 `capture.decodeQrImageFile` 纯 Rust rxing 管线
    let coord_qr = Arc::downgrade(coord);
    pipeline.register_text_step("qr_decode", move |input, _wf, _vars| {
        let Some(c) = coord_qr.upgrade() else {
            return Err("host_coordinator_dropped".to_string());
        };
        let (img_path, is_tmp) = resolve_image_input_path(input, c.data_dir())?;
        let resp = c.bridge().dispatch_sync(RpcRequest {
            method: "capture.decodeQrImageFile".to_string(),
            trace_id: "workflow-qr-decode".to_string(),
            payload: json!({ "path": img_path.display().to_string() }),
        });
        if is_tmp {
            let _ = std::fs::remove_file(&img_path);
        }
        if resp.ok
            && let Some(data) = resp.data
            && let Some(arr) = data.get("results").and_then(Value::as_array)
        {
            let texts: Vec<String> = arr
                .iter()
                .filter_map(|item| {
                    item.get("text")
                        .or_else(|| item.get("content"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect();
            if !texts.is_empty() {
                return Ok(texts.join("\n"));
            }
            return Err("qr_decode_no_code_found".to_string());
        }
        Err(resp
            .error
            .map(|e| e.message)
            .unwrap_or_else(|| "qr_decode_failed".to_string()))
    });

    // 图像翻译 (`image_translate`)：唤醒 P3 贴图/选区翻译流
    let coord_img_tr = Arc::downgrade(coord);
    pipeline.register_text_step("image_translate", move |input, wf, _vars| {
        let Some(c) = coord_img_tr.upgrade() else {
            return Err("host_coordinator_dropped".to_string());
        };
        let mut payload = json!({
            "mode": "translate",
            "source": "workflow",
            "workflowId": wf.id,
        });
        let candidate = input.lines().next().unwrap_or("").trim().trim_matches('"');
        if !candidate.is_empty() && Path::new(candidate).is_file() {
            payload["imagePath"] = json!(candidate);
        }
        send_overlay_cmd(&c, "capture", "start", payload, true);
        Ok(input.to_string())
    });

    // 复制图像到系统剪贴板 (`image_copy`)
    let coord_img_cp = Arc::downgrade(coord);
    pipeline.register_text_step("image_copy", move |input, _wf, _vars| {
        let Some(c) = coord_img_cp.upgrade() else {
            return Err("host_coordinator_dropped".to_string());
        };
        let (img_path, is_tmp) = resolve_image_input_path(input, c.data_dir())?;
        let bytes = std::fs::read(&img_path).map_err(|e| format!("image_copy_read_failed:{e}"))?;
        if is_tmp {
            let _ = std::fs::remove_file(&img_path);
        }
        if crate::clipboard_win32::write_image_png_to_os_clipboard(c.clipboard_mgr(), &bytes) {
            Ok(img_path.display().to_string())
        } else {
            Err("image_copy_clipboard_failed".to_string())
        }
    });

    // 保存图像至截图目录 (`image_save`)
    let coord_img_save = Arc::downgrade(coord);
    pipeline.register_text_step("image_save", move |input, wf, _vars| {
        let Some(c) = coord_img_save.upgrade() else {
            return Err("host_coordinator_dropped".to_string());
        };
        let (img_path, is_tmp) = resolve_image_input_path(input, c.data_dir())?;
        let save_dir = resolve_capture_save_dir(&c);
        let _ = std::fs::create_dir_all(&save_dir);
        let ext = img_path
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("png");
        let dst = save_dir.join(format!(
            "{}_{}.{}",
            sanitize_file_stem(&wf.id),
            format_timestamp_slug(),
            ext
        ));
        std::fs::copy(&img_path, &dst).map_err(|e| format!("image_save_copy_failed:{e}"))?;
        if is_tmp {
            let _ = std::fs::remove_file(&img_path);
        }
        Ok(dst.display().to_string())
    });

    // 内联 Lua 脚本步骤 (`lua_inline`)：优先 `wf.lua_script`，向后兼容 `wf.step_replacement`
    pipeline.register_text_step("lua_inline", |input, wf, vars| {
        let code = if !wf.lua_script.trim().is_empty() {
            wf.lua_script.as_str()
        } else {
            wf.step_replacement.as_str()
        };
        run_trusted_lua_inline(code, input, vars)
    });

    // 外部脚本步骤 (`external_script`)：完整对接 `ActionScriptRunner`
    let coord_ext = Arc::downgrade(coord);
    pipeline.register_text_step("external_script", move |input, wf, vars| {
        let fg = coord_ext
            .upgrade()
            .map(|c| c.foreground_process_name())
            .unwrap_or_default();
        run_workflow_external_script(input, wf, vars, &fg)
    });

    // 兼容历史 `file_hash` 步骤名（默认 SHA-256）
    pipeline.register_text_step("file_hash", |input, _wf, _vars| {
        t3k_actions::text_transforms::run_file_hash_step(input, false)
    });

    // 2.5 命名 Lua 步骤 (`lua:<name>`) 回调钩子
    let data_dir_lua = coord.data_dir().to_path_buf();
    pipeline.set_lua_named_step_handler(Arc::new(move |step_name, input, wf, vars| {
        run_named_lua_step(step_name, input, wf, vars, &data_dir_lua)
    }));

    // 2.6 `input_source == "region_capture"` 区域选区触发钩子
    let coord_region = Arc::downgrade(coord);
    pipeline.set_region_workflow_dispatcher(Arc::new(
        move |wf: &WorkflowDefinition, _ctx: &DetectedContextSnapshot| {
            let Some(c) = coord_region.upgrade() else {
                return Err("host_coordinator_dropped".to_string());
            };
            let has_ocr = wf
                .steps
                .iter()
                .any(|s| matches!(s.trim(), "ocr" | "ocr_extract" | "ocr_vlm"));
            let has_img_tr = wf
                .steps
                .iter()
                .any(|s| matches!(s.trim(), "image_translate" | "translate"));
            let silent_copy = wf.id == "preset.capture_ocr_copy"
                || (has_ocr && wf.output_action.trim() == "copy_clipboard");

            let mode = if has_img_tr && !has_ocr {
                "translate"
            } else if has_ocr {
                "ocr"
            } else {
                "workflow"
            };

            let payload = json!({
                "workflowId": wf.id,
                "workflowName": wf.name,
                "mode": mode,
                "silentCopy": silent_copy,
                "steps": wf.steps,
                "outputAction": wf.output_action,
                "targetLang": wf.target_lang,
                "source": "action_pipeline",
            });
            if mode == "workflow" {
                let _ = c.bridge().dispatch_sync(RpcRequest {
                    method: "capture.runRegionWorkflow".to_string(),
                    trace_id: format!("wf-region-{}", wf.id),
                    payload: payload.clone(),
                });
            }
            send_overlay_cmd(&c, "capture", "start", payload, true);
            Ok(String::new())
        },
    ));

    // 3. 段 2 实时输入源采集器（选区文本 / 选中文件 / 剪贴板文本与图像 / 智能回退）
    let coord_in = Arc::downgrade(coord);
    pipeline.set_input_collector(Arc::new(move |wf: &WorkflowDefinition| {
        let vision = is_vision_workflow(wf);
        let save_clip_image = |c: &P1RuntimeCoordinator| -> Option<String> {
            let clip_img = crate::input_exec::read_clipboard_image_png()?;
            if clip_img.png_bytes.is_empty() {
                return None;
            }
            let tmp_dir = c.data_dir().join("tmp_worker_jobs");
            let _ = std::fs::create_dir_all(&tmp_dir);
            let seq = WORKFLOW_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = tmp_dir.join(format!("wf_clip_{}_{}.png", std::process::id(), seq));
            std::fs::write(&p, &clip_img.png_bytes).ok()?;
            Some(p.display().to_string())
        };

        match wf.input_source.as_str() {
            "clipboard" => {
                let txt = read_current_clipboard_unicode_text();
                if vision {
                    let is_existing_img = txt
                        .as_deref()
                        .map(|s| Path::new(s.trim().trim_matches('"')))
                        .is_some_and(|p| p.is_file() && is_image_file_ext(p));
                    if is_existing_img {
                        return txt;
                    }
                    if let Some(c) = coord_in.upgrade()
                        && let Some(p) = save_clip_image(&c)
                    {
                        return Some(p);
                    }
                }
                txt
            }
            "selected_text" => coord_in
                .upgrade()
                .map(|c| crate::runtime_inbound::capture_selection_text_nondestructive(&c)),
            "selected_files" => coord_in
                .upgrade()
                .and_then(|c| resolve_foreground_selected_file(&c))
                .or_else(read_current_clipboard_unicode_text),
            "smart_auto" => {
                if let Some(c) = coord_in.upgrade() {
                    let sel = crate::runtime_inbound::capture_selection_text_nondestructive(&c);
                    if !sel.trim().is_empty() {
                        return Some(sel);
                    }
                    if let Some(file_path) = resolve_foreground_selected_file(&c) {
                        return Some(file_path);
                    }
                    if vision && let Some(p) = save_clip_image(&c) {
                        return Some(p);
                    }
                }
                read_current_clipboard_unicode_text()
            }
            _ => None,
        }
    }));

    // 4. 段 4 全量输出动作分发器（含 replace_inplace 5 道只读护栏降级）
    let coord_out = Arc::downgrade(coord);
    pipeline.set_output_dispatcher(Arc::new(
        move |wf: &WorkflowDefinition, ctx: &DetectedContextSnapshot, output: &str| {
            let Some(c) = coord_out.upgrade() else {
                return Ok(());
            };
            let zh = is_zh_ui(&c);
            match wf.output_action.trim() {
                "copy_clipboard" => {
                    if !output.is_empty() {
                        crate::rpc_domains::copy_unicode_text_safely(output)?;
                        show_osd_toast(
                            &c,
                            if zh { "已复制到剪贴板" } else { "Copied to clipboard" },
                            900,
                        );
                    }
                    Ok(())
                }
                "replace_inplace" => {
                    if output.is_empty() {
                        return Ok(());
                    }
                    let (editable, confirmed_readonly, fp_before) =
                        inplace_guard::probe_focused_control_editable(0);
                    if !editable || confirmed_readonly {
                        // 命中只读护栏：无缝降级弹出划词翻译/结果浮窗，绝不静默丢结果
                        send_overlay_cmd(
                            &c,
                            "quickTranslate",
                            "show",
                            json!({
                                "text": ctx.selected_text,
                                "translatedText": output,
                                "source": "workflow_readonly_fallback",
                            }),
                            true,
                        );
                        return Ok(());
                    }
                    let fp_after = inplace_guard::capture_focus_fingerprint(0);
                    if fp_before.foreground_hwnd != 0
                        && !inplace_guard::verify_focus_fingerprint(fp_before, fp_after)
                    {
                        // 焦点已漂移：拒绝误写别处，降级写剪贴板 + Toast 提示
                        crate::rpc_domains::copy_unicode_text_safely(output)?;
                        show_osd_toast(
                            &c,
                            if zh {
                                "焦点已切换，结果已复制到剪贴板"
                            } else {
                                "Focus changed, result copied to clipboard"
                            },
                            1_400,
                        );
                        return Ok(());
                    }
                    crate::input_exec::execute_text_expansion_injection(0, output, 0);
                    Ok(())
                }
                "popup_translate" => {
                    send_overlay_cmd(
                        &c,
                        "quickTranslate",
                        "show",
                        json!({
                            "text": if ctx.selected_text.is_empty() { output } else { ctx.selected_text.as_str() },
                            "translatedText": output,
                            "source": "workflow",
                        }),
                        true,
                    );
                    Ok(())
                }
                "open_translator" => {
                    let _ = c.bridge().dispatch_sync(RpcRequest {
                        method: "translate.openWindow".to_string(),
                        trace_id: format!("wf-open-tr-{}", wf.id),
                        payload: json!({
                            "text": if ctx.selected_text.is_empty() { output } else { ctx.selected_text.as_str() },
                            "translatedText": output,
                            "targetLang": wf.target_lang,
                            "source": "workflow",
                        }),
                    });
                    Ok(())
                }
                "web_search" => {
                    let query = output.trim();
                    if query.is_empty() {
                        return Ok(());
                    }
                    let engine = c
                        .config_store()
                        .get_or("/gesture/webSearchEngine", "bing".to_string());
                    let url = t3k_actions::build_web_search_url(query, &engine);
                    if !url.is_empty() {
                        crate::rpc_domains::open_whitelisted_url(&url).map_err(|e| e.message)?;
                    }
                    Ok(())
                }
                "pin_clipboard" => {
                    let trimmed = output.trim().trim_matches('"');
                    let p = Path::new(trimmed);
                    if !trimmed.is_empty() && p.is_file() && is_image_file_ext(p) {
                        let _ = c.bridge().dispatch_sync(RpcRequest {
                            method: "capture.pinImageFile".to_string(),
                            trace_id: format!("wf-pin-img-{}", wf.id),
                            payload: json!({ "path": trimmed }),
                        });
                    } else {
                        if !output.is_empty() {
                            crate::rpc_domains::copy_unicode_text_safely(output)?;
                        }
                        let _ = c.bridge().dispatch_sync(RpcRequest {
                            method: "capture.pinClipboard".to_string(),
                            trace_id: format!("wf-pin-clip-{}", wf.id),
                            payload: json!({}),
                        });
                    }
                    Ok(())
                }
                "send_to_todo" => {
                    send_gpui_cmd(
                        &c,
                        "todo",
                        "quickAddTask",
                        json!({
                            "title": output.lines().next().unwrap_or(output).trim(),
                            "note": output,
                            "source": "workflow",
                        }),
                    );
                    Ok(())
                }
                "save_file" => {
                    let out_dir = c.data_dir().join("workflow_outputs");
                    let _ = std::fs::create_dir_all(&out_dir);
                    let trimmed = output.trim().trim_matches('"');
                    let src_path = Path::new(trimmed);
                    let saved_path = if !trimmed.is_empty() && src_path.is_file() && is_image_file_ext(src_path) {
                        let ext = src_path
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("png");
                        let dst = out_dir.join(format!(
                            "{}_{}.{}",
                            sanitize_file_stem(&wf.id),
                            format_timestamp_slug(),
                            ext
                        ));
                        std::fs::copy(src_path, &dst)
                            .map_err(|e| format!("save_file_copy_failed:{e}"))?;
                        dst
                    } else {
                        let dst = out_dir.join(format!(
                            "{}_{}.txt",
                            sanitize_file_stem(&wf.id),
                            format_timestamp_slug()
                        ));
                        std::fs::write(&dst, output.as_bytes())
                            .map_err(|e| format!("save_file_write_failed:{e}"))?;
                        dst
                    };
                    let msg = if zh {
                        format!("已保存至 {}", saved_path.display())
                    } else {
                        format!("Saved to {}", saved_path.display())
                    };
                    show_osd_toast(&c, &msg, 1_500);
                    Ok(())
                }
                "toast" => {
                    let first_line = output.lines().next().unwrap_or(output).trim();
                    let preview: String = first_line.chars().take(120).collect();
                    if !preview.is_empty() {
                        show_osd_toast(&c, &preview, 1_500);
                    }
                    Ok(())
                }
                "open_url" => {
                    let target = output.trim();
                    if !target.is_empty() {
                        crate::rpc_domains::open_whitelisted_url(target).map_err(|e| e.message)?;
                    }
                    Ok(())
                }
                "silent" | "" => Ok(()),
                _ => Ok(()),
            }
        },
    ));

    // 确保 QuickLookSelectionProvider 默认设置构造函数被引用并消除死代码
    let _ = build_quicklook_adapter_settings(coord.config_store());

    t3k_info!(
        "[OK] 已完成 64 项 BuiltinCommand、ActionPipeline 全量跨领域步骤/选区/输出分发与 TextExpander Lua+外部脚本接线"
    );
}
