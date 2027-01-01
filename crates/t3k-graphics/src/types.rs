//! `t3k-graphics` 基础纯值几何、色彩与 Direct2D / Win32 桥接扩展特性。
//!
//! 几何/色彩纯值结构体（`ColorF`, `PointF`, `SizeF`, `RectF`, `RectI`）统一由无重依赖底座
//! `t3k_system::geom_types` 定义并在此 100% 重导出；本模块通过 `D2dTypeExt` / `Win32RectExt` /
//! `Vector2Ext` 为 Direct2D / Win32 渲染层提供合规零开销互转。

use core::fmt;

pub use t3k_system::geom_types::{ColorF, PointF, RectF, RectI, SizeF};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows_numerics::Vector2;

/// 为无重依赖纯值几何/色彩类型提供零开销 Direct2D / Win32 目标结构转换（孤儿规则合规扩展）。
pub trait D2dTypeExt {
    type Target;
    fn to_d2d(self) -> Self::Target;
}

impl D2dTypeExt for ColorF {
    type Target = D2D1_COLOR_F;

    #[inline]
    fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

impl D2dTypeExt for SizeF {
    type Target = D2D_SIZE_F;

    #[inline]
    fn to_d2d(self) -> D2D_SIZE_F {
        D2D_SIZE_F {
            width: self.width,
            height: self.height,
        }
    }
}

impl D2dTypeExt for RectF {
    type Target = D2D_RECT_F;

    #[inline]
    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

impl D2dTypeExt for PointF {
    type Target = Vector2;

    #[inline]
    fn to_d2d(self) -> Vector2 {
        Vector2 {
            x: self.x,
            y: self.y,
        }
    }
}

impl D2dTypeExt for RectI {
    type Target = RECT;

    #[inline]
    fn to_d2d(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

/// `PointF` -> Direct2D / `windows_numerics::Vector2` 扩展特性。
pub trait Vector2Ext {
    fn to_vector2(self) -> Vector2;
}

impl Vector2Ext for PointF {
    #[inline]
    fn to_vector2(self) -> Vector2 {
        Vector2 {
            x: self.x,
            y: self.y,
        }
    }
}

/// `RectI` -> Win32 `RECT` 扩展特性。
pub trait Win32RectExt {
    fn to_win32_rect(self) -> RECT;
    fn to_win32(self) -> RECT;
}

impl Win32RectExt for RectI {
    #[inline]
    fn to_win32_rect(self) -> RECT {
        RECT {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }

    #[inline]
    fn to_win32(self) -> RECT {
        self.to_win32_rect()
    }
}

#[inline]
pub const fn color_from_d2d(value: D2D1_COLOR_F) -> ColorF {
    ColorF {
        r: value.r,
        g: value.g,
        b: value.b,
        a: value.a,
    }
}

#[inline]
pub const fn point_from_vector2(value: Vector2) -> PointF {
    PointF {
        x: value.x,
        y: value.y,
    }
}

#[inline]
pub const fn size_from_d2d(value: D2D_SIZE_F) -> SizeF {
    SizeF {
        width: value.width,
        height: value.height,
    }
}

#[inline]
pub const fn rect_from_d2d(value: D2D_RECT_F) -> RectF {
    RectF {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
    }
}

#[inline]
pub const fn rect_from_win32(value: RECT) -> RectI {
    RectI {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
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
                write!(
                    f,
                    "failed to load graphics dll {dll} (code=0x{:08X})",
                    *code as u32
                )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d2d_type_ext_and_win32_rect_ext_convert_cleanly() {
        let c = ColorF::from_hex(0x2563EB, 0.75);
        let d2d_c = c.to_d2d();
        assert!((d2d_c.a - 0.75).abs() < 1e-6);
        assert_eq!(color_from_d2d(d2d_c), c);

        let p = PointF::new(12.5, -4.0);
        assert_eq!(p.to_d2d(), Vector2 { x: 12.5, y: -4.0 });
        assert_eq!(p.to_vector2(), Vector2 { x: 12.5, y: -4.0 });

        let s = SizeF::new(320.0, 240.0);
        assert_eq!(size_from_d2d(s.to_d2d()), s);

        let rf = RectF::from_xywh(-10.0, 20.0, 100.0, 50.0);
        assert_eq!(rect_from_d2d(rf.to_d2d()), rf);

        let ri = RectI::from_xywh(-1920, 0, 1920, 1080);
        let win_rc = ri.to_win32_rect();
        assert_eq!(win_rc, ri.to_d2d());
        assert_eq!(win_rc, ri.to_win32());
        assert_eq!(rect_from_win32(win_rc), ri);
    }
}
