use super::helpers::*;
use super::*;
use crate::types::{DecodedImage, FitLayoutMode, ImageFormatKind};
use crate::ui_layout::LayoutInput;
use std::sync::Arc;
use std::time::Duration;

    fn solid_opaque_image(w: u32, h: u32, b: u8, g: u8, r: u8) -> SharedImage {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for c in px.as_chunks_mut::<4>().0 {
            c[0] = b;
            c[1] = g;
            c[2] = r;
            c[3] = 255;
        }
        Arc::new(DecodedImage {
            path: PathBuf::from("solid_test.png"),
            format_kind: ImageFormatKind::Static("PNG".to_string()),
            file_size_bytes: 1024,
            width: w,
            height: h,
            has_alpha: false,
            source_dpi: None,
            frames: vec![ImageFrame {
                width: w,
                height: h,
                delay_ms: 0,
                bgra_premul: px,
            }],
            total_duration_ms: 0,
            panorama_kind: crate::panorama::PanoramaKind::None,
            exif_summary: Vec::new(),
        })
    }

    #[test]
    fn filmstrip_crops_symmetrically_without_stretching_pixels() {
        let slot = RectF::new(0.0, 0.0, 44.0, 51.0);
        for (w, h) in [(9.0, 16.0), (16.0, 9.0), (3.0, 4.0), (1.0, 1.0), (6.0, 1.0)] {
            let src = thumbnail_source(w, h, slot);
            let ratio = (src.right - src.left) / (src.bottom - src.top);
            assert!((ratio - slot.width() / slot.height()).abs() < 0.001);
            assert!((src.left + src.right - w).abs() < 0.001);
            assert!((src.top + src.bottom - h).abs() < 0.001);
        }
    }

    #[test]
    fn overlay_shadow_and_slideshow_dissolve_preserve_image_brightness() {
        let view_w = 640u32;
        let view_h = 480u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        let img = solid_opaque_image(200, 200, 180, 90, 30);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(200.0, 200.0, view_w as f32, view_h as f32, FitLayoutMode::Overlay);

        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: false,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 200.0,
            img_eff_h: 200.0,
            exif_line_count: 3,
        });

        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let mut params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::PicasaGlass,
            visual_theme: ViewerVisualTheme::default(),
            simulated_desktop_bg: Some([0.65, 0.65, 0.65, 1.0]),
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: false,
            layout: &layout,
            hovered: HitTarget::None,
            anim_speed: 1.0,
            selection_box: None,
            toast_text: None,
            show_info: false,
            zoom_badge_alpha: 0.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer.render(&params).expect("渲染成功");
        let fb = renderer.readback_offscreen_frame().expect("回读帧成功");

        let rc = cam.image_screen_rect(200.0, 200.0, view_w as f32, view_h as f32);
        let mid_y = rc.center_y().round() as u32;
        let sample_px = |x: u32, y: u32| -> (u8, u8, u8) {
            let off = ((y * view_w + x) * 4) as usize;
            (fb.bgra_premul[off + 2], fb.bgra_premul[off + 1], fb.bgra_premul[off])
        };

        // 远离图片处的基准底色（背景 + 58% 雾灰遮罩）
        let (bg_r, bg_g, bg_b) = sample_px(20, mid_y);
        let bg_luma = (bg_r as u32 + bg_g as u32 + bg_b as u32) / 3;

        // 紧邻图片右边外侧 2px 处：必须无白色相纸框，且应被贴边高斯阴影柔和压暗
        let edge_out_x = (rc.right.ceil() as u32 + 2).min(view_w - 1);
        let (sr, sg, sb) = sample_px(edge_out_x, mid_y);
        let shadow_luma = (sr as u32 + sg as u32 + sb as u32) / 3;
        assert!(
            sr < 200 && sg < 200 && sb < 200,
            "图片外缘 2px 严禁出现白色边框，实际 RGB=({sr},{sg},{sb})"
        );
        assert!(
            shadow_luma < bg_luma,
            "图片外缘 2px 应存在柔和边缘阴影压暗，shadow_luma={shadow_luma} vs bg_luma={bg_luma}"
        );

        // 靠近屏幕角落处只提亮，× 保持白色，圆弧外不受悬停影响。
        let sample = |frame: &ImageFrame, dx: u32, y: u32| {
            let i = ((y * view_w + view_w - 1 - dx) * 4) as usize;
            [frame.bgra_premul[i], frame.bgra_premul[i + 1], frame.bgra_premul[i + 2]]
        };
        let idle = sample(&fb, 5, 5);
        assert!(idle.iter().all(|&v| u32::from(v) < bg_luma));
        assert!(sample(&fb, 14, 15).iter().all(|&v| v > 220));
        for h in [0.5, 1.0] {
            params.close_hover_anim = h;
            renderer.render(&params).unwrap();
            let hovered = renderer.readback_offscreen_frame().unwrap();
            for (new, old) in sample(&hovered, 5, 5).into_iter().zip(idle) {
                assert!((new as f32 - old as f32 - 14.0 * h).abs() <= 2.0);
            }
            assert_eq!(sample(&hovered, 41, 2), sample(&fb, 41, 2));
        }
        params.close_hover_anim = 0.0;

        // 两个姿态覆盖同一块纯色区域。逐帧取样，检查进场首帧和中点没有亮度凹陷。
        params.is_slideshow = true;
        params.slideshow_portal = Some(SlideshowPortalSnapshot {
            zoom: cam.zoom * 0.75, pan_x: cam.pan_x, pan_y: cam.pan_y,
            rotation_deg: 0.0, flip_x: 1.0, flip_y: 1.0,
        });
        let center = ((mid_y * view_w + view_w / 2) * 4) as usize;
        let render_at = |renderer: &mut ViewerRenderer, params: &mut RenderFrameParams<'_>, t| {
            params.cinema_dim = t;
            renderer.render(params).unwrap();
            renderer.readback_offscreen_frame().unwrap()
        };
        let before = render_at(&mut renderer, &mut params, 0.0);
        // 点击后底栏立即隐藏，直至放映结束。
        let bottom = ((view_h - 15) * view_w * 4 + 32 * 4) as usize;
        assert!(before.bgra_premul[bottom].abs_diff(bg_b) <= 2);
        let after = render_at(&mut renderer, &mut params, 1.0);
        // 这两个点都落在全屏图内、原图外。若误改为连续缩放，会先后被边缘扫过。
        for offset in [82, 95] {
            let pixel = center + offset * 4;
            assert!(before.bgra_premul[pixel] < 120);
            assert!(after.bgra_premul[pixel].abs_diff(180) <= 2);
        }
        for t in [0.25, 0.5, 0.75] {
            let frame = render_at(&mut renderer, &mut params, t);
            for offset in [0, 82, 95, 150] {
                let pixel = center + offset * 4;
                let expected = before.bgra_premul[pixel] as f32 * (1.0 - t)
                    + after.bgra_premul[pixel] as f32 * t;
                assert!(
                    (frame.bgra_premul[pixel] as f32 - expected).abs() <= 2.0,
                    "场景叠化异常 t={t} offset={offset}"
                );
            }
        }
        params.cinema_dim = 1.0;
        params.slideshow_portal = None;
        renderer.render(&params).unwrap();
        let settled = renderer.readback_offscreen_frame().unwrap();
        for offset in [0, 82, 95, 150] {
            let pixel = center + offset * 4;
            assert!(settled.bgra_premul[pixel].abs_diff(after.bgra_premul[pixel]) <= 2);
        }
        renderer.capture_outgoing_for_slide(&cam, &img);
        params.slide_is_crossfade = true;
        params.slide_dir = 1.0;
        params.slide_progress = 0.5;
        params.image = None;
        renderer.render(&params).unwrap();
        let waiting = renderer.readback_offscreen_frame().unwrap();
        assert!(waiting.bgra_premul[center].abs_diff(180) <= 2);
        let next = solid_opaque_image(200, 200, 40, 50, 230);
        params.image = Some(&next);
        renderer.render(&params).unwrap();
        let blended = renderer.readback_offscreen_frame().unwrap();
        assert!(blended.bgra_premul[center].abs_diff(110) <= 2);
        assert!(blended.bgra_premul[center + 2].abs_diff(130) <= 2);
    }

    #[test]
    fn windowed_render_uses_opaque_background_and_omits_corner_close_badge() {
        let view_w = 640u32;
        let view_h = 480u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        let img = solid_opaque_image(200, 200, 40, 120, 200);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(200.0, 200.0, view_w as f32, view_h as f32, FitLayoutMode::Windowed);

        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: true,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 200.0,
            img_eff_h: 200.0,
            exif_line_count: 3,
        });

        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let mut params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::PicasaGlass,
            visual_theme: ViewerVisualTheme::default(),
            simulated_desktop_bg: None,
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: true,
            layout: &layout,
            hovered: HitTarget::None,
            anim_speed: 1.0,
            selection_box: None,
            toast_text: None,
            show_info: false,
            zoom_badge_alpha: 0.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer.render(&params).expect("小窗渲染成功");
        let fb = renderer.readback_offscreen_frame().expect("回读帧成功");

        // 左上角与右上角像素必须均为完全不透明底色（Alpha = 255），且右上角无四分之一圆深灰/白叉关闭徽章
        let tl_off = ((14 * view_w + 14) * 4) as usize;
        let tr_off = ((14 * view_w + (view_w - 14)) * 4) as usize;
        assert_eq!(fb.bgra_premul[tl_off + 3], 255);
        assert_eq!(fb.bgra_premul[tr_off + 3], 255);
        assert_eq!(
            &fb.bgra_premul[tl_off..tl_off + 4],
            &fb.bgra_premul[tr_off..tr_off + 4],
            "小窗口模式右上角不得绘制浮层关闭徽章"
        );

        // 验证 5 档材质离屏像素不透明度契约：
        // - solid / warm / Win10 降级态：Alpha = 255（0 透穿）；
        // - Win11 acrylic：Alpha < 255（保留 DWM 透光底板）。
        use crate::theme::{
            resolve_visual_theme, AutoThemeSettings, SurfaceMaterial, ViewerSystemCapabilities,
            ViewerThemeConfig,
        };
        let win11_caps = ViewerSystemCapabilities::default();
        let win10_caps = ViewerSystemCapabilities {
            os_build: 19045,
            is_win11: false,
            ..win11_caps
        };
        for (mat, caps, expect_opaque) in [
            (SurfaceMaterial::PurePorcelain, &win11_caps, true),
            (SurfaceMaterial::WarmPaper, &win11_caps, true),
            (SurfaceMaterial::Acrylic, &win11_caps, false),
            (SurfaceMaterial::Acrylic, &win10_caps, true),
        ] {
            params.visual_theme = resolve_visual_theme(
                &ViewerThemeConfig {
                    theme_mode: "light".to_string(),
                    accent_color: "blue".to_string(),
                    surface_material: mat,
                    auto_theme: AutoThemeSettings::default(),
                },
                caps,
                None,
            );
            renderer.render(&params).expect("材质渲染成功");
            let mfb = renderer.readback_offscreen_frame().expect("回读成功");
            let a = mfb.bgra_premul[tl_off + 3];
            if expect_opaque {
                assert_eq!(a, 255, "{mat:?} 必须为实底不透明 (alpha={a})");
            } else {
                assert!(a < 255 && a > 200, "{mat:?} 在 Win11 下应保持半透融合 (alpha={a})");
            }
        }
    }

    #[test]
    fn crisp_nearest_neighbor_protects_small_icons_at_integer_upscales() {
        // 32x32 图标在 4K 200% / 300% 整数倍放大下启用邻近像素点对点零模糊保护
        assert!(should_use_crisp_nearest_neighbor(32.0, 32.0, 2.0, false, false));
        assert!(should_use_crisp_nearest_neighbor(64.0, 64.0, 3.0, false, false));
        // 非整数倍（如 150%）走 HighQualityCubic 避免像素大小不一的抖动
        assert!(!should_use_crisp_nearest_neighbor(32.0, 32.0, 1.5, false, false));
        // 普通 720p 照片在 200% 下继续走 HighQualityCubic 平滑锐利
        assert!(!should_use_crisp_nearest_neighbor(1280.0, 720.0, 2.0, false, false));
        // 物理 1:1 或 >= 400% 始终点对点
        assert!(should_use_crisp_nearest_neighbor(1280.0, 720.0, 1.0, true, false));
        assert!(should_use_crisp_nearest_neighbor(1280.0, 720.0, 4.0, false, false));
    }

    #[test]
    fn rtl_reading_direction_and_hud_widths_verified_for_all_16_languages() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;

        let ar_renderer = ViewerRenderer::new_offscreen(1280, 720, 96.0, ViewerLanguage::ArSA)
            .expect("Arabic RTL offscreen renderer should initialize");
        unsafe {
            assert_eq!(
                ar_renderer.fmt_ui.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            assert_eq!(
                ar_renderer.fmt_ui_center.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            assert_eq!(
                ar_renderer.fmt_status_bold.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            assert_eq!(
                ar_renderer.fmt_error_title.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            assert_eq!(
                ar_renderer.fmt_error_detail.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            // EXIF 数值、倍率胶囊、按钮 1:1 和默认状态条必须保持 LTR 防止数值/路径反转
            assert_eq!(
                ar_renderer.fmt_mono.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
            assert_eq!(
                ar_renderer.fmt_zoom_badge.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
            assert_eq!(
                ar_renderer.fmt_btn_1to1.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
            assert_eq!(
                ar_renderer.fmt_status_bold_ltr.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
        }

        // 实测全部 16 语种的 EXIF 标签列宽与底栏悬停提示宽度，保障德/俄/法/波/阿零裁切
        for lang in ViewerLanguage::ALL {
            let renderer = ViewerRenderer::new_offscreen(1280, 720, 96.0, lang)
                .unwrap_or_else(|e| panic!("renderer init failed for {}: {e}", lang.tag()));
            let s = lang.strings();
            let exif_labels = [
                s.exif_file_size,
                s.exif_format,
                s.exif_dimensions,
                s.exif_artboard,
                s.exif_alpha,
                s.exif_frames,
                s.exif_duration,
                s.exif_orientation,
                s.exif_camera,
                s.exif_lens,
                s.exif_date_taken,
                s.exif_exposure,
                s.exif_focal_length,
                s.exif_display_scale,
                s.exif_panorama_label,
            ];
            for label in exif_labels {
                let w = measure_text_width(&renderer.dwrite, &renderer.fmt_ui, label);
                assert!(
                    w <= 148.0,
                    "Locale {} EXIF label {label:?} width {w:.1} exceeds 148 DIP",
                    lang.tag()
                );
            }

            let tips = [
                s.tip_zoom_in,
                s.tip_zoom_out,
                s.tip_actual_size,
                s.tip_fit_window,
                s.tip_play_slideshow,
                s.tip_pause_slideshow,
                s.tip_resume_slideshow,
                s.tip_exit_slideshow,
                s.tip_prev_image,
                s.tip_next_image,
                s.tip_rotate_ccw,
                s.tip_rotate_cw,
                s.tip_flip_h,
                s.tip_flip_v,
                s.tip_close,
                s.tip_anim_play,
                s.tip_anim_pause,
                s.tip_anim_prev_frame,
                s.tip_anim_next_frame,
                s.tip_anim_speed,
                s.tip_save_png,
                s.tip_scrub_frames,
                s.tip_panorama_enter,
                s.tip_panorama_exit,
                s.tip_panorama_compass,
                s.tip_ocr_image,
            ];
            for tip in tips {
                let w = measure_text_width(&renderer.dwrite, &renderer.fmt_status_bold, tip);
                assert!(
                    w <= 920.0,
                    "Locale {} HUD tip {tip:?} width {w:.1} exceeds 920 DIP caption width",
                    lang.tag()
                );
            }
        }

        // 真实离屏执行一帧阿拉伯语 RTL 完整渲染（EXIF 详情卡 + 居中 Toast + 底栏悬停提示）
        let mut ar_live = ViewerRenderer::new_offscreen(1280, 720, 96.0, ViewerLanguage::ArSA)
            .expect("Arabic offscreen renderer should initialize");
        let img = solid_opaque_image(320, 240, 60, 110, 170);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(320.0, 240.0, 1280.0, 720.0, FitLayoutMode::Overlay);
        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: 1280.0,
            view_h: 720.0,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: false,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: true,
            show_minimap: false,
            img_eff_w: 320.0,
            img_eff_h: 240.0,
            exif_line_count: 6,
        });
        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ArSA,
            view_w: 1280.0,
            view_h: 720.0,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::PicasaGlass,
            visual_theme: ViewerVisualTheme::default(),
            simulated_desktop_bg: Some([0.2, 0.2, 0.2, 1.0]),
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: false,
            layout: &layout,
            hovered: HitTarget::ToolbarButton(ToolbarAction::RotateCw),
            anim_speed: 1.0,
            selection_box: None,
            toast_text: Some(ViewerLanguage::ArSA.strings().toast_copied_image),
            show_info: true,
            zoom_badge_alpha: 1.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        ar_live.render(&params).expect("Arabic RTL full HUD render should succeed");
        let fb = ar_live.readback_offscreen_frame().expect("readback should succeed");
        assert_eq!(fb.width, 1280);
        assert_eq!(fb.height, 720);
    }

    #[test]
    fn panorama_360_gpu_shader_projects_cardinal_directions_without_seam_artifacts() {
        // 构造四方位等距柱状 360° 全景图 (1024x512):
        //   u in [0.00, 0.125) | [0.875, 1.00] -> 正后方 ±180° (黄 RGB 230,210,30)
        //   u in [0.125, 0.375)                -> 正左方  -90° (绿 RGB  40,210,70)
        //   u in [0.375, 0.625)                -> 正前方    0° (蓝 RGB  40,110,235)
        //   u in [0.625, 0.875)                -> 正右方  +90° (红 RGB 235, 55, 55)
        let w = 1024u32;
        let h = 512u32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let u = (x as f32 + 0.5) / (w as f32);
                let (r, g, b) = if (0.375..0.625).contains(&u) {
                    (40u8, 110u8, 235u8)
                } else if (0.625..0.875).contains(&u) {
                    (235u8, 55u8, 55u8)
                } else if (0.125..0.375).contains(&u) {
                    (40u8, 210u8, 70u8)
                } else {
                    (230u8, 210u8, 30u8)
                };
                let off = ((y * w + x) * 4) as usize;
                px[off] = b;
                px[off + 1] = g;
                px[off + 2] = r;
                px[off + 3] = 255;
            }
        }
        let img = Arc::new(DecodedImage {
            path: PathBuf::from("test_pano_360.jpg"),
            format_kind: ImageFormatKind::Static("JPEG".to_string()),
            file_size_bytes: 2048,
            width: w,
            height: h,
            has_alpha: false,
            source_dpi: None,
            frames: vec![ImageFrame {
                width: w,
                height: h,
                delay_ms: 0,
                bgra_premul: px,
            }],
            total_duration_ms: 0,
            panorama_kind: crate::panorama::PanoramaKind::EquirectangularAspect,
            exif_summary: vec![crate::types::ExifField::Panorama360],
        });

        let view_w = 640u32;
        let view_h = 360u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        let cam2d = ViewportCamera::default();
        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: true,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: true,
            panorama_detected: true,
            show_info: false,
            show_minimap: false,
            img_eff_w: w as f32,
            img_eff_h: h as f32,
            exif_line_count: 2,
        });
        assert!(layout.panorama_compass_rect.is_some());
        assert!(layout.minimap_rect.is_none());

        let open_at = Instant::now();
        let render_center_rgb = |renderer: &mut ViewerRenderer, yaw_deg: f32| -> (u8, u8, u8) {
            let mut pcam = PanoramaCamera::new();
            pcam.yaw_deg = yaw_deg;
            let params = RenderFrameParams {
                now: open_at + Duration::from_secs(2),
                open_started_at: open_at,
                lang: ViewerLanguage::ZhCN,
                view_w: view_w as f32,
                view_h: view_h as f32,
                dpi: 96.0,
                backdrop_open_progress: 1.0,
                open_anim_armed: true,
                open_progress: 1.0,
                close_progress: 0.0,
                close_snapshot: None,
                slide_progress: 1.0,
                slide_dir: 0.0,
                slide_is_crossfade: false,
                slide_fast_repeat: false,
                cinema_dim: 0.0,
                slideshow_portal: None,
                close_hover_anim: 0.0,
                play_hover_anim: 0.0,
                backdrop: BackdropMode::SolidDark,
                visual_theme: ViewerVisualTheme::default(),
                simulated_desktop_bg: None,
                camera: &cam2d,
                image: Some(&img),
                fallback_thumb_path: None,
                frame_index: 0,
                error: None,
                loading_name: None,
                show_loading_box: false,
                current_index: 0,
                sibling_paths: &siblings,
                is_slideshow: false,
                is_windowed: true,
                layout: &layout,
                hovered: HitTarget::None,
                anim_speed: 1.0,
                selection_box: None,
                toast_text: None,
                show_info: false,
                zoom_badge_alpha: 0.0,
                panorama_mode: true,
                panorama_camera: &pcam,
            };
            renderer.render(&params).expect("360° 全景离屏渲染必须成功");
            assert!(
                !renderer.is_panorama_gpu_unavailable(),
                "360° GPU 着色器管线不得降级失败"
            );
            let fb = renderer.readback_offscreen_frame().expect("回读帧成功");
            let off = (((view_h / 2) * view_w + (view_w / 2)) * 4) as usize;
            (fb.bgra_premul[off + 2], fb.bgra_premul[off + 1], fb.bgra_premul[off])
        };

        // 正前方 0° -> 蓝色主通道主导
        let (r0, g0, b0) = render_center_rgb(&mut renderer, 0.0);
        assert!(b0 > 200 && r0 < 80, "yaw=0° 应采样正前方蓝色区域，实际 RGB=({r0},{g0},{b0})");

        // 正右方 +90° -> 红色主通道主导
        let (r90, g90, b90) = render_center_rgb(&mut renderer, 90.0);
        assert!(r90 > 200 && b90 < 90, "yaw=+90° 应采样正右方红色区域，实际 RGB=({r90},{g90},{b90})");

        // 正左方 -90° -> 绿色主通道主导
        let (rm90, gm90, bm90) = render_center_rgb(&mut renderer, -90.0);
        assert!(gm90 > 180 && rm90 < 80, "yaw=-90° 应采样正左方绿色区域，实际 RGB=({rm90},{gm90},{bm90})");

        // 正后方 180°（正对 u=0/1 经度接缝正中）-> 必须连续呈现纯黄色，绝无黑缝/杂色伪影
        let (r180, g180, b180) = render_center_rgb(&mut renderer, 180.0);
        assert!(
            r180 > 200 && g180 > 180 && b180 < 70,
            "yaw=180° (u=0/1 接缝处) 必须连续无黑线呈现黄色，实际 RGB=({r180},{g180},{b180})"
        );
    }

    #[test]
    fn ocr_toolbar_button_renders_crisp_vector_glyph_pixels() {
        let view_w = 800u32;
        let view_h = 600u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        assert!(
            renderer.geoms.ocr_frame.is_some(),
            "预烘焙 OCR 四角扫描框几何体必须成功创建"
        );
        let img = solid_opaque_image(200, 200, 80, 100, 120);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(200.0, 200.0, view_w as f32, view_h as f32, FitLayoutMode::Overlay);
        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: false,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 200.0,
            img_eff_h: 200.0,
            exif_line_count: 3,
        });
        let ocr_btn = layout
            .buttons
            .iter()
            .find(|b| b.action == ToolbarAction::OcrImage)
            .expect("底部工具栏应存在 OCR 按钮");

        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::PicasaGlass,
            visual_theme: ViewerVisualTheme::default(),
            simulated_desktop_bg: Some([0.1, 0.1, 0.1, 1.0]),
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: false,
            layout: &layout,
            hovered: HitTarget::ToolbarButton(ToolbarAction::OcrImage),
            anim_speed: 1.0,
            selection_box: None,
            toast_text: None,
            show_info: false,
            zoom_badge_alpha: 0.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer.render(&params).expect("含 OCR 按钮悬停态渲染必须成功");
        let fb = renderer.readback_offscreen_frame().expect("回读帧成功");

        // 在按钮内部核心画布区采样，确认绘制出高亮度矢量扫描框与文字线像素（绝非空按钮）
        let x0 = (ocr_btn.rect.left + 6.0).floor() as u32;
        let x1 = (ocr_btn.rect.right - 6.0).ceil() as u32;
        let y0 = (ocr_btn.rect.top + 4.0).floor() as u32;
        let y1 = (ocr_btn.rect.bottom - 4.0).ceil() as u32;
        let mut bright_pixels = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let off = ((y * view_w + x) * 4) as usize;
                let luma = (fb.bgra_premul[off] as u32
                    + fb.bgra_premul[off + 1] as u32
                    + fb.bgra_premul[off + 2] as u32)
                    / 3;
                if luma > 160 {
                    bright_pixels += 1;
                }
            }
        }
        assert!(
            bright_pixels >= 24,
            "OCR 按钮内部应清晰渲染矢量扫描框与文字横线，实际亮像素仅 {bright_pixels}"
        );
    }

    #[test]
    fn print_toolbar_button_renders_crisp_vector_glyph_pixels() {
        let view_w = 800u32;
        let view_h = 600u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        assert!(
            renderer.geoms.printer_icon.is_some(),
            "预烘焙矢量打印机图标几何体必须成功创建"
        );
        let img = solid_opaque_image(200, 200, 80, 100, 120);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(200.0, 200.0, view_w as f32, view_h as f32, FitLayoutMode::Overlay);
        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: false,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 200.0,
            img_eff_h: 200.0,
            exif_line_count: 3,
        });
        let print_btn = layout
            .buttons
            .iter()
            .find(|b| b.action == ToolbarAction::PrintImage)
            .expect("底部工具栏应存在打印按钮");

        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::PicasaGlass,
            visual_theme: ViewerVisualTheme::default(),
            simulated_desktop_bg: Some([0.1, 0.1, 0.1, 1.0]),
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: false,
            layout: &layout,
            hovered: HitTarget::ToolbarButton(ToolbarAction::PrintImage),
            anim_speed: 1.0,
            selection_box: None,
            toast_text: None,
            show_info: false,
            zoom_badge_alpha: 0.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer
            .render(&params)
            .expect("含打印按钮悬停态渲染必须成功");
        let fb = renderer.readback_offscreen_frame().expect("回读帧成功");

        let x0 = (print_btn.rect.left + 6.0).floor() as u32;
        let x1 = (print_btn.rect.right - 6.0).ceil() as u32;
        let y0 = (print_btn.rect.top + 4.0).floor() as u32;
        let y1 = (print_btn.rect.bottom - 4.0).ceil() as u32;
        let mut bright_pixels = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let off = ((y * view_w + x) * 4) as usize;
                let luma = (fb.bgra_premul[off] as u32
                    + fb.bgra_premul[off + 1] as u32
                    + fb.bgra_premul[off + 2] as u32)
                    / 3;
                if luma > 160 {
                    bright_pixels += 1;
                }
            }
        }
        assert!(
            bright_pixels >= 28,
            "打印按钮内部应清晰渲染矢量打印机路径与状态圆点，实际亮像素仅 {bright_pixels}"
        );
    }
