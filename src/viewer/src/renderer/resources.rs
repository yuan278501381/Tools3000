use super::helpers::*;
use super::*;

impl ViewerRenderer {
    pub fn new(
        hwnd: HWND,
        phys_w: u32,
        phys_h: u32,
        dpi: f32,
        lang: ViewerLanguage,
    ) -> Result<Self, String> {
        Self::create_internal(Some(hwnd), phys_w, phys_h, dpi, lang)
    }

    pub fn new_offscreen(
        phys_w: u32,
        phys_h: u32,
        dpi: f32,
        lang: ViewerLanguage,
    ) -> Result<Self, String> {
        Self::create_internal(None, phys_w, phys_h, dpi, lang)
    }

    fn create_internal(
        hwnd_opt: Option<HWND>,
        phys_w: u32,
        phys_h: u32,
        dpi: f32,
        lang: ViewerLanguage,
    ) -> Result<Self, String> {
        unsafe {
            let feature_levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut device_opt = None;
            let mut d3d_ctx_opt = None;
            let mut is_warp = false;
            // 优先绑定低功耗核显/集显（DXGI_GPU_PREFERENCE_MINIMUM_POWER），
            // 防止双显笔记本（Optimus / AMD Switchable）看图时误唤醒独显并白烧功耗与显存；
            // 老系统或虚拟机自动平滑降级默认硬件或 WARP 软件渲染。
            if let Ok(factory6) = CreateDXGIFactory1::<IDXGIFactory6>()
                && let Ok(adapter) = factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    0,
                    DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                ) {
                    let is_software = adapter
                        .GetDesc1()
                        .map(|d| (d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0)
                        .unwrap_or(false);
                    if !is_software {
                        let _ = D3D11CreateDevice(
                            &adapter,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            Some(&feature_levels),
                            D3D11_SDK_VERSION,
                            Some(&mut device_opt),
                            None,
                            Some(&mut d3d_ctx_opt),
                        );
                    }
                }
            if device_opt.is_none() {
                let hr = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device_opt),
                    None,
                    Some(&mut d3d_ctx_opt),
                );
                if hr.is_err() || device_opt.is_none() {
                    is_warp = true;
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device_opt),
                        None,
                        Some(&mut d3d_ctx_opt),
                    )
                    .map_err(|e| format!("初始化 Direct3D11 失败: {e}"))?;
                }
            }
            let d3d_device = device_opt.ok_or_else(|| "D3D11Device 为空".to_string())?;
            let d3d_ctx = d3d_ctx_opt.ok_or_else(|| "D3D11DeviceContext 为空".to_string())?;
            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("查询 IDXGIDevice 失败: {e}"))?;

            let w = phys_w.max(1);
            let h = phys_h.max(1);

            let (dcomp_device, dcomp_target, dcomp_visual, swap_chain, offscreen_tex) =
                if let Some(hwnd) = hwnd_opt {
                    let adapter = dxgi_device
                        .GetAdapter()
                        .map_err(|e| format!("获取 DXGI 适配器失败: {e}"))?;
                    let dxgi_factory: IDXGIFactory2 = adapter
                        .GetParent()
                        .map_err(|e| format!("获取 IDXGIFactory2 失败: {e}"))?;
                    let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                        Width: w,
                        Height: h,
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
                        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                        Flags: 0,
                    };
                    let sc = dxgi_factory
                        .CreateSwapChainForComposition(&dxgi_device, &sc_desc, None)
                        .map_err(|e| format!("创建 Composition SwapChain 失败: {e}"))?;

                    let dc_dev: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                        .map_err(|e| format!("DCompositionCreateDevice 失败: {e}"))?;
                    let dc_target = dc_dev
                        .CreateTargetForHwnd(hwnd, true)
                        .map_err(|e| format!("CreateTargetForHwnd 失败: {e}"))?;
                    let dc_vis = dc_dev
                        .CreateVisual()
                        .map_err(|e| format!("CreateVisual 失败: {e}"))?;
                    dc_vis
                        .SetContent(&sc)
                        .map_err(|e| format!("SetContent 失败: {e}"))?;
                    dc_target
                        .SetRoot(&dc_vis)
                        .map_err(|e| format!("SetRoot 失败: {e}"))?;
                    dc_dev
                        .Commit()
                        .map_err(|e| format!("DirectComposition Commit 失败: {e}"))?;
                    (Some(dc_dev), Some(dc_target), Some(dc_vis), Some(sc), None)
                } else {
                    let tex_desc = D3D11_TEXTURE2D_DESC {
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
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    };
                    let mut tex = None;
                    d3d_device
                        .CreateTexture2D(&tex_desc, None, Some(&mut tex))
                        .map_err(|e| format!("创建离屏渲染纹理失败: {e}"))?;
                    (None, None, None, None, tex)
                };

            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
            .map_err(|e| format!("D2D1CreateFactory 失败: {e}"))?;
            let d2d_device = d2d_factory
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("D2D CreateDevice 失败: {e}"))?;
            let d2d_ctx = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("D2D CreateDeviceContext 失败: {e}"))?;
            d2d_ctx.SetDpi(dpi, dpi);
            d2d_ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let stroke_round: ID2D1StrokeStyle = d2d_factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 4.0,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("CreateStrokeStyle round 失败: {e}"))?
                .into();

            let stroke_flat: ID2D1StrokeStyle = d2d_factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 {
                        startCap: D2D1_CAP_STYLE_FLAT,
                        endCap: D2D1_CAP_STYLE_FLAT,
                        dashCap: D2D1_CAP_STYLE_FLAT,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 4.0,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("CreateStrokeStyle flat 失败: {e}"))?
                .into();

            let brush = d2d_ctx
                .CreateSolidColorBrush(&color_f(COLOR_TEXT_PRIMARY), None)
                .map_err(|e| format!("CreateSolidColorBrush 失败: {e}"))?;
            let pill_meta_brush = d2d_ctx
                .CreateSolidColorBrush(&color_f(COLOR_HUD_PILL_TEXT_META), None)
                .map_err(|e| format!("CreateSolidColorBrush(meta) 失败: {e}"))?;
            let pill_sep_brush = d2d_ctx
                .CreateSolidColorBrush(&color_f(COLOR_HUD_PILL_TEXT_SEP), None)
                .map_err(|e| format!("CreateSolidColorBrush(sep) 失败: {e}"))?;

            let checker_brush = create_gpu_checker_brush(&d2d_ctx)?;
            let shadow_9slice = create_gaussian_shadow_9slice_bitmap(&d2d_ctx)?;
            let max_bitmap_size = d2d_ctx.GetMaximumBitmapSize().max(2048);

            // 预烘焙常用渐变刷与高频静态矢量几何体，消除 120~240Hz 热路径 COM 分配
            let bar_grad_brush = create_linear_gradient_brush(
                &d2d_ctx,
                p2(0.0, 0.0),
                p2(0.0, TOOLBAR_HEIGHT_DIP),
                &[
                    (0.0, [0.108, 0.117, 0.137, 0.90]),
                    (1.0, [0.063, 0.071, 0.086, 0.97]),
                ],
                1.0,
            );
            let refl_fade_brush = create_linear_gradient_brush(
                &d2d_ctx,
                p2(0.0, 0.0),
                p2(0.0, 18.0),
                &[
                    (0.0, [0.06, 0.064, 0.07, 0.25]),
                    (0.65, [0.055, 0.058, 0.064, 0.80]),
                    (1.0, [0.055, 0.058, 0.064, 0.96]),
                ],
                1.0,
            );
            // 玻璃和拉丝金属的渐变仅在设备初始化时创建，悬停时改变高光强度。
            let material = |stops: &[(f32, [f32; 4])]| {
                create_linear_gradient_brush(&d2d_ctx, p2(0.0, 0.0), p2(0.0, 1.0), stops, 1.0)
            };
            let sphere_brush = material(&[
                (0.0, [0.82, 0.86, 0.91, 1.0]),
                (0.35, [0.42, 0.47, 0.54, 1.0]),
                (0.51, [0.19, 0.22, 0.27, 1.0]),
                (0.78, [0.30, 0.35, 0.42, 1.0]),
                (1.0, [0.70, 0.77, 0.84, 1.0]),
            ]);
            let cap_brush = material(&[
                (0.0, [1.0, 1.0, 1.0, 0.87]),
                (0.65, [0.96, 0.98, 1.0, 0.44]),
                (1.0, [0.93, 0.96, 1.0, 0.16]),
            ]);
            let wing_brush = material(&[
                (0.0, [0.98, 0.99, 1.0, 1.0]),
                (0.47, [0.76, 0.80, 0.85, 1.0]),
                (0.53, [0.51, 0.56, 0.62, 1.0]),
                (1.0, [0.82, 0.86, 0.90, 1.0]),
            ]);
            let key_brush = material(&[
                (0.0, [0.22, 0.24, 0.27, 0.98]),
                (0.51, [0.105, 0.116, 0.14, 0.97]),
                (1.0, [0.075, 0.085, 0.10, 0.98]),
            ]);
            let geoms = build_static_geometries(&d2d_factory);

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory 失败: {e}"))?;

            let cjk_fb = lang.preferred_cjk_fallback_font();
            let loc_tag = lang.tag();
            let is_rtl = lang.is_rtl();
            let ui_family = match lang {
                ViewerLanguage::ZhTW
                | ViewerLanguage::JaJP
                | ViewerLanguage::KoKR
                | ViewerLanguage::ArSA => resolve_available_font(&dwrite, cjk_fb, FONT_UI_FAMILY),
                _ => resolve_available_font(&dwrite, FONT_UI_FAMILY, cjk_fb),
            };
            let mono_family = resolve_available_font(&dwrite, FONT_MONO_FAMILY, "Consolas");
            let arial_family = resolve_available_font(&dwrite, "Segoe UI", ui_family);

            // 高分屏清晰排版：字号全部 >= 12.4 DIP，字重 >= 500 Medium；
            // RTL 语种对本地化 UI 文案启用 DWRITE_READING_DIRECTION_RIGHT_TO_LEFT，
            // 同时保持 EXIF 数值/路径/文件名/倍率胶囊为 LTR 以防标点与数字反转。
            let fmt_ui = create_text_format(
                &dwrite,
                ui_family,
                12.8,
                DWRITE_FONT_WEIGHT_MEDIUM,
                false,
                loc_tag,
                is_rtl,
                true,
            )?;
            let fmt_ui_center = create_text_format(
                &dwrite,
                ui_family,
                12.8,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                true,
                loc_tag,
                is_rtl,
                true,
            )?;
            let fmt_status_bold = create_text_format(
                &dwrite,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                true,
                loc_tag,
                is_rtl,
                true,
            )?;
            let fmt_status_bold_ltr = create_text_format(
                &dwrite,
                ui_family,
                13.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                true,
                loc_tag,
                false,
                true,
            )?;
            let fmt_mono = create_text_format(
                &dwrite,
                mono_family,
                12.4,
                DWRITE_FONT_WEIGHT_MEDIUM,
                false,
                "en-US",
                false,
                true,
            )?;
            let fmt_mono_center = create_text_format(
                &dwrite,
                mono_family,
                12.4,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                true,
                "en-US",
                false,
                false,
            )?;
            let fmt_zoom_badge = create_text_format(
                &dwrite,
                mono_family,
                15.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                true,
                "en-US",
                false,
                false,
            )?;
            let fmt_error_title = create_text_format(
                &dwrite,
                ui_family,
                17.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                true,
                loc_tag,
                is_rtl,
                true,
            )?;
            let fmt_error_detail = create_wrapped_text_format(
                &dwrite,
                ui_family,
                12.8,
                DWRITE_FONT_WEIGHT_MEDIUM,
                loc_tag,
                is_rtl,
            )?;
            let fmt_btn_1to1 = create_text_format(
                &dwrite,
                arial_family,
                12.4,
                DWRITE_FONT_WEIGHT_BOLD,
                true,
                "en-US",
                false,
                false,
            )?;
            let fmt_title = create_text_format(
                &dwrite,
                ui_family,
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                false,
                loc_tag,
                false,
                true,
            )?;
            let fmt_title_rtl = create_text_format(
                &dwrite,
                ui_family,
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                false,
                loc_tag,
                is_rtl,
                true,
            )?;

            let mut renderer = Self {
                d3d_device,
                d3d_ctx,
                d2d_factory,
                _d2d_device: d2d_device,
                d2d_ctx,
                dwrite,
                dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                swap_chain,
                offscreen_tex,
                target_bitmap: None,
                brush,
                pill_meta_brush,
                pill_sep_brush,
                checker_brush,
                shadow_9slice,
                bar_grad_brush,
                refl_fade_brush,
                sphere_brush,
                cap_brush,
                wing_brush,
                key_brush,
                geoms,
                stroke_round,
                stroke_flat,
                fmt_ui,
                fmt_ui_center,
                fmt_status_bold,
                fmt_status_bold_ltr,
                fmt_mono,
                fmt_mono_center,
                fmt_zoom_badge,
                fmt_error_title,
                fmt_error_detail,
                fmt_btn_1to1,
                fmt_title,
                fmt_title_rtl,
                phys_w: w,
                phys_h: h,
                dpi,
                is_warp,
                text_scale_factor: 1.0,
                max_bitmap_size,
                uploaded_key: None,
                main_bitmap: None,
                main_texture: None,
                main_texture_rev: 0,
                pano_gpu: None,
                pano_gpu_failed: false,
                upload_error: None,
                outgoing_slide: None,
                thumb_lru_tick: 0,
                thumb_bitmaps: HashMap::new(),
                failed_thumbs: HashSet::new(),
                thumb_born_at: HashMap::new(),
                thumb_hover_anim: HashMap::new(),
            };
            renderer.bind_render_target(dpi)?;
            Ok(renderer)
        }
    }

    pub fn is_warp(&self) -> bool {
        self.is_warp
    }

    pub fn set_text_scale_factor(&mut self, lang: ViewerLanguage, text_scale_factor: f32) {
        let clamped = text_scale_factor.clamp(1.0, 2.25);
        if (self.text_scale_factor - clamped).abs() < 0.01 {
            return;
        }
        self.text_scale_factor = clamped;
        let cjk_fb = lang.preferred_cjk_fallback_font();
        let loc_tag = lang.tag();
        let is_rtl = lang.is_rtl();
        let ui_family = match lang {
            ViewerLanguage::ZhTW
            | ViewerLanguage::JaJP
            | ViewerLanguage::KoKR
            | ViewerLanguage::ArSA => resolve_available_font(&self.dwrite, cjk_fb, FONT_UI_FAMILY),
            _ => resolve_available_font(&self.dwrite, FONT_UI_FAMILY, cjk_fb),
        };
        let mono_family = resolve_available_font(&self.dwrite, FONT_MONO_FAMILY, "Consolas");
        let arial_family = resolve_available_font(&self.dwrite, "Segoe UI", ui_family);

        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(12.8, clamped), DWRITE_FONT_WEIGHT_MEDIUM, false, loc_tag, is_rtl, true) {
            self.fmt_ui = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(12.8, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, true, loc_tag, is_rtl, true) {
            self.fmt_ui_center = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(13.0, clamped), DWRITE_FONT_WEIGHT_MEDIUM, true, loc_tag, is_rtl, true) {
            self.fmt_status_bold = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(13.0, clamped), DWRITE_FONT_WEIGHT_MEDIUM, true, loc_tag, false, true) {
            self.fmt_status_bold_ltr = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, mono_family, effective_ui_font_size(12.4, clamped), DWRITE_FONT_WEIGHT_MEDIUM, false, "en-US", false, true) {
            self.fmt_mono = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, mono_family, effective_ui_font_size(12.4, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, true, "en-US", false, false) {
            self.fmt_mono_center = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, mono_family, effective_ui_font_size(15.5, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, true, "en-US", false, false) {
            self.fmt_zoom_badge = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(17.0, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, true, loc_tag, is_rtl, true) {
            self.fmt_error_title = f;
        }
        if let Ok(f) = create_wrapped_text_format(&self.dwrite, ui_family, effective_ui_font_size(12.8, clamped), DWRITE_FONT_WEIGHT_MEDIUM, loc_tag, is_rtl) {
            self.fmt_error_detail = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, arial_family, effective_ui_font_size(12.4, clamped), DWRITE_FONT_WEIGHT_BOLD, true, "en-US", false, false) {
            self.fmt_btn_1to1 = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(14.0, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, false, loc_tag, false, true) {
            self.fmt_title = f;
        }
        if let Ok(f) = create_text_format(&self.dwrite, ui_family, effective_ui_font_size(14.0, clamped), DWRITE_FONT_WEIGHT_SEMI_BOLD, false, loc_tag, is_rtl, true) {
            self.fmt_title_rtl = f;
        }
    }

    fn bind_render_target(&mut self, dpi: f32) -> Result<(), String> {
        unsafe {
            self.d2d_ctx.SetTarget(None);
            self.target_bitmap = None;
            let surface: IDXGISurface = if let Some(sc) = self.swap_chain.as_ref() {
                sc.GetBuffer(0)
                    .map_err(|e| format!("SwapChain GetBuffer 失败: {e}"))?
            } else if let Some(tex) = self.offscreen_tex.as_ref() {
                tex.cast()
                    .map_err(|e| format!("离屏纹理转 IDXGISurface 失败: {e}"))?
            } else {
                return Err("未找到有效渲染目标表面".to_string());
            };
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bmp = self
                .d2d_ctx
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface 失败: {e}"))?;
            self.d2d_ctx.SetDpi(dpi, dpi);
            self.d2d_ctx
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.d2d_ctx.SetTarget(&bmp);
            self.target_bitmap = Some(bmp);
            Ok(())
        }
    }

    pub fn resize(&mut self, phys_w: u32, phys_h: u32, dpi: f32) -> Result<(), RenderError> {
        let w = phys_w.max(1);
        let h = phys_h.max(1);
        let dpi_changed = (dpi - self.dpi).abs() > 0.5;
        if w == self.phys_w && h == self.phys_h {
            if dpi_changed {
                self.dpi = dpi;
                self.bind_render_target(dpi)
                    .map_err(RenderError::Other)?;
            }
            return Ok(());
        }
        unsafe {
            self.d2d_ctx.SetTarget(None);
            self.target_bitmap = None;
            if let Some(sc) = self.swap_chain.as_ref() {
                sc.ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Default::default())
                    .map_err(|e| classify_win_err("ResizeBuffers 失败", e))?;
            }
        }
        self.phys_w = w;
        self.phys_h = h;
        self.dpi = dpi;
        self.bind_render_target(dpi)
            .map_err(RenderError::Other)?;
        if let Some(dc) = self.dcomp_device.as_ref() {
            unsafe {
                let _ = dc.Commit();
            }
        }
        Ok(())
    }

    /// 冷路径显存与驱动暂存页修剪（通过 IDXGIDevice3::Trim 归还 D2D/D3D11/DXGI 临时显存，严禁在动画热路径调用）
    pub fn trim_gpu_memory(&self) {
        unsafe {
            if let Ok(dxgi3) = self.d3d_device.cast::<IDXGIDevice3>() {
                dxgi3.Trim();
            }
        }
    }

    pub fn has_thumb(&self, path: &Path) -> bool {
        self.thumb_bitmaps.contains_key(path)
    }

    pub fn has_main_bitmap_for(&self, path: &Path, frame_idx: usize) -> bool {
        self.main_bitmap.is_some()
            && matches!(&self.uploaded_key, Some((p, idx)) if p == path && *idx == frame_idx)
    }

    /// 供 `--dump-ui` 将真实 GPU 渲染帧回读至内存导出 PNG
    pub fn readback_offscreen_frame(&self) -> Result<ImageFrame, String> {
        let Some(src_tex) = self.offscreen_tex.as_ref() else {
            return Err("仅离屏渲染模式支持回读帧纹理".to_string());
        };
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.phys_w,
                Height: self.phys_h,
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
            let mut staging_opt = None;
            self.d3d_device
                .CreateTexture2D(&desc, None, Some(&mut staging_opt))
                .map_err(|e| format!("创建 Staging 纹理失败: {e}"))?;
            let staging = staging_opt.ok_or_else(|| "Staging 纹理为空".to_string())?;

            self.d3d_ctx.CopyResource(&staging, src_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_ctx
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("Map Staging 纹理失败: {e}"))?;

            let row_bytes = (self.phys_w as usize) * 4;
            let mut out = vec![0u8; row_bytes * (self.phys_h as usize)];
            let base_ptr = mapped.pData as *const u8;
            for y in 0..(self.phys_h as usize) {
                let src_row =
                    std::slice::from_raw_parts(base_ptr.add(y * (mapped.RowPitch as usize)), row_bytes);
                out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src_row);
            }
            self.d3d_ctx.Unmap(&staging, 0);

            Ok(ImageFrame {
                width: self.phys_w,
                height: self.phys_h,
                delay_ms: 0,
                bgra_premul: out,
            })
        }
    }

    /// 上传缩略图至 GPU 并执行严格 LRU 淘汰（豁免当前可见窗口路径并同步清理辅助映射表，杜绝 >180 张全清黑闪）
    pub fn ensure_thumb_uploaded(
        &mut self,
        path: &PathBuf,
        thumb: &ThumbnailBitmap,
        protected: &HashSet<&Path>,
    ) {
        self.thumb_lru_tick = self.thumb_lru_tick.wrapping_add(1);
        let tick = self.thumb_lru_tick;
        if let Some(existing) = self.thumb_bitmaps.get_mut(path) {
            existing.last_used_tick = tick;
            return;
        }
        while self.thumb_bitmaps.len() >= MAX_THUMB_CACHE_ENTRIES {
            let victim = self
                .thumb_bitmaps
                .iter()
                .filter(|(k, _)| !protected.contains(k.as_path()))
                .min_by_key(|(_, v)| v.last_used_tick)
                .map(|(k, _)| k.clone());
            let Some(victim_key) = victim else {
                break;
            };
            self.thumb_bitmaps.remove(&victim_key);
            self.thumb_born_at.remove(&victim_key);
            self.failed_thumbs.remove(&victim_key);
        }
        if let Ok(bmp) = self.create_gpu_bitmap(thumb.width, thumb.height, &thumb.bgra_premul) {
            self.failed_thumbs.remove(path);
            self.thumb_bitmaps.insert(
                path.clone(),
                UploadedThumb {
                    bitmap: bmp,
                    orig_w: thumb.orig_width.max(1),
                    orig_h: thumb.orig_height.max(1),
                    last_used_tick: tick,
                },
            );
            self.thumb_born_at
                .entry(path.clone())
                .or_insert_with(Instant::now);
        }
    }

    pub fn invalidate_thumb(&mut self, path: &Path) {
        self.thumb_bitmaps.remove(path);
        self.thumb_born_at.remove(path);
        self.failed_thumbs.remove(path);
    }

    pub fn mark_thumb_failed(&mut self, path: &PathBuf) {
        if !self.thumb_bitmaps.contains_key(path) {
            self.failed_thumbs.insert(path.clone());
            self.thumb_born_at
                .entry(path.clone())
                .or_insert_with(Instant::now);
        }
    }

    pub fn thumb_original_dims(&self, path: &PathBuf) -> Option<(f32, f32)> {
        self.thumb_bitmaps
            .get(path)
            .map(|t| (t.orig_w as f32, t.orig_h as f32))
    }

    pub fn reset_filmstrip_birth_clock(&mut self) {
        self.thumb_born_at.clear();
        self.thumb_hover_anim.clear();
        self.failed_thumbs.clear();
    }

    pub fn clear_main_bitmap(&mut self) {
        self.uploaded_key = None;
        self.main_bitmap = None;
        self.main_texture = None;
        self.upload_error = None;
    }

    pub fn is_panorama_gpu_unavailable(&self) -> bool {
        self.pano_gpu_failed
    }

    /// 零拷贝接管当前 GPU 主图纹理作为离场旧图
    pub fn capture_outgoing_for_slide(&mut self, camera: &ViewportCamera, img: &SharedImage) {
        if let Some(bmp) = self.main_bitmap.take() {
            self.uploaded_key = None;
            self.main_texture = None;
            self.outgoing_slide = Some(OutgoingSlide {
                bitmap: bmp,
                img_w: img.width as f32,
                img_h: img.height as f32,
                has_alpha: img.has_alpha,
                rotation_deg: camera.visual_rotation_deg,
                flip_x: camera.visual_flip_x,
                flip_y: camera.visual_flip_y,
                zoom: camera.zoom,
                pan_x: camera.pan_x,
                pan_y: camera.pan_y,
                dpi_scale: (self.dpi / 96.0).max(0.5),
            });
        }
    }

    pub fn clear_outgoing_slide(&mut self) {
        self.outgoing_slide = None;
    }

    /// 推进缩略图悬停上浮与当前选中放大的平滑插值，返回是否仍有未收敛动画
    pub fn step_filmstrip_hover_anim(
        &mut self,
        hovered: HitTarget,
        visible_indices: &[usize],
        dt_sec: f32,
    ) -> bool {
        let hovered_idx = match hovered {
            HitTarget::FilmstripItem(i) => Some(i),
            _ => None,
        };
        let mut active = false;
        let f = crate::physics::exp_decay_factor(18.0, dt_sec);
        for &idx in visible_indices {
            let target = if hovered_idx == Some(idx) { 1.0f32 } else { 0.0f32 };
            let cur = self.thumb_hover_anim.get(&idx).copied().unwrap_or(0.0);
            let next = cur + (target - cur) * f;
            if (target - next).abs() > 0.008 {
                self.thumb_hover_anim.insert(idx, next);
                active = true;
            } else if next <= 0.008 {
                self.thumb_hover_anim.remove(&idx);
            } else {
                self.thumb_hover_anim.insert(idx, target);
            }
        }
        active
    }

    pub fn has_active_thumb_growth(&self, now: Instant, open_started_at: Instant) -> bool {
        let total_wave_window =
            THUMB_WAVE_START_DELAY_SEC + THUMB_MAX_STAGGER_SEC + THUMB_ITEM_GROW_DURATION_SEC + 0.08;
        if now.duration_since(open_started_at).as_secs_f32() < total_wave_window {
            return true;
        }
        self.thumb_born_at
            .values()
            .any(|t| now.duration_since(*t).as_secs_f32() < THUMB_ITEM_GROW_DURATION_SEC + 0.04)
    }

    pub(super) unsafe fn build_arc_geometry(
        &self,
        start: D2D_POINT_2F,
        end: D2D_POINT_2F,
        radius: f32,
        clockwise: bool,
        large_arc: bool,
    ) -> Option<ID2D1PathGeometry> { unsafe {
        build_arc_geometry_with(&self.d2d_factory, start, end, radius, clockwise, large_arc)
    }}

    pub(super) fn ensure_main_frame_uploaded(&mut self, path: &PathBuf, frame_idx: usize, frame: &ImageFrame) {
        let same_key = match &self.uploaded_key {
            Some((p, idx)) => p == path && *idx == frame_idx,
            None => false,
        };
        // 若当前帧已上传成功或已登记失败，绝不每帧重复尝试上传避免死循环
        if same_key && (self.main_bitmap.is_some() || self.upload_error.is_some()) {
            return;
        }
        // 静态图上传 GPU 后已释放 CPU 像素缓冲时，安全跳过重复上传
        let expected_bytes = (frame.width as usize)
            .saturating_mul(frame.height as usize)
            .saturating_mul(4);
        if expected_bytes == 0 || frame.bgra_premul.len() < expected_bytes {
            return;
        }

        // 超长截图（宽或高超过硬件最大位图边长，如 16384 或 8192）先安全盒式降采样至 <= max_bitmap_size
        let downscaled;
        let (upload_w, upload_h, upload_pixels): (u32, u32, &[u8]) =
            if frame.width > self.max_bitmap_size || frame.height > self.max_bitmap_size {
                match crate::decode::downscale_bgra_box(
                    &frame.bgra_premul,
                    frame.width,
                    frame.height,
                    self.max_bitmap_size,
                ) {
                    Ok((dw, dh, buf)) => {
                        downscaled = buf;
                        (dw, dh, downscaled.as_slice())
                    }
                    Err(err) => {
                        self.main_bitmap = None;
                        self.main_texture = None;
                        self.uploaded_key = Some((path.clone(), frame_idx));
                        self.upload_error = Some(err);
                        return;
                    }
                }
            } else {
                (frame.width, frame.height, frame.bgra_premul.as_slice())
            };

        // 同尺寸动图播放优化：直接 CopyFromMemory 原地更新共享 GPU 纹理，零显存重分配开销
        if let (Some(existing), Some(_)) = (self.main_bitmap.as_ref(), self.main_texture.as_ref()) {
            let cur_px = unsafe { existing.GetPixelSize() };
            if cur_px.width == upload_w && cur_px.height == upload_h {
                let copy_res = unsafe {
                    existing.CopyFromMemory(
                        None,
                        upload_pixels.as_ptr() as *const _,
                        upload_w * 4,
                    )
                };
                if copy_res.is_ok() {
                    self.main_texture_rev = self.main_texture_rev.wrapping_add(1);
                    self.uploaded_key = Some((path.clone(), frame_idx));
                    self.upload_error = None;
                    return;
                }
            }
        }

        match self.create_main_gpu_bitmap_with_tex(upload_w, upload_h, upload_pixels) {
            Ok((bmp, tex)) => {
                self.main_bitmap = Some(bmp);
                self.main_texture = Some(tex);
                self.main_texture_rev = self.main_texture_rev.wrapping_add(1);
                self.uploaded_key = Some((path.clone(), frame_idx));
                self.upload_error = None;
            }
            Err(err) => {
                self.main_bitmap = None;
                self.main_texture = None;
                self.uploaded_key = Some((path.clone(), frame_idx));
                self.upload_error = Some(DecodeError::GpuUploadFailed(err));
            }
        }
    }

    /// 为当前主图创建零冗余共享 GPU 纹理（同时供 Direct2D 平面绘制与 Direct3D11 360° 全景 Shader 采样）
    fn create_main_gpu_bitmap_with_tex(
        &self,
        w: u32,
        h: u32,
        bgra_premul: &[u8],
    ) -> Result<(ID2D1Bitmap1, ID3D11Texture2D), String> {
        let desc = D3D11_TEXTURE2D_DESC {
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
            BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra_premul.as_ptr() as *const _,
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            let mut tex_opt: Option<ID3D11Texture2D> = None;
            self.d3d_device
                .CreateTexture2D(&desc, Some(&init_data), Some(&mut tex_opt))
                .map_err(|e| format!("CreateTexture2D 失败: {e}"))?;
            let tex = tex_opt.ok_or_else(|| "CreateTexture2D 返回空句柄".to_string())?;
            let surface: IDXGISurface = tex
                .cast()
                .map_err(|e| format!("主图纹理转 IDXGISurface 失败: {e}"))?;
            let bmp = self
                .d2d_ctx
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface 失败: {e}"))?;
            Ok((bmp, tex))
        }
    }

    fn create_gpu_bitmap(&self, w: u32, h: u32, bgra_premul: &[u8]) -> Result<ID2D1Bitmap1, String> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        unsafe {
            self.d2d_ctx
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(bgra_premul.as_ptr() as *const _),
                    w * 4,
                    &props,
                )
                .map_err(|e| format!("{e}"))
        }
    }
}
