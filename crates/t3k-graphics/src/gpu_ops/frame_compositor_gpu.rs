//! 通用离屏 GPU 帧合成器 (`GpuFrameCompositor`)。
//!
//! 为录屏演播室导出、高刷画布预览、美化外壳等场景提供统一零重复分配的 D3D11 + Direct2D 1.1 显存合成管线：
//! - 复用 `SharedGpuContext` 共享硬件设备（0 冷启动 GPU DLL 预载，WARP 环境自动返回 `None` 交由 SIMD CPU 回退）；
//! - 静态背景按指纹缓存（连续数千帧只上传 1 次纹理）；
//! - 源帧同尺寸走 `CopyFromMemory` 原地刷新（0 反复创建/销毁显存对象）；
//! - 单帧显存流水线：背景 -> GPU 硬件柔和阴影 (`CLSID_D2D1GaussianBlur`) -> 高质量 ROI 裁剪缩放
//!   -> 可选定向运动模糊 (`CLSID_D2D1DirectionalBlur`) -> 圆角裁剪与内描边
//!   -> 可选 3D 透视倾斜 (`CLSID_D2D13DPerspectiveTransform`)；
//! - 支持双模式输出：`compose_to_gpu_texture`（零回读直出 `ID3D11Texture2D` 供硬件编码器）与
//!   `compose_to_image`（经可复用 Staging 纹理高速回读至 `ImageBuf`）。

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_BORDER_MODE_SOFT, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D13DPerspectiveTransform, CLSID_D2D1DirectionalBlur, CLSID_D2D1GaussianBlur,
    D2D1_3DPERSPECTIVETRANSFORM_INTERPOLATION_MODE_LINEAR,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_BORDER_MODE, D2D1_3DPERSPECTIVETRANSFORM_PROP_DEPTH,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_INTERPOLATION_MODE,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_PERSPECTIVE_ORIGIN,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION, D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION_ORIGIN,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DIRECTIONALBLUR_OPTIMIZATION_SPEED,
    D2D1_DIRECTIONALBLUR_PROP_ANGLE, D2D1_DIRECTIONALBLUR_PROP_BORDER_MODE,
    D2D1_DIRECTIONALBLUR_PROP_OPTIMIZATION, D2D1_DIRECTIONALBLUR_PROP_STANDARD_DEVIATION,
    D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_PROPERTY_TYPE_ENUM,
    D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR2, D2D1_PROPERTY_TYPE_VECTOR3,
    D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Effect, ID2D1Factory1, ID2D1Image,
    ID2D1RoundedRectangleGeometry,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::gpu_context::SharedGpuContext;
use crate::gpu_ops::is_hardware_gpu_ops_allowed;
use crate::image_buf::{ImageBuf, PixelFormat};

/// 纯通用 GPU 帧合成几何与光学参数契约（零业务依赖）。
#[derive(Debug, Clone, Copy)]
pub struct GpuFrameComposeRequest {
    /// 目标画布宽（像素）。
    pub canvas_w: u32,
    /// 目标画布高（像素）。
    pub canvas_h: u32,
    /// 画面卡片落在画布上的 X 坐标。
    pub inner_x: f32,
    /// 画面卡片落在画布上的 Y 坐标。
    pub inner_y: f32,
    /// 画面卡片宽（像素）。
    pub inner_w: f32,
    /// 画面卡片高（像素）。
    pub inner_h: f32,
    /// 源帧裁剪区 X（像素）。
    pub crop_x: f32,
    /// 源帧裁剪区 Y（像素）。
    pub crop_y: f32,
    /// 源帧裁剪区宽（像素）。
    pub crop_w: f32,
    /// 源帧裁剪区高（像素）。
    pub crop_h: f32,
    /// 圆角半径（像素）。
    pub corner_radius: f32,
    /// 内描边宽度（像素，0 表示无描边）。
    pub border_width: f32,
    /// 内描边颜色（BGRA Straight）。
    pub border_bgra: [u8; 4],
    /// 阴影扩散半径（像素，0 表示无阴影）。
    pub shadow_spread: f32,
    /// 阴影垂直偏移（像素）。
    pub shadow_y_off: f32,
    /// 阴影峰值透明度 `[0.0, 1.0]`。
    pub shadow_alpha: f32,
    /// 3D 透视偏航角（度，绕 Y 轴，0 为平面直绘）。
    pub yaw_deg: f32,
    /// 3D 透视俯仰角（度，绕 X 轴，0 为平面直绘）。
    pub pitch_deg: f32,
    /// 水平运动速度（像素/帧，用于定向运动模糊）。
    pub motion_blur_vx: f32,
    /// 垂直运动速度（像素/帧，用于定向运动模糊）。
    pub motion_blur_vy: f32,
    /// 运动模糊强度倍率（0 关闭）。
    pub motion_blur_strength: f32,
}

impl Default for GpuFrameComposeRequest {
    fn default() -> Self {
        Self {
            canvas_w: 1920,
            canvas_h: 1080,
            inner_x: 0.0,
            inner_y: 0.0,
            inner_w: 1920.0,
            inner_h: 1080.0,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: 1920.0,
            crop_h: 1080.0,
            corner_radius: 0.0,
            border_width: 0.0,
            border_bgra: [255, 255, 255, 0],
            shadow_spread: 0.0,
            shadow_y_off: 0.0,
            shadow_alpha: 0.0,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            motion_blur_vx: 0.0,
            motion_blur_vy: 0.0,
            motion_blur_strength: 0.0,
        }
    }
}

/// 可复用通用离屏 GPU 帧合成器。
pub struct GpuFrameCompositor {
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    d2d_factory: ID2D1Factory1,
    d2d_dc: ID2D1DeviceContext,

    // 可复用画布产物资源（仅画布尺寸变更时重建）
    canvas_w: u32,
    canvas_h: u32,
    output_tex: Option<ID3D11Texture2D>,
    output_target: Option<ID2D1Bitmap1>,
    staging_tex: Option<ID3D11Texture2D>,

    // 静态背景显存缓存（按尺寸 + 采样指纹命中跳过上传）
    bg_bitmap: Option<ID2D1Bitmap1>,
    bg_w: u32,
    bg_h: u32,
    bg_fingerprint: u64,

    // 源帧纹理（同尺寸走 CopyFromMemory 原地更新零分配）
    src_bitmap: Option<ID2D1Bitmap1>,
    src_w: u32,
    src_h: u32,

    // 可复用 Direct2D Effects（避免每帧 COM 创建）
    blur_fx: Option<ID2D1Effect>,
    dir_blur_fx: Option<ID2D1Effect>,
    persp_fx: Option<ID2D1Effect>,
}

impl GpuFrameCompositor {
    /// 尝试基于进程共享硬件 GPU 创建离屏帧合成器。
    ///
    /// 若当前为 WARP 软件光栅或无可用硬件设备，立即返回 `None`，由调用方回退至 SIMD CPU 管线。
    pub fn try_new() -> Option<Self> {
        if !is_hardware_gpu_ops_allowed() {
            return None;
        }
        let shared = SharedGpuContext::global();
        let d2d_factory = shared.acquire_d2d_factory().ok()?;
        let bundle = shared.acquire_d2d_device().ok()?;
        if bundle.is_warp() {
            return None;
        }
        let d2d_dc = unsafe {
            bundle
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .ok()?
        };
        let blur_fx = unsafe { d2d_dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok() };
        let dir_blur_fx = unsafe { d2d_dc.CreateEffect(&CLSID_D2D1DirectionalBlur).ok() };
        let persp_fx = unsafe { d2d_dc.CreateEffect(&CLSID_D2D13DPerspectiveTransform).ok() };

        Some(Self {
            d3d_device: bundle.d3d_device,
            d3d_context: bundle.d3d_context,
            d2d_factory,
            d2d_dc,
            canvas_w: 0,
            canvas_h: 0,
            output_tex: None,
            output_target: None,
            staging_tex: None,
            bg_bitmap: None,
            bg_w: 0,
            bg_h: 0,
            bg_fingerprint: 0,
            src_bitmap: None,
            src_w: 0,
            src_h: 0,
            blur_fx,
            dir_blur_fx,
            persp_fx,
        })
    }

    /// 冷路径立即释放全部显存缓冲与临时纹理，归零 VRAM 占用。
    pub fn release_gpu_memory(&mut self) {
        unsafe {
            self.d2d_dc.SetTarget(None);
        }
        self.output_target = None;
        self.output_tex = None;
        self.staging_tex = None;
        self.bg_bitmap = None;
        self.src_bitmap = None;
        self.canvas_w = 0;
        self.canvas_h = 0;
        self.bg_w = 0;
        self.bg_h = 0;
        self.bg_fingerprint = 0;
        self.src_w = 0;
        self.src_h = 0;
    }

    /// 在纯显存内完成单帧合成并返回输出 `ID3D11Texture2D` 引用（零 CPU 回读）。
    pub fn compose_to_gpu_texture(
        &mut self,
        bg: &ImageBuf,
        src: &ImageBuf,
        req: &GpuFrameComposeRequest,
    ) -> Option<&ID3D11Texture2D> {
        if req.canvas_w < 2
            || req.canvas_h < 2
            || req.inner_w < 1.0
            || req.inner_h < 1.0
            || src.width() < 2
            || src.height() < 2
        {
            return None;
        }
        self.ensure_canvas_targets(req.canvas_w, req.canvas_h)?;
        self.ensure_bg_bitmap(bg)?;
        self.upload_src_frame(src)?;

        let target = self.output_target.as_ref()?.clone();
        let bg_bmp = self.bg_bitmap.as_ref()?.clone();
        let src_bmp = self.src_bitmap.as_ref()?.clone();

        let dc = &self.d2d_dc;
        let canvas_rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: req.canvas_w as f32,
            bottom: req.canvas_h as f32,
        };

        let card_rc = D2D_RECT_F {
            left: req.inner_x,
            top: req.inner_y,
            right: req.inner_x + req.inner_w,
            bottom: req.inner_y + req.inner_h,
        };
        let src_crop = D2D_RECT_F {
            left: req.crop_x.clamp(0.0, src.width() as f32 - 1.0),
            top: req.crop_y.clamp(0.0, src.height() as f32 - 1.0),
            right: (req.crop_x + req.crop_w).clamp(1.0, src.width() as f32),
            bottom: (req.crop_y + req.crop_h).clamp(1.0, src.height() as f32),
        };
        let radius = req
            .corner_radius
            .clamp(0.0, (req.inner_w.min(req.inner_h)) * 0.5);

        let has_3d = req.yaw_deg.abs() > 0.15 || req.pitch_deg.abs() > 0.15;
        let speed = req.motion_blur_vx.hypot(req.motion_blur_vy);
        let has_motion_blur = req.motion_blur_strength > 0.02 && speed > 1.5;

        // 若启用 3D 透视或定向运动模糊，先把卡片（圆角裁剪+描边）渲染到兼容离屏纹理，再用硬件 Effect 贴入主画布
        let card_bmp_for_fx: Option<ID2D1Bitmap1> = if has_3d || has_motion_blur {
            self.render_card_offscreen(&src_bmp, src_crop, req.inner_w, req.inner_h, radius, req)
        } else {
            None
        };

        // 若启用软阴影，先构建柔和投影位图（GPU 高斯模糊圆角黑影）
        let shadow_bmp_and_pad: Option<(ID2D1Bitmap1, f32)> =
            if req.shadow_spread > 0.5 && req.shadow_alpha > 0.01 {
                self.render_soft_shadow_offscreen(
                    req.inner_w,
                    req.inner_h,
                    radius,
                    req.shadow_spread,
                    req.shadow_alpha,
                )
            } else {
                None
            };

        unsafe {
            dc.SetTarget(&target);
            dc.BeginDraw();
            dc.SetTransform(&Matrix3x2::identity());

            // 1. 背景层（缓存纹理零上传直绘）
            dc.DrawBitmap(
                &bg_bmp,
                Some(&canvas_rc),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );

            // 2. 硬件软阴影层
            if let Some((shadow_bmp, pad)) = &shadow_bmp_and_pad {
                let s_rc = D2D_RECT_F {
                    left: req.inner_x - *pad,
                    top: req.inner_y + req.shadow_y_off - *pad,
                    right: req.inner_x + req.inner_w + *pad,
                    bottom: req.inner_y + req.shadow_y_off + req.inner_h + *pad,
                };
                dc.DrawBitmap(
                    shadow_bmp,
                    Some(&s_rc),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }

            // 3. 前景画面卡片（直绘 2D 零中间层 或 GPU 定向模糊/3D 透视 Effect 管线）
            if let Some(card_bmp) = card_bmp_for_fx {
                let mut cur_img: ID2D1Image = card_bmp.cast().ok()?;

                if has_motion_blur && let Some(dir_fx) = &self.dir_blur_fx {
                    let std_dev = (speed * req.motion_blur_strength * 0.28).clamp(0.4, 18.0);
                    let angle_deg = req.motion_blur_vy.atan2(req.motion_blur_vx).to_degrees();
                    let opt = D2D1_DIRECTIONALBLUR_OPTIMIZATION_SPEED.0 as u32;
                    let border = D2D1_BORDER_MODE_SOFT.0 as u32;
                    dir_fx.SetInput(0, &cur_img, true);
                    let _ = dir_fx.SetValue(
                        D2D1_DIRECTIONALBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &std_dev.to_ne_bytes(),
                    );
                    let _ = dir_fx.SetValue(
                        D2D1_DIRECTIONALBLUR_PROP_ANGLE.0 as u32,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &angle_deg.to_ne_bytes(),
                    );
                    let _ = dir_fx.SetValue(
                        D2D1_DIRECTIONALBLUR_PROP_OPTIMIZATION.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &opt.to_ne_bytes(),
                    );
                    let _ = dir_fx.SetValue(
                        D2D1_DIRECTIONALBLUR_PROP_BORDER_MODE.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &border.to_ne_bytes(),
                    );
                    if let Ok(out) = dir_fx.GetOutput() {
                        cur_img = out;
                    }
                }

                if has_3d && let Some(persp_fx) = &self.persp_fx {
                    let cx = req.inner_w * 0.5;
                    let cy = req.inner_h * 0.5;
                    let depth = req.inner_w.max(req.inner_h) * 2.4;
                    let origin2 = f32_pair_bytes(cx, cy);
                    let rot_origin3 = f32_triple_bytes(cx, cy, 0.0);
                    let rot3 = f32_triple_bytes(-req.pitch_deg, req.yaw_deg, 0.0);
                    let interp = D2D1_3DPERSPECTIVETRANSFORM_INTERPOLATION_MODE_LINEAR.0 as u32;
                    let border = D2D1_BORDER_MODE_SOFT.0 as u32;
                    persp_fx.SetInput(0, &cur_img, true);
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_INTERPOLATION_MODE.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &interp.to_ne_bytes(),
                    );
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_BORDER_MODE.0 as u32,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &border.to_ne_bytes(),
                    );
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_DEPTH.0 as u32,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &depth.to_ne_bytes(),
                    );
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_PERSPECTIVE_ORIGIN.0 as u32,
                        D2D1_PROPERTY_TYPE_VECTOR2,
                        &origin2,
                    );
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION_ORIGIN.0 as u32,
                        D2D1_PROPERTY_TYPE_VECTOR3,
                        &rot_origin3,
                    );
                    let _ = persp_fx.SetValue(
                        D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION.0 as u32,
                        D2D1_PROPERTY_TYPE_VECTOR3,
                        &rot3,
                    );
                    if let Ok(out) = persp_fx.GetOutput() {
                        cur_img = out;
                    }
                }

                let offset = Vector2 {
                    x: req.inner_x,
                    y: req.inner_y,
                };
                dc.DrawImage(
                    &cur_img,
                    Some(&offset),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
            } else {
                // 2D 快速路径：高质量三次采样 + 圆角几何裁剪 + 内描边
                let pushed_layer = if radius > 0.5 {
                    if let Ok(geo) = self.create_rounded_rect_geometry(card_rc, radius) {
                        let params = D2D1_LAYER_PARAMETERS1 {
                            contentBounds: card_rc,
                            geometricMask: ManuallyDrop::new(Some(geo.into())),
                            maskAntialiasMode: windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: 1.0,
                            opacityBrush: ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                        };
                        dc.PushLayer(&params, None);
                        // PushLayer 消费完毕后安全释放 ManuallyDrop 内的 COM 引用
                        let _ = ManuallyDrop::into_inner(params.geometricMask);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };

                dc.DrawBitmap(
                    &src_bmp,
                    Some(&card_rc),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    Some(&src_crop),
                    None,
                );

                if pushed_layer {
                    dc.PopLayer();
                }

                self.draw_card_border(dc, card_rc, radius, req);
            }

            if dc.EndDraw(None, None).is_err() {
                return None;
            }
            dc.SetTarget(None);
        }

        self.output_tex.as_ref()
    }

    /// 合成单帧并经可复用 Staging 纹理高速回读至 `out`（BGRA8 Straight，供叠加矢量光标或软件编码）。
    pub fn compose_to_image(
        &mut self,
        bg: &ImageBuf,
        src: &ImageBuf,
        req: &GpuFrameComposeRequest,
        out: &mut ImageBuf,
    ) -> bool {
        if out.width() != req.canvas_w
            || out.height() != req.canvas_h
            || out.format() != PixelFormat::Bgra8Straight
        {
            return false;
        }
        if self.compose_to_gpu_texture(bg, src, req).is_none() {
            return false;
        }
        let (Some(out_tex), Some(staging)) = (&self.output_tex, &self.staging_tex) else {
            return false;
        };

        unsafe {
            self.d3d_context.CopyResource(staging, out_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self
                .d3d_context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .is_err()
            {
                return false;
            }
            let src_pitch = mapped.RowPitch as usize;
            let row_bytes = (req.canvas_w as usize) * 4;
            let src_base = mapped.pData as *const u8;
            if !src_base.is_null() && src_pitch >= row_bytes {
                for y in 0..req.canvas_h {
                    let srow = std::slice::from_raw_parts(
                        src_base.add((y as usize) * src_pitch),
                        row_bytes,
                    );
                    let drow = out.row_mut(y);
                    drow[..row_bytes].copy_from_slice(srow);
                }
            }
            self.d3d_context.Unmap(staging, 0);
        }
        true
    }

    // ── 内部资源缓存与离屏子管线 ──────────────────────────────────────────────

    fn ensure_canvas_targets(&mut self, w: u32, h: u32) -> Option<()> {
        if self.canvas_w == w
            && self.canvas_h == h
            && self.output_tex.is_some()
            && self.output_target.is_some()
            && self.staging_tex.is_some()
        {
            return Some(());
        }
        self.output_target = None;
        self.output_tex = None;
        self.staging_tex = None;

        let rt_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut out_tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&rt_desc, None, Some(&mut out_tex))
                .ok()?;
        }
        let out_tex = out_tex?;

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..rt_desc
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe {
            self.d3d_device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .ok()?;
        }
        let staging = staging?;

        let dxgi_surface: IDXGISurface = out_tex.cast().ok()?;
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let out_target = unsafe {
            self.d2d_dc
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))
                .ok()?
        };

        self.canvas_w = w;
        self.canvas_h = h;
        self.output_tex = Some(out_tex);
        self.output_target = Some(out_target);
        self.staging_tex = Some(staging);
        Some(())
    }

    fn ensure_bg_bitmap(&mut self, bg: &ImageBuf) -> Option<()> {
        let fp = fast_image_fingerprint(bg);
        if self.bg_bitmap.is_some()
            && self.bg_w == bg.width()
            && self.bg_h == bg.height()
            && self.bg_fingerprint == fp
        {
            return Some(());
        }
        let tight = if bg.format() == PixelFormat::Bgra8Straight && bg.is_tight() {
            bg.clone()
        } else {
            bg.convert_to(PixelFormat::Bgra8Straight)
        };
        create_or_update_bitmap(
            &self.d2d_dc,
            &mut self.bg_bitmap,
            &mut self.bg_w,
            &mut self.bg_h,
            &tight,
            D2D1_ALPHA_MODE_IGNORE,
        )?;
        self.bg_fingerprint = fp;
        Some(())
    }

    fn upload_src_frame(&mut self, src: &ImageBuf) -> Option<()> {
        if src.format() == PixelFormat::Bgra8Straight && src.is_tight() {
            create_or_update_bitmap(
                &self.d2d_dc,
                &mut self.src_bitmap,
                &mut self.src_w,
                &mut self.src_h,
                src,
                D2D1_ALPHA_MODE_IGNORE,
            )?;
        } else {
            let tight = src.convert_to(PixelFormat::Bgra8Straight);
            create_or_update_bitmap(
                &self.d2d_dc,
                &mut self.src_bitmap,
                &mut self.src_w,
                &mut self.src_h,
                &tight,
                D2D1_ALPHA_MODE_IGNORE,
            )?;
        }
        Some(())
    }

    fn create_rounded_rect_geometry(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
    ) -> windows::core::Result<ID2D1RoundedRectangleGeometry> {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.d2d_factory.CreateRoundedRectangleGeometry(&rr) }
    }

    fn draw_card_border(
        &self,
        dc: &ID2D1DeviceContext,
        card_rc: D2D_RECT_F,
        radius: f32,
        req: &GpuFrameComposeRequest,
    ) {
        if req.border_width <= 0.1 || req.border_bgra[3] == 0 {
            return;
        }
        let color = D2D1_COLOR_F {
            r: req.border_bgra[2] as f32 / 255.0,
            g: req.border_bgra[1] as f32 / 255.0,
            b: req.border_bgra[0] as f32 / 255.0,
            a: req.border_bgra[3] as f32 / 255.0,
        };
        let inset = req.border_width * 0.5;
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: card_rc.left + inset,
                top: card_rc.top + inset,
                right: card_rc.right - inset,
                bottom: card_rc.bottom - inset,
            },
            radiusX: (radius - inset).max(0.0),
            radiusY: (radius - inset).max(0.0),
        };
        unsafe {
            if let Ok(br) = dc.CreateSolidColorBrush(&color, None) {
                dc.DrawRoundedRectangle(&rr, &br, req.border_width, None);
            }
        }
    }

    fn render_card_offscreen(
        &self,
        src_bmp: &ID2D1Bitmap1,
        src_crop: D2D_RECT_F,
        w: f32,
        h: f32,
        radius: f32,
        req: &GpuFrameComposeRequest,
    ) -> Option<ID2D1Bitmap1> {
        let iw = (w.round() as u32).max(2);
        let ih = (h.round() as u32).max(2);
        let pf = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let sz_f = D2D_SIZE_F {
            width: iw as f32,
            height: ih as f32,
        };
        let sz_u = D2D_SIZE_U {
            width: iw,
            height: ih,
        };
        let compat = unsafe {
            self.d2d_dc
                .CreateCompatibleRenderTarget(
                    Some(&sz_f),
                    Some(&sz_u),
                    Some(&pf),
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
                .ok()?
        };
        let dc: ID2D1DeviceContext = compat.cast().ok()?;
        let rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: iw as f32,
            bottom: ih as f32,
        };
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let pushed = if radius > 0.5 {
                if let Ok(geo) = self.create_rounded_rect_geometry(rc, radius) {
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: rc,
                        geometricMask: ManuallyDrop::new(Some(geo.into())),
                        maskAntialiasMode:
                            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    dc.PushLayer(&params, None);
                    let _ = ManuallyDrop::into_inner(params.geometricMask);
                    true
                } else {
                    false
                }
            } else {
                false
            };

            dc.DrawBitmap(
                src_bmp,
                Some(&rc),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                Some(&src_crop),
                None,
            );
            if pushed {
                dc.PopLayer();
            }
            self.draw_card_border(&dc, rc, radius, req);
            if dc.EndDraw(None, None).is_err() {
                return None;
            }
            let bmp = compat.GetBitmap().ok()?;
            bmp.cast::<ID2D1Bitmap1>().ok()
        }
    }

    fn render_soft_shadow_offscreen(
        &self,
        w: f32,
        h: f32,
        radius: f32,
        spread: f32,
        alpha: f32,
    ) -> Option<(ID2D1Bitmap1, f32)> {
        let blur_fx = self.blur_fx.as_ref()?;
        let pad = (spread * 1.6).ceil().clamp(4.0, 128.0);
        let tw = ((w + pad * 2.0).round() as u32).max(4);
        let th = ((h + pad * 2.0).round() as u32).max(4);
        // 降采样到 1/2 网格渲染软阴影（阴影低频无锐边，降半分辨率提速 4 倍且观感等价）
        let scale = if tw.max(th) > 640 { 0.5f32 } else { 1.0f32 };
        let sw = ((tw as f32 * scale).round() as u32).max(4);
        let sh = ((th as f32 * scale).round() as u32).max(4);
        let pf = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let sz_f = D2D_SIZE_F {
            width: sw as f32,
            height: sh as f32,
        };
        let sz_u = D2D_SIZE_U {
            width: sw,
            height: sh,
        };

        let mask_rt = unsafe {
            self.d2d_dc
                .CreateCompatibleRenderTarget(
                    Some(&sz_f),
                    Some(&sz_u),
                    Some(&pf),
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
                .ok()?
        };
        let black = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: alpha.clamp(0.0, 0.92),
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: pad * scale,
                top: pad * scale,
                right: (pad + w) * scale,
                bottom: (pad + h) * scale,
            },
            radiusX: radius * scale,
            radiusY: radius * scale,
        };
        let mask_bmp = unsafe {
            let br = mask_rt.CreateSolidColorBrush(&black, None).ok()?;
            mask_rt.BeginDraw();
            mask_rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            mask_rt.FillRoundedRectangle(&rr, &br);
            if mask_rt.EndDraw(None, None).is_err() {
                return None;
            }
            mask_rt.GetBitmap().ok()?
        };

        let out_rt = unsafe {
            self.d2d_dc
                .CreateCompatibleRenderTarget(
                    Some(&sz_f),
                    Some(&sz_u),
                    Some(&pf),
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
                .ok()?
        };
        let out_dc: ID2D1DeviceContext = out_rt.cast().ok()?;
        let mask_img: ID2D1Image = mask_bmp.cast().ok()?;
        let sigma = (spread * 0.42 * scale).clamp(1.0, 32.0);
        let opt = D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED.0 as u32;
        let border = D2D1_BORDER_MODE_SOFT.0 as u32;
        unsafe {
            blur_fx.SetInput(0, &mask_img, true);
            let _ = blur_fx.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            );
            let _ = blur_fx.SetValue(
                D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &opt.to_ne_bytes(),
            );
            let _ = blur_fx.SetValue(
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &border.to_ne_bytes(),
            );
            let blurred_img = blur_fx.GetOutput().ok()?;
            out_dc.BeginDraw();
            out_dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            out_dc.DrawImage(
                &blurred_img,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            if out_dc.EndDraw(None, None).is_err() {
                return None;
            }
            let out_bmp = out_rt.GetBitmap().ok()?;
            Some((out_bmp.cast::<ID2D1Bitmap1>().ok()?, pad))
        }
    }
}

impl Drop for GpuFrameCompositor {
    fn drop(&mut self) {
        self.release_gpu_memory();
    }
}

#[inline]
fn create_or_update_bitmap(
    d2d_dc: &ID2D1DeviceContext,
    slot: &mut Option<ID2D1Bitmap1>,
    cached_w: &mut u32,
    cached_h: &mut u32,
    img: &ImageBuf,
    alpha_mode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE,
) -> Option<()> {
    let w = img.width();
    let h = img.height();
    if let Some(bmp) = slot.as_ref()
        && *cached_w == w
        && *cached_h == h
    {
        unsafe {
            bmp.CopyFromMemory(
                None,
                img.as_bytes().as_ptr().cast(),
                img.stride() as u32,
            )
            .ok()?;
        }
        return Some(());
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: alpha_mode,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        colorContext: ManuallyDrop::new(None),
    };
    let sz = D2D_SIZE_U {
        width: w,
        height: h,
    };
    let bmp = unsafe {
        d2d_dc
            .CreateBitmap(
                sz,
                Some(img.as_bytes().as_ptr().cast()),
                img.stride() as u32,
                &props,
            )
            .ok()?
    };
    *slot = Some(bmp);
    *cached_w = w;
    *cached_h = h;
    Some(())
}

#[inline]
fn f32_pair_bytes(a: f32, b: f32) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0..4].copy_from_slice(&a.to_ne_bytes());
    out[4..8].copy_from_slice(&b.to_ne_bytes());
    out
}

#[inline]
fn f32_triple_bytes(a: f32, b: f32, c: f32) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&a.to_ne_bytes());
    out[4..8].copy_from_slice(&b.to_ne_bytes());
    out[8..12].copy_from_slice(&c.to_ne_bytes());
    out
}

/// 快速内容采样指纹（用于静态背景纹理零重复上传判定）。
fn fast_image_fingerprint(img: &ImageBuf) -> u64 {
    let bytes = img.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |acc: &mut u64, v: u64| {
        *acc ^= v;
        *acc = acc.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(&mut h, img.width() as u64);
    mix(&mut h, img.height() as u64);
    mix(&mut h, img.stride() as u64);
    if !bytes.is_empty() {
        let samples = 64usize;
        let step = (bytes.len() / samples).max(1);
        let mut i = 0usize;
        while i + 8 <= bytes.len() {
            let chunk = u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
            mix(&mut h, chunk);
            i += step;
        }
        mix(&mut h, bytes[bytes.len() - 1] as u64);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_frame_compositor_renders_card_shadow_and_3d_perspective_when_hardware_available() {
        let Some(mut comp) = GpuFrameCompositor::try_new() else {
            // 无独显或 WARP 仿真环境下允许自动跳过（由 SIMD CPU 兜底）
            return;
        };

        let bg =
            ImageBuf::filled_bgra(640, 360, PixelFormat::Bgra8Straight, [40, 30, 25, 255]).unwrap();
        let src =
            ImageBuf::filled_bgra(320, 180, PixelFormat::Bgra8Straight, [20, 200, 240, 255])
                .unwrap();
        let mut out = ImageBuf::new_zeroed(640, 360, PixelFormat::Bgra8Straight).unwrap();

        let req = GpuFrameComposeRequest {
            canvas_w: 640,
            canvas_h: 360,
            inner_x: 100.0,
            inner_y: 60.0,
            inner_w: 440.0,
            inner_h: 240.0,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: 320.0,
            crop_h: 180.0,
            corner_radius: 16.0,
            border_width: 2.0,
            border_bgra: [255, 255, 255, 180],
            shadow_spread: 18.0,
            shadow_y_off: 10.0,
            shadow_alpha: 0.45,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            motion_blur_vx: 0.0,
            motion_blur_vy: 0.0,
            motion_blur_strength: 0.0,
        };
        assert!(comp.compose_to_image(&bg, &src, &req, &mut out));

        // 卡片中心应接近源画面暖黄色 [20, 200, 240]
        let center = &out.row(180)[320 * 4..320 * 4 + 4];
        assert!(center[2] > 210 && center[1] > 180 && center[0] < 45, "center={center:?}");
        // 左上角远离卡片与阴影处应保留背景深色
        let corner = &out.row(4)[4 * 4..4 * 4 + 4];
        assert!((corner[0] as i32 - 40).abs() <= 2 && (corner[2] as i32 - 25).abs() <= 2);

        // 验证 3D 透视 + 运动模糊分支同样能无报错产出有效画面
        let req_3d = GpuFrameComposeRequest {
            yaw_deg: 6.0,
            pitch_deg: -4.0,
            motion_blur_vx: 14.0,
            motion_blur_vy: 4.0,
            motion_blur_strength: 0.5,
            ..req
        };
        assert!(comp.compose_to_image(&bg, &src, &req_3d, &mut out));
        let center_3d = &out.row(180)[320 * 4..320 * 4 + 4];
        assert!(center_3d[2] > 150, "center_3d={center_3d:?}");

        comp.release_gpu_memory();
    }
}
