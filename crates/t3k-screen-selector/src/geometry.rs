//! 多屏矩形几何、安全夹紧（零 `.clamp(min, max)` panic 风险）与手柄命中测试。

/// 屏幕整型坐标点（支持多屏副屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

impl ScreenPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// 屏幕整型矩形（左上闭区间、右下开区间语义：`right = x + width`, `bottom = y + height`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width: if width < 0 { 0 } else { width },
            height: if height < 0 { 0 } else { height },
        }
    }

    pub fn from_points(a: ScreenPoint, b: ScreenPoint) -> Self {
        let left = a.x.min(b.x);
        let top = a.y.min(b.y);
        let right = a.x.max(b.x);
        let bottom = a.y.max(b.y);
        Self {
            x: left,
            y: top,
            width: right.saturating_sub(left),
            height: bottom.saturating_sub(top),
        }
    }

    #[inline]
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.width)
    }

    #[inline]
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.height)
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    #[inline]
    pub const fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            (self.width as i64).saturating_mul(self.height as i64)
        }
    }

    #[inline]
    pub const fn contains_point(self, pt: ScreenPoint) -> bool {
        !self.is_empty()
            && pt.x >= self.x
            && pt.x < self.right()
            && pt.y >= self.y
            && pt.y < self.bottom()
    }

    /// 返回两个矩形的交集（无交集返回 `None`）。
    pub fn intersect(self, other: Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            None
        } else {
            Some(Self {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            })
        }
    }

    /// 计算与另一矩形的并集包围盒。
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self {
            x: left,
            y: top,
            width: right.saturating_sub(left),
            height: bottom.saturating_sub(top),
        }
    }
}

/// 选区交互手柄命中区。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectionHandle {
    Outside,
    InteriorMove,
    North,
    South,
    West,
    East,
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

/// 安全整型夹紧（当 `lo > hi` 时永不 panic，安全收敛至 `lo`）。
#[inline]
pub const fn clamp_i32_safe(val: i32, lo: i32, hi: i32) -> i32 {
    if lo >= hi || val < lo {
        lo
    } else if val > hi {
        hi
    } else {
        val
    }
}

/// 安全浮点夹紧（过滤 NaN/Inf，当 `lo > hi` 时安全收敛至 `lo`）。
#[inline]
pub fn clamp_finite_f32(val: f32, lo: f32, hi: f32) -> f32 {
    if !val.is_finite() {
        return if lo.is_finite() { lo } else { 0.0 };
    }
    if lo >= hi || val < lo {
        lo
    } else if val > hi {
        hi
    } else {
        val
    }
}

/// 将屏幕坐标点安全夹紧到虚拟桌面边界内部 `[left, right - 1]` x `[top, bottom - 1]`。
pub fn clamp_point_to_bounds(pt: ScreenPoint, bounds: ScreenRect) -> ScreenPoint {
    if bounds.is_empty() {
        return ScreenPoint::new(bounds.x, bounds.y);
    }
    ScreenPoint::new(
        clamp_i32_safe(pt.x, bounds.x, bounds.right().saturating_sub(1)),
        clamp_i32_safe(pt.y, bounds.y, bounds.bottom().saturating_sub(1)),
    )
}

/// 将选区矩形裁剪并保证不超出虚拟桌面边界，且维持最小有效尺寸 `min_size`。
pub fn clamp_rect_to_bounds(
    rect: ScreenRect,
    bounds: ScreenRect,
    min_size: i32,
) -> Option<ScreenRect> {
    if bounds.is_empty() {
        return None;
    }
    let min_dim = min_size.max(1).min(bounds.width).min(bounds.height);
    let w = clamp_i32_safe(rect.width, min_dim, bounds.width);
    let h = clamp_i32_safe(rect.height, min_dim, bounds.height);
    let max_x = bounds.right().saturating_sub(w);
    let max_y = bounds.bottom().saturating_sub(h);
    let x = clamp_i32_safe(rect.x, bounds.x, max_x);
    let y = clamp_i32_safe(rect.y, bounds.y, max_y);
    Some(ScreenRect::new(x, y, w, h))
}

/// 平移选区矩形并严格限制在虚拟桌面内。
pub fn translate_rect_clamped(
    rect: ScreenRect,
    dx: i32,
    dy: i32,
    bounds: ScreenRect,
) -> ScreenRect {
    if bounds.is_empty() || rect.is_empty() {
        return rect;
    }
    let w = rect.width.min(bounds.width);
    let h = rect.height.min(bounds.height);
    let next_x = clamp_i32_safe(rect.x.saturating_add(dx), bounds.x, bounds.right() - w);
    let next_y = clamp_i32_safe(rect.y.saturating_add(dy), bounds.y, bounds.bottom() - h);
    ScreenRect::new(next_x, next_y, w, h)
}

/// 命中测试选区 8 方位缩放手柄与内部移动区（支持自定义边缘容差像素）。
pub fn hit_test_selection_handle(
    rect: ScreenRect,
    pt: ScreenPoint,
    handle_radius_px: i32,
) -> SelectionHandle {
    if rect.is_empty() {
        return SelectionHandle::Outside;
    }
    let r = handle_radius_px.max(2);
    let left = rect.x;
    let right = rect.right();
    let top = rect.y;
    let bottom = rect.bottom();

    let near_left = (pt.x - left).abs() <= r;
    let near_right = (pt.x - right).abs() <= r;
    let near_top = (pt.y - top).abs() <= r;
    let near_bottom = (pt.y - bottom).abs() <= r;

    let in_x_band = pt.x >= left - r && pt.x <= right + r;
    let in_y_band = pt.y >= top - r && pt.y <= bottom + r;
    if !in_x_band || !in_y_band {
        return SelectionHandle::Outside;
    }

    match (near_left, near_right, near_top, near_bottom) {
        (true, _, true, _) => SelectionHandle::NorthWest,
        (_, true, true, _) => SelectionHandle::NorthEast,
        (true, _, _, true) => SelectionHandle::SouthWest,
        (_, true, _, true) => SelectionHandle::SouthEast,
        (true, _, _, _) => SelectionHandle::West,
        (_, true, _, _) => SelectionHandle::East,
        (_, _, true, _) => SelectionHandle::North,
        (_, _, _, true) => SelectionHandle::South,
        _ => {
            if rect.contains_point(pt) {
                SelectionHandle::InteriorMove
            } else {
                SelectionHandle::Outside
            }
        }
    }
}

/// 按手柄方位调整选区大小并保证边界安全。
pub fn resize_rect_by_handle(
    rect: ScreenRect,
    handle: SelectionHandle,
    cursor: ScreenPoint,
    bounds: ScreenRect,
    min_size: i32,
) -> ScreenRect {
    if bounds.is_empty() {
        return rect;
    }
    let pt = clamp_point_to_bounds(cursor, bounds);
    let min_dim = min_size.max(1).min(bounds.width).min(bounds.height);
    let mut left = rect.x;
    let mut top = rect.y;
    let mut right = rect.right();
    let mut bottom = rect.bottom();

    match handle {
        SelectionHandle::NorthWest => {
            left = pt.x.min(right - min_dim);
            top = pt.y.min(bottom - min_dim);
        }
        SelectionHandle::NorthEast => {
            right = pt.x.max(left + min_dim);
            top = pt.y.min(bottom - min_dim);
        }
        SelectionHandle::SouthWest => {
            left = pt.x.min(right - min_dim);
            bottom = pt.y.max(top + min_dim);
        }
        SelectionHandle::SouthEast => {
            right = pt.x.max(left + min_dim);
            bottom = pt.y.max(top + min_dim);
        }
        SelectionHandle::West => {
            left = pt.x.min(right - min_dim);
        }
        SelectionHandle::East => {
            right = pt.x.max(left + min_dim);
        }
        SelectionHandle::North => {
            top = pt.y.min(bottom - min_dim);
        }
        SelectionHandle::South => {
            bottom = pt.y.max(top + min_dim);
        }
        SelectionHandle::InteriorMove | SelectionHandle::Outside => {}
    }

    ScreenRect::new(
        left.max(bounds.x),
        top.max(bounds.y),
        (right - left).clamp(min_dim, bounds.width),
        (bottom - top).clamp(min_dim, bounds.height),
    )
}
