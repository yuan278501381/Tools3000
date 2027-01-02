// ─────────────────────────────────────────────────────────────────────────────
// render/d2d.rs — 轻量 Direct2D 1.1 + DirectWrite 渲染核心
//                 支持两条硬件/软件自适应管线：
//                 1) ID2D1DCRenderTarget + UpdateLayeredWindow（零常驻显存，用于透明边框与分区叠加层）
//                 2) HwndRenderSurface（不透明 ID2D1HwndRenderTarget，100% 兼容 DwmRegisterThumbnail
//                    与 3x ClearType，支持 RenderTier::SoftwareWarp 与 D2DERR_RECREATE_TARGET 自动降级）
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;
use t3k_system::{RenderTier, RuntimeCapabilitiesHub};
use t3k_window_manager::core::constants::{FONT_MONO_FAMILY, FONT_UI_FALLBACK, FONT_UI_FAMILY};
use t3k_window_manager::core::geometry::clamp_finite_f32;
use t3k_window_manager::core::i18n::WindowKitLanguage;
use t3k_window_manager::core::win_utils::to_wide;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES,
    D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Bitmap, ID2D1Bitmap1, ID2D1DCRenderTarget, ID2D1DeviceContext, ID2D1Factory,
    ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_FAR, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{Interface, PCWSTR};

/// 水平文本对齐模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Leading,
    Center,
    Trailing,
}

/// 垂直段落对齐模式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum TextParaAlign {
    Near,
    Center,
    Far,
}

/// 文本字重档位（严格守住 >= 500 清晰度底线）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextWeight {
    Medium,
    SemiBold,
    Bold,
}

/// 96 DPI 清晰度底线判定：等效缩放 <= 1.05 时启用 ClearType（需不透明表面）
pub const CLEARTYPE_MAX_EFFECTIVE_SCALE: f32 = 1.05;
/// 全仓界面最小允许字号（DIP）
pub const MIN_UI_FONT_SIZE_DIP: f32 = 12.0;
/// 线程局部 `IDWriteTextFormat` 有界 LRU 缓存上限（防止热路径每帧重建上百个 DWrite 对象）
pub const MAX_TEXT_FORMAT_CACHE_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TextFormatCacheKey {
    factory_raw: usize,
    family: String,
    locale_tag: String,
    size_bits: u32,
    weight_u32: u32,
    italic: bool,
    align: u8,
    para_align: u8,
    rtl: bool,
    wrap: bool,
    ellipsis: bool,
}

thread_local! {
    static TEXT_FORMAT_LRU_CACHE: RefCell<VecDeque<(TextFormatCacheKey, IDWriteTextFormat)>> =
        const { RefCell::new(VecDeque::new()) };
}

/// 冷路径 / 退出清理线程局部 DirectWrite / 渲染对象缓存（确保 0 COM 残留）。
pub fn clear_render_caches() {
    TEXT_FORMAT_LRU_CACHE.with(|cell| cell.borrow_mut().clear());
}

#[cfg(test)]
pub(crate) fn text_format_cache_len() -> usize {
    TEXT_FORMAT_LRU_CACHE.with(|cell| cell.borrow().len())
}

#[inline]
pub fn should_use_cleartype_for_scale(effective_scale: f32) -> bool {
    effective_scale.is_finite() && effective_scale <= CLEARTYPE_MAX_EFFECTIVE_SCALE
}

#[inline]
pub fn resolve_hwnd_target_type(
    render_tier: RenderTier,
    force_software: bool,
) -> D2D1_RENDER_TARGET_TYPE {
    if force_software || matches!(render_tier, RenderTier::SoftwareWarp) {
        D2D1_RENDER_TARGET_TYPE_SOFTWARE
    } else {
        D2D1_RENDER_TARGET_TYPE_DEFAULT
    }
}

/// 进程级测试驱动保活锚点：首次初始化时创建并永久锚定 1 个 D2D/DWrite 工厂与绑定 1x1 内存 DC 的
/// `ID2D1DCRenderTarget`，使本机显卡驱动模块（如 `IntelControlLib.dll`）引用计数在测试进程生命周期内
/// 绝不归零卸载；使用 `ManuallyDrop` 防止进程退出 `LdrShutdownProcess` 期间反序析构 COM/UMD 引发竞态崩溃。
#[cfg(test)]
struct TestD2dDriverPin {
    _d2d_factory: ID2D1Factory,
    _dwrite_factory: IDWriteFactory,
    _dc_target: Option<ID2D1DCRenderTarget>,
    _mem_dc: windows::Win32::Graphics::Gdi::HDC,
    _dib: windows::Win32::Graphics::Gdi::HBITMAP,
    _old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
}

#[cfg(test)]
unsafe impl Send for TestD2dDriverPin {}
#[cfg(test)]
unsafe impl Sync for TestD2dDriverPin {}

#[cfg(test)]
fn pin_test_d2d_runtime() {
    use std::mem::ManuallyDrop;
    use windows::Win32::Graphics::Gdi::{HBITMAP, HGDIOBJ};

    static PIN: OnceLock<ManuallyDrop<TestD2dDriverPin>> = OnceLock::new();
    let _ = PIN.get_or_init(|| unsafe {
        let options = D2D1_FACTORY_OPTIONS::default();
        let d2d_factory: ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, Some(&options))
                .expect("pin_test_d2d_runtime: D2D1CreateFactory failed");
        let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .expect("pin_test_d2d_runtime: DWriteCreateFactory failed");

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: Default::default(),
        };
        let dc_target = d2d_factory.CreateDCRenderTarget(&props).ok();

        let mem_dc = CreateCompatibleDC(None);
        let mut dib = HBITMAP::default();
        let mut old_obj = HGDIOBJ::default();
        if !mem_dc.is_invalid() {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 1,
                    biHeight: -1,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            if let Ok(bmp) =
                CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                old_obj = SelectObject(mem_dc, bmp.into());
                dib = bmp;
                if let Some(ref dc_rt) = dc_target {
                    let rc = RECT {
                        left: 0,
                        top: 0,
                        right: 1,
                        bottom: 1,
                    };
                    if dc_rt.BindDC(mem_dc, &rc).is_ok()
                        && let Ok(rt) = dc_rt.cast::<ID2D1RenderTarget>()
                    {
                        rt.BeginDraw();
                        rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
                        let _ = rt.EndDraw(None, None);
                    }
                }
            }
        }

        ManuallyDrop::new(TestD2dDriverPin {
            _d2d_factory: d2d_factory,
            _dwrite_factory: dwrite_factory,
            _dc_target: dc_target,
            _mem_dc: mem_dc,
            _dib: dib,
            _old_obj: old_obj,
        })
    });
}

/// 全局共享无状态 D2D / DWrite 工厂（按需创建，冷路径可完整释放归还提交内存）
pub struct SharedGraphics {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    dc_target: RefCell<Option<ID2D1DCRenderTarget>>,
    round_stroke: RefCell<Option<ID2D1StrokeStyle>>,
}

impl SharedGraphics {
    /// 真正需要像素绘制时再惰性创建 SharedGraphics，避免常驻或空转重建 D2D/DWrite
    pub fn ensure(slot: &mut Option<SharedGraphics>) -> Option<&SharedGraphics> {
        if slot.is_none() {
            *slot = Self::new().ok();
        }
        slot.as_ref()
    }

    pub fn new() -> Result<Self, String> {
        #[cfg(test)]
        pin_test_d2d_runtime();
        let gpu = t3k_graphics::SharedGpuContext::global();
        let d2d_factory: ID2D1Factory = match gpu
            .acquire_d2d_factory()
            .ok()
            .and_then(|f1| f1.cast::<ID2D1Factory>().ok())
        {
            Some(shared) => shared,
            None => unsafe {
                let options = D2D1_FACTORY_OPTIONS::default();
                D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, Some(&options))
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?
            },
        };
        let dwrite_factory: IDWriteFactory = match gpu.acquire_dwrite_factory() {
            Ok(shared) => shared,
            Err(_) => unsafe {
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                    .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?
            },
        };
        Ok(Self {
            d2d_factory,
            dwrite_factory,
            dc_target: RefCell::new(None),
            round_stroke: RefCell::new(None),
        })
    }

    pub fn create_dc_target(&self) -> Result<ID2D1DCRenderTarget, String> {
        #[cfg(test)]
        pin_test_d2d_runtime();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: Default::default(),
        };
        unsafe {
            self.d2d_factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))
        }
    }

    /// 复用缓存的 ID2D1DCRenderTarget，消除高频重绘重复创建/销毁 COM/WARP 目标开销；
    /// 随 SharedGraphics 一起在冷路径释放归零。
    pub fn get_or_create_dc_target(&self) -> Result<ID2D1DCRenderTarget, String> {
        if let Some(existing) = self.dc_target.borrow().as_ref() {
            return Ok(existing.clone());
        }
        let created = self.create_dc_target()?;
        *self.dc_target.borrow_mut() = Some(created.clone());
        Ok(created)
    }

    pub fn invalidate_dc_target(&self) {
        *self.dc_target.borrow_mut() = None;
    }

    /// 复用共享设备无关圆头圆拐角 ID2D1StrokeStyle（专供 Lucide 矢量图标与圆润描边）
    pub fn get_or_create_round_stroke_style(&self) -> Option<ID2D1StrokeStyle> {
        if let Some(existing) = self.round_stroke.borrow().as_ref() {
            return Some(existing.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            ..Default::default()
        };
        let created = unsafe { self.d2d_factory.CreateStrokeStyle(&props, None).ok()? };
        *self.round_stroke.borrow_mut() = Some(created.clone());
        Some(created)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_text_format_ex(
        &self,
        family: &str,
        locale_tag: &str,
        size_dip: f32,
        bold: bool,
        semi_bold: bool,
        centered: bool,
        rtl: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let weight = if bold {
            TextWeight::Bold
        } else if semi_bold {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        };
        self.create_text_format_styled_raw(
            family,
            locale_tag,
            size_dip,
            weight,
            if centered {
                TextAlign::Center
            } else {
                TextAlign::Leading
            },
            if centered {
                TextParaAlign::Center
            } else {
                TextParaAlign::Near
            },
            rtl,
            false,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_text_format_styled_raw(
        &self,
        family: &str,
        locale_tag: &str,
        size_dip: f32,
        weight: TextWeight,
        align: TextAlign,
        para_align: TextParaAlign,
        rtl: bool,
        wrap: bool,
        ellipsis: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let dw_weight = match weight {
            TextWeight::Medium => DWRITE_FONT_WEIGHT_MEDIUM.0 as u32,
            TextWeight::SemiBold => DWRITE_FONT_WEIGHT_SEMI_BOLD.0 as u32,
            TextWeight::Bold => DWRITE_FONT_WEIGHT_BOLD.0 as u32,
        };
        let safe_size = if size_dip.is_finite() {
            size_dip.max(MIN_UI_FONT_SIZE_DIP)
        } else {
            MIN_UI_FONT_SIZE_DIP
        };
        self.create_text_format_cached_ex(
            family,
            locale_tag,
            safe_size,
            dw_weight,
            false,
            align,
            para_align,
            rtl,
            wrap,
            ellipsis,
        )
    }

    /// 带线程局部 64 条有界 LRU 缓存的通用 `IDWriteTextFormat` 构造器（支持任意字重与斜体，供 UI 与标注层共享）。
    #[allow(clippy::too_many_arguments)]
    pub fn create_text_format_cached_ex(
        &self,
        family: &str,
        locale_tag: &str,
        size_dip: f32,
        weight_u32: u32,
        italic: bool,
        align: TextAlign,
        para_align: TextParaAlign,
        rtl: bool,
        wrap: bool,
        ellipsis: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let safe_size = if size_dip.is_finite() {
            size_dip.max(8.0)
        } else {
            MIN_UI_FONT_SIZE_DIP
        };
        // 将字号量化到 0.05 DIP 网格避免浮点微抖造成 LRU 假失配
        let quantized_size = (safe_size * 20.0).round() / 20.0;
        let size_bits = if quantized_size == 0.0 {
            0.0f32.to_bits()
        } else {
            quantized_size.to_bits()
        };
        let align_u8 = match align {
            TextAlign::Leading => 0u8,
            TextAlign::Center => 1u8,
            TextAlign::Trailing => 2u8,
        };
        let para_u8 = match para_align {
            TextParaAlign::Near => 0u8,
            TextParaAlign::Center => 1u8,
            TextParaAlign::Far => 2u8,
        };
        let factory_raw = self.dwrite_factory.as_raw() as usize;

        if let Some(hit) = TEXT_FORMAT_LRU_CACHE.with(|cell| {
            let mut lru = cell.borrow_mut();
            let pos = lru.iter().position(|(k, _)| {
                k.factory_raw == factory_raw
                    && k.size_bits == size_bits
                    && k.weight_u32 == weight_u32
                    && k.italic == italic
                    && k.align == align_u8
                    && k.para_align == para_u8
                    && k.rtl == rtl
                    && k.wrap == wrap
                    && k.ellipsis == ellipsis
                    && k.family == family
                    && k.locale_tag == locale_tag
            })?;
            let entry = lru.remove(pos)?;
            let cloned = entry.1.clone();
            lru.push_back(entry);
            Some(cloned)
        }) {
            return Ok(hit);
        }

        let fam = to_wide(family);
        let locale = to_wide(locale_tag);
        let dw_weight = DWRITE_FONT_WEIGHT(weight_u32 as i32);
        let dw_style = if italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        let fmt = unsafe {
            let fmt = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(fam.as_ptr()),
                    None,
                    dw_weight,
                    dw_style,
                    DWRITE_FONT_STRETCH_NORMAL,
                    quantized_size,
                    PCWSTR(locale.as_ptr()),
                )
                .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
            let _ = fmt.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            if rtl {
                let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
            let _ = fmt.SetTextAlignment(match align {
                TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = fmt.SetParagraphAlignment(match para_align {
                TextParaAlign::Near => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                TextParaAlign::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                TextParaAlign::Far => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            });
            if ellipsis && !wrap
                && let Ok(sign) = self.dwrite_factory.CreateEllipsisTrimmingSign(&fmt)
            {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trimming, &sign);
            }
            fmt
        };

        let key = TextFormatCacheKey {
            factory_raw,
            family: family.to_string(),
            locale_tag: locale_tag.to_string(),
            size_bits,
            weight_u32,
            italic,
            align: align_u8,
            para_align: para_u8,
            rtl,
            wrap,
            ellipsis,
        };
        TEXT_FORMAT_LRU_CACHE.with(|cell| {
            let mut lru = cell.borrow_mut();
            while lru.len() >= MAX_TEXT_FORMAT_CACHE_ENTRIES {
                lru.pop_front();
            }
            lru.push_back((key, fmt.clone()));
        });
        Ok(fmt)
    }

    /// 面向纯原生 UI 的富样式文本格式构造器：
    /// 强制 96 DPI 清晰度底线（字号 >= 12.0、字重 >= 500）、自动匹配 16 语种最佳系统字体、
    /// 支持单行省略号裁剪与多行自动折行。
    #[allow(clippy::too_many_arguments)]
    pub fn ui_text_format_styled(
        &self,
        lang: WindowKitLanguage,
        size_dip: f32,
        weight: TextWeight,
        align: TextAlign,
        para_align: TextParaAlign,
        wrap: bool,
        ellipsis: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = self.resolve_ui_font_family_for_lang(lang);
        let locale = lang.dwrite_locale();
        let rtl = lang.is_rtl();
        self.create_text_format_styled_raw(
            fam, locale, size_dip, weight, align, para_align, rtl, wrap, ellipsis,
        )
        .or_else(|_| {
            self.create_text_format_styled_raw(
                "Segoe UI", locale, size_dip, weight, align, para_align, rtl, wrap, ellipsis,
            )
        })
    }

    /// 探测本机可用且匹配当前语言书写系统的最佳界面字体族（按语言独立缓存，不再全局写死中文）
    pub fn resolve_ui_font_family_for_lang(&self, lang: WindowKitLanguage) -> &'static str {
        static CACHED: [OnceLock<&'static str>; 16] = [const { OnceLock::new() }; 16];
        let slot = lang as usize;
        CACHED[slot].get_or_init(|| {
            let preferred = lang.preferred_font_family();
            let candidates = [preferred, FONT_UI_FAMILY, "Segoe UI", FONT_UI_FALLBACK];
            if let Ok(Some(col)) = unsafe {
                let mut col = None;
                self.dwrite_factory
                    .GetSystemFontCollection(&mut col, false)
                    .map(|()| col)
            } {
                for &fam in &candidates {
                    let wide = to_wide(fam);
                    let mut idx = 0u32;
                    let mut exists = windows::core::BOOL(0);
                    if unsafe {
                        col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                            .is_ok()
                    } && exists.as_bool()
                    {
                        return fam;
                    }
                }
            }
            preferred
        })
    }

    /// 跨 Win10 / Server 2019 / Server 2022 / Win11 探测并缓存本机可用最佳等宽字体族
    #[allow(dead_code)]
    fn resolve_mono_font_family(&self) -> &'static str {
        static CACHED: OnceLock<&'static str> = OnceLock::new();
        CACHED.get_or_init(|| {
            let candidates = [FONT_MONO_FAMILY, "Cascadia Code", "Consolas"];
            if let Ok(Some(col)) = unsafe {
                let mut col = None;
                self.dwrite_factory
                    .GetSystemFontCollection(&mut col, false)
                    .map(|()| col)
            } {
                for &fam in &candidates {
                    let wide = to_wide(fam);
                    let mut idx = 0u32;
                    let mut exists = windows::core::BOOL(0);
                    if unsafe {
                        col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists)
                            .is_ok()
                    } && exists.as_bool()
                    {
                        return fam;
                    }
                }
            }
            "Consolas"
        })
    }

    #[allow(dead_code)]
    pub fn ui_text_format_for_lang(
        &self,
        lang: WindowKitLanguage,
        size_dip: f32,
        bold: bool,
        centered: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = self.resolve_ui_font_family_for_lang(lang);
        let locale = lang.dwrite_locale();
        let rtl = lang.is_rtl();
        self.create_text_format_ex(fam, locale, size_dip, bold, !bold, centered, rtl)
            .or_else(|_| {
                self.create_text_format_ex("Segoe UI", locale, size_dip, bold, !bold, centered, rtl)
            })
    }

    #[allow(dead_code)]
    pub fn mono_text_format_for_lang(
        &self,
        lang: WindowKitLanguage,
        size_dip: f32,
        bold: bool,
        centered: bool,
        rtl: bool,
    ) -> Result<IDWriteTextFormat, String> {
        let fam = self.resolve_mono_font_family();
        let locale = lang.dwrite_locale();
        self.create_text_format_ex(fam, locale, size_dip, bold, false, centered, rtl)
            .or_else(|_| {
                self.create_text_format_ex("Consolas", locale, size_dip, bold, false, centered, rtl)
            })
    }

    /// 精确测量文本在给定 DirectWrite TextFormat 下的渲染宽度（用于德/俄/法/波/阿语等长文案自适应按钮与胶囊）
    pub fn measure_text_width(&self, text: &str, format: &IDWriteTextFormat) -> Option<f32> {
        measure_dwrite_text_width(&self.dwrite_factory, text, format)
    }
}

/// DirectComposition 硬件合成子后端（严格按「子资源 -> 父设备」顺序声明，保证逆序归零 COM 引用）。
struct DCompHwndBackend {
    target_bitmap: Option<ID2D1Bitmap1>,
    d2d_context: ID2D1DeviceContext,
    visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    swap_chain: IDXGISwapChain1,
    dcomp_dev: IDCompositionDevice,
    gpu_generation: u64,
    translucent: bool,
}

impl DCompHwndBackend {
    fn try_create(
        hwnd: HWND,
        pixel_w: u32,
        pixel_h: u32,
        dpi: u32,
        translucent: bool,
    ) -> Result<Self, String> {
        let gpu = t3k_graphics::SharedGpuContext::global();
        let bundle = gpu
            .acquire_d2d_device()
            .map_err(|e| format!("acquire_d2d_device failed: {e}"))?;
        let dcomp_dev = gpu
            .acquire_dcomposition_device()
            .map_err(|e| format!("acquire_dcomposition_device failed: {e}"))?;
        let gpu_generation = gpu.device_generation();

        let dxgi_alpha = if translucent {
            DXGI_ALPHA_MODE_PREMULTIPLIED
        } else {
            DXGI_ALPHA_MODE_IGNORE
        };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: pixel_w.max(1),
            Height: pixel_h.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: dxgi_alpha,
            Flags: 0,
        };
        let swap_chain = unsafe {
            bundle
                .dxgi_factory
                .CreateSwapChainForComposition(&bundle.d3d_device, &desc, None)
                .map_err(|e| format!("CreateSwapChainForComposition failed: {e}"))?
        };
        // 关键：topmost = false，使 DwmRegisterThumbnail 实时预览始终合成在 DComp 客户区之上，
        // 同时保持 MARGINS(0,0,0,0) 透出 Win11 硬件 Mica/MicaAlt/Acrylic 并彻底杜绝顶部强调色条带！
        let dcomp_target = unsafe {
            dcomp_dev
                .CreateTargetForHwnd(hwnd, false)
                .map_err(|e| format!("CreateTargetForHwnd(topmost=false) failed: {e}"))?
        };
        let visual = unsafe {
            dcomp_dev
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {e}"))?
        };
        unsafe {
            visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("Visual::SetContent failed: {e}"))?;
            dcomp_target
                .SetRoot(&visual)
                .map_err(|e| format!("Target::SetRoot failed: {e}"))?;
            dcomp_dev
                .Commit()
                .map_err(|e| format!("DComp::Commit failed: {e}"))?;
        }
        let d2d_context = unsafe {
            bundle
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext failed: {e}"))?
        };
        let target_bitmap = Self::bind_backbuffer(&swap_chain, &d2d_context, translucent, dpi)?;
        Ok(Self {
            target_bitmap: Some(target_bitmap),
            d2d_context,
            visual,
            _dcomp_target: dcomp_target,
            swap_chain,
            dcomp_dev,
            gpu_generation,
            translucent,
        })
    }

    fn bind_backbuffer(
        swap_chain: &IDXGISwapChain1,
        d2d_context: &ID2D1DeviceContext,
        translucent: bool,
        dpi: u32,
    ) -> Result<ID2D1Bitmap1, String> {
        let surface: IDXGISurface = unsafe {
            swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain::GetBuffer(0) failed: {e}"))?
        };
        let d2d_alpha = if translucent {
            D2D1_ALPHA_MODE_PREMULTIPLIED
        } else {
            D2D1_ALPHA_MODE_IGNORE
        };
        let safe_dpi = dpi.max(96) as f32;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: d2d_alpha,
            },
            dpiX: safe_dpi,
            dpiY: safe_dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bmp = unsafe {
            d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?
        };
        unsafe {
            d2d_context.SetTarget(&bmp);
            d2d_context.SetDpi(safe_dpi, safe_dpi);
        }
        Ok(bmp)
    }

    fn resize(&mut self, pixel_w: u32, pixel_h: u32, dpi: u32) -> Result<(), String> {
        // 严守 DXGI ResizeBuffers 铁律：必须先解绑并释放 BackBuffer 引用，否则必报 DXGI_ERROR_INVALID_CALL
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.target_bitmap = None;
        unsafe {
            self.swap_chain
                .ResizeBuffers(
                    2,
                    pixel_w.max(1),
                    pixel_h.max(1),
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
                )
                .map_err(|e| format!("SwapChain::ResizeBuffers failed: {e}"))?;
        }
        let bmp = Self::bind_backbuffer(&self.swap_chain, &self.d2d_context, self.translucent, dpi)?;
        self.target_bitmap = Some(bmp);
        unsafe {
            let _ = self.visual.SetContent(&self.swap_chain);
            let _ = self.dcomp_dev.Commit();
        }
        Ok(())
    }

    fn set_dpi(&self, dpi: u32) {
        let d = dpi.max(96) as f32;
        unsafe {
            self.d2d_context.SetDpi(d, d);
        }
    }

    fn as_render_target(&self) -> Result<ID2D1RenderTarget, String> {
        self.d2d_context
            .cast()
            .map_err(|e| format!("cast ID2D1DeviceContext -> ID2D1RenderTarget failed: {e}"))
    }

    fn present(&self) -> Result<(), windows::core::Error> {
        unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)).ok() }
    }
}

impl Drop for DCompHwndBackend {
    fn drop(&mut self) {
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.target_bitmap = None;
    }
}

enum HwndSurfaceBackend {
    DirectComposition(DCompHwndBackend),
    LegacyHwnd(ID2D1HwndRenderTarget),
}

/// 兼容 `DwmRegisterThumbnail`、Win11 硬件五档材质零绿条透出与 3x ClearType 的通用原生窗口渲染表面：
/// - 硬件 DComp 窗口 (`WS_EX_NOREDIRECTIONBITMAP`)：采用 `DirectComposition` + `CreateSwapChainForComposition`
///   (`CreateTargetForHwnd(hwnd, false)` + `MARGINS{0,0,0,0}`)，彻底根除 `MARGINS(-1)` 诱发的系统强调色顶部标题栏条带，
///   同时在实底材质下用 `ALPHA_MODE_IGNORE` 解锁 3x ClearType、半透明材质下用 `ALPHA_MODE_PREMULTIPLIED` 透出真实云母/亚克力；
/// - 降级/无头/Win10/WARP 窗口：无缝使用不透明 `ID2D1HwndRenderTarget` (`ALPHA_MODE_IGNORE`)，零业务感知；
/// - 持有单个复用 `ID2D1SolidColorBrush`，并自动检测全局 `SharedGpuContext` 设备代次变更与 `D2DERR_RECREATE_TARGET` 零损重建。
pub struct HwndRenderSurface {
    hwnd: HWND,
    backend: Option<HwndSurfaceBackend>,
    brush: Option<ID2D1SolidColorBrush>,
    pixel_w: u32,
    pixel_h: u32,
    dpi: u32,
    use_dcomp: bool,
    translucent: bool,
    force_software: bool,
    bitmap_epoch: u64,
}

impl HwndRenderSurface {
    pub fn new(hwnd: HWND, pixel_w: u32, pixel_h: u32, dpi: u32) -> Self {
        let tier = RuntimeCapabilitiesHub::global().snapshot().render_tier;
        let use_dcomp = crate::dcomp_surface::is_hwnd_dcomp_noredir(hwnd);
        Self {
            hwnd,
            backend: None,
            brush: None,
            pixel_w: pixel_w.max(1),
            pixel_h: pixel_h.max(1),
            dpi: dpi.max(96),
            use_dcomp,
            translucent: false,
            force_software: matches!(tier, RenderTier::SoftwareWarp),
            bitmap_epoch: 0,
        }
    }

    /// 热切换不透明 (`ALPHA_MODE_IGNORE`) 与预乘透明 (`ALPHA_MODE_PREMULTIPLIED`) 表面模式；
    /// 仅在模式变化时释放重建渲染目标并递增 `bitmap_epoch`（确保零闪烁与图标位图自动重传）。
    pub fn set_translucent(&mut self, translucent: bool) {
        let effective = translucent && self.use_dcomp;
        if self.translucent != effective {
            self.translucent = effective;
            self.release();
        }
    }

    #[inline]
    #[allow(dead_code)]
    pub fn is_translucent(&self) -> bool {
        self.translucent
    }

    #[inline]
    #[allow(dead_code)]
    pub fn uses_dcomp(&self) -> bool {
        self.use_dcomp
    }

    #[inline]
    pub fn bitmap_epoch(&self) -> u64 {
        self.bitmap_epoch
    }

    #[inline]
    #[allow(dead_code)]
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    #[inline]
    pub fn dpi_scale(&self) -> f32 {
        (self.dpi.max(96) as f32) / 96.0
    }

    #[inline]
    pub fn logical_size(&self) -> (f32, f32) {
        let s = self.dpi_scale();
        ((self.pixel_w as f32) / s, (self.pixel_h as f32) / s)
    }

    #[inline]
    #[allow(dead_code)]
    pub fn is_software_mode(&self) -> bool {
        self.force_software
    }

    pub fn resize(&mut self, pixel_w: u32, pixel_h: u32, dpi: u32) {
        let w = pixel_w.max(1);
        let h = pixel_h.max(1);
        let d = dpi.max(96);
        let size_changed = w != self.pixel_w || h != self.pixel_h;
        let dpi_changed = d != self.dpi;
        self.pixel_w = w;
        self.pixel_h = h;
        self.dpi = d;
        let mut need_release = false;
        match self.backend.as_mut() {
            Some(HwndSurfaceBackend::DirectComposition(dc)) => {
                if size_changed {
                    if dc.resize(w, h, d).is_err() {
                        need_release = true;
                    }
                } else if dpi_changed {
                    dc.set_dpi(d);
                }
            }
            Some(HwndSurfaceBackend::LegacyHwnd(rt)) => {
                if dpi_changed {
                    unsafe {
                        rt.SetDpi(d as f32, d as f32);
                    }
                }
                if size_changed {
                    let sz = D2D_SIZE_U {
                        width: w,
                        height: h,
                    };
                    if unsafe { rt.Resize(&sz) }.is_err() {
                        need_release = true;
                    }
                }
            }
            None => {}
        }
        if need_release {
            self.release();
        }
    }

    /// 彻底释放 COM RenderTarget/SwapChain 与复用画刷（冷态 purge 或窗口隐藏/销毁时归还显存）
    pub fn release(&mut self) {
        self.brush = None;
        self.backend = None;
        self.bitmap_epoch = self.bitmap_epoch.wrapping_add(1);
    }

    fn create_target_internal(
        &mut self,
        gfx: &SharedGraphics,
    ) -> Result<(ID2D1RenderTarget, ID2D1SolidColorBrush), String> {
        if self.use_dcomp {
            let dc = DCompHwndBackend::try_create(
                self.hwnd,
                self.pixel_w,
                self.pixel_h,
                self.dpi,
                self.translucent,
            )?;
            let rt = dc.as_render_target()?;
            let brush = unsafe {
                rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)
                    .map_err(|e| format!("CreateSolidColorBrush(DComp) failed: {e}"))?
            };
            self.bitmap_epoch = self.bitmap_epoch.wrapping_add(1);
            self.backend = Some(HwndSurfaceBackend::DirectComposition(dc));
            self.brush = Some(brush.clone());
            return Ok((rt, brush));
        }

        let tier = RuntimeCapabilitiesHub::global().snapshot().render_tier;
        let primary_type = resolve_hwnd_target_type(tier, self.force_software);

        let make_with_type = |rt_type: D2D1_RENDER_TARGET_TYPE| -> Result<ID2D1HwndRenderTarget, String> {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: rt_type,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: self.dpi as f32,
                dpiY: self.dpi as f32,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U {
                    width: self.pixel_w,
                    height: self.pixel_h,
                },
                // 严禁使用 D2D1_PRESENT_OPTIONS_NONE 同步死等 VSync 饿死高回报率鼠标消息泵；
                // 由通用 InteractiveFramePacer 精准控帧并无阻塞直呈，消除降级态拖图/缩放发涩。
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            unsafe {
                gfx.d2d_factory
                    .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                    .map_err(|e| format!("CreateHwndRenderTarget({:?}) failed: {e}", rt_type))
            }
        };

        let target = match make_with_type(primary_type) {
            Ok(rt) => rt,
            Err(first_err) => {
                if primary_type == D2D1_RENDER_TARGET_TYPE_SOFTWARE {
                    return Err(first_err);
                }
                self.force_software = true;
                make_with_type(D2D1_RENDER_TARGET_TYPE_SOFTWARE)?
            }
        };

        let rt: ID2D1RenderTarget = target
            .cast()
            .map_err(|e| format!("cast HwndRenderTarget failed: {e}"))?;
        let brush = unsafe {
            rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?
        };
        self.bitmap_epoch = self.bitmap_epoch.wrapping_add(1);
        self.backend = Some(HwndSurfaceBackend::LegacyHwnd(target));
        self.brush = Some(brush.clone());
        Ok((rt, brush))
    }

    pub fn ensure_target(
        &mut self,
        gfx: &SharedGraphics,
    ) -> Result<(ID2D1RenderTarget, ID2D1SolidColorBrush), String> {
        if let Some(HwndSurfaceBackend::DirectComposition(dc)) = &self.backend
            && dc.gpu_generation != t3k_graphics::SharedGpuContext::global().device_generation()
        {
            self.release();
        }
        if let (Some(backend), Some(brush)) = (&self.backend, &self.brush) {
            let rt = match backend {
                HwndSurfaceBackend::DirectComposition(dc) => dc.as_render_target()?,
                HwndSurfaceBackend::LegacyHwnd(t) => t
                    .cast()
                    .map_err(|e| format!("cast ID2D1RenderTarget failed: {e}"))?,
            };
            return Ok((rt, brush.clone()));
        }
        self.create_target_internal(gfx)
    }

    /// 在单帧内安全执行 Direct2D 绘制：
    /// - 实底表面自动按 96 DPI 启用 3x ClearType，半透明 DComp 表面使用 Grayscale 防彩边；
    /// - 若遇设备丢失 (`D2DERR_RECREATE_TARGET` / Present 失败)，自动释放重建并无损重绘一次！
    pub fn render<F>(
        &mut self,
        gfx: &SharedGraphics,
        effective_scale: f32,
        mut draw_fn: F,
    ) -> Result<(), String>
    where
        F: FnMut(&ID2D1RenderTarget, &ID2D1SolidColorBrush, u64),
    {
        for attempt in 0..2 {
            let (rt, brush) = self.ensure_target(gfx)?;
            let epoch = self.bitmap_epoch;
            let aa_mode = if self.translucent {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            } else if should_use_cleartype_for_scale(effective_scale) {
                D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
            } else {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            };
            unsafe {
                rt.SetTextAntialiasMode(aa_mode);
                rt.BeginDraw();
                draw_fn(&rt, &brush, epoch);
                match rt.EndDraw(None, None) {
                    Ok(()) => {
                        if let Some(HwndSurfaceBackend::DirectComposition(dc)) = &self.backend
                            && let Err(pe) = dc.present()
                        {
                            self.release();
                            t3k_graphics::SharedGpuContext::global().invalidate_device();
                            if attempt == 0 {
                                continue;
                            }
                            return Err(format!("HwndRenderSurface DComp Present failed: {pe}"));
                        }
                        return Ok(());
                    }
                    Err(e) => {
                        let need_recreate = e.code() == D2DERR_RECREATE_TARGET;
                        self.release();
                        if self.use_dcomp {
                            t3k_graphics::SharedGpuContext::global().invalidate_device();
                            if attempt == 0 {
                                continue;
                            }
                            return Err(format!("HwndRenderSurface DComp EndDraw failed: {e}"));
                        }
                        if need_recreate && attempt == 0 {
                            if !self.force_software && self.create_target_internal(gfx).is_err() {
                                self.force_software = true;
                            }
                            continue;
                        }
                        if attempt == 0 && !self.force_software {
                            self.force_software = true;
                            continue;
                        }
                        return Err(format!("HwndRenderSurface EndDraw failed: {e}"));
                    }
                }
            }
        }
        Ok(())
    }
}

/// 将非预乘 RGBA8 像素数据转换为预乘 Alpha BGRA8 并上传为设备相关 `ID2D1Bitmap`
pub fn create_bitmap_from_rgba8(
    rt: &ID2D1RenderTarget,
    w: u32,
    h: u32,
    rgba_bytes: &[u8],
) -> Option<ID2D1Bitmap> {
    if w == 0 || h == 0 {
        return None;
    }
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if rgba_bytes.len() != expected {
        return None;
    }
    let bgra = rgba8_to_premultiplied_bgra8(rgba_bytes);
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: w,
        height: h,
    };
    unsafe {
        rt.CreateBitmap(size, Some(bgra.as_ptr().cast()), w * 4, &props)
            .ok()
    }
}

/// 纯函数：将直通 RGBA8 转换为预乘 Alpha BGRA8（供 WIC/图标上传至 Direct2D 位图与离线单测复用）
pub fn rgba8_to_premultiplied_bgra8(rgba_bytes: &[u8]) -> Vec<u8> {
    let mut bgra = vec![0u8; rgba_bytes.len()];
    let (src_chunks, _) = rgba_bytes.as_chunks::<4>();
    let (dst_chunks, _) = bgra.as_chunks_mut::<4>();
    for (src, dst) in src_chunks.iter().zip(dst_chunks.iter_mut()) {
        let r = src[0] as u32;
        let g = src[1] as u32;
        let b = src[2] as u32;
        let a = src[3] as u32;
        if a == 255 {
            dst[0] = b as u8;
            dst[1] = g as u8;
            dst[2] = r as u8;
            dst[3] = 255;
        } else if a == 0 {
            dst[0] = 0;
            dst[1] = 0;
            dst[2] = 0;
            dst[3] = 0;
        } else {
            dst[0] = ((b * a + 127) / 255) as u8;
            dst[1] = ((g * a + 127) / 255) as u8;
            dst[2] = ((r * a + 127) / 255) as u8;
            dst[3] = a as u8;
        }
    }
    bgra
}

pub fn measure_dwrite_text_width(
    factory: &IDWriteFactory,
    text: &str,
    format: &IDWriteTextFormat,
) -> Option<f32> {
    if text.is_empty() {
        return Some(0.0);
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let layout = factory
            .CreateTextLayout(&wide, format, 4096.0, 256.0)
            .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics).ok()?;
        Some(metrics.widthIncludingTrailingWhitespace.max(metrics.width))
    }
}

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn rgb_a(rgb: [f32; 3], a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    }
}

pub fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

pub fn rounded_rect(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

/// 三次缓出曲线（桌面级自然减速手感）
#[allow(dead_code)]
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = clamp_finite_f32(t, 0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

/// 线性插值
#[allow(dead_code)]
#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * clamp_finite_f32(t, 0.0, 1.0)
}

/// 帧率无关指数阻尼逼近（60Hz / 120Hz / 144Hz 屏幕体感完全一致）
#[inline]
pub fn exp_damp_f32(current: f32, target: f32, dt_ms: f32, half_life_ms: f32) -> f32 {
    if (current - target).abs() < 0.001 || half_life_ms <= 0.0 {
        return target;
    }
    let alpha = 1.0 - 0.5_f32.powf(dt_ms.max(1.0) / half_life_ms);
    current + (target - current) * alpha
}

/// 零重绘、零内存分配更新分层窗口整体透明度（复用已有 DWM 分层表面，适合 4K 144Hz 丝滑淡入）
pub fn update_layered_window_alpha_only(hwnd: HWND, alpha: u8) {
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            None,
            None,
            None,
            None,
            windows::Win32::Foundation::COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

/// 使用 Direct2D DCRenderTarget 绘制逐像素透明 BGRA 表面，并通过 UpdateLayeredWindow 原子提交。
/// 绘制完毕立即销毁临时 DIB 与内存 DC，保障零 GDI 句柄常驻泄漏！
pub fn render_layered_window_d2d<F>(
    gfx: &SharedGraphics,
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    width: i32,
    height: i32,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(&ID2D1RenderTarget),
{
    render_layered_window_d2d_alpha(gfx, hwnd, screen_x, screen_y, width, height, 255, draw_fn)
}

#[allow(clippy::too_many_arguments)]
pub fn render_layered_window_d2d_alpha<F>(
    gfx: &SharedGraphics,
    hwnd: HWND,
    screen_x: i32,
    screen_y: i32,
    width: i32,
    height: i32,
    source_alpha: u8,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(&ID2D1RenderTarget),
{
    if width <= 0 || height <= 0 {
        return Ok(());
    }
    let dc_rt = gfx.get_or_create_dc_target()?;

    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bmp) => bmp,
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };

        let old_obj = SelectObject(mem_dc, dib.into());
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };

        let bind_res = dc_rt.BindDC(mem_dc, &bind_rect);
        let mut draw_err: Option<String> = None;
        if let Err(e) = bind_res {
            gfx.invalidate_dc_target();
            draw_err = Some(format!("BindDC failed: {e}"));
        } else {
            let rt: ID2D1RenderTarget = dc_rt.cast().map_err(|e| format!("cast rt failed: {e}"))?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
            draw_fn(&rt);
            if let Err(e) = rt.EndDraw(None, None) {
                gfx.invalidate_dc_target();
                draw_err = Some(format!("EndDraw failed: {e}"));
            }
        }

        if draw_err.is_none() {
            let dst_pt = POINT {
                x: screen_x,
                y: screen_y,
            };
            let size = SIZE {
                cx: width,
                cy: height,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: source_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if let Err(e) = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                Some(mem_dc),
                Some(&src_pt),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            ) {
                draw_err = Some(format!("UpdateLayeredWindow failed: {e}"));
            }
        }

        let _ = SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);

        if let Some(err) = draw_err {
            Err(err)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    };

    #[test]
    fn shared_graphics_lazy_ensure_and_dc_target_cache_reuse() {
        let mut slot: Option<SharedGraphics> = None;
        assert!(slot.is_none());
        let g = SharedGraphics::ensure(&mut slot).expect("SharedGraphics::ensure should succeed");
        let rt1 = g.get_or_create_dc_target().expect("first dc_target creation");
        let rt2 = g.get_or_create_dc_target().expect("cached dc_target reuse");
        assert_eq!(rt1.as_raw(), rt2.as_raw(), "cached DC render target pointer should match");
        let stroke1 = g
            .get_or_create_round_stroke_style()
            .expect("round stroke style");
        let stroke2 = g
            .get_or_create_round_stroke_style()
            .expect("cached round stroke style");
        assert_eq!(stroke1.as_raw(), stroke2.as_raw());
        g.invalidate_dc_target();
        let rt3 = g.get_or_create_dc_target().expect("recreate after invalidate");
        assert!(!rt3.as_raw().is_null());
        slot = None;
        assert!(slot.is_none());
    }

    #[test]
    fn text_format_respects_locale_and_rtl_and_measures_expansion() {
        let g = SharedGraphics::new().expect("SharedGraphics::new should succeed");

        let ar_fmt = g
            .ui_text_format_for_lang(WindowKitLanguage::ArSA, 13.0, false, false)
            .expect("ar text format");
        unsafe {
            assert_eq!(
                ar_fmt.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            let mut buf = [0u16; 32];
            ar_fmt.GetLocaleName(&mut buf).expect("locale name");
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            assert!(
                String::from_utf16_lossy(&buf[..len]).eq_ignore_ascii_case("ar-SA"),
                "expected ar-SA locale"
            );
        }

        let de_fmt = g
            .ui_text_format_for_lang(WindowKitLanguage::DeDE, 13.0, false, false)
            .expect("de text format");
        unsafe {
            assert_eq!(
                de_fmt.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
            let mut buf = [0u16; 32];
            de_fmt.GetLocaleName(&mut buf).expect("locale name");
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            assert!(
                String::from_utf16_lossy(&buf[..len]).eq_ignore_ascii_case("de-DE"),
                "expected de-DE locale"
            );
        }

        let min_fmt = g
            .ui_text_format_styled(
                WindowKitLanguage::ZhCN,
                8.0,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                true,
            )
            .expect("styled text format");
        unsafe {
            assert!(min_fmt.GetFontSize() >= MIN_UI_FONT_SIZE_DIP);
            assert_eq!(min_fmt.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
        }

        let wrap_fmt = g
            .ui_text_format_styled(
                WindowKitLanguage::EnUS,
                14.0,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                true,
                false,
            )
            .expect("wrapped text format");
        unsafe {
            assert_eq!(wrap_fmt.GetWordWrapping(), DWRITE_WORD_WRAPPING_WRAP);
        }

        let en_w = g
            .measure_text_width("Save", &de_fmt)
            .expect("measure en width");
        let de_w = g
            .measure_text_width("Abstand zum Hervorheben benachbarter Bereiche", &de_fmt)
            .expect("measure de width");
        assert!(en_w > 10.0);
        assert!(de_w > en_w * 4.0);
    }

    #[test]
    fn render_tier_cleartype_and_premultiplied_bgra_conversion() {
        assert_eq!(
            resolve_hwnd_target_type(RenderTier::SoftwareWarp, false),
            D2D1_RENDER_TARGET_TYPE_SOFTWARE
        );
        assert_eq!(
            resolve_hwnd_target_type(RenderTier::HardwareFull, false),
            D2D1_RENDER_TARGET_TYPE_DEFAULT
        );
        assert_eq!(
            resolve_hwnd_target_type(RenderTier::HardwareFull, true),
            D2D1_RENDER_TARGET_TYPE_SOFTWARE
        );

        assert!(should_use_cleartype_for_scale(1.0));
        assert!(should_use_cleartype_for_scale(1.05));
        assert!(!should_use_cleartype_for_scale(1.25));
        assert!(!should_use_cleartype_for_scale(f32::NAN));

        let rgba_in = [
            255u8, 128, 0, 255,
            200, 100, 50, 128,
            10, 20, 30, 0,
        ];
        let bgra_out = rgba8_to_premultiplied_bgra8(&rgba_in);
        assert_eq!(&bgra_out[0..4], &[0, 128, 255, 255]);
        assert_eq!(&bgra_out[4..8], &[25, 50, 100, 128]);
        assert_eq!(&bgra_out[8..12], &[0, 0, 0, 0]);
    }

    #[test]
    fn shared_graphics_reuses_shared_gpu_context_d2d_factory_no_wrong_factory() {
        let gpu_fac = t3k_graphics::SharedGpuContext::global()
            .acquire_d2d_factory()
            .expect("SharedGpuContext d2d factory");
        let gpu_fac_base: ID2D1Factory = gpu_fac.cast().expect("cast ID2D1Factory1 -> ID2D1Factory");
        let sg = SharedGraphics::new().expect("SharedGraphics::new");
        // 同源 COM 对象指针必须一致，永久根治 D2DERR_WRONG_FACTORY 导致 F1 截图全白屏
        assert_eq!(
            windows::core::Interface::as_raw(&sg.d2d_factory),
            windows::core::Interface::as_raw(&gpu_fac_base),
            "SharedGraphics must reuse SharedGpuContext ID2D1Factory to prevent D2DERR_WRONG_FACTORY"
        );
    }

    #[test]
    fn text_format_lru_cache_reuses_com_object_enforces_bound_and_clears() {
        clear_render_caches();
        assert_eq!(text_format_cache_len(), 0);
        let g = SharedGraphics::new().expect("SharedGraphics::new");

        let f1 = g
            .create_text_format_styled_raw(
                "Segoe UI",
                "en-US",
                14.0,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                false,
                true,
            )
            .expect("first create");
        let f2 = g
            .create_text_format_styled_raw(
                "Segoe UI",
                "en-US",
                14.0,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                false,
                true,
            )
            .expect("cached hit");
        assert_eq!(f1.as_raw(), f2.as_raw(), "LRU cache must reuse identical IDWriteTextFormat COM object");
        assert_eq!(text_format_cache_len(), 1);

        // 超过上限 64 条时自动淘汰最久未用项，容量恒 <= 64
        for idx in 0..(MAX_TEXT_FORMAT_CACHE_ENTRIES + 12) {
            let sz = 12.0 + (idx as f32) * 0.5;
            let _ = g
                .create_text_format_styled_raw(
                    "Segoe UI",
                    "en-US",
                    sz,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Near,
                    false,
                    false,
                    false,
                )
                .expect("create entry");
        }
        assert_eq!(text_format_cache_len(), MAX_TEXT_FORMAT_CACHE_ENTRIES);

        clear_render_caches();
        assert_eq!(text_format_cache_len(), 0);
    }
}
