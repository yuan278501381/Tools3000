//! Tools3000 通用视觉算子引擎 Release 实机基准测试 (`vision_ops_bench`)。
//!
//! 覆盖 CPU SIMD + GPU 零回读全套视觉热点（全真高分帧、本机 Release 实测毫秒数）：
//! 1~6. 与优化前同口径的 CPU SIMD 缩放、模糊与毛玻璃背板；
//! 7. GPU 硬件毛玻璃背板（Direct2D `GaussianBlur + 5x4 ColorMatrix` 零 CPU 回读）；
//! 8~10. GPU 通用离屏帧合成器（1080p 2D 零回读、2D 含 Staging 回读、3D 透视+运动模糊）；
//! 11~12. 长截图 ZNCC 1D 行点积与 VFR 静态帧检测 SIMD 热点。

use std::hint::black_box;
use std::time::Instant;

use t3k_graphics::gpu_ops::{
    GpuFrameComposeRequest, GpuFrameCompositor, build_frosted_backdrop_from_bitmap_gpu,
};
use t3k_graphics::ops::{
    detect_simd_backend, dot_u8_f32_simd, frames_nearly_identical_simd,
    render_rounded_rect_shadow_bgra, resize_crop_region_simd,
};
use t3k_graphics::{
    BACKDROP_MAX_LONG_EDGE, BackdropPreset, ImageBuf, PixelFormat, SharedGpuContext,
    build_frosted_backdrop, gaussian_blur_separable, resize_area, resize_bilinear,
    upload_backdrop_bitmap,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

fn make_synthetic_frame(w: u32, h: u32) -> ImageBuf {
    let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..h {
        let row = img.row_mut(y);
        for x in 0..w {
            let off = (x as usize) * 4;
            let mut z = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
            z = (z ^ (z >> 16)).wrapping_mul(0x7FEB_352D);
            row[off] = (z & 0xFF) as u8;
            row[off + 1] = ((z >> 8) & 0xFF) as u8;
            row[off + 2] = ((z >> 16) & 0xFF) as u8;
            row[off + 3] = 255;
        }
    }
    img
}

fn bench_ms<T>(name: &str, iters: usize, mut f: impl FnMut() -> T) {
    // 1 次预热
    black_box(f());
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        black_box(f());
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let median = samples[samples.len() / 2];
    let min = samples[0];
    println!("[BENCH] {name:<50} median={median:7.2} ms  min={min:7.2} ms");
}

fn main() {
    println!(
        "=== Tools3000 Vision Ops Benchmark (SIMD={}) ===",
        detect_simd_backend().as_str()
    );
    let img_4k = make_synthetic_frame(3456, 2160);
    let img_hd = make_synthetic_frame(1920, 1080);
    let img_hd_copy = img_hd.clone();
    let img_mid = make_synthetic_frame(1280, 800);

    // 与优化前完全同口径的 6 项 CPU 基准
    bench_ms("1. resize_area 3456x2160 -> 1280x800", 5, || {
        resize_area(&img_4k, 1280, 800).unwrap()
    });
    bench_ms("2. resize_bilinear 1280x800 -> 1920x1080", 5, || {
        resize_bilinear(&img_mid, 1920, 1080).unwrap()
    });
    bench_ms("3. gaussian_blur 1280x800 sigma=2.18", 5, || {
        gaussian_blur_separable(&img_mid, 2.18, 2.18)
    });
    bench_ms("4. gaussian_blur 1920x1080 sigma=6.0", 3, || {
        gaussian_blur_separable(&img_hd, 6.0, 6.0)
    });
    bench_ms("5. build_frosted_backdrop 3456x2160 Light (CPU)", 5, || {
        build_frosted_backdrop(&img_4k, false, BackdropPreset::LightFrosted, BACKDROP_MAX_LONG_EDGE)
            .unwrap()
    });
    bench_ms("6. build_frosted_backdrop 3456x2160 Deep (CPU)", 5, || {
        build_frosted_backdrop(&img_4k, true, BackdropPreset::DeepVibrancy, BACKDROP_MAX_LONG_EDGE)
            .unwrap()
    });

    // 新增：演播室 CPU SIMD 合成子项与长截图/VFR SIMD 热点
    bench_ms("7. SIMD crop_resize 1920x1080 -> 1600x900", 7, || {
        resize_crop_region_simd(&img_hd, 80.0, 45.0, 1760.0, 990.0, 1600, 900).unwrap()
    });
    let mut shadow_canvas = img_hd.clone();
    bench_ms("8. SIMD 4-band rounded shadow 1920x1080", 7, || {
        render_rounded_rect_shadow_bgra(&mut shadow_canvas, 160, 90, 1600, 900, 18.0, 28.0, 8, 0.48);
    });
    let search_gray = vec![123u8; 1920 * 256];
    let tpl_zm = vec![0.35f32; 1920 * 256];
    bench_ms("9. SIMD ZNCC 1D dot 1920x256 (1 frame sweep)", 11, || {
        let mut s = 0.0f64;
        for row in 0..256 {
            let off = row * 1920;
            s += dot_u8_f32_simd(&search_gray[off..off + 1920], &tpl_zm[off..off + 1920]);
        }
        s
    });
    bench_ms("10. SIMD frames_nearly_identical 1920x1080", 11, || {
        frames_nearly_identical_simd(&img_hd, &img_hd_copy, 0.14)
    });

    // 新增：GPU 硬件零回读毛玻璃 + GPU 通用演播室帧合成器
    if let Ok(bundle) = SharedGpuContext::global().acquire_d2d_device() {
        println!(
            "--- Hardware GPU Adapter: {} ({:?}) ---",
            bundle.adapter_description, bundle.backend_kind
        );
        if !bundle.is_warp()
            && let Ok(dc) =
                unsafe { bundle.d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
        {
            let rt: ID2D1RenderTarget = dc.cast().unwrap();
            let pf = D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            };
            let sz_f = D2D_SIZE_F {
                width: 64.0,
                height: 64.0,
            };
            let sz_u = D2D_SIZE_U {
                width: 64,
                height: 64,
            };
            if let Ok(compat_rt) = unsafe {
                rt.CreateCompatibleRenderTarget(
                    Some(&sz_f),
                    Some(&sz_u),
                    Some(&pf),
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
            } {
                let compat_base: ID2D1RenderTarget = compat_rt.cast().unwrap();
                if let Ok(src_4k_bmp) = upload_backdrop_bitmap(&compat_base, &img_4k) {
                    bench_ms("11. GPU frosted backdrop 3456x2160 Deep (VRAM)", 9, || {
                        build_frosted_backdrop_from_bitmap_gpu(
                            &compat_base,
                            &src_4k_bmp,
                            true,
                            BackdropPreset::DeepVibrancy,
                            512,
                        )
                        .unwrap()
                    });
                    bench_ms("12. GPU frosted backdrop 3456x2160 Light (VRAM)", 9, || {
                        build_frosted_backdrop_from_bitmap_gpu(
                            &compat_base,
                            &src_4k_bmp,
                            false,
                            BackdropPreset::LightFrosted,
                            BACKDROP_MAX_LONG_EDGE,
                        )
                        .unwrap()
                    });
                }
            }
        }
    }

    if let Some(mut gpu_comp) = GpuFrameCompositor::try_new() {
        let req_2d = GpuFrameComposeRequest {
            canvas_w: 1920,
            canvas_h: 1080,
            inner_x: 160.0,
            inner_y: 90.0,
            inner_w: 1600.0,
            inner_h: 900.0,
            crop_x: 80.0,
            crop_y: 45.0,
            crop_w: 1760.0,
            crop_h: 990.0,
            corner_radius: 18.0,
            border_width: 2.0,
            border_bgra: [255, 255, 255, 224],
            shadow_spread: 28.0,
            shadow_y_off: 8.0,
            shadow_alpha: 0.48,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            motion_blur_vx: 0.0,
            motion_blur_vy: 0.0,
            motion_blur_strength: 0.0,
        };
        let req_3d = GpuFrameComposeRequest {
            yaw_deg: 6.0,
            pitch_deg: -4.5,
            motion_blur_vx: 18.0,
            motion_blur_vy: 6.0,
            motion_blur_strength: 1.0,
            ..req_2d
        };
        let mut out_img =
            ImageBuf::new_zeroed(1920, 1080, PixelFormat::Bgra8Straight).unwrap();
        bench_ms("13. GPU studio 1080p 2D compose (VRAM zero-copy)", 9, || {
            gpu_comp
                .compose_to_gpu_texture(&img_hd, &img_hd_copy, &req_2d)
                .is_some()
        });
        bench_ms("14. GPU studio 1080p 2D compose (+ readback)", 9, || {
            gpu_comp.compose_to_image(&img_hd, &img_hd_copy, &req_2d, &mut out_img)
        });
        bench_ms("15. GPU studio 1080p 3D+MotionBlur (+ readback)", 9, || {
            gpu_comp.compose_to_image(&img_hd, &img_hd_copy, &req_3d, &mut out_img)
        });
        gpu_comp.release_gpu_memory();
    }
}
