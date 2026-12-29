use super::*;
use crate::gpu_context::SharedGpuContext;

#[test]
fn parses_all_svg_commands_including_compact_arcs_and_smooth_beziers() {
    // 含紧邻负号、隐式 LineTo、紧凑圆弧标志 `01`、平滑三次/二次贝塞尔与闭合
    let path = "M4 6h10v-2l3 3.5-3 3.5V9H6a2 2 0 01-2-2zM2 18c1-2 3-2 4 0s3 2 4 0q2-3 4 0t4 0";
    let parsed = parse_svg_path(path).expect("complex svg path must parse");
    assert_eq!(parsed.subpath_count, 2);
    assert!(parsed
        .commands
        .iter()
        .any(|c| matches!(c, SvgPathCommand::ArcTo { large_arc: false, sweep_clockwise: true, .. })));
    assert!(parsed
        .commands
        .iter()
        .any(|c| matches!(c, SvgPathCommand::CubicTo { .. })));
    assert!(parsed
        .commands
        .iter()
        .any(|c| matches!(c, SvgPathCommand::QuadTo { .. })));
    let bbox = parsed.bounding_box().expect("valid bbox");
    assert!(bbox.left >= 0.0 && bbox.right <= 24.0);

    // 非法指令必须报错且绝不 panic
    assert!(parse_svg_path("").is_err());
    assert!(parse_svg_path("X10 10").is_err());
    assert!(parse_svg_path("M10").is_err());
}

#[test]
fn all_builtin_24x24_icons_parse_cleanly_and_build_d2d_path_geometries() {
    let ctx = SharedGpuContext::new_isolated(Some(true));
    let fac1 = ctx.acquire_d2d_factory().expect("acquire d2d factory");
    let fac: ID2D1Factory = fac1.cast().expect("ID2D1Factory1 -> ID2D1Factory");
    let mut cache = VectorIconGeometryCache::new();
    let mut seen = std::collections::HashSet::with_capacity(VectorIconId::ALL.len());

    for &icon in VectorIconId::ALL {
        assert!(seen.insert(icon), "duplicate icon in VectorIconId::ALL: {icon:?}");
        let (d, _) = icon.svg_spec();
        let parsed = parse_svg_path(d).unwrap_or_else(|e| panic!("icon {icon:?} invalid: {e}"));
        let bbox = parsed.bounding_box().expect("non-empty icon bbox");
        assert!(
            bbox.left >= -1.0 && bbox.top >= -1.0 && bbox.right <= 25.0 && bbox.bottom <= 25.0,
            "icon {icon:?} exceeds 24x24 viewbox: {bbox:?}"
        );
        let g1 = cache
            .get_or_create_builtin(&fac, icon)
            .unwrap_or_else(|e| panic!("build D2D geometry failed for {icon:?}: {e}"));
        let g2 = cache.get_or_create_builtin(&fac, icon).unwrap();
        assert_eq!(g1.as_raw(), g2.as_raw(), "cache must return identical COM ptr");
    }
    assert_eq!(cache.cached_builtin_count(), VectorIconId::ALL.len());
    ctx.release_for_shutdown();
}

#[test]
fn custom_color_indicator_and_preset_swatch_render_cleanly() {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
        D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1DeviceContext,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    let ctx = SharedGpuContext::new_isolated(Some(true));
    let bundle = ctx.acquire_d2d_device().expect("acquire d2d device");
    let dc: ID2D1DeviceContext = unsafe {
        bundle
            .d2d_device
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
            .expect("create D2D1DeviceContext")
    };
    let bmp_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    let target = unsafe {
        dc.CreateBitmap(D2D_SIZE_U { width: 64, height: 64 }, None, 0, &bmp_props)
            .expect("create target bitmap")
    };
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
    }
    let fac1 = ctx.acquire_d2d_factory().expect("acquire d2d factory");
    let fac: ID2D1Factory = fac1.cast().expect("ID2D1Factory1 -> ID2D1Factory");
    let mut cache = VectorIconGeometryCache::new();
    let rt: ID2D1RenderTarget = dc.cast().expect("ID2D1DeviceContext -> ID2D1RenderTarget");
    let primary_brush: ID2D1Brush = unsafe {
        rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.95, g: 0.95, b: 0.95, a: 1.0 }, None)
            .expect("primary brush")
            .cast()
            .expect("ID2D1SolidColorBrush -> ID2D1Brush")
    };
    let accent_brush: ID2D1Brush = unsafe {
        rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.2, g: 0.55, b: 0.98, a: 1.0 }, None)
            .expect("accent brush")
            .cast()
            .expect("ID2D1SolidColorBrush -> ID2D1Brush")
    };
    cache
        .render_icon_with_accent(
            &rt,
            &fac,
            VectorIconId::TextMarkupHighlight,
            RectF::from_xywh(4.0, 4.0, 20.0, 20.0),
            &primary_brush,
            &accent_brush,
            None,
        )
        .expect("render_icon_with_accent");
    for icon in [
        VectorIconId::ToolArrowStandard,
        VectorIconId::ToolArrowWing,
        VectorIconId::ActionInvert,
    ] {
        cache
            .render_icon(&rt, &fac, icon, RectF::from_xywh(4.0, 4.0, 28.0, 28.0), &primary_brush, None)
            .expect("render filled arrow / invert icon");
    }
    draw_custom_color_indicator(
        &rt,
        RectF::from_xywh(4.0, 32.0, 24.0, 24.0),
        ColorF::rgba(0.9, 0.2, 0.3, 1.0),
        1.0,
        false,
        true,
    );
    draw_preset_color_swatch(
        &rt,
        RectF::from_xywh(32.0, 32.0, 24.0, 24.0),
        ColorF::rgba(0.15, 0.65, 0.95, 1.0),
        1.0,
        true,
        None,
    );
    unsafe {
        dc.EndDraw(None, None).expect("EndDraw");
    }
    ctx.release_for_shutdown();
}

#[test]
fn phase4_added_vector_icons_are_registered_and_render_cleanly() {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
        D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1DeviceContext,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

    let phase4_icons = [
        VectorIconId::ToolLaser,
        VectorIconId::ActionWhiteboard,
        VectorIconId::ActionBlackboard,
        VectorIconId::ActionSwap,
        VectorIconId::ActionRefresh,
        VectorIconId::ActionStar,
        VectorIconId::ActionStarFilled,
        VectorIconId::ActionSearch,
        VectorIconId::ActionFolder,
        VectorIconId::ActionSkip,
        VectorIconId::ActionArrowUp,
        VectorIconId::ActionArrowDown,
        VectorIconId::ActionArrowLeft,
        VectorIconId::ActionArrowRight,
        VectorIconId::ActionAlertTriangle,
        VectorIconId::ActionShield,
        VectorIconId::ActionExternalLink,
    ];
    for icon in phase4_icons {
        assert!(
            VectorIconId::ALL.contains(&icon),
            "VectorIconId::ALL missing {icon:?}"
        );
        let (d, _) = icon.svg_spec();
        let parsed = parse_svg_path(d).unwrap_or_else(|e| panic!("{icon:?} failed: {e}"));
        let bbox = parsed.bounding_box().expect("bbox");
        assert!(
            bbox.left >= 0.0 && bbox.top >= 0.0 && bbox.right <= 24.0 && bbox.bottom <= 24.0,
            "phase4 icon {icon:?} out of 24x24 viewbox: {bbox:?}"
        );
    }

    let ctx = SharedGpuContext::new_isolated(Some(true));
    let bundle = ctx.acquire_d2d_device().expect("acquire d2d device");
    let dc: ID2D1DeviceContext = unsafe {
        bundle
            .d2d_device
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
            .expect("create D2D1DeviceContext")
    };
    let bmp_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    let target = unsafe {
        dc.CreateBitmap(D2D_SIZE_U { width: 128, height: 64 }, None, 0, &bmp_props)
            .expect("create target bitmap")
    };
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
    }
    let fac1 = ctx.acquire_d2d_factory().expect("acquire d2d factory");
    let fac: ID2D1Factory = fac1.cast().expect("ID2D1Factory1 -> ID2D1Factory");
    let rt: ID2D1RenderTarget = dc.cast().expect("ID2D1DeviceContext -> ID2D1RenderTarget");
    let brush: ID2D1Brush = unsafe {
        rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.9, g: 0.9, b: 0.95, a: 1.0 }, None)
            .expect("brush")
            .cast()
            .expect("ID2D1SolidColorBrush -> ID2D1Brush")
    };
    let mut cache = VectorIconGeometryCache::new();
    for (i, &icon) in phase4_icons.iter().enumerate() {
        let x = (i % 9) as f32 * 14.0;
        let y = (i / 9) as f32 * 24.0;
        cache
            .render_icon(&rt, &fac, icon, RectF::from_xywh(x, y, 14.0, 14.0), &brush, None)
            .unwrap_or_else(|e| panic!("render {icon:?} failed: {e}"));
    }
    unsafe {
        dc.EndDraw(None, None).expect("EndDraw");
    }
    ctx.release_for_shutdown();
}

#[test]
fn toolbar_icons_have_distinct_geometries_and_sufficient_optical_size() {
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        let full_btn = RectF::from_xywh(0.0, 0.0, 32.0 * scale, 32.0 * scale);
        let side = VectorIconGeometryCache::optical_icon_side(full_btn);
        assert!(
            side >= 16.0 * scale,
            "32*scale button optical side must be >= 16*scale, got {side} at scale={scale}"
        );
    }

    // 确保截图主工具栏全部核心图标路径几何互异，杜绝雷同糊块
    let core_icons = [
        VectorIconId::ToolRectangle,
        VectorIconId::ToolEllipse,
        VectorIconId::ToolLine,
        VectorIconId::ToolPen,
        VectorIconId::ToolArrow,
        VectorIconId::ToolText,
        VectorIconId::ToolNumber,
        VectorIconId::ToolMagnifier,
        VectorIconId::ToolMosaic,
        VectorIconId::ToolBlur,
        VectorIconId::ToolSpotlight,
        VectorIconId::ToolInpaint,
        VectorIconId::ToolEraser,
        VectorIconId::ToolBeautyShell,
        VectorIconId::ToolWatermark,
        VectorIconId::ActionPin,
        VectorIconId::ActionPinGroup,
        VectorIconId::ActionQuickSave,
    ];
    let mut specs = std::collections::HashSet::with_capacity(core_icons.len());
    for icon in core_icons {
        let (d, _) = icon.svg_spec();
        assert!(specs.insert(d), "duplicate svg_spec found for {icon:?}");
    }
}

#[test]
fn optical_stroke_width_clamps_physical_weight_to_main_band_and_clapper_is_registered() {
    assert!(VectorIconId::ALL.contains(&VectorIconId::ActionStudioClapper));
    for &dpi in &[1.0f32, 1.25, 1.5, 2.0] {
        // 标准 32*dpi 按钮与极小 20*dpi 按钮：物理线宽恒被钳制在 [1.38*dpi, 1.82*dpi]
        for &btn_dip in &[20.0f32, 32.0, 44.0] {
            let rc = RectF::from_xywh(0.0, 0.0, btn_dip * dpi, btn_dip * dpi);
            let sw24 = compute_optical_stroke_width_24(rc, dpi, true);
            let s = (rc.width() / ICON_VIEWBOX_SIZE) * ICON_OPTICAL_VIEWPORT_RATIO;
            let phys = sw24 * s;
            assert!(
                phys >= 1.38 * dpi - 0.15 && phys <= 1.82 * dpi + 0.15,
                "dpi={dpi}, btn_dip={btn_dip}: phys_stroke={phys} out of [1.38*dpi, 1.82*dpi]"
            );
        }
    }
}
