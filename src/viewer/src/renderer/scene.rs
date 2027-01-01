use super::helpers::*;
use super::*;

impl ViewerRenderer {
    pub fn render(&mut self, params: &RenderFrameParams<'_>) -> Result<(), RenderError> {
        if let Some(img) = params.image {
            let safe_idx = params.frame_index.min(img.frames.len().saturating_sub(1));
            self.ensure_main_frame_uploaded(&img.path, safe_idx, &img.frames[safe_idx]);
        }

        // 刷新当前可见胶片缩略图 LRU 时间戳，保护可见窗口不被后台淘汰
        for item in &params.layout.filmstrip_items {
            if let Some(p) = params.sibling_paths.get(item.index)
                && let Some(ut) = self.thumb_bitmaps.get_mut(p) {
                    self.thumb_lru_tick = self.thumb_lru_tick.wrapping_add(1);
                    ut.last_used_tick = self.thumb_lru_tick;
                }
        }

        // ─── 1. 原版 Picasa 灵魂打开弹入 (`Opening` 420ms) 与两段式实体坍缩关闭 (`Closing` 340ms) ───
        let open_eased = ease_out_picasa_open(params.open_progress);
        let open_backdrop = ease_out_quad(params.backdrop_open_progress);
        let open_img_alpha = if !params.open_anim_armed {
            0.0
        } else if params.open_progress >= 0.11 {
            1.0
        } else {
            (0.28 + 0.72 * (params.open_progress / 0.11)).clamp(0.0, 1.0)
        };
        let open_scale_mul = OPEN_START_SCALE_RATIO + (1.0 - OPEN_START_SCALE_RATIO) * open_eased;

        let is_closing = params.close_progress > 0.0001 || params.close_snapshot.is_some();
        let close_t = params.close_progress.clamp(0.0, 1.0);
        let close_img_t = if is_closing {
            (close_t / CLOSE_IMAGE_IMPLODE_RATIO).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let close_implode_k = close_implode_curve(close_img_t);
        let close_img_fade = if is_closing {
            if close_img_t < 0.78 {
                1.0
            } else {
                let tail = ((close_img_t - 0.78) / 0.22).clamp(0.0, 1.0);
                (1.0 - tail * tail).clamp(0.0, 1.0)
            }
        } else {
            1.0
        };
        let close_backdrop_fade = if is_closing {
            let bt = ((close_t - CLOSE_BACKDROP_START_RATIO) / (1.0 - CLOSE_BACKDROP_START_RATIO))
                .clamp(0.0, 1.0);
            1.0 - ease_out_quad(bt)
        } else {
            1.0
        };
        let hud_close_fade = if is_closing {
            let h = (1.0 - close_t / CLOSE_HUD_FADEOUT_RATIO).clamp(0.0, 1.0);
            h * h
        } else {
            1.0
        };

        let backdrop_life_alpha = (open_backdrop * close_backdrop_fade).clamp(0.0, 1.0);
        let img_life_alpha = (open_img_alpha * close_img_fade).clamp(0.0, 1.0);
        let hud_life_alpha = (open_backdrop * hud_close_fade).clamp(0.0, 1.0);

        // ─── 2. 切图微位移交叉淡化 vs 幻灯片 1050ms 光学双图层叠化 ──────────────
        let slide_active = !is_closing
            && params.slide_progress < 0.999
            && params.slide_dir.abs() > 0.01
            && self.outgoing_slide.is_some();
        let slide_eased = if params.slide_is_crossfade
            && params.image.is_none()
            && params.error.is_none()
            && self.outgoing_slide.is_some()
        {
            0.0
        } else if params.slide_is_crossfade {
            smoothstep_s_curve(params.slide_progress)
        } else {
            ease_out_quart(params.slide_progress)
        };
        let slide_offset_span = if params.slide_fast_repeat {
            SLIDE_FAST_OFFSET_DIP
        } else {
            SLIDE_MICRO_OFFSET_DIP
        };

        let effective_error = params.error.or(self.upload_error.as_ref());

        let base_bg = if params.is_windowed {
            if params.visual_theme.high_contrast {
                params.visual_theme.windowed_bg
            } else {
                match params.backdrop {
                    BackdropMode::PicasaGlass => params.visual_theme.windowed_bg,
                    BackdropMode::SolidDark => COLOR_WINDOWED_BG_SOLID_DARK,
                    BackdropMode::SoftLight => COLOR_WINDOWED_BG_LIGHT,
                }
            }
        } else if params.visual_theme.high_contrast {
            params.visual_theme.windowed_bg
        } else {
            match params.backdrop {
                BackdropMode::PicasaGlass => COLOR_BACKDROP_GLASS,
                BackdropMode::SolidDark => COLOR_BACKDROP_SOLID_DARK,
                BackdropMode::SoftLight => COLOR_BACKDROP_LIGHT,
            }
        };

        // ─── 2.5 硬件 D3D11 360° 球面全景 Pass（在 Direct2D BeginDraw 之前渲染至共享 BackBuffer）───
        if !params.panorama_mode
            && let Some(pano) = self.pano_gpu.as_mut() {
                pano.release_texture();
            }

        let mut pano_rendered = false;
        if params.panorama_mode && !is_closing && effective_error.is_none()
            && let (Some(img), Some(src_tex)) = (params.image, self.main_texture.as_ref()) {
                if self.pano_gpu.is_none() && !self.pano_gpu_failed {
                    match PanoramaGpuRenderer::new(&self.d3d_device) {
                        Ok(gpu) => self.pano_gpu = Some(gpu),
                        Err(_) => self.pano_gpu_failed = true,
                    }
                }
                if let Some(pano) = self.pano_gpu.as_mut() {
                    let safe_idx = params.frame_index.min(img.frames.len().saturating_sub(1));
                    let target_tex: Option<ID3D11Texture2D> =
                        if let Some(sc) = self.swap_chain.as_ref() {
                            unsafe { sc.GetBuffer::<ID3D11Texture2D>(0).ok() }
                        } else {
                            self.offscreen_tex.clone()
                        };
                    if let Some(target_tex) = target_tex
                        && pano
                            .sync_from_gpu_texture(
                                &self.d3d_device,
                                &self.d3d_ctx,
                                src_tex,
                                (&img.path, safe_idx, self.main_texture_rev),
                            )
                            .is_ok()
                        {
                            let bg_a = (base_bg[3] * backdrop_life_alpha).clamp(0.0, 1.0);
                            let backdrop_premul = if let Some(sim) = params.simulated_desktop_bg {
                                let sa = sim[3].clamp(0.0, 1.0);
                                let inv = 1.0 - bg_a;
                                [
                                    base_bg[0] * bg_a + sim[0] * sa * inv,
                                    base_bg[1] * bg_a + sim[1] * sa * inv,
                                    base_bg[2] * bg_a + sim[2] * sa * inv,
                                    (bg_a + sa * inv).clamp(0.0, 1.0),
                                ]
                            } else {
                                [
                                    base_bg[0] * bg_a,
                                    base_bg[1] * bg_a,
                                    base_bg[2] * bg_a,
                                    bg_a,
                                ]
                            };
                            let rot_quarter = ((params.camera.visual_rotation_deg.round() as i32
                                / 90)
                                .rem_euclid(4)) as u32;
                            if pano
                                .render_to_target(
                                    &self.d3d_device,
                                    &self.d3d_ctx,
                                    &target_tex,
                                    self.phys_w,
                                    self.phys_h,
                                    params.panorama_camera,
                                    rot_quarter,
                                    params.camera.visual_flip_x,
                                    params.camera.visual_flip_y,
                                    img_life_alpha,
                                    backdrop_premul,
                                )
                                .is_ok()
                            {
                                pano_rendered = true;
                            }
                        }
                }
            }

        let eff_dim = params
            .close_snapshot
            .map(|s| s.start_cinema_dim)
            .unwrap_or(params.cinema_dim)
            .clamp(0.0, 1.0);

        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.SetTransform(&Matrix3x2::identity());

            if !pano_rendered {
                // ─── 图层 1：全屏半透明桌面穿透遮罩
                if let Some(sim_bg) = params.simulated_desktop_bg {
                    self.d2d_ctx.Clear(Some(&color_f(sim_bg)));
                } else {
                    self.d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }));
                }

                let prefer_fast_linear = is_closing
                    || slide_active
                    || (open_scale_mul - 1.0).abs() > 0.001
                    || params.camera.is_camera_animating()
                    || (eff_dim > 0.001 && eff_dim < 0.999);

                // 原位图和全屏图的几何位置各自固定，只让全屏场景的权重变化。
                let live = SlideshowPortalSnapshot {
                    zoom: params.camera.zoom,
                    pan_x: params.camera.pan_x,
                    pan_y: params.camera.pan_y,
                    rotation_deg: params.camera.visual_rotation_deg,
                    flip_x: params.camera.visual_flip_x,
                    flip_y: params.camera.visual_flip_y,
                };
                let portal = params.slideshow_portal.filter(|_| {
                    !is_closing
                        && !slide_active
                        && ((params.image.is_some() && self.main_bitmap.is_some())
                            || params.fallback_thumb_path
                                .is_some_and(|path| self.thumb_bitmaps.contains_key(path)))
                });
                let (pose, cinema) = match portal {
                    Some(start) if params.is_slideshow => (start, Some(live)),
                    Some(start) => (live, Some(start)),
                    None => (live, None),
                };
                // 过渡时底层保持完整亮度，不能先被暗幕衰减，再被顶层衰减一次。
                let base_dim = if cinema.is_some() { 0.0 } else { eff_dim };

                let bg_rgba = lerp_rgba(base_bg, [0.0, 0.0, 0.0, 1.0], base_dim);
                self.brush
                    .SetColor(&color_alpha(bg_rgba, backdrop_life_alpha));
                self.d2d_ctx.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: params.view_w,
                        bottom: params.view_h,
                    },
                    &self.brush,
                );

                // 黑底上按权重加和预乘像素，透明 PNG 也无需再乘一次源 Alpha。
                let use_additive_dissolve = slide_active
                    && params.slide_is_crossfade
                    && base_dim >= 0.999
                    && self.main_bitmap.is_some()
                    && params.image.is_some();
                if use_additive_dissolve {
                    self.d2d_ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
                }

                // ─── 图层 2a：离场旧图
                if slide_active
                    && let Some(out) = self.outgoing_slide.as_ref() {
                        let (out_dx, out_scale, out_opacity) = if params.slide_is_crossfade {
                            (0.0, 1.0, (1.0 - slide_eased) * img_life_alpha)
                        } else {
                            let dx = -params.slide_dir * slide_offset_span * slide_eased;
                            let op = (1.0 - params.slide_progress.powi(2)) * img_life_alpha;
                            (dx, 1.0, op)
                        };
                        if out_opacity > 0.008 {
                            let out_dip_per_px = out.zoom / out.dpi_scale.max(0.5);
                            self.draw_image_surface(
                                &out.bitmap,
                                out.img_w,
                                out.img_h,
                                out.has_alpha,
                                out.rotation_deg,
                                out.flip_x,
                                out.flip_y,
                                out.zoom * out_scale,
                                out_dip_per_px * out_scale,
                                params.view_w * 0.5 + out.pan_x + out_dx,
                                params.view_h * 0.5 + out.pan_y,
                                out_opacity,
                                false,
                                base_dim,
                                (1.0 - base_dim).clamp(0.0, 1.0),
                                prefer_fast_linear,
                                params.dpi,
                            );
                        }
                    }

                // ─── 图层 2b：中央无框悬浮相片画布
                let (in_dx, in_slide_scale, in_opacity) = if slide_active {
                    if params.slide_is_crossfade {
                        (0.0, 1.0, slide_eased * img_life_alpha)
                    } else {
                        (
                            params.slide_dir * slide_offset_span * (1.0 - slide_eased),
                            1.0,
                            slide_eased * img_life_alpha,
                        )
                    }
                } else {
                    (0.0, 1.0, img_life_alpha)
                };

                let (eff_zoom, raw_cx, raw_cy) = if let Some(snap) = params.close_snapshot {
                    let z = snap.start_zoom + (snap.target_end_zoom - snap.start_zoom) * close_implode_k;
                    let px = snap.start_pan_x * (1.0 - close_implode_k);
                    let py = snap.start_pan_y * (1.0 - close_implode_k);
                    (z, params.view_w * 0.5 + px, params.view_h * 0.5 + py)
                } else {
                    let z = pose.zoom * open_scale_mul * in_slide_scale;
                    let cx = params.view_w * 0.5 + pose.pan_x + in_dx;
                    let cy = params.view_h * 0.5 + pose.pan_y;
                    (z, cx, cy)
                };

                if let (Some(img), Some(bmp)) = (params.image, self.main_bitmap.as_ref()) {
                    if in_opacity > 0.008 {
                        let dip_per_px = params.camera.dip_per_image_pixel(eff_zoom);
                        let allow_exact_1to1 = portal.is_none()
                            && !slide_active
                            && !is_closing
                            && !params.is_slideshow
                            && !params.camera.is_camera_animating()
                            && (open_scale_mul - 1.0).abs() < 0.001;
                        self.draw_image_surface(
                            bmp,
                            img.width as f32,
                            img.height as f32,
                            img.has_alpha,
                            pose.rotation_deg,
                            pose.flip_x,
                            pose.flip_y,
                            eff_zoom,
                            dip_per_px,
                            raw_cx,
                            raw_cy,
                            in_opacity,
                            allow_exact_1to1,
                            base_dim,
                            (1.0 - base_dim).clamp(0.0, 1.0),
                            prefer_fast_linear,
                            params.dpi,
                        );
                    }
                } else if let Some(err) = effective_error {
                    if use_additive_dissolve {
                        self.d2d_ctx
                            .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                    }
                    if hud_life_alpha > 0.02 {
                        let s = params.lang.strings();
                        let detail = s.format_decode_error(err);
                        self.draw_center_status(
                            params.view_w,
                            params.view_h,
                            s.status_cannot_open,
                            &detail,
                            true,
                            0.0,
                            hud_life_alpha,
                        );
                    }
                } else if let Some(tp) = params.fallback_thumb_path {
                    if let Some(ut) = self.thumb_bitmaps.get(tp) {
                        if in_opacity > 0.008 {
                            let ow = ut.orig_w as f32;
                            let oh = ut.orig_h as f32;
                            let bmp_sz = ut.bitmap.GetSize();
                            let ratio_w = ow / bmp_sz.width.max(1.0);
                            // 若用户已在缩略图占位期缩放/平移，则直接按当前相机绘制，保证手动姿态 100% 保留
                            let (z, cx, cy) = if portal.is_some() || !params.camera.is_fit_mode || params.close_snapshot.is_some() {
                                (eff_zoom, raw_cx, raw_cy)
                            } else {
                                let fit_mode = params.camera.fit_layout_mode;
                                let fit_z = params.camera.fit_zoom_for(
                                    ow,
                                    oh,
                                    params.view_w,
                                    params.view_h,
                                    fit_mode,
                                );
                                let py = ViewportCamera::default_fit_pan_y(
                                    ow,
                                    oh,
                                    params.camera.rotation,
                                    fit_z,
                                    params.view_h,
                                    params.camera.dpi_scale,
                                    fit_mode,
                                );
                                (
                                    fit_z * open_scale_mul * in_slide_scale,
                                    params.view_w * 0.5 + in_dx,
                                    params.view_h * 0.5 + py * (1.0 - close_implode_k),
                                )
                            };
                            let dip_per_orig_px = params.camera.dip_per_image_pixel(z);
                            self.draw_image_surface(
                                &ut.bitmap,
                                bmp_sz.width.max(1.0),
                                bmp_sz.height.max(1.0),
                                false,
                                pose.rotation_deg,
                                pose.flip_x,
                                pose.flip_y,
                                z,
                                dip_per_orig_px * ratio_w,
                                cx,
                                cy,
                                in_opacity,
                                false,
                                base_dim,
                                0.0,
                                true,
                                params.dpi,
                            );
                        }
                    } else if params.show_loading_box && hud_life_alpha > 0.02 {
                        if use_additive_dissolve {
                            self.d2d_ctx
                                .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                        }
                        let s = params.lang.strings();
                        let msg = params.loading_name.unwrap_or(s.status_loading_default);
                        let spin_sec = params
                            .now
                            .duration_since(params.open_started_at)
                            .as_secs_f32();
                        self.draw_center_status(
                            params.view_w,
                            params.view_h,
                            s.status_loading_title,
                            msg,
                            false,
                            spin_sec,
                            hud_life_alpha,
                        );
                    }
                } else if params.show_loading_box && hud_life_alpha > 0.02 {
                    if use_additive_dissolve {
                        self.d2d_ctx
                            .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                    }
                    let s = params.lang.strings();
                    let msg = params.loading_name.unwrap_or(s.status_loading_default);
                    let spin_sec = params
                        .now
                        .duration_since(params.open_started_at)
                        .as_secs_f32();
                    self.draw_center_status(
                        params.view_w,
                        params.view_h,
                        s.status_loading_title,
                        msg,
                        false,
                        spin_sec,
                        hud_life_alpha,
                    );
                }

                if use_additive_dissolve {
                    self.d2d_ctx
                        .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                }

                if let Some(fullscreen) = cinema.filter(|_| eff_dim > 0.0) {
                    self.draw_slideshow_layer(params, fullscreen, eff_dim);
                }
            }

            // ─── 图层 3：Ctrl + 左键框选局部特写框、右下角缩放迷你导航框与 360° 右上角罗盘 HUD
            // 单击播放即收起控件，不让底栏在两幅图之间下滑。
            let reg_cinema_fade = if params.is_slideshow {
                0.0
            } else {
                1.0 - smoothstep_s_curve(eff_dim / 0.36)
            };
            let reg_hud_alpha = (hud_life_alpha * reg_cinema_fade).clamp(0.0, 1.0);

            if !params.panorama_mode
                && let Some(sel) = params.selection_box
                    && reg_hud_alpha > 0.05 {
                        self.draw_selection_box(sel, params.visual_theme.accent);
                    }

            if reg_hud_alpha > 0.02 {
                if let (Some(outer), Some(inner), Some(img), Some(bmp)) = (
                    params.layout.minimap_rect,
                    params.layout.minimap_image_rect,
                    params.image,
                    self.main_bitmap.as_ref(),
                ) {
                    self.draw_minimap(
                        img,
                        bmp,
                        params.camera,
                        params.view_w,
                        params.view_h,
                        outer,
                        inner,
                        &params.visual_theme,
                        reg_hud_alpha,
                    );
                }
                if let Some(compass_rc) = params.layout.panorama_compass_rect {
                    self.draw_panorama_compass_hud(
                        compass_rc,
                        params.panorama_camera,
                        params.hovered == HitTarget::PanoramaCompass,
                        &params.visual_theme,
                        reg_hud_alpha,
                    );
                }
            }

            // ─── 图层 4：按 I 键呼出的左上角真 EXIF 玻璃卡
            if params.show_info && reg_hud_alpha > 0.02
                && let (Some(card_rc), Some(img)) = (params.layout.info_card_rect, params.image) {
                    self.draw_info_card(
                        card_rc,
                        img,
                        params.dpi,
                        params.lang,
                        &params.visual_theme,
                        reg_hud_alpha,
                    );
                }

            // ─── 图层 4b：原版 Picasa 招牌正中央悬浮缩放倍率 / 360° FOV 胶囊
            if !is_closing && reg_hud_alpha > 0.02 && params.zoom_badge_alpha > 0.01 {
                let badge_label = if params.panorama_mode {
                    format!(
                        "FOV {}°",
                        params.panorama_camera.target_fov_deg.round() as i32
                    )
                } else {
                    let zoom_pct = (params.camera.target_zoom * 100.0).round().max(1.0) as i32;
                    format!("{zoom_pct}%")
                };
                self.draw_zoom_badge(
                    params.view_w,
                    params.view_h,
                    &badge_label,
                    &params.visual_theme,
                    (params.zoom_badge_alpha * reg_hud_alpha).clamp(0.0, 1.0),
                );
            }

            // ─── 图层 5：浮层顶部轻柔拖拽抓手 + 右上角标志性费茨定律 40 DIP 关闭徽章（仅浮层态绘制）
            if !params.is_windowed && reg_hud_alpha > 0.015 {
                self.draw_overlay_drag_handle(params, reg_hud_alpha);
                self.draw_corner_close_button(params, reg_hud_alpha);
            }

            // ─── 图层 6：常规底部悬浮 HUD
            if reg_hud_alpha > 0.015 {
                let bottom_y_off =
                    (1.0 - reg_cinema_fade) * 14.0 + (1.0 - hud_close_fade) * 20.0;
                if bottom_y_off.abs() > 0.05 {
                    self.d2d_ctx
                        .SetTransform(&Matrix3x2::translation(0.0, bottom_y_off));
                }
                self.draw_bottom_status_text(params, reg_hud_alpha);
                self.draw_anim_bar(params, reg_hud_alpha);
                self.draw_toolbar_with_integrated_filmstrip(params, reg_hud_alpha);
                if bottom_y_off.abs() > 0.05 {
                    self.d2d_ctx.SetTransform(&Matrix3x2::identity());
                }
            }

            // ─── 图层 7：瞬态提示条 Toast
            if !is_closing
                && let Some(toast) = params.toast_text {
                    self.draw_toast(params.view_w, params.view_h, toast, &params.visual_theme);
                }

            self.finish_and_present()
        }
    }

    /// 把黑底和全屏照片作为一个场景叠入。使用 D2D 的临时层，不复制照片，
    /// 透明图片、画幅留黑和半透明桌面都只应用一次混合权重。
    unsafe fn draw_slideshow_layer(
        &self,
        params: &RenderFrameParams<'_>,
        pose: SlideshowPortalSnapshot,
        opacity: f32,
    ) { unsafe {
        let (bitmap, width, height, has_alpha) = match (params.image, self.main_bitmap.as_ref()) {
            (Some(img), Some(bmp)) => (bmp, img.width, img.height, img.has_alpha),
            _ => {
                let Some(thumb) = params.fallback_thumb_path.and_then(|p| self.thumb_bitmaps.get(p))
                else {
                    return;
                };
                (&thumb.bitmap, thumb.orig_w, thumb.orig_h, false)
            }
        };
        let bounds = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: params.view_w,
            bottom: params.view_h,
        };
        self.d2d_ctx.PushLayer(
            &D2D1_LAYER_PARAMETERS1 {
                contentBounds: bounds,
                maskTransform: Matrix3x2::identity(),
                opacity,
                ..Default::default()
            },
            None,
        );
        self.brush.SetColor(&color_f([0.0, 0.0, 0.0, 1.0]));
        self.d2d_ctx.FillRectangle(&bounds, &self.brush);
        self.draw_image_surface(
            bitmap,
            width as f32,
            height as f32,
            has_alpha,
            pose.rotation_deg,
            pose.flip_x,
            pose.flip_y,
            pose.zoom,
            params.camera.dip_per_image_pixel(pose.zoom),
            params.view_w * 0.5 + pose.pan_x,
            params.view_h * 0.5 + pose.pan_y,
            1.0,
            false,
            1.0,
            0.0,
            true,
            params.dpi,
        );
        self.d2d_ctx.PopLayer();
    }}

    unsafe fn finish_and_present(&self) -> Result<(), RenderError> { unsafe {
        self.d2d_ctx
            .EndDraw(None, None)
            .map_err(|e| classify_win_err("D2D EndDraw 失败", e))?;
        if let Some(sc) = self.swap_chain.as_ref() {
            let hr = sc.Present(1, Default::default());
            if hr.is_err() {
                if is_device_lost_hr(hr) {
                    return Err(RenderError::DeviceLost(format!(
                        "DXGI Present 设备丢失: {:?}",
                        hr
                    )));
                }
                return Err(RenderError::Other(format!("DXGI Present 失败: {:?}", hr)));
            }
        } else {
            self.d3d_ctx.Flush();
        }
        Ok(())
    }}

    /// 基于精确 2D 盒式高斯积分贴图的 9 宫格硬件加速投影（物理等价 2D Gaussian Blur，
    /// 四角绝对圆润无任何台阶痕，且在 4K 120Hz 任意角度旋转与弹入坍缩全程每帧耗时 < 0.03ms）
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_gaussian_box_shadow_local(
        &self,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        blur_spread_dip: f32,
        offset_y_dip: f32,
        opacity: f32,
    ) { unsafe {
        let op = opacity.clamp(0.0, 1.0);
        if op <= 0.005 {
            return;
        }
        // 纹理尺寸 192x192，其中外扩羽化带 56px，内缘过渡 16px，中心实心区 48x48
        const TEX_SZ: f32 = 192.0;
        const EDGE_SRC: f32 = 72.0; // 56px 外扩 + 16px 内收，刚好覆盖完整 erf 过渡带
        const OUTER_RATIO: f32 = 56.0 / 72.0;
        const INNER_RATIO: f32 = 16.0 / 72.0;

        let w = (right - left).max(1.0);
        let h = (bottom - top).max(1.0);
        let outer = blur_spread_dip.max(4.0);
        let max_inner_x = (w * 0.48).max(0.5);
        let max_inner_y = (h * 0.48).max(0.5);
        let inner_x = (outer * (INNER_RATIO / OUTER_RATIO)).min(max_inner_x);
        let inner_y = (outer * (INNER_RATIO / OUTER_RATIO)).min(max_inner_y);

        let dx = [
            left - outer,
            left + inner_x,
            right - inner_x,
            right + outer,
        ];
        let dy = [
            top + offset_y_dip - outer,
            top + offset_y_dip + inner_y,
            bottom + offset_y_dip - inner_y,
            bottom + offset_y_dip + outer,
        ];
        let sx = [0.0f32, EDGE_SRC, TEX_SZ - EDGE_SRC, TEX_SZ];
        let sy = [0.0f32, EDGE_SRC, TEX_SZ - EDGE_SRC, TEX_SZ];

        for row in 0..3 {
            if dy[row + 1] <= dy[row] + 0.01 {
                continue;
            }
            for col in 0..3 {
                if dx[col + 1] <= dx[col] + 0.01 {
                    continue;
                }
                let dst = D2D_RECT_F {
                    left: dx[col],
                    top: dy[row],
                    right: dx[col + 1],
                    bottom: dy[row + 1],
                };
                let src = D2D_RECT_F {
                    left: sx[col],
                    top: sy[row],
                    right: sx[col + 1],
                    bottom: sy[row + 1],
                };
                self.d2d_ctx.DrawBitmap(
                    &self.shadow_9slice,
                    Some(&dst),
                    op,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    Some(&src),
                    None,
                );
            }
        }
    }}

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_image_surface(
        &self,
        bmp: &ID2D1Bitmap1,
        img_w: f32,
        img_h: f32,
        has_alpha: bool,
        rotation_deg: f32,
        visual_flip_x: f32,
        visual_flip_y: f32,
        zoom: f32,
        dip_per_px: f32,
        raw_cx: f32,
        raw_cy: f32,
        opacity: f32,
        allow_exact_1to1: bool,
        cinema_dim: f32,
        checker_fade: f32,
        prefer_fast_linear: bool,
        dpi: f32,
    ) { unsafe {
        let bmp_sz = bmp.GetSize();
        let bmp_w = bmp_sz.width.max(1.0);
        let bmp_h = bmp_sz.height.max(1.0);
        let is_downsampled = (bmp_w - img_w).abs() > 0.5 || (bmp_h - img_h).abs() > 0.5;

        let dpi_scale = (dpi / 96.0).max(0.5);
        let is_exact_1to1 = allow_exact_1to1 && !is_downsampled && (zoom - 1.0).abs() < 0.005;
        let (cx, cy) = if is_exact_1to1 {
            let swapped = ((rotation_deg.round() as i32).rem_euclid(180) - 90).abs() < 2;
            let eff_w = if swapped { img_h } else { img_w };
            let eff_h = if swapped { img_w } else { img_h };
            let left_phys = (raw_cx * dpi_scale - eff_w * 0.5).round();
            let top_phys = (raw_cy * dpi_scale - eff_h * 0.5).round();
            (
                (left_phys + eff_w * 0.5) / dpi_scale,
                (top_phys + eff_h * 0.5) / dpi_scale,
            )
        } else {
            (raw_cx, raw_cy)
        };

        let half_w_dip = (img_w * dip_per_px * 0.5).max(0.5);
        let half_h_dip = (img_h * dip_per_px * 0.5).max(0.5);

        let fx = if visual_flip_x.abs() < 0.02 {
            0.02 * visual_flip_x.signum()
        } else {
            visual_flip_x
        };
        let fy = if visual_flip_y.abs() < 0.02 {
            0.02 * visual_flip_y.signum()
        } else {
            visual_flip_y
        };
        let dip_orient_mat = matrix_scale(fx, fy)
            * Matrix3x2::rotation(rotation_deg)
            * Matrix3x2::translation(cx, cy);

        // 原版 Picasa 纯净无白边悬浮质感：双层高斯 9 宫格落影紧贴照片真实边缘（柔和环境投影 + 贴边接触投影）
        let frame_vis = (1.0 - cinema_dim).clamp(0.0, 1.0);
        if frame_vis > 0.01 {
            let shadow_mat = matrix_scale(fx.abs(), fy.abs())
                * Matrix3x2::rotation(rotation_deg)
                * Matrix3x2::translation(cx, cy);
            self.d2d_ctx.SetTransform(&shadow_mat);
            let base_op = (opacity.powf(1.15) * frame_vis).clamp(0.0, 1.0);
            self.draw_gaussian_box_shadow_local(
                -half_w_dip,
                -half_h_dip,
                half_w_dip,
                half_h_dip,
                PHOTO_SHADOW_AMBIENT_SPREAD_DIP,
                PHOTO_SHADOW_AMBIENT_OFFSET_Y_DIP,
                PHOTO_SHADOW_AMBIENT_OPACITY * base_op,
            );
            self.draw_gaussian_box_shadow_local(
                -half_w_dip,
                -half_h_dip,
                half_w_dip,
                half_h_dip,
                PHOTO_SHADOW_CONTACT_SPREAD_DIP,
                PHOTO_SHADOW_CONTACT_OFFSET_Y_DIP,
                PHOTO_SHADOW_CONTACT_OPACITY * base_op,
            );
        }

        let tex_mat = matrix_scale(dip_per_px * fx, dip_per_px * fy)
            * Matrix3x2::rotation(rotation_deg)
            * Matrix3x2::translation(cx, cy);
        self.d2d_ctx.SetTransform(&tex_mat);

        let dst_px_rect = D2D_RECT_F {
            left: -img_w * 0.5,
            top: -img_h * 0.5,
            right: img_w * 0.5,
            bottom: img_h * 0.5,
        };

        let eff_checker_alpha = (0.94 * opacity * checker_fade.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        if has_alpha && eff_checker_alpha > 0.01 {
            let inv_s = (1.0 / dip_per_px.max(0.01)).clamp(0.02, 50.0);
            self.checker_brush
                .SetTransform(&matrix_scale(inv_s, inv_s));
            self.checker_brush.SetOpacity(eff_checker_alpha);
            self.d2d_ctx
                .FillRectangle(&dst_px_rect, &self.checker_brush);
        }

        // src_rect 严格取实际上传的 GPU 纹理尺寸（兼容超长图降采样后按原始比例完整绘制）
        let src_rect = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: bmp_w,
            bottom: bmp_h,
        };
        let interp = if should_use_crisp_nearest_neighbor(
            bmp_w,
            bmp_h,
            zoom,
            is_exact_1to1,
            is_downsampled,
        ) {
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else if prefer_fast_linear {
            D2D1_INTERPOLATION_MODE_LINEAR
        } else {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        };
        self.d2d_ctx.DrawBitmap(
            bmp,
            Some(&dst_px_rect),
            opacity.clamp(0.0, 1.0),
            interp,
            Some(&src_rect),
            None,
        );

        // 透明素材保持克制微亮轮廓线；不透明图片彻底无白边与外框线，干净贴合高斯边缘阴影
        if frame_vis > 0.01 && has_alpha {
            self.d2d_ctx.SetTransform(&dip_orient_mat);
            let border_rc = D2D_RECT_F {
                left: -half_w_dip + 0.5,
                top: -half_h_dip + 0.5,
                right: half_w_dip - 0.5,
                bottom: half_h_dip - 0.5,
            };
            self.brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.24 * opacity * frame_vis,
            });
            self.d2d_ctx
                .DrawRectangle(&border_rc, &self.brush, 1.2, None);
        }

        self.d2d_ctx.SetTransform(&Matrix3x2::identity());
    }}
}
