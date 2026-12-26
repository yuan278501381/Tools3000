//! 设备无关 24×24 SVG Path 解析器与 `ID2D1PathGeometry` 矢量图标缓存渲染引擎。
//!
//! 职责：
//! 1. 纯 Rust 完整解析标准 SVG Path `d` 指令集（`M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`,
//!    `Q/q`, `T/t`, `A/a`, `Z/z`），兼容 Lucide 紧凑无空格圆弧标志写法（如 `a2 2 0 012 2`）
//!    与隐式重复指令，输出绝对坐标指令流并计算精确包围盒；
//! 2. 内置全仓截图 / 标注 / 贴图 / 录屏 / 浮层核心 24×24 Lucide 风格矢量图标枚举 (`VectorIconId`)；
//! 3. `VectorIconGeometryCache` 按需构建并缓存 `ID2D1PathGeometry`，通过 `Matrix3x2` 缩放平移
//!    实现任意 DPI 下 0 锯齿、0 重建的设备无关矢量图标渲染。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_LINE_JOIN_ROUND, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Brush, ID2D1Factory, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::types::{GraphicsError, PointF, RectF};

/// 标准矢量图标视口基准边长（24×24 设备无关单位）。
pub const ICON_VIEWBOX_SIZE: f32 = 24.0;
/// 黄金光学留白视口比例（与 `CaptureVectorIcons.cpp` 保持 1:1 视觉体量）。
pub const ICON_OPTICAL_VIEWPORT_RATIO: f32 = 0.63;

/// 归一化后的绝对坐标 SVG Path 指令。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SvgPathCommand {
    MoveTo(PointF),
    LineTo(PointF),
    CubicTo {
        ctrl1: PointF,
        ctrl2: PointF,
        to: PointF,
    },
    QuadTo {
        ctrl: PointF,
        to: PointF,
    },
    ArcTo {
        rx: f32,
        ry: f32,
        x_axis_rotation_deg: f32,
        large_arc: bool,
        sweep_clockwise: bool,
        to: PointF,
    },
    Close,
}

/// 解析后的完整 SVG 路径（支持多子路径与精确控制点包围盒）。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSvgPath {
    pub commands: Vec<SvgPathCommand>,
    pub subpath_count: usize,
}

impl ParsedSvgPath {
    /// 计算路径所有锚点与控制点的保守外接包围盒。
    pub fn bounding_box(&self) -> Option<RectF> {
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        let mut include = |p: PointF| {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        };
        let mut any = false;
        for cmd in &self.commands {
            match *cmd {
                SvgPathCommand::MoveTo(p) | SvgPathCommand::LineTo(p) => {
                    include(p);
                    any = true;
                }
                SvgPathCommand::CubicTo { ctrl1, ctrl2, to } => {
                    include(ctrl1);
                    include(ctrl2);
                    include(to);
                    any = true;
                }
                SvgPathCommand::QuadTo { ctrl, to } => {
                    include(ctrl);
                    include(to);
                    any = true;
                }
                SvgPathCommand::ArcTo { to, .. } => {
                    include(to);
                    any = true;
                }
                SvgPathCommand::Close => {}
            }
        }
        any.then_some(RectF::new(min_x, min_y, max_x, max_y))
    }
}

struct SvgCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SvgCursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_commas(&mut self) {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn has_number_ahead(&mut self) -> bool {
        self.skip_ws_and_commas();
        matches!(
            self.peek(),
            Some(b'0'..=b'9' | b'+' | b'-' | b'.')
        )
    }

    fn read_command(&mut self) -> Option<u8> {
        self.skip_ws_and_commas();
        let b = self.peek()?;
        if b.is_ascii_alphabetic() {
            self.pos += 1;
            Some(b)
        } else {
            None
        }
    }

    /// SVG 圆弧 `large-arc-flag` / `sweep-flag` 专用单字符布尔解析（支持无分隔符 `01` 紧邻写法）。
    fn read_flag(&mut self) -> Result<bool, GraphicsError> {
        self.skip_ws_and_commas();
        let start = self.pos;
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.pos += 1;
                Ok(true)
            }
            _ => Err(GraphicsError::SvgParseError {
                offset: start,
                message: "expected arc flag '0' or '1'".to_string(),
            }),
        }
    }

    /// 遵循 SVG 1.1/2.0 词法解析浮点数（正确拆分 `10-5`、`.5.5` 等紧邻无空格记法）。
    fn read_number(&mut self) -> Result<f32, GraphicsError> {
        self.skip_ws_and_commas();
        let start = self.pos;
        if self.pos >= self.bytes.len() {
            return Err(GraphicsError::SvgParseError {
                offset: start,
                message: "unexpected end of path while reading number".to_string(),
            });
        }

        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut saw_digit = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            saw_digit = true;
            self.pos += 1;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                saw_digit = true;
                self.pos += 1;
            }
        }
        if !saw_digit {
            return Err(GraphicsError::SvgParseError {
                offset: start,
                message: "expected numeric coordinate".to_string(),
            });
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            let exp_save = self.pos;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let mut exp_digits = false;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                exp_digits = true;
                self.pos += 1;
            }
            if !exp_digits {
                self.pos = exp_save;
            }
        }

        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| {
            GraphicsError::SvgParseError {
                offset: start,
                message: "invalid utf-8 in svg number".to_string(),
            }
        })?;
        let val: f32 = s.parse().map_err(|_| GraphicsError::SvgParseError {
            offset: start,
            message: format!("invalid float literal '{s}'"),
        })?;
        if !val.is_finite() {
            return Err(GraphicsError::SvgParseError {
                offset: start,
                message: "non-finite svg coordinate".to_string(),
            });
        }
        Ok(val)
    }
}

/// 解析标准 SVG Path `d` 字符串为归一化绝对坐标 `ParsedSvgPath`。
pub fn parse_svg_path(d: &str) -> Result<ParsedSvgPath, GraphicsError> {
    let mut cur = SvgCursor::new(d);
    let mut commands = Vec::with_capacity(16);
    let mut subpath_count = 0usize;

    let mut current = PointF::new(0.0, 0.0);
    let mut subpath_start = PointF::new(0.0, 0.0);
    let mut last_cubic_ctrl: Option<PointF> = None;
    let mut last_quad_ctrl: Option<PointF> = None;
    let mut active_cmd: Option<u8> = None;

    loop {
        cur.skip_ws_and_commas();
        if cur.pos >= cur.bytes.len() {
            break;
        }
        let cmd = if let Some(c) = cur.read_command() {
            c
        } else if let Some(prev) = active_cmd {
            match prev {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            }
        } else {
            return Err(GraphicsError::SvgParseError {
                offset: cur.pos,
                message: "svg path must begin with a command letter".to_string(),
            });
        };
        active_cmd = Some(cmd);

        match cmd {
            b'M' | b'm' => {
                let rel = cmd == b'm';
                let x = cur.read_number()?;
                let y = cur.read_number()?;
                let pt = if rel && subpath_count > 0 {
                    PointF::new(current.x + x, current.y + y)
                } else {
                    PointF::new(x, y)
                };
                commands.push(SvgPathCommand::MoveTo(pt));
                current = pt;
                subpath_start = pt;
                subpath_count += 1;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                while cur.has_number_ahead() {
                    let lx = cur.read_number()?;
                    let ly = cur.read_number()?;
                    let to = if rel {
                        PointF::new(current.x + lx, current.y + ly)
                    } else {
                        PointF::new(lx, ly)
                    };
                    commands.push(SvgPathCommand::LineTo(to));
                    current = to;
                }
            }
            b'L' | b'l' => {
                let rel = cmd == b'l';
                let x = cur.read_number()?;
                let y = cur.read_number()?;
                let to = if rel {
                    PointF::new(current.x + x, current.y + y)
                } else {
                    PointF::new(x, y)
                };
                commands.push(SvgPathCommand::LineTo(to));
                current = to;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'H' | b'h' => {
                let rel = cmd == b'h';
                let x = cur.read_number()?;
                let to = PointF::new(if rel { current.x + x } else { x }, current.y);
                commands.push(SvgPathCommand::LineTo(to));
                current = to;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'V' | b'v' => {
                let rel = cmd == b'v';
                let y = cur.read_number()?;
                let to = PointF::new(current.x, if rel { current.y + y } else { y });
                commands.push(SvgPathCommand::LineTo(to));
                current = to;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'C' | b'c' => {
                let rel = cmd == b'c';
                let (x1, y1, x2, y2, x, y) = (
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                );
                let base = if rel { current } else { PointF::new(0.0, 0.0) };
                let ctrl1 = PointF::new(base.x + x1, base.y + y1);
                let ctrl2 = PointF::new(base.x + x2, base.y + y2);
                let to = PointF::new(base.x + x, base.y + y);
                commands.push(SvgPathCommand::CubicTo { ctrl1, ctrl2, to });
                current = to;
                last_cubic_ctrl = Some(ctrl2);
                last_quad_ctrl = None;
            }
            b'S' | b's' => {
                let rel = cmd == b's';
                let (x2, y2, x, y) = (
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                );
                let ctrl1 = match last_cubic_ctrl {
                    Some(prev) => PointF::new(2.0 * current.x - prev.x, 2.0 * current.y - prev.y),
                    None => current,
                };
                let base = if rel { current } else { PointF::new(0.0, 0.0) };
                let ctrl2 = PointF::new(base.x + x2, base.y + y2);
                let to = PointF::new(base.x + x, base.y + y);
                commands.push(SvgPathCommand::CubicTo { ctrl1, ctrl2, to });
                current = to;
                last_cubic_ctrl = Some(ctrl2);
                last_quad_ctrl = None;
            }
            b'Q' | b'q' => {
                let rel = cmd == b'q';
                let (x1, y1, x, y) = (
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                    cur.read_number()?,
                );
                let base = if rel { current } else { PointF::new(0.0, 0.0) };
                let ctrl = PointF::new(base.x + x1, base.y + y1);
                let to = PointF::new(base.x + x, base.y + y);
                commands.push(SvgPathCommand::QuadTo { ctrl, to });
                current = to;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            b'T' | b't' => {
                let rel = cmd == b't';
                let (x, y) = (cur.read_number()?, cur.read_number()?);
                let ctrl = match last_quad_ctrl {
                    Some(prev) => PointF::new(2.0 * current.x - prev.x, 2.0 * current.y - prev.y),
                    None => current,
                };
                let base = if rel { current } else { PointF::new(0.0, 0.0) };
                let to = PointF::new(base.x + x, base.y + y);
                commands.push(SvgPathCommand::QuadTo { ctrl, to });
                current = to;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            b'A' | b'a' => {
                let rel = cmd == b'a';
                let rx = cur.read_number()?.abs();
                let ry = cur.read_number()?.abs();
                let rot = cur.read_number()?;
                let large_arc = cur.read_flag()?;
                let sweep = cur.read_flag()?;
                let x = cur.read_number()?;
                let y = cur.read_number()?;
                let to = if rel {
                    PointF::new(current.x + x, current.y + y)
                } else {
                    PointF::new(x, y)
                };
                if rx < 1e-5 || ry < 1e-5 {
                    commands.push(SvgPathCommand::LineTo(to));
                } else {
                    commands.push(SvgPathCommand::ArcTo {
                        rx,
                        ry,
                        x_axis_rotation_deg: rot,
                        large_arc,
                        sweep_clockwise: sweep,
                        to,
                    });
                }
                current = to;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'Z' | b'z' => {
                commands.push(SvgPathCommand::Close);
                current = subpath_start;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                active_cmd = None;
            }
            unknown => {
                return Err(GraphicsError::SvgParseError {
                    offset: cur.pos.saturating_sub(1),
                    message: format!("unsupported svg path command '{}'", unknown as char),
                });
            }
        }
    }

    if commands.is_empty() {
        return Err(GraphicsError::SvgParseError {
            offset: 0,
            message: "empty svg path".to_string(),
        });
    }

    Ok(ParsedSvgPath {
        commands,
        subpath_count,
    })
}

/// 图标绘制模式（线框 / 实心填充 / 双层）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconPaintMode {
    Stroke,
    Fill,
}

/// 全仓截图 / 贴图 / 录屏 / 浮层核心 24×24 矢量图标枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VectorIconId {
    ToolRectangle,
    ToolEllipse,
    ToolLine,
    ToolArrow,
    ToolArrowDouble,
    ToolPen,
    ToolHighlight,
    ToolText,
    ToolNumber,
    ToolMagnifier,
    ToolMosaic,
    ToolBlur,
    ToolEraser,
    ToolSpotlight,
    ToolBeautyShell,
    ToolWatermark,
    ActionUndo,
    ActionRedo,
    ActionClear,
    ActionExtractText,
    ActionTranslate,
    ActionPin,
    ActionScrollCapture,
    ActionRecordVideo,
    ActionRecordPause,
    ActionRecordStop,
    ActionMic,
    ActionMicMuted,
    ActionSpeaker,
    ActionSpeakerMuted,
    ActionCopy,
    ActionSave,
    ActionCheck,
    ActionClose,
    ActionSettings,
    ActionRotateCw,
    ActionRotateCcw,
    ActionFlipHorizontal,
    ActionFlipVertical,
    PropPipette,
    PropPalette,
    PropQrCode,
    UiChevronRight,
}

impl VectorIconId {
    /// 全部内置核心图标列表（供完整性与零解析错误单测遍历）。
    pub const ALL: &'static [Self] = &[
        Self::ToolRectangle,
        Self::ToolEllipse,
        Self::ToolLine,
        Self::ToolArrow,
        Self::ToolArrowDouble,
        Self::ToolPen,
        Self::ToolHighlight,
        Self::ToolText,
        Self::ToolNumber,
        Self::ToolMagnifier,
        Self::ToolMosaic,
        Self::ToolBlur,
        Self::ToolEraser,
        Self::ToolSpotlight,
        Self::ToolBeautyShell,
        Self::ToolWatermark,
        Self::ActionUndo,
        Self::ActionRedo,
        Self::ActionClear,
        Self::ActionExtractText,
        Self::ActionTranslate,
        Self::ActionPin,
        Self::ActionScrollCapture,
        Self::ActionRecordVideo,
        Self::ActionRecordPause,
        Self::ActionRecordStop,
        Self::ActionMic,
        Self::ActionMicMuted,
        Self::ActionSpeaker,
        Self::ActionSpeakerMuted,
        Self::ActionCopy,
        Self::ActionSave,
        Self::ActionCheck,
        Self::ActionClose,
        Self::ActionSettings,
        Self::ActionRotateCw,
        Self::ActionRotateCcw,
        Self::ActionFlipHorizontal,
        Self::ActionFlipVertical,
        Self::PropPipette,
        Self::PropPalette,
        Self::PropQrCode,
        Self::UiChevronRight,
    ];

    /// 返回标准 24×24 视口 SVG Path `d` 矢量定义与绘制模式。
    pub const fn svg_spec(self) -> (&'static str, IconPaintMode) {
        match self {
            Self::ToolRectangle => ("M5 4h14a2 2 0 012 2v12a2 2 0 01-2 2H5a2 2 0 01-2-2V6a2 2 0 012-2z", IconPaintMode::Stroke),
            Self::ToolEllipse => ("M12 4a8 8 0 100 16 8 8 0 100-16z", IconPaintMode::Stroke),
            Self::ToolLine => ("M5 19L19 5", IconPaintMode::Stroke),
            Self::ToolArrow => ("M5 19L18 6M9 6h9v9", IconPaintMode::Stroke),
            Self::ToolArrowDouble => ("M4 12h16M9 7l-5 5 5 5M15 7l5 5-5 5", IconPaintMode::Stroke),
            Self::ToolPen => ("M17 3a2.83 2.83 0 114 4L7.5 20.5 2 22l1.5-5.5L17 3z", IconPaintMode::Stroke),
            Self::ToolHighlight => ("M9 11l-6 6v3h9l3-3M22 12l-4.6 4.6a2 2 0 01-2.8 0l-5.2-5.2a2 2 0 010-2.8L14 4", IconPaintMode::Stroke),
            Self::ToolText => ("M4 7V4h16v3M9 20h6M12 4v16", IconPaintMode::Stroke),
            Self::ToolNumber => ("M12 3a9 9 0 100 18 9 9 0 100-18zM10.5 9.5L12 8v8", IconPaintMode::Stroke),
            Self::ToolMagnifier => ("M11 4a7 7 0 100 14 7 7 0 100-14zM20 20l-4.2-4.2", IconPaintMode::Stroke),
            Self::ToolMosaic => ("M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z", IconPaintMode::Stroke),
            Self::ToolBlur => ("M12 2.7l5.6 5.6a8 8 0 11-11.2 0L12 2.7z", IconPaintMode::Stroke),
            Self::ToolEraser => ("M7 21h10M5.5 14.5l7.5-7.5a2.1 2.1 0 013 0l3.5 3.5a2.1 2.1 0 010 3L13 20H8l-2.5-2.5a2.1 2.1 0 010-3z", IconPaintMode::Stroke),
            Self::ToolSpotlight => ("M12 5a7 7 0 100 14 7 7 0 100-14zM12 2v1M12 21v1M2 12h1M21 12h1", IconPaintMode::Stroke),
            Self::ToolBeautyShell => ("M5 4h14a2 2 0 012 2v12a2 2 0 01-2 2H5a2 2 0 01-2-2V6a2 2 0 012-2zM7 8h10v8H7z", IconPaintMode::Stroke),
            Self::ToolWatermark => ("M4 20l4-4M10 14l4-4M16 8l4-4M4 12l8-8M12 20l8-8", IconPaintMode::Stroke),
            Self::ActionUndo => ("M9 14L4 9l5-5M4 9h10.5a5.5 5.5 0 010 11H11", IconPaintMode::Stroke),
            Self::ActionRedo => ("M15 14l5-5-5-5M20 9H9.5a5.5 5.5 0 000 11H13", IconPaintMode::Stroke),
            Self::ActionClear => ("M3 6h18M8 6V4h8v2M19 6l-1 14a2 2 0 01-2 2H8a2 2 0 01-2-2L5 6M10 11v6M14 11v6", IconPaintMode::Stroke),
            Self::ActionExtractText => ("M4 7V5a1 1 0 011-1h2M17 4h2a1 1 0 011 1v2M20 17v2a1 1 0 01-1 1h-2M7 20H5a1 1 0 01-1-1v-2M8 9h8M8 12h8M8 15h5", IconPaintMode::Stroke),
            Self::ActionTranslate => ("M5 8l6 6M4 14l6-6 2-3M2 5h12M7 2h1M22 22l-5-10-5 10M14 18h6", IconPaintMode::Stroke),
            Self::ActionPin => ("M12 17v5M9 10.8a2 2 0 01-1.1 1.8l-1.9.9V16h12v-2.5l-1.9-.9A2 2 0 0115 10.8V6h1V4H8v2h1v4.8z", IconPaintMode::Stroke),
            Self::ActionScrollCapture => ("M12 3v18M8 7l4-4 4 4M8 17l4 4 4-4", IconPaintMode::Stroke),
            Self::ActionRecordVideo => ("M15 8l5-3v14l-5-3M4 6h9a2 2 0 012 2v8a2 2 0 01-2 2H4a2 2 0 01-2-2V8a2 2 0 012-2z", IconPaintMode::Stroke),
            Self::ActionRecordPause => ("M7 5h3v14H7zM14 5h3v14h-3z", IconPaintMode::Fill),
            Self::ActionRecordStop => ("M6 6h12v12H6z", IconPaintMode::Fill),
            Self::ActionMic => ("M12 2a3 3 0 00-3 3v7a3 3 0 006 0V5a3 3 0 00-3-3zM19 10v2a7 7 0 01-14 0v-2M12 19v3M8 22h8", IconPaintMode::Stroke),
            Self::ActionMicMuted => ("M2 2l20 20M9 5a3 3 0 016 0v5M15 15a3 3 0 01-6-3v-1M19 10v2a7 7 0 01-1.2 3.9M5 10v2a7 7 0 0010.7 5.9M12 19v3", IconPaintMode::Stroke),
            Self::ActionSpeaker => ("M11 5L6 9H2v6h4l5 4V5zM15.5 8.5a5 5 0 010 7M19 5a9 9 0 010 14", IconPaintMode::Stroke),
            Self::ActionSpeakerMuted => ("M11 5L6 9H2v6h4l5 4V5zM22 9l-6 6M16 9l6 6", IconPaintMode::Stroke),
            Self::ActionCopy => ("M9 9h11a2 2 0 012 2v9a2 2 0 01-2 2H9a2 2 0 01-2-2v-9a2 2 0 012-2zM5 15H4a2 2 0 01-2-2V4a2 2 0 012-2h9a2 2 0 012 2v1", IconPaintMode::Stroke),
            Self::ActionSave => ("M19 21H5a2 2 0 01-2-2V5a2 2 0 012-2h11l5 5v11a2 2 0 01-2 2zM17 21v-8H7v8M7 3v5h8", IconPaintMode::Stroke),
            Self::ActionCheck => ("M4 12.5l5.5 5.5L20 6.5", IconPaintMode::Stroke),
            Self::ActionClose => ("M18 6L6 18M6 6l12 12", IconPaintMode::Stroke),
            Self::ActionSettings => ("M12 9a3 3 0 100 6 3 3 0 100-6zM19.4 15a1.7 1.7 0 00.3 1.8l.1.1a2 2 0 01-2.8 2.8l-.1-.1a1.7 1.7 0 00-1.8-.3 1.7 1.7 0 00-1 1.5V21a2 2 0 01-4 0v-.1a1.7 1.7 0 00-1-1.5 1.7 1.7 0 00-1.8.3l-.1.1a2 2 0 01-2.8-2.8l.1-.1a1.7 1.7 0 00.3-1.8 1.7 1.7 0 00-1.5-1H3a2 2 0 010-4h.1a1.7 1.7 0 001.5-1 1.7 1.7 0 00-.3-1.8l-.1-.1a2 2 0 012.8-2.8l.1.1a1.7 1.7 0 001.8.3h.1a1.7 1.7 0 001-1.5V3a2 2 0 014 0v.1a1.7 1.7 0 001 1.5 1.7 1.7 0 001.8-.3l.1-.1a2 2 0 012.8 2.8l-.1.1a1.7 1.7 0 00-.3 1.8v.1a1.7 1.7 0 001.5 1H21a2 2 0 010 4h-.1a1.7 1.7 0 00-1.5 1z", IconPaintMode::Stroke),
            Self::ActionRotateCw => ("M21 12a9 9 0 11-2.64-6.36L21 8M21 3v5h-5", IconPaintMode::Stroke),
            Self::ActionRotateCcw => ("M3 12a9 9 0 102.64-6.36L3 8M3 3v5h5", IconPaintMode::Stroke),
            Self::ActionFlipHorizontal => ("M12 3v18M8 7l-5 5 5 5V7zM16 7l5 5-5 5V7z", IconPaintMode::Stroke),
            Self::ActionFlipVertical => ("M3 12h18M7 8l5-5 5 5H7zM7 16l5 5 5-5H7z", IconPaintMode::Stroke),
            Self::PropPipette => ("M2 22l1-1h3l9-9M3 21v-3l9-9M15 6l3.4-3.4a2.1 2.1 0 113 3L18 9l.4.4a2.1 2.1 0 11-3 3l-3.8-3.8a2.1 2.1 0 113-3L15 6z", IconPaintMode::Stroke),
            Self::PropPalette => ("M12 2a10 10 0 000 20c1.4 0 2.5-1 2.5-2.3 0-.6-.2-1.1-.6-1.6-.4-.4-.6-.9-.6-1.5 0-1.3 1-2.3 2.3-2.3H18a4 4 0 004-4c0-4.6-4.5-8.3-10-8.3z", IconPaintMode::Stroke),
            Self::PropQrCode => ("M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h3v3h-3zM18 18h3v3h-3z", IconPaintMode::Stroke),
            Self::UiChevronRight => ("M9 6l6 6-6 6", IconPaintMode::Stroke),
        }
    }
}

/// 将解析好的 `ParsedSvgPath` 编译为设备无关 24×24 `ID2D1PathGeometry`。
pub fn build_d2d_path_geometry(
    factory: &ID2D1Factory,
    parsed: &ParsedSvgPath,
    filled: bool,
) -> Result<ID2D1PathGeometry, GraphicsError> {
    // SAFETY: ID2D1Factory::CreatePathGeometry 与 ID2D1GeometrySink 按 BeginFigure/EndFigure/Close 严格配对。
    unsafe {
        let geo = factory
            .CreatePathGeometry()
            .map_err(|e| GraphicsError::from_win32("ID2D1Factory::CreatePathGeometry", e))?;
        let sink = geo
            .Open()
            .map_err(|e| GraphicsError::from_win32("ID2D1PathGeometry::Open", e))?;

        let figure_begin = if filled {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        let mut figure_open = false;

        for cmd in &parsed.commands {
            match *cmd {
                SvgPathCommand::MoveTo(pt) => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(pt.to_vector2(), figure_begin);
                    figure_open = true;
                }
                SvgPathCommand::LineTo(pt) => {
                    if !figure_open {
                        sink.BeginFigure(pt.to_vector2(), figure_begin);
                        figure_open = true;
                    } else {
                        sink.AddLine(pt.to_vector2());
                    }
                }
                SvgPathCommand::CubicTo { ctrl1, ctrl2, to } => {
                    if !figure_open {
                        sink.BeginFigure(ctrl1.to_vector2(), figure_begin);
                        figure_open = true;
                    }
                    let seg = D2D1_BEZIER_SEGMENT {
                        point1: ctrl1.to_vector2(),
                        point2: ctrl2.to_vector2(),
                        point3: to.to_vector2(),
                    };
                    sink.AddBezier(&seg);
                }
                SvgPathCommand::QuadTo { ctrl, to } => {
                    if !figure_open {
                        sink.BeginFigure(ctrl.to_vector2(), figure_begin);
                        figure_open = true;
                    }
                    let seg = D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: ctrl.to_vector2(),
                        point2: to.to_vector2(),
                    };
                    sink.AddQuadraticBezier(&seg);
                }
                SvgPathCommand::ArcTo {
                    rx,
                    ry,
                    x_axis_rotation_deg,
                    large_arc,
                    sweep_clockwise,
                    to,
                } => {
                    if !figure_open {
                        sink.BeginFigure(to.to_vector2(), figure_begin);
                        figure_open = true;
                    } else {
                        let seg = D2D1_ARC_SEGMENT {
                            point: to.to_vector2(),
                            size: D2D_SIZE_F {
                                width: rx,
                                height: ry,
                            },
                            rotationAngle: x_axis_rotation_deg,
                            sweepDirection: if sweep_clockwise {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large_arc {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        };
                        sink.AddArc(&seg);
                    }
                }
                SvgPathCommand::Close => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        figure_open = false;
                    }
                }
            }
        }
        if figure_open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()
            .map_err(|e| GraphicsError::from_win32("ID2D1GeometrySink::Close", e))?;
        Ok(geo)
    }
}

/// 绑定到 `ID2D1Factory` 的设备无关矢量图标 `ID2D1PathGeometry` 缓存引擎。
#[derive(Default)]
pub struct VectorIconGeometryCache {
    factory_addr: usize,
    builtin: HashMap<VectorIconId, ID2D1PathGeometry>,
    custom: HashMap<String, ID2D1PathGeometry>,
    round_stroke: Option<ID2D1StrokeStyle>,
}

impl VectorIconGeometryCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.builtin.clear();
        self.custom.clear();
        self.round_stroke = None;
        self.factory_addr = 0;
    }

    #[inline]
    pub fn cached_builtin_count(&self) -> usize {
        self.builtin.len()
    }

    #[inline]
    pub fn cached_custom_count(&self) -> usize {
        self.custom.len()
    }

    fn sync_factory(&mut self, factory: &ID2D1Factory) {
        let addr = factory.as_raw() as usize;
        if self.factory_addr != addr {
            self.clear();
            self.factory_addr = addr;
        }
    }

    fn ensure_round_stroke(&mut self, factory: &ID2D1Factory) -> Option<ID2D1StrokeStyle> {
        self.sync_factory(factory);
        if let Some(st) = &self.round_stroke {
            return Some(st.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let st = unsafe { factory.CreateStrokeStyle(&props, None) }.ok()?;
        self.round_stroke = Some(st.clone());
        Some(st)
    }

    /// 按需构建并 O(1) 缓存内置 24×24 图标的 `ID2D1PathGeometry`。
    pub fn get_or_create_builtin(
        &mut self,
        factory: &ID2D1Factory,
        icon: VectorIconId,
    ) -> Result<ID2D1PathGeometry, GraphicsError> {
        self.sync_factory(factory);
        if let Some(geo) = self.builtin.get(&icon) {
            return Ok(geo.clone());
        }
        let (path_d, mode) = icon.svg_spec();
        let parsed = parse_svg_path(path_d)?;
        let geo = build_d2d_path_geometry(factory, &parsed, matches!(mode, IconPaintMode::Fill))?;
        self.builtin.insert(icon, geo.clone());
        Ok(geo)
    }

    /// 按需解析并缓存自定义 24×24 SVG Path 字符串的 `ID2D1PathGeometry`。
    pub fn get_or_create_custom(
        &mut self,
        factory: &ID2D1Factory,
        path_d: &str,
        filled: bool,
    ) -> Result<ID2D1PathGeometry, GraphicsError> {
        self.sync_factory(factory);
        if let Some(geo) = self.custom.get(path_d) {
            return Ok(geo.clone());
        }
        let parsed = parse_svg_path(path_d)?;
        let geo = build_d2d_path_geometry(factory, &parsed, filled)?;
        self.custom.insert(path_d.to_string(), geo.clone());
        Ok(geo)
    }

    /// 将设备无关 24×24 矢量图标居中渲染至 `target_rect`（自动保存与恢复 `rt` 变换矩阵）。
    pub fn render_icon(
        &mut self,
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        icon: VectorIconId,
        target_rect: RectF,
        brush: &ID2D1Brush,
        stroke_width_24_override: Option<f32>,
    ) -> Result<(), GraphicsError> {
        if !target_rect.is_valid() {
            return Ok(());
        }
        let geo = self.get_or_create_builtin(factory, icon)?;
        let (_, mode) = icon.svg_spec();
        let round_stroke = self.ensure_round_stroke(factory);

        let scale = (target_rect.width().min(target_rect.height()) / ICON_VIEWBOX_SIZE)
            * ICON_OPTICAL_VIEWPORT_RATIO;
        let center = target_rect.center();
        let icon_xf = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: center.x - 12.0 * scale,
            m32: center.y - 12.0 * scale,
        };

        // SAFETY: 保存并恢复 RenderTarget 变换矩阵，绘制缓存的只读 PathGeometry。
        unsafe {
            let mut prev_xf = Matrix3x2::identity();
            rt.GetTransform(&mut prev_xf);
            let combined = mul_matrix3x2(icon_xf, prev_xf);
            rt.SetTransform(&combined);
            match mode {
                IconPaintMode::Fill => {
                    rt.FillGeometry(&geo, brush, None);
                }
                IconPaintMode::Stroke => {
                    let sw = stroke_width_24_override.unwrap_or(2.0).max(0.5);
                    rt.DrawGeometry(&geo, brush, sw, round_stroke.as_ref());
                }
            }
            rt.SetTransform(&prev_xf);
        }
        Ok(())
    }
}

#[inline]
fn mul_matrix3x2(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

#[cfg(test)]
mod tests {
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

        for &icon in VectorIconId::ALL {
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
}
