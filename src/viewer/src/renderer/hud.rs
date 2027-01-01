use super::helpers::*;
use super::*;

impl ViewerRenderer {
    #[cfg(test)]
    pub(crate) fn caption_dwrite_handles(&self) -> (&IDWriteFactory, &IDWriteTextFormat) {
        (&self.dwrite, &self.fmt_status_bold_ltr)
    }

    /// 原版 Picasa 招牌正中央缩放倍率 / 360° 视场角全天候暗曜石微晶药丸胶囊（停止缩放后柔和淡出）
    pub(super) unsafe fn draw_zoom_badge(
        &self,
        view_w: f32,
        view_h: f32,
        label: &str,
        visual: &ViewerVisualTheme,
        alpha: f32,
    ) { unsafe {
        draw_zoom_badge_pill(
            &self.d2d_ctx,
            &self.dwrite,
            &self.brush,
            &self.fmt_zoom_badge,
            view_w,
            view_h,
            label,
            alpha,
            self.text_scale_factor,
            visual,
        );
    }}

    /// 360° 全景模式专属右上角微晶玻璃罗盘与视场角胶囊（单击一键平滑回正水平中心）
    pub(super) unsafe fn draw_panorama_compass_hud(
        &self,
        rc: RectF,
        cam: &PanoramaCamera,
        is_hover: bool,
        visual: &ViewerVisualTheme,
        alpha: f32,
    ) { unsafe {
        draw_hud_pill_surface(
            &self.d2d_ctx,
            &self.brush,
            rc,
            alpha,
            is_hover,
            Some(visual),
        );

        // 左侧实时旋转矢量罗盘
        let cx = rc.left + 19.0;
        let cy = rc.center_y();
        let dial_r = 9.5f32;
        self.brush
            .SetColor(&color_alpha([1.0, 1.0, 1.0, 0.26], alpha));
        self.d2d_ctx.DrawEllipse(
            &D2D1_ELLIPSE {
                point: p2(cx, cy),
                radiusX: dial_r,
                radiusY: dial_r,
            },
            &self.brush,
            1.1,
            None,
        );
        // 12 点钟正前方微刻度点
        self.brush
            .SetColor(&color_alpha([1.0, 1.0, 1.0, 0.72], alpha));
        self.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: p2(cx, cy - dial_r),
                radiusX: 1.15,
                radiusY: 1.15,
            },
            &self.brush,
        );

        // 磁针随相机偏航角反向实时旋转（朝上代表回正到初始 0° 正前方）
        let angle = (-cam.heading_deg()).to_radians();
        let sin_a = angle.sin();
        let cos_a = angle.cos();
        let rot_pt = |lx: f32, ly: f32| -> D2D_POINT_2F {
            p2(cx + lx * cos_a - ly * sin_a, cy + lx * sin_a + ly * cos_a)
        };
        let tip_n = rot_pt(0.0, -7.2);
        let tip_s = rot_pt(0.0, 7.0);
        let side_l = rot_pt(-2.5, 0.0);
        let side_r = rot_pt(2.5, 0.0);

        if let Ok(n_geom) = self.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = n_geom.Open() {
                sink.BeginFigure(tip_n, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(side_r);
                sink.AddLine(side_l);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    self.brush
                        .SetColor(&color_alpha([0.98, 0.42, 0.32, 0.98], alpha));
                    self.d2d_ctx.FillGeometry(&n_geom, &self.brush, None);
                }
            }
        if let Ok(s_geom) = self.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = s_geom.Open() {
                sink.BeginFigure(tip_s, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(side_l);
                sink.AddLine(side_r);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    self.brush
                        .SetColor(&color_alpha([0.84, 0.88, 0.94, 0.56], alpha));
                    self.d2d_ctx.FillGeometry(&s_geom, &self.brush, None);
                }
            }
        self.brush
            .SetColor(&color_alpha([1.0, 1.0, 1.0, 0.96], alpha));
        self.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: p2(cx, cy),
                radiusX: 1.5,
                radiusY: 1.5,
            },
            &self.brush,
        );

        // 右侧清晰等宽数字显示当前视场角（如 `75°`，0 本地化截断风险）
        let fov_text = format!("{}°", cam.fov_deg.round() as i32);
        let wt = to_wide(&fov_text);
        self.brush
            .SetColor(&color_alpha(COLOR_TEXT_PRIMARY, alpha));
        self.d2d_ctx.DrawText(
            &wt[..wt.len() - 1],
            &self.fmt_mono_center,
            &D2D_RECT_F {
                left: rc.left + 35.0,
                top: rc.top,
                right: rc.right - 10.0,
                bottom: rc.bottom,
            },
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );
    }}

    pub(super) unsafe fn draw_selection_box(&self, raw: RectF, accent: [f32; 4]) { unsafe {
        let r = raw.normalized();
        if r.width() < 2.0 || r.height() < 2.0 {
            return;
        }
        self.brush.SetColor(&color_alpha(accent, 0.16));
        self.d2d_ctx.FillRectangle(&to_d2d_rect(r), &self.brush);
        self.brush.SetColor(&color_alpha(accent, 0.92));
        self.d2d_ctx
            .DrawRectangle(&to_d2d_rect(r), &self.brush, 1.5, None);
    }}

    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_minimap(
        &self,
        img: &SharedImage,
        bmp: &ID2D1Bitmap1,
        camera: &ViewportCamera,
        view_w: f32,
        view_h: f32,
        outer: RectF,
        inner: RectF,
        visual: &ViewerVisualTheme,
        alpha: f32,
    ) { unsafe {
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(outer),
            radiusX: 8.0,
            radiusY: 8.0,
        };
        let panel_bg = if visual.high_contrast { visual.panel_bg } else { COLOR_PANEL_BG };
        let panel_border = if visual.high_contrast { visual.panel_border } else { COLOR_PANEL_BORDER };
        self.brush.SetColor(&color_alpha(panel_bg, alpha));
        self.d2d_ctx.FillRoundedRectangle(&rr, &self.brush);
        self.brush.SetColor(&color_alpha(panel_border, alpha));
        self.d2d_ctx
            .DrawRoundedRectangle(&rr, &self.brush, 1.0, None);

        let cx = inner.center_x();
        let cy = inner.center_y();
        let (eff_w, eff_h) = camera.effective_dims(img.width as f32, img.height as f32);
        let scale = (inner.width() / eff_w).min(inner.height() / eff_h);
        let fx = if camera.flip_x { -1.0 } else { 1.0 };
        let fy = if camera.flip_y { -1.0 } else { 1.0 };
        let mat = matrix_scale(scale * fx, scale * fy)
            * Matrix3x2::rotation(camera.rotation.degrees())
            * Matrix3x2::translation(cx, cy);
        self.d2d_ctx.SetTransform(&mat);
        let dst = D2D_RECT_F {
            left: -(img.width as f32) * 0.5,
            top: -(img.height as f32) * 0.5,
            right: (img.width as f32) * 0.5,
            bottom: (img.height as f32) * 0.5,
        };
        self.d2d_ctx.DrawBitmap(
            bmp,
            Some(&dst),
            0.94 * alpha,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
        self.d2d_ctx.SetTransform(&Matrix3x2::identity());

        let norm = camera.normalized_visible_window(
            img.width as f32,
            img.height as f32,
            view_w,
            view_h,
        );
        let vp_rc = D2D_RECT_F {
            left: inner.left + norm.left * inner.width(),
            top: inner.top + norm.top * inner.height(),
            right: inner.left + norm.right * inner.width(),
            bottom: inner.top + norm.bottom * inner.height(),
        };
        self.brush.SetColor(&color_alpha(visual.accent, 0.18 * alpha));
        self.d2d_ctx.FillRectangle(&vp_rc, &self.brush);
        self.brush.SetColor(&color_alpha(visual.accent, alpha));
        self.d2d_ctx.DrawRectangle(&vp_rc, &self.brush, 1.6, None);
    }}

    /// 底部正上方微文件名与按钮悬停提示共享全天候暗曜石微晶胶囊 (ss/statustext)
    pub(super) unsafe fn draw_bottom_status_text(&self, params: &RenderFrameParams<'_>, alpha: f32) { unsafe {
        let hovered_tip = params
            .layout
            .hovered_status_tip(params.hovered, params.lang);
        draw_bottom_caption_pill(&BottomCaptionDrawContext {
            d2d_ctx: &self.d2d_ctx,
            dwrite: &self.dwrite,
            primary_brush: &self.brush,
            meta_brush: &self.pill_meta_brush,
            sep_brush: &self.pill_sep_brush,
            fmt_tip: &self.fmt_status_bold,
            fmt_ltr: &self.fmt_status_bold_ltr,
            fmt_mono: &self.fmt_mono_center,
            caption_bounds: params.layout.caption_rect,
            hovered_tip,
            hovered: params.hovered,
            current_index: params.current_index,
            sibling_paths: params.sibling_paths,
            image: params.image,
            camera: params.camera,
            alpha,
            is_rtl: params.lang.is_rtl(),
            text_scale_factor: self.text_scale_factor,
            visual_theme: &params.visual_theme,
        });
    }}

    /// 浮层态顶部中央极简克制拖拽抓手
    pub(super) unsafe fn draw_overlay_drag_handle(&self, params: &RenderFrameParams<'_>, alpha: f32) { unsafe {
        let Some(rc) = params.layout.top_drag_handle_rect else {
            return;
        };
        draw_overlay_drag_handle_pill(
            &self.d2d_ctx,
            &self.brush,
            rc,
            params.hovered == HitTarget::OverlayDragHandle,
            alpha,
        );
    }}

    pub(super) unsafe fn draw_corner_close_button(&self, params: &RenderFrameParams<'_>, alpha: f32) { unsafe {
        let h = params.close_hover_anim.clamp(0.0, 1.0);
        let r = params.layout.close_corner_radius;
        let origin = p2(params.view_w, 0.0);

        // 透明桌面上保留背景明暗，纯色幕布上加强对比。悬停只调整亮度，
        // RGB 等量提升，合成后约增加 14 个灰阶，不改变扇形和 × 的位置。
        let opacity = match params.backdrop {
            BackdropMode::PicasaGlass => 0.40,
            BackdropMode::SolidDark => 0.85,
            BackdropMode::SoftLight => 0.68,
        };
        let gray = 0.12 + (14.0 / 255.0) * h / opacity;
        self.brush.SetColor(&color_alpha([gray, gray, gray, opacity], alpha));
        self.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE { point: origin, radiusX: r, radiusY: r },
            &self.brush,
        );
        let offset = r * 0.375;
        let ccx = params.view_w - offset;
        let ccy = offset;
        let cr = r * 0.125;
        self.brush.SetColor(&color_alpha([1.0, 1.0, 1.0, 0.94 + 0.06 * h], alpha));
        self.d2d_ctx.DrawLine(
            p2(ccx - cr, ccy - cr),
            p2(ccx + cr, ccy + cr),
            &self.brush,
            2.0,
            &self.stroke_round,
        );
        self.d2d_ctx.DrawLine(
            p2(ccx + cr, ccy - cr),
            p2(ccx - cr, ccy + cr),
            &self.brush,
            2.0,
            &self.stroke_round,
        );
    }}

    pub(super) unsafe fn draw_toolbar_with_integrated_filmstrip(
        &self,
        params: &RenderFrameParams<'_>,
        alpha: f32,
    ) { unsafe {
        let bar = params.layout.toolbar_rect;

        // 底栏渐变复用同一支画刷。
        if let Some(bar_grad) = self.bar_grad_brush.as_ref() {
            bar_grad.SetStartPoint(p2(bar.left, bar.top));
            bar_grad.SetEndPoint(p2(bar.left, bar.bottom));
            bar_grad.SetOpacity(alpha.clamp(0.0, 1.0));
            self.d2d_ctx.FillRectangle(&to_d2d_rect(bar), bar_grad);
        } else {
            self.brush.SetColor(&color_alpha(COLOR_BAR_BG, alpha));
            self.d2d_ctx.FillRectangle(&to_d2d_rect(bar), &self.brush);
        }
        self.brush
            .SetColor(&color_alpha(COLOR_PANEL_TOP_SHEEN, alpha));
        self.d2d_ctx.DrawLine(
            p2(bar.left, bar.top + 0.5),
            p2(bar.right, bar.top + 0.5),
            &self.brush,
            1.0,
            None,
        );

        self.draw_integrated_filmstrip(params, alpha);

        // 银色双翼从球后伸出，最后绘制水晶球。
        for circle in [false, true] {
            for btn in &params.layout.buttons {
                if btn.emphasized_circle == circle {
                    self.draw_toolbar_button(btn, params, alpha);
                }
            }
        }
    }}

    unsafe fn draw_integrated_filmstrip(&self, params: &RenderFrameParams<'_>, alpha: f32) { unsafe {
        if !params.open_anim_armed {
            return;
        }
        let Some(strip_rc) = params.layout.filmstrip_rect else {
            return;
        };
        let strip_cx = strip_rc.center_x();
        let bar_bottom = params.layout.toolbar_rect.bottom;
        let half_w = (strip_rc.width() * 0.5).max(1.0);
        let since_open = params
            .now
            .duration_since(params.open_started_at)
            .as_secs_f32();
        let wave_elapsed = since_open - THUMB_WAVE_START_DELAY_SEC;

        for pass_current in [false, true] {
            let mut band_left = f32::INFINITY;
            let mut band_right = f32::NEG_INFINITY;
            let mut band_top = f32::INFINITY;
            for item in &params.layout.filmstrip_items {
                if item.is_current != pass_current {
                    continue;
                }
                let pitch = (item.rect.width() + FILMSTRIP_ITEM_GAP_DIP).max(1.0);
                let slot_dist = (item.rect.center_x() - strip_cx).abs() / pitch;

                let wave_delay = (slot_dist * THUMB_INITIAL_STAGGER_SEC).min(THUMB_MAX_STAGGER_SEC);
                let wave_t =
                    ((wave_elapsed - wave_delay) / THUMB_ITEM_GROW_DURATION_SEC).clamp(0.0, 1.0);

                let born_t = params
                    .sibling_paths
                    .get(item.index)
                    .and_then(|p| self.thumb_born_at.get(p))
                    .map(|born| {
                        (params.now.duration_since(*born).as_secs_f32()
                            / THUMB_ITEM_GROW_DURATION_SEC)
                            .clamp(0.0, 1.0)
                    })
                    .unwrap_or(0.0);

                // 当前格始终留在原位，中心点、尺寸不参与两翼的弹跳。
                let local_t = if item.is_current { 1.0 } else { wave_t.min(born_t) };
                if local_t <= 0.01 {
                    continue;
                }
                let grow_scale_eased = ease_out_back_soft(local_t);
                let grow_pos_eased = ease_out_cubic(local_t);
                let grow_alpha = (local_t / 0.22).clamp(0.0, 1.0);

                let hover_k = self
                    .thumb_hover_anim
                    .get(&item.index)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let emph_scale = if item.is_current { 1.0 } else { 1.0 + 0.04 * hover_k };
                let lift_y = if item.is_current { 0.0 } else { -2.0 * hover_k };

                let grow_scale = (0.06 + 0.94 * grow_scale_eased).max(0.04) * emph_scale;
                let cur_w = item.rect.width() * grow_scale;
                let cur_h = item.rect.height() * grow_scale;
                let cx_i = item.rect.center_x();
                let cy_i = item.rect.center_y() + (1.0 - grow_pos_eased) * 10.0 + lift_y;
                let draw_rect = RectF::new(
                    cx_i - cur_w * 0.5,
                    cy_i - cur_h * 0.5,
                    cx_i + cur_w * 0.5,
                    cy_i + cur_h * 0.5,
                );

                let dist_ratio = ((draw_rect.center_x() - strip_cx).abs() / half_w).clamp(0.0, 1.0);
                let edge_fade = if dist_ratio > 0.74 {
                    (1.0 - (dist_ratio - 0.74) / 0.26).clamp(0.08, 1.0)
                } else {
                    1.0
                };
                let center_fade = if item.is_current {
                    1.0
                } else {
                    smoothstep_s_curve((slot_dist / 0.96).min(1.0))
                };
                let item_alpha = alpha * edge_fade * grow_alpha * center_fade;
                if item_alpha < 0.005 {
                    continue;
                }

                self.brush
                    .SetColor(&color_alpha([0.10, 0.104, 0.112, 0.74], item_alpha));
                self.d2d_ctx
                    .FillRectangle(&to_d2d_rect(draw_rect), &self.brush);

                if let Some(path) = params.sibling_paths.get(item.index) {
                    if let Some(ut) = self.thumb_bitmaps.get(path) {
                        let tbmp = &ut.bitmap;
                        let sz = tbmp.GetSize();
                        let src = thumbnail_source(sz.width, sz.height, draw_rect);
                        let dst = to_d2d_rect(draw_rect);
                        let bmp_bright = if item.is_current {
                            1.0
                        } else {
                            FILMSTRIP_DIM_OPACITY + (0.90 - FILMSTRIP_DIM_OPACITY) * hover_k
                        };
                        self.d2d_ctx.DrawBitmap(
                            tbmp,
                            Some(&dst),
                            item_alpha * bmp_bright,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            Some(&src),
                            None,
                        );

                        // 底部镜面倒影：仅绘制翻转缩略图，渐变遮罩合并到循环外整条单次绘制
                        let refl_top = draw_rect.bottom;
                        let refl_h = (bar_bottom - refl_top).max(0.0);
                        if refl_h > 2.0 {
                            let refl_clip = D2D_RECT_F {
                                left: draw_rect.left,
                                top: refl_top,
                                right: draw_rect.right,
                                bottom: bar_bottom,
                            };
                            self.d2d_ctx.PushAxisAlignedClip(
                                &refl_clip,
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                            );
                            let mut prev_mat = Matrix3x2::identity();
                            self.d2d_ctx.GetTransform(&mut prev_mat);
                            let flip_y = Matrix3x2 {
                                m11: 1.0,
                                m12: 0.0,
                                m21: 0.0,
                                m22: -1.0,
                                m31: 0.0,
                                m32: refl_top + dst.bottom,
                            };
                            self.d2d_ctx.SetTransform(&(flip_y * prev_mat));
                            self.d2d_ctx.DrawBitmap(
                                tbmp,
                                Some(&dst),
                                item_alpha * bmp_bright * 0.31,
                                D2D1_INTERPOLATION_MODE_LINEAR,
                                Some(&src),
                                None,
                            );
                            self.d2d_ctx.SetTransform(&prev_mat);
                            self.d2d_ctx.PopAxisAlignedClip();

                            band_left = band_left.min(draw_rect.left);
                            band_right = band_right.max(draw_rect.right);
                            band_top = band_top.min(refl_top);
                        }
                    } else if self.failed_thumbs.contains(path) {
                        self.brush
                            .SetColor(&color_alpha([0.05, 0.052, 0.058, 0.92], item_alpha));
                        self.d2d_ctx
                            .FillRectangle(&to_d2d_rect(draw_rect), &self.brush);
                        let line_half = (draw_rect.width() * 0.16).clamp(4.0, 9.0);
                        let lcx = draw_rect.center_x();
                        let lcy = draw_rect.center_y() - 3.0;
                        self.brush
                            .SetColor(&color_alpha([0.85, 0.24, 0.24, 0.78], item_alpha));
                        self.d2d_ctx.DrawLine(
                            p2(lcx - line_half, lcy),
                            p2(lcx + line_half, lcy),
                            &self.brush,
                            1.8,
                            &self.stroke_round,
                        );
                    }
                }

                if item.is_current || hover_k > 0.02 {
                    let (pad, stroke, opacity) = if item.is_current {
                        (0.0, 1.6, 0.98)
                    } else {
                        (0.0, 1.0, 0.66 * hover_k)
                    };
                    self.brush.SetColor(&color_alpha([1.0, 1.0, 1.0, opacity], item_alpha));
                    self.d2d_ctx.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: draw_rect.left - pad,
                                top: draw_rect.top - pad,
                                right: draw_rect.right + pad,
                                bottom: draw_rect.bottom + pad,
                            },
                            radiusX: 3.0,
                            radiusY: 3.0,
                        },
                        &self.brush,
                        stroke,
                        None,
                    );
                }
            }

            // 整条胶片带倒影区合并单次预缓存线性渐变遮罩（0 帧内 COM 渐变刷创建）
            if band_right > band_left && bar_bottom > band_top + 1.0
                && let Some(fade_grad) = self.refl_fade_brush.as_ref() {
                    fade_grad.SetStartPoint(p2(band_left, band_top));
                    fade_grad.SetEndPoint(p2(band_left, bar_bottom));
                    fade_grad.SetOpacity(alpha.clamp(0.0, 1.0));
                    let band_rc = D2D_RECT_F {
                        left: band_left,
                        top: band_top,
                        right: band_right,
                        bottom: bar_bottom,
                    };
                    self.d2d_ctx.FillRectangle(&band_rc, fade_grad);
                }
        }
    }}

    unsafe fn draw_toolbar_button(
        &self,
        btn: &ToolbarButtonLayout,
        params: &RenderFrameParams<'_>,
        alpha: f32,
    ) { unsafe {
        let is_hover = params.hovered == HitTarget::ToolbarButton(btn.action);
        let cx = btn.rect.center_x();
        let cy = btn.rect.center_y();

        if btn.emphasized_circle {
            let hover = params.play_hover_anim.clamp(0.0, 1.0);
            let r = btn.rect.width() * 0.5 * (1.0 + 0.05 * hover);
            let ball = D2D1_ELLIPSE { point: p2(cx, cy), radiusX: r, radiusY: r };
            for (spread, a) in [(3.0, 0.20), (1.4, 0.48)] {
                self.brush.SetColor(&color_alpha([0.0, 0.0, 0.0, a], alpha));
                self.d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: p2(cx, cy + 1.0),
                        radiusX: r + spread,
                        radiusY: r + spread,
                    },
                    &self.brush,
                );
            }
            if let Some(body) = &self.sphere_brush {
                body.SetStartPoint(p2(cx, cy - r));
                body.SetEndPoint(p2(cx, cy + r));
                body.SetOpacity(alpha);
                self.d2d_ctx.FillEllipse(&ball, body);
            } else {
                self.brush.SetColor(&color_alpha([0.28, 0.32, 0.38, 1.0], alpha));
                self.d2d_ctx.FillEllipse(&ball, &self.brush);
            }
            if let (Some(cap), Some(gloss)) = (&self.geoms.crystal_cap_unit, &self.cap_brush) {
                gloss.SetStartPoint(p2(0.0, -1.0));
                gloss.SetEndPoint(p2(0.0, -0.10));
                gloss.SetOpacity(alpha * (0.82 + 0.18 * hover));
                let mut prev = Matrix3x2::identity();
                self.d2d_ctx.GetTransform(&mut prev);
                let scale = r - 1.0;
                self.d2d_ctx.SetTransform(
                    &(matrix_scale(scale, scale) * Matrix3x2::translation(cx, cy) * prev),
                );
                self.d2d_ctx.FillGeometry(cap, gloss, None);
                self.d2d_ctx.SetTransform(&prev);
            }
            self.brush.SetColor(&color_alpha([0.94, 0.97, 1.0, 0.66 + hover * 0.32], alpha));
            self.d2d_ctx.DrawEllipse(&ball, &self.brush, 1.0, None);
            self.brush.SetColor(&color_alpha([0.0, 0.0, 0.0, 0.50], alpha));
            self.draw_play_triangle(cx + 1.0, cy + 1.2, r * 0.40);
            self.brush.SetColor(&color_alpha([1.0; 4], alpha));
            self.draw_play_triangle(cx + 1.0, cy, r * 0.40);
            return;
        }

        if matches!(btn.action, ToolbarAction::PrevImage | ToolbarAction::NextImage) {
            let wing = if btn.action == ToolbarAction::PrevImage {
                &self.geoms.wing_left
            } else {
                &self.geoms.wing_right
            };
            if let Some(geom) = wing {
                let mut prev = Matrix3x2::identity();
                self.d2d_ctx.GetTransform(&mut prev);
                let x = params.layout.center_pod_rect.center_x();
                self.d2d_ctx.SetTransform(&(Matrix3x2::translation(x, cy) * prev));
                self.brush.SetColor(&color_alpha([0.02, 0.025, 0.03, 0.65], alpha));
                self.d2d_ctx.DrawGeometry(geom, &self.brush, 2.0, &self.stroke_round);
                if let Some(metal) = &self.wing_brush {
                    metal.SetStartPoint(p2(0.0, -14.8));
                    metal.SetEndPoint(p2(0.0, 14.8));
                    metal.SetOpacity(alpha);
                    self.d2d_ctx.FillGeometry(geom, metal, None);
                }
                if is_hover || self.wing_brush.is_none() {
                    self.brush.SetColor(&color_alpha([1.0; 4], alpha * 0.65));
                    self.d2d_ctx.FillGeometry(geom, &self.brush, None);
                }
                self.d2d_ctx.SetTransform(&prev);
            }
            return;
        }

        let key = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: btn.rect.left + 0.5,
                top: btn.rect.top + 0.5,
                right: btn.rect.right - 0.5,
                bottom: btn.rect.bottom - 0.5,
            },
            radiusX: 6.0,
            radiusY: 6.0,
        };
        if let Some(glass) = &self.key_brush {
            glass.SetStartPoint(p2(cx, btn.rect.top));
            glass.SetEndPoint(p2(cx, btn.rect.bottom));
            glass.SetOpacity(alpha);
            self.d2d_ctx.FillRoundedRectangle(&key, glass);
        } else {
            self.brush.SetColor(&color_alpha(COLOR_PANEL_BG, alpha));
            self.d2d_ctx.FillRoundedRectangle(&key, &self.brush);
        }
        if btn.active || is_hover {
            let tint = if btn.active { [0.43, 0.69, 1.0, 0.32] } else { [1.0, 1.0, 1.0, 0.14] };
            self.brush.SetColor(&color_alpha(tint, alpha));
            self.d2d_ctx.FillRoundedRectangle(&key, &self.brush);
        }
        let edge = if is_hover || btn.active { 0.76 } else { 0.33 };
        self.brush.SetColor(&color_alpha([0.86, 0.90, 0.96, edge], alpha));
        self.d2d_ctx.DrawRoundedRectangle(&key, &self.brush, 1.0, None);
        let icon = if is_hover || btn.active { [1.0; 4] } else { [0.85, 0.88, 0.92, 1.0] };
        self.brush.SetColor(&color_alpha(icon, alpha));
        self.draw_vector_icon(btn.action, btn.rect, btn.active, params.anim_speed, alpha);

        // 自动识别到 360° 全景图时的克制微光提示圆点（提醒用户可一键切换全景沉浸模式）
        if btn.hint_dot {
            let dot_pt = p2(btn.rect.right - 4.6, btn.rect.top + 4.6);
            self.brush
                .SetColor(&color_alpha([0.06, 0.07, 0.09, 0.92], alpha));
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_pt,
                    radiusX: 3.3,
                    radiusY: 3.3,
                },
                &self.brush,
            );
            self.brush.SetColor(&color_alpha(params.visual_theme.accent, alpha));
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: dot_pt,
                    radiusX: 2.3,
                    radiusY: 2.3,
                },
                &self.brush,
            );
        }
    }}

    pub(super) unsafe fn draw_anim_bar(&self, params: &RenderFrameParams<'_>, alpha: f32) { unsafe {
        let Some(bar) = params.layout.anim_bar_rect else {
            return;
        };
        let Some(img) = params.image else {
            return;
        };
        draw_rounded_card_shadow(&self.d2d_ctx, &self.brush, bar, 8.0, alpha);
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(bar),
            radiusX: 8.0,
            radiusY: 8.0,
        };
        self.brush
            .SetColor(&color_alpha(COLOR_PANEL_BG, alpha * 0.92));
        self.d2d_ctx.FillRoundedRectangle(&rr, &self.brush);
        self.brush.SetColor(&color_alpha(COLOR_HUD_PILL_BORDER, alpha));
        self.d2d_ctx
            .DrawRoundedRectangle(&rr, &self.brush, 1.0, None);

        if let Some(sc) = params.layout.anim_scrubber_rect {
            let cy = sc.center_y();
            let x0 = sc.left + 4.0;
            let x1 = sc.right - 4.0;
            let total = img.frames.len().max(1);
            let frac = if total > 1 {
                (params.frame_index as f32) / ((total - 1) as f32)
            } else {
                0.0
            };
            let kx = x0 + (x1 - x0) * frac.clamp(0.0, 1.0);
            self.brush
                .SetColor(&color_alpha([1.0, 1.0, 1.0, 0.20], alpha));
            self.d2d_ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: cy - 2.0,
                        right: x1,
                        bottom: cy + 2.0,
                    },
                    radiusX: 2.0,
                    radiusY: 2.0,
                },
                &self.brush,
            );
            self.brush.SetColor(&color_alpha(params.visual_theme.accent, alpha));
            self.d2d_ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: cy - 2.0,
                        right: kx.max(x0 + 2.0),
                        bottom: cy + 2.0,
                    },
                    radiusX: 2.0,
                    radiusY: 2.0,
                },
                &self.brush,
            );
            self.brush.SetColor(&color_alpha(COLOR_TEXT_PRIMARY, alpha));
            self.d2d_ctx.FillEllipse(
                &D2D1_ELLIPSE {
                    point: p2(kx, cy),
                    radiusX: 4.5,
                    radiusY: 4.5,
                },
                &self.brush,
            );
        }

        if let Some(lbl_rc) = params.layout.anim_frame_label_rect {
            let txt = format!("{}/{}", params.frame_index + 1, img.frames.len());
            let w = to_wide(&txt);
            self.brush
                .SetColor(&color_alpha(COLOR_TEXT_SECONDARY, alpha));
            self.d2d_ctx.DrawText(
                &w[..w.len() - 1],
                &self.fmt_mono_center,
                &to_d2d_rect(lbl_rc),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }

        for btn in &params.layout.anim_buttons {
            self.draw_toolbar_button(btn, params, alpha);
        }
    }}

    unsafe fn draw_play_triangle(&self, cx: f32, cy: f32, r: f32) { unsafe {
        if let Some(geom) = self.geoms.play_tri_unit.as_ref() {
            let mut prev_mat = Matrix3x2::identity();
            self.d2d_ctx.GetTransform(&mut prev_mat);
            self.d2d_ctx
                .SetTransform(&(matrix_scale(r, r) * Matrix3x2::translation(cx, cy) * prev_mat));
            self.d2d_ctx.FillGeometry(geom, &self.brush, None);
            self.d2d_ctx.SetTransform(&prev_mat);
        }
    }}

    /// 经典旋转矢量图标（复用预烘焙几何体，0 帧内路径分配）
    unsafe fn draw_rotate_icon(&self, cx: f32, cy: f32, ccw: bool) { unsafe {
        let (arc, head) = if ccw {
            (
                self.geoms.rot_ccw_arc.as_ref(),
                self.geoms.rot_ccw_head.as_ref(),
            )
        } else {
            (
                self.geoms.rot_cw_arc.as_ref(),
                self.geoms.rot_cw_head.as_ref(),
            )
        };
        let mut prev_mat = Matrix3x2::identity();
        self.d2d_ctx.GetTransform(&mut prev_mat);
        self.d2d_ctx
            .SetTransform(&(Matrix3x2::translation(cx, cy) * prev_mat));
        if let Some(a) = arc {
            self.d2d_ctx
                .DrawGeometry(a, &self.brush, 1.7, &self.stroke_flat);
        }
        if let Some(h) = head {
            self.d2d_ctx.FillGeometry(h, &self.brush, None);
        }
        self.d2d_ctx.SetTransform(&prev_mat);
    }}

    /// 专业图像软件高辨识度「对称轴双三角镜像」水平/垂直翻转图标（复用预烘焙几何体）
    unsafe fn draw_flip_icon(&self, cx: f32, cy: f32, horizontal: bool, alpha: f32) { unsafe {
        let cur_col = self.brush.GetColor();
        let mut prev_mat = Matrix3x2::identity();
        self.d2d_ctx.GetTransform(&mut prev_mat);
        self.d2d_ctx
            .SetTransform(&(Matrix3x2::translation(cx, cy) * prev_mat));
        if horizontal {
            self.d2d_ctx.DrawLine(
                p2(0.0, -6.4),
                p2(0.0, 6.4),
                &self.brush,
                1.35,
                &self.stroke_round,
            );
            if let Some(g) = self.geoms.flip_h_left.as_ref() {
                self.d2d_ctx.FillGeometry(g, &self.brush, None);
            }
            if let Some(g) = self.geoms.flip_h_right.as_ref() {
                self.brush.SetColor(&D2D1_COLOR_F {
                    r: cur_col.r,
                    g: cur_col.g,
                    b: cur_col.b,
                    a: cur_col.a * 0.25 * alpha.max(0.5),
                });
                self.d2d_ctx.FillGeometry(g, &self.brush, None);
                self.brush.SetColor(&cur_col);
                self.d2d_ctx
                    .DrawGeometry(g, &self.brush, 1.3, &self.stroke_round);
            }
        } else {
            self.d2d_ctx.DrawLine(
                p2(-6.8, 0.0),
                p2(6.8, 0.0),
                &self.brush,
                1.35,
                &self.stroke_round,
            );
            if let Some(g) = self.geoms.flip_v_top.as_ref() {
                self.d2d_ctx.FillGeometry(g, &self.brush, None);
            }
            if let Some(g) = self.geoms.flip_v_bot.as_ref() {
                self.brush.SetColor(&D2D1_COLOR_F {
                    r: cur_col.r,
                    g: cur_col.g,
                    b: cur_col.b,
                    a: cur_col.a * 0.25 * alpha.max(0.5),
                });
                self.d2d_ctx.FillGeometry(g, &self.brush, None);
                self.brush.SetColor(&cur_col);
                self.d2d_ctx
                    .DrawGeometry(g, &self.brush, 1.3, &self.stroke_round);
            }
        }
        self.d2d_ctx.SetTransform(&prev_mat);
    }}

    /// 极简高辨识度「四角取景扫描框 + 排版文字行」矢量 OCR 图标（复用预烘焙取景框几何体，0 帧内 COM 分配）
    unsafe fn draw_ocr_icon(&self, cx: f32, cy: f32) { unsafe {
        let mut prev_mat = Matrix3x2::identity();
        self.d2d_ctx.GetTransform(&mut prev_mat);
        self.d2d_ctx
            .SetTransform(&(Matrix3x2::translation(cx, cy) * prev_mat));
        if let Some(frame) = self.geoms.ocr_frame.as_ref() {
            self.d2d_ctx
                .DrawGeometry(frame, &self.brush, 1.55, &self.stroke_round);
        }
        // 三条居中排版文字横线（上/中全宽 + 下 70% 短行，清晰表达文字提取语义）
        for (x1, y) in [(3.3f32, -2.5f32), (3.3, 0.0), (1.1, 2.5)] {
            self.d2d_ctx.DrawLine(
                p2(-3.3, y),
                p2(x1, y),
                &self.brush,
                1.45,
                &self.stroke_round,
            );
        }
        self.d2d_ctx.SetTransform(&prev_mat);
    }}

    /// 极简高辨识度纯矢量打印机图标（复用预烘焙几何体：进纸盒 + 圆角机身 + 出纸页 + 状态指示圆点）
    unsafe fn draw_printer_icon(&self, cx: f32, cy: f32) { unsafe {
        let mut prev_mat = Matrix3x2::identity();
        self.d2d_ctx.GetTransform(&mut prev_mat);
        self.d2d_ctx
            .SetTransform(&(Matrix3x2::translation(cx, cy) * prev_mat));
        if let Some(geom) = self.geoms.printer_icon.as_ref() {
            self.d2d_ctx
                .DrawGeometry(geom, &self.brush, 1.45, &self.stroke_round);
        }
        // 右侧面板状态指示微圆点与出纸页纹理横线
        self.d2d_ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: p2(4.0, -0.2),
                radiusX: 0.85,
                radiusY: 0.85,
            },
            &self.brush,
        );
        self.d2d_ctx.DrawLine(
            p2(-1.9, 3.6),
            p2(1.9, 3.6),
            &self.brush,
            1.2,
            &self.stroke_round,
        );
        self.d2d_ctx.SetTransform(&prev_mat);
    }}

    unsafe fn draw_vector_icon(
        &self,
        action: ToolbarAction,
        rc: RectF,
        active: bool,
        anim_speed: f32,
        alpha: f32,
    ) { unsafe {
        let cx = rc.center_x();
        let cy = rc.center_y();
        let sw = 1.85f32;
        match action {
            ToolbarAction::ZoomIn | ToolbarAction::ZoomOut => {
                self.d2d_ctx.DrawLine(
                    p2(cx - 5.5, cy), p2(cx + 5.5, cy), &self.brush, sw, &self.stroke_round,
                );
                if action == ToolbarAction::ZoomIn {
                    self.d2d_ctx.DrawLine(
                        p2(cx, cy - 5.5), p2(cx, cy + 5.5), &self.brush, sw, &self.stroke_round,
                    );
                }
            }
            ToolbarAction::ToggleActualSize => {
                let w = to_wide("1:1");
                self.d2d_ctx.DrawText(
                    &w[..w.len() - 1],
                    &self.fmt_btn_1to1,
                    &to_d2d_rect(rc),
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }
            ToolbarAction::RotateCcw => {
                self.draw_rotate_icon(cx, cy, true);
            }
            ToolbarAction::RotateCw => {
                self.draw_rotate_icon(cx, cy, false);
            }
            ToolbarAction::FlipHorizontal => {
                self.draw_flip_icon(cx, cy, true, alpha);
            }
            ToolbarAction::FlipVertical => {
                self.draw_flip_icon(cx, cy, false, alpha);
            }
            ToolbarAction::OcrImage => {
                self.draw_ocr_icon(cx, cy);
            }
            ToolbarAction::PrintImage => {
                self.draw_printer_icon(cx, cy);
            }
            ToolbarAction::TogglePanorama => {
                // 极简高精矢量经纬球面图标（外球环 + 中心经线椭圆 + 赤道纬线）
                let r = 6.9f32;
                self.d2d_ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: p2(cx, cy),
                        radiusX: r,
                        radiusY: r,
                    },
                    &self.brush,
                    1.45,
                    None,
                );
                self.d2d_ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: p2(cx, cy),
                        radiusX: r * 0.48,
                        radiusY: r,
                    },
                    &self.brush,
                    1.15,
                    None,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx - r + 0.3, cy),
                    p2(cx + r - 0.3, cy),
                    &self.brush,
                    1.2,
                    &self.stroke_flat,
                );
            }
            ToolbarAction::AnimTogglePlay => {
                if active {
                    self.d2d_ctx.DrawLine(
                        p2(cx - 2.4, cy - 4.5),
                        p2(cx - 2.4, cy + 4.5),
                        &self.brush,
                        1.9,
                        &self.stroke_round,
                    );
                    self.d2d_ctx.DrawLine(
                        p2(cx + 2.4, cy - 4.5),
                        p2(cx + 2.4, cy + 4.5),
                        &self.brush,
                        1.9,
                        &self.stroke_round,
                    );
                } else {
                    self.draw_play_triangle(cx + 0.8, cy, 4.8);
                }
            }
            ToolbarAction::AnimPrevFrame => {
                self.d2d_ctx.DrawLine(
                    p2(cx - 3.8, cy - 4.4),
                    p2(cx - 3.8, cy + 4.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx + 3.2, cy - 4.4),
                    p2(cx - 1.3, cy),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx - 1.3, cy),
                    p2(cx + 3.2, cy + 4.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
            }
            ToolbarAction::AnimNextFrame => {
                self.d2d_ctx.DrawLine(
                    p2(cx + 3.8, cy - 4.4),
                    p2(cx + 3.8, cy + 4.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx - 3.2, cy - 4.4),
                    p2(cx + 1.3, cy),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx + 1.3, cy),
                    p2(cx - 3.2, cy + 4.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
            }
            ToolbarAction::AnimCycleSpeed => {
                let s = if (anim_speed - 0.25).abs() < 0.05 {
                    "0.25x".to_string()
                } else {
                    format!("{:.1}x", anim_speed)
                };
                let w = to_wide(&s);
                self.d2d_ctx.DrawText(
                    &w[..w.len() - 1],
                    &self.fmt_btn_1to1,
                    &to_d2d_rect(rc),
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }
            ToolbarAction::SaveCurrentFramePng => {
                self.d2d_ctx.DrawLine(
                    p2(cx, cy - 4.5),
                    p2(cx, cy + 2.2),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx - 2.8, cy - 0.4),
                    p2(cx, cy + 2.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx + 2.8, cy - 0.4),
                    p2(cx, cy + 2.4),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
                self.d2d_ctx.DrawLine(
                    p2(cx - 4.4, cy + 4.5),
                    p2(cx + 4.4, cy + 4.5),
                    &self.brush,
                    sw,
                    &self.stroke_round,
                );
            }
            _ => {}
        }
    }}

    pub(super) unsafe fn draw_info_card(
        &self,
        rc: RectF,
        img: &SharedImage,
        dpi: f32,
        lang: ViewerLanguage,
        visual: &ViewerVisualTheme,
        alpha: f32,
    ) { unsafe {
        let s = lang.strings();
        draw_rounded_card_shadow(&self.d2d_ctx, &self.brush, rc, 10.0, alpha);
        let rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rc),
            radiusX: 10.0,
            radiusY: 10.0,
        };
        let panel_bg = if visual.high_contrast { visual.panel_bg } else { COLOR_PANEL_BG };
        let panel_border = if visual.high_contrast { visual.panel_border } else { COLOR_PANEL_BORDER };
        let text_primary = if visual.high_contrast { visual.text_primary } else { COLOR_TEXT_PRIMARY };
        let text_secondary = if visual.high_contrast { visual.text_secondary } else { COLOR_TEXT_SECONDARY };
        self.brush.SetColor(&color_alpha(panel_bg, alpha));
        self.d2d_ctx.FillRoundedRectangle(&rr, &self.brush);
        self.brush.SetColor(&color_alpha(panel_border, alpha));
        self.d2d_ctx
            .DrawRoundedRectangle(&rr, &self.brush, 1.0, None);

        let (name, title_fmt) = match img.path.file_name() {
            Some(st) => (st.to_string_lossy().to_string(), &self.fmt_title),
            None => (s.info_fallback_title.to_string(), &self.fmt_title_rtl),
        };
        let wname = to_wide(&name);
        self.brush.SetColor(&color_alpha(text_primary, alpha));
        self.d2d_ctx.DrawText(
            &wname[..wname.len() - 1],
            title_fmt,
            &D2D_RECT_F {
                left: rc.left + 16.0,
                top: rc.top + 12.0,
                right: rc.right - 16.0,
                bottom: rc.top + 38.0,
            },
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );

        let mut rows: Vec<(String, String)> = Vec::new();
        rows.push((
            s.exif_file_size.to_string(),
            format_file_size(img.file_size_bytes),
        ));
        for field in &img.exif_summary {
            rows.push(s.format_exif_field(field));
        }
        rows.push((
            s.exif_display_scale.to_string(),
            format!(
                "{}% ({})",
                (dpi * 100.0 / 96.0).round() as u32,
                s.exif_1to1_suffix
            ),
        ));

        let label_w = 148.0f32.min((rc.width() - 36.0) * 0.44).max(110.0);
        let is_rtl = lang.is_rtl();
        let mut y = rc.top + 48.0;
        for (k, v) in rows {
            if y + 22.0 > rc.bottom - 8.0 {
                break;
            }
            let wk = to_wide(&k);
            let wv = to_wide(&v);
            let (key_rect, val_rect) = if is_rtl {
                (
                    D2D_RECT_F {
                        left: rc.right - 16.0 - label_w,
                        top: y,
                        right: rc.right - 16.0,
                        bottom: y + 22.5,
                    },
                    D2D_RECT_F {
                        left: rc.left + 16.0,
                        top: y,
                        right: rc.right - 22.0 - label_w,
                        bottom: y + 22.5,
                    },
                )
            } else {
                (
                    D2D_RECT_F {
                        left: rc.left + 16.0,
                        top: y,
                        right: rc.left + 16.0 + label_w,
                        bottom: y + 22.5,
                    },
                    D2D_RECT_F {
                        left: rc.left + 22.0 + label_w,
                        top: y,
                        right: rc.right - 14.0,
                        bottom: y + 22.5,
                    },
                )
            };
            self.brush
                .SetColor(&color_alpha(text_secondary, alpha));
            self.d2d_ctx.DrawText(
                &wk[..wk.len() - 1],
                &self.fmt_ui,
                &key_rect,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
            self.brush.SetColor(&color_alpha(text_primary, alpha));
            self.d2d_ctx.DrawText(
                &wv[..wv.len() - 1],
                &self.fmt_mono,
                &val_rect,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
            y += 24.5;
        }
    }}

    pub(super) unsafe fn draw_toast(
        &self,
        view_w: f32,
        _view_h: f32,
        text: &str,
        visual: &ViewerVisualTheme,
    ) { unsafe {
        draw_toast_pill(
            &self.d2d_ctx,
            &self.dwrite,
            &self.brush,
            &self.fmt_ui_center,
            view_w,
            text,
            self.text_scale_factor,
            visual,
        );
    }}

    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_center_status(
        &self,
        view_w: f32,
        view_h: f32,
        title: &str,
        detail: &str,
        is_error: bool,
        spin_phase_sec: f32,
        alpha: f32,
    ) { unsafe {
        let (box_w, box_h) = if is_error {
            (420.0f32.min(view_w - 40.0), 236.0f32)
        } else {
            (360.0f32.min(view_w - 40.0), 116.0f32)
        };
        let left = (view_w - box_w) * 0.5;
        let top = (view_h - box_h) * 0.5 - 24.0;
        let cx = left + box_w * 0.5;
        let cy = top + box_h * 0.5;

        // 柔和宽幅 2D 物理高斯投影（还原原版 Picasa 无效图片暗黑方卡立体悬浮感）
        self.d2d_ctx.SetTransform(&Matrix3x2::translation(cx, cy));
        self.draw_gaussian_box_shadow_local(
            -box_w * 0.5,
            -box_h * 0.5,
            box_w * 0.5,
            box_h * 0.5,
            30.0,
            6.0,
            0.58 * alpha,
        );
        self.d2d_ctx.SetTransform(&Matrix3x2::identity());

        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left,
                top,
                right: left + box_w,
                bottom: top + box_h,
            },
            radiusX: if is_error { 4.0 } else { 10.0 },
            radiusY: if is_error { 4.0 } else { 10.0 },
        };
        let bg = if is_error {
            [0.02, 0.02, 0.025, 0.96]
        } else {
            COLOR_PANEL_BG
        };
        self.brush.SetColor(&color_alpha(bg, alpha));
        self.d2d_ctx.FillRoundedRectangle(&rr, &self.brush);
        self.brush.SetColor(&color_alpha(
            if is_error {
                [1.0, 1.0, 1.0, 0.12]
            } else {
                COLOR_PANEL_BORDER
            },
            alpha,
        ));
        self.d2d_ctx
            .DrawRoundedRectangle(&rr, &self.brush, 1.0, None);

        if is_error {
            // 原版 Picasa 经典无效图片醒目珊瑚红居中标题 + 高分屏清晰详情说明
            self.brush
                .SetColor(&color_alpha([0.94, 0.27, 0.27, 1.0], alpha));
            let wt = to_wide(title);
            self.d2d_ctx.DrawText(
                &wt[..wt.len() - 1],
                &self.fmt_error_title,
                &D2D_RECT_F {
                    left: left + 18.0,
                    top: cy - 30.0,
                    right: left + box_w - 18.0,
                    bottom: cy + 4.0,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
            self.brush
                .SetColor(&color_alpha([0.74, 0.76, 0.80, 0.92], alpha));
            let wd = to_wide(detail);
            self.d2d_ctx.DrawText(
                &wd[..wd.len() - 1],
                &self.fmt_error_detail,
                &D2D_RECT_F {
                    left: left + 20.0,
                    top: cy + 10.0,
                    right: left + box_w - 20.0,
                    bottom: top + box_h - 16.0,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        } else {
            // 加载态：纯矢量平滑旋转加载环 + 标题与文件名
            let spin_cy = top + 30.0;
            let spin_r = 12.0f32;
            self.brush
                .SetColor(&color_alpha([1.0, 1.0, 1.0, 0.14], alpha));
            self.d2d_ctx.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: p2(cx, spin_cy),
                    radiusX: spin_r,
                    radiusY: spin_r,
                },
                &self.brush,
                2.2,
                None,
            );
            let angle = (spin_phase_sec * 6.0) % std::f32::consts::TAU;
            let a0 = angle;
            let a1 = angle + std::f32::consts::PI * 1.15;
            let p_start = p2(cx + spin_r * a0.cos(), spin_cy + spin_r * a0.sin());
            let p_end = p2(cx + spin_r * a1.cos(), spin_cy + spin_r * a1.sin());
            if let Some(arc) = self.build_arc_geometry(p_start, p_end, spin_r, true, true) {
                self.brush
                    .SetColor(&color_alpha([0.96, 0.97, 0.99, 0.94], alpha));
                self.d2d_ctx
                    .DrawGeometry(&arc, &self.brush, 2.3, &self.stroke_round);
            }

            self.brush.SetColor(&color_alpha(COLOR_TEXT_PRIMARY, alpha));
            let wt = to_wide(title);
            self.d2d_ctx.DrawText(
                &wt[..wt.len() - 1],
                &self.fmt_ui_center,
                &D2D_RECT_F {
                    left: left + 16.0,
                    top: top + 52.0,
                    right: left + box_w - 16.0,
                    bottom: top + 78.0,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
            self.brush
                .SetColor(&color_alpha(COLOR_TEXT_SECONDARY, alpha));
            let wd = to_wide(detail);
            self.d2d_ctx.DrawText(
                &wd[..wd.len() - 1],
                &self.fmt_ui_center,
                &D2D_RECT_F {
                    left: left + 16.0,
                    top: top + 78.0,
                    right: left + box_w - 16.0,
                    bottom: top + box_h - 10.0,
                },
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }}
}
