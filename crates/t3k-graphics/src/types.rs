//! `t3k-graphics` 基础纯值几何、色彩与统一错误类型。
//!
//! 所有结构均独立于 Win32 句柄生命周期，可在无 GPU 环境下进行 100% 离线确定性测试，
//! 并与微软 `windows 0.101.0` Direct2D / Win32 结构提供零开销互转。

use core::fmt;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows_numerics::Vector2;

/// 归一化浮点 RGBA 颜色（与 Direct2D `D2D1_COLOR_F` 内存语义 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorF {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorF {
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Self = Self::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Self = Self::rgba(1.0, 1.0, 1.0, 1.0);

    #[inline]
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn rgb_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: (r as f32) / 255.0,
            g: (g as f32) / 255.0,
            b: (b as f32) / 255.0,
            a,
        }
    }

    #[inline]
    pub const fn from_hex(rgb_hex: u32, alpha: f32) -> Self {
        Self {
            r: (((rgb_hex >> 16) & 0xFF) as f32) / 255.0,
            g: (((rgb_hex >> 8) & 0xFF) as f32) / 255.0,
            b: ((rgb_hex & 0xFF) as f32) / 255.0,
            a: alpha,
        }
    }

    #[inline]
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    #[inline]
    pub fn scale_alpha(self, factor: f32) -> Self {
        Self {
            a: (self.a * factor).clamp(0.0, 1.0),
            ..self
        }
    }

    #[inline]
    pub fn shift_luminance(self, delta: f32, alpha: f32) -> Self {
        Self {
            r: (self.r + delta).clamp(0.0, 1.0),
            g: (self.g + delta).clamp(0.0, 1.0),
            b: (self.b + delta).clamp(0.0, 1.0),
            a: alpha.clamp(0.0, 1.0),
        }
    }

    #[inline]
    pub fn clamped(self) -> Self {
        Self {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: self.a.clamp(0.0, 1.0),
        }
    }

    #[inline]
    pub const fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

impl From<ColorF> for D2D1_COLOR_F {
    #[inline]
    fn from(value: ColorF) -> Self {
        value.to_d2d()
    }
}

impl From<D2D1_COLOR_F> for ColorF {
    #[inline]
    fn from(value: D2D1_COLOR_F) -> Self {
        Self {
            r: value.r,
            g: value.g,
            b: value.b,
            a: value.a,
        }
    }
}

/// 二维浮点坐标点。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub const fn to_vector2(self) -> Vector2 {
        Vector2 {
            x: self.x,
            y: self.y,
        }
    }
}

impl From<PointF> for Vector2 {
    #[inline]
    fn from(value: PointF) -> Self {
        value.to_vector2()
    }
}

impl From<Vector2> for PointF {
    #[inline]
    fn from(value: Vector2) -> Self {
        Self {
            x: value.x,
            y: value.y,
        }
    }
}

/// 二维浮点尺寸。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeF {
    pub width: f32,
    pub height: f32,
}

impl SizeF {
    #[inline]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    #[inline]
    pub const fn to_d2d(self) -> D2D_SIZE_F {
        D2D_SIZE_F {
            width: self.width,
            height: self.height,
        }
    }
}

impl From<SizeF> for D2D_SIZE_F {
    #[inline]
    fn from(value: SizeF) -> Self {
        value.to_d2d()
    }
}

impl From<D2D_SIZE_F> for SizeF {
    #[inline]
    fn from(value: D2D_SIZE_F) -> Self {
        Self {
            width: value.width,
            height: value.height,
        }
    }
}

/// 二维浮点矩形（原生支持多屏负坐标原点，严禁假设 `(0, 0)`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    #[inline]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }

    #[inline]
    pub const fn from_size(width: f32, height: f32) -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: height,
        }
    }

    #[inline]
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    #[inline]
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub fn center(self) -> PointF {
        PointF::new(
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }

    #[inline]
    pub fn contains_point(self, pt: PointF) -> bool {
        pt.x >= self.left && pt.x < self.right && pt.y >= self.top && pt.y < self.bottom
    }

    #[inline]
    pub fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    #[inline]
    pub fn intersection_area(self, other: Self) -> f32 {
        let x1 = self.left.max(other.left);
        let y1 = self.top.max(other.top);
        let x2 = self.right.min(other.right);
        let y2 = self.bottom.min(other.bottom);
        if x2 <= x1 || y2 <= y1 {
            0.0
        } else {
            (x2 - x1) * (y2 - y1)
        }
    }

    #[inline]
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right - dx,
            bottom: self.bottom - dy,
        }
    }

    #[inline]
    pub fn expand(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left - dx,
            top: self.top - dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }

    #[inline]
    pub const fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

impl From<RectF> for D2D_RECT_F {
    #[inline]
    fn from(value: RectF) -> Self {
        value.to_d2d()
    }
}

impl From<D2D_RECT_F> for RectF {
    #[inline]
    fn from(value: D2D_RECT_F) -> Self {
        Self {
            left: value.left,
            top: value.top,
            right: value.right,
            bottom: value.bottom,
        }
    }
}

/// 物理像素整数矩形（兼容多屏负坐标，与 Win32 `RECT` 1:1 互转）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn from_xywh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    #[inline]
    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    #[inline]
    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub const fn contains_rect(self, inner: Self) -> bool {
        inner.left >= self.left
            && inner.top >= self.top
            && inner.right <= self.right
            && inner.bottom <= self.bottom
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    #[inline]
    pub const fn to_rect_f(self) -> RectF {
        RectF {
            left: self.left as f32,
            top: self.top as f32,
            right: self.right as f32,
            bottom: self.bottom as f32,
        }
    }

    #[inline]
    pub const fn to_win32(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

impl From<RectI> for RECT {
    #[inline]
    fn from(value: RectI) -> Self {
        value.to_win32()
    }
}

impl From<RECT> for RectI {
    #[inline]
    fn from(value: RECT) -> Self {
        Self {
            left: value.left,
            top: value.top,
            right: value.right,
            bottom: value.bottom,
        }
    }
}

/// 图形引擎统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicsError {
    /// 动态加载系统图形 DLL 失败。
    DllLoadFailed { dll: &'static str, code: i32 },
    /// 动态解析导出符号失败。
    ProcNotFound {
        dll: &'static str,
        symbol: &'static str,
    },
    /// Win32 / COM HRESULT 调用失败。
    HResult {
        operation: &'static str,
        code: i32,
        detail: String,
    },
    /// 无效入参。
    InvalidArgument(&'static str),
    /// 共享 GPU 上下文正在退场关闭。
    ShuttingDown,
    /// SVG 路径解析错误。
    SvgParseError { offset: usize, message: String },
}

impl GraphicsError {
    pub fn from_win32(operation: &'static str, err: windows::core::Error) -> Self {
        Self::HResult {
            operation,
            code: err.code().0,
            detail: err.message(),
        }
    }

    pub fn from_hresult(operation: &'static str, hr: windows::core::HRESULT) -> Self {
        Self::HResult {
            operation,
            code: hr.0,
            detail: format!("HRESULT(0x{:08X})", hr.0 as u32),
        }
    }
}

impl fmt::Display for GraphicsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DllLoadFailed { dll, code } => {
                write!(f, "failed to load graphics dll {dll} (code=0x{:08X})", *code as u32)
            }
            Self::ProcNotFound { dll, symbol } => {
                write!(f, "missing symbol {symbol} in {dll}")
            }
            Self::HResult {
                operation,
                code,
                detail,
            } => write!(
                f,
                "{operation} failed with 0x{:08X}: {detail}",
                *code as u32
            ),
            Self::InvalidArgument(msg) => write!(f, "invalid argument: {msg}"),
            Self::ShuttingDown => write!(f, "shared gpu context is shutting down"),
            Self::SvgParseError { offset, message } => {
                write!(f, "svg path parse error at byte {offset}: {message}")
            }
        }
    }
}

impl std::error::Error for GraphicsError {}
