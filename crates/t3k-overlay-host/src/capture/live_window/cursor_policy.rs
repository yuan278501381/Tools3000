//! 截图 / 录屏选区全状态鼠标光标策略 (`cursor_policy.rs`)。
//!
//! 1:1 对齐 `main:CaptureInput.cpp::updateHoverCursor` 三级+层级优先级：
//! - Level 1: 进行中的交互拖拽（工具栏拖拽 / 文本编辑 / 选区拉伸 / 图元端点与整体拖拽 / 标绘中）；
//! - Level 2: UI 浮层与控制面板（工具栏握把 / 工具栏面板 / Popover 交互项 / SizeHUD 尺寸胶囊）；
//! - Level 3: 选区 8 向外框手柄与边框拖拽带；
//! - Level 4: 画布上已选中或悬停的矢量图元（含端点控点与文本 `IBeam`）；
//! - Level 5: 选区内部画布按当前标注工具分发（`Text -> IBeam`、`RecordRegion/无工具 -> SizeAll`、其余工具 `-> Cross`）；
//! - Level 6/7: 选区外部统一 `Arrow` 杜绝十字准星泄漏；选区前 `RecordRegion -> Arrow`、`Screenshot -> Cross`。

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_capture_grab::{HitArea, OverlayModeKind};
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::{
    ActiveCapturePopup, HitTestContext, MarkupTool, PointI, element_selection_box,
    hit_test_corner_radius_handles, hit_test_element_with_context, hit_test_elements_with_context,
    world_to_local_2d,
};
use t3k_graphics::{CornerRadiusHelper, PointF, RectF};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HBITMAP, ReleaseDC,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, HCURSOR, ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, LoadCursorW, SetCursor,
};
use windows::core::PCWSTR;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::{CaptureInteractionState, current_selection_rect};
use crate::capture::live_window::popovers::layout_active_popup;
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::toolbar_layout::hit_test_toolbar_button;

/// 全状态纯逻辑光标分类枚举（便于跨模块无 Win32 副作用单测验证）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureCursorKind {
    Arrow,
    Hand,
    IBeam,
    SizeAll,
    SizeNwSe,
    SizeNeSw,
    SizeWe,
    SizeNs,
    Cross,
    Rotate,
    /// 内角圆角手柄实时斜向光标（`0=LT, 1=RT, 2=RB, 3=LB`）。
    CornerRadius(u8),
}

impl CaptureCursorKind {
    /// 映射为 Win32 系统标准光标资源 ID（回退或标准系统态使用）。
    #[inline]
    pub const fn to_win32_cursor_id(self) -> PCWSTR {
        match self {
            Self::Arrow => IDC_ARROW,
            Self::Hand | Self::Rotate => IDC_HAND,
            Self::IBeam => IDC_IBEAM,
            Self::SizeAll => IDC_SIZEALL,
            Self::SizeNwSe => IDC_SIZENWSE,
            Self::SizeNeSw => IDC_SIZENESW,
            Self::SizeWe => IDC_SIZEWE,
            Self::SizeNs => IDC_SIZENS,
            Self::Cross => IDC_CROSS,
            Self::CornerRadius(0 | 2) => IDC_SIZENWSE,
            Self::CornerRadius(_) => IDC_SIZENESW,
        }
    }
}

/// 进程级 DPI 感知高精度 32-bit ARGB 硬件光标缓存（双色镂空准星 / 旋转双箭头弧 / 内角圆角光标）。
fn custom_cursor_cache() -> &'static Mutex<HashMap<(u8, i32), isize>> {
    static CACHE: OnceLock<Mutex<HashMap<(u8, i32), isize>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn create_argb_hardware_cursor(sz: i32, hot_x: i32, hot_y: i32, pixels: &[u32]) -> Option<HCURSOR> {
    if sz <= 0 || pixels.len() < (sz * sz) as usize {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: sz,
            biHeight: -sz, // Top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut raw_bits: *mut c_void = std::ptr::null_mut();
        let hdc = GetDC(None);
        let hbm_color: HBITMAP = match CreateDIBSection(
            Some(hdc),
            &bmi,
            DIB_RGB_COLORS,
            &mut raw_bits,
            None,
            0,
        ) {
            Ok(b) => b,
            Err(_) => {
                ReleaseDC(None, hdc);
                return None;
            }
        };
        ReleaseDC(None, hdc);
        if hbm_color.is_invalid() || raw_bits.is_null() {
            if !hbm_color.is_invalid() {
                let _ = DeleteObject(hbm_color.into());
            }
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), raw_bits.cast::<u32>(), (sz * sz) as usize);

        // 1-bit AND 掩码：WORD (16-bit) 对齐，不透明像素对应位清零
        let mask_stride = (((sz + 15) / 16) * 2) as usize;
        let mut mask_bits = vec![0xFFu8; mask_stride * (sz as usize)];
        for y in 0..sz as usize {
            for x in 0..sz as usize {
                if (pixels[y * (sz as usize) + x] & 0xFF00_0000) != 0 {
                    mask_bits[y * mask_stride + (x / 8)] &= !(0x80u8 >> (x % 8));
                }
            }
        }
        let hbm_mask = CreateBitmap(sz, sz, 1, 1, Some(mask_bits.as_ptr().cast()));
        let ii = ICONINFO {
            fIcon: false.into(),
            xHotspot: hot_x as u32,
            yHotspot: hot_y as u32,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let cur = CreateIconIndirect(&ii).ok().map(|h| HCURSOR(h.0));
        if !hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_mask.into());
        }
        let _ = DeleteObject(hbm_color.into());
        cur
    }
}

/// 1:1 移植 `main:CaptureInput::getBeautifulCrosshairCursor`：32-bit ARGB 纤细双色镂空准星（纯白内芯 + 四向 1px 纯黑封口描边 + 中心微孔）。
pub fn get_beautiful_crosshair_cursor(dpi_scale: f32) -> Option<HCURSOR> {
    let bucket = (dpi_scale.clamp(1.0, 6.0) * 100.0).round() as i32;
    if let Ok(g) = custom_cursor_cache().lock()
        && let Some(&raw) = g.get(&(1, bucket))
        && raw != 0
    {
        return Some(HCURSOR(raw as *mut c_void));
    }
    let eff = (bucket as f32) / 100.0;
    let raw_sz = (48.0 * eff).round().clamp(48.0, 160.0) as i32;
    let sz = (raw_sz / 2) * 2;
    let mid = sz / 2;
    let mut pixels = vec![0u32; (sz * sz) as usize];
    let mut set_px = |x: i32, y: i32, argb: u32| {
        if x >= 0 && x < sz && y >= 0 && y < sz {
            pixels[(y * sz + x) as usize] = argb;
        }
    };
    const WHITE: u32 = 0xFFFF_FFFF;
    const BLACK: u32 = 0xFF00_0000;
    let start_dist = (3.0 * eff).round().max(3.0) as i32;
    let end_dist = (18.0 * eff)
        .round()
        .clamp((start_dist + 6) as f32, (mid - 3) as f32) as i32;

    for dist in start_dist..=end_dist {
        for x in [mid - dist, mid + dist] {
            set_px(x, mid, WHITE);
            set_px(x, mid - 1, BLACK);
            set_px(x, mid + 1, BLACK);
        }
        for y in [mid - dist, mid + dist] {
            set_px(mid, y, WHITE);
            set_px(mid - 1, y, BLACK);
            set_px(mid + 1, y, BLACK);
        }
    }
    // 外端 4 封口 + 中心微孔内端 4 封口
    for d in [end_dist + 1, start_dist - 1] {
        set_px(mid - d, mid, BLACK);
        set_px(mid + d, mid, BLACK);
        set_px(mid, mid - d, BLACK);
        set_px(mid, mid + d, BLACK);
    }
    let cur = create_argb_hardware_cursor(sz, mid, mid, &pixels)?;
    if let Ok(mut g) = custom_cursor_cache().lock() {
        g.insert((1, bucket), cur.0 as isize);
    }
    Some(cur)
}

/// 生成 DPI 感知双色圆弧旋转硬件光标（深曜石芯 + 纯白外轮廓，失败回退 `IDC_HAND`）。
pub fn get_rotate_hardware_cursor(dpi_scale: f32) -> Option<HCURSOR> {
    let bucket = (dpi_scale.clamp(1.0, 6.0) * 100.0).round() as i32;
    if let Ok(g) = custom_cursor_cache().lock()
        && let Some(&raw) = g.get(&(2, bucket))
        && raw != 0
    {
        return Some(HCURSOR(raw as *mut c_void));
    }
    let eff = (bucket as f32) / 100.0;
    let sz = ((32.0 * eff).round().clamp(32.0, 128.0) as i32 / 2) * 2;
    let mid = sz as f32 * 0.5;
    let mut core = vec![false; (sz * sz) as usize];
    let r = 8.2 * eff;
    let half_w = 1.35 * eff;
    let a0 = (-118.0f32).to_radians();
    let a1 = (26.0f32).to_radians();

    for y in 0..sz {
        for x in 0..sz {
            let dx = x as f32 + 0.5 - mid;
            let dy = y as f32 + 0.5 - mid;
            let dist = dx.hypot(dy);
            let ang = dy.atan2(dx);
            if (dist - r).abs() <= half_w && ang >= a0 && ang <= a1 {
                core[(y * sz + x) as usize] = true;
            }
        }
    }
    // 两端小实心三角箭头
    for &(end_ang, dir_sign) in &[(a0, -1.0f32), (a1, 1.0f32)] {
        let bx = mid + r * end_ang.cos();
        let by = mid + r * end_ang.sin();
        let tx = -end_ang.sin() * dir_sign;
        let ty = end_ang.cos() * dir_sign;
        let rx = end_ang.cos();
        let ry = end_ang.sin();
        let head = 4.8 * eff;
        let wing = 3.2 * eff;
        for step in 0..=(head.ceil() as i32 * 2) {
            let u = (step as f32) / (head.ceil() * 2.0).max(1.0);
            let half_span = wing * (1.0 - u);
            let n = (half_span.ceil() as i32).max(1);
            for k in -n..=n {
                let v = (k as f32) / (n as f32) * half_span;
                let px = (bx + tx * head * u + rx * v).round() as i32;
                let py = (by + ty * head * u + ry * v).round() as i32;
                if px >= 1 && px < sz - 1 && py >= 1 && py < sz - 1 {
                    core[(py * sz + px) as usize] = true;
                }
            }
        }
    }
    // 1px 白边 + 黑芯
    let mut pixels = vec![0u32; (sz * sz) as usize];
    for y in 1..(sz - 1) {
        for x in 1..(sz - 1) {
            let idx = (y * sz + x) as usize;
            if core[idx] {
                pixels[idx] = 0xFF14_1924;
            } else {
                let has_neighbor = [
                    (-1, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                    (1, 1),
                ]
                .iter()
                .any(|&(ox, oy)| core[((y + oy) * sz + (x + ox)) as usize]);
                if has_neighbor {
                    pixels[idx] = 0xFFFF_FFFF;
                }
            }
        }
    }
    let cur = create_argb_hardware_cursor(sz, sz / 2, sz / 2, &pixels)?;
    if let Ok(mut g) = custom_cursor_cache().lock() {
        g.insert((2, bucket), cur.0 as isize);
    }
    Some(cur)
}

/// 选区控制柄 (`HitArea`) 到光标形态的映射。
#[inline]
pub const fn cursor_for_hit_area(area: HitArea) -> CaptureCursorKind {
    match area {
        HitArea::LT | HitArea::RB => CaptureCursorKind::SizeNwSe,
        HitArea::RT | HitArea::LB => CaptureCursorKind::SizeNeSw,
        HitArea::L | HitArea::R => CaptureCursorKind::SizeWe,
        HitArea::T | HitArea::B => CaptureCursorKind::SizeNs,
        HitArea::Body => CaptureCursorKind::SizeAll,
        HitArea::None => CaptureCursorKind::Arrow,
    }
}

/// 矢量图元控制柄 (`SelectionHandle`) 到光标形态的完整映射（覆盖全部 17 个手柄变体）。
#[inline]
pub const fn cursor_for_selection_handle(handle: SelectionHandle) -> CaptureCursorKind {
    match handle {
        SelectionHandle::LeftTop | SelectionHandle::RightBottom => CaptureCursorKind::SizeNwSe,
        SelectionHandle::RightTop | SelectionHandle::LeftBottom => CaptureCursorKind::SizeNeSw,
        SelectionHandle::Left | SelectionHandle::Right => CaptureCursorKind::SizeWe,
        SelectionHandle::Top | SelectionHandle::Bottom => CaptureCursorKind::SizeNs,
        SelectionHandle::Body
        | SelectionHandle::TextMoveBorder
        | SelectionHandle::LensOffset => CaptureCursorKind::SizeAll,
        SelectionHandle::FocusSource => CaptureCursorKind::Hand,
        SelectionHandle::Rotate => CaptureCursorKind::Rotate,
        SelectionHandle::CornerRadius => CaptureCursorKind::CornerRadius(0),
        SelectionHandle::BezierControl(_)
        | SelectionHandle::PolylineVertex(_)
        | SelectionHandle::MidpointBend => CaptureCursorKind::Cross,
    }
}

/// 判断点是否严格处于矩形内部 `[left, right) x [top, bottom)`。
#[inline]
fn rect_contains_pt(rect: t3k_graphics::RectI, pt: (i32, i32)) -> bool {
    pt.0 >= rect.left && pt.0 < rect.right && pt.1 >= rect.top && pt.1 < rect.bottom
}

/// 解析指定屏幕坐标下当前应展示的鼠标光标类型。
pub fn resolve_capture_cursor_kind(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> CaptureCursorKind {
    // Level 0: 多区拼图捕获态（1:1 对照 main:CaptureCollageInput::updateCollageHoverCursor）
    if ov.collage.active() {
        return if ov.collage.hit(pt) >= 0 {
            CaptureCursorKind::Hand
        } else {
            CaptureCursorKind::Cross
        };
    }
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let hit_rad = (8.0 * mon.dpi_scale.clamp(1.0, 4.0)).round() as i32;

    if let Some(sel) = current_selection_rect(ov) {
        // ========== Level 1: 进行中的交互拖拽操作 (最高优先级) ==========
        if st.dragging_toolbar {
            return CaptureCursorKind::SizeAll;
        }
        if st.resizing_handle != HitArea::None {
            return cursor_for_hit_area(st.resizing_handle);
        }
        if st.dragging_select {
            return CaptureCursorKind::Cross;
        }
        if st.dragging_element_id.is_some() {
            return match st.dragging_element_handle {
                Some(h) => cursor_for_selection_handle(h),
                None => CaptureCursorKind::SizeAll,
            };
        }
        if st.drawing_markup {
            return if matches!(
                ov.active_tool,
                Some(MarkupTool::Text | MarkupTool::CurvedText)
            ) {
                CaptureCursorKind::IBeam
            } else {
                CaptureCursorKind::Cross
            };
        }

        if st.dragging_slider.is_some() {
            return CaptureCursorKind::Arrow;
        }
        if st.alt_inline_drag.active {
            return CaptureCursorKind::SizeAll;
        }

        // ========== Level 2: UI 浮层与控制面板 (活动 Popover 优先于工具栏 / SizeHUD / QR 胶囊 / 录屏舱) ==========
        if ov.active_popup.is_open() {
            let anchor = if ov.popup_anchor_rect.is_valid() {
                ov.popup_anchor_rect
            } else if matches!(
                ov.active_popup,
                ActiveCapturePopup::SizeMenuPopup(_) | ActiveCapturePopup::AspectRatioPopup(_)
            ) {
                st.last_size_hud.outer_rect
            } else if st.last_toolbar_layout.secondary_rect.is_valid() {
                st.last_toolbar_layout.secondary_rect
            } else {
                st.last_toolbar_layout.primary_rect
            };
            let (popup_rect, hit_items) = layout_active_popup(ov, anchor, mon);
            let panel_rc = RectF::new(popup_rect.left, popup_rect.top, popup_rect.right, popup_rect.bottom);
            let over_item = hit_items.iter().any(|item| item.rect.contains_point(p));
            if panel_rc.contains_point(p) || over_item {
                let interactive_hand = matches!(
                    ov.active_popup,
                    ActiveCapturePopup::ToolbarCustomizer(_)
                        | ActiveCapturePopup::StylePopover(_)
                        | ActiveCapturePopup::AspectRatioPopup(_)
                        | ActiveCapturePopup::SizeMenuPopup(_)
                        | ActiveCapturePopup::QrResultPopup(_)
                        | ActiveCapturePopup::DropdownMenu(_)
                        | ActiveCapturePopup::SubmenuPopup(_)
                );
                return if interactive_hand && over_item {
                    CaptureCursorKind::Hand
                } else {
                    CaptureCursorKind::Arrow
                };
            }
        }
        if st.last_toolbar_layout.grip_rect.is_valid()
            && st.last_toolbar_layout.grip_rect.contains_point(p)
        {
            return CaptureCursorKind::SizeAll;
        }
        if hit_test_toolbar_button(&st.last_toolbar_layout, pt).is_some()
            || crate::capture::live_window::toolbar_render::is_point_on_any_toolbar_chrome(
                &st.last_toolbar_layout,
                pt,
            )
        {
            return CaptureCursorKind::Arrow;
        }
        // 行内尺寸编辑输入框 -> IBeam；SizeHUD 其余区域 -> Hand
        if ov.size_inline_edit.active
            && ((st.last_size_hud.inline_w_rect.is_valid()
                && st.last_size_hud.inline_w_rect.contains_point(p))
                || (st.last_size_hud.inline_h_rect.is_valid()
                    && st.last_size_hud.inline_h_rect.contains_point(p)))
        {
            return CaptureCursorKind::IBeam;
        }
        if st.last_size_hud.outer_rect.is_valid()
            && st.last_size_hud.outer_rect.contains_point(p)
        {
            return CaptureCursorKind::Hand;
        }
        // 选区边缘 QR 悬浮胶囊 -> Hand
        if st.last_qr_chip.chip_rect.is_valid() && st.last_qr_chip.chip_rect.contains_point(p) {
            return CaptureCursorKind::Hand;
        }
        // 录屏顶部三段模式切换舱 -> Hand
        if ov.scene.mode == OverlayModeKind::RecordRegion
            && st.last_record_mode_dock.dock_rect.is_valid()
            && st.last_record_mode_dock.dock_rect.contains_point(p)
        {
            return CaptureCursorKind::Hand;
        }

        // ========== Level 3: 选区 8 向外框手柄、内角 Figma 圆角手柄与边框拖拽带 ==========
        let in_selection = rect_contains_pt(sel, pt);
        let sel_area = t3k_capture_grab::selection::hit_test_selection_area(sel, pt, hit_rad);
        if sel_area != HitArea::None && sel_area != HitArea::Body {
            return cursor_for_hit_area(sel_area);
        }
        if ov.scene.mode != OverlayModeKind::RecordRegion
            && ov.active_tool.is_none()
            && CornerRadiusHelper::can_show_handles(
                sel.width() as f32,
                sel.height() as f32,
                mon.dpi_scale,
                64.0,
            )
        {
            let actual_rad = ov.scene.corner_radius * mon.dpi_scale.clamp(1.0, 5.0);
            if let Some(c_idx) = CornerRadiusHelper::hit_test_handles_for_pixel_radius(
                sel.left as f32,
                sel.top as f32,
                sel.right as f32,
                sel.bottom as f32,
                actual_rad,
                p.x,
                p.y,
                mon.dpi_scale.clamp(1.0, 5.0),
                11.0 * mon.dpi_scale.clamp(1.0, 5.0),
            ) {
                return CaptureCursorKind::CornerRadius(c_idx as u8);
            }
        }
        if sel_area == HitArea::Body
            && (ov.scene.mode == OverlayModeKind::RecordRegion || !in_selection)
        {
            return CaptureCursorKind::SizeAll;
        }

        // ========== Level 4: 画布上已选中的激活元素或悬停元素 ==========
        let eraser_active = matches!(
            ov.active_tool,
            Some(MarkupTool::Eraser | MarkupTool::TextReplace)
        );
        let continuous_freehand_active = matches!(ov.active_tool, Some(MarkupTool::Pen))
            || (ov.active_tool == Some(MarkupTool::Highlight)
                && ov.preferences.current_text_markup_mode
                    != t3k_capture_markup::TextMarkupMode::RectRegion)
            || (matches!(
                ov.active_tool,
                Some(MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint)
            ) && ov.preferences.effect_freehand_mode);
        if !eraser_active {
            let local_pt = PointI::new(pt.0, pt.1);
            let canvas_height = ov.virtual_bounds.height();
            let editing_text_id = ov.inline_text_edit.as_ref().map(|ie| ie.element_id);

            let resolve_elem_handle_cursor =
                |elem: &t3k_capture_markup::MarkupElement, handle: SelectionHandle| -> CaptureCursorKind {
                    if handle == SelectionHandle::Rotate {
                        return CaptureCursorKind::Rotate;
                    }
                    if handle == SelectionHandle::TextMoveBorder {
                        return CaptureCursorKind::SizeAll;
                    }
                    if handle == SelectionHandle::CornerRadius {
                        let bx = element_selection_box(elem);
                        let center = (
                            (bx.left + bx.right) as f32 * 0.5,
                            (bx.top + bx.bottom) as f32 * 0.5,
                        );
                        let lp = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
                            world_to_local_2d((pt.0 as f32, pt.1 as f32), center, elem.rotation_deg)
                        } else {
                            (pt.0 as f32, pt.1 as f32)
                        };
                        let idx = hit_test_corner_radius_handles(
                            bx,
                            elem.corner_radius,
                            lp,
                            elem.dpi_scale.clamp(1.0, 4.0),
                            hit_rad as f32,
                        )
                        .unwrap_or(0);
                        return CaptureCursorKind::CornerRadius(idx);
                    }
                    if matches!(elem.tool, MarkupTool::Text | MarkupTool::CurvedText) {
                        let editing_this = editing_text_id == Some(elem.id);
                        if handle == SelectionHandle::Body
                            || (editing_this
                                && elem.text.is_empty()
                                && handle == SelectionHandle::LeftTop)
                        {
                            return if editing_this {
                                CaptureCursorKind::IBeam
                            } else {
                                CaptureCursorKind::SizeAll
                            };
                        }
                    }
                    if matches!(
                        elem.tool,
                        MarkupTool::Arrow
                            | MarkupTool::CurvedArrow
                            | MarkupTool::Line
                            | MarkupTool::DashedLine
                    ) && handle != SelectionHandle::Body
                    {
                        return CaptureCursorKind::Cross;
                    }
                    if elem.tool == MarkupTool::Magnifier {
                        return match handle {
                            SelectionHandle::FocusSource => CaptureCursorKind::Hand,
                            SelectionHandle::LensOffset | SelectionHandle::Body => {
                                CaptureCursorKind::SizeAll
                            }
                            other => cursor_for_selection_handle(other),
                        };
                    }
                    cursor_for_selection_handle(handle)
                };

            if let Some(sel_id) = ov.selected_element_id
                && let Some(sel_elem) = ov.document.elements().iter().find(|e| e.id == sel_id)
                && let Some(handle) = hit_test_element_with_context(
                    sel_elem,
                    local_pt,
                    hit_rad,
                    true,
                    HitTestContext {
                        canvas_height,
                        is_editing_text: editing_text_id == Some(sel_id),
                    },
                )
            {
                if !in_selection && handle == SelectionHandle::Body {
                    // 选区外部仅放行伸出选区边缘的缩放/旋转/端点控点
                } else {
                    return resolve_elem_handle_cursor(sel_elem, handle);
                }
            }

            if in_selection
                && let Some(hit) = hit_test_elements_with_context(
                    ov.document.elements(),
                    local_pt,
                    hit_rad,
                    ov.selected_element_id,
                    editing_text_id,
                    canvas_height,
                )
            {
                // 连续自由画笔/荧光笔/自由涂抹态不劫持画布落笔：仅放行未选中放大镜源点靶心直拖
                if !continuous_freehand_active || hit.handle == SelectionHandle::FocusSource {
                    if let Some(hovered_elem) =
                        ov.document.elements().iter().find(|e| e.id == hit.element_id)
                    {
                        if matches!(hovered_elem.tool, MarkupTool::Text | MarkupTool::CurvedText)
                            && hit.handle == SelectionHandle::Body
                        {
                            return CaptureCursorKind::IBeam;
                        }
                        return resolve_elem_handle_cursor(hovered_elem, hit.handle);
                    }
                    return cursor_for_selection_handle(hit.handle);
                }
            }
        }

        // ========== Level 5: 选区内部画布按当前标注工具分发 ==========
        if in_selection {
            if ov.scene.mode == OverlayModeKind::RecordRegion || ov.active_tool.is_none() {
                return CaptureCursorKind::SizeAll;
            }
            if matches!(
                ov.active_tool,
                Some(MarkupTool::Text | MarkupTool::CurvedText)
            ) {
                return if ov.inline_text_edit.is_some() {
                    CaptureCursorKind::Arrow
                } else {
                    CaptureCursorKind::IBeam
                };
            }
            return CaptureCursorKind::Cross;
        }

        // ========== Level 6: 选区外部（Ctrl 多区拼图提示态切 Cross，其余统一 Arrow 杜绝准星泄漏） ==========
        if ov.scene.mode != OverlayModeKind::RecordRegion
            && !ov.scene.modeless_pin_edit
            && ov.active_tool.is_none()
            && !cfg!(test)
            && unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
        {
            return CaptureCursorKind::Cross;
        }
        return CaptureCursorKind::Arrow;
    }

    // ========== Level 7: 未建立选区初始态 ==========
    if ov.scene.mode == OverlayModeKind::RecordRegion && !st.dragging_select {
        if st.last_record_mode_dock.dock_rect.is_valid()
            && st.last_record_mode_dock.dock_rect.contains_point(p)
        {
            return CaptureCursorKind::Hand;
        }
        CaptureCursorKind::Arrow
    } else {
        CaptureCursorKind::Cross
    }
}

/// 解析并将对应 Win32 光标（含 DPI 感知双色镂空 ARGB 准星与旋转硬件光标）立即应用到当前窗口线程。
pub fn apply_capture_cursor(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> CaptureCursorKind {
    let kind = resolve_capture_cursor_kind(ov, st, pt);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let dpi = mon.dpi_scale.clamp(1.0, 6.0);
    let custom = match kind {
        CaptureCursorKind::Cross => get_beautiful_crosshair_cursor(dpi),
        CaptureCursorKind::Rotate => get_rotate_hardware_cursor(dpi),
        _ => None,
    };
    unsafe {
        if let Some(hcur) = custom {
            let _ = SetCursor(Some(hcur));
        } else if let Ok(hcur) = LoadCursorW(None, kind.to_win32_cursor_id()) {
            let _ = SetCursor(Some(hcur));
        }
    }
    kind
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::capture_overlay::InlineTextEditState;
    use t3k_capture_markup::{
        ArrowStyle, MarkupElement, StylePopoverPopupState, StylePopoverType,
    };
    use t3k_graphics::{MonitorWorkArea, RectF, RectI};
    use t3k_screen_selector::{SelectorClientRole, SelectorSessionState};

    fn make_selected_overlay(mode: OverlayModeKind, sel: RectI) -> CaptureOverlayMultiMonitor {
        let mut ov = CaptureOverlayMultiMonitor::default();
        ov.scene.mode = mode;
        ov.monitor_works = vec![MonitorWorkArea::new(
            RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0),
            1.0,
        )];
        ov.selector = SelectorSessionState::new_idle(
            t3k_screen_selector::ScreenRect::new(0, 0, 1920, 1080),
            Default::default(),
        );
        let role = if mode == OverlayModeKind::RecordRegion {
            SelectorClientRole::Recording
        } else {
            SelectorClientRole::Screenshot
        };
        let _ = ov.selector.begin_for_role(role);
        ov.selector.selection = Some(t3k_screen_selector::ScreenRect::new(
            sel.left,
            sel.top,
            sel.width(),
            sel.height(),
        ));
        ov
    }

    #[test]
    fn cursor_policy_covers_pre_selection_and_dragging_priorities() {
        let mut ov_rec = CaptureOverlayMultiMonitor::default();
        ov_rec.scene.mode = OverlayModeKind::RecordRegion;
        let mut st = CaptureInteractionState::default();
        assert_eq!(
            resolve_capture_cursor_kind(&ov_rec, &st, (300, 300)),
            CaptureCursorKind::Arrow
        );

        let mut ov_shot = CaptureOverlayMultiMonitor::default();
        ov_shot.scene.mode = OverlayModeKind::Screenshot;
        assert_eq!(
            resolve_capture_cursor_kind(&ov_shot, &st, (300, 300)),
            CaptureCursorKind::Cross
        );

        // 有选区后进入 Level 1 优先级校验
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 600, 500));
        st.dragging_toolbar = true;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::SizeAll
        );
        st.dragging_toolbar = false;

        st.resizing_handle = HitArea::RT;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::SizeNeSw
        );
        st.resizing_handle = HitArea::None;

        st.drawing_markup = true;
        ov.active_tool = Some(MarkupTool::Text);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::IBeam
        );
        ov.active_tool = Some(MarkupTool::Arrow);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::Cross
        );
    }

    #[test]
    fn cursor_policy_covers_toolbar_popup_sizehud_and_selection_handles() {
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 700, 600));
        let mut st = CaptureInteractionState::default();
        st.last_toolbar_layout.grip_rect = RectF::from_xywh(120.0, 620.0, 16.0, 32.0);
        st.last_toolbar_layout.primary_rect = RectF::from_xywh(120.0, 620.0, 420.0, 44.0);
        st.last_size_hud.outer_rect = RectF::from_xywh(100.0, 66.0, 140.0, 26.0);

        // 握把 -> SizeAll；工具栏空白 -> Arrow；SizeHUD -> Hand
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (128, 632)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 632)),
            CaptureCursorKind::Arrow
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (150, 76)),
            CaptureCursorKind::Hand
        );

        // 样式弹窗交互按钮 -> Hand，弹窗空白 -> Arrow
        ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState {
            kind: StylePopoverType::ShapeBorder,
            rect: Default::default(),
        }));
        let mon = MonitorWorkArea::new(RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let (popup_rc, items) = layout_active_popup(&ov, st.last_toolbar_layout.primary_rect, mon);
        assert!(!items.is_empty());
        let first_item = items[0].rect.center();
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (first_item.x as i32, first_item.y as i32)),
            CaptureCursorKind::Hand
        );
        // 即使弹窗矩形与主工具栏握把/面板矩形重叠，active_popup 也必须优先于工具栏获得光标控制权
        let saved_primary = st.last_toolbar_layout.primary_rect;
        let saved_grip = st.last_toolbar_layout.grip_rect;
        st.last_toolbar_layout.secondary_rect = saved_primary;
        st.last_toolbar_layout.primary_rect = RectF::from_xywh(
            popup_rc.left,
            popup_rc.top,
            popup_rc.right - popup_rc.left,
            popup_rc.bottom - popup_rc.top,
        );
        st.last_toolbar_layout.grip_rect = items[0].rect;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (first_item.x as i32, first_item.y as i32)),
            CaptureCursorKind::Hand
        );
        st.last_toolbar_layout.secondary_rect = RectF::default();
        st.last_toolbar_layout.primary_rect = saved_primary;
        st.last_toolbar_layout.grip_rect = saved_grip;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (popup_rc.left as i32 + 2, popup_rc.top as i32 + 2)),
            CaptureCursorKind::Arrow
        );
        ov.set_active_popup(ActiveCapturePopup::None);

        // 选区 8 向控点 + 内部 vs 外部
        ov.active_tool = Some(MarkupTool::Text);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (100, 100)),
            CaptureCursorKind::SizeNwSe
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (700, 100)),
            CaptureCursorKind::SizeNeSw
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (400, 100)),
            CaptureCursorKind::SizeNs
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (100, 350)),
            CaptureCursorKind::SizeWe
        );
        // 选区内部：Text 工具 -> IBeam；Arrow 工具 -> Cross；无工具 -> SizeAll；选区外 -> Arrow
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::IBeam
        );
        ov.inline_text_edit = Some(InlineTextEditState {
            element_id: 1,
            caret_pos: 2,
            sel_range: None,
            blink_start_ms: 0,
        });
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::Arrow
        );
        ov.inline_text_edit = None;

        ov.active_tool = Some(MarkupTool::Arrow);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::Cross
        );
        ov.active_tool = None;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (30, 30)),
            CaptureCursorKind::Arrow
        );
    }

    #[test]
    fn cursor_policy_detects_arrow_and_rect_elements_even_with_active_tool() {
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 800, 700));
        ov.active_tool = Some(MarkupTool::Arrow);
        let mut arrow = MarkupElement::new(0, MarkupTool::Arrow);
        arrow.arrow_style = ArrowStyle::Standard;
        arrow.start_pt = PointI::new(220, 260);
        arrow.end_pt = PointI::new(420, 260);
        arrow.thickness = 4.0;
        let arrow_id = ov.push_annotation(arrow);

        let mut rect = MarkupElement::new(0, MarkupTool::Rectangle);
        rect.start_pt = PointI::new(220, 360);
        rect.end_pt = PointI::new(420, 480);
        rect.thickness = 3.0;
        let rect_id = ov.push_annotation(rect);
        ov.selected_element_id = Some(arrow_id);

        let st = CaptureInteractionState::default();
        // 即使当前激活工具是 Arrow：
        // - 悬停在旧箭头主体段上为 SizeAll
        // - 悬停在已选中箭头中点弯曲绿柄 (320, 260) 与端点 (220, 260) 上均为精确 Cross (D-10)
        // - 未选中矩形角点仅命中主体 SizeAll（防未选中隐形手柄误触），选中矩形后角点升级为 SizeNwSe
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (270, 260)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (320, 260)),
            CaptureCursorKind::Cross
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (220, 260)),
            CaptureCursorKind::Cross
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (220, 360)),
            CaptureCursorKind::SizeAll
        );
        ov.selected_element_id = Some(rect_id);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (220, 360)),
            CaptureCursorKind::SizeNwSe
        );
        ov.selected_element_id = Some(arrow_id);
        // 空白处保持 Cross
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (650, 620)),
            CaptureCursorKind::Cross
        );

        // 橡皮擦下忽略已有图元，保持 Cross
        ov.active_tool = Some(MarkupTool::Eraser);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (320, 260)),
            CaptureCursorKind::Cross
        );

        // 选区无工具时：内角圆角手柄 -> CornerRadius(0)；QR 悬浮胶囊 -> Hand；行内尺寸框 -> IBeam
        ov.active_tool = None;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (122, 122)),
            CaptureCursorKind::CornerRadius(0)
        );
        let mut st2 = CaptureInteractionState::default();
        st2.last_qr_chip.chip_rect = RectF::from_xywh(100.0, 710.0, 200.0, 28.0);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st2, (150, 720)),
            CaptureCursorKind::Hand
        );
        ov.size_inline_edit.active = true;
        st2.last_size_hud.inline_w_rect = RectF::from_xywh(120.0, 66.0, 54.0, 24.0);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st2, (140, 75)),
            CaptureCursorKind::IBeam
        );
    }
}
