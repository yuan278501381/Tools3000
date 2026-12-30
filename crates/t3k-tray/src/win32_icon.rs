//! Win32 系统托盘 `Shell_NotifyIconW` 管理封装与 `TaskbarCreated` Explorer 重启自动重建。
//!
//! 遵循依赖倒置原则（DIP）：通过 `TrayShellBackend` 抽象 Win32 托盘系统调用，
//! 既在 Windows 运行期零损耗直连 `Shell_NotifyIconW` / `RegisterWindowMessageW("TaskbarCreated")`，
//! 又能用纯内存桩实现 100% 确定性测试 Explorer 重启自动重建、失败自愈与 Tooltip 更新。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};

use crate::click_policy::{
    QuickFeatureDispatchPlan, TrayClickDispatcher, TrayClickOutcome, TrayLeftClickAction,
    TrayLeftClickFeature,
};
use crate::constants::{
    DEFAULT_NOTIFICATION_TIMEOUT_MS, DEFAULT_TRAY_ICON_THEME, IDI_APP_ICON, IDI_TRAY_COLOR_ICON,
    IDI_TRAY_DARK_ICON, IDI_TRAY_LIGHT_ICON, SYNTHETIC_DBLCLICK_MAX_SYS_MS,
    SYNTHETIC_DBLCLICK_MIN_SYS_MS, TASKBAR_CREATED_MESSAGE_NAME, TRAY_ICON_UID, WM_TRAYICON,
};
use crate::placement::{ScreenPoint, ScreenRect};

/// 纯函数：依据 `/general/trayIconTheme` 偏好与任务栏深浅解析目标图标资源 ID (`101..104`)。
///
/// 1:1 对齐 `main:src/tray/TrayIcon.cpp:45-62`：
/// - `"light"` -> `103` (`tray_dark.ico` 曜石黑，高反差适配浅色任务栏)
/// - `"dark"` -> `102` (`tray.ico` 微晶白，高反差适配深色任务栏)
/// - `"color"` -> `104` (`tray_color.ico` 原彩)
/// - `"system"` / 其他 -> 任务栏深色返回 `102`，浅色返回 `103`
#[inline]
pub fn resolve_tray_icon_resource_id(theme_pref: &str, system_taskbar_dark: bool) -> u16 {
    match theme_pref.trim().to_ascii_lowercase().as_str() {
        "light" => IDI_TRAY_DARK_ICON,
        "dark" => IDI_TRAY_LIGHT_ICON,
        "color" => IDI_TRAY_COLOR_ICON,
        _ => {
            if system_taskbar_dark {
                IDI_TRAY_LIGHT_ICON
            } else {
                IDI_TRAY_DARK_ICON
            }
        }
    }
}

/// 16 语种托盘 Tooltip 模板解析（零原生 Emoji，支持 `[BETA]` 后缀）。
pub fn format_localized_tray_tooltip(
    language_tag: &str,
    gesture_paused: bool,
    update_available: bool,
    update_ready_to_install: bool,
    latest_version: &str,
    is_beta: bool,
) -> String {
    let lang_low = language_tag.trim().to_ascii_lowercase();
    let base_name = if is_beta { "Tools3000 [BETA]" } else { "Tools3000" };
    let is_zh_tw = lang_low.starts_with("zh-tw")
        || lang_low.starts_with("zh-hk")
        || lang_low.starts_with("zh-hant");
    let is_zh = !is_zh_tw && (lang_low.is_empty() || lang_low == "auto" || lang_low.starts_with("zh"));
    let is_ja = lang_low.starts_with("ja");
    let is_ko = lang_low.starts_with("ko");
    let is_de = lang_low.starts_with("de");
    let is_fr = lang_low.starts_with("fr");
    let is_es = lang_low.starts_with("es");
    let is_pt = lang_low.starts_with("pt");
    let is_ru = lang_low.starts_with("ru");
    let is_it = lang_low.starts_with("it");
    let is_nl = lang_low.starts_with("nl");
    let is_pl = lang_low.starts_with("pl");
    let is_tr = lang_low.starts_with("tr");
    let is_vi = lang_low.starts_with("vi");
    let is_ar = lang_low.starts_with("ar");

    if update_available {
        let ver = latest_version.trim();
        if update_ready_to_install {
            if is_zh {
                return if ver.is_empty() {
                    format!("{base_name} - 新版本已下载就绪，点击安装")
                } else {
                    format!("{base_name} - 新版本 {ver} 已就绪，点击安装")
                };
            }
            if is_zh_tw {
                return if ver.is_empty() {
                    format!("{base_name} - 新版本已下載就緒，點擊安裝")
                } else {
                    format!("{base_name} - 新版本 {ver} 已就緒，點擊安裝")
                };
            }
            if is_ja {
                return if ver.is_empty() {
                    format!("{base_name} - アップデート準備完了")
                } else {
                    format!("{base_name} - {ver} インストール準備完了")
                };
            }
            if is_ko {
                return if ver.is_empty() {
                    format!("{base_name} - 업데이트 설치 준비 완료")
                } else {
                    format!("{base_name} - {ver} 설치 준비 완료")
                };
            }
            return if ver.is_empty() {
                format!("{base_name} - Update ready to install")
            } else {
                format!("{base_name} - Update {ver} ready to install")
            };
        }
        if is_zh {
            return if ver.is_empty() {
                format!("{base_name} - 发现新版本可更新")
            } else {
                format!("{base_name} - 发现新版本 {ver}，右键查看更新")
            };
        }
        if is_zh_tw {
            return if ver.is_empty() {
                format!("{base_name} - 發現新版本可更新")
            } else {
                format!("{base_name} - 發現新版本 {ver}，右鍵查看更新")
            };
        }
        if is_ja {
            return if ver.is_empty() {
                format!("{base_name} - 新しいバージョンがあります")
            } else {
                format!("{base_name} - 新バージョン {ver} が利用可能")
            };
        }
        if is_ko {
            return if ver.is_empty() {
                format!("{base_name} - 새 버전 사용 가능")
            } else {
                format!("{base_name} - 새 버전 {ver} 사용 가능")
            };
        }
        return if ver.is_empty() {
            format!("{base_name} - New update available")
        } else {
            format!("{base_name} - Update {ver} available")
        };
    }

    if gesture_paused {
        let suffix = if is_zh {
            "手势已暂停"
        } else if is_zh_tw {
            "手勢已暫停"
        } else if is_ja {
            "ジェスチャー一時停止中"
        } else if is_ko {
            "제스처 일시 중지됨"
        } else if is_de {
            "Gesten pausiert"
        } else if is_fr {
            "Gestes en pause"
        } else if is_es {
            "Gestos en pausa"
        } else if is_pt {
            "Gestos pausados"
        } else if is_ru {
            "Жесты приостановлены"
        } else if is_it {
            "Gesti in pausa"
        } else if is_nl {
            "Gebaren gepauzeerd"
        } else if is_pl {
            "Gesty wstrzymane"
        } else if is_tr {
            "Hareketler duraklatıldı"
        } else if is_vi {
            "Đã tạm dừng cử chỉ"
        } else if is_ar {
            "الإيماءات متوقفة مؤقتاً"
        } else {
            "Gestures Paused"
        };
        return format!("{base_name} - {suffix}");
    }

    let desc = if is_zh || is_zh_tw {
        "桌面效率工具"
    } else if is_ja {
        "デスクトップ効率化ツール"
    } else if is_ko {
        "데스크톱 생산성 도구"
    } else if is_de {
        "Desktop-Produktivitätstool"
    } else if is_fr {
        "Outil de productivité"
    } else if is_es {
        "Herramienta de productividad"
    } else if is_pt {
        "Ferramenta de produtividade"
    } else if is_ru {
        "Инструмент продуктивности"
    } else if is_it {
        "Strumento di produttività"
    } else if is_nl {
        "Bureaublad-productiviteitstool"
    } else if is_pl {
        "Narzędzie produktywności"
    } else if is_tr {
        "Masaüstü verimlilik aracı"
    } else if is_vi {
        "Công cụ năng suất"
    } else if is_ar {
        "أداة إنتاجية سطح المكتب"
    } else {
        "Desktop Productivity Suite"
    };
    format!("{base_name} - {desc}")
}

/// 查询系统双击时间间隔（毫秒，钳制至 `[250, 800]`，非 Windows 返回 `500`）。
pub fn query_system_double_click_time_ms() -> u32 {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetDoubleClickTime() -> u32;
        }
        let raw = unsafe { GetDoubleClickTime() };
        if raw == 0 {
            500
        } else {
            raw.clamp(SYNTHETIC_DBLCLICK_MIN_SYS_MS, SYNTHETIC_DBLCLICK_MAX_SYS_MS)
        }
    }
    #[cfg(not(windows))]
    {
        500
    }
}

/// 查询 Windows 当前任务栏是否处于深色主题（读取 `HKCU\...\Personalize\SystemUsesLightTheme`）。
#[cfg(windows)]
pub fn is_system_taskbar_dark_win32() -> bool {
    use core::ffi::c_void;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            val_name: *const u16,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            cb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    const HKEY_CURRENT_USER: isize = -2147483647isize; // 0x80000001
    const KEY_READ: u32 = 0x20019;
    let subkey: Vec<u16> =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
            .encode_utf16()
            .collect();
    let val_name: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey == 0 {
        return true;
    }
    let mut light_val: u32 = 0;
    let mut cb: u32 = std::mem::size_of::<u32>() as u32;
    let mut ty: u32 = 0;
    let qrc = unsafe {
        RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            (&mut light_val as *mut u32).cast::<u8>(),
            &mut cb,
        )
    };
    let _ = unsafe { RegCloseKey(hkey) };
    let _ = core::mem::size_of::<*mut c_void>();
    if qrc != 0 {
        true
    } else {
        light_val == 0
    }
}

/// 依据 `Shell_TrayWnd` DPI 计算目标托盘小图标物理尺寸 `(cx, cy)`。
#[cfg(windows)]
fn resolve_tray_small_icon_size_win32(hwnd: usize) -> (i32, i32) {
    use core::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(cls: *const u16, title: *const u16) -> *mut c_void;
        fn IsWindow(hwnd: *mut c_void) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
        fn GetDpiForWindow(hwnd: *mut c_void) -> u32; // dpi-ssot: taskbar Shell_TrayWnd icon metrics
        fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    }
    const SM_CXSMICON_IDX: i32 = 49;
    const SM_CYSMICON_IDX: i32 = 50;

    unsafe {
        let mut cx = GetSystemMetrics(SM_CXSMICON_IDX);
        let mut cy = GetSystemMetrics(SM_CYSMICON_IDX);
        let tray_cls: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        let mut target = FindWindowW(tray_cls.as_ptr(), std::ptr::null());
        if target.is_null() || IsWindow(target) == 0 {
            target = hwnd as *mut c_void;
        }
        if !target.is_null() && IsWindow(target) != 0 {
            let mut dpi = GetDpiForWindow(target); // dpi-ssot: taskbar Shell_TrayWnd icon metrics
            if dpi == 0 && hwnd != 0 && target != hwnd as *mut c_void {
                dpi = GetDpiForWindow(hwnd as *mut c_void); // dpi-ssot: fallback tray host hwnd dpi
            }
            if dpi > 0 {
                let dcx = GetSystemMetricsForDpi(SM_CXSMICON_IDX, dpi);
                let dcy = GetSystemMetricsForDpi(SM_CYSMICON_IDX, dpi);
                if dcx > 0 && dcy > 0 {
                    cx = dcx;
                    cy = dcy;
                }
            }
        }
        (cx.max(16), cy.max(16))
    }
}

/// 按 `/general/trayIconTheme` 与 `Shell_TrayWnd` DPI 加载 `101..104` 共享托盘图标（安全回退至 `101`/`1`/`IDI_APPLICATION`）。
#[cfg(windows)]
pub fn load_theme_tray_icon_win32(theme_pref: &str, hwnd: usize) -> usize {
    use core::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            img_type: u32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> *mut c_void;
        fn LoadIconW(hinst: *mut c_void, name: *const u16) -> *mut c_void;
    }
    const IMAGE_ICON_TYPE: u32 = 1;
    const LR_DEFAULTCOLOR_SHARED: u32 = 0x0000_8000;
    const IDI_APPLICATION_ID: usize = 32512;

    let is_dark = is_system_taskbar_dark_win32();
    let preferred_id = resolve_tray_icon_resource_id(theme_pref, is_dark);
    let (cx, cy) = resolve_tray_small_icon_size_win32(hwnd);

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let candidates: [u16; 4] = match preferred_id {
            IDI_TRAY_COLOR_ICON => [IDI_TRAY_COLOR_ICON, IDI_APP_ICON, IDI_TRAY_LIGHT_ICON, 1],
            IDI_TRAY_DARK_ICON => [IDI_TRAY_DARK_ICON, IDI_TRAY_LIGHT_ICON, IDI_APP_ICON, 1],
            IDI_TRAY_LIGHT_ICON => [IDI_TRAY_LIGHT_ICON, IDI_APP_ICON, 1, IDI_TRAY_DARK_ICON],
            _ => [IDI_APP_ICON, IDI_TRAY_LIGHT_ICON, 1, IDI_TRAY_DARK_ICON],
        };
        if !hinst.is_null() {
            for res_id in candidates {
                #[allow(clippy::manual_dangling_ptr)]
                let ptr = (res_id as usize) as *const u16;
                let h = LoadImageW(hinst, ptr, IMAGE_ICON_TYPE, cx, cy, LR_DEFAULTCOLOR_SHARED);
                if !h.is_null() {
                    return h as usize;
                }
                let h2 = LoadIconW(hinst, ptr);
                if !h2.is_null() {
                    return h2 as usize;
                }
            }
        }
        #[allow(clippy::manual_dangling_ptr)]
        let app_ptr = IDI_APPLICATION_ID as *const u16;
        LoadIconW(std::ptr::null_mut(), app_ptr) as usize
    }
}

/// 在基础托盘图标右上角合成亚像素抗锯齿更新角标（发现更新：朱砂红 `#EF4444`；就绪待装：翡翠绿 `#10B981` + 高光核心）。
/// 返回的 `HICON` 由调用方持有并负责 `destroy_owned_icon_win32` 销毁。
#[cfg(windows)]
pub fn create_badged_tray_icon_win32(
    base_icon: usize,
    ready_to_install: bool,
    hwnd: usize,
) -> Option<usize> {
    use core::ffi::c_void;

    if base_icon == 0 {
        return None;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BitmapInfoHeaderRaw {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }
    #[repr(C)]
    struct BitmapInfoRaw {
        bmi_header: BitmapInfoHeaderRaw,
        bmi_colors: [u32; 1],
    }
    #[repr(C)]
    struct IconInfoRaw {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: *mut c_void,
        hbm_color: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn DrawIconEx(
            hdc: *mut c_void,
            x_left: i32,
            y_top: i32,
            hicon: *mut c_void,
            cx_width: i32,
            cy_width: i32,
            step_if_ani: u32,
            hbr_flicker_free: *mut c_void,
            di_flags: u32,
        ) -> i32;
        fn CreateIconIndirect(piconinfo: *const IconInfoRaw) -> *mut c_void;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn CreateDIBSection(
            hdc: *mut c_void,
            pbmi: *const BitmapInfoRaw,
            usage: u32,
            ppv_bits: *mut *mut c_void,
            h_section: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn CreateBitmap(
            n_width: i32,
            n_height: i32,
            n_planes: u32,
            n_bit_count: u32,
            lp_bits: *const c_void,
        ) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
        fn DeleteObject(ho: *mut c_void) -> i32;
    }

    const DI_NORMAL_FLAG: u32 = 0x0003;
    const BI_RGB_COMP: u32 = 0;
    const DIB_RGB_COLORS_USAGE: u32 = 0;

    let (cx, cy) = resolve_tray_small_icon_size_win32(hwnd);
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BitmapInfoRaw {
            bmi_header: BitmapInfoHeaderRaw {
                bi_size: std::mem::size_of::<BitmapInfoHeaderRaw>() as u32,
                bi_width: cx,
                bi_height: -cy, // top-down DIB
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: BI_RGB_COMP,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(
            screen_dc,
            &bmi,
            DIB_RGB_COLORS_USAGE,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        let mask_bmp = CreateBitmap(cx, cy, 1, 1, std::ptr::null());
        if mem_dc.is_null() || color_bmp.is_null() || mask_bmp.is_null() || bits.is_null() {
            if !color_bmp.is_null() {
                let _ = DeleteObject(color_bmp);
            }
            if !mask_bmp.is_null() {
                let _ = DeleteObject(mask_bmp);
            }
            if !mem_dc.is_null() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = ReleaseDC(std::ptr::null_mut(), screen_dc);
            return None;
        }

        let byte_len = (cx as usize).saturating_mul(cy as usize).saturating_mul(4);
        std::ptr::write_bytes(bits as *mut u8, 0, byte_len);
        let old_bmp = SelectObject(mem_dc, color_bmp);
        let _ = DrawIconEx(
            mem_dc,
            0,
            0,
            base_icon as *mut c_void,
            cx,
            cy,
            0,
            std::ptr::null_mut(),
            DI_NORMAL_FLAG,
        );
        let _ = SelectObject(mem_dc, old_bmp);

        let px = std::slice::from_raw_parts_mut(bits as *mut u8, byte_len);
        let radius_outer = (3.2f32).max((cx as f32) * 0.24);
        let radius_inner = (2.1f32).max(radius_outer - (1.0f32).max((cx as f32) * 0.06));
        let radius_core = radius_inner * 0.56;
        let center_x = (cx as f32) - radius_outer - 0.5;
        let center_y = radius_outer + 0.5;
        let (dot_r, dot_g, dot_b): (u8, u8, u8) = if ready_to_install {
            (16, 185, 129)
        } else {
            (239, 68, 68)
        };

        let blend_over = |dst: &mut [u8], sr: u8, sg: u8, sb: u8, alpha: f32| {
            let a = alpha.clamp(0.0, 1.0);
            if a <= 0.001 {
                return;
            }
            let da = f32::from(dst[3]) / 255.0;
            let out_a = a + da * (1.0 - a);
            if out_a <= 0.001 {
                return;
            }
            let dr = f32::from(dst[2]);
            let dg = f32::from(dst[1]);
            let db = f32::from(dst[0]);
            dst[2] = ((f32::from(sr) * a + dr * da * (1.0 - a)) / out_a).clamp(0.0, 255.0) as u8;
            dst[1] = ((f32::from(sg) * a + dg * da * (1.0 - a)) / out_a).clamp(0.0, 255.0) as u8;
            dst[0] = ((f32::from(sb) * a + db * da * (1.0 - a)) / out_a).clamp(0.0, 255.0) as u8;
            dst[3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
        };

        for y in 0..cy {
            for x in 0..cx {
                let dx = (x as f32 + 0.5) - center_x;
                let dy = (y as f32 + 0.5) - center_y;
                let dist = dx.hypot(dy);
                if dist > radius_outer + 0.8 {
                    continue;
                }
                let off = ((y as usize) * (cx as usize) + (x as usize)) * 4;
                let cell = &mut px[off..off + 4];
                let ring_alpha = (radius_outer + 0.5 - dist).clamp(0.0, 1.0);
                blend_over(cell, 255, 255, 255, ring_alpha * 0.96);
                if dist <= radius_inner + 0.6 {
                    let dot_alpha = (radius_inner + 0.5 - dist).clamp(0.0, 1.0);
                    blend_over(cell, dot_r, dot_g, dot_b, dot_alpha);
                    if ready_to_install && dist <= radius_core + 0.5 {
                        let core_alpha = (radius_core + 0.4 - dist).clamp(0.0, 1.0) * 0.55;
                        blend_over(cell, 110, 231, 183, core_alpha);
                    }
                }
            }
        }

        let ii = IconInfoRaw {
            f_icon: 1,
            x_hotspot: 0,
            y_hotspot: 0,
            hbm_mask: mask_bmp,
            hbm_color: color_bmp,
        };
        let result_icon = CreateIconIndirect(&ii);
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(std::ptr::null_mut(), screen_dc);
        if result_icon.is_null() {
            None
        } else {
            Some(result_icon as usize)
        }
    }
}

#[cfg(windows)]
fn destroy_owned_icon_win32(raw_icon: usize) {
    if raw_icon != 0 {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn DestroyIcon(hicon: *mut core::ffi::c_void) -> i32;
        }
        unsafe {
            let _ = DestroyIcon(raw_icon as *mut core::ffi::c_void);
        }
    }
}

/// 托盘模块持久化配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraySettings {
    pub left_click_action: TrayLeftClickAction,
    pub left_click_feature: TrayLeftClickFeature,
    pub icon_theme: String,
    pub tooltip_clear_delay_ms: u32,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            left_click_action: TrayLeftClickAction::DoubleClick,
            left_click_feature: TrayLeftClickFeature::Screenshot,
            icon_theme: DEFAULT_TRAY_ICON_THEME.to_string(),
            tooltip_clear_delay_ms: crate::constants::TRAY_TOOLTIP_CLEAR_DELAY_MS,
        }
    }
}

/// 气泡通知图标类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayNotificationIcon {
    None,
    #[default]
    Info,
    Warning,
    Error,
}

/// 托盘后端注册载荷（平台无关 DTO）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayIconSpec {
    pub hwnd: usize,
    pub uid: u32,
    pub callback_message: u32,
    pub icon_handle: usize,
    pub tooltip: String,
}

/// 系统托盘 OS 后端抽象（依赖倒置接口，解耦业务逻辑与 `Shell_NotifyIconW`）。
pub trait TrayShellBackend: Send + Sync {
    /// 注册并获取 `TaskbarCreated` 系统广播消息 ID。
    fn register_taskbar_created_message(&self) -> u32;

    /// 添加托盘图标并切换至 `NOTIFYICON_VERSION_4`。
    fn add_icon(&self, spec: &TrayIconSpec) -> Result<(), u32>;

    /// 更新现有托盘图标句柄与提示文本。
    fn modify_icon(&self, spec: &TrayIconSpec) -> Result<(), u32>;

    /// 移除托盘图标（幂等）。
    fn delete_icon(&self, hwnd: usize, uid: u32) -> Result<(), u32>;

    /// 显示系统托盘气泡通知。
    fn show_balloon(
        &self,
        hwnd: usize,
        uid: u32,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32>;

    /// 查询系统托盘图标在桌面坐标系下的物理包围矩形。
    fn query_icon_rect(&self, hwnd: usize, uid: u32) -> Option<ScreenRect>;
}

/// 生产环境 Win32 `Shell_NotifyIconW` 后端实现（基于 `windows 0.101.0`）。
#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32TrayShellBackend;

#[cfg(windows)]
impl Win32TrayShellBackend {
    fn write_utf16_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
        dst.fill(0);
        if N == 0 {
            return;
        }
        for (slot, unit) in dst.iter_mut().take(N - 1).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    fn resolve_icon_handle(raw_handle: usize) -> windows::Win32::UI::WindowsAndMessaging::HICON {
        use windows::Win32::UI::WindowsAndMessaging::{HICON, IDI_APPLICATION, LoadIconW};
        if raw_handle != 0 {
            return HICON(raw_handle as *mut core::ffi::c_void);
        }
        // SAFETY: 加载系统内置默认应用程序图标作为安全保底，无需释放。
        unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() }
    }

    fn build_base_nid(spec: &TrayIconSpec) -> windows::Win32::UI::Shell::NOTIFYICONDATAW {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFYICONDATAW};

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(spec.hwnd as *mut core::ffi::c_void),
            uID: spec.uid,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: spec.callback_message,
            hIcon: Self::resolve_icon_handle(spec.icon_handle),
            ..Default::default()
        };
        Self::write_utf16_fixed(&mut nid.szTip, &spec.tooltip);
        nid
    }
}

#[cfg(windows)]
impl TrayShellBackend for Win32TrayShellBackend {
    fn register_taskbar_created_message(&self) -> u32 {
        use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
        use windows::core::PCWSTR;

        let wide: Vec<u16> = TASKBAR_CREATED_MESSAGE_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 字符串。
        unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
    }

    fn add_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
        use windows::Win32::Foundation::GetLastError;
        use windows::Win32::UI::Shell::{
            NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4,
            NOTIFYICONDATAW_0, Shell_NotifyIconW,
        };

        let mut nid = Self::build_base_nid(spec);
        // SAFETY: nid 经过完整零初始化并设置准确 cbSize。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let mut added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            if !added {
                added = Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool();
            }
            if !added {
                return Err(GetLastError().0);
            }
            nid.Anonymous = NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            };
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
        Ok(())
    }

    fn modify_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
        use windows::Win32::Foundation::GetLastError;
        use windows::Win32::UI::Shell::{
            NIF_ICON, NIF_TIP, NIM_ADD, NIM_MODIFY, Shell_NotifyIconW,
        };

        let mut nid = Self::build_base_nid(spec);
        nid.uFlags = NIF_ICON | NIF_TIP;
        // SAFETY: nid 合法有效。
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                return Ok(());
            }
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                return Ok(());
            }
            Err(GetLastError().0)
        }
    }

    fn delete_icon(&self, hwnd: usize, uid: u32) -> Result<(), u32> {
        use windows::Win32::Foundation::{GetLastError, HWND};
        use windows::Win32::UI::Shell::{NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};

        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            ..Default::default()
        };
        // SAFETY: 标准托盘移除调用。
        unsafe {
            if Shell_NotifyIconW(NIM_DELETE, &nid).as_bool() {
                Ok(())
            } else {
                Err(GetLastError().0)
            }
        }
    }

    fn show_balloon(
        &self,
        hwnd: usize,
        uid: u32,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32> {
        use windows::Win32::Foundation::{GetLastError, HWND};
        use windows::Win32::UI::Shell::{
            NIF_INFO, NIIF_ERROR, NIIF_INFO, NIIF_NONE, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW,
            NOTIFYICONDATAW_0, Shell_NotifyIconW,
        };

        let info_flags = match icon {
            TrayNotificationIcon::None => NIIF_NONE,
            TrayNotificationIcon::Info => NIIF_INFO,
            TrayNotificationIcon::Warning => NIIF_WARNING,
            TrayNotificationIcon::Error => NIIF_ERROR,
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            uFlags: NIF_INFO,
            dwInfoFlags: info_flags,
            Anonymous: NOTIFYICONDATAW_0 {
                uTimeout: if timeout_ms == 0 {
                    DEFAULT_NOTIFICATION_TIMEOUT_MS
                } else {
                    timeout_ms
                },
            },
            ..Default::default()
        };
        Self::write_utf16_fixed(&mut nid.szInfoTitle, title);
        Self::write_utf16_fixed(&mut nid.szInfo, message);

        // SAFETY: nid 合法有效。
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                Ok(())
            } else {
                Err(GetLastError().0)
            }
        }
    }

    fn query_icon_rect(&self, hwnd: usize, uid: u32) -> Option<ScreenRect> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};

        let ident = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            ..Default::default()
        };
        // SAFETY: 标准只读托盘矩形查询。
        unsafe {
            let rc = Shell_NotifyIconGetRect(&ident).ok()?;
            let rect = ScreenRect::new(rc.left, rc.top, rc.right, rc.bottom);
            rect.is_valid().then_some(rect)
        }
    }
}

/// 窗口过程处理输出事件（同时覆盖 `TaskbarCreated` 自动重建与 `WM_TRAYICON` 交互事件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayWindowEvent {
    Ignored,
    TaskbarRecreated { success: bool, recreate_count: u64 },
    Click(TrayClickOutcome),
}

struct TrayControllerInner {
    hwnd: usize,
    base_icon_handle: usize,
    owned_badged_icon: usize,
    use_win32_icon_synthesis: bool,
    created: bool,
    taskbar_created_msg: u32,
    recreate_count: u64,
    gesture_paused: bool,
    update_available: bool,
    update_ready_to_install: bool,
    update_latest_version: String,
    language_tag: String,
    is_beta: bool,
    custom_tooltip: Option<String>,
    settings: TraySettings,
    click_dispatcher: TrayClickDispatcher,
}

/// 线程安全系统托盘控制器（管理图标生命周期、`TaskbarCreated` 重建、状态 Tooltip 与 35ms 消散调度）。
pub struct TrayIconController {
    backend: Arc<dyn TrayShellBackend>,
    inner: Mutex<TrayControllerInner>,
}

impl Drop for TrayIconController {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Ok(mut g) = self.inner.lock() {
            let old = std::mem::take(&mut g.owned_badged_icon);
            if old != 0 {
                destroy_owned_icon_win32(old);
            }
        }
    }
}

impl TrayIconController {
    #[cfg(windows)]
    pub fn with_win32_backend() -> Self {
        let mut ctrl = Self::with_backend(Arc::new(Win32TrayShellBackend));
        if let Ok(g) = ctrl.inner.get_mut() {
            g.use_win32_icon_synthesis = true;
        }
        ctrl
    }

    pub fn with_backend(backend: Arc<dyn TrayShellBackend>) -> Self {
        let taskbar_created_msg = backend.register_taskbar_created_message();
        Self {
            backend,
            inner: Mutex::new(TrayControllerInner {
                hwnd: 0,
                base_icon_handle: 0,
                owned_badged_icon: 0,
                use_win32_icon_synthesis: false,
                created: false,
                taskbar_created_msg,
                recreate_count: 0,
                gesture_paused: false,
                update_available: false,
                update_ready_to_install: false,
                update_latest_version: String::new(),
                language_tag: "zh-CN".to_string(),
                is_beta: false,
                custom_tooltip: None,
                settings: TraySettings::default(),
                click_dispatcher: TrayClickDispatcher::new(),
            }),
        }
    }

    pub fn taskbar_created_message_id(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .taskbar_created_msg
    }

    pub fn is_created(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .created
    }

    pub fn has_bound_hwnd(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .hwnd
            != 0
    }

    pub fn recreate_count(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recreate_count
    }

    pub fn settings(&self) -> TraySettings {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .settings
            .clone()
    }

    pub fn update_settings(&self, next: TraySettings) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.settings = next;
    }

    fn resolve_tooltip_locked(g: &TrayControllerInner) -> String {
        if let Some(ref custom) = g.custom_tooltip {
            return custom.clone();
        }
        format_localized_tray_tooltip(
            &g.language_tag,
            g.gesture_paused,
            g.update_available,
            g.update_ready_to_install,
            &g.update_latest_version,
            g.is_beta,
        )
    }

    fn refresh_badged_icon_locked(g: &mut TrayControllerInner) {
        #[cfg(windows)]
        {
            let old = std::mem::take(&mut g.owned_badged_icon);
            if old != 0 {
                destroy_owned_icon_win32(old);
            }
            if g.use_win32_icon_synthesis
                && g.update_available
                && g.base_icon_handle != 0
                && let Some(badged) = create_badged_tray_icon_win32(
                    g.base_icon_handle,
                    g.update_ready_to_install,
                    g.hwnd,
                )
            {
                g.owned_badged_icon = badged;
            }
        }
        #[cfg(not(windows))]
        {
            let _ = g;
        }
    }

    fn effective_icon_handle_locked(g: &TrayControllerInner) -> usize {
        if g.owned_badged_icon != 0 {
            g.owned_badged_icon
        } else {
            g.base_icon_handle
        }
    }

    fn build_spec_locked(g: &TrayControllerInner) -> TrayIconSpec {
        TrayIconSpec {
            hwnd: g.hwnd,
            uid: TRAY_ICON_UID,
            callback_message: WM_TRAYICON,
            icon_handle: Self::effective_icon_handle_locked(g),
            tooltip: Self::resolve_tooltip_locked(g),
        }
    }

    pub fn resolved_tooltip(&self) -> String {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::resolve_tooltip_locked(&g)
    }

    /// 热切托盘图标句柄（例如 `/general/trayIconTheme` 变化或系统任务栏深浅切换后调用）。
    pub fn set_icon_handle(&self, icon_handle: usize) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if icon_handle != 0 {
                g.base_icon_handle = icon_handle;
            }
            Self::refresh_badged_icon_locked(&mut g);
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    /// 按指定 `trayIconTheme` 偏好热重载多主题托盘图标并同步至系统托盘。
    pub fn refresh_theme_icon(&self, theme_pref: &str) {
        let (hwnd, use_win32) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if !theme_pref.trim().is_empty() {
                g.settings.icon_theme = theme_pref.trim().to_string();
            }
            (g.hwnd, g.use_win32_icon_synthesis)
        };
        #[cfg(windows)]
        if use_win32 {
            let new_icon = load_theme_tray_icon_win32(theme_pref, hwnd);
            if new_icon != 0 {
                self.set_icon_handle(new_icon);
            }
        }
        #[cfg(not(windows))]
        let _ = (hwnd, use_win32);
    }

    /// 更新托盘 Tooltip 显示语种并实时刷新系统托盘。
    pub fn set_language_tag(&self, lang: impl Into<String>) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.language_tag = lang.into();
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    /// 标记是否为 Beta 通道（Tooltip 自动追加 `[BETA]` 标识）。
    pub fn set_beta_channel(&self, is_beta: bool) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.is_beta = is_beta;
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    /// 创建并挂载托盘图标。
    pub fn create(&self, hwnd: usize, icon_handle: usize) -> Result<(), u32> {
        let spec = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if hwnd != 0 {
                g.hwnd = hwnd;
            }
            if icon_handle != 0 {
                g.base_icon_handle = icon_handle;
            }
            g.created = false;
            Self::refresh_badged_icon_locked(&mut g);
            Self::build_spec_locked(&g)
        };

        match self.backend.add_icon(&spec) {
            Ok(()) => {
                let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                g.created = true;
                t3k_info!("[Tray] 系统托盘图标创建成功 (uid={})", spec.uid);
                Ok(())
            }
            Err(err) => {
                t3k_warn!("[Tray] 创建系统托盘图标失败，等待重试自愈, err={err}");
                Err(err)
            }
        }
    }

    /// 幂等确保托盘图标已挂载。
    pub fn ensure_created(&self, hwnd: usize) -> Result<(), u32> {
        let (already, cur_hwnd, cur_icon) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (
                g.created,
                if hwnd != 0 { hwnd } else { g.hwnd },
                g.base_icon_handle,
            )
        };
        if already {
            return Ok(());
        }
        self.create(cur_hwnd, cur_icon)
    }

    /// 强制重建托盘图标（用于响应 Explorer 重启 `TaskbarCreated` 广播，含首次创建失败后的自愈重建）。
    pub fn recreate(&self) -> Result<(), u32> {
        let (hwnd, icon, theme_pref, use_win32) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.hwnd == 0 {
                return Err(0);
            }
            g.created = false;
            (
                g.hwnd,
                g.base_icon_handle,
                g.settings.icon_theme.clone(),
                g.use_win32_icon_synthesis,
            )
        };
        #[cfg(windows)]
        let resolved_icon = if use_win32 {
            let loaded = load_theme_tray_icon_win32(&theme_pref, hwnd);
            if loaded != 0 { loaded } else { icon }
        } else {
            icon
        };
        #[cfg(not(windows))]
        let resolved_icon = {
            let _ = (&theme_pref, use_win32);
            icon
        };
        let res = self.create(hwnd, resolved_icon);
        if res.is_ok() {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.recreate_count = g.recreate_count.saturating_add(1);
            t3k_info!(
                "[Tray] Explorer 重启后托盘图标重建成功 (count={})",
                g.recreate_count
            );
        }
        res
    }

    /// 销毁托盘图标并清理状态。
    pub fn destroy(&self) {
        let (hwnd, was_created) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let was = g.created;
            g.created = false;
            #[cfg(windows)]
            {
                let old = std::mem::take(&mut g.owned_badged_icon);
                if old != 0 {
                    destroy_owned_icon_win32(old);
                }
            }
            (g.hwnd, was)
        };
        if was_created || hwnd != 0 {
            let _ = self.backend.delete_icon(hwnd, TRAY_ICON_UID);
            t3k_info!("[Tray] 系统托盘图标已销毁");
        }
    }

    /// OS 关机快车道极速移除托盘图标（零等待）。
    pub fn fast_destroy_for_os_shutdown(&self) {
        let hwnd = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.created = false;
            g.hwnd
        };
        if hwnd != 0 {
            let _ = self.backend.delete_icon(hwnd, TRAY_ICON_UID);
        }
    }

    pub fn set_gesture_paused(&self, paused: bool) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.gesture_paused = paused;
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn is_gesture_paused(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .gesture_paused
    }

    pub fn set_update_badge(
        &self,
        badge_visible: bool,
        ready_to_install: bool,
        latest_version: impl Into<String>,
    ) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.update_available = badge_visible;
            g.update_ready_to_install = badge_visible && ready_to_install;
            g.update_latest_version = latest_version.into();
            Self::refresh_badged_icon_locked(&mut g);
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn set_custom_tooltip(&self, tooltip: Option<String>) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.custom_tooltip = tooltip;
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn show_notification(
        &self,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32> {
        let (created, hwnd) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (g.created, g.hwnd)
        };
        if !created {
            return Err(0);
        }
        self.backend
            .show_balloon(hwnd, TRAY_ICON_UID, title, message, icon, timeout_ms)
    }

    pub fn query_icon_rect(&self) -> Option<ScreenRect> {
        let (created, hwnd) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (g.created, g.hwnd)
        };
        if !created {
            return None;
        }
        self.backend.query_icon_rect(hwnd, TRAY_ICON_UID)
    }

    /// 统一处理顶层宿主窗口接收到的系统托盘与 `TaskbarCreated` 消息。
    ///
    /// 修复 `TaskbarCreated` 重入死锁：仅当尚未绑定任何宿主窗口 (`hwnd == 0`) 时忽略；
    /// 若已绑定宿主窗口但首次 `create()` 因 Explorer 未就绪而失败 (`!is_created()`)，
    /// 收到 `TaskbarCreated` 后必须无条件尝试 `recreate()` 自愈！
    pub fn handle_window_message(
        &self,
        msg: u32,
        wparam: usize,
        lparam: isize,
        now_ms: u64,
        system_double_click_ms: u32,
    ) -> TrayWindowEvent {
        let taskbar_msg = self.taskbar_created_message_id();
        if taskbar_msg != 0 && msg == taskbar_msg {
            if !self.has_bound_hwnd() {
                return TrayWindowEvent::Ignored;
            }
            let ok = self.recreate().is_ok();
            let count = self.recreate_count();
            return TrayWindowEvent::TaskbarRecreated {
                success: ok,
                recreate_count: count,
            };
        }

        if msg != WM_TRAYICON {
            return TrayWindowEvent::Ignored;
        }

        let sub_msg = (lparam as u32) & 0xFFFF;
        let x = (wparam & 0xFFFF) as i16 as i32;
        let y = ((wparam >> 16) & 0xFFFF) as i16 as i32;
        let coords = if x != 0 || y != 0 {
            Some(ScreenPoint::new(x, y))
        } else {
            None
        };

        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let action = g.settings.left_click_action;
        let feature = g.settings.left_click_feature;
        let outcome = g.click_dispatcher.handle_tray_callback(
            sub_msg,
            coords,
            now_ms,
            action,
            feature,
            system_double_click_ms,
        );
        TrayWindowEvent::Click(outcome)
    }

    /// 计算左键快捷功能的派发计划（截图/录屏/OCR 强制携带 `35ms` Tooltip 消散延时）。
    pub fn plan_quick_feature_dispatch(&self, feature: TrayLeftClickFeature) -> QuickFeatureDispatchPlan {
        let mut plan = QuickFeatureDispatchPlan::for_feature(feature);
        if plan.dismiss_tooltip_before_capture {
            let configured_delay = self
                .inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .settings
                .tooltip_clear_delay_ms;
            if configured_delay > 0 {
                plan.delay_ms = configured_delay;
            }
        }
        plan
    }

    /// 按 35ms Tooltip 消散策略异步（或立即）触发托盘左键快捷功能回调。
    pub fn dispatch_quick_feature_async<F>(
        &self,
        feature: TrayLeftClickFeature,
        callback: F,
    ) -> QuickFeatureDispatchPlan
    where
        F: FnOnce(TrayLeftClickFeature) + Send + 'static,
    {
        let plan = self.plan_quick_feature_dispatch(feature);
        if plan.dismiss_tooltip_before_capture && plan.delay_ms > 0 {
            let delay = Duration::from_millis(u64::from(plan.delay_ms));
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                callback(feature);
            });
        } else {
            callback(feature);
        }
        plan
    }
}
