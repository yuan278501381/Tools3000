// ─────────────────────────────────────────────────────────────────────────────
// settings_media/mod.rs — 视觉捕获与文本工具 7 页专属工作台入口与共享底层辅助
//
// 职责切分：
//   - todo_settings.rs           : 待办清单本地数据库工作台
//   - capture.rs                 : 截图快捷栏、文件名模板、贴图 32 组与固定选区
//   - capture_toolbar.rs         : 截图工具栏拖拽排序与显隐定制器
//   - capture_recording_studio.rs: 3 模式录屏与演播室运镜水印工作台
//   - capture_history.rs         : 截图历史缩略图网格与多维筛选
//   - ocr_recognize.rs           : OCR 文字识别健康态与自定义视觉大模型
//   - ocr_translate.rs           : 3 场景渐进式翻译通道与 BYOK 预设
//   - ocr_models.rs              : OCR/修补/小语种离线模型包管理与进度轮询
//   - clipboard.rs               : 历史剪贴板行为与隐私排除名单
//   - text_expander.rs           : 快捷短语宏编辑器与实时预览沙盒
//   - picasa_viewer.rs           : Picasa 看图器格式关联与快捷键
// ─────────────────────────────────────────────────────────────────────────────

pub(in self) use std::collections::{HashMap, HashSet, VecDeque};
pub(in self) use std::path::{Path, PathBuf};
pub(in self) use std::rc::Rc;
pub(in self) use std::sync::atomic::Ordering;
pub(in self) use std::sync::{Arc, Mutex, OnceLock};
pub(in self) use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(in self) use gpui_kit::component::button::ButtonVariants;
pub(in self) use gpui_kit::component::input::{Input, InputState, Textarea};
pub(in self) use gpui_kit::component::switch::Switch;
pub(in self) use gpui_kit::component::tooltip::Tooltip;
pub(in self) use gpui_kit::component::{h_flex, v_flex, Disableable};
pub(in self) use gpui_kit::prelude::FluentBuilder;
pub(in self) use gpui_kit::{
    div, hsla, img, px, relative, rgb, AnyElement, AppContext, ClipboardItem, Context, Div,
    ElementId, FontWeight, Hsla, Image, ImageFormat, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledImage, Window,
};
pub(in self) use serde_json::{json, Value};
pub(in self) use tools3000_ipc_client::call_rpc;
pub(in self) use tools3000_settings_model::{
    write_dotted_value, SettingDef, SettingsViewMode, REAL_PICASA_FORMAT_GROUPS,
    REAL_TEXT_EXPANDER_MACROS,
};
pub(in self) use tools3000_todo_engine::{
    LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED,
};
pub(in self) use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
};

pub(in self) use super::{
    fmt_bilingual, format_bytes_human, icon_button, metric_tile, parse_hex_color, selectable_chip,
    std_button, LazyInputSlot, SettingsAppView,
};
pub(in self) use crate::assets_icons::lucide_svg;
pub(in self) use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
pub(in self) use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
pub(in self) use crate::ipc_errors::friendly_backend_error;
pub(in self) use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
pub(in self) use crate::typography::TypographyExt;
pub(in self) use crate::ui_primitives::{
    app_icon_badge, elevated_card, entity_chip_remove_btn, find_offline_pack_spec, flat_divider,
    floating_shadows, get_cached_process_icon, gradient_hero_card, kbd_cap, kbd_combo,
    kbd_combo_compact, micro_tag, notice_banner, offline_model_manifest_panel, pill_shadows,
    pulsing_status_pill, removable_entity_chip_custom_icon, removable_entity_chip_with_icon,
    section_heading, segmented_item, segmented_track, status_pill, t3k_btn_icon,
    truncated_text_with_tooltip, OfflineModelPackSpec, OfflineModelPanelActions, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};

mod capture;
mod capture_history;
mod capture_recording_studio;
pub(super) mod capture_toolbar;
mod clipboard;
mod ocr_models;
mod ocr_recognize;
mod ocr_translate;
mod picasa_viewer;
mod text_expander;
mod todo_settings;

pub(super) use capture_history::clear_history_thumbnail_cache;
pub(super) use capture_toolbar::CaptureToolbarDrag;

pub(in self) use capture_recording_studio::format_monitor_device_label;
pub(in self) use capture_toolbar::DEFAULT_CAPTURE_ACTION_SHORTCUTS;
pub(in self) use ocr_translate::is_bilibili_index_url;
#[cfg(test)]
use capture::{append_capture_filename_token, preview_capture_filename_template};
#[cfg(test)]
use capture_history::{collect_history_source_apps, filter_history_indices};
#[cfg(test)]
use capture_toolbar::{
    active_capture_toolbar_preset, default_capture_toolbar_order,
    normalize_capture_toolbar_hidden, normalize_capture_toolbar_order,
    reorder_capture_toolbar_slice, CAPTURE_TOOLBAR_ITEMS, CAPTURE_TOOLBAR_PRESETS,
    CAPTURE_TOOLBAR_ROW_H,
};
#[cfg(test)]
use clipboard::{clipboard_exe_same, parse_clipboard_excluded_apps};
#[cfg(test)]
use ocr_models::format_safe_cpu_cooldown_text;
#[cfg(test)]
use ocr_recognize::{
    build_ocr_custom_vlm_test_payload, build_ocr_custom_vlm_update_payload,
    clamp_custom_vlm_timeout_ms,
};

/// 支持动态多语言 Tooltip 的扁平删除按钮
fn media_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

// ═════════════════════════════════════════════════════════════════════════════
// 静态权威常量表（100% 对齐 C++ 后端与权威配置）
// ═════════════════════════════════════════════════════════════════════════════


// ═════════════════════════════════════════════════════════════════════════════
// 零依赖轻量工具函数：主屏分辨率、Base64 缩略图解码缓存、本地时间宏展开
// ═════════════════════════════════════════════════════════════════════════════

fn primary_screen_size() -> (i64, i64) {
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) } as i64;
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) } as i64;
    (if w >= 320 { w } else { 1920 }, if h >= 240 { h } else { 1080 })
}

fn centered_region_rect(w: i64, h: i64) -> (i64, i64, i64, i64) {
    let (pw, ph) = primary_screen_size();
    let safe_w = w.clamp(4, pw.max(400));
    let safe_h = h.clamp(4, ph.max(300));
    let x = ((pw - safe_w) / 2).max(0);
    let y = ((ph - safe_h) / 2).max(0);
    (x, y, safe_w, safe_h)
}

/// 零依赖标准 Base64 解码器（自动忽略空白与 data:image/...;base64, 头）
fn decode_base64_image_bytes(raw: &str) -> Option<(ImageFormat, Vec<u8>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let payload = if let Some(idx) = trimmed.find("base64,") {
        &trimmed[idx + 7..]
    } else {
        trimmed
    };

    let mut out = Vec::with_capacity((payload.len() / 4) * 3);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in payload.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.len() < 12 {
        return None;
    }
    let fmt = if out.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        ImageFormat::Png
    } else if out.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageFormat::Jpeg
    } else if out.starts_with(b"RIFF") && &out[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else if out.starts_with(b"GIF8") {
        ImageFormat::Gif
    } else if out.starts_with(b"BM") {
        ImageFormat::Bmp
    } else {
        ImageFormat::Png
    };
    Some((fmt, out))
}


#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

extern "system" {
    fn GetLocalTime(lp_system_time: *mut WinSystemTime);
}

fn local_now() -> WinSystemTime {
    let mut st = WinSystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}


fn file_basename(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

/// 进程名规范化（剥除首尾引号与目录前缀并统一转小写，用于原生窗口拾取器去重写入）
fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_ascii_lowercase()
}

/// 兼容解析字符串数组或逗号/分号分隔文本（适配 `excludedProcesses` 等混合返回形态）
fn extract_string_list(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let norm = normalize_exe_name(s);
                    if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
                        out.push(norm);
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            for part in s.split([',', ';', '，', '；', '\n']) {
                let norm = normalize_exe_name(part);
                if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
                    out.push(norm);
                }
            }
        }
        _ => {}
    }
    out
}


/// 精工微晶代码胶囊（用于坐标、文件名、掩码密钥、进程名）
fn inline_code_pill(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let raw = text.into();
    let display = if raw.is_ascii() {
        ltr_isolate(&raw)
    } else {
        SharedString::from(raw)
    };
    div()
        .px(px(6.5))
        .py(px(1.5))
        .flex_shrink_0()
        .rounded(px(R_CHIP))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_secondary)
        .child(display)
}

// ═════════════════════════════════════════════════════════════════════════════
// SettingsAppView — 媒体与文本 7 页工作台方法集
// ═════════════════════════════════════════════════════════════════════════════

impl SettingsAppView {
    /// 惰性创建密文输入框（支持 API Key 掩码与眼睛切换）
    fn get_or_create_secret_input(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(key) {
            return existing.clone();
        }
        let ph = SharedString::from(placeholder.to_string());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(true));
        self.text_inputs.insert(key.to_string(), input.clone());
        input
    }

    /// 通用异步 RPC 并在主线程安全执行带 Window 的回调（不触碰 settings_view.rs 结构体）
    fn call_rpc_media_cb<F>(
        &mut self,
        rpc_method: &'static str,
        payload: Value,
        max_wait_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_done: F,
    ) where
        F: FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static,
    {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::tr_zh_str("当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作"),
                true,
            ));
            cx.notify();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        call_rpc("settings", rpc_method, payload, move |val| {
            let _ = tx.send(val);
        });

        let win_handle = window.window_handle();
        let timeout = Duration::from_millis(max_wait_ms.max(1000));
        cx.spawn(async move |this, cx| {
            let received = cx
                .background_executor()
                .spawn(async move { rx.recv_timeout(timeout).ok() })
                .await;
            let Some(val) = received else {
                return;
            };
            let Some(entity) = this.upgrade() else {
                return;
            };
            let _ = cx.update(|app| {
                let _ = win_handle.update(app, |_, window, app| {
                    entity.update(app, |view, cx| {
                        on_done(view, val, window, cx);
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_cpu_cooldown_text_formats_minutes_seconds_and_ready_cleanly() {
        assert_eq!(format_safe_cpu_cooldown_text(0), "冷却已就绪，可立即恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(42), "约 42 秒后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(60), "约 1 分后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(61), "约 2 分后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(1800), "约 30 分后自动恢复 GPU");
    }

    #[test]
    fn clipboard_excluded_apps_parses_csv_and_array_preserving_case_and_deduping() {
        let csv_val = json!("KeePass.exe, 1Password.exe; keepass.exe，Bitwarden, \"C:\\Apps\\Enpass.exe\"");
        let parsed_csv = parse_clipboard_excluded_apps(Some(&csv_val));
        assert_eq!(
            parsed_csv,
            vec!["KeePass.exe", "1Password.exe", "Bitwarden", "Enpass.exe"]
        );
        assert_eq!(
            parsed_csv.join(","),
            "KeePass.exe,1Password.exe,Bitwarden,Enpass.exe"
        );

        let arr_val = json!(["Bitwarden.exe", "bitwarden", "LastPass.exe", "  "]);
        let parsed_arr = parse_clipboard_excluded_apps(Some(&arr_val));
        assert_eq!(parsed_arr, vec!["Bitwarden.exe", "LastPass.exe"]);

        assert!(clipboard_exe_same("KeePass.exe", "keepass"));
        assert!(clipboard_exe_same("1Password.exe", "1password.exe"));
        assert!(!clipboard_exe_same("KeePass.exe", "KeePassXC.exe"));
    }

    #[test]
    fn preview_capture_filename_template_expands_tokens_falls_back_and_sanitizes() {
        // 1. 完整占位符展开与样例对齐
        assert_eq!(
            preview_capture_filename_template("Tools3000_{datetime}_{app}_{seq}", "png"),
            "Tools3000_20261216_193045_Code_001.png"
        );
        assert_eq!(
            preview_capture_filename_template("{date}-{time}-{window}", "JPG"),
            "20261216-193045-main.cpp.jpg"
        );

        // 2. 空模板与纯空白兜底默认模板
        assert_eq!(
            preview_capture_filename_template("", "webp"),
            "Tools3000_20261216_193045.webp"
        );
        assert_eq!(
            preview_capture_filename_template("   ", ".PNG"),
            "Tools3000_20261216_193045.png"
        );

        // 3. 非法路径字符与控制字符自动清洗，且无残留禁用字符
        let sanitized = preview_capture_filename_template(
            "Shot:{date}/sub\\<bad>*?\"|{app}\t{seq}...",
            "png",
        );
        assert!(sanitized.ends_with(".png"));
        for bad in ['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\t'] {
            assert!(
                !sanitized.contains(bad),
                "sanitized filename '{sanitized}' must not contain '{bad:?}'"
            );
        }
        assert!(sanitized.contains("20261216"));
        assert!(sanitized.contains("Code"));
        assert!(sanitized.contains("001"));

        // 4. Windows 保留设备名防护 & 避免重复追加后缀
        assert_eq!(
            preview_capture_filename_template("CON", "png"),
            "CON_capture.png"
        );
        assert_eq!(
            preview_capture_filename_template("Tools3000_{datetime}.png", "png"),
            "Tools3000_20261216_193045.png"
        );

        // 5. 智能追加占位符芯片
        assert_eq!(
            append_capture_filename_token("Tools3000_{datetime}", "{app}"),
            "Tools3000_{datetime}_{app}"
        );
        assert_eq!(
            append_capture_filename_token("Tools3000_", "{seq}"),
            "Tools3000_{seq}"
        );
        assert_eq!(append_capture_filename_token("", "{date}"), "{date}");
    }

    #[test]
    fn history_composite_filter_supports_starred_source_app_and_window_title() {
        let items = vec![
            json!({
                "id": 101,
                "width": 1920,
                "height": 1080,
                "timestamp": "2026-12-16 19:30:00",
                "filePath": "C:\\Captures\\Tools3000_20261216_193000.png",
                "sourceApp": "Code.exe",
                "windowTitle": "main.cpp - Tools3000 - Visual Studio Code",
                "starred": true
            }),
            json!({
                "id": 102,
                "width": 1280,
                "height": 720,
                "timestamp": "2026-12-16 19:31:00",
                "filePath": "C:\\Captures\\Tools3000_20261216_193100.png",
                "sourceApp": "chrome.exe",
                "windowTitle": "GitHub Pull Request #420",
                "starred": false
            }),
            json!({
                "id": 103,
                "width": 800,
                "height": 600,
                "timestamp": "2026-12-16 19:32:00",
                "filePath": "",
                "sourceApp": "code.exe",
                "windowTitle": "settings_pages_media.rs - Visual Studio Code",
                "starred": false
            }),
            json!({
                "id": 104,
                "width": 640,
                "height": 480,
                "timestamp": "2026-12-16 19:33:00",
                "filePath": "C:\\Captures\\note.png",
                "sourceApp": "",
                "windowTitle": "",
                "starred": true
            }),
        ];

        // 1. 来源应用去重计数（忽略大小写归并 Code.exe + code.exe = 2，按频次降序排列）
        let apps = collect_history_source_apps(&items);
        assert_eq!(apps, vec![("Code.exe".to_string(), 2), ("chrome.exe".to_string(), 1)]);

        // 2. 仅收藏筛选
        assert_eq!(filter_history_indices(&items, "", true, ""), vec![0, 3]);

        // 3. 按来源应用筛选（忽略大小写）
        assert_eq!(filter_history_indices(&items, "", false, "CODE.EXE"), vec![0, 2]);

        // 4. 按窗口标题关键字筛选
        assert_eq!(filter_history_indices(&items, "pull request", false, ""), vec![1]);
        assert_eq!(
            filter_history_indices(&items, "settings_pages_media.rs", false, ""),
            vec![2]
        );

        // 5. 三维复合筛选：仅收藏 + 来源应用 + 窗口标题关键字
        assert_eq!(
            filter_history_indices(&items, "main.cpp", true, "Code.exe"),
            vec![0]
        );
        assert!(filter_history_indices(&items, "settings_pages_media", true, "Code.exe").is_empty());
    }

    #[test]
    fn ocr_custom_vlm_payload_builders_align_with_backend_rpc_contract() {
        assert_eq!(clamp_custom_vlm_timeout_ms(500), 3_000);
        assert_eq!(clamp_custom_vlm_timeout_ms(30_000), 30_000);
        assert_eq!(clamp_custom_vlm_timeout_ms(120_000), 60_000);

        // 1. 独立凭据且留空 API Key 时绝不发送 customVlmApiKey（避免误清空已保存密钥）
        let upd_keep = build_ocr_custom_vlm_update_payload(
            true,
            false,
            " https://api.openai.com/v1 ",
            "   ",
            " qwen-vl-max ",
            true,
            25_000,
        );
        assert_eq!(upd_keep["customVlmEnabled"], json!(true));
        assert_eq!(upd_keep["customVlmReuseTranslateCreds"], json!(false));
        assert_eq!(upd_keep["customVlmBaseUrl"], json!("https://api.openai.com/v1"));
        assert_eq!(upd_keep["customVlmModel"], json!("qwen-vl-max"));
        assert_eq!(upd_keep["customVlmFallbackLocal"], json!(true));
        assert_eq!(upd_keep["customVlmTimeoutMs"], json!(25_000));
        assert!(upd_keep.get("customVlmApiKey").is_none());

        // 2. 输入新密钥时携带 customVlmApiKey，超时夹紧
        let upd_new = build_ocr_custom_vlm_update_payload(
            true,
            false,
            "http://127.0.0.1:11434/v1",
            " sk-test-123 ",
            "llava:13b",
            false,
            999_999,
        );
        assert_eq!(upd_new["customVlmApiKey"], json!("sk-test-123"));
        assert_eq!(upd_new["customVlmTimeoutMs"], json!(60_000));
        assert_eq!(upd_new["customVlmFallbackLocal"], json!(false));

        // 3. 复用翻译凭据时测试载荷不覆写 baseUrl/apiKey
        let test_reuse = build_ocr_custom_vlm_test_payload(
            true,
            "https://ignored.example.com/v1",
            "sk-ignored",
            "gpt-4o-mini",
            1_000,
        );
        assert_eq!(test_reuse["reuseTranslateCreds"], json!(true));
        assert_eq!(test_reuse["model"], json!("gpt-4o-mini"));
        assert_eq!(test_reuse["timeoutMs"], json!(3_000));
        assert!(test_reuse.get("baseUrl").is_none());
        assert!(test_reuse.get("apiKey").is_none());

        // 4. 独立凭据测试载荷精确传 baseUrl & apiKey
        let test_own = build_ocr_custom_vlm_test_payload(
            false,
            "https://openrouter.ai/api/v1",
            "sk-or-abc",
            "google/gemini-2.5-flash",
            45_000,
        );
        assert_eq!(test_own["reuseTranslateCreds"], json!(false));
        assert_eq!(test_own["baseUrl"], json!("https://openrouter.ai/api/v1"));
        assert_eq!(test_own["apiKey"], json!("sk-or-abc"));
        assert_eq!(test_own["model"], json!("google/gemini-2.5-flash"));
        assert_eq!(test_own["timeoutMs"], json!(45_000));
    }

    #[test]
    fn capture_toolbar_customizer_registry_normalization_presets_and_drag_reorder_work() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        // 1. 权威 20 项 ID 完整唯一且全部图标真实内嵌于 assets_icons.rs
        assert_eq!(CAPTURE_TOOLBAR_ITEMS.len(), 20);
        let mut seen = HashSet::new();
        for item in CAPTURE_TOOLBAR_ITEMS {
            assert!(seen.insert(item.id), "duplicate toolbar item id: {}", item.id);
            let path = t3k_icon_path(item.icon);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("load ok");
            assert!(
                loaded.is_some(),
                "missing embedded svg for toolbar item {} -> {}",
                item.id,
                path
            );
        }

        // 2. 顺序归一化：去重、忽略未知项、自动补全遗漏项，长度恒为 20
        let raw_order = vec![
            "save".to_string(),
            "copy".to_string(),
            "unknown_ghost".to_string(),
            "save".to_string(),
            "ocr".to_string(),
        ];
        let norm_order = normalize_capture_toolbar_order(&raw_order);
        assert_eq!(norm_order.len(), 20);
        assert_eq!(&norm_order[..3], &["save", "copy", "ocr"]);
        assert_eq!(norm_order[3], "shape");

        // 3. 隐藏项归一化：去重与过滤未知项
        let norm_hidden = normalize_capture_toolbar_hidden(&[
            "beauty".into(),
            "nope".into(),
            "beauty".into(),
            "scroll".into(),
        ]);
        assert_eq!(norm_hidden, vec!["beauty".to_string(), "scroll".to_string()]);

        // 4. 3 套场景预设精确匹配
        let def_order = default_capture_toolbar_order();
        assert_eq!(active_capture_toolbar_preset(&def_order, &[]), Some("full"));
        let lite_hidden: Vec<String> = CAPTURE_TOOLBAR_PRESETS[1]
            .hidden
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            active_capture_toolbar_preset(&def_order, &lite_hidden),
            Some("annotate_lite")
        );
        let min_hidden: Vec<String> = CAPTURE_TOOLBAR_PRESETS[2]
            .hidden
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            active_capture_toolbar_preset(&def_order, &min_hidden),
            Some("minimal")
        );
        // 极简快截恰好保留 10 项核心工具
        assert_eq!(CAPTURE_TOOLBAR_ITEMS.len() - min_hidden.len(), 10);
        // 一旦打乱顺序，不再命中任何固定顺序预设
        assert_eq!(active_capture_toolbar_preset(&norm_order, &[]), None);

        // 5. 原生指针拖拽状态机：4px 死区、槽位计算与重排结果
        let mut drag = CaptureToolbarDrag::start("shape".into(), 0, 100.0, 200.0);
        assert!(!drag.active);
        // 2px 微抖不触发激活
        drag.update_pointer(101.0, 202.0, def_order.len());
        assert!(!drag.active);
        assert!(drag.clone().finish(&def_order).is_none());

        // 向下拖动 3 行高度 -> 激活并重排至索引 3
        let changed = drag.update_pointer(101.0, 200.0 + CAPTURE_TOOLBAR_ROW_H * 3.0, def_order.len());
        assert!(changed);
        assert!(drag.active);
        let reordered = drag.finish(&def_order).expect("must reorder after crossing deadzone");
        assert_eq!(reordered.len(), 20);
        assert_eq!(reordered[0], "pen");
        assert!(reordered.iter().position(|x| x == "shape").unwrap() >= 2);

        // 移动到自身或紧邻槽位返回 None（零无意义重排与 RPC）
        assert!(reorder_capture_toolbar_slice(&def_order, 2, 2).is_none());
        assert!(reorder_capture_toolbar_slice(&def_order, 2, 3).is_none());
        let moved_top = reorder_capture_toolbar_slice(&def_order, 19, 0).expect("move last to first");
        assert_eq!(moved_top[0], "save");
        assert_eq!(moved_top[1], "shape");
    }
}
