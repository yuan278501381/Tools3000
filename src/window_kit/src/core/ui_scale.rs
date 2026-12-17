// ─────────────────────────────────────────────────────────────────────────────
// core/ui_scale.rs — 全栈统一 UI 缩放单一事实源算法（与 C++ DpiUtils.h /
//                    Rust design_tokens::ui_scale 字节级等价）
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::json::parse_json;
use crate::core::win_utils::MonitorInfo;
use std::fs;
use std::path::Path;

pub const DEFAULT_DPI: u32 = 96;
pub const MIN_PHYSICAL_DPI_SCALE: f32 = 1.0;
pub const MAX_PHYSICAL_DPI_SCALE: f32 = 5.0;

pub const MIN_USER_UI_SCALE: f32 = 0.85;
pub const MAX_USER_UI_SCALE: f32 = 1.50;
pub const DEFAULT_USER_UI_SCALE: f32 = 1.0;
pub const MAX_EFFECTIVE_UI_SCALE: f32 = 6.0;

pub const AUTO_HIDPI_MIN_LONG_EDGE_PX: i32 = 2500;
pub const AUTO_HIDPI_MIN_SHORT_EDGE_PX: i32 = 1400;
pub const AUTO_HIDPI_MIN_DPI_SCALE: f32 = 1.49;
pub const AUTO_HIDPI_MAX_DPI_SCALE: f32 = 1.99;
pub const AUTO_HIDPI_LAPTOP_SCALE: f32 = 1.08;

pub const AUTO_LOGICAL_4K_RAW_LONG_DIP: f32 = 3400.0;
pub const AUTO_LOGICAL_4K_RAW_SHORT_DIP: f32 = 1800.0;
pub const AUTO_LOGICAL_4K_RAW_SCALE: f32 = 1.18;

pub const AUTO_LOGICAL_HIGH_LONG_DIP: f32 = 2400.0;
pub const AUTO_LOGICAL_HIGH_SHORT_DIP: f32 = 1350.0;
pub const AUTO_LOGICAL_HIGH_SCALE: f32 = 1.12;

pub const AUTO_LOGICAL_MID_LONG_DIP: f32 = 2000.0;
pub const AUTO_LOGICAL_MID_SHORT_DIP: f32 = 1120.0;
pub const AUTO_LOGICAL_MID_SCALE: f32 = 1.08;

pub const MIN_SYSTEM_TEXT_SCALE_PCT: u32 = 100;
pub const MAX_SYSTEM_TEXT_SCALE_PCT: u32 = 225;
pub const MAX_AUTO_TEXT_SCALE_BOOST: f32 = 1.30;

/// 只读查询 Windows 系统辅助功能「文本大小 (TextScaleFactor)」百分比（100..=225，默认 100）
pub fn query_system_text_scale_percent() -> u32 {
    #[cfg(windows)]
    {
        const HKEY_CURRENT_USER_RAW: isize = -2147483647_isize; // 0x80000001
        const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
        #[link(name = "advapi32")]
        extern "system" {
            fn RegGetValueW(
                hkey: isize,
                sub_key: *const u16,
                value: *const u16,
                flags: u32,
                pdw_type: *mut u32,
                pv_data: *mut core::ffi::c_void,
                pcb_data: *mut u32,
            ) -> i32;
        }
        let sub_key: Vec<u16> = "Software\\Microsoft\\Accessibility\0"
            .encode_utf16()
            .collect();
        let val_name: Vec<u16> = "TextScaleFactor\0".encode_utf16().collect();
        let mut val: u32 = MIN_SYSTEM_TEXT_SCALE_PCT;
        let mut cb: u32 = core::mem::size_of::<u32>() as u32;
        let st = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER_RAW,
                sub_key.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_DWORD,
                core::ptr::null_mut(),
                (&mut val as *mut u32).cast(),
                &mut cb,
            )
        };
        if st == 0 && (MIN_SYSTEM_TEXT_SCALE_PCT..=MAX_SYSTEM_TEXT_SCALE_PCT).contains(&val) {
            return val;
        }
    }
    MIN_SYSTEM_TEXT_SCALE_PCT
}

/// 将用户倍率安全钳制到 [0.85, 1.50]（NaN/Inf 回退 1.0）
#[inline]
pub fn clamp_user_ui_scale(factor: f32) -> f32 {
    if !factor.is_finite() {
        return DEFAULT_USER_UI_SCALE;
    }
    factor.clamp(MIN_USER_UI_SCALE, MAX_USER_UI_SCALE)
}

/// 物理 DPI 倍率（96 DPI = 1.0，范围 1.0..=5.0）
#[inline]
pub fn physical_dpi_scale(dpi: u32) -> f32 {
    if dpi == 0 {
        return MIN_PHYSICAL_DPI_SCALE;
    }
    (dpi as f32 / DEFAULT_DPI as f32).clamp(MIN_PHYSICAL_DPI_SCALE, MAX_PHYSICAL_DPI_SCALE)
}

/// 世界级高分屏 + Windows 缩放 + 系统文本大小自适应策略（与 C++ DpiUtils.h 字节级等价）
#[inline]
pub fn auto_ui_scale_for_monitor_metrics_with_text_scale(
    physical_width: i32,
    physical_height: i32,
    dpi: u32,
    system_text_scale_pct: u32,
) -> f32 {
    let dpi_scale = physical_dpi_scale(dpi);
    let long_edge = physical_width.max(physical_height);
    let short_edge = physical_width.min(physical_height);
    let logical_long = long_edge as f32 / dpi_scale;
    let logical_short = short_edge as f32 / dpi_scale;

    let display_scale =
        if logical_long >= AUTO_LOGICAL_4K_RAW_LONG_DIP
            && logical_short >= AUTO_LOGICAL_4K_RAW_SHORT_DIP
        {
            AUTO_LOGICAL_4K_RAW_SCALE
        } else if logical_long >= AUTO_LOGICAL_HIGH_LONG_DIP
            && logical_short >= AUTO_LOGICAL_HIGH_SHORT_DIP
        {
            AUTO_LOGICAL_HIGH_SCALE
        } else if logical_long >= AUTO_LOGICAL_MID_LONG_DIP
            && logical_short >= AUTO_LOGICAL_MID_SHORT_DIP
        {
            AUTO_LOGICAL_MID_SCALE
        } else if long_edge >= AUTO_HIDPI_MIN_LONG_EDGE_PX
            && short_edge >= AUTO_HIDPI_MIN_SHORT_EDGE_PX
            && dpi_scale >= AUTO_HIDPI_MIN_DPI_SCALE
            && dpi_scale < AUTO_HIDPI_MAX_DPI_SCALE
        {
            AUTO_HIDPI_LAPTOP_SCALE
        } else {
            DEFAULT_USER_UI_SCALE
        };

    let safe_text_pct =
        system_text_scale_pct.clamp(MIN_SYSTEM_TEXT_SCALE_PCT, MAX_SYSTEM_TEXT_SCALE_PCT);
    let text_boost =
        (safe_text_pct as f32 / 100.0).clamp(DEFAULT_USER_UI_SCALE, MAX_AUTO_TEXT_SCALE_BOOST);
    clamp_user_ui_scale(display_scale.max(text_boost))
}

#[inline]
pub fn auto_ui_scale_for_monitor_metrics(
    physical_width: i32,
    physical_height: i32,
    dpi: u32,
) -> f32 {
    auto_ui_scale_for_monitor_metrics_with_text_scale(
        physical_width,
        physical_height,
        dpi,
        MIN_SYSTEM_TEXT_SCALE_PCT,
    )
}

/// 解析 `/general/uiScale` 配置串（支持 `"auto"` / `"system"` / `"default"` / 空串 / `"85"`..`"150"` / `"115%"` / `"1.15"`）。
/// 返回 `Ok(None)` 表示 `auto`，`Ok(Some(factor))` 表示固定倍率，`Err(())` 表示非法值。
pub fn parse_ui_scale_preference(raw: &str) -> Result<Option<f32>, ()> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "system" | "default") {
        return Ok(None);
    }
    let parsed: f64 = lower.parse().map_err(|_| ())?;
    if !parsed.is_finite() || parsed <= 0.0 {
        return Err(());
    }
    let ratio = if parsed > 3.0 { parsed / 100.0 } else { parsed };
    if ratio < (MIN_USER_UI_SCALE as f64) - 0.001 || ratio > (MAX_USER_UI_SCALE as f64) + 0.001 {
        return Err(());
    }
    Ok(Some(clamp_user_ui_scale(ratio as f32)))
}

/// 归一化 `/general/uiScale` 配置串：有效固定值输出 `"85"`..`"150"`，其余（含非法串）安全回退 `"auto"`。
pub fn normalize_ui_scale_setting(raw: &str) -> String {
    match parse_ui_scale_preference(raw) {
        Ok(Some(factor)) => {
            let pct = ((factor * 100.0).round() as i32).clamp(85, 150);
            pct.to_string()
        }
        _ => "auto".to_string(),
    }
}

#[inline]
pub fn resolve_user_ui_scale_for_metrics_with_text_scale(
    pref: &str,
    physical_width: i32,
    physical_height: i32,
    dpi: u32,
    system_text_scale_pct: u32,
) -> f32 {
    match parse_ui_scale_preference(pref) {
        Ok(Some(fixed)) => fixed,
        _ => auto_ui_scale_for_monitor_metrics_with_text_scale(
            physical_width,
            physical_height,
            dpi,
            system_text_scale_pct,
        ),
    }
}

/// 按配置串与显示器物理分辨率/DPI 计算用户 UI 倍率（0.85..=1.50）。
#[inline]
pub fn resolve_user_ui_scale_for_metrics(
    pref: &str,
    physical_width: i32,
    physical_height: i32,
    dpi: u32,
) -> f32 {
    resolve_user_ui_scale_for_metrics_with_text_scale(
        pref,
        physical_width,
        physical_height,
        dpi,
        MIN_SYSTEM_TEXT_SCALE_PCT,
    )
}

/// 计算指定显示器上的用户 UI 倍率（0.85..=1.50，auto 模式下自动感知 Windows 系统文本大小）。
#[inline]
pub fn user_ui_scale_for_monitor(pref: &str, mon: &MonitorInfo) -> f32 {
    resolve_user_ui_scale_for_metrics_with_text_scale(
        pref,
        mon.physical_rect.width().max(1),
        mon.physical_rect.height().max(1),
        mon.dpi.max(DEFAULT_DPI),
        query_system_text_scale_percent(),
    )
}

/// 计算指定显示器上的有效视觉 UI 缩放（= 物理 DPI * 用户 UI 倍率，范围 0.85..=6.0）。
#[inline]
pub fn effective_ui_scale_for_monitor(pref: &str, mon: &MonitorInfo) -> f32 {
    let phys = physical_dpi_scale(mon.dpi.max(DEFAULT_DPI));
    let user = user_ui_scale_for_monitor(pref, mon);
    (phys * user).clamp(MIN_USER_UI_SCALE, MAX_EFFECTIVE_UI_SCALE)
}

/// 当运行时配置文件（如 `window_kit_runtime.json`）未内联 `uiScale` 时，
/// 从同目录主配置文件 `config.json` 读取 `/general/uiScale` 并归一化。
pub fn load_ui_scale_from_sibling_main_config(runtime_cfg_path: &Path) -> Option<String> {
    let parent = runtime_cfg_path.parent()?;
    let main_cfg_path = parent.join("config.json");
    if main_cfg_path == runtime_cfg_path {
        return None;
    }
    let raw = fs::read_to_string(&main_cfg_path).ok()?;
    let root = parse_json(&raw).ok()?;
    let val = root
        .get("general")
        .and_then(|g| g.get("uiScale"))
        .or_else(|| root.get("uiScale"))?;
    if let Some(s) = val.as_str() {
        return Some(normalize_ui_scale_setting(s));
    }
    if let Some(n) = val.as_f64() {
        return Some(normalize_ui_scale_setting(&n.to_string()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::geometry::RectI;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_monitor(w: i32, h: i32, dpi: u32) -> MonitorInfo {
        MonitorInfo {
            hmonitor: 0,
            id: "MON-TEST".to_string(),
            device_name: "\\\\.\\DISPLAY1".to_string(),
            friendly_name: "Test Monitor".to_string(),
            physical_rect: RectI::from_xywh(0, 0, w, h),
            work_rect: RectI::from_xywh(0, 0, w, h - 48),
            dpi,
            scale_percent: ((dpi as f32 / 96.0) * 100.0).round() as u32,
            is_primary: true,
        }
    }

    #[test]
    fn auto_ui_scale_matches_ssot_matrix() {
        // 1080p 常规屏：全部保持 1.00x
        assert!((auto_ui_scale_for_monitor_metrics(1920, 1080, 96) - 1.0).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(1920, 1080, 120) - 1.0).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(1920, 1080, 144) - 1.0).abs() < 1e-6);

        // 2.5K / 3K / 4K 逻辑视口 + 高 PPI 自适应矩阵
        assert!((auto_ui_scale_for_monitor_metrics(2560, 1440, 96) - 1.12).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(2560, 1440, 120) - 1.08).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(2560, 1600, 144) - 1.08).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(3840, 2160, 96) - 1.18).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(3840, 2160, 144) - 1.12).abs() < 1e-6);
        // 4K@200% 逻辑视口 1920x1080，严防 224% 过度放大
        assert!((auto_ui_scale_for_monitor_metrics(3840, 2160, 192) - 1.00).abs() < 1e-6);

        // 竖屏 2.5K 同样按长短边识别
        assert!((auto_ui_scale_for_monitor_metrics(1440, 2560, 144) - 1.08).abs() < 1e-6);
        assert!((auto_ui_scale_for_monitor_metrics(1440, 2560, 120) - 1.08).abs() < 1e-6);

        // Windows 辅助功能文本大小温和融合并封顶 1.30x
        assert!(
            (auto_ui_scale_for_monitor_metrics_with_text_scale(1920, 1080, 96, 125) - 1.25).abs()
                < 1e-6
        );
        assert!(
            (auto_ui_scale_for_monitor_metrics_with_text_scale(1920, 1080, 96, 200) - 1.30).abs()
                < 1e-6
        );
    }

    #[test]
    fn parse_and_normalize_ui_scale_preferences() {
        assert_eq!(parse_ui_scale_preference(""), Ok(None));
        assert_eq!(parse_ui_scale_preference(" auto "), Ok(None));
        assert_eq!(parse_ui_scale_preference("SYSTEM"), Ok(None));
        assert_eq!(parse_ui_scale_preference("default"), Ok(None));
        assert_eq!(normalize_ui_scale_setting("auto"), "auto");

        assert!((parse_ui_scale_preference("85").unwrap().unwrap() - 0.85).abs() < 1e-5);
        assert!((parse_ui_scale_preference("125%").unwrap().unwrap() - 1.25).abs() < 1e-5);
        assert!((parse_ui_scale_preference("1.35").unwrap().unwrap() - 1.35).abs() < 1e-5);
        assert!((parse_ui_scale_preference("150").unwrap().unwrap() - 1.50).abs() < 1e-5);
        assert_eq!(normalize_ui_scale_setting("115%"), "115");
        assert_eq!(normalize_ui_scale_setting("1.25"), "125");

        // 越界与非法串必须拒绝并在归一化时回退 auto
        assert!(parse_ui_scale_preference("80").is_err());
        assert!(parse_ui_scale_preference("160").is_err());
        assert!(parse_ui_scale_preference("-100").is_err());
        assert!(parse_ui_scale_preference("invalid").is_err());
        assert_eq!(normalize_ui_scale_setting("200"), "auto");
        assert_eq!(normalize_ui_scale_setting("garbage"), "auto");
    }

    #[test]
    fn effective_ui_scale_combines_physical_dpi_and_user_multiplier() {
        let mon_4k_150 = make_monitor(3840, 2160, 144);
        assert!((user_ui_scale_for_monitor("auto", &mon_4k_150) - 1.12).abs() < 1e-5);
        assert!((effective_ui_scale_for_monitor("auto", &mon_4k_150) - 1.68).abs() < 1e-5);

        // 显式设定严格覆盖 auto 策略
        assert!((user_ui_scale_for_monitor("130", &mon_4k_150) - 1.30).abs() < 1e-5);
        assert!((effective_ui_scale_for_monitor("130", &mon_4k_150) - 1.95).abs() < 1e-5);

        // 1080p@100% 显式 85% 缩小必须允许低于 1.0
        let mon_1080_100 = make_monitor(1920, 1080, 96);
        assert!((effective_ui_scale_for_monitor("85", &mon_1080_100) - 0.85).abs() < 1e-5);
    }

    #[test]
    fn loads_ui_scale_from_sibling_main_config_json() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_wk_uiscale_test_{nonce}"));
        fs::create_dir_all(&dir).unwrap();
        let main_cfg = dir.join("config.json");
        let runtime_cfg = dir.join("window_kit_runtime.json");
        fs::write(&main_cfg, r#"{"general":{"uiScale":"125"}}"#).unwrap();
        fs::write(&runtime_cfg, r#"{"enabled":true}"#).unwrap();

        assert_eq!(
            load_ui_scale_from_sibling_main_config(&runtime_cfg).as_deref(),
            Some("125")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
