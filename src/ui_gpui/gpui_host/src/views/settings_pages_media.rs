// settings_pages_media.rs — 视觉捕获与文本工具 7 页专属工作台
// 覆盖页面：
//   1. todo          (待办清单 WAL 工作台)
//   2. capture       (截图与标注 / 贴图 32 组与固定选区 / 3 模式录屏与双路音频 / 演播室运镜与双水印)
//   3. history       (截图历史真实缩略图网格 + 安全清空 + 完整动作)
//   4. ocr           (文字识别健康态 / 3 场景渐进式翻译通道 + BYOK 5 预设 / 离线模型 + 4 小语种 + 380ms 进度轮询)
//   5. clipboard     (历史剪贴板统计 + 固定锚点摘要 + 粘贴队列指引 + 安全清空)
//   6. text_expander (快捷短语 15 真实宏 + 多行编辑器 + 蓝色光标预览 + 导入 + 体验沙盒 + 11 敏感进程护卫)
//   7. picasa_viewer (Picasa 看图器主开关 + UserChoice 冲突提示 + 41 真实格式高亮 + 真实快捷键 + 边界说明)
//
// 视觉与工程铁律：
//   - 100% 严禁原生 Unicode Emoji，全量官方 Lucide 矢量 SVG 并显式 .text_color(...)；
//   - Quiet Precision 纯中性暖纸/石墨纸美学，1px 极细分层，克制信号色预算；
//   - 100% 真实 C++ IPC 闭环，零截断、零假宏、零假格式、零枚举错位。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, relative, AppContext as _, Context, Div, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::{
    write_dotted_value, REAL_PICASA_FORMAT_GROUPS, REAL_TEXT_EXPANDER_MACROS,
};
use tools3000_todo_engine::{LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

use super::{
    flat_trash_button, format_bytes_human, icon_button, metric_tile, parse_hex_color,
    selectable_chip, std_button, t3k_btn_icon, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    elevated_card, flat_divider, friendly_backend_error, gradient_hero_card, kbd_cap, kbd_combo,
    pill_shadows, pulsing_status_pill, section_heading, segmented_item, segmented_track,
    status_pill, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};

// ═════════════════════════════════════════════════════════════════════════════
// 静态权威常量表（100% 对齐 C++ 后端与权威配置）
// ═════════════════════════════════════════════════════════════════════════════

/// 截图界面内 5 项动作默认快捷键（对齐 src/capture/CaptureShortcutPolicy.h）
const DEFAULT_CAPTURE_ACTION_SHORTCUTS: &[(&str, &str, &str, &str)] = &[
    ("shortcutPin", "cap-sc-pin", "贴图到屏幕", "Ctrl+T"),
    ("shortcutOcr", "cap-sc-ocr", "提取文字 (OCR)", "Ctrl+O"),
    ("shortcutTranslate", "cap-sc-translate", "原位翻译", "Ctrl+Shift+T"),
    ("shortcutQrCode", "cap-sc-qrcode", "识别二维码", "Ctrl+Q"),
    ("shortcutScrollCapture", "cap-sc-scroll", "滚动长截图", "Ctrl+L"),
];

/// 固定选区 4 档快速居中尺寸预设
const REGION_QUICK_PRESETS: &[(&str, i64, i64)] = &[
    ("1280×720", 1280, 720),
    ("1920×1080", 1920, 1080),
    ("1080×1080", 1080, 1080),
    ("800×600", 800, 600),
];

/// 贴图分组 12 色官方调色盘预设（对齐 ui/src/tray/trayRegistry.ts）
const PIN_GROUP_PRESET_COLORS: &[(&str, &str, u32)] = &[
    ("#0EA5E9", "天青蓝", 0x0EA5E9),
    ("#10B981", "翡翠绿", 0x10B981),
    ("#F59E0B", "琥珀黄", 0xF59E0B),
    ("#EC4899", "玫瑰粉", 0xEC4899),
    ("#8B5CF6", "极光紫", 0x8B5CF6),
    ("#06B6D4", "冰川青", 0x06B6D4),
    ("#F97316", "珊瑚橙", 0xF97316),
    ("#84CC16", "青柠绿", 0x84CC16),
    ("#6366F1", "靛青蓝", 0x6366F1),
    ("#EF4444", "绯红", 0xEF4444),
    ("#14B8A6", "青瓷绿", 0x14B8A6),
    ("#D946EF", "品红紫", 0xD946EF),
];

/// 录屏音频增益 8 档预设 (0% ..= 200%, 步进 25%)
const AUDIO_VOLUME_STEPS: &[i64] = &[0, 25, 50, 75, 100, 125, 150, 200];

/// 演播室运镜 3 档联动预设（对齐 CapturePage.tsx:1840-1874）
#[derive(Clone, Copy)]
struct StudioZoomPreset {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    factor: f64,
    pacing: f64,
    sensitivity: f64,
    spotlight_dim: f64,
    lock_hold: bool,
}

const STUDIO_ZOOM_PRESETS: &[StudioZoomPreset] = &[
    StudioZoomPreset {
        id: "gentle",
        title: "轻柔舒缓 (Gentle)",
        subtitle: "1.32x 轻推进 · 柔和聚光暗角 · 稳态锁镜",
        factor: 1.32,
        pacing: 0.32,
        sensitivity: 0.32,
        spotlight_dim: 0.18,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "balanced",
        title: "均衡自然 (Balanced)",
        subtitle: "1.60x 标准推进 · 轻量聚光 · 日常讲解推荐",
        factor: 1.60,
        pacing: 0.55,
        sensitivity: 0.60,
        spotlight_dim: 0.10,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "dynamic",
        title: "动感聚焦 (Dynamic)",
        subtitle: "1.95x 强放大 · 灵敏跟随 · 全画幅高亮",
        factor: 1.95,
        pacing: 0.82,
        sensitivity: 0.88,
        spotlight_dim: 0.0,
        lock_hold: false,
    },
];

/// 截图与演播室视频水印 6 枚动态变量令牌
const WATERMARK_TOKENS: &[(&str, &str)] = &[
    ("{user}", "用户名"),
    ("{host}", "主机名"),
    ("{ip}", "本机 IP"),
    ("{date}", "日期"),
    ("{time}", "时间"),
    ("\\n", "换行"),
];

/// Bilibili Index-Translate 免费 AI 翻译默认地址与 3 档模型
const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";

const INDEX_TRANSLATE_MODELS: &[(&str, &str, &str)] = &[
    ("Index-Translate-2B", "极速 2B", "毫秒低延迟，适合高频划词速查"),
    ("Index-Translate-9B", "均衡 9B (推荐)", "速度与译文自然度最佳平衡"),
    ("Index-Translate-35B-A3B", "旗舰 35B-A3B", "长句语境与技术术语更精准"),
];

/// BYOK 5 大一键预设
#[derive(Clone, Copy)]
struct TranslateByokPreset {
    id: &'static str,
    label: &'static str,
    kind: &'static str, // "openai" | "deepl"
    base_url: &'static str,
    model: &'static str,
}

const TRANSLATE_BYOK_PRESETS: &[TranslateByokPreset] = &[
    TranslateByokPreset {
        id: "openai",
        label: "OpenAI",
        kind: "openai",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    TranslateByokPreset {
        id: "deepseek",
        label: "DeepSeek",
        kind: "openai",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
    },
    TranslateByokPreset {
        id: "gemini",
        label: "Gemini",
        kind: "openai",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
    TranslateByokPreset {
        id: "deepl",
        label: "DeepL",
        kind: "deepl",
        base_url: "",
        model: "",
    },
    TranslateByokPreset {
        id: "ollama",
        label: "Ollama 本地",
        kind: "openai",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
    },
];

/// DeepOCR 4 个额外小语种识别包元数据
struct ScriptPackMeta {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    est_bytes: u64,
}

const OCR_SCRIPT_PACK_CATALOG: &[ScriptPackMeta] = &[
    ScriptPackMeta {
        id: "korean",
        name: "韩语扩展包 (Korean)",
        desc: "韩文 Hangul 与韩英混排高精度离线识别",
        est_bytes: 13_485_000,
    },
    ScriptPackMeta {
        id: "cyrillic",
        name: "俄语 / 西里尔文 (Cyrillic)",
        desc: "覆盖俄语、乌克兰语、保加利亚语等西里尔字母",
        est_bytes: 8_075_000,
    },
    ScriptPackMeta {
        id: "arabic",
        name: "阿拉伯语 (Arabic)",
        desc: "覆盖阿拉伯语、波斯语等从右至左连写文字",
        est_bytes: 8_022_000,
    },
    ScriptPackMeta {
        id: "thai",
        name: "泰语 (Thai)",
        desc: "泰文无空格连写与多层音调符号精准切分",
        est_bytes: 7_917_000,
    },
];

/// 快捷短语 11 个内置受保护敏感进程（1:1 对齐 src/text_expander/TextExpanderTypes.h）
const DEFAULT_SENSITIVE_PROCESSES: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "enpass.exe",
    "lastpass.exe",
    "roboform.exe",
    "dashlane.exe",
    "mstsc.exe",
    "credentialuibroker.exe",
    "consent.exe",
];

/// Picasa 看图器真实快捷键速查表（100% 对齐 src/viewer/src/app.rs）
const PICASA_REAL_SHORTCUTS: &[(&str, &str)] = &[
    ("鼠标滚轮", "以光标为中心无级缩放"),
    ("双击 / 0 / 1", "适配窗口与 1:1 原始像素切换"),
    ("← / →", "切换同目录上 / 下一张图片"),
    ("F5", "启动 / 暂停幻灯片自动放映"),
    ("Q / E · Ctrl+Shift+R / Ctrl+R", "逆时针 / 顺时针旋转 90°"),
    ("Enter", "切换全屏浏览模式"),
    ("P", "一键贴图置顶到屏幕"),
    ("3", "切换 360° 全景漫游模式"),
    ("Esc", "极速退出看图器"),
];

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

fn history_thumbnail_cache() -> &'static Mutex<HashMap<String, Arc<Image>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Image>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn decode_cached_thumbnail(cache_key: &str, raw_b64: &str) -> Option<Arc<Image>> {
    if raw_b64.trim().is_empty() {
        return None;
    }
    if let Ok(guard) = history_thumbnail_cache().lock() {
        if let Some(hit) = guard.get(cache_key) {
            return Some(hit.clone());
        }
    }
    let (fmt, bytes) = decode_base64_image_bytes(raw_b64)?;
    let arc = Arc::new(Image::from_bytes(fmt, bytes));
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        if guard.len() >= 96 {
            guard.clear();
        }
        guard.insert(cache_key.to_string(), arc.clone());
    }
    Some(arc)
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

/// 将快捷短语正文展开为实时预览（返回 `(光标前文本, 是否含 {{cursor}}, 光标后文本)`）
fn expand_text_expander_preview(template: &str) -> (String, bool, String) {
    let st = local_now();
    let base_days = days_from_civil(st.year as i64, st.month as i64, st.day as i64);
    let date_std = format!("{:04}-{:02}-{:02}", st.year, st.month, st.day);
    let date_compact = format!("{:04}{:02}{:02}", st.year, st.month, st.day);
    let date_slash = format!("{:04}/{:02}/{:02}", st.year, st.month, st.day);
    let time_hm = format!("{:02}:{:02}", st.hour, st.minute);
    let time_hms = format!("{:02}:{:02}:{:02}", st.hour, st.minute, st.second);
    let datetime = format!("{date_std} {time_hm}");
    let weekday = match st.day_of_week {
        0 => "星期日",
        1 => "星期一",
        2 => "星期二",
        3 => "星期三",
        4 => "星期四",
        5 => "星期五",
        6 => "星期六",
        _ => "星期一",
    };
    let unix_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "1797184943".into());
    let win_user = std::env::var("USERNAME").unwrap_or_else(|_| "User".into());

    let mut before = String::new();
    let mut after = String::new();
    let mut has_cursor = false;
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = template[i + 2..].find("}}") {
                if rel_end <= 28 {
                    let token = &template[i + 2..i + 2 + rel_end];
                    let target = if has_cursor { &mut after } else { &mut before };
                    let mut consumed = true;
                    match token {
                        "date" => target.push_str(&date_std),
                        "date_compact" => target.push_str(&date_compact),
                        "date_slash" => target.push_str(&date_slash),
                        "time" => target.push_str(&time_hm),
                        "time_sec" => target.push_str(&time_hms),
                        "datetime" => target.push_str(&datetime),
                        "weekday" => target.push_str(weekday),
                        "clipboard" => target.push_str("[剪贴板文本]"),
                        "clipboard_trim" => target.push_str("[去空格剪贴板]"),
                        "uuid" => target.push_str("550e8400-e29b-41d4-a716-446655440000"),
                        "timestamp" => target.push_str(&unix_ts),
                        "user" => target.push_str(&win_user),
                        "cursor" => {
                            if !has_cursor {
                                has_cursor = true;
                            }
                        }
                        other => {
                            if let Some(rest) = other
                                .strip_prefix("date")
                                .or_else(|| other.strip_prefix("DATE"))
                            {
                                let rest_trim = rest.trim();
                                if let Some(num_part) =
                                    rest_trim.strip_suffix('d').or_else(|| rest_trim.strip_suffix('D'))
                                {
                                    if (num_part.starts_with('+') || num_part.starts_with('-'))
                                        && num_part.len() >= 2
                                    {
                                        if let Ok(delta) = num_part.parse::<i64>() {
                                            if delta.abs() <= 36_500 {
                                                let (sy, sm, sd) = civil_from_days(base_days + delta);
                                                target.push_str(&format!("{sy:04}-{sm:02}-{sd:02}"));
                                            } else {
                                                consumed = false;
                                            }
                                        } else {
                                            consumed = false;
                                        }
                                    } else {
                                        consumed = false;
                                    }
                                } else {
                                    consumed = false;
                                }
                            } else {
                                consumed = false;
                            }
                        }
                    }
                    if consumed {
                        i = i + 2 + rel_end + 2;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().unwrap_or(' ');
        if has_cursor {
            after.push(ch);
        } else {
            before.push(ch);
        }
        i += ch.len_utf8();
    }

    (before, has_cursor, after)
}

fn append_watermark_token(current: &str, token: &str) -> String {
    let cur = current.trim_end();
    if token == "\\n" {
        return if cur.is_empty() {
            "\\n".to_string()
        } else {
            format!("{cur}\\n")
        };
    }
    if cur.is_empty() {
        return token.to_string();
    }
    if cur.ends_with("\\n") || cur.ends_with('\n') {
        return format!("{cur}{token}");
    }
    if cur.ends_with("{date}") && token == "{time}" {
        return format!("{cur} {token}");
    }
    format!("{cur} · {token}")
}

fn is_bilibili_index_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u == "https://index-translate.bilibili.com"
        || u.starts_with("https://index-translate.bilibili.com/")
}

fn is_local_ollama_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://127.0.0.1")
        || u.starts_with("https://127.0.0.1")
        || u.starts_with("http://localhost")
        || u.starts_with("https://localhost")
        || u.starts_with("http://[::1]")
        || u.starts_with("https://[::1]")
}

fn format_monitor_device_label(device: &str) -> String {
    let trimmed = device.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(pos) = upper.rfind("DISPLAY") {
        let digits = &trimmed[pos + 7..];
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return format!("Display {digits}");
        }
    }
    trimmed.trim_start_matches(r"\\.\").to_string()
}

fn format_download_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec <= 1024 {
        return String::new();
    }
    if bytes_per_sec >= 1024 * 1024 {
        format!("{:.1} MB/s", bytes_per_sec as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB/s", (bytes_per_sec as f64 / 1024.0).round() as u64)
    }
}

fn format_transferred_mb(downloaded: u64, total: u64) -> String {
    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
    if total > 0 && total >= downloaded {
        let total_mb = total as f64 / (1024.0 * 1024.0);
        format!("{dl_mb:.1} / {total_mb:.1} MB")
    } else {
        format!("{dl_mb:.1} MB")
    }
}

fn format_pack_mb(bytes: u64) -> String {
    let mb = (bytes as f64 / (1024.0 * 1024.0)).max(0.1);
    format!("{mb:.1} MB")
}

/// 识别音频设备是否为系统输出设备（兼容 systemAudio / isInput / direction 全字段）
fn is_system_audio_device(dev: &Value) -> bool {
    if let Some(sa) = dev.get("systemAudio").and_then(Value::as_bool) {
        return sa;
    }
    if let Some(is_in) = dev.get("isInput").and_then(Value::as_bool) {
        return !is_in;
    }
    if let Some(dir) = dev.get("direction").and_then(Value::as_str) {
        let d = dir.trim().to_ascii_lowercase();
        if matches!(d.as_str(), "input" | "capture" | "mic" | "microphone") {
            return false;
        }
        if matches!(d.as_str(), "output" | "render" | "loopback" | "system") {
            return true;
        }
    }
    false
}

fn normalize_te_mode(raw: Option<&Value>) -> &'static str {
    match raw {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("delimiter") => "delimiter",
        Some(Value::Number(n)) if n.as_i64() == Some(1) => "delimiter",
        _ => "immediate",
    }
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

/// 精工微晶代码胶囊（用于坐标、文件名、掩码密钥、进程名）
fn inline_code_pill(text: impl Into<String>, pal: GpuiPalette) -> Div {
    div()
        .px(px(6.5))
        .py(px(1.5))
        .rounded(px(R_CHIP))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .text_size(px(11.8))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_secondary)
        .child(text.into())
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
                "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
        let slot_w = slot.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", rpc_method, payload, move |val| {
            if let Ok(mut g) = slot_w.lock() {
                *g = Some(val);
            }
            dirty.store(true, Ordering::Release);
        });

        let win_handle = window.window_handle();
        let max_ticks = (max_wait_ms / 40).max(25);
        cx.spawn(async move |this, cx| {
            let mut cb = Some(on_done);
            for _ in 0..max_ticks {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let received = slot.lock().ok().and_then(|mut g| g.take());
                if let Some(val) = received {
                    let Some(entity) = this.upgrade() else {
                        break;
                    };
                    let Some(handler) = cb.take() else {
                        break;
                    };
                    let _ = cx.update(|app| {
                        let _ = win_handle.update(app, |_, window, app| {
                            entity.update(app, |view, cx| {
                                handler(view, val, window, cx);
                                cx.notify();
                            });
                        });
                    });
                    break;
                }
                if this.upgrade().is_none() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 380ms 轻量 OCR 模型下载进度轮询（仅在下载期间存活，结束或取消即刻退出）
    fn ensure_ocr_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.ui_flags.get("poll_ocr_active").copied().unwrap_or(false) {
            return;
        }
        self.ui_flags.insert("poll_ocr_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc("settings", "ocr.getModelStatus", json!({}), move |v| {
                    if let Ok(mut g) = slot_w.lock() {
                        *g = Some(v);
                    }
                });
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next_ms) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let was_server = view
                            .ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.ocr_status)
                            .get("downloadingServer")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let was_script = view
                            .ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.ocr_status)
                            .get("downloadingScriptPack")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();

                        let downloading = next_ms
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        if let Some(obj) = view.ocr_status.as_object_mut() {
                            obj.insert("modelStatus".into(), next_ms.clone());
                        } else {
                            view.ocr_status = json!({ "modelStatus": next_ms.clone() });
                        }

                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_ocr_active".into(), false);
                            let err = next_ms
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            } else if !was_script.is_empty() {
                                view.toast_text = Some(("小语种识别扩展包下载完成并已生效".into(), false));
                            } else if was_server
                                && next_ms
                                    .get("serverInstalled")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                            {
                                view.toast_text = Some(("PP-OCRv6 Server 精修模型下载完成".into(), false));
                            } else if next_ms
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            {
                                view.toast_text = Some(("PP-OCRv6 离线识别模型下载完成并已就绪".into(), false));
                            }
                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_ocr_active".into(), false);
            });
        })
        .detach();
    }

    /// 380ms 轻量 AI 局部修补模型下载进度轮询
    fn ensure_inpaint_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected()
            || self
                .ui_flags
                .get("poll_inpaint_active")
                .copied()
                .unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert("poll_inpaint_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc(
                    "settings",
                    "capture.getInpaintModelStatus",
                    json!({}),
                    move |v| {
                        if let Ok(mut g) = slot_w.lock() {
                            *g = Some(v);
                        }
                    },
                );
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let downloading = next
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        view.inpaint_status = next.clone();
                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_inpaint_active".into(), false);
                            let installed = next
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let err = next.get("error").and_then(Value::as_str).unwrap_or("");
                            if installed {
                                view.toast_text =
                                    Some(("AI 局部修补模型 (migan_pipeline_v2.onnx) 已下载就绪".into(), false));
                            } else if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_inpaint_active".into(), false);
            });
        })
        .detach();
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单工作台 (todo) — 直连 TodoStore WAL + 快速录入 + Microsoft To Do 双通道导入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_todo_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (my_day, important, planned, completed) = self.todo_counts;

        v_flex()
            .gap(px(14.0))
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(2.5))
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Tools3000 原生待办清单 (To Do)"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .child("纯 Rust WAL 原子持久存储，支持独立固定到 Windows 任务栏与多清单管理"),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(
                                    std_button("todo-refresh-local", "刷新统计", BTN_H_STANDARD)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_todo_local_state();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button(
                                        "todo-open-standalone",
                                        "打开独立待办窗口",
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: None,
                                            task_id: None,
                                        });
                                    }),
                                ),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .children(
                        [
                            ("我的一天", my_day, LIST_MY_DAY, "sun", true),
                            ("重要任务", important, LIST_IMPORTANT, "star", false),
                            ("已计划日程", planned, LIST_PLANNED, "calendar", false),
                            ("已完成归档", completed, LIST_COMPLETED, "square-check", false),
                        ]
                        .into_iter()
                        .map(|(lbl, count, view_id, ic, accent)| {
                            let target_view = view_id.to_string();
                            v_flex()
                                .id(SharedString::from(format!("todo-stat-{view_id}")))
                                .flex_1()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                .cursor_pointer()
                                .gap(px(6.0))
                                .on_click(move |_, _, _| {
                                    push_host_command(HostUiCommand::ShowTodo {
                                        view: Some(target_view.clone()),
                                        task_id: None,
                                    });
                                })
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(lucide_svg(ic, 14.5).text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }))
                                        .child(
                                            lucide_svg("arrow-up-right", 13.0)
                                                .text_color(pal.text_muted),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(20.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(count.to_string()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(lbl),
                                )
                        }),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("快速录入待办至「我的一天」"),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.todo_quick_add_input).cleanable(true)),
                            )
                            .child(
                                std_button("todo-quick-add-btn", "添加", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this
                                            .todo_quick_add_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if raw.is_empty() {
                                            this.toast_text = Some((
                                                "请输入待办事项标题后再点击添加".into(),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.quick_add_todo_task(&raw, cx);
                                        this.todo_quick_add_input
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    })),
                            ),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("从 Microsoft To Do 一键无损导入"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("支持直接读取本机客户端 SQLite 数据库，或导入 JSON / Outlook CSV / Markdown 文件（全自动幂等去重）"),
                                    ),
                            )
                            .child(
                                std_button(
                                    "todo-browse-import",
                                    if self.todo_importing {
                                        "正在选择文件..."
                                    } else {
                                        "选择文件导入"
                                    },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .disabled(self.todo_importing)
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_and_import_todo_file(cx);
                                })),
                            ),
                    )
                    .child(if self.todo_detected_ms_dbs.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("未在当前系统检测到本地 Microsoft To Do 客户端数据库，您仍可通过右上角按钮手动选择导出的 JSON / CSV / Markdown / SQLite 文件完成迁移。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .child(
                                div()
                                    .py(px(7.0))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(format!(
                                        "已自动探测到 {} 个本机 Microsoft To Do 客户端数据库",
                                        self.todo_detected_ms_dbs.len()
                                    )),
                            )
                            .children(self.todo_detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                                h_flex()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(12.8))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .truncate()
                                                    .child(db.account_hint.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .truncate()
                                                    .child(format!(
                                                        "{} · {}",
                                                        format_bytes_human(db.size_bytes),
                                                        db.path.display()
                                                    )),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("todo-imp-ms-{idx}")),
                                            "一键导入",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.import_ms_todo_local_db(idx, cx);
                                        })),
                                    )
                            }))
                            .into_any_element()
                    })
                    .when_some(self.todo_last_import_summary.clone(), |col, msg| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("square-check", 14.0).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(12.2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(msg),
                                ),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏工作台 (capture) — 4 子页签全真补齐
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_capture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "screenshot" => self
                .render_capture_screenshot_quickbar(pal, window, cx)
                .into_any_element(),
            "pin_region" => self
                .render_capture_pin_region_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "recording" => self
                .render_capture_recording_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "studio" => self
                .render_capture_studio_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    /// Tab 1 (`screenshot`): 截图界面内 5 项动作快捷键状态一览 + 一键恢复默认快捷条
    fn render_capture_screenshot_quickbar(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let mut items: Vec<(&'static str, String, bool)> = Vec::with_capacity(5);
        let mut any_custom = false;
        for &(field, _, label, dft) in DEFAULT_CAPTURE_ACTION_SHORTCUTS {
            let cur = cap_dom
                .and_then(|v| v.get(field))
                .and_then(Value::as_str)
                .map(|s| s.to_string())
                .unwrap_or_else(|| dft.to_string());
            let changed = !cur.trim().eq_ignore_ascii_case(dft);
            if changed {
                any_custom = true;
            }
            items.push((label, cur, changed));
        }

        elevated_card(pal)
            .p(px(15.0))
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("keyboard", 15.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("截图界面内 5 项动作快捷键"),
                            )
                            .child(if any_custom {
                                status_pill(pal.accent, "已自定义", pal)
                            } else {
                                status_pill(pal.success, "默认方案", pal)
                            }),
                    )
                    .child(
                        std_button("cap-reset-5-sc", "一键恢复默认 5 项快捷键", BTN_H_COMPACT)
                            .outline()
                            .disabled(!any_custom)
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let payload = json!({
                                    "shortcutPin": "Ctrl+T",
                                    "shortcutOcr": "Ctrl+O",
                                    "shortcutTranslate": "Ctrl+Shift+T",
                                    "shortcutQrCode": "Ctrl+Q",
                                    "shortcutScrollCapture": "Ctrl+L",
                                });
                                let dom = this
                                    .domains
                                    .entry("capture".to_string())
                                    .or_insert_with(|| json!({}));
                                for &(field, setting_id, _, dft) in DEFAULT_CAPTURE_ACTION_SHORTCUTS
                                {
                                    write_dotted_value(dom, field, json!(dft));
                                    this.text_input_last_backend
                                        .insert(setting_id.to_string(), dft.to_string());
                                    if let Some(inp) = this.text_inputs.get(setting_id).cloned() {
                                        let val = dft.to_string();
                                        inp.update(cx, |s, cx| s.set_value(val, window, cx));
                                    }
                                }
                                this.invoke_host_action_and_refresh(
                                    "capture.updateSettings",
                                    payload,
                                    "已将截图界面内 5 项动作快捷键恢复为出厂默认值",
                                    "capture",
                                    cx,
                                );
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .children(items.into_iter().map(|(lbl, val, changed)| {
                        h_flex()
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(R_CONTROL))
                            .bg(if changed {
                                pal.accent_soft
                            } else {
                                pal.surface_elevated
                            })
                            .border_1()
                            .border_color(if changed {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if changed {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })
                                    .child(lbl),
                            )
                            .child(kbd_combo(&val, pal))
                    })),
            )
    }

    /// Tab 2 (`pin_region`): 固定选区 CRUD 工作台 + 贴图 32 组自定义调色盘工作台
    fn render_capture_pin_region_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // ── 1. 固定选区状态与动态输入实体 ─────────────────────────────────────
        let reg_editor_open = self
            .ui_flags
            .get("cap_reg_editor_open")
            .copied()
            .unwrap_or(false);
        let reg_edit_id = self
            .ui_strings
            .get("cap_reg_edit_id")
            .cloned()
            .unwrap_or_default();
        let reg_edit_pinned = self
            .ui_flags
            .get("cap_reg_edit_pinned")
            .copied()
            .unwrap_or(true);

        let reg_name_inp =
            self.get_or_create_input("cap-reg-name", "选区名称（选填，如 16:9 录屏框）", window, cx);
        let reg_x_inp = self.get_or_create_input("cap-reg-x", "X", window, cx);
        let reg_y_inp = self.get_or_create_input("cap-reg-y", "Y", window, cx);
        let reg_w_inp = self.get_or_create_input("cap-reg-w", "宽 >=4", window, cx);
        let reg_h_inp = self.get_or_create_input("cap-reg-h", "高 >=4", window, cx);

        let total_regions = self.saved_regions.len();
        let pinned_regions = self
            .saved_regions
            .iter()
            .filter(|r| r.get("pinned").and_then(Value::as_bool).unwrap_or(false))
            .count();
        let unpinned_regions = total_regions.saturating_sub(pinned_regions);
        let regions_snapshot = self.saved_regions.clone();

        // ── 2. 贴图 32 组状态构造（零截断，无后端数据时构建 1..=6 默认目录） ──
        let total_pins = self
            .pin_group_state
            .get("totalCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ungrouped = self
            .pin_group_state
            .get("ungroupedCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let all_hidden = self
            .pin_group_state
            .get("allHidden")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max_group_id = self
            .pin_group_state
            .get("maxGroupId")
            .and_then(Value::as_i64)
            .unwrap_or(32)
            .clamp(1, 32);

        let catalog_entries: Vec<Value> = {
            if let Some(arr) = self
                .pin_group_state
                .get("catalog")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut list = arr.clone();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            } else {
                let mut map: HashMap<i64, Value> = HashMap::new();
                for id in 1..=6i64 {
                    let (hex, col_zh, _) =
                        PIN_GROUP_PRESET_COLORS[((id - 1) as usize) % PIN_GROUP_PRESET_COLORS.len()];
                    map.insert(
                        id,
                        json!({
                            "id": id,
                            "count": 0,
                            "shortLabel": format!("G{id}"),
                            "fullLabel": format!("分组 {id} ({col_zh})"),
                            "customName": "",
                            "customColorHex": "",
                            "defaultColorHex": hex,
                            "colorHex": hex,
                            "hasCustomization": false
                        }),
                    );
                }
                if let Some(arr) = self.pin_group_state.get("groups").and_then(Value::as_array) {
                    for g in arr {
                        if let Some(id) = g.get("id").and_then(Value::as_i64) {
                            map.insert(id, g.clone());
                        }
                    }
                }
                let mut list: Vec<Value> = map.into_values().collect();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            }
        };

        let used_group_ids: HashSet<i64> = catalog_entries
            .iter()
            .filter_map(|g| g.get("id").and_then(Value::as_i64))
            .collect();
        let next_free_group_id = (1..=max_group_id).find(|id| !used_group_ids.contains(id));
        let any_group_customized = catalog_entries.iter().any(|g| {
            g.get("hasCustomization")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || g.get("customName")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("customColorHex")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("id").and_then(Value::as_i64).unwrap_or(0) > 6
        });

        let pin_hex_inp = self.get_or_create_input(
            "pin-grp-hex-input",
            "自定义 HEX（如 #0EA5E9）",
            window,
            cx,
        );
        let editing_gid = self.editing_pin_group_id;

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：固定选区与历史选区工作台 (CaptureRegionManagerCard 全真复刻) ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("scissors", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("固定选区与历史选区工作台"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child(format!(
                                                "共 {total_regions} 个选区 · 已置顶 {pinned_regions} 个 · 截图时按 R 键可一键轮换复用"
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "reg-add-fixed-btn",
                                            "新增固定选区",
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click({
                                            let n_inp = reg_name_inp.clone();
                                            let x_inp = reg_x_inp.clone();
                                            let y_inp = reg_y_inp.clone();
                                            let w_inp = reg_w_inp.clone();
                                            let h_inp = reg_h_inp.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let (cx0, cy0, cw, ch) =
                                                    centered_region_rect(1280, 720);
                                                this.ui_strings
                                                    .insert("cap_reg_edit_id".into(), String::new());
                                                this.ui_flags
                                                    .insert("cap_reg_edit_pinned".into(), true);
                                                this.ui_flags
                                                    .insert("cap_reg_editor_open".into(), true);
                                                n_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                x_inp.update(cx, |s, cx| {
                                                    s.set_value(cx0.to_string(), window, cx)
                                                });
                                                y_inp.update(cx, |s, cx| {
                                                    s.set_value(cy0.to_string(), window, cx)
                                                });
                                                w_inp.update(cx, |s, cx| {
                                                    s.set_value(cw.to_string(), window, cx)
                                                });
                                                h_inp.update(cx, |s, cx| {
                                                    s.set_value(ch.to_string(), window, cx)
                                                });
                                                cx.notify();
                                            })
                                        }),
                                    )
                                    .child(
                                        std_button(
                                            "reg-clear-unpinned",
                                            "清空未置顶",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(unpinned_regions == 0)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.clearRegionHistory",
                                                json!({ "includePinned": false }),
                                                "已清理所有未置顶的历史截图选区",
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 内嵌新建 / 编辑固定选区表单
                    .when(reg_editor_open, |col| {
                        let is_edit = !reg_edit_id.is_empty();
                        let n_save = reg_name_inp.clone();
                        let x_save = reg_x_inp.clone();
                        let y_save = reg_y_inp.clone();
                        let w_save = reg_w_inp.clone();
                        let h_save = reg_h_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_edit {
                                                    "编辑固定选区像素坐标"
                                                } else {
                                                    "新建固定截图选区"
                                                }),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(pal.text_secondary)
                                                        .child("置顶固定"),
                                                )
                                                .child(
                                                    Switch::new("cap-reg-pin-sw")
                                                        .checked(reg_edit_pinned)
                                                        .on_change(cx.listener(
                                                            |this, checked, _, cx| {
                                                                this.ui_flags.insert(
                                                                    "cap_reg_edit_pinned".into(),
                                                                    *checked,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                // 4 档自动居中分辨率预设
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .child("自动居中预设："),
                                        )
                                        .children(REGION_QUICK_PRESETS.iter().enumerate().map(
                                            |(pi, (lbl, pw, ph))| {
                                                let x_p = reg_x_inp.clone();
                                                let y_p = reg_y_inp.clone();
                                                let w_p = reg_w_inp.clone();
                                                let h_p = reg_h_inp.clone();
                                                let pw = *pw;
                                                let ph = *ph;
                                                std_button(
                                                    SharedString::from(format!("reg-pre-{pi}")),
                                                    *lbl,
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    let (cx0, cy0, sw, sh) =
                                                        centered_region_rect(pw, ph);
                                                    x_p.update(cx, |s, cx| {
                                                        s.set_value(cx0.to_string(), window, cx)
                                                    });
                                                    y_p.update(cx, |s, cx| {
                                                        s.set_value(cy0.to_string(), window, cx)
                                                    });
                                                    w_p.update(cx, |s, cx| {
                                                        s.set_value(sw.to_string(), window, cx)
                                                    });
                                                    h_p.update(cx, |s, cx| {
                                                        s.set_value(sh.to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                }))
                                            },
                                        )),
                                )
                                // 5 字段表单：名称 + X / Y / W / H
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            div().w_full().child(
                                                Input::new(&reg_name_inp).cleanable(true),
                                            ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .flex_wrap()
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("左上 X (px)"),
                                                        )
                                                        .child(Input::new(&reg_x_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("左上 Y (px)"),
                                                        )
                                                        .child(Input::new(&reg_y_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("宽度 W (>=4)"),
                                                        )
                                                        .child(Input::new(&reg_w_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child("高度 H (>=4)"),
                                                        )
                                                        .child(Input::new(&reg_h_inp)),
                                                ),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(
                                            std_button("reg-form-cancel", "取消", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_flags
                                                        .insert("cap_reg_editor_open".into(), false);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            std_button("reg-form-save", "保存选区", BTN_H_COMPACT)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let name =
                                                        n_save.read(cx).value().trim().to_string();
                                                    let x_v =
                                                        x_save.read(cx).value().trim().parse::<i64>();
                                                    let y_v =
                                                        y_save.read(cx).value().trim().parse::<i64>();
                                                    let w_v =
                                                        w_save.read(cx).value().trim().parse::<i64>();
                                                    let h_v =
                                                        h_save.read(cx).value().trim().parse::<i64>();
                                                    let (Ok(x), Ok(y), Ok(w), Ok(h)) =
                                                        (x_v, y_v, w_v, h_v)
                                                    else {
                                                        this.toast_text = Some((
                                                            "请输入有效的整数坐标与宽高（W、H 需 >= 4）"
                                                                .into(),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    };
                                                    if w < 4 || h < 4 {
                                                        this.toast_text = Some((
                                                            "选区宽度与高度不得小于 4 像素".into(),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let eid = this
                                                        .ui_strings
                                                        .get("cap_reg_edit_id")
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    let pinned = this
                                                        .ui_flags
                                                        .get("cap_reg_edit_pinned")
                                                        .copied()
                                                        .unwrap_or(true);
                                                    let payload = json!({
                                                        "id": eid,
                                                        "name": name,
                                                        "l": x,
                                                        "t": y,
                                                        "r": x + w,
                                                        "b": y + h,
                                                        "pinned": pinned,
                                                    });
                                                    this.call_rpc_media_cb(
                                                        "capture.upsertRegionHistory",
                                                        payload,
                                                        6000,
                                                        window,
                                                        cx,
                                                        |view, resp, _, cx| {
                                                            let ok = resp
                                                                .get("success")
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            if !ok {
                                                                let err = resp
                                                                    .get("error")
                                                                    .and_then(Value::as_str)
                                                                    .unwrap_or("保存选区失败");
                                                                view.toast_text = Some((
                                                                    friendly_backend_error(err),
                                                                    true,
                                                                ));
                                                                return;
                                                            }
                                                            if let Some(arr) = resp
                                                                .get("items")
                                                                .or_else(|| resp.get("regions"))
                                                                .and_then(Value::as_array)
                                                            {
                                                                view.saved_regions = arr.clone();
                                                            }
                                                            view.ui_flags.insert(
                                                                "cap_reg_editor_open".into(),
                                                                false,
                                                            );
                                                            view.toast_text = Some((
                                                                "已保存固定截图选区".into(),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page("capture", cx);
                                                        },
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 全量选区列表（零截断）
                    .child(if regions_snapshot.is_empty() {
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child("暂无已记忆选区；点击右上角「新增固定选区」手动创建，或完成区域截图后自动记录")
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(regions_snapshot.into_iter().enumerate().map(|(idx, reg)| {
                                let rid = reg
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let raw_name = reg
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let display_name = if raw_name.is_empty() {
                                    format!("历史选区 #{}", idx + 1)
                                } else {
                                    raw_name.clone()
                                };
                                let pinned =
                                    reg.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                                let l = reg.get("l").and_then(Value::as_i64).unwrap_or(0);
                                let t = reg.get("t").and_then(Value::as_i64).unwrap_or(0);
                                let w = match reg.get("r").and_then(Value::as_i64) {
                                    Some(r) => (r - l).max(0),
                                    None => reg.get("width").and_then(Value::as_i64).unwrap_or(0),
                                };
                                let h = match reg.get("b").and_then(Value::as_i64) {
                                    Some(b) => (b - t).max(0),
                                    None => reg.get("height").and_then(Value::as_i64).unwrap_or(0),
                                };

                                let rid_run = rid.clone();
                                let rid_pin = rid.clone();
                                let rid_edit = rid.clone();
                                let rid_del = rid.clone();
                                let n_ed = reg_name_inp.clone();
                                let x_ed = reg_x_inp.clone();
                                let y_ed = reg_y_inp.clone();
                                let w_ed = reg_w_inp.clone();
                                let h_ed = reg_h_inp.clone();

                                h_flex()
                                    .min_h(px(38.0))
                                    .px(px(6.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(inline_code_pill(format!("#{}", idx + 1), pal))
                                            .child(
                                                div()
                                                    .text_size(px(12.8))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(display_name),
                                            )
                                            .when(pinned, |r| {
                                                r.child(
                                                    h_flex()
                                                        .px(px(6.0))
                                                        .py(px(1.5))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .gap(px(3.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("pin", 11.0)
                                                                .text_color(pal.accent_text),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.accent_text)
                                                                .child("已置顶"),
                                                        ),
                                                )
                                            })
                                            .child(inline_code_pill(format!("{w} × {h} px"), pal))
                                            .child(inline_code_pill(format!("({l}, {t})"), pal)),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            // 复截按钮（窄屏绝不隐藏！）
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-run-{idx}")),
                                                    "复截",
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("camera"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "capture.triggerWithRegion",
                                                        json!({ "id": rid_run }),
                                                        "已按该选区拉起截图".into(),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-pin-{idx}")),
                                                    if pinned { "取消置顶" } else { "置顶" },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.setRegionPinned",
                                                        json!({ "id": rid_pin, "pinned": !pinned }),
                                                        if !pinned {
                                                            "已将该选区置顶固定"
                                                        } else {
                                                            "已取消选区置顶"
                                                        },
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("reg-ed-{idx}")),
                                                    "pencil",
                                                    "编辑选区名称与像素坐标",
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.ui_strings.insert(
                                                        "cap_reg_edit_id".into(),
                                                        rid_edit.clone(),
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_edit_pinned".into(),
                                                        pinned,
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_editor_open".into(),
                                                        true,
                                                    );
                                                    n_ed.update(cx, |s, cx| {
                                                        s.set_value(raw_name.clone(), window, cx)
                                                    });
                                                    x_ed.update(cx, |s, cx| {
                                                        s.set_value(l.to_string(), window, cx)
                                                    });
                                                    y_ed.update(cx, |s, cx| {
                                                        s.set_value(t.to_string(), window, cx)
                                                    });
                                                    w_ed.update(cx, |s, cx| {
                                                        s.set_value(w.max(4).to_string(), window, cx)
                                                    });
                                                    h_ed.update(cx, |s, cx| {
                                                        s.set_value(h.max(4).to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                flat_trash_button(
                                                    SharedString::from(format!("reg-del-{idx}")),
                                                    "删除选区",
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.deleteRegion",
                                                        json!({ "id": rid_del }),
                                                        "已删除该历史选区",
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // ── 卡片 2：贴图 32 组分组与调色盘工作台 (PinGroupSettingsCard 全真复刻) ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(3.0))
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("layers", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(format!(
                                                        "贴图分组与调色盘工作台 ({}/{})",
                                                        catalog_entries.len(),
                                                        max_group_id
                                                    )),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child(format!(
                                                        "当前屏幕贴图 {total_pins} 张（未分组 {ungrouped}）·"
                                                    )),
                                            )
                                            .child(kbd_cap("Ctrl+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("分配分组 ·"),
                                            )
                                            .child(kbd_cap("Alt+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("筛选分组"),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pin-grp-add-slot",
                                            format!("添加分组 (上限 {max_group_id})"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .disabled(next_free_group_id.is_none())
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let Some(next_id) = next_free_group_id else {
                                                return;
                                            };
                                            let (hex, _, _) = PIN_GROUP_PRESET_COLORS
                                                [((next_id - 1) as usize)
                                                    % PIN_GROUP_PRESET_COLORS.len()];
                                            let name = format!("分组 {next_id}");
                                            this.call_rpc_media_cb(
                                                "capture.pinGroupControl",
                                                json!({
                                                    "updateGroupMeta": {
                                                        "id": next_id,
                                                        "name": name,
                                                        "colorHex": hex,
                                                        "ensureCreated": true
                                                    }
                                                }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, cx| {
                                                    if resp.is_object() {
                                                        view.pin_group_state = resp;
                                                    }
                                                    view.toast_text = Some((
                                                        format!("已添加贴图分组 #{next_id}"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("capture", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-arrange", "整理贴图", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("layout-grid"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "arrangeAll": true }),
                                                    "已按网格整齐排列全部贴图",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "pin-grp-hide",
                                            if all_hidden { "恢复显示" } else { "隐藏全部" },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.pinGroupControl",
                                                json!({ "toggleHideAll": true }),
                                                "已切换全部贴图显隐状态",
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-reset-all", "全部重置", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(!any_group_customized)
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.editing_pin_group_id = None;
                                                this.call_rpc_media_cb(
                                                    "capture.pinGroupControl",
                                                    json!({ "resetAllGroupMeta": true }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, cx| {
                                                        if resp.is_object() {
                                                            view.pin_group_state = resp;
                                                        }
                                                        view.toast_text = Some((
                                                            "已将全部贴图分组名称与配色重置为默认"
                                                                .into(),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("capture", cx);
                                                    },
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 选中分组的改名与自由 HEX 精调面板
                    .when_some(editing_gid, |col, gid| {
                        let hex_inp_apply = pin_hex_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(format!(
                                                    "正在编辑分组 #{gid}（自定义名称与任意 HEX 色值）"
                                                )),
                                        )
                                        .child(
                                            std_button("pin-grp-ed-close", "收起", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.editing_pin_group_id = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row().items_center())
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div().flex_1().child(
                                                        Input::new(&self.pin_group_name_input)
                                                            .cleanable(true),
                                                    ),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-save-name",
                                                        "保存名称",
                                                        BTN_H_STANDARD,
                                                    )
                                                    .primary()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let name = this
                                                                .pin_group_name_input
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .chars()
                                                                .take(24)
                                                                .collect::<String>();
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "name": name
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.editing_pin_group_id = None;
                                                                    view.toast_text = Some((
                                                                        format!(
                                                                            "已更新贴图分组 #{gid} 名称"
                                                                        ),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .w(px(142.0))
                                                        .child(Input::new(&pin_hex_inp)),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-apply-hex",
                                                        "应用 HEX 色值",
                                                        BTN_H_STANDARD,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let raw_hex = hex_inp_apply
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .to_string();
                                                            let Some(parsed) =
                                                                parse_hex_color(&raw_hex)
                                                            else {
                                                                this.toast_text = Some((
                                                                    "请输入合法的 6 位 HEX 色值（例如 #0EA5E9）"
                                                                        .into(),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            };
                                                            let norm = format!("#{parsed:06X}");
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "colorHex": norm
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.toast_text = Some((
                                                                        format!(
                                                                            "已将分组 #{gid} 配色设为 {norm}"
                                                                        ),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        ),
                                ),
                        )
                    })
                    // 全量 1..=32 分组列表（彻底移除 .take(16) 硬截断！）
                    .child(
                        v_flex()
                            .child(flat_divider(pal))
                            .children(catalog_entries.into_iter().enumerate().map(|(idx, g)| {
                                let gid = g.get("id").and_then(Value::as_i64).unwrap_or(1);
                                let cnt = g.get("count").and_then(Value::as_i64).unwrap_or(0);
                                let custom_name = g
                                    .get("customName")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let short_label = g
                                    .get("shortLabel")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .map(String::from)
                                    .unwrap_or_else(|| format!("G{gid}"));
                                let preview_label = if custom_name.is_empty() {
                                    short_label
                                } else {
                                    custom_name.clone()
                                };
                                let color_hex_str = g
                                    .get("colorHex")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| {
                                        PIN_GROUP_PRESET_COLORS[((gid.max(1) - 1) as usize)
                                            % PIN_GROUP_PRESET_COLORS.len()]
                                        .0
                                    })
                                    .to_ascii_uppercase();
                                let col_u32 =
                                    parse_hex_color(&color_hex_str).unwrap_or(pal.accent_hex);
                                let is_custom = g
                                    .get("hasCustomization")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                                    || !custom_name.is_empty()
                                    || g.get("customColorHex")
                                        .and_then(Value::as_str)
                                        .map(|s| !s.trim().is_empty())
                                        .unwrap_or(false);
                                let is_editing_row = editing_gid == Some(gid);
                                let custom_name_for_ed = custom_name.clone();
                                let hex_for_ed = color_hex_str.clone();
                                let hex_inp_row = pin_hex_inp.clone();

                                h_flex()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .when(is_editing_row, |r| r.bg(pal.accent_soft))
                                    .hover(move |s| {
                                        s.bg(if is_editing_row {
                                            pal.accent_soft
                                        } else {
                                            pal.wash
                                        })
                                    })
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    // 左侧：颜色预览胶囊 + 贴图数 + Ctrl+N 徽标
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .h(px(26.0))
                                                    .px(px(9.0))
                                                    .rounded(px(99.0))
                                                    .bg(hex_alpha(
                                                        col_u32,
                                                        if pal.dark { 0x26 } else { 0x16 },
                                                    ))
                                                    .border_1()
                                                    .border_color(hex_alpha(col_u32, 0x80))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .size(px(8.0))
                                                            .rounded(px(99.0))
                                                            .bg(crate::theme_bridge::calibrated_rgb(col_u32)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.2))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(preview_label),
                                                    )
                                                    .when(cnt > 0, |c| {
                                                        c.child(
                                                            div()
                                                                .px(px(5.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_bg)
                                                                .text_size(px(11.8))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(format!("{cnt} 张")),
                                                        )
                                                    }),
                                            )
                                            .when(gid <= 9, |r| {
                                                r.child(kbd_cap(format!("Ctrl+{gid}"), pal))
                                            })
                                            .child(inline_code_pill(color_hex_str.clone(), pal)),
                                    )
                                    // 右侧：12 色预设圆点 + 改名/自定义 HEX + 单组重置 + 解散
                                    .child(
                                        h_flex()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                h_flex().gap(px(3.5)).items_center().children(
                                                    PIN_GROUP_PRESET_COLORS.iter().enumerate().map(
                                                        |(ci, (phex, pname, pu32))| {
                                                            let active = color_hex_str
                                                                .eq_ignore_ascii_case(phex);
                                                            let phex_s = (*phex).to_string();
                                                            let tip = format!("{pname} ({phex})");
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "pg-sw-{gid}-{ci}"
                                                                )))
                                                                .size(px(18.0))
                                                                .rounded(px(99.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .when(active, |d| {
                                                                    d.border_2()
                                                                        .border_color(pal.text_primary)
                                                                })
                                                                .when(!active, |d| {
                                                                    d.border_1().border_color(
                                                                        gpui_kit::transparent_black(),
                                                                    )
                                                                })
                                                                .tooltip(move |w, cx| {
                                                                    Tooltip::new(tip.clone())
                                                                        .build(w, cx)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let hx = phex_s.clone();
                                                                        this.call_rpc_media_cb(
                                                                            "capture.pinGroupControl",
                                                                            json!({
                                                                                "updateGroupMeta": {
                                                                                    "id": gid,
                                                                                    "colorHex": hx
                                                                                }
                                                                            }),
                                                                            5000,
                                                                            window,
                                                                            cx,
                                                                            move |view, resp, _, cx| {
                                                                                if resp.is_object() {
                                                                                    view.pin_group_state = resp;
                                                                                }
                                                                                view.fetch_domain_for_page("capture", cx);
                                                                            },
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .size(px(12.0))
                                                                        .rounded(px(99.0))
                                                                        .bg(crate::theme_bridge::calibrated_rgb(*pu32)),
                                                                )
                                                        },
                                                    ),
                                                ),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-ren-{gid}")),
                                                    "pencil",
                                                    "改名与自定义 HEX 色值",
                                                    24.0,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.editing_pin_group_id = Some(gid);
                                                    this.pin_group_name_input.update(
                                                        cx,
                                                        |s, cx| {
                                                            s.set_value(
                                                                custom_name_for_ed.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    );
                                                    hex_inp_row.update(cx, |s, cx| {
                                                        s.set_value(hex_for_ed.clone(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-rst-{gid}")),
                                                    "rotate-ccw",
                                                    "重置此分组名称与配色",
                                                    24.0,
                                                )
                                                .disabled(!is_custom)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.call_rpc_media_cb(
                                                        "capture.pinGroupControl",
                                                        json!({ "resetGroupMeta": gid }),
                                                        5000,
                                                        window,
                                                        cx,
                                                        move |view, resp, _, cx| {
                                                            if resp.is_object() {
                                                                view.pin_group_state = resp;
                                                            }
                                                            view.toast_text = Some((
                                                                format!(
                                                                    "已重置贴图分组 #{gid} 为默认名称与配色"
                                                                ),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page(
                                                                "capture", cx,
                                                            );
                                                        },
                                                    );
                                                })),
                                            )
                                            .when(cnt > 0, |r| {
                                                r.child(
                                                    icon_button(
                                                        SharedString::from(format!("pg-dis-{gid}")),
                                                        "x",
                                                        "解散此组内贴图归属",
                                                        24.0,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.invoke_host_action_and_refresh(
                                                                "capture.pinGroupControl",
                                                                json!({ "dissolveGroup": gid }),
                                                                format!("已解散贴图分组 #{gid}"),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            }),
                                    )
                            })),
                    ),
            )
    }

    /// Tab 3 (`recording`): 3 模式硬件快录 + 硬件探测 + 双路音频设备选择与音量增益
    fn render_capture_recording_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rec_dom = self.domains.get("recording");
        let rec_format = rec_dom
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("mp4_h264")
            .to_string();
        let is_gif = rec_format.eq_ignore_ascii_case("gif");
        let sys_dev_id = rec_dom
            .and_then(|v| v.get("systemAudioDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mic_dev_id = rec_dom
            .and_then(|v| v.get("microphoneDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let sys_vol = rec_dom
            .and_then(|v| v.get("systemAudioVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);
        let mic_vol = rec_dom
            .and_then(|v| v.get("microphoneVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);

        // 解析硬件能力与音频设备（兼容 systemAudio / isInput / direction 全字段）
        let backends = self
            .rec_capabilities
            .get("captureBackends")
            .and_then(Value::as_array);
        let (backend_val, backend_sub) = if let Some(arr) = backends.filter(|a| !a.is_empty()) {
            let avail: Vec<&Value> = arr
                .iter()
                .filter(|b| b.get("available").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            let best = avail
                .iter()
                .find(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false))
                .or_else(|| avail.first())
                .and_then(|b| {
                    b.get("name")
                        .or_else(|| b.get("id"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("WGC / DXGI");
            let accel = avail
                .iter()
                .any(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false));
            (
                format!("{best} ({} 可用)", avail.len()),
                Some(if accel {
                    format!("共探测 {} 个采集通道 · 支持 GPU 加速", arr.len())
                } else {
                    format!("共探测 {} 个采集通道", arr.len())
                }),
            )
        } else {
            (
                "自动探测 (WGC / DXGI)".to_string(),
                Some("联机后自动识别本机采集后端".to_string()),
            )
        };

        let encoders = self.rec_capabilities.get("encoders").and_then(Value::as_array);
        let (enc_val, enc_sub) = if let Some(arr) = encoders.filter(|a| !a.is_empty()) {
            let hw_list: Vec<&str> = arr
                .iter()
                .filter(|e| e.get("hardware").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|e| {
                    e.get("name")
                        .or_else(|| e.get("format"))
                        .and_then(Value::as_str)
                })
                .collect();
            if !hw_list.is_empty() {
                (
                    format!("{} ({} 个硬件)", hw_list[0], hw_list.len()),
                    Some(format!("共 {} 个可用视频编码器", arr.len())),
                )
            } else {
                let first = arr[0]
                    .get("name")
                    .or_else(|| arr[0].get("format"))
                    .and_then(Value::as_str)
                    .unwrap_or("软件编码");
                (
                    format!("{first} ({} 个可用)", arr.len()),
                    Some("当前环境使用 CPU 编码回退".to_string()),
                )
            }
        } else {
            (
                "自动探测 (Media Foundation)".to_string(),
                Some("支持 H.264 / H.265 / WebM / GIF".to_string()),
            )
        };

        let mut sys_devices: Vec<(String, String, bool)> = Vec::new();
        let mut mic_devices: Vec<(String, String, bool)> = Vec::new();
        if let Some(arr) = self
            .rec_capabilities
            .get("audioDevices")
            .and_then(Value::as_array)
        {
            for d in arr {
                let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                if id.is_empty() {
                    continue;
                }
                let name = d
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let is_def = d
                    .get("defaultDevice")
                    .or_else(|| d.get("isDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if is_system_audio_device(d) {
                    sys_devices.push((id, name, is_def));
                } else {
                    mic_devices.push((id, name, is_def));
                }
            }
        }
        let total_aud = sys_devices.len() + mic_devices.len();
        let (aud_val, aud_sub) = if total_aud > 0 {
            (
                format!("共 {total_aud} 台设备"),
                Some(format!(
                    "系统输出 {} 台 · 麦克风 {} 台",
                    sys_devices.len(),
                    mic_devices.len()
                )),
            )
        } else {
            (
                "0 台设备".to_string(),
                Some("点击右上角重新探测音频设备".to_string()),
            )
        };

        // 组装设备选项芯片（含默认设备 + 实测设备 + 已断开兜底）
        let mut sys_opts: Vec<(String, String)> = vec![(String::new(), "默认输出设备".into())];
        for (id, name, is_def) in &sys_devices {
            let lbl = if *is_def {
                format!("{name} · 当前默认")
            } else {
                name.clone()
            };
            sys_opts.push((id.clone(), lbl));
        }
        if !sys_dev_id.is_empty() && !sys_devices.iter().any(|(id, _, _)| id == &sys_dev_id) {
            sys_opts.push((sys_dev_id.clone(), "已断开设备（原选定）".into()));
        }

        let mut mic_opts: Vec<(String, String)> = vec![(String::new(), "默认麦克风".into())];
        for (id, name, is_def) in &mic_devices {
            let lbl = if *is_def {
                format!("{name} · 当前默认")
            } else {
                name.clone()
            };
            mic_opts.push((id.clone(), lbl));
        }
        if !mic_dev_id.is_empty() && !mic_devices.iter().any(|(id, _, _)| id == &mic_dev_id) {
            mic_opts.push((mic_dev_id.clone(), "已断开麦克风（原选定）".into()));
        }

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：3 模式硬件快录卡 ──────────────────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("video", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("3 模式硬件加速快速录屏"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("支持自由区域、WGC 防遮挡单窗锁定或全屏录制，点击立即进入录屏准备态"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "region",
                                        "区域录屏",
                                        "自由框选任意屏幕区域与比例",
                                        "scissors",
                                        true,
                                    ),
                                    (
                                        "window",
                                        "窗口录屏 (WGC 防遮挡)",
                                        "仅录制目标窗口，其他弹窗遮挡不入镜",
                                        "app-window",
                                        false,
                                    ),
                                    (
                                        "fullscreen",
                                        "全屏录屏",
                                        "高帧率硬件编码录制整块显示器",
                                        "monitor",
                                        false,
                                    ),
                                ]
                                .into_iter()
                                .map(|(mode, title, desc, icon_name, is_accent)| {
                                    v_flex()
                                        .id(SharedString::from(format!("rec-mode-{mode}")))
                                        .flex_1()
                                        .p(px(13.0))
                                        .rounded(px(R_CARD))
                                        .bg(if is_accent {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if is_accent {
                                            pal.accent_border
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(pal.wash).border_color(pal.border_strong)
                                        })
                                        .cursor_pointer()
                                        .gap(px(5.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "recording.startOverlay",
                                                json!({ "mode": mode }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let err = resp
                                                        .get("error")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("");
                                                    if !ok {
                                                        if err == "recording_already_active" {
                                                            view.toast_text = Some((
                                                                "当前已有录屏正在进行中，请先停止后再发起新录制".into(),
                                                                false,
                                                            ));
                                                        } else {
                                                            view.toast_text = Some((
                                                                friendly_backend_error(err),
                                                                true,
                                                            ));
                                                        }
                                                    } else {
                                                        view.toast_text = Some((
                                                            format!("已启动「{title}」录制浮层"),
                                                            false,
                                                        ));
                                                    }
                                                },
                                            );
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_flex()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg(icon_name, 15.0).text_color(
                                                                if is_accent {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(13.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(title),
                                                        ),
                                                )
                                                .child(
                                                    lucide_svg("play", 13.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.8))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    ),
            )
            // ── 卡片 2：硬件能力与采集通道探测 ──────────────────────────────
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(section_heading("录屏硬件能力与采集设备状态", pal))
                            .child(
                                std_button("rec-refresh-caps", "重新探测硬件", BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_rec_caps",
                                            "recording.getCapabilities",
                                            json!({}),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .child(metric_tile("画面采集后端", backend_val, backend_sub, true, pal))
                            .child(metric_tile("硬件视频编码器", enc_val, enc_sub, false, pal))
                            .child(metric_tile("音频采集设备", aud_val, aud_sub, false, pal)),
                    ),
            )
            // ── 卡片 3：双路音频设备选择与音量增益工作台 ─────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("music", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("双路音频设备选择与音量增益"),
                                    ),
                            )
                            .child(status_pill(
                                if is_gif { pal.warning } else { pal.success },
                                if is_gif {
                                    "GIF 模式跳过音轨"
                                } else {
                                    "WASAPI 双轨独立增益"
                                },
                                pal,
                            )),
                    )
                    .child(if is_gif {
                        h_flex()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("info", 15.0).text_color(pal.warning))
                            .child(
                                div()
                                    .text_size(px(12.2))
                                    .text_color(pal.text_secondary)
                                    .child("GIF 动图格式不含音轨，音频录制将自动跳过；切换至 MP4 / WebM 即可启用双路音频采集。"),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap(px(12.0))
                            // 系统声音设备 + 增益
                            .child(
                                v_flex()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("系统声音输出设备 (WASAPI Loopback)"),
                                    )
                                    .child(
                                        h_flex().gap(px(6.0)).flex_wrap().children(
                                            sys_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                let active = sys_dev_id == id;
                                                let next_id = id.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("rec-sys-dev-{i}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "systemAudioDeviceId",
                                                        json!(next_id),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "systemAudioDeviceId": next_id }),
                                                        "已更新系统声音录制设备",
                                                        "capture",
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("系统声音增益："),
                                            )
                                            .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                let active = sys_vol == vol;
                                                selectable_chip(
                                                    SharedString::from(format!("rec-sys-vol-{vol}")),
                                                    format!("{vol}%"),
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "systemAudioVolume",
                                                        json!(vol),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "systemAudioVolume": vol }),
                                                        format!("系统声音增益已设为 {vol}%"),
                                                        "capture",
                                                        cx,
                                                    );
                                                }))
                                            })),
                                    ),
                            )
                            .child(flat_divider(pal))
                            // 麦克风设备 + 增益
                            .child(
                                v_flex()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("麦克风输入设备"),
                                    )
                                    .child(
                                        h_flex().gap(px(6.0)).flex_wrap().children(
                                            mic_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                let active = mic_dev_id == id;
                                                let next_id = id.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("rec-mic-dev-{i}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "microphoneDeviceId",
                                                        json!(next_id),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "microphoneDeviceId": next_id }),
                                                        "已更新麦克风录制设备",
                                                        "capture",
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("麦克风增益："),
                                            )
                                            .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                let active = mic_vol == vol;
                                                selectable_chip(
                                                    SharedString::from(format!("rec-mic-vol-{vol}")),
                                                    format!("{vol}%"),
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "microphoneVolume",
                                                        json!(vol),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "microphoneVolume": vol }),
                                                        format!("麦克风增益已设为 {vol}%"),
                                                        "capture",
                                                        cx,
                                                    );
                                                }))
                                            })),
                                    ),
                            )
                            .into_any_element()
                    }),
            )
    }

    /// Tab 4 (`studio`): 演播室运镜 3 预设 + 截图与视频完整水印选图/变量令牌/一键同步
    fn render_capture_studio_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let rec_dom = self.domains.get("recording");

        let cur_zoom = rec_dom
            .and_then(|v| v.get("studioZoomFactor"))
            .and_then(Value::as_f64)
            .unwrap_or(1.32);
        let cur_pacing = rec_dom
            .and_then(|v| v.get("studioZoomPacing"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_sens = rec_dom
            .and_then(|v| v.get("studioZoomSensitivity"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_dim = rec_dom
            .and_then(|v| v.get("studioFocusSpotlightDim"))
            .and_then(Value::as_f64)
            .unwrap_or(0.18);
        let cur_lock = rec_dom
            .and_then(|v| v.get("studioLockCameraHold"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let cap_wm_forced = cap_dom
            .and_then(|v| v.get("watermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cap_wm_img = cap_dom
            .and_then(|v| v.get("watermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cap_wm_text = cap_dom
            .and_then(|v| v.get("watermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {host} · {date} {time}")
            .to_string();

        let rec_wm_forced = rec_dom
            .and_then(|v| v.get("studioWatermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rec_wm_img = rec_dom
            .and_then(|v| v.get("studioWatermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rec_wm_text = rec_dom
            .and_then(|v| v.get("studioWatermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {date}")
            .to_string();

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：演播室运镜强度 3 档联动预设 ──────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("演播室自动运镜强度预设（5 参数一键联动）"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("一次性同步调节放大倍率、推进节奏、触发灵敏度、聚光暗角与稳态锁镜策略"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .children(STUDIO_ZOOM_PRESETS.iter().map(|preset| {
                                let active = (cur_zoom - preset.factor).abs() <= 0.045
                                    && (cur_pacing - preset.pacing).abs() <= 0.045
                                    && (cur_sens - preset.sensitivity).abs() <= 0.045
                                    && (cur_dim - preset.spotlight_dim).abs() <= 0.035
                                    && cur_lock == preset.lock_hold;
                                let p = *preset;
                                v_flex()
                                    .id(SharedString::from(format!("stu-preset-{}", p.id)))
                                    .flex_1()
                                    .p(px(13.0))
                                    .rounded(px(R_CARD))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| {
                                        s.bg(if active { pal.accent_soft } else { pal.wash })
                                    })
                                    .cursor_pointer()
                                    .gap(px(5.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let patch = json!({
                                            "studioZoomFactor": p.factor,
                                            "studioZoomPacing": p.pacing,
                                            "studioZoomSensitivity": p.sensitivity,
                                            "studioFocusSpotlightDim": p.spotlight_dim,
                                            "studioLockCameraHold": p.lock_hold,
                                        });
                                        let dom = this
                                            .domains
                                            .entry("recording".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "studioZoomFactor", json!(p.factor));
                                        write_dotted_value(dom, "studioZoomPacing", json!(p.pacing));
                                        write_dotted_value(
                                            dom,
                                            "studioZoomSensitivity",
                                            json!(p.sensitivity),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioFocusSpotlightDim",
                                            json!(p.spotlight_dim),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioLockCameraHold",
                                            json!(p.lock_hold),
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "recording.updateSettings",
                                            patch,
                                            format!("已应用演播室运镜预设：{}", p.title),
                                            "capture",
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(p.title),
                                            )
                                            .when(active, |r| {
                                                r.child(
                                                    lucide_svg("check", 14.0)
                                                        .text_color(pal.accent_text),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.8))
                                            .text_color(pal.text_muted)
                                            .child(p.subtitle),
                                    )
                            })),
                    ),
            )
            // ── 卡片 2：截图水印增强工作台（选图 + 6 变量令牌 + 双行预设 + 策略锁） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("截图水印图片与变量模板快捷工具"),
                                    ),
                            )
                            .when(cap_wm_forced, |r| {
                                r.child(status_pill(pal.warning, "企业策略强制锁定", pal))
                            }),
                    )
                    .when(cap_wm_forced, |col| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("lock", 14.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_secondary)
                                        .child("当前截图水印受企业合规策略强制保护，已锁定无法手动更改。"),
                                ),
                        )
                    })
                    // 图片选择行
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .flex_1()
                                    .min_w(px(200.0))
                                    .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .text_color(pal.text_secondary)
                                            .truncate()
                                            .child(if cap_wm_img.is_empty() {
                                                "水印图片：尚未选择（图片水印模式下使用）".to_string()
                                            } else {
                                                format!("水印图片：{cap_wm_img}")
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "cap-wm-pick-img",
                                            "选择水印图片",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(cap_wm_forced)
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "capture.pickWatermarkImage",
                                                json!({}),
                                                120_000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if resp
                                                        .get("cancelled")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        return;
                                                    }
                                                    let path = resp
                                                        .get("path")
                                                        .and_then(Value::as_str)
                                                        .or_else(|| resp.as_str())
                                                        .map(str::trim)
                                                        .unwrap_or("")
                                                        .to_string();
                                                    if path.is_empty() {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("未选择有效水印图片");
                                                        view.toast_text = Some((
                                                            friendly_backend_error(err),
                                                            true,
                                                        ));
                                                        return;
                                                    }
                                                    let dom = view
                                                        .domains
                                                        .entry("capture".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "watermarkImagePath",
                                                        json!(path),
                                                    );
                                                    view.invoke_host_action_and_refresh(
                                                        "capture.updateSettings",
                                                        json!({ "watermarkImagePath": path }),
                                                        "已更新截图水印图片路径",
                                                        "capture",
                                                        cx,
                                                    );
                                                },
                                            );
                                        })),
                                    )
                                    .when(!cap_wm_img.is_empty() && !cap_wm_forced, |r| {
                                        r.child(
                                            std_button("cap-wm-clr-img", "清除", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("capture".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "watermarkImagePath",
                                                        json!(""),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.updateSettings",
                                                        json!({ "watermarkImagePath": "" }),
                                                        "已清除截图水印图片",
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 6 变量令牌快捷追加 + 双行预设
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(format!("当前模板：{cap_wm_text}")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .children(WATERMARK_TOKENS.iter().enumerate().map(
                                        |(ti, (tok, label))| {
                                            let cur_t = cap_wm_text.clone();
                                            let tok_s = *tok;
                                            std_button(
                                                SharedString::from(format!("cap-wm-tok-{ti}")),
                                                format!("{label} {tok}"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .disabled(cap_wm_forced)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next = append_watermark_token(&cur_t, tok_s);
                                                let dom = this
                                                    .domains
                                                    .entry("capture".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "watermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "capture.updateSettings",
                                                    json!({ "watermarkText": next }),
                                                    format!("已插入水印令牌 {tok_s}"),
                                                    "capture",
                                                    cx,
                                                );
                                            }))
                                        },
                                    ))
                                    .child(
                                        std_button("cap-wm-dualline", "双行预设", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(cap_wm_forced)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let next = "{user}\\n{date} {time}".to_string();
                                                let dom = this
                                                    .domains
                                                    .entry("capture".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "watermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "capture.updateSettings",
                                                    json!({ "watermarkText": next }),
                                                    "已应用双行截图水印模板",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // ── 卡片 3：演播室视频水印增强工作台（选图 + 一键从截图水印同步 + 6 令牌） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("film", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("演播室视频水印图片与快捷同步"),
                                    )
                                    .when(rec_wm_forced, |r| {
                                        r.child(status_pill(pal.warning, "企业策略强制锁定", pal))
                                    }),
                            )
                            .when(!rec_wm_forced, |r| {
                                r.child(
                                    std_button(
                                        "stu-wm-sync-cap",
                                        "从截图水印一键同步",
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("repeat"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let c = this.domains.get("capture");
                                        let mode = c
                                            .and_then(|v| v.get("watermarkMode"))
                                            .and_then(Value::as_i64)
                                            .unwrap_or(2);
                                        let anchor = c
                                            .and_then(|v| v.get("watermarkAnchor"))
                                            .and_then(Value::as_i64)
                                            .unwrap_or(3)
                                            .clamp(0, 4);
                                        let text = c
                                            .and_then(|v| v.get("watermarkText"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("{user} · {host} · {date} {time}")
                                            .to_string();
                                        let img_path = c
                                            .and_then(|v| v.get("watermarkImagePath"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string();
                                        let scale = c
                                            .and_then(|v| v.get("watermarkScale"))
                                            .and_then(Value::as_f64)
                                            .unwrap_or(1.0);
                                        let opacity = c
                                            .and_then(|v| v.get("watermarkOpacity"))
                                            .and_then(Value::as_f64)
                                            .unwrap_or(0.16);
                                        let patch = json!({
                                            "studioWatermarkEnabled": true,
                                            "studioWatermarkMode": mode,
                                            "studioWatermarkAnchor": anchor,
                                            "studioWatermarkText": text,
                                            "studioWatermarkImagePath": img_path,
                                            "studioWatermarkScale": scale,
                                            "studioWatermarkOpacity": opacity,
                                        });
                                        let rdom = this
                                            .domains
                                            .entry("recording".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkEnabled",
                                            json!(true),
                                        );
                                        write_dotted_value(rdom, "studioWatermarkMode", json!(mode));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkAnchor",
                                            json!(anchor),
                                        );
                                        write_dotted_value(rdom, "studioWatermarkText", json!(text));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkImagePath",
                                            json!(img_path),
                                        );
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkScale",
                                            json!(scale),
                                        );
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkOpacity",
                                            json!(opacity),
                                        );
                                        this.text_input_last_backend
                                            .insert("stu-wm-rec-text".into(), text.clone());
                                        if let Some(inp) =
                                            this.text_inputs.get("stu-wm-rec-text").cloned()
                                        {
                                            let v = text.clone();
                                            inp.update(cx, |s, cx| s.set_value(v, window, cx));
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "recording.updateSettings",
                                            patch,
                                            "已将截图水印的形态、位置、模板、图片、缩放与透明度同步至演播室视频",
                                            "capture",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    )
                    .when(rec_wm_forced, |col| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("lock", 14.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_secondary)
                                        .child("当前演播室视频水印受企业合规策略强制保护，已锁定无法手动更改。"),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .flex_1()
                                    .min_w(px(200.0))
                                    .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .text_color(pal.text_secondary)
                                            .truncate()
                                            .child(if rec_wm_img.is_empty() {
                                                "视频水印图片：尚未选择（图片水印模式下使用）"
                                                    .to_string()
                                            } else {
                                                format!("视频水印图片：{rec_wm_img}")
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "stu-wm-pick-img",
                                            "选择水印图片",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(rec_wm_forced)
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "capture.pickWatermarkImage",
                                                json!({}),
                                                120_000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if resp
                                                        .get("cancelled")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        return;
                                                    }
                                                    let path = resp
                                                        .get("path")
                                                        .and_then(Value::as_str)
                                                        .or_else(|| resp.as_str())
                                                        .map(str::trim)
                                                        .unwrap_or("")
                                                        .to_string();
                                                    if path.is_empty() {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("未选择有效水印图片");
                                                        view.toast_text = Some((
                                                            friendly_backend_error(err),
                                                            true,
                                                        ));
                                                        return;
                                                    }
                                                    let dom = view
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "studioWatermarkImagePath",
                                                        json!(path),
                                                    );
                                                    view.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "studioWatermarkImagePath": path }),
                                                        "已更新演播室视频水印图片",
                                                        "capture",
                                                        cx,
                                                    );
                                                },
                                            );
                                        })),
                                    )
                                    .when(!rec_wm_img.is_empty() && !rec_wm_forced, |r| {
                                        r.child(
                                            std_button("stu-wm-clr-img", "清除", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "studioWatermarkImagePath",
                                                        json!(""),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "studioWatermarkImagePath": "" }),
                                                        "已清除演播室视频水印图片",
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(format!("当前视频模板：{rec_wm_text}")),
                            )
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .children(WATERMARK_TOKENS.iter().enumerate().map(
                                        |(ti, (tok, label))| {
                                            let cur_t = rec_wm_text.clone();
                                            let tok_s = *tok;
                                            std_button(
                                                SharedString::from(format!("stu-wm-tok-{ti}")),
                                                format!("{label} {tok}"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .disabled(rec_wm_forced)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next = append_watermark_token(&cur_t, tok_s);
                                                let dom = this
                                                    .domains
                                                    .entry("recording".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "studioWatermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-rec-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-rec-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "recording.updateSettings",
                                                    json!({ "studioWatermarkText": next }),
                                                    format!("已插入视频水印令牌 {tok_s}"),
                                                    "capture",
                                                    cx,
                                                );
                                            }))
                                        },
                                    ))
                                    .child(
                                        std_button("stu-wm-dualline", "双行预设", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(rec_wm_forced)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let next = "{user}\\n{date} {time}".to_string();
                                                let dom = this
                                                    .domains
                                                    .entry("recording".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "studioWatermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-rec-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-rec-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "recording.updateSettings",
                                                    json!({ "studioWatermarkText": next }),
                                                    "已应用双行视频水印模板",
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 截图历史工作台 (history) — 真实 base64 PNG 缩略图网格 + 安全清空 + 完整 5 动作
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_history_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.history_filter.trim().to_ascii_lowercase();
        let total_cnt = self.history_items.len();
        let filtered: Vec<(usize, Value)> = self
            .history_items
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                if q.is_empty() {
                    return true;
                }
                let path = it
                    .get("filePath")
                    .or_else(|| it.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let ts = it
                    .get("timestamp")
                    .or_else(|| it.get("createdAt"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                path.to_ascii_lowercase().contains(&q) || ts.to_ascii_lowercase().contains(&q)
            })
            .map(|(i, v)| (i, v.clone()))
            .collect();

        let cols: usize = if is_narrow { 2 } else { 3 };

        v_flex()
            .gap(px(14.0))
            // 顶部工具栏
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(Input::new(&self.history_search_input).cleanable(true)),
                    )
                    .child(status_pill(
                        if total_cnt > 0 {
                            pal.accent
                        } else {
                            pal.text_muted
                        },
                        format!("共 {total_cnt} 条记录"),
                        pal,
                    ))
                    .child(
                        std_button("hist-refresh", "刷新历史", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("history", cx);
                            })),
                    )
                    .child(
                        std_button("hist-clear", "清空全部历史", BTN_H_STANDARD)
                            .danger()
                            .disabled(total_cnt == 0)
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_confirm_modal(
                                    "确认清空全部截图历史？",
                                    "将移除全部内存暂存与截图历史列表索引（已保存到本地文件夹的原图文件不会被删除）。此操作不可撤销。",
                                    "确认清空",
                                    true,
                                    "history.clear",
                                    json!({}),
                                    "已清空全部截图历史记录",
                                    "history",
                                    cx,
                                );
                            })),
                    ),
            )
            // 缩略图网格主体
            .child(if filtered.is_empty() {
                elevated_card(pal)
                    .p(px(30.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_svg("history", 24.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if total_cnt == 0 {
                                "暂无截图历史记录"
                            } else {
                                "没有匹配当前筛选条件的截图"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.2))
                            .text_color(pal.text_muted)
                            .child("按下 F1 完成区域截图后将自动出现在此处，支持原坐标一键贴图、复制、另存与定位文件夹"),
                    )
                    .when(total_cnt == 0, |c| {
                        c.child(
                            std_button("hist-try-cap", "立即截图一次", BTN_H_STANDARD)
                                .primary()
                                .icon(t3k_btn_icon("camera"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerScreenshot",
                                        json!({}),
                                        "已拉起区域截图".into(),
                                        cx,
                                    );
                                })),
                        )
                    })
                    .into_any_element()
            } else {
                v_flex()
                    .gap(px(12.0))
                    .children(filtered.chunks(cols).enumerate().map(|(row_i, row_slice)| {
                        let pad_count = cols.saturating_sub(row_slice.len());
                        h_flex()
                            .w_full()
                            .gap(px(12.0))
                            .items_stretch()
                            .children(row_slice.iter().enumerate().map(|(col_i, (orig_pos, item))| {
                                let card_idx = row_i * cols + col_i;
                                let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
                                let orig_idx = item
                                    .get("index")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(*orig_pos as i64);
                                let w = item.get("width").and_then(Value::as_i64).unwrap_or(0);
                                let h = item.get("height").and_then(Value::as_i64).unwrap_or(0);
                                let ts = item
                                    .get("timestamp")
                                    .or_else(|| item.get("createdAt"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("近期截图")
                                    .replace('T', " ");
                                let fpath = item
                                    .get("filePath")
                                    .or_else(|| item.get("path"))
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .unwrap_or("")
                                    .to_string();
                                let fname = if fpath.is_empty() {
                                    "内存暂存".to_string()
                                } else {
                                    file_basename(&fpath)
                                };

                                // 兼容解析 base64 / thumbnail / thumbnailBase64 / thumbnailDataUrl
                                let raw_b64 = item
                                    .get("base64")
                                    .or_else(|| item.get("thumbnail"))
                                    .or_else(|| item.get("thumbnailBase64"))
                                    .or_else(|| item.get("thumbnailDataUrl"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let cache_key = if id > 0 {
                                    format!("id:{id}:{}", raw_b64.len())
                                } else {
                                    let head = &raw_b64[..raw_b64.len().min(24)];
                                    format!("idx:{orig_idx}:{}:{head}", raw_b64.len())
                                };
                                let decoded_thumb = decode_cached_thumbnail(&cache_key, raw_b64);
                                let disk_fallback: Option<PathBuf> =
                                    if decoded_thumb.is_none() && !fpath.is_empty() {
                                        let p = Path::new(&fpath);
                                        if p.is_file() {
                                            Some(p.to_path_buf())
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };

                                let has_open_key = id > 0 || orig_idx >= 0;
                                let open_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx })
                                } else {
                                    json!({ "index": orig_idx })
                                };
                                let copy_save_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx, "path": fpath })
                                } else {
                                    json!({ "index": orig_idx, "path": fpath })
                                };

                                let p_open_thumb = open_payload.clone();
                                let p_open_btn = open_payload.clone();
                                let p_copy = copy_save_payload.clone();
                                let p_save = copy_save_payload.clone();
                                let p_del = open_payload;
                                let fpath_pin_fb = fpath.clone();
                                let fpath_pin_fb2 = fpath.clone();
                                let fpath_folder = fpath.clone();

                                elevated_card(pal)
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    // 顶部真实缩略图画布（点击直接 history.open 恢复原坐标贴图！）
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("h-thumb-{card_idx}")))
                                            .relative()
                                            .w_full()
                                            .h(px(136.0))
                                            .bg(pal.surface_elevated)
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .tooltip(|w, cx| {
                                                Tooltip::new("点击直接恢复原坐标桌面贴图").build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if has_open_key {
                                                    this.invoke_host_action(
                                                        "history.open",
                                                        p_open_thumb.clone(),
                                                        "已在原坐标恢复桌面贴图".into(),
                                                        cx,
                                                    );
                                                } else if !fpath_pin_fb.is_empty() {
                                                    this.invoke_host_action(
                                                        "capture.pinImageFile",
                                                        json!({ "path": fpath_pin_fb }),
                                                        "已将历史截图贴到屏幕".into(),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if let Some(img_arc) = decoded_thumb {
                                                img(img_arc)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else if let Some(path_buf) = disk_fallback {
                                                img(path_buf)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else {
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        lucide_svg("image", 24.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .child("点击恢复贴图"),
                                                    )
                                                    .into_any_element()
                                            })
                                            .child(
                                                h_flex()
                                                    .absolute()
                                                    .top(px(7.0))
                                                    .right(px(7.0))
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(99.0))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("pin", 11.0)
                                                            .text_color(pal.accent_text),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(format!("{w}×{h}")),
                                                    ),
                                            ),
                                    )
                                    // 下半部元数据与 5 项操作
                                    .child(
                                        v_flex()
                                            .p(px(10.0))
                                            .gap(px(7.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_secondary)
                                                            .truncate()
                                                            .child(ts),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(136.0))
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .truncate()
                                                            .child(fname),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(4.0))
                                                    .child(
                                                        std_button(
                                                            SharedString::from(format!(
                                                                "h-pin-{card_idx}"
                                                            )),
                                                            "贴图",
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .icon(t3k_btn_icon("pin"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if has_open_key {
                                                                    this.invoke_host_action(
                                                                        "history.open",
                                                                        p_open_btn.clone(),
                                                                        "已在原坐标恢复桌面贴图".into(),
                                                                        cx,
                                                                    );
                                                                } else if !fpath_pin_fb2.is_empty()
                                                                {
                                                                    this.invoke_host_action(
                                                                        "capture.pinImageFile",
                                                                        json!({ "path": fpath_pin_fb2 }),
                                                                        "已将历史截图贴到屏幕".into(),
                                                                        cx,
                                                                    );
                                                                }
                                                            },
                                                        )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(3.0))
                                                            .items_center()
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-cp-{card_idx}"
                                                                    )),
                                                                    "copy",
                                                                    "复制图片到剪贴板",
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.copyHistoryItem",
                                                                            p_copy.clone(),
                                                                            "已将历史截图复制到剪贴板".into(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-sv-{card_idx}"
                                                                    )),
                                                                    "download",
                                                                    "另存为图片文件...",
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.saveHistoryItemAs",
                                                                            p_save.clone(),
                                                                            "已保存历史截图图片".into(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .when(!fpath_folder.is_empty(), |r| {
                                                                r.child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "h-dir-{card_idx}"
                                                                        )),
                                                                        "folder-open",
                                                                        "打开文件所在目录",
                                                                        BTN_H_COMPACT,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.invoke_host_action(
                                                                                "system.openFolder",
                                                                                json!({ "path": fpath_folder }),
                                                                                "已在文件管理器中定位截图".into(),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                flat_trash_button(
                                                                    SharedString::from(format!(
                                                                        "h-del-{card_idx}"
                                                                    )),
                                                                    "删除此条历史",
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action_and_refresh(
                                                                            "history.remove",
                                                                            p_del.clone(),
                                                                            "已删除该条截图历史",
                                                                            "history",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            ),
                                    )
                            }))
                            .children((0..pad_count).map(|_| div().flex_1().min_w_0()))
                    }))
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 文本识别与翻译工作台 (ocr) — 3 子页签全真重铸
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_ocr_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "recognize" => self
                .render_ocr_recognize_banner(pal, window, cx)
                .into_any_element(),
            "translate" => self
                .render_ocr_translate_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "models" => self
                .render_ocr_models_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    /// OCR Tab 1 (`recognize`): 引擎健康徽章 + 一键下载离线 PP-OCRv6 引导 / 语种管理快跳
    fn render_ocr_recognize_banner(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self
            .ocr_status
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let ms = self
            .ocr_status
            .get("modelStatus")
            .unwrap_or(&self.ocr_status);
        let deep_installed = ms.get("installed").and_then(Value::as_bool).unwrap_or(false)
            || self
                .ocr_status
                .get("deepOcrInstalled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let downloading = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_tier = ms
            .get("activeModelTier")
            .or_else(|| ms.get("modelTier"))
            .and_then(Value::as_str)
            .unwrap_or("mobile");
        let engine_cfg = self
            .domains
            .get("ocr")
            .and_then(|v| v.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let installed_packs = ms
            .get("scriptPacks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| p.get("installed").and_then(Value::as_bool).unwrap_or(false))
                    .count()
            })
            .unwrap_or(0);

        let using_ppocr = deep_installed && engine_cfg != "windows";
        let effective_label = if using_ppocr {
            if active_tier == "server" {
                "当前生效：PP-OCRv6 离线精修 (Server)"
            } else {
                "当前生效：PP-OCRv6 离线高精度 (Mobile)"
            }
        } else {
            "当前生效：Windows 系统内置 OCR"
        };

        let capability_tags: &[&str] = if using_ppocr {
            &["50+ 语言混排", "代码与复杂表格", "100% 本地零上传"]
        } else {
            &["零额外体积", "系统原生离线", "可升级 PP-OCRv6 精修"]
        };

        gradient_hero_card(pal)
            .p(px(18.0))
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(260.0))
                            .gap(px(13.0))
                            .items_start()
                            .child(
                                div()
                                    .size(px(42.0))
                                    .flex_shrink_0()
                                    .rounded(px(11.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .shadow(pill_shadows(pal.dark))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("scan-text", 20.0).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(5.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(effective_label),
                                            )
                                            .child(status_pill(
                                                if available {
                                                    pal.success
                                                } else {
                                                    pal.warning
                                                },
                                                if available { "引擎就绪" } else { "引擎不可用" },
                                                pal,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .line_height(px(18.0))
                                            .text_color(pal.text_secondary)
                                            .child(if deep_installed {
                                                format!(
                                                    "本地离线 PP-OCRv6 已就绪（50 种常见语言 + 已装 {installed_packs}/4 个小语种扩展包），全程本地推理零隐私外传"
                                                )
                                            } else {
                                                "下载 ~30 MB 离线 PP-OCRv6 模型，显著提升照片、海报、复杂表格与小字代码识别精度".to_string()
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .pt(px(2.0))
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(capability_tags.iter().map(|tag| {
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.0))
                                                    .rounded(px(99.0))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(px(11.8))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(*tag)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("ocr-rec-try-now", "立即截屏识字", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("scan-text"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "capture.startOcr",
                                            json!({}),
                                            "已启动截屏文字识别".to_string(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(if !deep_installed {
                                std_button(
                                    "ocr-rec-dl-v6",
                                    if downloading {
                                        "正在下载 PP-OCRv6..."
                                    } else {
                                        "下载离线 PP-OCRv6 (~30 MB)"
                                    },
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.active_sub_tab = "models".to_string();
                                    let already_dl = this
                                        .ocr_status
                                        .get("modelStatus")
                                        .unwrap_or(&this.ocr_status)
                                        .get("downloading")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false);
                                    if !already_dl {
                                        this.call_rpc_media_cb(
                                            "ocr.downloadModel",
                                            json!({ "tier": "mobile" }),
                                            5000,
                                            window,
                                            cx,
                                            |view, resp, _, cx| {
                                                if let Some(ms) = resp.get("modelStatus").cloned() {
                                                    if let Some(obj) = view.ocr_status.as_object_mut() {
                                                        obj.insert("modelStatus".into(), ms);
                                                    }
                                                }
                                                view.toast_text = Some((
                                                    "已启动 PP-OCRv6 离线模型下载".into(),
                                                    false,
                                                ));
                                                view.ensure_ocr_model_poll_running(cx);
                                            },
                                        );
                                    } else {
                                        this.ensure_ocr_model_poll_running(cx);
                                    }
                                    cx.notify();
                                }))
                                .into_any_element()
                            } else {
                                std_button("ocr-rec-goto-models", "模型与语种包", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("sliders-horizontal"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_sub_tab = "models".to_string();
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
    }

    /// OCR Tab 2 (`translate`): 3 场景渐进式翻译通道（修复 `"free_auto"` + 免费 AI 3 档 + BYOK 5 预设 + 连通测试回显）
    fn render_ocr_translate_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tr = self.domains.get("translate");
        let raw_provider = tr
            .and_then(|v| v.get("provider"))
            .and_then(Value::as_str)
            .unwrap_or("openai")
            .to_string();
        let backend_base_url = tr
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or(INDEX_TRANSLATE_BASE_URL)
            .to_string();
        let backend_model = tr
            .and_then(|v| v.get("openaiModel"))
            .and_then(Value::as_str)
            .unwrap_or("Index-Translate-9B")
            .to_string();
        let free_primary = tr
            .and_then(|v| v.get("freePrimary"))
            .and_then(Value::as_str)
            .unwrap_or("edge")
            .to_string();
        let has_openai_key = tr
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let openai_masked = tr
            .and_then(|v| v.get("openaiApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_deepl_ep = tr
            .and_then(|v| v.get("deeplEndpoint"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_deepl_key = tr
            .and_then(|v| v.get("hasDeeplApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let deepl_masked = tr
            .and_then(|v| v.get("deeplApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let target_lang = tr
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        // 惰性创建并自动与后端首次同步 BYOK 输入框
        let url_inp =
            self.get_or_create_input("tr-openai-url", "https://api.openai.com/v1", window, cx);
        let model_inp = self.get_or_create_input("tr-openai-model", "gpt-4o-mini", window, cx);
        let key_inp = self.get_or_create_secret_input(
            "tr-openai-key",
            if has_openai_key {
                "留空保持已保存密钥不变，或粘贴新 Key 覆盖"
            } else {
                "输入 API Key（Ollama 本地无需填写）"
            },
            window,
            cx,
        );
        let deepl_ep_inp = self.get_or_create_input(
            "tr-deepl-ep",
            "留空自动识别 Free / Pro（或填写自定义代理 Endpoint）",
            window,
            cx,
        );
        let deepl_key_inp = self.get_or_create_secret_input(
            "tr-deepl-key",
            if has_deepl_key {
                "留空保持已保存 DeepL Key 不变，或粘贴新 Key 覆盖"
            } else {
                "输入 DeepL Auth Key（例如 xxxx:fx）"
            },
            window,
            cx,
        );

        // 当后端值首次返回或变化时同步未编辑草稿
        let sync_pairs: &[(&str, &gpui_kit::Entity<InputState>, &str)] = &[
            ("tr-openai-url", &url_inp, &backend_base_url),
            ("tr-openai-model", &model_inp, &backend_model),
            ("tr-deepl-ep", &deepl_ep_inp, &backend_deepl_ep),
        ];
        for (k, ent, bval) in sync_pairs {
            let prev = self
                .text_input_last_backend
                .get(*k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != *bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = (*bval).to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert((*k).to_string(), (*bval).to_string());
            }
        }

        let derived_mode = if raw_provider.eq_ignore_ascii_case("free_auto")
            || raw_provider.eq_ignore_ascii_case("free")
        {
            "free_dual"
        } else if raw_provider.eq_ignore_ascii_case("openai")
            && is_bilibili_index_url(&backend_base_url)
        {
            "free_ai"
        } else {
            "custom"
        };
        let ui_mode = self
            .ui_strings
            .get("tr_ui_mode")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(derived_mode)
            .to_string();

        let custom_sub = self
            .ui_strings
            .get("tr_custom_sub")
            .filter(|s| matches!(s.as_str(), "openai" | "deepl"))
            .map(String::as_str)
            .unwrap_or(if raw_provider.eq_ignore_ascii_case("deepl") {
                "deepl"
            } else {
                "openai"
            })
            .to_string();

        let cur_url_draft = url_inp.read(cx).value().trim().to_string();
        let is_local_ollama =
            ui_mode == "custom" && custom_sub == "openai" && is_local_ollama_url(&cur_url_draft);

        let badge_text = if is_local_ollama {
            "本地离线大模型 (Ollama)"
        } else if ui_mode == "free_ai" {
            "公网免费 AI 翻译 (免 Key)"
        } else if ui_mode == "free_dual" {
            "免配置双源通道"
        } else {
            "自有 API (DPAPI 本地加密)"
        };

        let testing = self.ui_flags.get("tr_testing").copied().unwrap_or(false);
        let test_res = self.ui_values.get("tr_test_res").cloned();

        let url_for_mode = url_inp.clone();
        let model_for_mode = model_inp.clone();
        let url_for_save = url_inp.clone();
        let model_for_save = model_inp.clone();
        let key_for_save = key_inp.clone();
        let dep_for_save = deepl_ep_inp.clone();
        let dkey_for_save = deepl_key_inp.clone();

        let url_for_test = url_inp.clone();
        let model_for_test = model_inp.clone();
        let key_for_test = key_inp.clone();
        let dep_for_test = deepl_ep_inp.clone();
        let dkey_for_test = deepl_key_inp.clone();
        let ui_mode_for_test = ui_mode.clone();
        let custom_sub_for_test = custom_sub.clone();
        let custom_sub_for_save = custom_sub.clone();

        v_flex()
            .gap(px(12.0))
            // 统一作用域微横幅
            .child(
                h_flex()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(8.0))
                    .items_center()
                    .child(lucide_svg("info", 14.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_secondary)
                            .child("下方翻译通道与互译语种同时作用于「全局划词翻译」、「无弹窗原位替换」与「截屏原位译图」。"),
                    ),
            )
            // 核心 3 场景通道工作台卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("翻译通道与凭据工作台"),
                                    ),
                            )
                            .child(status_pill(
                                if is_local_ollama || ui_mode != "custom" {
                                    pal.success
                                } else {
                                    pal.accent
                                },
                                badge_text,
                                pal,
                            )),
                    )
                    // 3 选 1 场景卡片
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "free_ai",
                                        "sparkles",
                                        "免费 AI 翻译 (默认)",
                                        "Bilibili Index-Translate · 免 Key 开箱即用，译文自然",
                                    ),
                                    (
                                        "free_dual",
                                        "zap",
                                        "免费极速双源",
                                        "Microsoft Edge / Google 免费双通道自动故障切换",
                                    ),
                                    (
                                        "custom",
                                        "lock",
                                        "自有 API / 本地模型",
                                        "接入 OpenAI / DeepSeek / Gemini / DeepL 或本地 Ollama",
                                    ),
                                ]
                                .into_iter()
                                .map(|(mid, ic, title, desc)| {
                                    let active = ui_mode == mid;
                                    let u_m = url_for_mode.clone();
                                    let m_m = model_for_mode.clone();
                                    let cur_raw_prov = raw_provider.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("tr-scene-{mid}")))
                                        .flex_1()
                                        .p(px(12.0))
                                        .rounded(px(R_CARD))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(if active { pal.accent_soft } else { pal.wash })
                                        })
                                        .cursor_pointer()
                                        .gap(px(4.5))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_values.remove("tr_test_res");
                                            this.ui_strings
                                                .insert("tr_ui_mode".into(), mid.to_string());
                                            match mid {
                                                "free_ai" => {
                                                    let cur_m =
                                                        m_m.read(cx).value().trim().to_string();
                                                    let pref_m = if INDEX_TRANSLATE_MODELS
                                                        .iter()
                                                        .any(|(id, _, _)| *id == cur_m)
                                                    {
                                                        cur_m
                                                    } else {
                                                        "Index-Translate-9B".to_string()
                                                    };
                                                    u_m.update(cx, |s, cx| {
                                                        s.set_value(
                                                            INDEX_TRANSLATE_BASE_URL,
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    m_m.update(cx, |s, cx| {
                                                        s.set_value(pref_m.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(INDEX_TRANSLATE_BASE_URL),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(pref_m),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                            "openaiModel": pref_m,
                                                        }),
                                                        "已切换为免费 AI 翻译 (Index-Translate)",
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                "free_dual" => {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("free_auto"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "free_auto" }),
                                                        "已切换为免费极速双源通道 (free_auto)",
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                _ => {
                                                    if cur_raw_prov.eq_ignore_ascii_case("deepl") {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "deepl".into(),
                                                        );
                                                    } else {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "openai".into(),
                                                        );
                                                        let u_now =
                                                            u_m.read(cx).value().trim().to_string();
                                                        if u_now.is_empty()
                                                            || is_bilibili_index_url(&u_now)
                                                        {
                                                            u_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "https://api.openai.com/v1",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            m_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "gpt-4o-mini",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 14.0).text_color(
                                                            if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.8))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_primary
                                                                })
                                                                .child(title),
                                                        ),
                                                )
                                                .when(active, |r| {
                                                    r.child(
                                                        lucide_svg("check", 13.5)
                                                            .text_color(pal.accent_text),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.8))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    )
                    // ── 场景 1 展开：免费 AI 3 档模型选择 ──────────────────────
                    .when(ui_mode == "free_ai", |col| {
                        let m_sel = model_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(9.0))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("选择免费 AI 模型档位（Bilibili Index-Translate）"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row())
                                        .gap(px(8.0))
                                        .children(INDEX_TRANSLATE_MODELS.iter().map(
                                            |(mid, lbl, desc)| {
                                                let active = backend_model
                                                    .eq_ignore_ascii_case(mid);
                                                let mid_s = (*mid).to_string();
                                                let m_c = m_sel.clone();
                                                v_flex()
                                                    .id(SharedString::from(format!("tr-idx-{mid}")))
                                                    .flex_1()
                                                    .p(px(10.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.surface_bg)
                                                    .border(px(if active { 1.5 } else { 1.0 }))
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .hover(move |s| s.bg(pal.wash))
                                                    .cursor_pointer()
                                                    .gap(px(3.0))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.ui_values.remove("tr_test_res");
                                                            m_c.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    mid_s.clone(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            let dom = this
                                                                .domains
                                                                .entry("translate".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "provider",
                                                                json!("openai"),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiBaseUrl",
                                                                json!(INDEX_TRANSLATE_BASE_URL),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiModel",
                                                                json!(mid_s),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "translate.updateSettings",
                                                                json!({
                                                                    "provider": "openai",
                                                                    "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                                    "openaiModel": mid_s,
                                                                }),
                                                                format!("已切换免费 AI 模型：{lbl}"),
                                                                "ocr",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.5))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(*lbl),
                                                            )
                                                            .when(active, |r| {
                                                                r.child(
                                                                    lucide_svg("check", 12.5)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .text_color(pal.text_muted)
                                                            .child(*desc),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.8))
                                        .text_color(pal.text_muted)
                                        .child("公共免 Key 服务如遇高峰拥堵将自动回退至免费双源引擎，无需手动干预。"),
                                ),
                        )
                    })
                    // ── 场景 2 展开：免费极速双源首选线路 ──────────────────────
                    .when(ui_mode == "free_dual", |col| {
                        col.child(
                            h_flex()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(12.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("优先尝试引擎（失败自动秒切备用源）"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.8))
                                                .text_color(pal.text_muted)
                                                .child("底层使用 provider: \"free_auto\"，零配置且支持双通道容灾"),
                                        ),
                                )
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "tr-dual-edge",
                                                "Microsoft Edge 优先",
                                                free_primary.eq_ignore_ascii_case("edge"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("edge"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "edge"
                                                    }),
                                                    "已设 Edge 为免费双源优先引擎",
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "tr-dual-google",
                                                "Google 优先",
                                                free_primary.eq_ignore_ascii_case("google"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("google"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "google"
                                                    }),
                                                    "已设 Google 为免费双源优先引擎",
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 场景 3 展开：自有 API / 本地模型 (BYOK 5 预设 + 表单) ──
                    .when(ui_mode == "custom", |col| {
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(11.0))
                                // 5 大一键预设芯片
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child("一键预设："),
                                        )
                                        .children(TRANSLATE_BYOK_PRESETS.iter().map(|pre| {
                                            let active = if pre.kind == "deepl" {
                                                custom_sub == "deepl"
                                            } else {
                                                custom_sub == "openai"
                                                    && cur_url_draft
                                                        .eq_ignore_ascii_case(pre.base_url)
                                            };
                                            let p = *pre;
                                            let u_p = url_inp.clone();
                                            let m_p = model_inp.clone();
                                            selectable_chip(
                                                SharedString::from(format!("tr-byok-{}", p.id)),
                                                p.label,
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_values.remove("tr_test_res");
                                                this.ui_strings
                                                    .insert("tr_ui_mode".into(), "custom".into());
                                                this.ui_strings.insert(
                                                    "tr_custom_sub".into(),
                                                    p.kind.to_string(),
                                                );
                                                if p.kind == "deepl" {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("deepl"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "deepl" }),
                                                        "已切换至 DeepL 专业翻译通道",
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else {
                                                    u_p.update(cx, |s, cx| {
                                                        s.set_value(p.base_url, window, cx)
                                                    });
                                                    m_p.update(cx, |s, cx| {
                                                        s.set_value(p.model, window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(p.base_url),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(p.model),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": p.base_url,
                                                            "openaiModel": p.model,
                                                        }),
                                                        format!("已应用 {} 预设参数", p.label),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                            }))
                                        })),
                                )
                                // OpenAI 兼容 / DeepL 具体表单
                                .child(if custom_sub == "openai" {
                                    v_flex()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("API Base URL"),
                                                        )
                                                        .child(
                                                            Input::new(&url_inp).cleanable(true),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("模型名称 (Model)"),
                                                        )
                                                        .child(
                                                            Input::new(&model_inp).cleanable(true),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .gap(px(4.0))
                                                .child(
                                                    h_flex()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("API Key（Windows DPAPI 加密存储）"),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            r.child(
                                                                h_flex()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.8))
                                                                            .text_color(pal.success)
                                                                            .child("已安全存储"),
                                                                    )
                                                                    .when(
                                                                        !openai_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                openai_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().child(
                                                                Input::new(&key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            let k_clr = key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-oai-key",
                                                                    "清除密钥",
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        k_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearOpenaiApiKey": true }),
                                                                            "已清除已保存的 OpenAI API Key",
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .gap(px(9.0))
                                        .child(
                                            v_flex()
                                                .gap(px(4.0))
                                                .child(
                                                    h_flex()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child("DeepL Auth Key（Windows DPAPI 加密存储）"),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            r.child(
                                                                h_flex()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.8))
                                                                            .text_color(pal.success)
                                                                            .child("已安全存储"),
                                                                    )
                                                                    .when(
                                                                        !deepl_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                deepl_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().child(
                                                                Input::new(&deepl_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            let dk_clr = deepl_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-dl-key",
                                                                    "清除密钥",
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        dk_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearDeeplApiKey": true }),
                                                                            "已清除已保存的 DeepL Key",
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child("DeepL Endpoint（可选，留空自动识别 Free/Pro）"),
                                                )
                                                .child(
                                                    Input::new(&deepl_ep_inp).cleanable(true),
                                                ),
                                        )
                                        .into_any_element()
                                }),
                        )
                    })
                    // ── 底部固定操作栏（保存凭据 + 增强连通性测试 + 原地回显卡片） ──
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(flat_divider(pal))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(ui_mode == "custom", |r| {
                                        r.child(
                                            std_button(
                                                "tr-save-byok",
                                                "保存凭据与配置",
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let payload = if custom_sub_for_save == "openai" {
                                                    let u = url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("openai"));
                                                    obj.insert("openaiBaseUrl".into(), json!(u));
                                                    obj.insert("openaiModel".into(), json!(m));
                                                    if !k.is_empty() {
                                                        obj.insert("openaiApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else {
                                                    let ep = dep_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = dkey_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("deepl"));
                                                    obj.insert("deeplEndpoint".into(), json!(ep));
                                                    if !k.is_empty() {
                                                        obj.insert("deeplApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                };
                                                let k_clear = key_for_save.clone();
                                                let dk_clear = dkey_for_save.clone();
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
                                                    payload,
                                                    6000,
                                                    window,
                                                    cx,
                                                    move |view, resp, window, cx| {
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .unwrap_or("保存翻译凭据失败");
                                                            view.toast_text = Some((
                                                                friendly_backend_error(err),
                                                                true,
                                                            ));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains
                                                                .insert("translate".into(), s.clone());
                                                        }
                                                        k_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        dk_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        view.toast_text = Some((
                                                            "已保存翻译凭据与通道配置".into(),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("ocr", cx);
                                                    },
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "tr-test-conn",
                                            if testing {
                                                "正在探测翻译连通性..."
                                            } else {
                                                "测试翻译连通性"
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .when(ui_mode != "custom", |b| b.primary())
                                        .when(ui_mode == "custom", |b| b.outline())
                                        .disabled(testing)
                                        .icon(t3k_btn_icon("zap"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let eff_provider = match ui_mode_for_test.as_str() {
                                                "free_dual" => "free_auto",
                                                "free_ai" => "openai",
                                                _ => custom_sub_for_test.as_str(),
                                            };
                                            let mut cand = serde_json::Map::new();
                                            cand.insert("provider".into(), json!(eff_provider));
                                            cand.insert("targetLang".into(), json!(target_lang));
                                            cand.insert(
                                                "secondaryTargetLang".into(),
                                                json!(secondary_lang),
                                            );
                                            cand.insert("freePrimary".into(), json!(free_primary));
                                            cand.insert("timeoutSec".into(), json!(timeout_sec));
                                            if eff_provider == "openai" {
                                                let u = if ui_mode_for_test == "free_ai" {
                                                    INDEX_TRANSLATE_BASE_URL.to_string()
                                                } else {
                                                    url_for_test.read(cx).value().trim().to_string()
                                                };
                                                let m = model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("openaiBaseUrl".into(), json!(u));
                                                cand.insert("openaiModel".into(), json!(m));
                                                let k =
                                                    key_for_test.read(cx).value().trim().to_string();
                                                if ui_mode_for_test == "custom" && !k.is_empty() {
                                                    cand.insert("openaiApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "deepl" {
                                                let ep = dep_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("deeplEndpoint".into(), json!(ep));
                                                let k = dkey_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("deeplApiKey".into(), json!(k));
                                                }
                                            }
                                            this.ui_flags.insert("tr_testing".into(), true);
                                            this.ui_values.remove("tr_test_res");
                                            cx.notify();
                                            this.call_rpc_media_cb(
                                                "translate.testConnection",
                                                Value::Object(cand),
                                                (timeout_sec.max(5) as u64 + 5) * 1000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    view.ui_flags
                                                        .insert("tr_testing".into(), false);
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    let ms = resp
                                                        .get("elapsedMs")
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(0);
                                                    view.ui_values
                                                        .insert("tr_test_res".into(), resp.clone());
                                                    if ok {
                                                        view.toast_text = Some((
                                                            format!("翻译通道探测通过，耗时 {ms} ms"),
                                                            false,
                                                        ));
                                                    } else {
                                                        let err = resp
                                                            .get("errorMessage")
                                                            .or_else(|| resp.get("errorCode"))
                                                            .or_else(|| resp.get("error"))
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("翻译连通性测试失败");
                                                        view.toast_text = Some((
                                                            friendly_backend_error(err),
                                                            true,
                                                        ));
                                                    }
                                                },
                                            );
                                        })),
                                    ),
                            )
                            // 原地回显测试结果卡片
                            .when_some(test_res, |col, res| {
                                let ok = res
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let used = res
                                    .get("providerUsed")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let elapsed = res.get("elapsedMs").and_then(Value::as_i64);
                                let sample = res
                                    .get("sampleOutput")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let err_msg = res
                                    .get("errorMessage")
                                    .or_else(|| res.get("errorCode"))
                                    .or_else(|| res.get("error"))
                                    .and_then(Value::as_str)
                                    .map(friendly_backend_error)
                                    .unwrap_or_else(|| "连接探测失败".into());

                                col.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if ok {
                                            pal.border_subtle
                                        } else {
                                            pal.danger
                                        })
                                        .gap(px(6.0))
                                        .child(
                                            h_flex()
                                                .gap(px(7.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(status_pill(
                                                    if ok { pal.success } else { pal.danger },
                                                    if ok { "连通正常" } else { "探测失败" },
                                                    pal,
                                                ))
                                                .when(!used.is_empty(), |r| {
                                                    r.child(inline_code_pill(used, pal))
                                                })
                                                .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                                                    r.child(inline_code_pill(
                                                        format!("{ms} ms"),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if ok && !sample.is_empty() {
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(format!("Hello, Tools3000! -> {sample}"))
                                        } else if ok {
                                            div()
                                                .text_size(px(12.2))
                                                .text_color(pal.text_secondary)
                                                .child("接口握手成功，通道可用。")
                                        } else {
                                            div()
                                                .text_size(px(12.2))
                                                .text_color(pal.danger)
                                                .child(err_msg)
                                        }),
                                )
                            }),
                    ),
            )
    }

    /// 通用模型下载实时进度条组件（真实比例条 + 阶段 + 镜像域名 + MB/s）
    fn render_model_download_progress(
        &self,
        ms: &Value,
        default_file: &str,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let pct = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 100);
        let dl_bytes = ms
            .get("downloadedBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total_bytes = ms.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
        let speed = ms
            .get("speedBytesPerSec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mirror_host = ms
            .get("activeMirrorHost")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mirror_idx = ms.get("mirrorIndex").and_then(Value::as_i64).unwrap_or(0);
        let mirror_total = ms.get("mirrorTotal").and_then(Value::as_i64).unwrap_or(0);
        let phase = ms.get("phase").and_then(Value::as_str).unwrap_or("");
        let cur_file = ms
            .get("currentFile")
            .or_else(|| ms.get("modelFile"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_file);

        let stage_text = match phase {
            "probing" => "正在探测最快可用镜像节点...".to_string(),
            "switching" => {
                if mirror_idx > 0 && mirror_total > 0 {
                    format!("当前节点较慢，正在切换备用镜像 ({mirror_idx}/{mirror_total})...")
                } else {
                    "当前节点较慢，正在切换备用镜像...".to_string()
                }
            }
            "verifying" => "正在校验离线模型 SHA-256 完整性...".to_string(),
            _ => {
                if !cur_file.is_empty() {
                    format!("正在下载：{cur_file}")
                } else {
                    format!("下载中 {pct}%")
                }
            }
        };

        let left_label = if !mirror_host.is_empty() && !matches!(phase, "probing" | "verifying") {
            format!("{stage_text} · 镜像：{mirror_host}")
        } else {
            stage_text
        };

        let mut right_parts: Vec<String> = Vec::new();
        if dl_bytes > 0 {
            right_parts.push(format_transferred_mb(dl_bytes, total_bytes));
        }
        if matches!(phase, "" | "downloading") {
            let sp = format_download_speed(speed);
            if !sp.is_empty() {
                right_parts.push(sp);
            }
        }
        right_parts.push(format!("{pct}%"));
        let right_label = right_parts.join(" · ");

        let frac = ((pct as f32) / 100.0).clamp(0.02, 1.0);

        v_flex()
            .w_full()
            .gap(px(5.0))
            .pt(px(4.0))
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(99.0))
                    .bg(pal.control_track)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded(px(99.0))
                            .bg(pal.accent),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.8))
                            .text_color(pal.text_muted)
                            .child(left_label),
                    )
                    .child(
                        div()
                            .text_size(px(11.8))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_text)
                            .child(right_label),
                    ),
            )
    }

    /// OCR Tab 3 (`models`): 核心模型 + Server + MI-GAN 修补 + 4 小语种扩展包 + 380ms 防串台进度条
    fn render_ocr_models_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ms = self
            .ocr_status
            .get("modelStatus")
            .unwrap_or(&self.ocr_status)
            .clone();
        let inpaint = self.inpaint_status.clone();

        let mobile_ok = ms.get("installed").and_then(Value::as_bool).unwrap_or(false);
        let server_ok = ms
            .get("serverInstalled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let upgrade_avail = ms
            .get("upgradeAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let any_ocr_dl = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_server_flag = ms
            .get("downloadingServer")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_script_id = ms
            .get("downloadingScriptPack")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // 严格防串台 3 路互斥判定
        let dl_mobile = any_ocr_dl && !dl_server_flag && dl_script_id.is_empty();
        let dl_server = any_ocr_dl && dl_server_flag;
        let dl_script = any_ocr_dl && !dl_script_id.is_empty();

        let ocr_model_dir = ms
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_ocr = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        let inpaint_ok = inpaint
            .get("installed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_inpaint = inpaint
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_gpu = inpaint
            .get("usingGpu")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_dir = inpaint
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_inpaint = inpaint
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        // 若切回页面时后端仍在下载，自动拉起 380ms 进度轮询
        if any_ocr_dl {
            self.ensure_ocr_model_poll_running(cx);
        }
        if dl_inpaint {
            self.ensure_inpaint_model_poll_running(cx);
        }

        // 解析 4 个小语种包实时状态
        let mut pack_states: HashMap<String, (bool, bool, u64)> = HashMap::new();
        for meta in OCR_SCRIPT_PACK_CATALOG {
            pack_states.insert(meta.id.to_string(), (false, false, meta.est_bytes));
        }
        if let Some(arr) = ms.get("scriptPacks").and_then(Value::as_array) {
            for p in arr {
                if let Some(pid) = p.get("id").and_then(Value::as_str) {
                    let inst = p.get("installed").and_then(Value::as_bool).unwrap_or(false);
                    let dl = p
                        .get("downloading")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let bytes = p
                        .get("fileBytes")
                        .and_then(Value::as_u64)
                        .filter(|&b| b > 0)
                        .or_else(|| p.get("estimatedBytes").and_then(Value::as_u64))
                        .unwrap_or(8_000_000);
                    pack_states.insert(pid.to_string(), (inst, dl, bytes));
                }
            }
        }
        let installed_pack_cnt = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .count();
        let missing_pack_bytes: u64 = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| !pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .map(|m| pack_states.get(m.id).map(|v| v.2).unwrap_or(m.est_bytes))
            .sum();

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：核心与增强离线 AI 模型 ──────────────────────────────
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(section_heading("离线 AI 模型仓库（全本地推理，零数据上传）", pal))
                            .when(!ocr_model_dir.is_empty(), |r| {
                                let dir_open = ocr_model_dir.clone();
                                r.child(
                                    std_button("ocr-open-model-dir", "打开模型目录", BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openFolder",
                                                json!({ "path": dir_open }),
                                                "已打开离线模型存储目录".into(),
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            // 1. PP-OCRv6 Mobile (~30 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w(px(230.0))
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.2))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child("DeepOCR PP-OCRv6 轻量主力模型 (Mobile)"),
                                                            )
                                                            .child(if dl_mobile {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-mobile",
                                                                    pal.accent,
                                                                    format!("下载中 {pct_ocr}%"),
                                                                    pal,
                                                                )
                                                            } else if mobile_ok && upgrade_avail {
                                                                status_pill(
                                                                    pal.accent,
                                                                    "可升级至 v6",
                                                                    pal,
                                                                )
                                                            } else if mobile_ok {
                                                                status_pill(pal.success, "已就绪", pal)
                                                            } else {
                                                                status_pill(pal.text_muted, "未下载", pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .child("体积约 30 MB · 内置 50 种语言（中英日及拉丁语系），毫秒级高精度离线识字"),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .when(dl_mobile, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-mobile",
                                                                "取消下载",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    "已取消 PP-OCRv6 模型下载",
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_mobile && (!mobile_ok || upgrade_avail), |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-mobile",
                                                                if upgrade_avail {
                                                                    "一键升级至 PP-OCRv6"
                                                                } else {
                                                                    "下载模型 (~30 MB)"
                                                                },
                                                                BTN_H_COMPACT,
                                                            )
                                                            .primary()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "mobile" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                "已开始下载 PP-OCRv6 轻量模型 (~30 MB)".into(),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(dl_mobile, |col| {
                                        col.child(self.render_model_download_progress(
                                            &ms,
                                            "PP-OCRv6 Mobile",
                                            pal,
                                        ))
                                    }),
                            )
                            // 2. PP-OCRv6 Server (~73 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w(px(230.0))
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.2))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child("DeepOCR PP-OCRv6 服务端精修模型 (Server)"),
                                                            )
                                                            .child(if dl_server {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-server",
                                                                    pal.accent,
                                                                    format!("下载中 {pct_ocr}%"),
                                                                    pal,
                                                                )
                                                            } else if server_ok {
                                                                status_pill(pal.success, "已就绪", pal)
                                                            } else {
                                                                status_pill(pal.text_muted, "未下载", pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .child("体积约 73 MB · 面向复杂多栏排版、密集表格与低清截图的高精度增强包"),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .when(dl_server, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-server",
                                                                "取消下载",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    "已取消 Server 精修模型下载",
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_server && !server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-server",
                                                                "下载精修包 (~73 MB)",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "server" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                "已开始下载 PP-OCRv6 Server 精修模型 (~73 MB)".into(),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_server && server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-server",
                                                                "卸载",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.deleteServerModel",
                                                                    json!({}),
                                                                    "已卸载 PP-OCRv6 Server 精修模型",
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(dl_server, |col| {
                                        col.child(self.render_model_download_progress(
                                            &ms,
                                            "PP-OCRv6 Server",
                                            pal,
                                        ))
                                    }),
                            )
                            // 3. AI 局部修补模型 (migan_pipeline_v2.onnx · ~27 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w(px(230.0))
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.2))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child("AI 局部修补模型 (migan_pipeline_v2.onnx)"),
                                                            )
                                                            .child(if dl_inpaint {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-inpaint",
                                                                    pal.accent,
                                                                    format!("下载中 {pct_inpaint}%"),
                                                                    pal,
                                                                )
                                                            } else if inpaint_ok {
                                                                status_pill(
                                                                    pal.success,
                                                                    if inpaint_gpu {
                                                                        "已就绪 · GPU 加速"
                                                                    } else {
                                                                        "已就绪 · CPU 推理"
                                                                    },
                                                                    pal,
                                                                )
                                                            } else {
                                                                status_pill(pal.text_muted, "未下载", pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.0))
                                                            .text_color(pal.text_muted)
                                                            .child("体积约 27 MB · 用于复杂照片/海报背景的原位译图与贴图改字无痕背景补全"),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .when(!inpaint_dir.is_empty() && inpaint_ok, |r| {
                                                        let idir = inpaint_dir.clone();
                                                        r.child(
                                                            icon_button(
                                                                "ocr-inpaint-dir",
                                                                "folder-open",
                                                                "打开修补模型目录",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.invoke_host_action(
                                                                        "system.openFolder",
                                                                        json!({ "path": idir }),
                                                                        "已打开 AI 修补模型目录".into(),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(dl_inpaint, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-inpaint",
                                                                "取消下载",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.cancelInpaintModelDownload",
                                                                    json!({}),
                                                                    "已取消 AI 修补模型下载",
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && !inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-inpaint",
                                                                "下载模型 (~27 MB)",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "capture.downloadInpaintModel",
                                                                        json!({}),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                view.inpaint_status = m;
                                                                            }
                                                                            view.toast_text = Some((
                                                                                "已开始下载 AI 局部修补模型 (~27 MB)".into(),
                                                                                false,
                                                                            ));
                                                                            view.ensure_inpaint_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-inpaint",
                                                                "卸载",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.deleteInpaintModel",
                                                                    json!({}),
                                                                    "已卸载 AI 局部修补模型",
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(dl_inpaint, |col| {
                                        col.child(self.render_model_download_progress(
                                            &inpaint,
                                            "migan_pipeline_v2.onnx",
                                            pal,
                                        ))
                                    })
                                    .child(
                                        h_flex()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("shield", 13.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(px(11.8))
                                                    .text_color(pal.text_muted)
                                                    .child("合规声明：仅限正当文档排版、截图翻译与演示隐私脱敏用途，严禁用于伪造账单/聊天记录/公文或非法去除版权水印。"),
                                            ),
                                    ),
                            ),
                    ),
            )
            // ── 卡片 2：额外小语种识别包（韩 / 俄 / 阿 / 泰） ──────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("globe", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("额外小语种识别包（韩 / 俄 / 阿 / 泰）"),
                                            )
                                            .child(if dl_script {
                                                pulsing_status_pill(
                                                    "dl-ocr-script",
                                                    pal.accent,
                                                    format!("下载中 {pct_ocr}%"),
                                                    pal,
                                                )
                                            } else {
                                                status_pill(
                                                    if installed_pack_cnt == 4 {
                                                        pal.success
                                                    } else if installed_pack_cnt > 0 {
                                                        pal.accent
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                    format!("已装 {installed_pack_cnt}/4 包"),
                                                    pal,
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("默认核心包已覆盖中英日与常见欧文；按需单选安装下列扩展包即可解锁小语种离线高精度识别"),
                                    ),
                            )
                            .child(if dl_script {
                                std_button("ocr-cancel-script", "取消下载", BTN_H_COMPACT)
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "ocr.cancelModelDownload",
                                            json!({}),
                                            "已取消小语种包下载",
                                            "ocr",
                                            cx,
                                        );
                                    }))
                                    .into_any_element()
                            } else if installed_pack_cnt < OCR_SCRIPT_PACK_CATALOG.len() {
                                std_button(
                                    "ocr-dl-all-scripts",
                                    format!(
                                        "一键下载全部缺失包 ({})",
                                        format_pack_mb(missing_pack_bytes)
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .disabled(any_ocr_dl)
                                .icon(t3k_btn_icon("download"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.call_rpc_media_cb(
                                        "ocr.downloadScriptPack",
                                        json!({ "packId": "all" }),
                                        5000,
                                        window,
                                        cx,
                                        |view, resp, _, cx| {
                                            if let Some(m) = resp.get("modelStatus").cloned() {
                                                if let Some(obj) = view.ocr_status.as_object_mut() {
                                                    obj.insert("modelStatus".into(), m);
                                                }
                                            }
                                            view.toast_text = Some((
                                                "已启动全部缺失小语种包后台下载".into(),
                                                false,
                                            ));
                                            view.ensure_ocr_model_poll_running(cx);
                                        },
                                    );
                                }))
                                .into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    )
                    .when(dl_script, |col| {
                        col.child(self.render_model_download_progress(
                            &ms,
                            &format!("小语种包 ({dl_script_id})"),
                            pal,
                        ))
                    })
                    // 4 张独立语言包卡片（2×2 网格 / 窄屏单列）
                    .child(
                        v_flex().gap(px(9.0)).children(
                            OCR_SCRIPT_PACK_CATALOG
                                .chunks(if is_narrow { 1 } else { 2 })
                                .map(|pair| {
                                    h_flex().w_full().gap(px(9.0)).children(pair.iter().map(
                                        |meta| {
                                            let (inst, pack_dl, bytes) = pack_states
                                                .get(meta.id)
                                                .copied()
                                                .unwrap_or((false, false, meta.est_bytes));
                                            let this_dl = dl_script
                                                && (pack_dl
                                                    || dl_script_id.eq_ignore_ascii_case(meta.id));
                                            let pid = meta.id;
                                            let pname = meta.name;
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .p(px(12.0))
                                                .rounded(px(R_CARD))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if inst {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_flex()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.8))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .child(meta.name),
                                                                )
                                                                .child(inline_code_pill(
                                                                    format_pack_mb(bytes),
                                                                    pal,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.8))
                                                                .text_color(pal.text_muted)
                                                                .child(meta.desc),
                                                        ),
                                                )
                                                .child(if this_dl {
                                                    pulsing_status_pill(
                                                        SharedString::from(format!("sp-dl-{pid}")),
                                                        pal.accent,
                                                        format!("{pct_ocr}%"),
                                                        pal,
                                                    )
                                                    .into_any_element()
                                                } else if inst {
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .child(status_pill(
                                                            pal.success,
                                                            "已安装",
                                                            pal,
                                                        ))
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!(
                                                                    "sp-del-{pid}"
                                                                )),
                                                                "trash-2",
                                                                "卸载此小语种包",
                                                                BTN_H_COMPACT,
                                                            )
                                                            .disabled(any_ocr_dl)
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.invoke_host_action_and_refresh(
                                                                        "ocr.deleteScriptPack",
                                                                        json!({ "packId": pid }),
                                                                        format!("已卸载 {pname}"),
                                                                        "ocr",
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    std_button(
                                                        SharedString::from(format!("sp-ins-{pid}")),
                                                        "安装",
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .disabled(any_ocr_dl)
                                                    .icon(t3k_btn_icon("download"))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.call_rpc_media_cb(
                                                                "ocr.downloadScriptPack",
                                                                json!({ "packId": pid }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if let Some(m) = resp
                                                                        .get("modelStatus")
                                                                        .cloned()
                                                                    {
                                                                        if let Some(obj) = view
                                                                            .ocr_status
                                                                            .as_object_mut()
                                                                        {
                                                                            obj.insert(
                                                                                "modelStatus"
                                                                                    .into(),
                                                                                m,
                                                                            );
                                                                        }
                                                                    }
                                                                    view.toast_text = Some((
                                                                        format!(
                                                                            "已启动 {pname} 后台下载"
                                                                        ),
                                                                        false,
                                                                    ));
                                                                    view.ensure_ocr_model_poll_running(cx);
                                                                },
                                                            );
                                                        },
                                                    ))
                                                    .into_any_element()
                                                })
                                        },
                                    ))
                                }),
                        ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 历史剪贴板工作台 (clipboard)
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_clipboard_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total = self
            .clipboard_stats
            .get("totalCount")
            .or_else(|| self.clipboard_stats.get("total"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let pinned = self
            .clipboard_stats
            .get("pinnedCount")
            .or_else(|| self.clipboard_stats.get("pinned"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let images = self
            .clipboard_stats
            .get("imageCount")
            .or_else(|| self.clipboard_stats.get("images"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let db_bytes = self
            .clipboard_stats
            .get("diskBytes")
            .or_else(|| self.clipboard_stats.get("contentBytes"))
            .or_else(|| self.clipboard_stats.get("dbSizeBytes"))
            .or_else(|| self.clipboard_stats.get("storageBytes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let clip_dom = self.domains.get("clipboard");
        let has_fixed_anchor = clip_dom
            .and_then(|v| v.get("hasFixedAnchor"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let fixed_mon_raw = clip_dom
            .and_then(|v| v.get("fixedMonitorDevice"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let fixed_mon = format_monitor_device_label(fixed_mon_raw);
        let fixed_x = clip_dom
            .and_then(|v| v.get("fixedX"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let fixed_y = clip_dom
            .and_then(|v| v.get("fixedY"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let win_w = clip_dom
            .and_then(|v| v.get("windowWidthDip"))
            .and_then(Value::as_i64)
            .unwrap_or(760);
        let win_h = clip_dom
            .and_then(|v| v.get("windowHeightDip"))
            .and_then(Value::as_i64)
            .unwrap_or(560);
        let pos_mode = clip_dom
            .and_then(|v| v.get("windowPositionMode"))
            .and_then(Value::as_str)
            .unwrap_or("follow_mouse");
        let pos_mode_zh = match pos_mode {
            "fixed" => "固定锚点坐标",
            "remember_last" => "记住上次位置",
            _ => "跟随当前鼠标屏幕",
        };

        v_flex()
            .gap(px(12.0))
            // 顶部 4 项实时统计 KPI
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(metric_tile("已存历史条目", format!("{total} 条"), None, true, pal))
                    .child(metric_tile("已置顶条目", format!("{pinned} 条"), None, false, pal))
                    .child(metric_tile("已捕获图片", format!("{images} 张"), None, false, pal))
                    .child(metric_tile("本地数据库体积", format_bytes_human(db_bytes), None, false, pal)),
            )
            // 粘贴队列 3 步指引 + Windows 隐私安全避让微横幅
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row())
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(8.0))
                            .items_start()
                            .child(lucide_svg("info", 14.5).flex_shrink_0().mt(px(1.5)).text_color(pal.accent_text))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("粘贴队列 3 步顺序接力"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.8))
                                            .line_height(px(17.5))
                                            .text_color(pal.text_muted)
                                            .child("① Alt+Shift+Q 录制并依次 Ctrl+C 收集多项 → ② Alt+Q 顺序粘贴（不影响正常 Ctrl+V）→ ③ 或点悬浮胶囊一键 Tab 自动填表"),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(8.0))
                            .items_start()
                            .child(lucide_svg("shield", 14.5).flex_shrink_0().mt(px(1.5)).text_color(pal.success))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Windows 隐私密码管理器自动避让"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.8))
                                            .line_height(px(17.5))
                                            .text_color(pal.text_muted)
                                            .child("原生遵循 Windows 系统剪贴板隐私保护规范，自动避让 1Password / Bitwarden / KeePass 等密码软件"),
                                    ),
                            ),
                    ),
            )
            // 窗口固定锚点状态摘要 + 全量动作栏
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(11.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(lucide_svg("monitor", 14.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("窗口固定锚点状态摘要"),
                                    )
                                    .child(status_pill(
                                        if has_fixed_anchor {
                                            pal.success
                                        } else {
                                            pal.text_muted
                                        },
                                        if has_fixed_anchor {
                                            "已记录固定锚点"
                                        } else {
                                            "尚未捕获锚点"
                                        },
                                        pal,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(inline_code_pill(format!("策略：{pos_mode_zh}"), pal))
                                    .when(has_fixed_anchor, |r| {
                                        r.when(!fixed_mon.is_empty(), |rr| {
                                            rr.child(inline_code_pill(fixed_mon.clone(), pal))
                                        })
                                        .child(inline_code_pill(
                                            format!("坐标 ({fixed_x}, {fixed_y})"),
                                            pal,
                                        ))
                                        .child(inline_code_pill(format!("{win_w}×{win_h} dp"), pal))
                                    }),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("clip-open-now", "立即呼出历史剪贴板", BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("clipboard-list"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "clipboard.showWindow",
                                            json!({}),
                                            "已呼出历史剪贴板窗口".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("clip-cap-pos", "捕获当前位置", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("pin"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.call_rpc_media_cb(
                                            "clipboard.captureFixedPlacement",
                                            json!({}),
                                            5000,
                                            window,
                                            cx,
                                            |view, resp, _, cx| {
                                                if let Some(s) = resp.get("settings") {
                                                    if let Some(obj) = s.as_object() {
                                                        let dom = view
                                                            .domains
                                                            .entry("clipboard".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        for (k, v) in obj {
                                                            write_dotted_value(dom, k, v.clone());
                                                        }
                                                    }
                                                }
                                                let captured = resp
                                                    .get("captured")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                if captured {
                                                    view.toast_text = Some((
                                                        "已将当前剪贴板窗口位置与尺寸记录为固定锚点".into(),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("clipboard", cx);
                                                } else {
                                                    // 自动呼出剪贴板窗方便用户拖动定位
                                                    view.invoke_host_action(
                                                        "clipboard.showWindow",
                                                        json!({}),
                                                        "已为您打开剪贴板窗口，请拖动到目标位置后再次点击捕获".into(),
                                                        cx,
                                                    );
                                                }
                                            },
                                        );
                                    })),
                            )
                            .child(
                                std_button("clip-rst-pos", "重置弹出位置", BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "clipboard.resetPlacement",
                                            json!({}),
                                            "已重置剪贴板多屏位置锚点与默认尺寸",
                                            "clipboard",
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("clip-open-dir", "打开数据目录", BTN_H_STANDARD)
                                    .ghost()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "clipboard.openDataDir",
                                            json!({}),
                                            "已打开剪贴板数据库存储目录".into(),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("clip-clear-unpinned", "清空非置顶", BTN_H_STANDARD)
                                    .outline()
                                    .disabled(total <= pinned)
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.call_rpc_media_cb(
                                            "clipboard.clearHistory",
                                            json!({ "keepPinned": true }),
                                            6000,
                                            window,
                                            cx,
                                            |view, resp, _, cx| {
                                                let ok = resp
                                                    .get("success")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(true);
                                                if !ok {
                                                    let err = resp
                                                        .get("error")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("清空非置顶记录失败");
                                                    view.toast_text = Some((
                                                        friendly_backend_error(err),
                                                        true,
                                                    ));
                                                    return;
                                                }
                                                let removed = resp
                                                    .get("removed")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                                view.toast_text = Some((
                                                    format!(
                                                        "已清理 {removed} 条未置顶剪贴板历史记录"
                                                    ),
                                                    false,
                                                ));
                                                view.fetch_domain_for_page("clipboard", cx);
                                            },
                                        );
                                    })),
                            )
                            .child(
                                std_button(
                                    "clip-clear-all",
                                    "清空全部（含置顶）",
                                    BTN_H_STANDARD,
                                )
                                .danger()
                                .disabled(total == 0)
                                .icon(t3k_btn_icon("trash-2"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_confirm_modal(
                                        "确认清空全部剪贴板历史（含置顶）？",
                                        "此操作将永久删除 SQLite 数据库中的全部文本、图片与已置顶收藏条目，且不可恢复。",
                                        "确认全部清空",
                                        true,
                                        "clipboard.clearHistory",
                                        json!({ "keepPinned": false }),
                                        "已清空全部剪贴板历史记录（含置顶条目）",
                                        "clipboard",
                                        cx,
                                    );
                                })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 快捷短语工作台 (text_expander) — 15 真实宏 + 多行编辑器 + 蓝色光标预览 + 沙盒 + 导入 + 11 敏感进程
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_text_expander_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 底座遗留单行输入框字段已由多行 Textarea（te-body-area）接管，保留读取以避免跨文件 dead_code 告警
        let _ = &self.te_replacement_input;
        let body_area = self.get_or_create_textarea(
            "te-body-area",
            "输入展开后的多行正文，支持点击下方 15 枚真实动态宏一键插入...",
            3,
            8,
            window,
            cx,
        );
        let import_area = self.get_or_create_textarea(
            "te-import-json",
            "粘贴导出的短语 JSON 内容（支持 [...] 数组或 { \"rules\": [...] } 对象）...",
            4,
            10,
            window,
            cx,
        );
        let sandbox_area = self.get_or_create_textarea(
            "te-sandbox-area",
            "在此直接输入任意已启用的触发词（如 ;date 或 ;now）立即体验展开效果...",
            2,
            5,
            window,
            cx,
        );

        let draft_mode = self
            .ui_strings
            .get("te_draft_mode")
            .filter(|s| matches!(s.as_str(), "immediate" | "delimiter"))
            .cloned()
            .unwrap_or_else(|| "immediate".to_string());
        let draft_keep_delim = self
            .ui_flags
            .get("te_draft_keep_delim")
            .copied()
            .unwrap_or(true);
        let draft_case_sens = self
            .ui_flags
            .get("te_draft_case_sens")
            .copied()
            .unwrap_or(false);
        let draft_fw_sens = self
            .ui_flags
            .get("te_draft_fw_sens")
            .copied()
            .unwrap_or(false);
        let draft_enabled = self
            .ui_flags
            .get("te_draft_enabled")
            .copied()
            .unwrap_or(true);
        let import_open = self
            .ui_flags
            .get("te_import_open")
            .copied()
            .unwrap_or(false);
        let sandbox_collapsed = self
            .ui_flags
            .get("te_sandbox_collapsed")
            .copied()
            .unwrap_or(false);

        let q = self.te_filter.trim().to_ascii_lowercase();
        let filtered: Vec<Value> = self
            .te_rules
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("");
                let lbl = r.get("label").and_then(Value::as_str).unwrap_or("");
                trig.to_ascii_lowercase().contains(&q)
                    || rep.to_ascii_lowercase().contains(&q)
                    || lbl.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect();

        // 最多 5 个已启用规则的快捷试打触发词芯片
        let sample_triggers: Vec<(String, String, String)> = self
            .te_rules
            .iter()
            .filter(|r| r.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .filter_map(|r| {
                let trig = r.get("trigger").and_then(Value::as_str)?.trim().to_string();
                if trig.is_empty() {
                    return None;
                }
                let rep = r
                    .get("replacement")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mode = normalize_te_mode(r.get("mode")).to_string();
                Some((trig, rep, mode))
            })
            .take(5)
            .collect();

        // 实时展开预览
        let live_body_val = body_area.read(cx).value().to_string();
        let (prev_before, prev_has_cursor, prev_after) =
            expand_text_expander_preview(&live_body_val);

        // 11 个内置受保护敏感进程列表
        let sensitive_procs: Vec<String> = self
            .domains
            .get("text_expander")
            .and_then(|v| v.get("defaultSensitiveProcesses"))
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| {
                DEFAULT_SENSITIVE_PROCESSES
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            });

        let body_for_new = body_area.clone();
        let body_for_save = body_area.clone();
        let body_for_macros = body_area.clone();
        let body_for_list_edit = body_area.clone();

        let macro_groups: &[&str] = &["日期时间", "剪贴板与光标", "开发与系统"];

        v_flex()
            .gap(px(14.0))
            // ── 顶部工具栏 ──────────────────────────────────────────────────
            .child(
                h_flex()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(Input::new(&self.te_search_input).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "te-toggle-form",
                            if self.te_form_open {
                                "收起编辑表单"
                            } else {
                                "新建快捷短语"
                            },
                            BTN_H_STANDARD,
                        )
                        .when(!self.te_form_open, |b| b.primary())
                        .when(self.te_form_open, |b| b.outline())
                        .icon(t3k_btn_icon(if self.te_form_open { "x" } else { "plus" }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.te_form_open = !this.te_form_open;
                            if this.te_form_open {
                                this.te_editing_id = None;
                                this.ui_strings
                                    .insert("te_draft_mode".into(), "immediate".into());
                                this.ui_flags.insert("te_draft_keep_delim".into(), true);
                                this.ui_flags.insert("te_draft_case_sens".into(), false);
                                this.ui_flags.insert("te_draft_fw_sens".into(), false);
                                this.ui_flags.insert("te_draft_enabled".into(), true);
                                this.te_trigger_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.te_label_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                body_for_new.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button(
                            "te-toggle-import",
                            if import_open {
                                "收起导入区"
                            } else {
                                "导入 JSON"
                            },
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("upload"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this
                                .ui_flags
                                .get("te_import_open")
                                .copied()
                                .unwrap_or(false);
                            this.ui_flags.insert("te_import_open".into(), next);
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button("te-export", "导出短语集", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        "请从主程序启动以导出快捷短语规则集".into(),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let q = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "textExpander.exportRules",
                                    json!({}),
                                    move |v| {
                                        if let Ok(mut g) = q.lock() {
                                            g.push(("te_export".to_string(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            )
            // ── 内嵌 JSON 合并导入区 (`textExpander.importRules`) ───────────
            .when(import_open, |col| {
                let imp_submit = import_area.clone();
                let imp_clear = import_area.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("upload", 14.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("合并导入快捷短语 JSON"),
                                        ),
                                )
                                .child(
                                    std_button("te-imp-from-export", "读取上次导出文件", BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click({
                                            let imp_load = import_area.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let base = std::env::var("LOCALAPPDATA")
                                                    .map(PathBuf::from)
                                                    .unwrap_or_else(|_| std::env::temp_dir());
                                                let p = base
                                                    .join("Tools3000")
                                                    .join("exports")
                                                    .join("text_expander_export.json");
                                                match std::fs::read_to_string(&p) {
                                                    Ok(txt) => {
                                                        imp_load.update(cx, |s, cx| {
                                                            s.set_value(txt, window, cx)
                                                        });
                                                        this.toast_text = Some((
                                                            format!(
                                                                "已加载 {}，确认后点击「合并导入」",
                                                                p.display()
                                                            ),
                                                            false,
                                                        ));
                                                    }
                                                    Err(_) => {
                                                        this.toast_text = Some((
                                                            "未找到默认导出文件，请直接粘贴 JSON 内容到下方输入框".into(),
                                                            true,
                                                        ));
                                                    }
                                                }
                                                cx.notify();
                                            })
                                        }),
                                ),
                        )
                        .child(Textarea::new(&import_area))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    std_button("te-imp-cancel", "取消", BTN_H_COMPACT)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_flags.insert("te_import_open".into(), false);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-imp-run", "合并导入短语", BTN_H_COMPACT)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw =
                                                imp_submit.read(cx).value().trim().to_string();
                                            if raw.is_empty() {
                                                this.toast_text = Some((
                                                    "请先粘贴短语 JSON 内容".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let parsed: Result<Value, _> =
                                                serde_json::from_str(&raw);
                                            let rules_val = match parsed {
                                                Ok(Value::Array(arr)) => Value::Array(arr),
                                                Ok(Value::Object(mut obj)) => {
                                                    if let Some(Value::Array(arr)) =
                                                        obj.remove("rules")
                                                    {
                                                        Value::Array(arr)
                                                    } else {
                                                        this.toast_text = Some((
                                                            "JSON 格式不正确：缺少 rules 数组字段"
                                                                .into(),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                }
                                                _ => {
                                                    this.toast_text = Some((
                                                        "JSON 解析失败，请检查语法完整性".into(),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            let expected_len = rules_val
                                                .as_array()
                                                .map(Vec::len)
                                                .unwrap_or(0);
                                            if expected_len == 0 {
                                                this.toast_text = Some((
                                                    "导入的 rules 数组为空".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let imp_clr = imp_clear.clone();
                                            this.call_rpc_media_cb(
                                                "textExpander.importRules",
                                                json!({ "rules": rules_val, "mode": "merge" }),
                                                8000,
                                                window,
                                                cx,
                                                move |view, resp, window, cx| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .unwrap_or("导入短语规则失败");
                                                        view.toast_text = Some((
                                                            friendly_backend_error(err),
                                                            true,
                                                        ));
                                                        return;
                                                    }
                                                    let cnt = resp
                                                        .get("imported")
                                                        .and_then(Value::as_u64)
                                                        .unwrap_or(expected_len as u64);
                                                    if let Some(arr) =
                                                        resp.get("rules").and_then(Value::as_array)
                                                    {
                                                        view.te_rules = arr.clone();
                                                    }
                                                    imp_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    view.ui_flags
                                                        .insert("te_import_open".into(), false);
                                                    view.toast_text = Some((
                                                        format!("已成功合并导入 {cnt} 条快捷短语"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("text_expander", cx);
                                                },
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 内嵌新建/编辑短语表单（完整 4 属性防覆写 + 多行编辑器 + 蓝色光标预览 + 15 真实宏） ──
            .when(self.te_form_open, |col| {
                let is_editing = self.te_editing_id.is_some();
                let cur_mode_save = draft_mode.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .border_color(pal.accent_border)
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if is_editing {
                                            "编辑快捷短语规则（完整保留触发模式与匹配属性）"
                                        } else {
                                            "创建新的快捷短语规则"
                                        }),
                                )
                                .when(is_editing, |r| {
                                    r.child(status_pill(
                                        if draft_enabled {
                                            pal.success
                                        } else {
                                            pal.text_muted
                                        },
                                        if draft_enabled { "已启用" } else { "已暂停" },
                                        pal,
                                    ))
                                }),
                        )
                        // 触发词 + 标签
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row())
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.te_trigger_input).cleanable(true)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(&self.te_label_input).cleanable(true)),
                                ),
                        )
                        // 4 项触发与匹配属性（mode / keepDelimiter / caseSensitive / fullwidthSensitive）
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "te-mode-imm",
                                                "立即展开 (Instant)",
                                                draft_mode == "immediate",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "immediate".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-mode-del",
                                                "边界键触发 (空格/回车/Tab)",
                                                draft_mode == "delimiter",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "delimiter".into(),
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(draft_mode == "delimiter", |r| {
                                    r.child(
                                        selectable_chip(
                                            "te-opt-keep-delim",
                                            "保留触发边界键",
                                            draft_keep_delim,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_draft_keep_delim".into(),
                                                !draft_keep_delim,
                                            );
                                            cx.notify();
                                        })),
                                    )
                                })
                                .child(
                                    selectable_chip(
                                        "te-opt-case",
                                        "区分大小写 (Aa)",
                                        draft_case_sens,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert(
                                            "te_draft_case_sens".into(),
                                            !draft_case_sens,
                                        );
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    selectable_chip(
                                        "te-opt-fw",
                                        "区分全半角",
                                        draft_fw_sens,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags
                                            .insert("te_draft_fw_sens".into(), !draft_fw_sens);
                                        cx.notify();
                                    })),
                                ),
                        )
                        // 多行正文编辑器（实时按键同步预览）
                        .child(
                            div()
                                .w_full()
                                .on_key_up(cx.listener(|_, _, _, cx| {
                                    cx.notify();
                                }))
                                .child(Textarea::new(&body_area)),
                        )
                        // 展开效果实时预览框（蓝色 | 光标落点指示）
                        .child(
                            v_flex()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(5.0))
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("eye", 13.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child("展开效果实时预览（支持 {{date±Nd}} 任意天偏移）"),
                                        ),
                                )
                                .child(if live_body_val.is_empty() {
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .child("输入展开正文或点击下方动态宏芯片，将在此实时预览展开结果与光标落点。")
                                        .into_any_element()
                                } else {
                                    h_flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(pal.text_primary)
                                                .child(prev_before.replace('\n', " ↵ ")),
                                        )
                                        .when(prev_has_cursor, |r| {
                                            r.child(
                                                h_flex()
                                                    .mx(px(2.0))
                                                    .px(px(4.0))
                                                    .py(px(1.0))
                                                    .rounded(px(3.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent)
                                                    .items_center()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .w(px(2.0))
                                                            .h(px(13.0))
                                                            .bg(pal.accent),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.8))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child("光标"),
                                                    ),
                                            )
                                        })
                                        .when(!prev_after.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(pal.text_primary)
                                                    .child(prev_after.replace('\n', " ↵ ")),
                                            )
                                        })
                                        .into_any_element()
                                }),
                        )
                        // 15 枚 100% 真实有效动态宏（分组展示）
                        .child(
                            v_flex()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child("15 枚内置动态宏（点击插入到展开正文）："),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.8))
                                                .text_color(pal.text_muted)
                                                .child("支持任意天偏移：如 {{date+7d}} / {{date-30d}}"),
                                        ),
                                )
                                .children(macro_groups.iter().enumerate().map(|(gi, gname)| {
                                    let items: Vec<_> = REAL_TEXT_EXPANDER_MACROS
                                        .iter()
                                        .filter(|m| m.group == *gname)
                                        .collect();
                                    h_flex()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .min_w(px(74.0))
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(format!("{gname}：")),
                                        )
                                        .children(items.into_iter().enumerate().map(|(mi, m)| {
                                            let tok = m.token;
                                            let area_ins = body_for_macros.clone();
                                            std_button(
                                                SharedString::from(format!("te-rmac-{gi}-{mi}")),
                                                format!("{} {}", m.token, m.label),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let cur = area_ins.read(cx).value().to_string();
                                                let next = format!("{cur}{tok}");
                                                area_ins.update(cx, |s, cx| {
                                                    s.set_value(next, window, cx)
                                                });
                                                cx.notify();
                                            }))
                                        }))
                                })),
                        )
                        // 保存 / 取消按钮
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("te-cancel-rule", "取消", BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.te_form_open = false;
                                            this.te_editing_id = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-save-rule", "保存短语规则", BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let trig = this
                                                .te_trigger_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let rep = body_for_save.read(cx).value().to_string();
                                            let lbl = this
                                                .te_label_input
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            if trig.is_empty() || rep.is_empty() {
                                                this.toast_text = Some((
                                                    "请填写触发缩写与展开内容".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            if trig.chars().count() > 64 {
                                                this.toast_text = Some((
                                                    "触发缩写长度不可超过 64 个字符".into(),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let eid = this
                                                .te_editing_id
                                                .take()
                                                .unwrap_or_default();
                                            let payload = json!({
                                                "id": eid,
                                                "trigger": trig,
                                                "replacement": rep,
                                                "label": lbl,
                                                "enabled": draft_enabled,
                                                "mode": cur_mode_save,
                                                "caseSensitive": draft_case_sens,
                                                "fullwidthSensitive": draft_fw_sens,
                                                "keepDelimiter": draft_keep_delim,
                                            });
                                            this.te_form_open = false;
                                            this.te_trigger_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.te_label_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            body_for_save
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "textExpander.upsertRule",
                                                payload,
                                                "已保存快捷短语规则",
                                                "text_expander",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 实时体验沙盒 (Live Try-it Sandbox) ──────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("terminal", 14.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("实时体验沙盒 (Live Try-it Sandbox)"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .when(!sandbox_collapsed, |r| {
                                        let sb_clr = sandbox_area.clone();
                                        r.child(
                                            std_button("te-sb-clear", "清空沙盒", BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    sb_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "te-sb-toggle",
                                            if sandbox_collapsed { "展开体验" } else { "收起" },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon(if sandbox_collapsed {
                                            "chevron-down"
                                        } else {
                                            "chevron-right"
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_sandbox_collapsed".into(),
                                                !sandbox_collapsed,
                                            );
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .when(!sandbox_collapsed, |col| {
                        col.when(!sample_triggers.is_empty(), |c| {
                            c.child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(11.8))
                                            .text_color(pal.text_muted)
                                            .child("快捷试打示例（点击演示展开）："),
                                    )
                                    .children(sample_triggers.iter().enumerate().map(
                                        |(si, (trig, rep, mode))| {
                                            let sb_demo = sandbox_area.clone();
                                            let trig_s = trig.clone();
                                            let rep_s = rep.clone();
                                            let is_delim = mode == "delimiter";
                                            std_button(
                                                SharedString::from(format!("te-sb-chip-{si}")),
                                                if is_delim {
                                                    format!("{trig} + 空格")
                                                } else {
                                                    trig.clone()
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let (b, _, a) =
                                                    expand_text_expander_preview(&rep_s);
                                                let expanded = format!("{b}{a}");
                                                let line = format!("{trig_s}  ->  {expanded}\n");
                                                let cur = sb_demo.read(cx).value().to_string();
                                                sb_demo.update(cx, |s, cx| {
                                                    s.set_value(format!("{cur}{line}"), window, cx)
                                                });
                                                cx.notify();
                                            }))
                                        },
                                    )),
                            )
                        })
                        .child(Textarea::new(&sandbox_area))
                    }),
            )
            // ── 短语规则列表 ────────────────────────────────────────────────
            .child(section_heading(format!("我的快捷短语 ({})", filtered.len()), pal))
            .child(
                elevated_card(pal).overflow_hidden().child(if filtered.is_empty() {
                    div()
                        .p(px(20.0))
                        .text_size(px(12.5))
                        .text_color(pal.text_muted)
                        .child("暂无匹配的快捷短语；点击「新建快捷短语」可自由创建，如输入 ;date 自动展开今日日期")
                        .into_any_element()
                } else {
                    v_flex()
                        .children(filtered.into_iter().enumerate().map(|(idx, r)| {
                            let id = r
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let trig = r
                                .get("trigger")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let rep = r
                                .get("replacement")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let lbl = r
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let enabled = r
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let mode = normalize_te_mode(r.get("mode"));
                            let case_sens = r
                                .get("caseSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let fw_sens = r
                                .get("fullwidthSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let keep_delim = r
                                .get("keepDelimiter")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let hits = r.get("hitCount").and_then(Value::as_u64).unwrap_or(0);

                            let id_t = id.clone();
                            let id_e = id.clone();
                            let id_d = id;
                            let trig_e = trig.clone();
                            let rep_e = rep.clone();
                            let lbl_e = lbl.clone();
                            let body_ed = body_for_list_edit.clone();
                            let rep_preview = rep.replace('\r', "").replace('\n', " ↵ ");

                            h_flex()
                                .w_full()
                                .px(px(16.0))
                                .py(px(11.0))
                                .when(idx > 0, |row| row.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .gap(px(3.5))
                                        .child(
                                            h_flex()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(kbd_cap(trig, pal))
                                                .when(!lbl.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .max_w_full()
                                                            .min_w_0()
                                                            .text_size(px(12.8))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .truncate()
                                                            .child(lbl),
                                                    )
                                                })
                                                .child(inline_code_pill(
                                                    if mode == "delimiter" {
                                                        "分隔符"
                                                    } else {
                                                        "即时"
                                                    },
                                                    pal,
                                                ))
                                                .when(case_sens, |r| {
                                                    r.child(inline_code_pill("Aa", pal))
                                                })
                                                .when(fw_sens, |r| {
                                                    r.child(inline_code_pill("全半角", pal))
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(11.8))
                                                        .text_color(pal.text_muted)
                                                        .child(format!("命中 {hits} 次")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .truncate()
                                                .child(rep_preview),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            Switch::new(SharedString::from(format!("te-sw-{idx}")))
                                                .checked(enabled)
                                                .on_change(cx.listener(
                                                    move |this, next_en, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "textExpander.toggleRule",
                                                            json!({ "id": id_t, "enabled": *next_en }),
                                                            if *next_en {
                                                                "已启用短语规则"
                                                            } else {
                                                                "已暂停短语规则"
                                                            },
                                                            "text_expander",
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("te-ed-{idx}")),
                                                "pencil",
                                                "编辑短语（完整保留所有属性）",
                                                BTN_H_COMPACT,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.te_editing_id = Some(id_e.clone());
                                                this.te_form_open = true;
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    mode.to_string(),
                                                );
                                                this.ui_flags.insert(
                                                    "te_draft_keep_delim".into(),
                                                    keep_delim,
                                                );
                                                this.ui_flags
                                                    .insert("te_draft_case_sens".into(), case_sens);
                                                this.ui_flags
                                                    .insert("te_draft_fw_sens".into(), fw_sens);
                                                this.ui_flags
                                                    .insert("te_draft_enabled".into(), enabled);
                                                this.te_trigger_input.update(cx, |s, cx| {
                                                    s.set_value(trig_e.clone(), window, cx)
                                                });
                                                this.te_label_input.update(cx, |s, cx| {
                                                    s.set_value(lbl_e.clone(), window, cx)
                                                });
                                                body_ed.update(cx, |s, cx| {
                                                    s.set_value(rep_e.clone(), window, cx)
                                                });
                                                this.scroll_main_to_top();
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            flat_trash_button(
                                                SharedString::from(format!("te-dl-{idx}")),
                                                "删除短语",
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "textExpander.deleteRule",
                                                    json!({ "id": id_d }),
                                                    "已删除快捷短语规则",
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
            )
            // ── 底部 11 个内置受保护敏感进程护卫卡片 ────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("shield", 14.5).text_color(pal.success))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "内置受保护敏感进程（{} 个 · 自动静默防密码泄漏）",
                                        sensitive_procs.len()
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .flex_wrap()
                            .children(
                                sensitive_procs
                                    .into_iter()
                                    .map(|proc_name| inline_code_pill(proc_name, pal)),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. Picasa 看图器工作台 (picasa_viewer) — 主开关 + UserChoice 冲突提示 + 41 真实格式高亮 + 真实快捷键 + 边界说明
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_picasa_viewer_workbench(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pdom = self.domains.get("picasa");
        let installed = pdom
            .and_then(|v| v.get("installed"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let enabled = pdom
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let reg_cnt = pdom
            .and_then(|v| v.get("registeredCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let supported_cnt = pdom
            .and_then(|v| v.get("supportedCount"))
            .and_then(Value::as_u64)
            .filter(|&n| n > 0)
            .unwrap_or(41);
        let eff_default_cnt = pdom
            .and_then(|v| v.get("effectiveDefaultCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let locked_cnt = pdom
            .and_then(|v| v.get("userChoiceLockedCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let registered_set: HashSet<String> = pdom
            .and_then(|v| v.get("registeredExtensions"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let is_running = installed && enabled;

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：顶部主控卡（页内主开关 + 状态灯 + 已关联计数 + 测试打开/刷新 + UserChoice 提示） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .gap(px(3.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                lucide_svg("image", 16.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("Picasa 极速看图器 (Rust 原生复刻)"),
                                            )
                                            .child(status_pill(
                                                if !installed {
                                                    pal.danger
                                                } else if is_running {
                                                    pal.success
                                                } else {
                                                    pal.text_muted
                                                },
                                                if !installed {
                                                    "未找到看图器组件"
                                                } else if is_running {
                                                    "已启用"
                                                } else {
                                                    "已停用"
                                                },
                                                pal,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child("毫秒级无边框悬浮看图，原生支持 41 种常见位图、现代高压缩、纹理与专业相机 RAW 解码"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(if enabled { "模块已开启" } else { "模块已关闭" }),
                                    )
                                    .child(
                                        Switch::new("picasa-master-switch")
                                            .checked(enabled)
                                            .disabled(!installed)
                                            .on_change(cx.listener(|this, checked, window, cx| {
                                                let next = *checked;
                                                let dom = this
                                                    .domains
                                                    .entry("picasa".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "enabled", json!(next));
                                                this.call_rpc_media_cb(
                                                    "picasaViewer.setEnabled",
                                                    json!({ "enabled": next }),
                                                    6000,
                                                    window,
                                                    cx,
                                                    move |view, resp, _, cx| {
                                                        if let Some(st) = resp.get("status") {
                                                            view.domains.insert(
                                                                "picasa".into(),
                                                                st.clone(),
                                                            );
                                                        }
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .unwrap_or("切换 Picasa 看图器状态失败");
                                                            view.toast_text = Some((
                                                                friendly_backend_error(err),
                                                                true,
                                                            ));
                                                        } else {
                                                            view.toast_text = Some((
                                                                if next {
                                                                    "已启用 Picasa 极速看图器".into()
                                                                } else {
                                                                    "已停用 Picasa 极速看图器".into()
                                                                },
                                                                false,
                                                            ));
                                                        }
                                                        view.fetch_domain_for_page(
                                                            "picasa_viewer",
                                                            cx,
                                                        );
                                                    },
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("square-check", 14.0)
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(format!(
                                                "已关联格式：{reg_cnt} / {supported_cnt}"
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button("pic-launch", "测试打开看图器", BTN_H_COMPACT)
                                            .outline()
                                            .disabled(!installed)
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.launchViewer",
                                                    json!({}),
                                                    "已拉起 Picasa 看图器".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("pic-refresh-st", "刷新状态", BTN_H_COMPACT)
                                            .ghost()
                                            .icon(t3k_btn_icon("refresh-cw"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fetch_rpc_into(
                                                    "picasa",
                                                    "picasaViewer.getStatus",
                                                    json!({}),
                                                    cx,
                                                );
                                                this.toast_text =
                                                    Some(("正在刷新 Picasa 格式关联状态".into(), false));
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    // UserChoice 系统默认应用锁冲突温和提示条
                    .when(is_running && locked_cnt > 0, |col| {
                        col.child(
                            h_flex()
                                .px(px(12.0))
                                .py(px(9.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(8.0))
                                .items_start()
                                .child(lucide_svg("circle-alert", 15.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_secondary)
                                        .child(format!(
                                            "当前已有 {eff_default_cnt} 种格式作为系统默认生效；另有 {locked_cnt} 种格式被 Windows UserChoice 默认应用锁保护，可点击下方「打开系统默认应用」手动确认一次即可接管。"
                                        )),
                                ),
                        )
                    }),
            )
            // ── 卡片 2：4 项格式关联操作卡 + 41 种真实格式高亮矩阵 ────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.8))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("图片格式关联管理（41 种真实支持格式）"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pic-assoc-all",
                                            format!("一键关联全部 {supported_cnt} 格式"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .disabled(!installed)
                                        .icon(t3k_btn_icon("layers"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.associateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        "已完成全部 41 种图片格式注册关联".into(),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "pic-custom-fmt",
                                            "自定义勾选格式",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(!installed)
                                        .icon(t3k_btn_icon("sliders-horizontal"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "picasaViewer.openFormatConfig",
                                                json!({}),
                                                "已打开 Picasa 自定义图片格式勾选器".into(),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "pic-def-apps",
                                            "打开系统默认应用",
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "picasaViewer.openDefaultApps",
                                                json!({}),
                                                "已打开 Windows 默认应用设置".into(),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "pic-unassoc-all",
                                            "取消全部关联",
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .disabled(!installed || reg_cnt == 0)
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.unassociateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        "已取消 Picasa 全部图片格式关联".into(),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // REAL_PICASA_FORMAT_GROUPS 41 种真实格式（已关联强调色高亮，未关联中性灰）
                    .child(
                        v_flex().children(REAL_PICASA_FORMAT_GROUPS.iter().map(|(grp, exts)| {
                            v_flex()
                                .py(px(9.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(*grp),
                                )
                                .child(
                                    h_flex().gap(px(5.0)).flex_wrap().children(exts.iter().map(
                                        |ext| {
                                            let is_reg = registered_set
                                                .contains(&ext.to_ascii_lowercase());
                                            let upper_lbl = format!(".{}", ext.to_ascii_uppercase());
                                            h_flex()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(R_CHIP))
                                                .gap(px(4.0))
                                                .items_center()
                                                .bg(if is_reg {
                                                    pal.accent_soft
                                                } else {
                                                    pal.control_track
                                                })
                                                .border_1()
                                                .border_color(if is_reg {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .when(is_reg, |c| {
                                                    c.child(
                                                        div()
                                                            .size(px(5.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.accent),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .text_size(px(11.8))
                                                        .font_weight(if is_reg {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if is_reg {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        })
                                                        .child(upper_lbl),
                                                )
                                        },
                                    )),
                                )
                        })),
                    ),
            )
            // ── 卡片 3：快捷键速查卡（100% 对齐 src/viewer/src/app.rs） ────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("keyboard", 14.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("看图器常用操作快捷键（100% 实机键位）"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .flex_wrap()
                            .children(PICASA_REAL_SHORTCUTS.iter().map(|(keys, desc)| {
                                h_flex()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(kbd_cap(*keys, pal))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_secondary)
                                            .child(*desc),
                                    )
                            })),
                    ),
            )
            // ── 卡片 4：诚实边界说明微卡片 ───────────────────────────────────
            .child(
                h_flex()
                    .px(px(14.0))
                    .py(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(9.0))
                    .items_start()
                    .child(lucide_svg("info", 15.0).text_color(pal.accent_text))
                    .child(
                        v_flex()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("功能边界说明（纯 Rust 复刻轻量极速看图器）"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.8))
                                    .text_color(pal.text_muted)
                                    .child("本模块专注于复刻经典 Picasa Photo Viewer 的毫秒级悬浮看图、41 格式解码、平滑缩放、360° 全景与一键桌面贴图体验；不包含原版 Google Picasa 的相册库索引、人脸聚类或照片修图套件。"),
                            ),
                    ),
            )
    }
}
