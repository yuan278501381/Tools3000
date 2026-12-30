//! DXGI Desktop Duplication 显存内零拷贝冻屏管线 (`gpu_freeze.rs`)。
//!
//! 核心架构（冲刺 20~40ms F1 瞬开，失败 100% 自动无感回退零拷贝 GDI）：
//! 1. 复用 `SharedGpuContext` 的同源 `ID3D11Device` 创建虚拟桌面尺寸 `DEFAULT` GPU 纹理；
//! 2. 按物理显示输出执行 `IDXGIOutput1::DuplicateOutput` + `CopySubresourceRegion` 显存内 DMA 拷贝，
//!    完成后立即释放 `IDXGIOutputDuplication`（平时 0 MPO 退化、0 后台功耗）；
//! 3. 经 `ID2D1DeviceContext::CreateBitmapFromDxgiSurface`（`D2D1_ALPHA_MODE_IGNORE`）0 字节 CPU 往返
//!    直接交付 Direct2D 渲染首帧，彻底消除 3.5K/4K 屏 30MB `BitBlt` + 30MB 预乘上传双重瓶颈；
//! 4. 首帧上屏前通过微型 `27x13` Staging 纹理（~1.4KB，< 0.05ms）直接供给取色放大镜像素格与中心吸色；
//! 5. 首帧呈现后按需（或 15ms 延迟拍）一次性回读 CPU `ImageBuf` (`Bgra8Premul`)，对导出/OCR/翻译/边缘检测 100% 透明兼容。

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use t3k_capture_grab::backend::HdrDisplayInfo;
use t3k_graphics::{ImageBuf, PixelFormat, RectI, SharedGpuContext};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap, ID2D1Bitmap1,
    ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Resource,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter,
    IDXGIDevice, IDXGIOutput, IDXGIOutput1, IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
    IDXGISurface,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, LWA_ALPHA, SW_SHOWNA, SetLayeredWindowAttributes, ShowWindow,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::screen_grab::MonitorTopologySnapshot;
use crate::native_win::{apply_display_affinity, to_wide_null};

/// 首帧呈现后后台延迟物化 CPU `frozen_canvas` 的一次性定时器 ID。
pub const GPU_MATERIALIZE_TIMER_ID: usize = 0x7304;
pub const GPU_MATERIALIZE_DELAY_MS: u32 = 16;

const LOUPE_STAGING_W: u32 = 32;
const LOUPE_STAGING_H: u32 = 16;

static GPU_FROZEN_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);
static GPU_FROZEN_ACTIVE: AtomicBool = AtomicBool::new(false);

struct ActiveGpuFrozenFrame {
    token: u64,
    virtual_bounds: RectI,
    texture: ID3D11Texture2D,
    patch_staging: Option<ID3D11Texture2D>,
    cached_d2d_rt_ptr: usize,
    cached_d2d_bitmap: Option<ID2D1Bitmap>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
}

thread_local! {
    static ACTIVE_GPU_FROZEN: RefCell<Option<ActiveGpuFrozenFrame>> = const { RefCell::new(None) };
}

/// GPU 零拷贝冻屏成功结果元数据。
#[derive(Debug, Clone)]
pub struct GpuZeroCopyOutcome {
    pub token: u64,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    pub elapsed_ms: f64,
}

#[inline]
fn is_hdr_color_space(cs: DXGI_COLOR_SPACE_TYPE) -> bool {
    cs == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
        || cs == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
}

#[inline]
pub fn has_active_gpu_frozen() -> bool {
    GPU_FROZEN_ACTIVE.load(Ordering::Acquire)
}

#[inline]
pub fn active_gpu_frozen_token() -> Option<u64> {
    ACTIVE_GPU_FROZEN.with(|cell| cell.borrow().as_ref().map(|f| f.token))
}

/// 清空当前会话的 GPU 零拷贝冻屏纹理与 D2D 封装位图，立即归还全部显存。
pub fn clear_active_gpu_frozen() {
    GPU_FROZEN_ACTIVE.store(false, Ordering::Release);
    ACTIVE_GPU_FROZEN.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

fn wide_slice_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 静态桌面触发单次无感 DWM 合成（1x1 `WDA_EXCLUDEFROMCAPTURE` 透明无焦点窗，单次 `DwmFlush`）。
fn nudge_static_desktop_once(display_rect: RectI) {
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
    }
}

struct DuplReleaseGuard<'a>(&'a IDXGIOutputDuplication);
impl Drop for DuplReleaseGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

/// 判断桌面纹理是否已经包含真实 DWM 合成像素（通过 1x1 Staging 抽检 3 个点，避免驱动返回未初始化全 0 表面）。
fn verify_texture_has_valid_dwm_pixels(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    patch_staging: &ID3D11Texture2D,
    width: u32,
    height: u32,
) -> bool {
    let _ = device;
    let Ok(src_res) = texture.cast::<ID3D11Resource>() else {
        return false;
    };
    let Ok(dst_res) = patch_staging.cast::<ID3D11Resource>() else {
        return false;
    };
    let probes = [
        (width / 2, height / 2),
        (width / 4, height / 4),
        ((width * 3) / 4, (height * 3) / 4),
    ];
    for (px, py) in probes {
        let x = px.min(width.saturating_sub(1));
        let y = py.min(height.saturating_sub(1));
        let src_box = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + 1,
            bottom: y + 1,
            back: 1,
        };
        unsafe {
            context.CopySubresourceRegion(&dst_res, 0, 0, 0, 0, &src_res, 0, Some(&src_box));
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_ok()
            && !mapped.pData.is_null()
        {
            let bgra = unsafe { *(mapped.pData as *const [u8; 4]) };
            unsafe { context.Unmap(&dst_res, 0) };
            // DWM 合成后的真实不透明桌面（哪怕纯黑背景）Alpha/像素不全为 0；全 0 说明驱动未提交帧
            if bgra[0] != 0 || bgra[1] != 0 || bgra[2] != 0 || bgra[3] != 0 {
                return true;
            }
        }
    }
    false
}

/// 纯策略：校验一组 DXGI 输出矩形是否完全覆盖全部目标物理显示器。
pub(crate) fn outputs_cover_all_monitors(
    monitors: &[RectI],
    covered_outputs: &[RectI],
) -> bool {
    if monitors.is_empty() || covered_outputs.is_empty() {
        return false;
    }
    monitors.iter().all(|m| {
        covered_outputs.iter().any(|o| {
            o.left <= m.left && o.top <= m.top && o.right >= m.right && o.bottom >= m.bottom
        })
    })
}

/// 尝试通过 DXGI Desktop Duplication 在同设备显存内零拷贝采集虚拟桌面冻屏纹理。
///
/// 适用条件（不满足时立即返 `None`，零副作用回退零拷贝 GDI / HDR 管线）：
/// - 非 RDP、非 WARP 软件适配器、非 `include_cursor`（需要光标合成时回退 GDI 或等物化后合成）；
/// - 全部物理显示器均挂在 `SharedGpuContext` 的同一主适配器上、全为 SDR 且无旋转。
pub fn try_capture_gpu_zero_copy(
    virtual_bounds: RectI,
    topology: &MonitorTopologySnapshot,
    include_cursor: bool,
) -> Option<GpuZeroCopyOutcome> {
    if cfg!(test) || include_cursor || !virtual_bounds.is_valid() {
        return None;
    }
    if std::env::var_os("TOOLS3000_DISABLE_GPU_ZERO_COPY_CAPTURE").is_some() {
        return None;
    }
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    if caps.is_remote_session || caps.is_software_adapter || !caps.dwm_composition_enabled {
        return None;
    }

    let started = Instant::now();
    let bundle = SharedGpuContext::global().acquire_d2d_device().ok()?;
    if bundle.is_warp() {
        return None;
    }

    let dxgi_dev: IDXGIDevice = bundle.d3d_device.cast().ok()?;
    let adapter: IDXGIAdapter = unsafe { dxgi_dev.GetAdapter() }.ok()?;

    struct MatchedOutput {
        output1: IDXGIOutput1,
        desktop_rect: RectI,
        device_name: String,
    }
    let mut matched = Vec::new();
    let mut covered_rects = Vec::new();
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
        // 旋转屏交给 screen_grab 的精确旋转管线
        if out_desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
            && out_desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
        {
            return None;
        }
        // 存在任意 HDR 显示器时交给 screen_grab 的 HDR ToneMap 管线
        let mut dev_name = wide_slice_to_string(&out_desc.DeviceName);
        if let Ok(out6) = output.cast::<IDXGIOutput6>()
            && let Ok(desc1) = unsafe { out6.GetDesc1() }
        {
            if is_hdr_color_space(desc1.ColorSpace) {
                return None;
            }
            dev_name = wide_slice_to_string(&desc1.DeviceName);
        }
        let output1: IDXGIOutput1 = output.cast().ok()?;
        covered_rects.push(mon_rc);
        matched.push(MatchedOutput {
            output1,
            desktop_rect: mon_rc,
            device_name: dev_name,
        });
    }

    // 必须 100% 覆盖全部物理显示器（跨多显卡异构拓扑直接退回零拷贝 GDI）
    if !outputs_cover_all_monitors(&topology.monitor_rects, &covered_rects) {
        return None;
    }

    let vw = virtual_bounds.width() as u32;
    let vh = virtual_bounds.height() as u32;
    let tex_desc = D3D11_TEXTURE2D_DESC {
        Width: vw,
        Height: vh,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut frozen_tex_opt: Option<ID3D11Texture2D> = None;
    unsafe {
        bundle
            .d3d_device
            .CreateTexture2D(&tex_desc, None, Some(&mut frozen_tex_opt))
            .ok()?;
    }
    let frozen_tex = frozen_tex_opt?;
    let dst_res: ID3D11Resource = frozen_tex.cast().ok()?;

    // 多屏可能存在异构拼接空气区：仅当多于 1 块输出或输出尺寸小于虚拟桌面时先用纯黑不透明清底
    let single_exact_cover = matched.len() == 1 && matched[0].desktop_rect == virtual_bounds;
    if !single_exact_cover {
        let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
        if unsafe {
            bundle
                .d3d_device
                .CreateRenderTargetView(&dst_res, None, Some(&mut rtv_opt))
        }
        .is_ok()
            && let Some(rtv) = rtv_opt
        {
            unsafe {
                bundle
                    .d3d_context
                    .ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]);
            }
        }
    }

    let mut hdr_displays = Vec::with_capacity(matched.len());
    for item in &matched {
        let dupl: IDXGIOutputDuplication =
            unsafe { item.output1.DuplicateOutput(&bundle.d3d_device) }.ok()?;

        let mut desktop_res: Option<IDXGIResource> = None;
        let mut acquired = false;
        let mut nudged = false;
        let per_output_deadline = Instant::now() + Duration::from_millis(65);

        for attempt in 0..3 {
            let now = Instant::now();
            if now >= per_output_deadline {
                break;
            }
            let wait_ms = if attempt == 0 {
                12
            } else {
                per_output_deadline
                    .saturating_duration_since(now)
                    .as_millis()
                    .clamp(1, 25) as u32
            };
            desktop_res = None;
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            match unsafe { dupl.AcquireNextFrame(wait_ms, &mut frame_info, &mut desktop_res) } {
                Ok(()) => {
                    if frame_info.LastPresentTime == 0 {
                        unsafe {
                            let _ = dupl.ReleaseFrame();
                        }
                        if !nudged {
                            nudged = true;
                            nudge_static_desktop_once(item.desktop_rect);
                        }
                        continue;
                    }
                    acquired = true;
                    break;
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    if !nudged {
                        nudged = true;
                        nudge_static_desktop_once(item.desktop_rect);
                        continue;
                    }
                    break;
                }
                Err(_) => return None,
            }
        }
        if !acquired {
            return None;
        }
        let _frame_guard = DuplReleaseGuard(&dupl);
        let res = desktop_res?;
        let src_tex: ID3D11Texture2D = res.cast().ok()?;
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src_tex.GetDesc(&mut src_desc) };
        if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return None;
        }

        let inter_l = item.desktop_rect.left.max(virtual_bounds.left);
        let inter_t = item.desktop_rect.top.max(virtual_bounds.top);
        let inter_r = item.desktop_rect.right.min(virtual_bounds.right);
        let inter_b = item.desktop_rect.bottom.min(virtual_bounds.bottom);
        if inter_r <= inter_l || inter_b <= inter_t {
            continue;
        }
        let src_x = (inter_l - item.desktop_rect.left) as u32;
        let src_y = (inter_t - item.desktop_rect.top) as u32;
        let copy_w = ((inter_r - inter_l) as u32).min(src_desc.Width.saturating_sub(src_x));
        let copy_h = ((inter_b - inter_t) as u32).min(src_desc.Height.saturating_sub(src_y));
        if copy_w == 0 || copy_h == 0 {
            continue;
        }
        let dst_x = (inter_l - virtual_bounds.left) as u32;
        let dst_y = (inter_t - virtual_bounds.top) as u32;
        let src_res: ID3D11Resource = src_tex.cast().ok()?;
        let src_box = D3D11_BOX {
            left: src_x,
            top: src_y,
            front: 0,
            right: src_x + copy_w,
            bottom: src_y + copy_h,
            back: 1,
        };
        unsafe {
            bundle.d3d_context.CopySubresourceRegion(
                &dst_res,
                0,
                dst_x,
                dst_y,
                0,
                &src_res,
                0,
                Some(&src_box),
            );
        }
        hdr_displays.push(HdrDisplayInfo {
            device_name: item.device_name.clone(),
            desktop_rect: item.desktop_rect,
            sdr_white_nits: t3k_graphics::color_pipeline::DEFAULT_SDR_WHITE_NITS,
            is_hdr: false,
        });
    }

    // 创建微型 32x16 Staging 纹理供首帧像素验证与 0.05ms 取色放大镜采样
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: LOUPE_STAGING_W,
        Height: LOUPE_STAGING_H,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut patch_staging_opt: Option<ID3D11Texture2D> = None;
    let patch_staging = if unsafe {
        bundle
            .d3d_device
            .CreateTexture2D(&staging_desc, None, Some(&mut patch_staging_opt))
    }
    .is_ok()
    {
        patch_staging_opt
    } else {
        None
    };

    if let Some(ref ps) = patch_staging
        && !verify_texture_has_valid_dwm_pixels(
            &bundle.d3d_device,
            &bundle.d3d_context,
            &frozen_tex,
            ps,
            vw,
            vh,
        )
    {
        t3k_warn!("[PERF] CaptureGpuFreeze: DXGI frame returned all-zero uninitialized surface, falling back to GDI");
        return None;
    }

    let token = GPU_FROZEN_TOKEN_SEQ.fetch_add(1, Ordering::AcqRel);
    ACTIVE_GPU_FROZEN.with(|cell| {
        *cell.borrow_mut() = Some(ActiveGpuFrozenFrame {
            token,
            virtual_bounds,
            texture: frozen_tex,
            patch_staging,
            cached_d2d_rt_ptr: 0,
            cached_d2d_bitmap: None,
            context: bundle.d3d_context,
            device: bundle.d3d_device,
        });
    });
    GPU_FROZEN_ACTIVE.store(true, Ordering::Release);

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    t3k_info!(
        "[PERF] CaptureGpuFreeze: DXGI zero-copy acquired {}x{} ({} outputs) in {:.2} ms",
        vw,
        vh,
        matched.len(),
        elapsed_ms
    );
    Some(GpuZeroCopyOutcome {
        token,
        hdr_displays,
        elapsed_ms,
    })
}

/// 零拷贝将活跃 GPU 冻屏纹理直接绑定为 `ID2D1Bitmap`（`D2D1_ALPHA_MODE_IGNORE`，0 CPU 内存往返）。
pub fn acquire_active_gpu_d2d_bitmap(rt: &ID2D1RenderTarget) -> Option<(u64, ID2D1Bitmap)> {
    if !has_active_gpu_frozen() {
        return None;
    }
    let rt_ptr = rt.as_raw() as usize;
    ACTIVE_GPU_FROZEN.with(|cell| {
        let mut slot = cell.borrow_mut();
        let frame = slot.as_mut()?;
        if frame.cached_d2d_rt_ptr == rt_ptr
            && let Some(ref bmp) = frame.cached_d2d_bitmap
        {
            return Some((frame.token, bmp.clone()));
        }
        let dc: ID2D1DeviceContext = rt.cast().ok()?;
        let surf: IDXGISurface = frame.texture.cast().ok()?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let bmp1: ID2D1Bitmap1 = unsafe { dc.CreateBitmapFromDxgiSurface(&surf, Some(&props)) }.ok()?;
        let bmp: ID2D1Bitmap = bmp1.cast().ok()?;
        frame.cached_d2d_rt_ptr = rt_ptr;
        frame.cached_d2d_bitmap = Some(bmp.clone());
        Some((frame.token, bmp))
    })
}

/// 首帧 CPU 尚未物化时，通过 32x16 微型 Staging 纹理（< 0.05ms）精确读取取色放大镜 `grid_w x grid_h` 像素块。
pub fn sample_loupe_patch_from_gpu(
    bounds: RectI,
    cursor_pos: (i32, i32),
    grid_w: i32,
    grid_h: i32,
) -> Option<ImageBuf> {
    if !has_active_gpu_frozen()
        || grid_w <= 0
        || grid_h <= 0
        || grid_w as u32 > LOUPE_STAGING_W
        || grid_h as u32 > LOUPE_STAGING_H
    {
        return None;
    }
    ACTIVE_GPU_FROZEN.with(|cell| {
        let slot = cell.borrow();
        let frame = slot.as_ref()?;
        let ps = frame.patch_staging.as_ref()?;
        let w = frame.virtual_bounds.width();
        let h = frame.virtual_bounds.height();
        if w <= 0 || h <= 0 {
            return None;
        }
        let cx = cursor_pos.0 - bounds.left;
        let cy = cursor_pos.1 - bounds.top;
        let half_x = grid_w / 2;
        let half_y = grid_h / 2;

        let want_l = cx - half_x;
        let want_t = cy - half_y;
        let want_r = want_l + grid_w;
        let want_b = want_t + grid_h;

        let cl = want_l.clamp(0, w - 1);
        let ct = want_t.clamp(0, h - 1);
        let cr = want_r.clamp(cl + 1, w);
        let cb = want_b.clamp(ct + 1, h);
        let cw = (cr - cl) as u32;
        let ch = (cb - ct) as u32;

        let src_res: ID3D11Resource = frame.texture.cast().ok()?;
        let dst_res: ID3D11Resource = ps.cast().ok()?;
        let src_box = D3D11_BOX {
            left: cl as u32,
            top: ct as u32,
            front: 0,
            right: cr as u32,
            bottom: cb as u32,
            back: 1,
        };
        unsafe {
            frame
                .context
                .CopySubresourceRegion(&dst_res, 0, 0, 0, 0, &src_res, 0, Some(&src_box));
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { frame.context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
            || mapped.pData.is_null()
        {
            return None;
        }
        let mut out = ImageBuf::new_zeroed(grid_w as u32, grid_h as u32, PixelFormat::Bgra8Premul)?;
        let pitch = mapped.RowPitch as usize;
        let raw_ptr = mapped.pData as *const u8;
        for gy in 0..grid_h {
            let sy = want_t + gy;
            let dst_row = out.row_mut(gy as u32);
            for gx in 0..grid_w {
                let sx = want_l + gx;
                let off = (gx as usize) * 4;
                if sx >= cl && sx < cr && sy >= ct && sy < cb {
                    let rx = (sx - cl) as usize;
                    let ry = (sy - ct) as usize;
                    if (rx as u32) < cw && (ry as u32) < ch {
                        let px = unsafe {
                            std::slice::from_raw_parts(raw_ptr.add(ry * pitch + rx * 4), 4)
                        };
                        dst_row[off] = px[0];
                        dst_row[off + 1] = px[1];
                        dst_row[off + 2] = px[2];
                        dst_row[off + 3] = 255;
                        continue;
                    }
                }
                dst_row[off] = 0;
                dst_row[off + 1] = 0;
                dst_row[off + 2] = 0;
                dst_row[off + 3] = 255;
            }
        }
        unsafe { frame.context.Unmap(&dst_res, 0) };
        Some(out)
    })
}

/// 首帧 CPU 尚未物化时，通过微型 Staging 纹理精确读取单像素 BGRA（< 0.03ms）。
pub fn sample_pixel_from_gpu(bounds: RectI, pt: (i32, i32)) -> Option<[u8; 4]> {
    if !has_active_gpu_frozen() {
        return None;
    }
    ACTIVE_GPU_FROZEN.with(|cell| {
        let slot = cell.borrow();
        let frame = slot.as_ref()?;
        let ps = frame.patch_staging.as_ref()?;
        let w = frame.virtual_bounds.width();
        let h = frame.virtual_bounds.height();
        if w <= 0 || h <= 0 {
            return None;
        }
        let lx = (pt.0 - bounds.left).clamp(0, w - 1) as u32;
        let ly = (pt.1 - bounds.top).clamp(0, h - 1) as u32;
        let src_res: ID3D11Resource = frame.texture.cast().ok()?;
        let dst_res: ID3D11Resource = ps.cast().ok()?;
        let src_box = D3D11_BOX {
            left: lx,
            top: ly,
            front: 0,
            right: lx + 1,
            bottom: ly + 1,
            back: 1,
        };
        unsafe {
            frame
                .context
                .CopySubresourceRegion(&dst_res, 0, 0, 0, 0, &src_res, 0, Some(&src_box));
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { frame.context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
            || mapped.pData.is_null()
        {
            return None;
        }
        let mut px = unsafe { *(mapped.pData as *const [u8; 4]) };
        unsafe { frame.context.Unmap(&dst_res, 0) };
        px[3] = 255;
        Some(px)
    })
}

/// 将当前 GPU 显存内的冻屏纹理一次性回读为 CPU `ImageBuf` (`Bgra8Premul`)，完成后立即释放临时 Staging 纹理。
pub fn materialize_active_gpu_to_image_buf() -> Option<ImageBuf> {
    if !has_active_gpu_frozen() {
        return None;
    }
    ACTIVE_GPU_FROZEN.with(|cell| {
        let slot = cell.borrow();
        let frame = slot.as_ref()?;
        let started = Instant::now();
        let w = frame.virtual_bounds.width() as u32;
        let h = frame.virtual_bounds.height() as u32;
        if w == 0 || h == 0 {
            return None;
        }
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging_opt: Option<ID3D11Texture2D> = None;
        unsafe {
            frame
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))
                .ok()?;
        }
        let staging = staging_opt?;
        let src_res: ID3D11Resource = frame.texture.cast().ok()?;
        let dst_res: ID3D11Resource = staging.cast().ok()?;
        unsafe {
            frame.context.CopyResource(&dst_res, &src_res);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { frame.context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
            || mapped.pData.is_null()
        {
            return None;
        }
        let row_bytes = (w as usize).checked_mul(4)?;
        let pitch = mapped.RowPitch as usize;
        if pitch < row_bytes {
            unsafe { frame.context.Unmap(&dst_res, 0) };
            return None;
        }
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Premul)?;
        let src_ptr = mapped.pData as *const u8;
        if pitch == row_bytes {
            let total = row_bytes * (h as usize);
            let src_slice = unsafe { std::slice::from_raw_parts(src_ptr, total) };
            img.as_bytes_mut().copy_from_slice(src_slice);
        } else {
            for y in 0..h as usize {
                let srow = unsafe { std::slice::from_raw_parts(src_ptr.add(y * pitch), row_bytes) };
                img.row_mut(y as u32).copy_from_slice(srow);
            }
        }
        unsafe { frame.context.Unmap(&dst_res, 0) };

        t3k_info!(
            "[PERF] CaptureGpuFreeze: deferred CPU materialize {}x{} completed in {:.2} ms",
            w,
            h,
            started.elapsed().as_secs_f64() * 1000.0
        );
        Some(img)
    })
}

/// 确保当前截图会话的 `ov.frozen_canvas` 已物化到 CPU（已有则 0 开销返回；按需供导出/OCR/翻译/吸色/边缘检测调用）。
pub fn ensure_capture_frozen_cpu_materialized(ov: &mut CaptureOverlayMultiMonitor) -> bool {
    if ov.frozen_canvas.is_some() {
        return true;
    }
    if !has_active_gpu_frozen() {
        return false;
    }
    if let Some(img) = materialize_active_gpu_to_image_buf() {
        let arc = Arc::new(img);
        ov.frozen_canvas = Some(Arc::clone(&arc));
        ov.detector.set_frozen_screen(Some(arc));
        return true;
    }
    false
}

/// 统一截图会话冻屏结果（自动优选 DXGI 显存零拷贝，失败无感回退单 DIB 零多余拷贝 GDI / HDR 管线）。
pub struct SessionFreezeResult {
    pub canvas: Option<ImageBuf>,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    pub used_gpu_zero_copy: bool,
    pub backend_label: &'static str,
    pub freeze_ms: f64,
}

pub fn capture_frozen_for_session(
    is_recording: bool,
    full_bounds: RectI,
    topology: &MonitorTopologySnapshot,
) -> SessionFreezeResult {
    let started = Instant::now();
    clear_active_gpu_frozen();
    if is_recording {
        return SessionFreezeResult {
            canvas: None,
            hdr_displays: Vec::new(),
            used_gpu_zero_copy: false,
            backend_label: "recording_live_passthrough",
            freeze_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
    }

    let include_cursor = crate::capture::live_window::screen_grab::resolve_include_cursor_config();
    if let Some(gpu_out) = try_capture_gpu_zero_copy(full_bounds, topology, include_cursor) {
        return SessionFreezeResult {
            canvas: None,
            hdr_displays: gpu_out.hdr_displays,
            used_gpu_zero_copy: true,
            backend_label: "dxgi_gpu_zero_copy",
            freeze_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
    }

    let opts = crate::capture::live_window::screen_grab::ScreenFreezeOptions {
        include_cursor,
        ..Default::default()
    };
    let gdi_out = crate::capture::live_window::screen_grab::capture_frozen_virtual_desktop_with_options(
        full_bounds,
        topology,
        opts,
    );
    let backend_label = if gdi_out.used_hdr_tone_map {
        "dxgi_hdr_tonemap"
    } else {
        "gdi_single_dib"
    };
    SessionFreezeResult {
        canvas: gdi_out.canvas,
        hdr_displays: gdi_out.hdr_displays,
        used_gpu_zero_copy: false,
        backend_label,
        freeze_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

/// 纯策略：计算实时放大镜标注拖拽/悬停时是否应抑制悬停光学瞄准环（1:1 对齐 `9eec225`）。
#[inline]
pub const fn should_suppress_dynamic_magnifier_reticle(
    is_marking_or_manip: bool,
    is_adjusting_sel: bool,
    has_open_popup: bool,
    over_existing_element_or_handle: bool,
) -> bool {
    is_marking_or_manip
        || is_adjusting_sel
        || has_open_popup
        || over_existing_element_or_handle
}

/// 结合当前选区句柄与已有标注图元命中状态，判定是否抑制放大镜悬停瞄准器。
#[allow(clippy::too_many_arguments)]
pub fn resolve_suppress_dynamic_magnifier_reticle(
    active_tool: Option<t3k_capture_markup::MarkupTool>,
    is_marking_or_manip: bool,
    is_adjusting_sel: bool,
    popup_open: bool,
    hovered_handle: t3k_capture_grab::HitArea,
    elements: &[t3k_capture_markup::MarkupElement],
    cursor_pos: (i32, i32),
    dpi_scale: f32,
    selected_id: Option<u64>,
    bounds_height: i32,
) -> bool {
    let over_existing = active_tool == Some(t3k_capture_markup::MarkupTool::Magnifier)
        && !is_marking_or_manip
        && (hovered_handle != t3k_capture_grab::HitArea::None
            && hovered_handle != t3k_capture_grab::HitArea::Body
            || t3k_capture_markup::hit_test_elements_with_context(
                elements,
                t3k_capture_markup::PointI::new(cursor_pos.0, cursor_pos.1),
                (8.0 * dpi_scale.clamp(1.0, 5.0)).round() as i32,
                selected_id,
                None,
                bounds_height,
            )
            .is_some());
    should_suppress_dynamic_magnifier_reticle(
        is_marking_or_manip,
        is_adjusting_sel,
        popup_open,
        over_existing,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_cover_all_monitors_handles_single_dual_and_missing_adapter() {
        let m1 = RectI::new(0, 0, 3456, 2160);
        let m2 = RectI::new(-1920, 0, 0, 1080);
        assert!(outputs_cover_all_monitors(&[m1], &[m1]));
        assert!(outputs_cover_all_monitors(&[m1, m2], &[m1, m2]));
        assert!(!outputs_cover_all_monitors(&[m1, m2], &[m1]));
        assert!(!outputs_cover_all_monitors(&[], &[m1]));
        assert!(!outputs_cover_all_monitors(&[m1], &[]));
    }

    #[test]
    fn dynamic_magnifier_reticle_suppressed_during_drag_manip_popup_or_hover_existing() {
        assert!(!should_suppress_dynamic_magnifier_reticle(
            false, false, false, false
        ));
        assert!(should_suppress_dynamic_magnifier_reticle(
            true, false, false, false
        ));
        assert!(should_suppress_dynamic_magnifier_reticle(
            false, true, false, false
        ));
        assert!(should_suppress_dynamic_magnifier_reticle(
            false, false, true, false
        ));
        assert!(should_suppress_dynamic_magnifier_reticle(
            false, false, false, true
        ));
    }
}
