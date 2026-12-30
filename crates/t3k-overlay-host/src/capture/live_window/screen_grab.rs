//! 多屏物理监视器枚举、物理 DPI / 有效 UI 缩放分离与 Per-Monitor HDR 冻屏采集管线 (`screen_grab.rs`)。
//!
//! 核心职责（1:1 对齐 `main:CaptureBackend.cpp` & `CaptureOverlayMultiMonitor.cpp` & `CaptureRenderer.cpp`）：
//! 1. 枚举真实物理显示器 (`EnumDisplayMonitors`)，严格分离真实物理 `physical_dpi_scale`（`dp` 换算唯一真相源）
//!    与有效视觉 `effective_ui_scale`（HUD/工具栏排版缩放），同时记录完整 `rcMonitor` 与工作区 `rcWork`；
//! 2. 多屏任务栏归属锁定：先按 `rcMonitor` / `MonitorFromPoint` 锁定物理屏再取对应 `rcWork`，
//!    彻底根治鼠标移入任务栏区时放大镜跨屏传送；
//! 3. 探测 HDR 输出 (`IDXGIOutput6::GetDesc1` + `DisplayConfigGetDeviceInfo` 读取真实 SDR 白点)，
//!    走 `IDXGIOutput5::DuplicateOutput1` (`FP16` / `PQ10`) + 静态 HDR 桌面无感唤醒 (`nudge_hdr_display_composition`)
//!    + 多核并行无中间拷贝色调映射 + 旋转 HDR 屏坐标摆正 (`DisplayRotation`)；
//! 4. 按精确相交矩形裁剪 Blit HDR 映射结果（彻底根治 `vw-1/vh-1` 避让矩形 100% 静默丢弃 HDR 帧，删除重复 Blit）；
//! 5. 按 `/capture/includeCursor`（或显式选项）经双背景 Alpha 提取合成真实系统鼠标指针；
//! 6. 暴露按物理显示器分屏采集结果 (`PerMonitorFreezeOutput`) 与拓扑规划辅助，供 Per-Monitor 渲染与拓扑热刷新直接接线。

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use t3k_capture_grab::backend::{
    DisplayRotation, HdrDisplayInfo, blit_hdr_slice_clipped_into_virtual_canvas,
    compose_per_monitor_slices, orient_dxgi_surface_to_desktop_rect,
    resolve_hdr_slice_for_rect, tone_map_hdr_fp16_surface_strided,
    tone_map_hdr_pq10_surface_strided,
};
use t3k_capture_grab::cursor_composite::composite_live_cursor_onto_bgra;
use t3k_capture_grab::multi_monitor::{
    CaptureMultiMonitorPlan, PhysicalMonitorArea, build_capture_monitor_viewports,
    build_freeze_capture_slices, resolve_monitor_work_for_point_with_rects,
    resolve_monitor_work_for_rect_with_rects, select_monitor_for_point_physical,
    select_monitor_for_rect_physical,
};
use t3k_graphics::color_pipeline::DEFAULT_SDR_WHITE_NITS;
use t3k_graphics::glass_bar::capture_screen_rect_bgra;
use t3k_graphics::{
    HudAvoidanceEngine, ImageBuf, MonitorWorkArea, PixelFormat, RectF, RectI, SharedGpuContext,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{COLORREF, HMODULE, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90,
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_UNSPECIFIED,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput5,
    IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush,
    GetDC, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
    MonitorFromPoint, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, LWA_ALPHA, MONITORINFOF_PRIMARY, SW_SHOWNA,
    SetLayeredWindowAttributes, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};

use std::sync::OnceLock;

use crate::native_win::{
    apply_display_affinity, capture_virtual_screen_bgra, compute_effective_ui_scale_for_monitor,
    compute_effective_ui_scale_for_point, compute_monitor_scale_pair,
    compute_physical_dpi_scale_for_point, to_wide_null,
};

const DEFAULT_HDR_ACQUIRE_TIMEOUT_MS: u32 = 220;
const HDR_ACQUIRE_SLICE_MS: u32 = 60;

/// 物理显示器枚举快照（兼容既有字段，并显式分离 `physical_dpi_scales` 与 `monitors` 物理拓扑）。
#[derive(Debug, Clone)]
pub struct MonitorTopologySnapshot {
    pub monitor_rects: Vec<RectI>,
    pub monitor_works: Vec<MonitorWorkArea>,
    pub effective_scales: Vec<f32>,
    /// 每块物理显示器真实物理 DPI 缩放倍率 (`GetDpiForMonitor / 96.0`) —— `dp` 换算唯一真相源。
    #[allow(dead_code)]
    pub physical_dpi_scales: Vec<f32>,
    /// 完整每屏物理拓扑描述符（含 `rcMonitor`、`rcWork`、`physical_dpi_scale`、`effective_ui_scale`、`is_primary`）。
    #[allow(dead_code)]
    pub monitors: Vec<PhysicalMonitorArea>,
}

impl MonitorTopologySnapshot {
    /// 计算全部物理显示器联合组成的完整无缩减虚拟桌面边界（含负坐标副屏）。
    #[allow(dead_code)]
    pub fn full_virtual_bounds(&self) -> Option<RectI> {
        let first = *self.monitor_rects.first()?;
        let mut union = first;
        for &r in &self.monitor_rects[1..] {
            union.left = union.left.min(r.left);
            union.top = union.top.min(r.top);
            union.right = union.right.max(r.right);
            union.bottom = union.bottom.max(r.bottom);
        }
        union.is_valid().then_some(union)
    }

    /// 严格按完整物理屏 `rcMonitor`（含任务栏区）锁定屏幕坐标点所属物理显示器。
    #[allow(dead_code)]
    pub fn resolve_monitor_for_point(&self, pt: (i32, i32)) -> Option<&PhysicalMonitorArea> {
        select_monitor_for_point_physical(pt, &self.monitors)
    }

    /// 严格按完整物理屏 `rcMonitor` 最大交集面积锁定锚点矩形所属物理显示器。
    #[allow(dead_code)]
    pub fn resolve_monitor_for_rect(&self, anchor: RectF) -> Option<&PhysicalMonitorArea> {
        select_monitor_for_rect_physical(anchor, &self.monitors)
    }

    /// 解析坐标点所在物理显示器的真实物理 DPI 缩放倍率（供 SizeHUD `dp` 换算）。
    #[allow(dead_code)]
    pub fn physical_dpi_scale_for_point(&self, pt: (i32, i32)) -> f32 {
        self.resolve_monitor_for_point(pt)
            .map(|m| m.physical_dpi_scale)
            .unwrap_or_else(|| compute_physical_dpi_scale_for_point(pt))
    }

    /// 解析矩形所在物理显示器的真实物理 DPI 缩放倍率（供 SizeHUD `dp` 换算与标注 `dpi_scale`）。
    #[allow(dead_code)]
    pub fn physical_dpi_scale_for_rect(&self, anchor: RectF) -> f32 {
        self.resolve_monitor_for_rect(anchor)
            .map(|m| m.physical_dpi_scale)
            .unwrap_or_else(|| {
                let c = anchor.center();
                compute_physical_dpi_scale_for_point((c.x.round() as i32, c.y.round() as i32))
            })
    }

    /// 解析坐标点所在物理显示器的有效 UI 缩放倍率（供 HUD/工具栏排版）。
    #[allow(dead_code)]
    pub fn effective_ui_scale_for_point(&self, pt: (i32, i32)) -> f32 {
        self.resolve_monitor_for_point(pt)
            .map(|m| m.effective_ui_scale)
            .unwrap_or_else(|| compute_effective_ui_scale_for_point(pt))
    }

    /// 先锁 `rcMonitor` 再返回该物理屏的 `MonitorWorkArea (rcWork + effective_ui_scale)`，彻底消灭任务栏区跨屏传送。
    #[allow(dead_code)]
    pub fn resolve_work_area_for_point(
        &self,
        pt: (i32, i32),
        fallback_bounds: RectI,
    ) -> MonitorWorkArea {
        if let Some(m) = self.resolve_monitor_for_point(pt) {
            return m.to_work_area_effective();
        }
        resolve_monitor_work_for_point(pt, &self.monitor_works, fallback_bounds)
    }

    /// 先锁 `rcMonitor` 再返回该物理屏的 `MonitorWorkArea (rcWork + effective_ui_scale)`。
    #[allow(dead_code)]
    pub fn resolve_work_area_for_rect(
        &self,
        anchor: RectF,
        fallback_bounds: RectI,
    ) -> MonitorWorkArea {
        if let Some(m) = self.resolve_monitor_for_rect(anchor) {
            return m.to_work_area_effective();
        }
        resolve_monitor_work_for_rect(anchor, &self.monitor_works, fallback_bounds)
    }

    /// 基于当前物理拓扑构建 Per-Monitor 独立覆盖层规划（供 1B 多屏独立 SwapChain 与拓扑热刷新直接接线）。
    #[allow(dead_code)]
    pub fn build_multi_monitor_plan(
        &self,
        cursor_screen: (i32, i32),
        allow_per_monitor: bool,
    ) -> CaptureMultiMonitorPlan {
        let virt = self
            .full_virtual_bounds()
            .unwrap_or_else(|| RectI::new(0, 0, 1920, 1080));
        build_capture_monitor_viewports(
            virt,
            &self.monitor_rects,
            cursor_screen,
            &self.effective_scales,
            allow_per_monitor,
        )
    }
}

/// 冻屏采集结果（保持向后兼容 3 字段结构，确保既有字面量构造方零破坏）。
#[derive(Debug, Clone)]
pub struct ScreenFreezeOutput {
    pub canvas: Option<ImageBuf>,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    #[allow(dead_code)]
    pub used_hdr_tone_map: bool,
}

/// 单块物理显示器冻屏分片快照（供 Sub-wave 1B Per-Monitor 独立 SwapChain / D2D 位图直传）。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct CapturedMonitorSlice {
    pub monitor: PhysicalMonitorArea,
    pub captured_rect: RectI,
    pub image: ImageBuf,
    pub hdr_tone_mapped: bool,
    pub sdr_white_nits: f32,
    pub rotation: DisplayRotation,
}

/// 增强型按物理屏冻屏采集输出（同时产出完整合图与每屏分片元数据）。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PerMonitorFreezeOutput {
    pub virtual_bounds: RectI,
    pub canvas: Option<ImageBuf>,
    pub monitor_slices: Vec<CapturedMonitorSlice>,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    pub used_hdr_tone_map: bool,
    pub cursor_composited: bool,
}

impl PerMonitorFreezeOutput {
    pub fn into_screen_freeze_output(self) -> ScreenFreezeOutput {
        ScreenFreezeOutput {
            canvas: self.canvas,
            hdr_displays: self.hdr_displays,
            used_hdr_tone_map: self.used_hdr_tone_map,
        }
    }
}

/// 冻屏采集行为选项（支持显式开启真实光标合成与自定义 HDR 获取超时预算）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenFreezeOptions {
    pub include_cursor: bool,
    pub hdr_acquire_timeout_ms: u32,
    pub collect_monitor_slices: bool,
}

impl Default for ScreenFreezeOptions {
    fn default() -> Self {
        Self {
            include_cursor: false,
            hdr_acquire_timeout_ms: DEFAULT_HDR_ACQUIRE_TIMEOUT_MS,
            collect_monitor_slices: false,
        }
    }
}

/// 从内存缓存配置读取 `/capture/includeCursor`（默认 `false`，0 重复读盘）。
pub fn resolve_include_cursor_config() -> bool {
    let cfg = crate::capture::live_window::prefs_io::load_capture_config_root();
    cfg.get("capture")
        .and_then(|c| c.get("includeCursor"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 单 DIBSection 零多余拷贝 GDI 冻屏快路径（1:1 对齐 `9eec225:CaptureOverlayMultiMonitor.cpp`）：
/// - 仅分配 1 份 `CreateDIBSection` + 1 份 `ImageBuf(Bgra8Premul)`；
/// - 按真实物理显示器切片 `BitBlt(SRCCOPY | CAPTUREBLT)`（自动跳过异构拼接空气区，受限会话自动降级 `SRCCOPY`）；
/// - 彻底消灭 3 份 30MB 清零分配、2 次整屏 memcpy 与 746 万次单线程 Alpha 写循环。
pub fn capture_virtual_desktop_gdi_single_dib(
    virtual_bounds: RectI,
    raw_monitors: &[RectI],
) -> Option<ImageBuf> {
    const MAX_DIM: i32 = 16_384;
    let w = virtual_bounds.width();
    let h = virtual_bounds.height();
    if w <= 0 || h <= 0 || w > MAX_DIM || h > MAX_DIM {
        return None;
    }

    let slices = build_freeze_capture_slices(virtual_bounds, raw_monitors);
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return None;
        }

        let old_obj = SelectObject(mem_dc, dib.into());
        let mut copied = false;
        let rop_primary = SRCCOPY | CAPTUREBLT;
        if slices.len() >= 2 {
            copied = true;
            for s in &slices {
                let ok = BitBlt(
                    mem_dc,
                    s.dst_x,
                    s.dst_y,
                    s.width,
                    s.height,
                    Some(screen_dc),
                    s.screen_x,
                    s.screen_y,
                    rop_primary,
                )
                .is_ok()
                    || BitBlt(
                        mem_dc,
                        s.dst_x,
                        s.dst_y,
                        s.width,
                        s.height,
                        Some(screen_dc),
                        s.screen_x,
                        s.screen_y,
                        SRCCOPY,
                    )
                    .is_ok();
                if !ok {
                    copied = false;
                    break;
                }
            }
        }
        if !copied {
            copied = BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                Some(screen_dc),
                virtual_bounds.left,
                virtual_bounds.top,
                rop_primary,
            )
            .is_ok()
                || BitBlt(
                    mem_dc,
                    0,
                    0,
                    w,
                    h,
                    Some(screen_dc),
                    virtual_bounds.left,
                    virtual_bounds.top,
                    SRCCOPY,
                )
                .is_ok();
        }

        let out = if copied {
            let _ = GdiFlush();
            let total = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            let src_slice = std::slice::from_raw_parts(bits.cast::<u8>(), total);
            // 直接以 Bgra8Premul 承载不透明桌面像素，后续 D2D 上传走 D2D1_ALPHA_MODE_IGNORE 零二次转换
            ImageBuf::new_zeroed(w as u32, h as u32, PixelFormat::Bgra8Premul).map(|mut img| {
                img.as_bytes_mut().copy_from_slice(src_slice);
                img
            })
        } else {
            None
        };

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        out
    }
}

/// 枚举当前全部物理显示器及其独立工作区、真实物理 DPI 与 `effectiveUiScale`（完全支持负坐标副屏）。
pub fn enumerate_monitor_topology(fallback_bounds: RectI) -> MonitorTopologySnapshot {
    struct EnumCtx {
        rects: Vec<RectI>,
        works: Vec<MonitorWorkArea>,
        effective_scales: Vec<f32>,
        physical_dpi_scales: Vec<f32>,
        monitors: Vec<PhysicalMonitorArea>,
    }

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        rect: *mut RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        if lparam.0 == 0 {
            return true.into();
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let got_info =
            unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut MONITORINFO) }.as_bool();
        let mon_rect = if got_info {
            let rm = info.monitorInfo.rcMonitor;
            RectI::new(rm.left, rm.top, rm.right, rm.bottom)
        } else if !rect.is_null() {
            let r = unsafe { *rect };
            RectI::new(r.left, r.top, r.right, r.bottom)
        } else {
            return true.into();
        };
        if !mon_rect.is_valid() {
            return true.into();
        }
        let rw = info.monitorInfo.rcWork;
        let work_rect = if got_info && rw.right > rw.left && rw.bottom > rw.top {
            RectF::new(
                rw.left as f32,
                rw.top as f32,
                rw.right as f32,
                rw.bottom as f32,
            )
        } else {
            mon_rect.to_rect_f()
        };
        let is_primary = got_info && (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let (phys_dpi, eff_scale) = compute_monitor_scale_pair(hmon);
        let eff_clamped = eff_scale.clamp(0.85, 6.0);
        let phys_clamped = phys_dpi.clamp(1.0, 5.0);
        ctx.rects.push(mon_rect);
        ctx.works.push(MonitorWorkArea::new(work_rect, eff_clamped));
        ctx.effective_scales.push(eff_clamped);
        ctx.physical_dpi_scales.push(phys_clamped);
        ctx.monitors.push(PhysicalMonitorArea::new(
            mon_rect,
            work_rect,
            phys_clamped,
            eff_clamped,
            is_primary,
        ));
        true.into()
    }

    let mut ctx = EnumCtx {
        rects: Vec::new(),
        works: Vec::new(),
        effective_scales: Vec::new(),
        physical_dpi_scales: Vec::new(),
        monitors: Vec::new(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&mut ctx as *mut EnumCtx) as isize),
        );
    }

    if ctx.rects.is_empty() {
        let center = (
            fallback_bounds.left + fallback_bounds.width() / 2,
            fallback_bounds.top + fallback_bounds.height() / 2,
        );
        let eff = compute_effective_ui_scale_for_point(center);
        let phys = compute_physical_dpi_scale_for_point(center);
        ctx.rects.push(fallback_bounds);
        ctx.works
            .push(MonitorWorkArea::new(fallback_bounds.to_rect_f(), eff));
        ctx.effective_scales.push(eff);
        ctx.physical_dpi_scales.push(phys);
        ctx.monitors.push(PhysicalMonitorArea::new(
            fallback_bounds,
            fallback_bounds.to_rect_f(),
            phys,
            eff,
            true,
        ));
    }

    MonitorTopologySnapshot {
        monitor_rects: ctx.rects,
        monitor_works: ctx.works,
        effective_scales: ctx.effective_scales,
        physical_dpi_scales: ctx.physical_dpi_scales,
        monitors: ctx.monitors,
    }
}

/// 当坐标落入任务栏（即不与任何 `rcWork` 相交）时，通过 Win32 `MonitorFromPoint` 锁定真实物理屏并提取其 `rcWork`。
fn resolve_win32_monitor_work_at_point(
    pt: (i32, i32),
    monitors: &[MonitorWorkArea],
) -> Option<MonitorWorkArea> {
    let hmon = unsafe {
        MonitorFromPoint(
            POINT { x: pt.0, y: pt.1 },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    if hmon.is_invalid() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        return None;
    }
    let rm = mi.rcMonitor;
    // 仅当该坐标确实落在当前真实系统虚拟屏某显示器内时采用 Win32 归属（离线合成负坐标单测不命中真实屏幕则安全走合成列表）
    if pt.0 < rm.left || pt.0 >= rm.right || pt.1 < rm.top || pt.1 >= rm.bottom {
        return None;
    }
    let rw = mi.rcWork;
    let work_f = if rw.right > rw.left && rw.bottom > rw.top {
        RectF::new(
            rw.left as f32,
            rw.top as f32,
            rw.right as f32,
            rw.bottom as f32,
        )
    } else {
        RectF::new(
            rm.left as f32,
            rm.top as f32,
            rm.right as f32,
            rm.bottom as f32,
        )
    };
    // 优先匹配调用方传入的 `monitors` 中对应的条目，确保缩放倍率一致
    if let Some(matched) = monitors.iter().find(|m| {
        (m.bounds.left - work_f.left).abs() <= 2.0
            && (m.bounds.top - work_f.top).abs() <= 2.0
            && (m.bounds.right - work_f.right).abs() <= 2.0
            && (m.bounds.bottom - work_f.bottom).abs() <= 2.0
    }) {
        return Some(*matched);
    }
    let eff = compute_effective_ui_scale_for_monitor(hmon).clamp(0.85, 6.0);
    Some(MonitorWorkArea::new(work_f, eff))
}

/// 按物理屏幕矩形/锚点解析目标监视器工作区与 Mixed-DPI 缩放倍率（先锁物理屏，杜绝任务栏区跨屏传送）。
pub fn resolve_monitor_work_for_rect(
    anchor: RectF,
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    // 1. 若锚点与某显示器工作区有真实交集，直接取最大重叠工作区
    let mut best_overlap: Option<(usize, f32)> = None;
    for (i, m) in monitors.iter().enumerate() {
        let area = anchor.intersection_area(m.bounds);
        if area > 0.0 && best_overlap.is_none_or(|(_, ba)| area > ba) {
            best_overlap = Some((i, area));
        }
    }
    if let Some((idx, _)) = best_overlap {
        return monitors[idx];
    }

    // 2. 锚点落在任务栏或工作区外：先经 MonitorFromPoint 锁定真实物理屏再返回该屏 rcWork，彻底杜绝跨屏传送！
    let cx = ((anchor.left + anchor.right) * 0.5).round() as i32;
    let cy = ((anchor.top + anchor.bottom) * 0.5).round() as i32;
    if let Some(win32_mon) = resolve_win32_monitor_work_at_point((cx, cy), monitors) {
        return win32_mon;
    }

    // 3. 离线/合成拓扑兜底
    if let Some(mon) = HudAvoidanceEngine::select_monitor_for_anchor(anchor, monitors) {
        return mon;
    }
    let s = compute_effective_ui_scale_for_point((cx, cy));
    MonitorWorkArea::new(fallback_bounds.to_rect_f(), s)
}

/// 按物理屏幕坐标点解析所在监视器工作区与 `effectiveUiScale`（任务栏区严格锁定所属物理屏）。
pub fn resolve_monitor_work_for_point(
    pt: (i32, i32),
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    let probe = RectF::new(
        pt.0 as f32,
        pt.1 as f32,
        pt.0 as f32 + 1.0,
        pt.1 as f32 + 1.0,
    );
    resolve_monitor_work_for_rect(probe, monitors, fallback_bounds)
}

/// 纯函数入口：传入 `monitor_rects (rcMonitor)` 与 `monitors (rcWork)`，严格先锁物理屏再返工作区。
#[allow(dead_code)]
pub fn resolve_monitor_work_for_point_on_topology(
    pt: (i32, i32),
    monitor_rects: &[RectI],
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    if let Some(m) = resolve_monitor_work_for_point_with_rects(pt, monitor_rects, monitors) {
        return m;
    }
    resolve_monitor_work_for_point(pt, monitors, fallback_bounds)
}

/// 纯函数入口：传入 `monitor_rects (rcMonitor)` 与 `monitors (rcWork)`，严格先锁物理屏再返工作区。
#[allow(dead_code)]
pub fn resolve_monitor_work_for_rect_on_topology(
    anchor: RectF,
    monitor_rects: &[RectI],
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    if let Some(m) = resolve_monitor_work_for_rect_with_rects(anchor, monitor_rects, monitors) {
        return m;
    }
    resolve_monitor_work_for_rect(anchor, monitors, fallback_bounds)
}

#[inline]
fn is_hdr_color_space(cs: DXGI_COLOR_SPACE_TYPE) -> bool {
    cs == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
        || cs == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
}

#[inline]
fn map_dxgi_rotation(rot: DXGI_MODE_ROTATION) -> DisplayRotation {
    if rot == DXGI_MODE_ROTATION_ROTATE90 {
        DisplayRotation::Rotate90
    } else if rot == DXGI_MODE_ROTATION_ROTATE180 {
        DisplayRotation::Rotate180
    } else if rot == DXGI_MODE_ROTATION_ROTATE270 {
        DisplayRotation::Rotate270
    } else {
        DisplayRotation::Identity
    }
}

fn wide_slice_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 静态 HDR 桌面触发单次无感 DWM 合成（1:1 复刻 `main:CaptureBackend.cpp:190-217` `#516`）。
///
/// 当静态桌面首次 `AcquireNextFrame` 返回 `DXGI_ERROR_WAIT_TIMEOUT` 或 `LastPresentTime == 0` 时，
/// 在目标显示器左上角瞬时创建并销毁带 `WDA_EXCLUDEFROMCAPTURE` 的 1x1 透明无焦点窗口以唤醒 DWM 真实呈现，
/// 不入截图、不抢焦点、不闪屏。
fn nudge_hdr_display_composition(display_rect: RectI) {
    let cls = to_wide_null("Static");
    let title = to_wide_null("");
    let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }.ok();
    let ex_style =
        WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST;
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            display_rect.left,
            display_rect.top,
            1,
            1,
            None,
            None,
            hinst.map(Into::into),
            None,
        )
    }) else {
        unsafe {
            let _ = DwmFlush();
        }
        return;
    };
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
    }
    apply_display_affinity(hwnd, true);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        let _ = DwmFlush();
        let _ = DestroyWindow(hwnd);
        let _ = DwmFlush();
    }
}

/// 通过 `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL)` 查询真实 SDR 白点亮度 (nits)。
fn query_display_sdr_white_nits(device_name: &[u16]) -> f32 {
    if device_name.is_empty() || device_name[0] == 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    let err = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    };
    if err.0 != 0 || path_count == 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    let q_err = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    };
    if q_err.0 != 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }

    let target_name = wide_slice_to_string(device_name);
    for path in paths.iter().take(path_count as usize) {
        let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        src_name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        src_name.header.adapterId = path.sourceInfo.adapterId;
        src_name.header.id = path.sourceInfo.id;
        if unsafe { DisplayConfigGetDeviceInfo(&mut src_name.header) } != 0 {
            continue;
        }
        if !wide_slice_to_string(&src_name.viewGdiDeviceName).eq_ignore_ascii_case(&target_name) {
            continue;
        }
        let mut white_level = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        white_level.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        white_level.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
        white_level.header.adapterId = path.targetInfo.adapterId;
        white_level.header.id = path.targetInfo.id;
        if unsafe { DisplayConfigGetDeviceInfo(&mut white_level.header) } == 0
            && white_level.SDRWhiteLevel > 0
        {
            let nits = 80.0 * (white_level.SDRWhiteLevel as f32 / 1000.0);
            return nits.clamp(80.0, 1000.0);
        }
        break;
    }
    DEFAULT_SDR_WHITE_NITS
}

type FnD3D11CreateDevice = unsafe extern "system" fn(
    *mut c_void,
    D3D_DRIVER_TYPE,
    HMODULE,
    u32,
    *const D3D_FEATURE_LEVEL,
    u32,
    u32,
    *mut *mut c_void,
    *mut D3D_FEATURE_LEVEL,
    *mut *mut c_void,
) -> HRESULT;

fn resolve_d3d11_create_device() -> Option<FnD3D11CreateDevice> {
    static FN_PTR: OnceLock<Option<usize>> = OnceLock::new();
    let addr = (*FN_PTR.get_or_init(|| {
        let dll_w: Vec<u16> = "d3d11.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
                .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
                .ok()?
        };
        let proc = unsafe { GetProcAddress(hmod, PCSTR(c"D3D11CreateDevice".as_ptr().cast())) }?;
        Some(proc as usize)
    }))?;
    Some(unsafe { std::mem::transmute::<usize, FnD3D11CreateDevice>(addr) })
}

fn create_d3d11_device_for_adapter(
    adapter: &IDXGIAdapter1,
) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let create_fn = resolve_d3d11_create_device()?;
    const LEVELS: [D3D_FEATURE_LEVEL; 4] = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let mut dev_ptr: *mut c_void = std::ptr::null_mut();
    let mut ctx_ptr: *mut c_void = std::ptr::null_mut();
    let mut selected = D3D_FEATURE_LEVEL_11_0;
    let hr = unsafe {
        create_fn(
            adapter.as_raw(),
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
            LEVELS.as_ptr(),
            LEVELS.len() as u32,
            D3D11_SDK_VERSION,
            &mut dev_ptr,
            &mut selected,
            &mut ctx_ptr,
        )
    };
    if hr.is_err() || dev_ptr.is_null() || ctx_ptr.is_null() {
        return None;
    }
    let device = unsafe { ID3D11Device::from_raw(dev_ptr) };
    let context = unsafe { ID3D11DeviceContext::from_raw(ctx_ptr) };
    Some((device, context))
}

struct DuplFrameGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for DuplFrameGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

struct MappedSubresourceGuard<'a> {
    context: &'a ID3D11DeviceContext,
    res: &'a ID3D11Resource,
}

impl Drop for MappedSubresourceGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.context.Unmap(self.res, 0);
        }
    }
}

#[inline]
fn validate_dxgi_mapped_layout(
    width: u32,
    height: u32,
    bpp: usize,
    row_pitch: usize,
) -> Option<(usize, usize)> {
    if width == 0 || height == 0 || bpp == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(bpp)?;
    if row_pitch < row_bytes {
        return None;
    }
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let _ = pixel_count.checked_mul(bpp)?;
    let _ = row_pitch.checked_mul(height as usize)?;
    Some((row_bytes, pixel_count))
}

fn read_hdr_or_sdr_output_via_duplication1(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    output: &IDXGIOutput,
    desktop_rect: RectI,
    output_rotation: DisplayRotation,
    sdr_white_nits: f32,
    acquire_timeout_ms: u32,
) -> Option<(ImageBuf, bool)> {
    let output5: IDXGIOutput5 = output.cast().ok()?;
    let formats = [
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM,
    ];
    let dupl: IDXGIOutputDuplication =
        unsafe { output5.DuplicateOutput1(device, 0, &formats) }.ok()?;

    let dupl_desc = unsafe { dupl.GetDesc() };
    let effective_rotation = if dupl_desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
        map_dxgi_rotation(dupl_desc.Rotation)
    } else {
        output_rotation
    };

    let deadline =
        Instant::now() + Duration::from_millis(acquire_timeout_ms.clamp(40, 800) as u64);
    let mut desktop_res: Option<IDXGIResource> = None;
    let mut acquired = false;
    let mut nudged_static_hdr = false;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let rem_ms = deadline
            .saturating_duration_since(now)
            .as_millis()
            .min(HDR_ACQUIRE_SLICE_MS as u128) as u32;
        desktop_res = None;
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        match unsafe { dupl.AcquireNextFrame(rem_ms.max(1), &mut frame_info, &mut desktop_res) } {
            Ok(()) => {
                if frame_info.LastPresentTime == 0 {
                    unsafe {
                        let _ = dupl.ReleaseFrame();
                    }
                    if !nudged_static_hdr {
                        nudged_static_hdr = true;
                        nudge_hdr_display_composition(desktop_rect);
                    }
                    continue;
                }
                acquired = true;
                break;
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                if !nudged_static_hdr {
                    nudged_static_hdr = true;
                    nudge_hdr_display_composition(desktop_rect);
                }
                continue;
            }
            Err(_) => return None,
        }
    }
    if !acquired {
        return None;
    }

    let frame_guard = DuplFrameGuard(&dupl);
    let res = desktop_res?;
    let tex: ID3D11Texture2D = res.cast().ok()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    if desc.Width == 0 || desc.Height == 0 {
        return None;
    }

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    if unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }.is_err() {
        return None;
    }
    let staging = staging?;
    let dst_res: ID3D11Resource = staging.cast().ok()?;
    let src_res: ID3D11Resource = tex.cast().ok()?;
    unsafe {
        context.CopyResource(&dst_res, &src_res);
    }
    drop(frame_guard);

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe { context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
        || mapped.pData.is_null()
    {
        return None;
    }
    let _map_guard = MappedSubresourceGuard {
        context,
        res: &dst_res,
    };

    let bpp = if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        8
    } else if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM
        || desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
    {
        4
    } else {
        return None;
    };
    let w = desc.Width;
    let h = desc.Height;
    let pitch = mapped.RowPitch as usize;
    let (row_bytes, _pixel_count) = validate_dxgi_mapped_layout(w, h, bpp, pitch)?;
    let total_mapped_bytes = (h as usize - 1).checked_mul(pitch)?.checked_add(row_bytes)?;
    let mapped_slice =
        unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped_bytes) };

    let (raw_img, is_hdr_mapped) = if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        (
            tone_map_hdr_fp16_surface_strided(mapped_slice, pitch, w, h, sdr_white_nits)?,
            true,
        )
    } else if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM {
        (
            tone_map_hdr_pq10_surface_strided(mapped_slice, pitch, w, h, sdr_white_nits)?,
            true,
        )
    } else {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
        for y in 0..h as usize {
            let src_row = &mapped_slice[y * pitch..y * pitch + row_bytes];
            let drow = img.row_mut(y as u32);
            drow[..row_bytes].copy_from_slice(src_row);
            for px in drow.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        (img, false)
    };

    let upright = orient_dxgi_surface_to_desktop_rect(raw_img, effective_rotation, desktop_rect);
    Some((upright, is_hdr_mapped))
}

/// 采集多屏虚拟桌面冻屏底图（向后兼容入口；自动读取 `/capture/includeCursor` 配置并修复 HDR 1px 相交裁剪）。
pub fn capture_frozen_virtual_desktop(
    virtual_bounds: RectI,
    topology: &MonitorTopologySnapshot,
) -> ScreenFreezeOutput {
    let options = ScreenFreezeOptions {
        include_cursor: resolve_include_cursor_config(),
        hdr_acquire_timeout_ms: DEFAULT_HDR_ACQUIRE_TIMEOUT_MS,
        collect_monitor_slices: false,
    };
    capture_frozen_virtual_desktop_with_options(virtual_bounds, topology, options)
}

/// 带显式选项的虚拟桌面冻屏采集入口。
pub fn capture_frozen_virtual_desktop_with_options(
    virtual_bounds: RectI,
    topology: &MonitorTopologySnapshot,
    options: ScreenFreezeOptions,
) -> ScreenFreezeOutput {
    capture_frozen_virtual_desktop_per_monitor(virtual_bounds, topology, options)
        .into_screen_freeze_output()
}

/// 完整按物理屏冻屏采集入口（供 1B Per-Monitor 独立 SwapChain 与 HDR / 光标合成直连）。
pub fn capture_frozen_virtual_desktop_per_monitor(
    virtual_bounds: RectI,
    topology: &MonitorTopologySnapshot,
    options: ScreenFreezeOptions,
) -> PerMonitorFreezeOutput {
    if !virtual_bounds.is_valid() {
        return PerMonitorFreezeOutput {
            virtual_bounds,
            canvas: None,
            monitor_slices: Vec::new(),
            hdr_displays: Vec::new(),
            used_hdr_tone_map: false,
            cursor_composited: false,
        };
    }

    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let mut hdr_displays = Vec::new();
    let mut hdr_slices: Vec<(RectI, ImageBuf)> = Vec::new();
    let mut hdr_meta_by_rect: Vec<(RectI, f32, DisplayRotation)> = Vec::new();
    let mut used_hdr_tone_map = false;

    // 仅在非 RDP / 非软件 WARP 环境下尝试 DXGI 1.6 HDR 探测与 DuplicateOutput1
    if !caps.is_remote_session
        && !caps.is_software_adapter
        && let Ok(bundle) = SharedGpuContext::global().acquire_d2d_device()
        && let Ok(factory1) = bundle.dxgi_factory.cast::<IDXGIFactory1>()
    {
        let mut adapter_idx = 0u32;
        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory1.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(_) => break,
            };
            adapter_idx += 1;

            if let Ok(ad_desc) = unsafe { adapter.GetDesc1() }
                && (ad_desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
            {
                continue;
            }

            let mut dev_ctx: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
            let mut out_idx = 0u32;
            loop {
                let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(out_idx) } {
                    Ok(o) => o,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                out_idx += 1;

                let Ok(out_desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if !out_desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let mon_rc = RectI::new(
                    out_desc.DesktopCoordinates.left,
                    out_desc.DesktopCoordinates.top,
                    out_desc.DesktopCoordinates.right,
                    out_desc.DesktopCoordinates.bottom,
                );
                if !mon_rc.intersects(virtual_bounds) {
                    continue;
                }

                let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                    continue;
                };
                let Ok(desc1) = (unsafe { output6.GetDesc1() }) else {
                    continue;
                };
                let is_hdr = is_hdr_color_space(desc1.ColorSpace);
                let sdr_white_nits = if is_hdr {
                    query_display_sdr_white_nits(&desc1.DeviceName)
                } else {
                    DEFAULT_SDR_WHITE_NITS
                };
                let rotation = map_dxgi_rotation(out_desc.Rotation);
                hdr_displays.push(HdrDisplayInfo {
                    device_name: wide_slice_to_string(&desc1.DeviceName),
                    desktop_rect: mon_rc,
                    sdr_white_nits,
                    is_hdr,
                });

                if !is_hdr {
                    continue;
                }

                if dev_ctx.is_none() {
                    dev_ctx = create_d3d11_device_for_adapter(&adapter);
                }
                if let Some((ref dev, ref ctx)) = dev_ctx
                    && let Some((slice_img, mapped_hdr)) = read_hdr_or_sdr_output_via_duplication1(
                        dev,
                        ctx,
                        &output,
                        mon_rc,
                        rotation,
                        sdr_white_nits,
                        options.hdr_acquire_timeout_ms,
                    )
                {
                    if mapped_hdr {
                        used_hdr_tone_map = true;
                        hdr_slices.push((mon_rc, slice_img));
                        hdr_meta_by_rect.push((mon_rc, sdr_white_nits, rotation));
                    }
                }
            }
        }
    }

    if used_hdr_tone_map {
        t3k_info!(
            "CaptureScreenGrab: HDR DuplicateOutput1 tone-mapped {} display(s)",
            hdr_slices.len()
        );
    }

    let mut monitor_slices: Vec<CapturedMonitorSlice> = Vec::new();
    let mut canvas = if !options.collect_monitor_slices {
        // 零多余拷贝快路径：1 块 DIBSection 直接按物理屏切片 BitBlt，再按相交裁剪覆写全部 HDR 切片
        capture_virtual_desktop_gdi_single_dib(virtual_bounds, &topology.monitor_rects)
            .or_else(|| capture_virtual_screen_bgra(virtual_bounds))
            .map(|mut img| {
                for (hdr_rc, hdr_img) in &hdr_slices {
                    let _ = blit_hdr_slice_clipped_into_virtual_canvas(
                        &mut img,
                        virtual_bounds,
                        *hdr_rc,
                        hdr_img,
                    );
                }
                img
            })
    } else {
        let composed = compose_per_monitor_slices(virtual_bounds, &topology.monitor_rects, |slice| {
            let slice_rect = RectI::from_xywh(slice.screen_x, slice.screen_y, slice.width, slice.height);
            // 关键修复 [2.7 P0]：按精确相交裁剪提取已映射 HDR 切片（绝不因 vw-1/vh-1 偏差 1px 静默丢帧回退过曝 GDI！）
            let (img, is_hdr_slice) = if let Some(hdr_cropped) =
                resolve_hdr_slice_for_rect(slice_rect, &hdr_slices)
            {
                (hdr_cropped, true)
            } else {
                let gdi = capture_screen_rect_bgra(slice_rect).ok_or_else(|| {
                    t3k_capture_grab::backend::CaptureBackendError::BackendFailure(
                        "PerMonitorGdiSlice BitBlt failed".to_string(),
                    )
                })?;
                (gdi, false)
            };

            let mon_area = topology
                .resolve_monitor_for_rect(slice_rect.to_rect_f())
                .copied()
                .unwrap_or_else(|| {
                    PhysicalMonitorArea::new(slice_rect, slice_rect.to_rect_f(), 1.0, 1.0, false)
                });
            let (sdr_nits, rot) = hdr_meta_by_rect
                .iter()
                .find(|(rc, _, _)| rc.intersects(slice_rect))
                .map(|(_, n, r)| (*n, *r))
                .unwrap_or((DEFAULT_SDR_WHITE_NITS, DisplayRotation::Identity));
            monitor_slices.push(CapturedMonitorSlice {
                monitor: mon_area,
                captured_rect: slice_rect,
                image: img.clone(),
                hdr_tone_mapped: is_hdr_slice,
                sdr_white_nits: sdr_nits,
                rotation: rot,
            });
            Ok(img)
        });

        match composed {
            Ok((img, _)) => Some(img),
            Err(err) => {
                t3k_warn!(
                    "CaptureScreenGrab: per-monitor slice compose failed ({err}), falling back to virtual BitBlt"
                );
                capture_virtual_screen_bgra(virtual_bounds).map(|mut img| {
                    for (hdr_rc, hdr_img) in &hdr_slices {
                        let _ = blit_hdr_slice_clipped_into_virtual_canvas(
                            &mut img,
                            virtual_bounds,
                            *hdr_rc,
                            hdr_img,
                        );
                    }
                    img
                })
            }
        }
    };

    // 按 `/capture/includeCursor` 或显式选项将真实系统光标永久合成进冻屏底图
    let mut cursor_composited = false;
    if options.include_cursor
        && let Some(ref mut img) = canvas
    {
        cursor_composited =
            composite_live_cursor_onto_bgra(img, (virtual_bounds.left, virtual_bounds.top));
        if cursor_composited {
            for slice in &mut monitor_slices {
                let _ = composite_live_cursor_onto_bgra(
                    &mut slice.image,
                    (slice.captured_rect.left, slice.captured_rect.top),
                );
            }
        }
    }

    PerMonitorFreezeOutput {
        virtual_bounds,
        canvas,
        monitor_slices,
        hdr_displays,
        used_hdr_tone_map,
        cursor_composited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_dpi_topology_selects_monitor_by_overlap_and_negative_coords() {
        let monitors = [
            MonitorWorkArea::new(RectF::new(-1920.0, 0.0, 0.0, 1080.0), 1.0),
            MonitorWorkArea::new(RectF::new(0.0, 0.0, 2560.0, 1440.0), 1.5),
        ];
        let left_mon =
            resolve_monitor_work_for_point((-800, 500), &monitors, RectI::new(-1920, 0, 2560, 1440));
        assert!((left_mon.dpi_scale - 1.0).abs() < 1e-4);
        assert_eq!(left_mon.bounds.left, -1920.0);

        let right_mon = resolve_monitor_work_for_rect(
            RectF::new(200.0, 100.0, 800.0, 600.0),
            &monitors,
            RectI::new(-1920, 0, 2560, 1440),
        );
        assert!((right_mon.dpi_scale - 1.5).abs() < 1e-4);
        assert_eq!(right_mon.bounds.right, 2560.0);
    }

    #[test]
    fn taskbar_area_and_physical_dpi_separation_prevent_cross_monitor_teleport() {
        // 上屏 4K@150% (phys=1.5, eff=1.68) 底部 72px 任务栏；下屏 1080p@100% (phys=1.0, eff=1.0)
        let top_rect = RectI::new(0, 0, 3840, 2160);
        let top_work = RectF::new(0.0, 0.0, 3840.0, 2088.0);
        let bot_rect = RectI::new(0, 2160, 1920, 3240);
        let bot_work = RectF::new(0.0, 2160.0, 1920.0, 3200.0);

        let topo = MonitorTopologySnapshot {
            monitor_rects: vec![top_rect, bot_rect],
            monitor_works: vec![
                MonitorWorkArea::new(top_work, 1.68),
                MonitorWorkArea::new(bot_work, 1.0),
            ],
            effective_scales: vec![1.68, 1.0],
            physical_dpi_scales: vec![1.5, 1.0],
            monitors: vec![
                PhysicalMonitorArea::new(top_rect, top_work, 1.5, 1.68, true),
                PhysicalMonitorArea::new(bot_rect, bot_work, 1.0, 1.0, false),
            ],
        };

        // 鼠标位于上屏任务栏底沿 (800, 2152)：必须锁定上屏 rcWork，绝不传送至下屏！
        let work = topo.resolve_work_area_for_point((800, 2152), RectI::new(0, 0, 3840, 3240));
        assert_eq!(work.bounds, top_work);
        assert!((work.dpi_scale - 1.68).abs() < 1e-4);
        assert!((topo.physical_dpi_scale_for_point((800, 2152)) - 1.5).abs() < 1e-4);
        assert!((topo.effective_ui_scale_for_point((800, 2152)) - 1.68).abs() < 1e-4);

        // 完整物理虚拟边界无 1px 缩减
        assert_eq!(topo.full_virtual_bounds(), Some(RectI::new(0, 0, 3840, 3240)));
    }

    #[test]
    fn hdr_vw_minus_1_avoidance_rect_preserves_hdr_pixels_without_silent_drop() {
        let hdr_rect = RectI::new(0, 0, 2560, 1440);
        let avoid_virt = crate::native_win::apply_focus_assist_avoidance_rect(hdr_rect);
        assert_eq!(avoid_virt, RectI::new(0, 0, 2559, 1439));

        let hdr_img =
            ImageBuf::filled_bgra(2560, 1440, PixelFormat::Bgra8Straight, [12, 88, 220, 255])
                .unwrap();
        let hdr_slices = vec![(hdr_rect, hdr_img)];

        let (canvas, _) = compose_per_monitor_slices(avoid_virt, &[hdr_rect], |slice| {
            let slice_rect =
                RectI::from_xywh(slice.screen_x, slice.screen_y, slice.width, slice.height);
            Ok(resolve_hdr_slice_for_rect(slice_rect, &hdr_slices)
                .expect("HDR slice must be clipped and preserved instead of falling back to GDI"))
        })
        .expect("compose");

        assert_eq!((canvas.width(), canvas.height()), (2559, 1439));
        assert_eq!(&canvas.row(0)[0..4], &[12, 88, 220, 255]);
        assert_eq!(&canvas.row(1438)[2558 * 4..2558 * 4 + 4], &[12, 88, 220, 255]);
    }

    #[test]
    fn dxgi_mapped_layout_guards_pitch_and_overflow() {
        assert_eq!(
            validate_dxgi_mapped_layout(1920, 1080, 8, 1920 * 8),
            Some((1920 * 8, 1920 * 1080))
        );
        assert_eq!(validate_dxgi_mapped_layout(1920, 1080, 8, 1920 * 8 - 1), None);
        assert_eq!(validate_dxgi_mapped_layout(0, 1080, 4, 4096), None);
        assert_eq!(validate_dxgi_mapped_layout(u32::MAX, u32::MAX, 8, usize::MAX), None);
    }
}
