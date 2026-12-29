//! `#464` 非模态透明外扩画布引擎 (`ModelessCanvasExpandHelper`)。
//!
//! 核心职责：
//! 1. 世界坐标四边拖扩/裁切几何求解 (`compute_expanded_canvas_placement` / `adjust_modeless_selection_expandable`)；
//! 2. 拖拽交互期解除 `HRGN` / 静止态复合 `HRGN` 穿透策略 (`should_relax_modeless_hit_region` / `collect_modeless_interactive_rects`)；
//! 3. 世界坐标对齐浅/深透明棋盘格预览底图 (`build_checkerboard_preview_base`)；
//! 4. **黑/白双底差值反解真透明 BGRA Alpha** 导出算法 (`compose_expanded_output`)：
//!    在纯黑垫片与纯白垫片上分别光栅化矢量图层，利用线性合成方程
//!    $B = \alpha C, \; W = \alpha C + (1 - \alpha) \cdot 255$ 反解 $\alpha = 255 - (W - B)$，
//!    保证外扩透明区全部抗锯齿半透明标注 Alpha 恢复误差 $\le 1/255$。

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI, expand_rect_for_glass_shadow};

use crate::constants::CHECKERBOARD_CELL_PX;
use crate::rasterizer::{
    MarkupRasterizer, compute_adaptive_text_outline_color, sample_region_luminance,
};
use crate::types::{MarkupElement, MarkupTool, PointI};

/// 截图标注与外扩选区完整几何操控手柄枚举（保留既有 9 个变体名称 100% 兼容）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectionHandle {
    Body,
    LeftTop,
    Top,
    RightTop,
    Right,
    RightBottom,
    Bottom,
    LeftBottom,
    Left,
    /// 局部放大镜：独立拖拽采样源取景中心 (`start_pt`)，镜面端保持不动。
    FocusSource,
    /// 局部放大镜：独立拖拽放大镜面中心 (`end_pt`)，源取景中心保持不动。
    LensOffset,
    /// 8 类可旋转图元：顶部棒棒糖旋转柄及四角外圈隐形旋转环带。
    Rotate,
    /// 矩形 / 圆角矩形 / 矩形聚光灯：内角圆角拖拽手柄。
    CornerRadius,
    /// 文本框编辑态：顶边微晶拖拽抓手及外围拖移环带。
    TextMoveBorder,
    /// 曲面文字 (`CurvedText`) 与三次丝带箭头 (`CubicRibbon`) 的贝塞尔控制点 (`0..=3`)。
    BezierControl(u8),
    /// 多点折线 (`is_multi_point`) 顶点控制柄索引。
    PolylineVertex(usize),
    /// 直线 / 普通箭头 / `SweepFade` 曲线箭头的中点弯曲弧度绿柄。
    MidpointBend,
}

impl SelectionHandle {
    /// 是否属于 8 方向矩形包围盒拉伸手柄 (`LeftTop..Left`)。
    #[inline]
    pub const fn is_box_resize_handle(self) -> bool {
        matches!(
            self,
            Self::LeftTop
                | Self::Top
                | Self::RightTop
                | Self::Right
                | Self::RightBottom
                | Self::Bottom
                | Self::LeftBottom
                | Self::Left
        )
    }

    /// 是否属于 4 角缩放手柄 (`LeftTop` / `RightTop` / `RightBottom` / `LeftBottom`)。
    #[inline]
    pub const fn is_corner_resize_handle(self) -> bool {
        matches!(
            self,
            Self::LeftTop | Self::RightTop | Self::RightBottom | Self::LeftBottom
        )
    }

    /// 是否属于 4 边中点拉伸手柄 (`Top` / `Right` / `Bottom` / `Left`)。
    #[inline]
    pub const fn is_edge_resize_handle(self) -> bool {
        matches!(self, Self::Top | Self::Right | Self::Bottom | Self::Left)
    }

    /// 是否属于平移/定位语义手柄（主体平移、文本框顶边抓手、放大镜源点/镜面独立挪动）。
    #[inline]
    pub const fn is_move_like(self) -> bool {
        matches!(
            self,
            Self::Body | Self::TextMoveBorder | Self::FocusSource | Self::LensOffset
        )
    }

    /// 是否属于局部放大镜专属双端独立手柄。
    #[inline]
    pub const fn is_magnifier_handle(self) -> bool {
        matches!(self, Self::FocusSource | Self::LensOffset)
    }

    /// 是否属于曲线控制点、弯曲柄或折线顶点手柄。
    #[inline]
    pub const fn is_curve_or_vertex_handle(self) -> bool {
        matches!(
            self,
            Self::BezierControl(_) | Self::PolylineVertex(_) | Self::MidpointBend
        )
    }

    /// 是否为非 `Body` 的独立控制手柄。
    #[inline]
    pub const fn is_interactive_handle(self) -> bool {
        !matches!(self, Self::Body)
    }

    /// 提取贝塞尔控制点索引 (`0..=3`)。
    #[inline]
    pub const fn bezier_index(self) -> Option<u8> {
        match self {
            Self::BezierControl(idx) => Some(idx),
            _ => None,
        }
    }

    /// 提取多点折线顶点索引。
    #[inline]
    pub const fn polyline_vertex_index(self) -> Option<usize> {
        match self {
            Self::PolylineVertex(idx) => Some(idx),
            _ => None,
        }
    }
}

/// 外扩/裁切画布与原图之间的相对几何关系（支持多屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExpandedCanvasPlacement {
    /// 原图左上角在新画布坐标系中的 X 偏移（向左外扩时 > 0，向内裁切时 < 0）。
    pub offset_x: i32,
    /// 原图左上角在新画布坐标系中的 Y 偏移。
    pub offset_y: i32,
    pub canvas_width: u32,
    pub canvas_height: u32,
    /// 目标选区是否至少有一边超出原图物理边界。
    pub is_expanded: bool,
    /// 原图内部有效交集区域（原图局部坐标）。
    pub src_roi: RectI,
    /// 新画布内部放置原图交集的目标区域（新画布局部坐标）。
    pub dst_roi: RectI,
}

/// 计算目标选区 `target_rect` 相对原图 `(base_origin, base_w x base_h)` 的精确放置几何。
pub fn compute_expanded_canvas_placement(
    base_origin: PointI,
    base_w: u32,
    base_h: u32,
    target_rect: RectI,
) -> ExpandedCanvasPlacement {
    let mut p = ExpandedCanvasPlacement::default();
    if base_w == 0 || base_h == 0 || !target_rect.is_valid() {
        return p;
    }
    p.canvas_width = target_rect.width() as u32;
    p.canvas_height = target_rect.height() as u32;
    p.offset_x = base_origin.x - target_rect.left;
    p.offset_y = base_origin.y - target_rect.top;

    let local_left = target_rect.left - base_origin.x;
    let local_top = target_rect.top - base_origin.y;
    let local_right = target_rect.right - base_origin.x;
    let local_bottom = target_rect.bottom - base_origin.y;

    let inter_l = local_left.max(0);
    let inter_t = local_top.max(0);
    let inter_r = local_right.min(base_w as i32);
    let inter_b = local_bottom.min(base_h as i32);
    if inter_r > inter_l && inter_b > inter_t {
        p.src_roi = RectI::new(inter_l, inter_t, inter_r, inter_b);
        p.dst_roi = RectI::new(
            inter_l - local_left,
            inter_t - local_top,
            inter_r - local_left,
            inter_b - local_top,
        );
    }

    p.is_expanded = target_rect.left < base_origin.x
        || target_rect.top < base_origin.y
        || target_rect.right > base_origin.x + base_w as i32
        || target_rect.bottom > base_origin.y + base_h as i32;
    p
}

/// 非模态外扩画布 8 向选区拖拽与整体平移求解器（受显示器工作区边界 `clamp_bounds` 安全夹紧）。
/// 返回 `(new_rect, resized)`，其中 `resized == true` 表示尺寸变化需刷新预览底图。
pub fn adjust_modeless_selection_expandable(
    start_rect: RectI,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
    clamp_bounds: RectI,
    min_size: i32,
) -> (RectI, bool) {
    let min_dim = min_size.max(8);
    let min_l = clamp_bounds.left;
    let min_t = clamp_bounds.top;
    let max_r = clamp_bounds.right.max(min_l + min_dim);
    let max_b = clamp_bounds.bottom.max(min_t + min_dim);

    if handle == SelectionHandle::Body {
        let cur_w = start_rect.width().max(min_dim);
        let cur_h = start_rect.height().max(min_dim);
        let next_l = (start_rect.left + dx).clamp(min_l, (max_r - cur_w).max(min_l));
        let next_t = (start_rect.top + dy).clamp(min_t, (max_b - cur_h).max(min_t));
        return (RectI::from_xywh(next_l, next_t, cur_w, cur_h), false);
    }

    let mut l = start_rect.left;
    let mut t = start_rect.top;
    let mut r = start_rect.right;
    let mut b = start_rect.bottom;

    match handle {
        SelectionHandle::Left | SelectionHandle::LeftTop | SelectionHandle::LeftBottom => {
            l = (start_rect.left + dx).clamp(min_l, r - min_dim);
        }
        SelectionHandle::Right | SelectionHandle::RightTop | SelectionHandle::RightBottom => {
            r = (start_rect.right + dx).clamp(l + min_dim, max_r);
        }
        _ => {}
    }
    match handle {
        SelectionHandle::Top | SelectionHandle::LeftTop | SelectionHandle::RightTop => {
            t = (start_rect.top + dy).clamp(min_t, b - min_dim);
        }
        SelectionHandle::Bottom | SelectionHandle::LeftBottom | SelectionHandle::RightBottom => {
            b = (start_rect.bottom + dy).clamp(t + min_dim, max_b);
        }
        _ => {}
    }

    let next = RectI::new(l, t, r, b);
    let resized = next.width() != start_rect.width()
        || next.height() != start_rect.height()
        || next.left != start_rect.left
        || next.top != start_rect.top;
    (next, resized)
}

/// 检测 `ImageBuf` 是否包含任意非全不透明像素 (`alpha < 255`)。
pub fn image_has_transparency(img: &ImageBuf) -> bool {
    if !img.format().has_alpha() {
        return false;
    }
    let straight = img.convert_to(PixelFormat::Bgra8Straight);
    for y in 0..straight.height() {
        let row = straight.row(y);
        for px in row.as_chunks::<4>().0 {
            if px[3] < 255 {
                return true;
            }
        }
    }
    false
}

/// 棋盘格亮/暗主题配色（BGR 字节顺序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckerPalette {
    pub light_bgr: [u8; 3],
    pub dark_bgr: [u8; 3],
}

#[inline]
pub const fn resolve_checker_palette(dark_theme: bool) -> CheckerPalette {
    if dark_theme {
        // 深色主题温和石板棋盘格：#2D3440 / #222832
        CheckerPalette {
            light_bgr: [64, 52, 45],
            dark_bgr: [50, 40, 34],
        }
    } else {
        // 浅色主题极简清透棋盘格：#F8FAFC / #E2E8F0
        CheckerPalette {
            light_bgr: [252, 250, 248],
            dark_bgr: [240, 232, 226],
        }
    }
}

/// 构建世界坐标对齐的透明棋盘格预览底图（仅用于实时交互预览，绝不进入导出成品）。
pub fn build_checkerboard_preview_base(
    base_image: &ImageBuf,
    base_origin: PointI,
    target_rect: RectI,
    dark_theme: bool,
    cell_px: i32,
) -> Option<ImageBuf> {
    if !target_rect.is_valid() {
        return None;
    }
    let w = target_rect.width() as u32;
    let h = target_rect.height() as u32;
    let cell = cell_px.max(4);
    let pal = resolve_checker_palette(dark_theme);
    let mut preview = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;

    for y in 0..h {
        let wy = target_rect.top + y as i32;
        let gy = wy.div_euclid(cell);
        let drow = preview.row_mut(y);
        for x in 0..w {
            let wx = target_rect.left + x as i32;
            let gx = wx.div_euclid(cell);
            let bgr = if ((gx + gy) & 1) == 0 {
                pal.light_bgr
            } else {
                pal.dark_bgr
            };
            let o = (x as usize) * 4;
            drow[o] = bgr[0];
            drow[o + 1] = bgr[1];
            drow[o + 2] = bgr[2];
            drow[o + 3] = 255;
        }
    }

    let pl = compute_expanded_canvas_placement(
        base_origin,
        base_image.width(),
        base_image.height(),
        target_rect,
    );
    if !pl.src_roi.is_valid() {
        return Some(preview);
    }

    let src = base_image.convert_to(PixelFormat::Bgra8Straight);
    for dy in 0..(pl.src_roi.height() as u32) {
        let srow = src.row((pl.src_roi.top as u32) + dy);
        let drow = preview.row_mut((pl.dst_roi.top as u32) + dy);
        for dx in 0..(pl.src_roi.width() as usize) {
            let so = ((pl.src_roi.left as usize) + dx) * 4;
            let doff = ((pl.dst_roi.left as usize) + dx) * 4;
            let a = srow[so + 3] as u32;
            if a == 255 {
                drow[doff..doff + 3].copy_from_slice(&srow[so..so + 3]);
            } else if a > 0 {
                let inv = 255 - a;
                for c in 0..3 {
                    drow[doff + c] =
                        ((srow[so + c] as u32 * a + drow[doff + c] as u32 * inv + 127) / 255) as u8;
                }
            }
        }
    }
    Some(preview)
}

/// 构建外扩/裁切后的纯净干净底图（`Bgra8Straight`，外扩区 `Alpha = 0` 全透明，原图区 1:1 保留）。
pub fn build_expanded_clean_base_bgra(
    clean_base: &ImageBuf,
    base_origin: PointI,
    target_rect: RectI,
) -> Option<ImageBuf> {
    if !target_rect.is_valid() {
        return None;
    }
    let mut out = ImageBuf::new_zeroed(
        target_rect.width() as u32,
        target_rect.height() as u32,
        PixelFormat::Bgra8Straight,
    )?;
    let pl = compute_expanded_canvas_placement(
        base_origin,
        clean_base.width(),
        clean_base.height(),
        target_rect,
    );
    if !pl.src_roi.is_valid() {
        return Some(out);
    }
    let src = clean_base.convert_to(PixelFormat::Bgra8Straight);
    let copy_bytes = (pl.src_roi.width() as usize) * 4;
    for dy in 0..(pl.src_roi.height() as u32) {
        let srow = src.row((pl.src_roi.top as u32) + dy);
        let drow = out.row_mut((pl.dst_roi.top as u32) + dy);
        let soff = (pl.src_roi.left as usize) * 4;
        let doff = (pl.dst_roi.left as usize) * 4;
        drow[doff..doff + copy_bytes].copy_from_slice(&srow[soff..soff + copy_bytes]);
    }
    Some(out)
}

/// 非模态外扩透明画布合成导出结果。
#[derive(Debug, Clone)]
pub struct ExpandedCompositionOutput {
    /// 外扩/裁切后的纯净无标注底图（供 `#464` Sidecar 持久化）。
    pub clean_base: ImageBuf,
    /// 真透明 BGRA 最终成品图（外扩透明区标注 Alpha 经黑/白双底差值精确反解）。
    pub composited: ImageBuf,
    /// 是否走了透明通道双底反解管线。
    pub has_transparency: bool,
}

/// 黑/白双底差值反解真透明 BGRA Alpha 纯数学核（可供独立单测验证误差 `<= 1/255`）。
///
/// 给定原透明底图像素 `base_bgra`、黑底合成像素 `black_bgra` 与白底合成像素 `white_bgra`：
/// - 若 `base_bgra[3] == 255`，原图区域已完全不透明，直接返回黑底结果 + `A = 255`；
/// - 否则根据线性合成方程：
///   - `B_c = alpha * C_c`
///   - `W_c = alpha * C_c + (1 - alpha) * 255`
///
/// 反解 `alpha_c = clamp(255 - (W_c - B_c), 0, 255)`，三通道均值取整得最终 `alpha`，
/// 再反解直通颜色 `C_c = clamp(round(B_c * 255 / alpha), 0, 255)`。
#[inline]
pub fn recover_true_alpha_pixel(
    base_bgra: [u8; 4],
    black_bgra: [u8; 4],
    white_bgra: [u8; 4],
) -> [u8; 4] {
    if base_bgra[3] == 255 {
        return [black_bgra[0], black_bgra[1], black_bgra[2], 255];
    }
    let db = white_bgra[0] as i32 - black_bgra[0] as i32;
    let dg = white_bgra[1] as i32 - black_bgra[1] as i32;
    let dr = white_bgra[2] as i32 - black_bgra[2] as i32;
    let a_b = (255 - db).clamp(0, 255);
    let a_g = (255 - dg).clamp(0, 255);
    let a_r = (255 - dr).clamp(0, 255);
    let alpha = (a_b + a_g + a_r + 1) / 3;
    if alpha <= 0 {
        [0, 0, 0, 0]
    } else if alpha >= 255 {
        [black_bgra[0], black_bgra[1], black_bgra[2], 255]
    } else {
        let b_out = ((black_bgra[0] as i32 * 255 + alpha / 2) / alpha).clamp(0, 255) as u8;
        let g_out = ((black_bgra[1] as i32 * 255 + alpha / 2) / alpha).clamp(0, 255) as u8;
        let r_out = ((black_bgra[2] as i32 * 255 + alpha / 2) / alpha).clamp(0, 255) as u8;
        [b_out, g_out, r_out, alpha as u8]
    }
}

/// 外扩透明画布与矢量标注的真 Alpha 导出合成器 (SSOT / Issue #464)。
pub fn compose_expanded_output(
    clean_base: &ImageBuf,
    base_origin: PointI,
    target_rect: RectI,
    elements: &[MarkupElement],
) -> Option<ExpandedCompositionOutput> {
    if !target_rect.is_valid() {
        return None;
    }
    let pl = compute_expanded_canvas_placement(
        base_origin,
        clean_base.width(),
        clean_base.height(),
        target_rect,
    );
    let has_alpha = pl.is_expanded || image_has_transparency(clean_base);
    let clean_bgra = build_expanded_clean_base_bgra(clean_base, base_origin, target_rect)?;

    if elements.is_empty() {
        return Some(ExpandedCompositionOutput {
            clean_base: clean_bgra.clone(),
            composited: clean_bgra,
            has_transparency: has_alpha,
        });
    }

    if !has_alpha {
        let composited = MarkupRasterizer::composite(&clean_bgra, elements)?;
        return Some(ExpandedCompositionOutput {
            clean_base: clean_bgra,
            composited,
            has_transparency: false,
        });
    }

    // 构造纯黑垫片与纯白垫片（不透明区域保留 100% 原像素）
    let w = clean_bgra.width();
    let h = clean_bgra.height();
    let mut matte_black = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    let mut matte_white = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    for y in 0..h {
        let srow = clean_bgra.row(y);
        let brow = matte_black.row_mut(y);
        let wrow = matte_white.row_mut(y);
        for x in 0..(w as usize) {
            let o = x * 4;
            let a = srow[o + 3] as u32;
            if a == 255 {
                brow[o..o + 4].copy_from_slice(&srow[o..o + 4]);
                wrow[o..o + 4].copy_from_slice(&srow[o..o + 4]);
            } else if a == 0 {
                brow[o..o + 4].copy_from_slice(&[0, 0, 0, 255]);
                wrow[o..o + 4].copy_from_slice(&[255, 255, 255, 255]);
            } else {
                let inv = 255 - a;
                for c in 0..3 {
                    brow[o + c] = ((srow[o + c] as u32 * a + 127) / 255) as u8;
                    wrow[o + c] = ((srow[o + c] as u32 * a + 255 * inv + 127) / 255) as u8;
                }
                brow[o + 3] = 255;
                wrow[o + 3] = 255;
            }
        }
    }

    // 固定 Text 元素的 Auto 描边色，确保黑/白双底绘制出的描边完全一致，杜绝反解 Alpha 偏差
    let mut stabilized: Vec<MarkupElement> = elements.to_vec();
    for elem in &mut stabilized {
        if matches!(elem.tool, MarkupTool::Text | MarkupTool::CurvedText)
            && elem.text_outline
            && elem.text_outline_color.is_auto()
        {
            let luma = sample_region_luminance(&matte_white, elem.bounding_box());
            elem.text_outline_color = compute_adaptive_text_outline_color(elem.color, luma);
        }
    }

    let out_black = MarkupRasterizer::composite(&matte_black, &stabilized)?;
    let out_white = MarkupRasterizer::composite(&matte_white, &stabilized)?;

    let mut result = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
    for y in 0..h {
        let base_row = clean_bgra.row(y);
        let row_b = out_black.row(y);
        let row_w = out_white.row(y);
        let dst_row = result.row_mut(y);
        for x in 0..(w as usize) {
            let o = x * 4;
            let px = recover_true_alpha_pixel(
                [base_row[o], base_row[o + 1], base_row[o + 2], base_row[o + 3]],
                [row_b[o], row_b[o + 1], row_b[o + 2], row_b[o + 3]],
                [row_w[o], row_w[o + 1], row_w[o + 2], row_w[o + 3]],
            );
            dst_row[o..o + 4].copy_from_slice(&px);
        }
    }

    Some(ExpandedCompositionOutput {
        clean_base: clean_bgra,
        composited: result,
        has_transparency: true,
    })
}

/// 非模态透明覆盖层的连续交互态标志位（用于 `HRGN` 穿透/解除策略判定）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelessInteractionFlags {
    pub dragging_selection: bool,
    pub adjusting_selection: bool,
    pub marking: bool,
    pub manipulating_element: bool,
    pub adjusting_corner_radius: bool,
    pub dragging_toolbar: bool,
    pub erasing_stroke: bool,
    pub selecting_text: bool,
    pub dragging_modeless_pin: bool,
    pub toolbar_button_pressed: bool,
    pub customizer_inline_drag: bool,
    pub style_popover_slider_drag: bool,
    pub slider_popup_drag: bool,
}

/// 纯策略：判定非模态透明覆盖层是否处于连续交互态，应临时解除 `SetWindowRgn`：
/// - `true`：连续拖拽/标绘期（窗口由 `SetCapture` 持有鼠标），解除 `HRGN` 避免高频重建内核区域与裁切投影；
/// - `false`：静止态，立即应用复合矩形并集 `HRGN`，外部空白区跨进程鼠标 100% 穿透底层桌面。
#[inline]
pub const fn should_relax_modeless_hit_region(flags: &ModelessInteractionFlags) -> bool {
    flags.dragging_selection
        || flags.adjusting_selection
        || flags.marking
        || flags.manipulating_element
        || flags.adjusting_corner_radius
        || flags.dragging_toolbar
        || flags.erasing_stroke
        || flags.selecting_text
        || flags.dragging_modeless_pin
        || flags.toolbar_button_pressed
        || flags.customizer_inline_drag
        || flags.style_popover_slider_drag
        || flags.slider_popup_drag
}

/// 静止态复合 `HRGN` 采集输入。
#[derive(Debug, Clone, Default)]
pub struct ModelessOverlayLayoutSnapshot {
    pub surface_width: i32,
    pub surface_height: i32,
    pub dpi_scale: f32,
    pub selection_rect: RectI,
    pub beauty_shell_enabled: bool,
    pub beauty_shell_padding: i32,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: Option<RectF>,
    pub selection_side_rect: Option<RectF>,
    pub size_hud_rect: Option<RectF>,
    pub active_overlay_rects: Vec<RectF>,
    pub toast_rect: Option<RectF>,
}

/// 枚举非模态透明覆盖层静止态下的精确可见交互矩形并集（供 Win32 `CombineRgn(RGN_OR)` 生成复合 `HRGN`）。
pub fn collect_modeless_interactive_rects(snap: &ModelessOverlayLayoutSnapshot) -> Vec<RectI> {
    if snap.surface_width <= 0 || snap.surface_height <= 0 {
        return Vec::new();
    }
    let scale = if snap.dpi_scale > 0.0 {
        snap.dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let sw = snap.surface_width;
    let sh = snap.surface_height;
    let mut rects = Vec::with_capacity(12);

    let mut push_rect_f = |r: RectF, pad_l: f32, pad_t: f32, pad_r: f32, pad_b: f32| {
        if !r.is_valid() {
            return;
        }
        let l = (r.left - pad_l).floor().clamp(0.0, sw as f32) as i32;
        let t = (r.top - pad_t).floor().clamp(0.0, sh as f32) as i32;
        let ri = (r.right + pad_r).ceil().clamp(0.0, sw as f32) as i32;
        let b = (r.bottom + pad_b).ceil().clamp(0.0, sh as f32) as i32;
        if ri > l && b > t {
            rects.push(RectI::new(l, t, ri, b));
        }
    };

    if snap.selection_rect.is_valid() {
        let mut sel_pad = 42.0 * scale;
        if snap.beauty_shell_enabled {
            sel_pad += (snap.beauty_shell_padding.max(64) as f32) * scale + 36.0 * scale;
        }
        push_rect_f(snap.selection_rect.to_rect_f(), sel_pad, sel_pad, sel_pad, sel_pad);
    }

    let bar_pad_x = 28.0 * scale;
    let bar_pad_y = 44.0 * scale;
    push_rect_f(
        snap.primary_toolbar_rect,
        bar_pad_x,
        bar_pad_y,
        bar_pad_x,
        bar_pad_y,
    );
    if let Some(r) = snap.secondary_toolbar_rect {
        push_rect_f(r, bar_pad_x, bar_pad_y, bar_pad_x, bar_pad_y);
    }
    if let Some(r) = snap.selection_side_rect {
        push_rect_f(r, bar_pad_y, bar_pad_x, bar_pad_y, bar_pad_x);
    }

    let mut push_glass = |r: RectF| {
        if r.is_valid() {
            let expanded = expand_rect_for_glass_shadow(r, scale);
            push_rect_f(expanded, 0.0, 0.0, 0.0, 0.0);
        }
    };
    if let Some(r) = snap.size_hud_rect {
        push_glass(r);
    }
    for &r in &snap.active_overlay_rects {
        push_glass(r);
    }
    if let Some(r) = snap.toast_rect {
        push_glass(r);
    }

    rects
}

/// 使用默认棋盘格边长构建预览底图（快捷入口）。
pub fn build_default_checkerboard_preview(
    base_image: &ImageBuf,
    base_origin: PointI,
    target_rect: RectI,
    dark_theme: bool,
) -> Option<ImageBuf> {
    build_checkerboard_preview_base(
        base_image,
        base_origin,
        target_rect,
        dark_theme,
        CHECKERBOARD_CELL_PX,
    )
}
