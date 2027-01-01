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
    D2D_RECT_F, D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Brush, ID2D1Factory, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::types::{ColorF, D2dTypeExt, GraphicsError, PointF, RectF, Vector2Ext};

#[path = "vector_icons_custom.rs"]
mod custom_icons;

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
    ToolArrowStandard,
    ToolArrowThin,
    ToolArrowWing,
    ToolArrowDouble,
    ToolArrowSweepFade,
    ToolArrowCubicRibbon,
    ToolArrowHollowTapered,
    ToolArrowSolidTapered,
    ToolPen,
    ToolHighlight,
    ToolText,
    ToolNumber,
    ToolMagnifier,
    ToolMosaic,
    ToolBlur,
    ToolInpaint,
    ToolEraser,
    ToolSpotlight,
    ToolBeautyShell,
    ToolWatermark,
    ToolLaser,
    ActionUndo,
    ActionRedo,
    ActionClear,
    ActionExtractText,
    ActionTranslate,
    ActionPin,
    ActionPinGroup,
    ActionScrollCapture,
    ActionRecordVideo,
    ActionRecordStart,
    ActionRecordPause,
    ActionRecordStop,
    ActionMic,
    ActionMicMuted,
    ActionSpeaker,
    ActionSpeakerMuted,
    ActionCopy,
    ActionSave,
    ActionQuickSave,
    ActionCheck,
    ActionClose,
    ActionSettings,
    ActionCustomizeToolbar,
    ActionInvert,
    ActionGrayscale,
    ActionResetScale,
    ActionFold,
    ActionRotateCw,
    ActionRotateCcw,
    ActionFlipHorizontal,
    ActionFlipVertical,
    ActionResetNumber,
    ActionResetSelection,
    ActionSnapshot,
    ActionOpenFolder,
    ActionInvertSelection,
    ActionClickThrough,
    ActionArrangeGrid,
    ActionOpenLink,
    ActionLock,
    ActionNote,
    ActionAnnotator,
    ActionKeycast,
    ActionShortcutHint,
    ActionGripDots,
    ActionCollapse,
    ActionExpand,
    ActionSendToBack,
    ActionWhiteboard,
    ActionBlackboard,
    ActionSwap,
    ActionRefresh,
    ActionStar,
    ActionStarFilled,
    ActionSearch,
    ActionFolder,
    ActionSkip,
    ActionArrowUp,
    ActionArrowDown,
    ActionArrowLeft,
    ActionArrowRight,
    ActionAlertTriangle,
    ActionShield,
    ActionExternalLink,
    PropSolidLine,
    PropDashedLine,
    PropDottedLine,
    PropDashDotLine,
    PropWavyLine,
    TextMarkupHighlight,
    TextMarkupWavy,
    TextMarkupUnderline,
    TextReplaceEdit,
    PropStrokeWidth,
    PropEffectBrush,
    PropCornerRadius,
    PropPadding,
    PropFillOutline,
    PropFillSolid,
    PropSpotlightBorder,
    PropPipette,
    PropPalette,
    PropRainbowWheel,
    PropQrCode,
    PropAspectRatio,
    PropNumberSquare,
    PropMagnifierSquare,
    PropMagnifierBadge,
    PropMagnifierCallout,
    PropTextOutline,
    PropTextColorA,
    PropBorderFrame,
    PropNoColor,
    PropFontSize,
    PropTextBackground,
    PropTextBoxBorder,
    PropTextStyleMenu,
    PropCurvedText,
    PropCurvePathLine,
    PropDropShadow,
    PropPolyline,
    PropSmoothCurve,
    UiChevronRight,
    ActionStudioClapper,
}

impl VectorIconId {
    /// 全部内置核心图标列表（供完整性与零解析错误单测遍历）。
    pub const ALL: &'static [Self] = &[
        Self::ToolRectangle,
        Self::ToolEllipse,
        Self::ToolLine,
        Self::ToolArrow,
        Self::ToolArrowStandard,
        Self::ToolArrowThin,
        Self::ToolArrowWing,
        Self::ToolArrowDouble,
        Self::ToolArrowSweepFade,
        Self::ToolArrowCubicRibbon,
        Self::ToolArrowHollowTapered,
        Self::ToolArrowSolidTapered,
        Self::ToolPen,
        Self::ToolHighlight,
        Self::ToolText,
        Self::ToolNumber,
        Self::ToolMagnifier,
        Self::ToolMosaic,
        Self::ToolBlur,
        Self::ToolInpaint,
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
        Self::ActionPinGroup,
        Self::ActionScrollCapture,
        Self::ActionRecordVideo,
        Self::ActionRecordStart,
        Self::ActionRecordPause,
        Self::ActionRecordStop,
        Self::ActionMic,
        Self::ActionMicMuted,
        Self::ActionSpeaker,
        Self::ActionSpeakerMuted,
        Self::ActionCopy,
        Self::ActionSave,
        Self::ActionQuickSave,
        Self::ActionCheck,
        Self::ActionClose,
        Self::ActionSettings,
        Self::ActionCustomizeToolbar,
        Self::ActionInvert,
        Self::ActionGrayscale,
        Self::ActionResetScale,
        Self::ActionFold,
        Self::ActionRotateCw,
        Self::ActionRotateCcw,
        Self::ActionFlipHorizontal,
        Self::ActionFlipVertical,
        Self::ActionResetNumber,
        Self::ActionResetSelection,
        Self::ActionSnapshot,
        Self::ActionOpenFolder,
        Self::ActionInvertSelection,
        Self::ActionClickThrough,
        Self::ActionArrangeGrid,
        Self::ActionOpenLink,
        Self::ActionLock,
        Self::ActionNote,
        Self::ActionAnnotator,
        Self::ActionKeycast,
        Self::ActionShortcutHint,
        Self::ActionGripDots,
        Self::ActionCollapse,
        Self::ActionExpand,
        Self::ActionSendToBack,
        Self::PropSolidLine,
        Self::PropDashedLine,
        Self::PropDottedLine,
        Self::PropDashDotLine,
        Self::PropWavyLine,
        Self::TextMarkupHighlight,
        Self::TextMarkupWavy,
        Self::TextMarkupUnderline,
        Self::TextReplaceEdit,
        Self::PropStrokeWidth,
        Self::PropEffectBrush,
        Self::PropCornerRadius,
        Self::PropPadding,
        Self::PropFillOutline,
        Self::PropFillSolid,
        Self::PropSpotlightBorder,
        Self::PropPipette,
        Self::PropPalette,
        Self::PropRainbowWheel,
        Self::PropQrCode,
        Self::PropAspectRatio,
        Self::PropNumberSquare,
        Self::PropMagnifierSquare,
        Self::PropMagnifierBadge,
        Self::PropMagnifierCallout,
        Self::PropTextOutline,
        Self::PropTextColorA,
        Self::PropBorderFrame,
        Self::PropNoColor,
        Self::PropFontSize,
        Self::PropTextBackground,
        Self::PropTextBoxBorder,
        Self::PropTextStyleMenu,
        Self::PropCurvedText,
        Self::PropCurvePathLine,
        Self::PropDropShadow,
        Self::PropPolyline,
        Self::PropSmoothCurve,
        Self::UiChevronRight,
        Self::ToolLaser,
        Self::ActionWhiteboard,
        Self::ActionBlackboard,
        Self::ActionSwap,
        Self::ActionRefresh,
        Self::ActionStar,
        Self::ActionStarFilled,
        Self::ActionSearch,
        Self::ActionFolder,
        Self::ActionSkip,
        Self::ActionArrowUp,
        Self::ActionArrowDown,
        Self::ActionArrowLeft,
        Self::ActionArrowRight,
        Self::ActionAlertTriangle,
        Self::ActionShield,
        Self::ActionExternalLink,
        Self::ActionStudioClapper,
    ];

    /// 返回标准 24×24 视口 SVG Path `d` 矢量定义与绘制模式。
    pub const fn svg_spec(self) -> (&'static str, IconPaintMode) {
        match self {
            Self::ToolRectangle => ("M4.2 4.2h15.6a2.6 2.6 0 012.6 2.6v10.4a2.6 2.6 0 01-2.6 2.6H4.2a2.6 2.6 0 01-2.6-2.6V6.8a2.6 2.6 0 012.6-2.6z", IconPaintMode::Stroke),
            Self::ToolEllipse => ("M12 3.6a8.4 8.4 0 100 16.8 8.4 8.4 0 100-16.8z", IconPaintMode::Stroke),
            Self::ToolLine => ("M6.2 17.8L17.8 6.2M3.4 18.8a1.8 1.8 0 103.6 0 1.8 1.8 0 10-3.6 0zM17.0 5.2a1.8 1.8 0 103.6 0 1.8 1.8 0 10-3.6 0z", IconPaintMode::Stroke),
            Self::ToolArrow => ("M5.5 18.5L17.8 6.2M9.2 5.8H18.2V14.8", IconPaintMode::Stroke),
            Self::ToolArrowStandard => ("M3.2 12H13.2M21 12L12.6 6.4V17.6Z", IconPaintMode::Stroke),
            Self::ToolArrowThin => ("M3.2 12H19.8M13.2 6L20.2 12L13.2 18", IconPaintMode::Stroke),
            Self::ToolArrowWing => ("M3.2 12H15.2M21 12L12.2 6L15.4 12L12.2 18Z", IconPaintMode::Stroke),
            Self::ToolArrowDouble => ("M4 12h16M9 7l-5 5 5 5M15 7l5 5-5 5", IconPaintMode::Stroke),
            Self::ToolArrowSweepFade => ("M4 19.6L8.4 19.8L10.6 12.6L14.8 8.2L15.6 10.6L20.6 5.2L13.6 5L14.6 7L10 9.6L7.6 12.2Z", IconPaintMode::Fill),
            Self::ToolArrowCubicRibbon => ("M5.2 19.4L7.6 15.2L12.2 12.2L13.2 8.6L10.8 7.6L16.6 3.6L18 10.2L15.6 9L15.2 13.6L10.8 17.2L9.6 20.6L7.8 18.4Z", IconPaintMode::Fill),
            Self::ToolArrowHollowTapered => ("M2.6 12L14.2 9.6L12.2 5.4L21.4 12L12.2 18.6L14.2 14.4Z", IconPaintMode::Stroke),
            Self::ToolArrowSolidTapered => ("M2.6 12L14.2 9.6L12.2 5.4L21.4 12L12.2 18.6L14.2 14.4Z", IconPaintMode::Fill),
            Self::ToolPen => ("M16.2 3.2L19.8 6.8L8.6 18L4 19.2L5.2 14.6ZM13.6 5.8L17.2 9.4M11.6 19.6C14.2 17.8 17.2 21.2 20.2 19.2", IconPaintMode::Stroke),
            Self::ToolHighlight => ("M14.8 3.2L19.8 8.2L12.6 15.4L7.6 10.4ZM7.6 10.4L5.2 14.8L8.2 16.8L12.6 15.4M4 20.2H20", IconPaintMode::Stroke),
            Self::ToolText => ("M4.8 7.2V4.6H19.2V7.2M12 4.6V19.4M8.8 19.4H15.2", IconPaintMode::Stroke),
            Self::ToolNumber => ("M12 3.6a8.4 8.4 0 100 16.8 8.4 8.4 0 100-16.8zM10 9.4L12.2 7.6V16.2M9.8 16.2H14.6", IconPaintMode::Stroke),
            Self::ToolMagnifier => ("M10.5 3.8a6.7 6.7 0 100 13.4 6.7 6.7 0 100-13.4zM15.4 15.4L20.2 20.2M8 10.5H13M10.5 8V13", IconPaintMode::Stroke),
            Self::ToolMosaic => ("M6.3 3.8H17.7A2.5 2.5 0 0120.2 6.3V17.7A2.5 2.5 0 0117.7 20.2H6.3A2.5 2.5 0 013.8 17.7V6.3A2.5 2.5 0 016.3 3.8ZM6.1 6.1H9.7V9.7H6.1ZM14.3 6.1H17.9V9.7H14.3ZM10.2 10.2H13.8V13.8H10.2ZM6.1 14.3H9.7V17.9H6.1ZM14.3 14.3H17.9V17.9H14.3Z", IconPaintMode::Stroke),
            Self::ToolBlur => ("M12 3C15.5 7.2 18.5 10.8 18.5 14.2A6.5 6.5 0 015.5 14.2C5.5 10.8 8.5 7.2 12 3ZM11.1 17.7A3.6 3.6 0 018.4 14.8", IconPaintMode::Stroke),
            Self::ToolInpaint => ("M3.2 18.6L14.2 7.6L16.2 9.6L5.2 20.6ZM11.2 10.6L13.2 12.6M7.4 2.6Q8.1 5.7 11.2 6.4Q8.1 7.1 7.4 10.2Q6.7 7.1 3.6 6.4Q6.7 5.7 7.4 2.6ZM18.8 2.8Q19.3 4.9 21.4 5.4Q19.3 5.9 18.8 8Q18.3 5.9 16.2 5.4Q18.3 4.9 18.8 2.8Z", IconPaintMode::Stroke),
            Self::ToolEraser => ("M3 13.6L12.6 4L19.6 11L11 19.6H6.8ZM7.6 9L14.6 16M6.8 19.6H20.6", IconPaintMode::Stroke),
            Self::ToolSpotlight => ("M5.6 3.6H18.4A3 3 0 0121.4 6.6V17.4A3 3 0 0118.4 20.4H5.6A3 3 0 012.6 17.4V6.6A3 3 0 015.6 3.6ZM12 6.8A5.2 5.2 0 1012 17.2A5.2 5.2 0 1012 6.8Z", IconPaintMode::Stroke),
            Self::ToolBeautyShell => ("M6 4.2H18A3 3 0 0121 7.2V16.8A3 3 0 0118 19.8H6A3 3 0 013 16.8V7.2A3 3 0 016 4.2ZM8 7.6H16A1.6 1.6 0 0117.6 9.2V14.8A1.6 1.6 0 0116 16.4H8A1.6 1.6 0 016.4 14.8V9.2A1.6 1.6 0 018 7.6ZM17.6 4.2L18.2 6L20 6.6L18.2 7.2L17.6 9L17 7.2L15.2 6.6L17 6Z", IconPaintMode::Stroke),
            Self::ToolWatermark => ("M12 3.2L17.6 11.2L18.2 14.2L17.2 17.4L14.8 19.6L12 20.4L9.2 19.6L6.8 17.4L5.8 14.2L6.4 11.2ZM9.3 15.6L14.7 11.8M11.4 17.4L15.2 14.8", IconPaintMode::Stroke),
            Self::ActionUndo => ("M9 14L4 9l5-5M4 9h10.5a5.5 5.5 0 010 11H11", IconPaintMode::Stroke),
            Self::ActionRedo => ("M15 14l5-5-5-5M20 9H9.5a5.5 5.5 0 000 11H13", IconPaintMode::Stroke),
            Self::ActionClear => ("M3 6h18M8 6V4h8v2M19 6l-1 14a2 2 0 01-2 2H8a2 2 0 01-2-2L5 6M10 11v6M14 11v6", IconPaintMode::Stroke),
            Self::ActionExtractText => ("M4 7V5a1 1 0 011-1h2M17 4h2a1 1 0 011 1v2M20 17v2a1 1 0 01-1 1h-2M7 20H5a1 1 0 01-1-1v-2M8 9h8M8 12h8M8 15h5", IconPaintMode::Stroke),
            Self::ActionTranslate => ("M5 8l6 6M4 14l6-6 2-3M2 5h12M7 2h1M22 22l-5-10-5 10M14 18h6", IconPaintMode::Stroke),
            Self::ActionPin => ("M12 17v5M9 10.8a2 2 0 01-1.1 1.8l-1.9.9V16h12v-2.5l-1.9-.9A2 2 0 0115 10.8V6h1V4H8v2h1v4.8z", IconPaintMode::Stroke),
            Self::ActionPinGroup => ("M8.5 4.5H19.8V15.2M6.2 7.8H14.6A2.2 2.2 0 0116.8 10V17.6A2.2 2.2 0 0114.6 19.8H6.2A2.2 2.2 0 014 17.6V10A2.2 2.2 0 016.2 7.8ZM11.4 12H14.4M6.8 16H14", IconPaintMode::Stroke),
            Self::ActionScrollCapture => ("M4.4 9.5V4.2H8.2M19.6 9.5V4.2H15.8M4.4 14.5V19.8H8.2M19.6 14.5V19.8H15.8M12 6.2V17.2M8.2 13.6L12 17.4L15.8 13.6", IconPaintMode::Stroke),
            Self::ActionRecordVideo => ("M15 8l5-3v14l-5-3M4 6h9a2 2 0 012 2v8a2 2 0 01-2 2H4a2 2 0 01-2-2V8a2 2 0 012-2z", IconPaintMode::Stroke),
            Self::ActionRecordStart => ("M8.2 6.2L18.2 12L8.2 17.8Z", IconPaintMode::Fill),
            Self::ActionRecordPause => ("M7 5h3v14H7zM14 5h3v14h-3z", IconPaintMode::Fill),
            Self::ActionRecordStop => ("M6 6h12v12H6z", IconPaintMode::Fill),
            Self::ActionMic => ("M12 2a3 3 0 00-3 3v7a3 3 0 006 0V5a3 3 0 00-3-3zM19 10v2a7 7 0 01-14 0v-2M12 19v3M8 22h8", IconPaintMode::Stroke),
            Self::ActionMicMuted => ("M2 2l20 20M9 5a3 3 0 016 0v5M15 15a3 3 0 01-6-3v-1M19 10v2a7 7 0 01-1.2 3.9M5 10v2a7 7 0 0010.7 5.9M12 19v3", IconPaintMode::Stroke),
            Self::ActionSpeaker => ("M11 5L6 9H2v6h4l5 4V5zM15.5 8.5a5 5 0 010 7M19 5a9 9 0 010 14", IconPaintMode::Stroke),
            Self::ActionSpeakerMuted => ("M11 5L6 9H2v6h4l5 4V5zM22 9l-6 6M16 9l6 6", IconPaintMode::Stroke),
            Self::ActionCopy => ("M9 9h11a2 2 0 012 2v9a2 2 0 01-2 2H9a2 2 0 01-2-2v-9a2 2 0 012-2zM5 15H4a2 2 0 01-2-2V4a2 2 0 012-2h9a2 2 0 012 2v1", IconPaintMode::Stroke),
            Self::ActionSave => ("M12 4V14.8M7.5 10.2L12 14.8L16.5 10.2M4.5 15.8V19.8H19.5V15.8", IconPaintMode::Stroke),
            Self::ActionQuickSave => ("M6.2 4.2H15.8L19.8 8.2V17.8A2 2 0 0117.8 19.8H6.2A2 2 0 014.2 17.8V6.2A2 2 0 016.2 4.2ZM8 4.2V8.8H14.8V4.2M7.6 19.8V13.6H16.4V19.8", IconPaintMode::Stroke),
            Self::ActionCheck => ("M4 12.5l5.5 5.5L20 6.5", IconPaintMode::Stroke),
            Self::ActionClose => ("M18 6L6 18M6 6l12 12", IconPaintMode::Stroke),
            Self::ActionSettings => ("M12 9a3 3 0 100 6 3 3 0 100-6zM19.4 15a1.7 1.7 0 00.3 1.8l.1.1a2 2 0 01-2.8 2.8l-.1-.1a1.7 1.7 0 00-1.8-.3 1.7 1.7 0 00-1 1.5V21a2 2 0 01-4 0v-.1a1.7 1.7 0 00-1-1.5 1.7 1.7 0 00-1.8.3l-.1.1a2 2 0 01-2.8-2.8l.1-.1a1.7 1.7 0 00.3-1.8 1.7 1.7 0 00-1.5-1H3a2 2 0 010-4h.1a1.7 1.7 0 001.5-1 1.7 1.7 0 00-.3-1.8l-.1-.1a2 2 0 012.8-2.8l.1.1a1.7 1.7 0 001.8.3h.1a1.7 1.7 0 001-1.5V3a2 2 0 014 0v.1a1.7 1.7 0 001 1.5 1.7 1.7 0 001.8-.3l.1-.1a2 2 0 012.8 2.8l-.1.1a1.7 1.7 0 00-.3 1.8v.1a1.7 1.7 0 001.5 1H21a2 2 0 010 4h-.1a1.7 1.7 0 00-1.5 1z", IconPaintMode::Stroke),
            Self::ActionCustomizeToolbar => ("M5 10.35A1.65 1.65 0 105 13.65A1.65 1.65 0 105 10.35ZM12 10.35A1.65 1.65 0 1012 13.65A1.65 1.65 0 1012 10.35ZM19 10.35A1.65 1.65 0 1019 13.65A1.65 1.65 0 1019 10.35Z", IconPaintMode::Fill),
            Self::ActionInvert => ("M12 3.4A8.6 8.6 0 1012 20.6A8.6 8.6 0 1012 3.4ZM12 3.6V20.4", IconPaintMode::Stroke),
            Self::ActionGrayscale => ("M6.2 3.8H17.8A2.4 2.4 0 0120.2 6.2V17.8A2.4 2.4 0 0117.8 20.2H6.2A2.4 2.4 0 013.8 17.8V6.2A2.4 2.4 0 016.2 3.8ZM12 3.8V20.2", IconPaintMode::Stroke),
            Self::ActionResetScale => ("M4 8V4H8M16 4H20V8M4 16V20H8M16 20H20V16M10.5 10L12 8.5V15.5M10 15.5H14", IconPaintMode::Stroke),
            Self::ActionFold => ("M4 14H10V20M10 14L3.5 20.5M20 10H14V4M14 10L20.5 3.5", IconPaintMode::Stroke),
            Self::ActionRotateCw => ("M21 12a9 9 0 11-2.64-6.36L21 8M21 3v5h-5", IconPaintMode::Stroke),
            Self::ActionRotateCcw => ("M3 12a9 9 0 102.64-6.36L3 8M3 3v5h5", IconPaintMode::Stroke),
            Self::ActionFlipHorizontal => ("M12 3v18M8 7l-5 5 5 5V7zM16 7l5 5-5 5V7z", IconPaintMode::Stroke),
            Self::ActionFlipVertical => ("M3 12h18M7 8l5-5 5 5H7zM7 16l5 5 5-5H7z", IconPaintMode::Stroke),
            Self::ActionResetNumber => ("M19.5 4V8.6H14.9M18.9 7.8A8.4 8.4 0 1020 13.5M10.4 9.8L12.2 8.2V15.8M10 15.8H14.4", IconPaintMode::Stroke),
            Self::ActionResetSelection => ("M6 9.2A6.8 6.8 0 0118 9.2M15.2 6.6L18 9.2L15.4 11.8M18 14.8A6.8 6.8 0 016 14.8M8.8 12.2L6 14.8L8.6 17.4", IconPaintMode::Stroke),
            Self::ActionSnapshot => ("M5.7 7.5H18.3A2.2 2.2 0 0120.5 9.7V17.3A2.2 2.2 0 0118.3 19.5H5.7A2.2 2.2 0 013.5 17.3V9.7A2.2 2.2 0 015.7 7.5ZM8.5 7.5L10 4.8H14L15.5 7.5M12 9.9A3.6 3.6 0 1012 17.1A3.6 3.6 0 1012 9.9Z", IconPaintMode::Stroke),
            Self::ActionOpenFolder => ("M3.5 6.5H9L11 9H20.5V18.5H3.5Z", IconPaintMode::Stroke),
            Self::ActionInvertSelection => ("M3.8 8V3.8H8M16 3.8H20.2V8M3.8 16V20.2H8M16 20.2H20.2V16M9.5 8.2H14.5A1.3 1.3 0 0115.8 9.5V14.5A1.3 1.3 0 0114.5 15.8H9.5A1.3 1.3 0 018.2 14.5V9.5A1.3 1.3 0 019.5 8.2Z", IconPaintMode::Stroke),
            Self::ActionClickThrough => ("M4 8.2V4.2H8.2M13.8 4.2H18.2V8.2M4 13.8V18.2H8.2M10.6 9.8V19.6L13.4 16.9L15.6 20.6L17.5 19.6L15.3 15.9L19.2 15.6Z", IconPaintMode::Stroke),
            Self::ActionArrangeGrid => ("M5.6 4H9A1.6 1.6 0 0110.6 5.6V9A1.6 1.6 0 019 10.6H5.6A1.6 1.6 0 014 9V5.6A1.6 1.6 0 015.6 4ZM15 4H18.4A1.6 1.6 0 0120 5.6V9A1.6 1.6 0 0118.4 10.6H15A1.6 1.6 0 0113.4 9V5.6A1.6 1.6 0 0115 4ZM5.6 13.4H9A1.6 1.6 0 0110.6 15V18.4A1.6 1.6 0 019 20H5.6A1.6 1.6 0 014 18.4V15A1.6 1.6 0 015.6 13.4ZM15 13.4H18.4A1.6 1.6 0 0120 15V18.4A1.6 1.6 0 0118.4 20H15A1.6 1.6 0 0113.4 18.4V15A1.6 1.6 0 0115 13.4Z", IconPaintMode::Stroke),
            Self::ActionOpenLink => ("M14.5 5.5H6V18H18.5V9.5M11.2 12.8L19 5M14.2 5H19V9.8", IconPaintMode::Stroke),
            Self::ActionLock => ("M7 11V7A5 5 0 0117 7V11M5 11H19A2 2 0 0121 13V19A2 2 0 0119 21H5A2 2 0 013 19V13A2 2 0 015 11Z", IconPaintMode::Stroke),
            Self::ActionNote => ("M5.5 5H20A1.5 1.5 0 0121.5 6.5V16.5A1.5 1.5 0 0120 18H9L4 21V6.5A1.5 1.5 0 015.5 5ZM8 10H16M8 13.5H13", IconPaintMode::Stroke),
            Self::ActionAnnotator => ("M17 3A2.8 2.8 0 1121 7L8 20L3 21L4 16ZM14 6L18 10M3 21H21", IconPaintMode::Stroke),
            Self::ActionKeycast => ("M4 6H20A2 2 0 0122 8V16A2 2 0 0120 18H4A2 2 0 012 16V8A2 2 0 014 6ZM6 10H7M10 10H11M14 10H15M17.5 10H18M7 14H17", IconPaintMode::Stroke),
            Self::ActionShortcutHint => ("M12 3A9 9 0 1012 21A9 9 0 1012 3ZM9.5 9.2A2.5 2.5 0 0114.5 9.5C14.5 11.2 12 11.8 12 13.5M12 17H12.01", IconPaintMode::Stroke),
            Self::ActionGripDots => ("M9 5A1 1 0 109 7A1 1 0 109 5ZM15 5A1 1 0 1015 7A1 1 0 1015 5ZM9 11A1 1 0 109 13A1 1 0 109 11ZM15 11A1 1 0 1015 13A1 1 0 1015 11ZM9 17A1 1 0 109 19A1 1 0 109 17ZM15 17A1 1 0 1015 19A1 1 0 1015 17Z", IconPaintMode::Fill),
            Self::ActionCollapse => ("M15 6L9 12L15 18", IconPaintMode::Stroke),
            Self::ActionExpand => ("M9 6L15 12L9 18", IconPaintMode::Stroke),
            Self::ActionSendToBack => ("M8 8H20V20H8ZM4 16V4H16", IconPaintMode::Stroke),
            Self::PropSolidLine => ("M3 12H21", IconPaintMode::Stroke),
            Self::PropDashedLine => ("M3 12H7.6M9.7 12H14.3M16.4 12H21", IconPaintMode::Stroke),
            Self::PropDottedLine => ("M4 11A1 1 0 104 13A1 1 0 104 11ZM8 11A1 1 0 108 13A1 1 0 108 11ZM12 11A1 1 0 1012 13A1 1 0 1012 11ZM16 11A1 1 0 1016 13A1 1 0 1016 11ZM20 11A1 1 0 1020 13A1 1 0 1020 11Z", IconPaintMode::Fill),
            Self::PropDashDotLine => ("M3 12H8.5M12 11A1 1 0 1012 13A1 1 0 1012 11ZM15.5 12H21", IconPaintMode::Stroke),
            Self::PropWavyLine => ("M2.5 12Q5 8 7.5 12T12.5 12T17.5 12T21.5 12", IconPaintMode::Stroke),
            Self::TextMarkupHighlight => ("M7.6 12.2L15.6 4.2L19.8 8.4L11.8 16.4ZM2.6 20H20.2", IconPaintMode::Stroke),
            Self::TextMarkupWavy => ("M2.4 12Q5.5 7 8.6 12T14.8 12T21.6 12", IconPaintMode::Stroke),
            Self::TextMarkupUnderline => ("M2.4 12.6Q12 10 21.6 12.2", IconPaintMode::Stroke),
            Self::TextReplaceEdit => ("M4.8 16.8L6 12.6L14.6 4L18.8 8.2L10.2 16.8ZM12.6 6L16.8 10.2M4 20.2H20", IconPaintMode::Stroke),
            Self::PropStrokeWidth => ("M4 6H20M4 12H20M4 18H20", IconPaintMode::Stroke),
            Self::PropEffectBrush => ("M18.6 4.4L20.6 6.4L11.6 15.4L8.2 16.4L9.2 13ZM15.6 7.4L17.6 9.4M4.4 18.6H13.6", IconPaintMode::Stroke),
            Self::PropCornerRadius => ("M4.2 5V19.8H19M4.2 4.2H11.2A8.6 8.6 0 0119.8 12.8V19.8", IconPaintMode::Stroke),
            Self::PropPadding => ("M6.2 4.2H17.8A2.8 2.8 0 0120.6 7V17A2.8 2.8 0 0117.8 19.8H6.2A2.8 2.8 0 013.4 17V7A2.8 2.8 0 016.2 4.2ZM9.4 8.2H14.6A1.6 1.6 0 0116.2 9.8V14.2A1.6 1.6 0 0114.6 15.8H9.4A1.6 1.6 0 017.8 14.2V9.8A1.6 1.6 0 019.4 8.2ZM12 4.6V6.6M12 17.4V19.4M3.8 12H5.8M18.2 12H20.2", IconPaintMode::Stroke),
            Self::PropFillOutline => ("M6.7 4.5H17.3A2.2 2.2 0 0119.5 6.7V17.3A2.2 2.2 0 0117.3 19.5H6.7A2.2 2.2 0 014.5 17.3V6.7A2.2 2.2 0 016.7 4.5Z", IconPaintMode::Stroke),
            Self::PropFillSolid => ("M6.9 4.5H17.1A2.4 2.4 0 0119.5 6.9V17.1A2.4 2.4 0 0117.1 19.5H6.9A2.4 2.4 0 014.5 17.1V6.9A2.4 2.4 0 016.9 4.5Z", IconPaintMode::Fill),
            Self::PropSpotlightBorder => ("M4 7.6V4H7.6M16.4 4H20V7.6M4 16.4V20H7.6M16.4 20H20V16.4M12 6.8A5.2 5.2 0 1012 17.2A5.2 5.2 0 1012 6.8Z", IconPaintMode::Stroke),
            Self::PropPipette => ("M2 22l1-1h3l9-9M3 21v-3l9-9M15 6l3.4-3.4a2.1 2.1 0 113 3L18 9l.4.4a2.1 2.1 0 11-3 3l-3.8-3.8a2.1 2.1 0 113-3L15 6z", IconPaintMode::Stroke),
            Self::PropPalette => ("M12 2a10 10 0 000 20c1.4 0 2.5-1 2.5-2.3 0-.6-.2-1.1-.6-1.6-.4-.4-.6-.9-.6-1.5 0-1.3 1-2.3 2.3-2.3H18a4 4 0 004-4c0-4.6-4.5-8.3-10-8.3z", IconPaintMode::Stroke),
            Self::PropRainbowWheel => ("M12 5.2A6.8 6.8 0 1012 18.8A6.8 6.8 0 1012 5.2ZM9.8 12H14.2M12 9.8V14.2", IconPaintMode::Stroke),
            Self::PropQrCode => ("M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h3v3h-3zM18 18h3v3h-3z", IconPaintMode::Stroke),
            Self::PropAspectRatio => ("M5.2 5.5H18.8A2.2 2.2 0 0121 7.7V16.3A2.2 2.2 0 0118.8 18.5H5.2A2.2 2.2 0 013 16.3V7.7A2.2 2.2 0 015.2 5.5ZM6.5 11.5V8.5H9.5M17.5 12.5V15.5H14.5", IconPaintMode::Stroke),
            Self::PropNumberSquare => ("M7.8 3.8H16.2A4 4 0 0120.2 7.8V16.2A4 4 0 0116.2 20.2H7.8A4 4 0 013.8 16.2V7.8A4 4 0 017.8 3.8ZM9.8 9.2L12.2 7.4V16.4M9.6 16.4H14.8", IconPaintMode::Stroke),
            Self::PropMagnifierSquare => ("M7.2 3.8H13.4A3.4 3.4 0 0116.8 7.2V13.4A3.4 3.4 0 0113.4 16.8H7.2A3.4 3.4 0 013.8 13.4V7.2A3.4 3.4 0 017.2 3.8ZM16.2 16.2L20.4 20.4M7.8 10.3H12.8M10.3 7.8V12.8", IconPaintMode::Stroke),
            Self::PropMagnifierBadge => ("M12 3.6A7.6 7.6 0 1012 18.8A7.6 7.6 0 1012 3.6ZM6.8 14.8H17.2V19.2H6.8Z", IconPaintMode::Stroke),
            Self::PropMagnifierCallout => ("M5.4 15.7A2.9 2.9 0 105.4 21.5A2.9 2.9 0 105.4 15.7ZM7.5 16.5L10.8 13.2M15 2.7A6.1 6.1 0 1015 14.9A6.1 6.1 0 1015 2.7ZM13.1 8.8H16.9M15 6.9V10.7", IconPaintMode::Stroke),
            Self::PropTextOutline => ("M4 19.8L10.2 4.2H13.8L20 19.8H16.6L15.2 16H8.8L7.4 19.8ZM12 8.2L14.1 13.4H9.9Z", IconPaintMode::Stroke),
            Self::PropTextColorA => ("M5.2 19.4L12 4.2L18.8 19.4M7.6 14.4H16.4", IconPaintMode::Stroke),
            Self::PropBorderFrame => ("M6.4 3.2H17.6A3.2 3.2 0 0120.8 6.4V17.6A3.2 3.2 0 0117.6 20.8H6.4A3.2 3.2 0 013.2 17.6V6.4A3.2 3.2 0 016.4 3.2ZM9 7.6H15A1.4 1.4 0 0116.4 9V15A1.4 1.4 0 0115 16.4H9A1.4 1.4 0 017.6 15V9A1.4 1.4 0 019 7.6Z", IconPaintMode::Stroke),
            Self::PropNoColor => ("M7 3.6H17A3.4 3.4 0 0120.4 7V17A3.4 3.4 0 0117 20.4H7A3.4 3.4 0 013.6 17V7A3.4 3.4 0 017 3.6ZM5.6 18.4L18.4 5.6", IconPaintMode::Stroke),
            Self::PropFontSize => ("M3 18.4L7.2 5.6L11.4 18.4M4.5 14.2H9.9M17.6 6.2V17.8M15.2 8.8L17.6 6L20 8.8M15.2 15.2L17.6 18L20 15.2", IconPaintMode::Stroke),
            Self::PropTextBackground => ("M6.4 7.6C5.2 2.8 9.6 1.4 12.2 4M2.2 12L10.2 4L17.8 11.6L9.8 19.6ZM3.2 12.2H17.2M19.6 12.8C22.4 16 22.6 20.6 19.6 20.8C16.6 20.6 16.8 16 19.6 12.8Z", IconPaintMode::Stroke),
            Self::PropTextBoxBorder => ("M6.6 4.2H17.4A3.4 3.4 0 0120.8 7.6V16.4A3.4 3.4 0 0117.4 19.8H6.6A3.4 3.4 0 013.2 16.4V7.6A3.4 3.4 0 016.6 4.2ZM7.2 10.2H16.8M7.2 14H14", IconPaintMode::Stroke),
            Self::PropTextStyleMenu => ("M3 5.4H12.4M18 5.4H21M15.2 2.8A2.6 2.6 0 1015.2 8A2.6 2.6 0 1015.2 2.8ZM3 12H6M11.6 12H21M8.8 9.4A2.6 2.6 0 108.8 14.6A2.6 2.6 0 108.8 9.4ZM3 18.6H13.2M18.8 18.6H21M16 16A2.6 2.6 0 1016 21.2A2.6 2.6 0 1016 16Z", IconPaintMode::Stroke),
            Self::PropCurvedText => ("M8.5 11.8L12 3.6L15.5 11.8M9.7 9.3H14.3M3.4 19.4C8 12.6 16 12.6 20.6 19.4", IconPaintMode::Stroke),
            Self::PropCurvePathLine => ("M3.6 16C8.2 7.2 15.8 7.2 20.4 16", IconPaintMode::Stroke),
            Self::PropDropShadow => ("M6.4 3.6H13A2.8 2.8 0 0115.8 6.4V13A2.8 2.8 0 0113 15.8H6.4A2.8 2.8 0 013.6 13V6.4A2.8 2.8 0 016.4 3.6ZM16 8.4H17.8A2.8 2.8 0 0120.6 11.2V17.8A2.8 2.8 0 0117.8 20.6H11.2A2.8 2.8 0 018.4 17.8V16", IconPaintMode::Stroke),
            Self::PropPolyline => ("M4.2 17.6L9.6 8.2L14.8 15L19.8 6.2", IconPaintMode::Stroke),
            Self::PropSmoothCurve => ("M4.4 18C4.4 8 19.6 16 19.6 6", IconPaintMode::Stroke),
            Self::UiChevronRight => ("M9 6l6 6-6 6", IconPaintMode::Stroke),
            Self::ToolLaser => ("M4 20L12.5 11.5M16 6a2 2 0 100 4 2 2 0 100-4zM16 2.5V4M21.5 8H20M19.9 4.1L18.8 5.2M19.9 11.9L18.8 10.8M12.1 4.1L13.2 5.2", IconPaintMode::Stroke),
            Self::ActionWhiteboard => ("M3.5 4.5h17a1.5 1.5 0 011.5 1.5v8a1.5 1.5 0 01-1.5 1.5h-17A1.5 1.5 0 012 14V6a1.5 1.5 0 011.5-1.5zM12 15.5v4.5M8 20h8M6.5 8.5h11M6.5 11.5h7", IconPaintMode::Stroke),
            Self::ActionBlackboard => ("M3.5 4.5h17v11h-17zM2.5 15.5h19M7 15.5l-2 4.5M17 15.5l2 4.5M6.5 12.5l4-4 3 2.5 4-4", IconPaintMode::Stroke),
            Self::ActionSwap => ("M8 3L4 7l4 4M4 7h16M16 21l4-4-4-4M20 17H4", IconPaintMode::Stroke),
            Self::ActionRefresh => ("M21 12a9 9 0 00-9-9 9.75 9.75 0 00-6.74 2.74L3 8M3 3v5h5M3 12a9 9 0 009 9 9.75 9.75 0 006.74-2.74L21 16M16 16h5v5", IconPaintMode::Stroke),
            Self::ActionStar => ("M12 2.5l2.9 5.9 6.5.9-4.7 4.6 1.1 6.5L12 17.3l-5.8 3.1 1.1-6.5-4.7-4.6 6.5-.9L12 2.5z", IconPaintMode::Stroke),
            Self::ActionStarFilled => ("M12 2.5l2.9 5.9 6.5.9-4.7 4.6 1.1 6.5L12 17.3l-5.8 3.1 1.1-6.5-4.7-4.6 6.5-.9L12 2.5z", IconPaintMode::Fill),
            Self::ActionSearch => ("M11 4a7 7 0 100 14 7 7 0 100-14zM20 20l-4.35-4.35", IconPaintMode::Stroke),
            Self::ActionFolder => ("M20 20a2 2 0 002-2V8a2 2 0 00-2-2h-7.9a2 2 0 01-1.69-.9L9.6 3.9A2 2 0 007.93 3H4a2 2 0 00-2 2v13a2 2 0 002 2z", IconPaintMode::Stroke),
            Self::ActionSkip => ("M5 4l10 8-10 8V4zM19 5v14", IconPaintMode::Stroke),
            Self::ActionArrowUp => ("M12 19V5M5 12l7-7 7 7", IconPaintMode::Stroke),
            Self::ActionArrowDown => ("M12 5v14M19 12l-7 7-7-7", IconPaintMode::Stroke),
            Self::ActionArrowLeft => ("M19 12H5M12 19l-7-7 7-7", IconPaintMode::Stroke),
            Self::ActionArrowRight => ("M5 12h14M12 5l7 7-7 7", IconPaintMode::Stroke),
            Self::ActionAlertTriangle => ("M10.29 3.86L1.82 18a2 2 0 001.71 3h16.94a2 2 0 001.71-3L13.71 3.86a2 2 0 00-3.42 0zM12 9v4M12 17h.01", IconPaintMode::Stroke),
            Self::ActionShield => ("M12 2.5l7.5 3v5.5c0 5-3.2 9.2-7.5 10.5-4.3-1.3-7.5-5.5-7.5-10.5V5.5L12 2.5z", IconPaintMode::Stroke),
            Self::ActionExternalLink => ("M15 3h6v6M10 14L21 3M18 13v6a2 2 0 01-2 2H5a2 2 0 01-2-2V8a2 2 0 012-2h6", IconPaintMode::Stroke),
            Self::ActionStudioClapper => ("M4 9.5H20V19A1.5 1.5 0 0118.5 20.5H5.5A1.5 1.5 0 014 19ZM3.8 8.8L19.6 4.4L20.4 7.4L4.6 11.8ZM10.2 12.6L15.4 15.2L10.2 17.8Z", IconPaintMode::Stroke),
        }
    }
}

/// 1:1 复刻 `main:CaptureVectorIcons.cpp:34` 光学线宽钳制公式：
/// 物理线宽严格钳制在 `[1.38 * dpi_scale, 1.82 * dpi_scale]`，并反算回 24×24 矢量坐标系。
#[inline]
pub fn compute_optical_stroke_width_24(
    target_rect: RectF,
    dpi_scale: f32,
    apply_optical_ratio: bool,
) -> f32 {
    let min_side = target_rect.width().min(target_rect.height()).max(1.0);
    let ratio = if apply_optical_ratio {
        ICON_OPTICAL_VIEWPORT_RATIO
    } else {
        1.0
    };
    let s = (min_side / ICON_VIEWBOX_SIZE) * ratio;
    let eff_dpi = if dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        (min_side / 32.0).clamp(1.0, 5.0)
    };
    let phys_stroke = (s * 2.02).clamp(1.38 * eff_dpi, 1.82 * eff_dpi);
    (phys_stroke / s.max(0.05)).clamp(1.15, 2.85)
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

    /// 计算给定按钮外框在标准 `ICON_OPTICAL_VIEWPORT_RATIO` 下的光学绘制边长。
    #[inline]
    pub fn optical_icon_side(button_rect: RectF) -> f32 {
        button_rect.width().min(button_rect.height()) * ICON_OPTICAL_VIEWPORT_RATIO
    }

    /// 将设备无关 24×24 矢量图标居中渲染至 `target_rect`（自动保存与恢复 `rt` 变换矩阵）。
    ///
    /// 当 `target_rect` 为完整按钮矩形（如 `32×32`）时按 `ICON_OPTICAL_VIEWPORT_RATIO (0.63)`
    /// 做一次黄金光学内缩；若调用方已自行计算光学矩形，请使用 [`Self::render_icon_exact`]。
    pub fn render_icon(
        &mut self,
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        icon: VectorIconId,
        target_rect: RectF,
        brush: &ID2D1Brush,
        stroke_width_24_override: Option<f32>,
    ) -> Result<(), GraphicsError> {
        self.render_icon_with_accent(
            rt,
            factory,
            icon,
            target_rect,
            brush,
            brush,
            stroke_width_24_override,
        )
    }

    /// 将 24×24 矢量图标按 `target_rect` 满尺寸居中渲染（不做额外 `0.63` 光学缩水）。
    #[allow(clippy::too_many_arguments)]
    pub fn render_icon_exact(
        &mut self,
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        icon: VectorIconId,
        target_rect: RectF,
        brush: &ID2D1Brush,
        stroke_width_24_override: Option<f32>,
    ) -> Result<(), GraphicsError> {
        self.render_icon_internal(
            rt,
            factory,
            icon,
            target_rect,
            brush,
            brush,
            stroke_width_24_override,
            false,
        )
    }

    /// 渲染支持双色装饰的矢量图标（如文字荧光笔/波浪线/直线/画家调色盘）。
    #[allow(clippy::too_many_arguments)]
    pub fn render_icon_with_accent(
        &mut self,
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        icon: VectorIconId,
        target_rect: RectF,
        primary_brush: &ID2D1Brush,
        accent_brush: &ID2D1Brush,
        stroke_width_24_override: Option<f32>,
    ) -> Result<(), GraphicsError> {
        self.render_icon_internal(
            rt,
            factory,
            icon,
            target_rect,
            primary_brush,
            accent_brush,
            stroke_width_24_override,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_icon_internal(
        &mut self,
        rt: &ID2D1RenderTarget,
        factory: &ID2D1Factory,
        icon: VectorIconId,
        target_rect: RectF,
        primary_brush: &ID2D1Brush,
        accent_brush: &ID2D1Brush,
        stroke_width_24_override: Option<f32>,
        apply_optical_ratio: bool,
    ) -> Result<(), GraphicsError> {
        if !target_rect.is_valid() {
            return Ok(());
        }
        let geo = self.get_or_create_builtin(factory, icon)?;
        let (_, mode) = icon.svg_spec();
        let round_stroke = self.ensure_round_stroke(factory);

        let ratio = if apply_optical_ratio {
            ICON_OPTICAL_VIEWPORT_RATIO
        } else {
            1.0
        };
        let scale = (target_rect.width().min(target_rect.height()) / ICON_VIEWBOX_SIZE) * ratio;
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
            let draw_brush = match icon {
                VectorIconId::PropWavyLine
                | VectorIconId::TextMarkupWavy
                | VectorIconId::TextMarkupUnderline => accent_brush,
                _ => primary_brush,
            };
            // 1:1 光学线宽钳制 [1.38*s, 1.82*s]（杜绝小钮发虚与高 DPI 过粗）
            let sw = stroke_width_24_override
                .unwrap_or_else(|| compute_optical_stroke_width_24(target_rect, 0.0, apply_optical_ratio))
                .max(0.5);
            if custom_icons::try_render_custom_icon(
                rt,
                factory,
                icon,
                primary_brush,
                accent_brush,
                sw,
                round_stroke.as_ref(),
            ) {
                rt.SetTransform(&prev_xf);
                return Ok(());
            }
            let make_sub_brush = |alpha_factor: f32| -> Option<ID2D1SolidColorBrush> {
                let solid: ID2D1SolidColorBrush = primary_brush.cast().ok()?;
                let mut c = solid.GetColor();
                c.a *= alpha_factor;
                rt.CreateSolidColorBrush(&c, None).ok()
            };

            match icon {
                VectorIconId::ToolLine => {
                    rt.DrawLine(
                        Vector2 { x: 6.2, y: 17.8 },
                        Vector2 { x: 17.8, y: 6.2 },
                        draw_brush,
                        sw,
                        round_stroke.as_ref(),
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 5.2, y: 18.8 },
                            radiusX: 1.8,
                            radiusY: 1.8,
                        },
                        draw_brush,
                    );
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 18.8, y: 5.2 },
                            radiusX: 1.8,
                            radiusY: 1.8,
                        },
                        draw_brush,
                    );
                }
                VectorIconId::ToolMosaic => {
                    let outer = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 3.8,
                            top: 3.8,
                            right: 20.2,
                            bottom: 20.2,
                        },
                        radiusX: 2.5,
                        radiusY: 2.5,
                    };
                    rt.DrawRoundedRectangle(&outer, draw_brush, sw * 0.94, round_stroke.as_ref());
                    let sub_br = make_sub_brush(0.32);
                    let cell = 4.1f32;
                    let start = 12.0 - 6.15;
                    for r_idx in 0..3 {
                        for c_idx in 0..3 {
                            let lx = start + (c_idx as f32) * cell;
                            let ty = start + (r_idx as f32) * cell;
                            let tile = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: lx + 0.25,
                                    top: ty + 0.25,
                                    right: lx + cell - 0.25,
                                    bottom: ty + cell - 0.25,
                                },
                                radiusX: 0.7,
                                radiusY: 0.7,
                            };
                            if (r_idx + c_idx) % 2 == 0 {
                                rt.FillRoundedRectangle(&tile, draw_brush);
                            } else if let Some(ref sb) = sub_br {
                                rt.FillRoundedRectangle(&tile, sb);
                            }
                        }
                    }
                }
                VectorIconId::ToolBlur => {
                    rt.DrawGeometry(&geo, draw_brush, sw, round_stroke.as_ref());
                }
                VectorIconId::ToolBeautyShell => {
                    let outer = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 3.0,
                            top: 4.2,
                            right: 21.0,
                            bottom: 19.8,
                        },
                        radiusX: 3.0,
                        radiusY: 3.0,
                    };
                    rt.DrawRoundedRectangle(&outer, draw_brush, sw * 0.92, round_stroke.as_ref());
                    let inner = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 6.4,
                            top: 7.6,
                            right: 17.6,
                            bottom: 16.4,
                        },
                        radiusX: 1.6,
                        radiusY: 1.6,
                    };
                    if let Some(sub_br) = make_sub_brush(0.22) {
                        rt.FillRoundedRectangle(&inner, &sub_br);
                    }
                    rt.DrawRoundedRectangle(&inner, draw_brush, sw * 0.85, round_stroke.as_ref());
                    if let Ok(star_geo) = self.get_or_create_custom(
                        factory,
                        "M17.6 4.2L18.2 6.0L20.0 6.6L18.2 7.2L17.6 9.0L17.0 7.2L15.2 6.6L17.0 6.0Z",
                        true,
                    ) {
                        rt.FillGeometry(&star_geo, draw_brush, None);
                    }
                }
                VectorIconId::ToolWatermark => {
                    if let Ok(drop_geo) = self.get_or_create_custom(
                        factory,
                        "M12 3.2L17.6 11.2L18.2 14.2L17.2 17.4L14.8 19.6L12 20.4L9.2 19.6L6.8 17.4L5.8 14.2L6.4 11.2Z",
                        true,
                    ) {
                        if let Some(sub_br) = make_sub_brush(0.18) {
                            rt.FillGeometry(&drop_geo, &sub_br, None);
                        }
                        rt.DrawGeometry(&drop_geo, draw_brush, sw * 0.92, round_stroke.as_ref());
                    }
                    rt.DrawLine(
                        Vector2 { x: 9.3, y: 15.6 },
                        Vector2 { x: 14.7, y: 11.8 },
                        draw_brush,
                        sw * 0.85,
                        round_stroke.as_ref(),
                    );
                    rt.DrawLine(
                        Vector2 { x: 11.4, y: 17.4 },
                        Vector2 { x: 15.2, y: 14.8 },
                        draw_brush,
                        sw * 0.80,
                        round_stroke.as_ref(),
                    );
                }
                VectorIconId::ToolSpotlight => {
                    let frame = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 2.6,
                            top: 3.6,
                            right: 21.4,
                            bottom: 20.4,
                        },
                        radiusX: 3.0,
                        radiusY: 3.0,
                    };
                    if let Some(dim_br) = make_sub_brush(0.42) {
                        rt.DrawRoundedRectangle(&frame, &dim_br, sw * 0.90, round_stroke.as_ref());
                    } else {
                        rt.DrawRoundedRectangle(&frame, draw_brush, sw * 0.90, round_stroke.as_ref());
                    }
                    if let Some(core_br) = make_sub_brush(0.24) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: 12.0, y: 12.0 },
                                radiusX: 4.8,
                                radiusY: 4.8,
                            },
                            &core_br,
                        );
                    }
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 12.0, y: 12.0 },
                            radiusX: 5.2,
                            radiusY: 5.2,
                        },
                        draw_brush,
                        sw * 1.08,
                        round_stroke.as_ref(),
                    );
                }
                VectorIconId::ActionPinGroup => {
                    if let Ok(back_geo) = self.get_or_create_custom(
                        factory,
                        "M8.5 4.5H19.8V15.2",
                        false,
                    ) {
                        if let Some(back_br) = make_sub_brush(0.58) {
                            rt.DrawGeometry(&back_geo, &back_br, sw * 0.92, round_stroke.as_ref());
                        } else {
                            rt.DrawGeometry(&back_geo, draw_brush, sw * 0.92, round_stroke.as_ref());
                        }
                    }
                    let front_card = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 4.0,
                            top: 7.8,
                            right: 16.8,
                            bottom: 19.8,
                        },
                        radiusX: 2.2,
                        radiusY: 2.2,
                    };
                    rt.DrawRoundedRectangle(&front_card, draw_brush, sw, round_stroke.as_ref());
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 8.2, y: 12.0 },
                            radiusX: 1.65,
                            radiusY: 1.65,
                        },
                        draw_brush,
                    );
                    rt.DrawLine(
                        Vector2 { x: 11.4, y: 12.0 },
                        Vector2 { x: 14.4, y: 12.0 },
                        draw_brush,
                        sw * 0.88,
                        round_stroke.as_ref(),
                    );
                    rt.DrawLine(
                        Vector2 { x: 6.8, y: 16.0 },
                        Vector2 { x: 14.0, y: 16.0 },
                        draw_brush,
                        sw * 0.85,
                        round_stroke.as_ref(),
                    );
                }
                VectorIconId::ActionQuickSave => {
                    if let Some(label_sub) = make_sub_brush(0.18) {
                        let label_fill = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: 7.6,
                                top: 13.6,
                                right: 16.4,
                                bottom: 19.4,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        };
                        rt.FillRoundedRectangle(&label_fill, &label_sub);
                    }
                    rt.DrawGeometry(&geo, draw_brush, sw, round_stroke.as_ref());
                }
                VectorIconId::ToolHighlight => {
                    if let Some(band_br) = make_sub_brush(0.35) {
                        let swath = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: 3.6,
                                top: 18.4,
                                right: 20.4,
                                bottom: 21.2,
                            },
                            radiusX: 1.4,
                            radiusY: 1.4,
                        };
                        rt.FillRoundedRectangle(&swath, &band_br);
                    }
                    rt.DrawGeometry(&geo, draw_brush, sw, round_stroke.as_ref());
                }
                VectorIconId::ToolInpaint => {
                    if let Some(tip_br) = make_sub_brush(0.28)
                        && let Ok(tip_geo) = self.get_or_create_custom(
                            factory,
                            "M11.2 10.6L14.2 7.6L16.2 9.6L13.2 12.6Z",
                            true,
                        )
                    {
                        rt.FillGeometry(&tip_geo, &tip_br, None);
                    }
                    if let Ok(wand_geo) = self.get_or_create_custom(
                        factory,
                        "M3.2 18.6L14.2 7.6L16.2 9.6L5.2 20.6ZM11.2 10.6L13.2 12.6",
                        false,
                    ) {
                        rt.DrawGeometry(&wand_geo, draw_brush, sw * 0.96, round_stroke.as_ref());
                    }
                    if let Ok(sparkles) = self.get_or_create_custom(
                        factory,
                        "M7.4 2.6Q8.1 5.7 11.2 6.4Q8.1 7.1 7.4 10.2Q6.7 7.1 3.6 6.4Q6.7 5.7 7.4 2.6ZM18.8 2.8Q19.3 4.9 21.4 5.4Q19.3 5.9 18.8 8Q18.3 5.9 16.2 5.4Q18.3 4.9 18.8 2.8ZM19.2 11.8Q19.7 13.5 21.4 14.0Q19.7 14.5 19.2 16.2Q18.7 14.5 17.0 14.0Q18.7 13.5 19.2 11.8Z",
                        true,
                    ) {
                        rt.FillGeometry(&sparkles, draw_brush, None);
                    }
                }
                VectorIconId::ToolEraser => {
                    if let Some(sleeve_br) = make_sub_brush(0.24)
                        && let Ok(sleeve_geo) = self.get_or_create_custom(
                            factory,
                            "M7.6 9.0L12.6 4.0L19.6 11.0L14.6 16.0Z",
                            true,
                        )
                    {
                        rt.FillGeometry(&sleeve_geo, &sleeve_br, None);
                    }
                    rt.DrawGeometry(&geo, draw_brush, sw, round_stroke.as_ref());
                }
                VectorIconId::ToolArrowSweepFade => {
                    if let Some(tail_br) = make_sub_brush(0.32)
                        && let Ok(tail_geo) = self.get_or_create_custom(
                            factory,
                            "M4 19.6L8.4 19.8L10.6 12.6L7.6 12.2Z",
                            true,
                        )
                    {
                        rt.FillGeometry(&tail_geo, &tail_br, None);
                    }
                    if let Ok(sweep_geo) = self.get_or_create_custom(
                        factory,
                        "M7.6 12.2L10.6 12.6L14.8 8.2L15.6 10.6L20.6 5.2L13.6 5.0L14.6 7.0L10.0 9.6Z",
                        true,
                    ) {
                        rt.FillGeometry(&sweep_geo, draw_brush, None);
                    }
                }
                VectorIconId::ToolArrowStandard => {
                    rt.DrawLine(
                        Vector2 { x: 3.2, y: 12.0 },
                        Vector2 { x: 13.6, y: 12.0 },
                        draw_brush,
                        sw,
                        round_stroke.as_ref(),
                    );
                    if let Ok(head_geo) = self.get_or_create_custom(
                        factory,
                        "M12.6 6.4L21.0 12.0L12.6 17.6Z",
                        true,
                    ) {
                        rt.FillGeometry(&head_geo, draw_brush, None);
                    }
                }
                VectorIconId::ToolArrowWing => {
                    rt.DrawLine(
                        Vector2 { x: 3.2, y: 12.0 },
                        Vector2 { x: 15.8, y: 12.0 },
                        draw_brush,
                        sw,
                        round_stroke.as_ref(),
                    );
                    if let Ok(wing_geo) = self.get_or_create_custom(
                        factory,
                        "M21.0 12.0L12.2 6.0L15.4 12.0L12.2 18.0Z",
                        true,
                    ) {
                        rt.FillGeometry(&wing_geo, draw_brush, None);
                    }
                }
                VectorIconId::ActionInvert => {
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 12.0, y: 12.0 },
                            radiusX: 8.6,
                            radiusY: 8.6,
                        },
                        draw_brush,
                        sw * 0.92,
                        round_stroke.as_ref(),
                    );
                    if let Ok(half_geo) = self.get_or_create_custom(
                        factory,
                        "M12.0 3.4A8.6 8.6 0 0112.0 20.6Z",
                        true,
                    ) {
                        rt.FillGeometry(&half_geo, draw_brush, None);
                    }
                }
                VectorIconId::ToolArrowCubicRibbon => {
                    rt.FillGeometry(&geo, draw_brush, None);
                    if let Some(sub_br) = make_sub_brush(0.52) {
                        rt.DrawLine(Vector2 { x: 16.6, y: 3.6 }, Vector2 { x: 6.8, y: 9.4 }, &sub_br, sw * 0.55, round_stroke.as_ref());
                        rt.DrawLine(Vector2 { x: 7.8, y: 18.4 }, Vector2 { x: 18.6, y: 13.2 }, &sub_br, sw * 0.55, round_stroke.as_ref());
                    }
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: 6.4, y: 9.6 }, radiusX: 1.75, radiusY: 1.75 }, draw_brush);
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x: 18.6, y: 13.2 }, radiusX: 1.75, radiusY: 1.75 }, draw_brush);
                }
                VectorIconId::PropQrCode => {
                    for [l, t, r, b] in [
                        [2.8f32, 2.8, 10.0, 10.0],
                        [14.0, 2.8, 21.2, 10.0],
                        [2.8, 14.0, 10.0, 21.2],
                    ] {
                        let outer = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: l, top: t, right: r, bottom: b },
                            radiusX: 1.35,
                            radiusY: 1.35,
                        };
                        rt.DrawRoundedRectangle(&outer, draw_brush, sw * 0.84, round_stroke.as_ref());
                        let mx = (l + r) * 0.5;
                        let my = (t + b) * 0.5;
                        let core = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: mx - 0.95, top: my - 0.95, right: mx + 0.95, bottom: my + 0.95 },
                            radiusX: 0.35,
                            radiusY: 0.35,
                        };
                        rt.FillRoundedRectangle(&core, draw_brush);
                    }
                    for [l, t, r, b] in [
                        [13.6f32, 13.6, 16.0, 16.0],
                        [19.0, 13.6, 21.4, 16.0],
                        [16.3, 16.3, 18.7, 18.7],
                        [13.6, 19.0, 16.0, 21.4],
                        [19.0, 19.0, 21.4, 21.4],
                    ] {
                        let mod_rc = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: l, top: t, right: r, bottom: b },
                            radiusX: 0.55,
                            radiusY: 0.55,
                        };
                        rt.FillRoundedRectangle(&mod_rc, draw_brush);
                    }
                }
                _ => match mode {
                    IconPaintMode::Fill => {
                        rt.FillGeometry(&geo, draw_brush, None);
                    }
                    IconPaintMode::Stroke => {
                        rt.DrawGeometry(&geo, draw_brush, sw, round_stroke.as_ref());
                    }
                },
            }

            if icon == VectorIconId::PropPalette {
                const PIGMENTS: [ColorF; 4] = [
                    ColorF::rgb_u8(239, 68, 68, 1.0),
                    ColorF::rgb_u8(245, 158, 11, 1.0),
                    ColorF::rgb_u8(16, 185, 129, 1.0),
                    ColorF::rgb_u8(59, 130, 246, 1.0),
                ];
                const PTS: [(f32, f32); 4] = [(6.7, 12.6), (8.6, 7.8), (13.4, 6.8), (17.3, 10.6)];
                for (c, (px, py)) in PIGMENTS.into_iter().zip(PTS) {
                    if let Ok(b) = rt.CreateSolidColorBrush(&c.to_d2d(), None) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: px, y: py },
                                radiusX: 1.55,
                                radiusY: 1.55,
                            },
                            &b,
                        );
                    }
                }
            } else if icon == VectorIconId::TextMarkupHighlight || icon == VectorIconId::TextReplaceEdit {
                rt.DrawLine(
                    Vector2 { x: 3.0, y: 20.2 },
                    Vector2 { x: 20.5, y: 20.2 },
                    accent_brush,
                    2.2,
                    round_stroke.as_ref(),
                );
            }
            rt.SetTransform(&prev_xf);
        }
        Ok(())
    }
}

/// 绘制极简贝塞尔画家调色盘（Palette）自定义取色入口（平滑轮廓 + 4 颗颜料微点 + 可选右下角当前色微珠）。
pub fn draw_custom_color_indicator(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    active_color: ColorF,
    scale: f32,
    is_dark: bool,
    show_dot: bool,
) {
    if !rect.is_valid() {
        return;
    }
    let center = rect.center();
    let max_dim = rect.width().min(rect.height());
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let icon_size = if max_dim > 6.0 {
        (19.5 * safe_scale).min(max_dim * 0.86)
    } else {
        19.5 * safe_scale
    };
    let unit = icon_size / 24.0;
    if unit <= 0.08 {
        return;
    }

    let pt = |x: f32, y: f32| -> Vector2 {
        Vector2 {
            x: center.x + (x - 12.0) * unit,
            y: center.y + (y - 12.0) * unit,
        }
    };

    unsafe {
        let Ok(factory) = rt.GetFactory() else {
            return;
        };
        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        let round_stroke = factory.CreateStrokeStyle(&stroke_props, None).ok();

        if let Ok(pal_geo) = factory.CreatePathGeometry()
            && let Ok(sink) = pal_geo.Open()
        {
            sink.BeginFigure(pt(12.0, 2.5), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(6.75, 2.5),
                point2: pt(2.5, 6.75),
                point3: pt(2.5, 12.0),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(2.5, 17.25),
                point2: pt(6.75, 21.5),
                point3: pt(12.0, 21.5),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(12.88, 21.5),
                point2: pt(13.57, 20.79),
                point3: pt(13.57, 19.91),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(13.57, 19.51),
                point2: pt(13.42, 19.15),
                point3: pt(13.18, 18.88),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(12.94, 18.62),
                point2: pt(12.80, 18.27),
                point3: pt(12.80, 17.89),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(12.80, 17.07),
                point2: pt(13.46, 16.41),
                point3: pt(14.28, 16.41),
            });
            sink.AddLine(pt(16.28, 16.41));
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(19.16, 16.41),
                point2: pt(21.50, 14.07),
                point3: pt(21.50, 11.19),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(21.50, 6.39),
                point2: pt(17.25, 2.5),
                point3: pt(12.0, 2.5),
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);

            if sink.Close().is_ok() {
                let body_col = if is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.09)
                } else {
                    ColorF::rgb_u8(15, 23, 42, 0.055)
                };
                if let Ok(body_br) = rt.CreateSolidColorBrush(&body_col.to_d2d(), None) {
                    rt.FillGeometry(&pal_geo, &body_br, None);
                }
                let outline_col = if is_dark {
                    ColorF::rgb_u8(241, 245, 249, 0.94)
                } else {
                    ColorF::rgb_u8(30, 41, 59, 0.90)
                };
                if let Ok(outline_br) = rt.CreateSolidColorBrush(&outline_col.to_d2d(), None) {
                    let sw = (1.35 * safe_scale).max(1.78 * unit);
                    rt.DrawGeometry(&pal_geo, &outline_br, sw, round_stroke.as_ref());
                }
            }
        }

        const PIGMENTS: [ColorF; 4] = [
            ColorF::rgb_u8(239, 68, 68, 1.0),
            ColorF::rgb_u8(245, 158, 11, 1.0),
            ColorF::rgb_u8(16, 185, 129, 1.0),
            ColorF::rgb_u8(59, 130, 246, 1.0),
        ];
        const PIGMENT_PTS: [(f32, f32); 4] = [(6.7, 12.6), (8.6, 7.8), (13.4, 6.8), (17.3, 10.6)];
        let dot_r = 1.62 * unit;
        for (c, (px, py)) in PIGMENTS.into_iter().zip(PIGMENT_PTS) {
            if let Ok(dot_br) = rt.CreateSolidColorBrush(&c.to_d2d(), None) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(px, py),
                        radiusX: dot_r,
                        radiusY: dot_r,
                    },
                    &dot_br,
                );
            }
        }

        if show_dot && active_color.a > 0.004 {
            let badge_center = pt(18.6, 18.8);
            let badge_r = 2.65 * unit;
            let halo_col = if is_dark {
                ColorF::rgb_u8(30, 41, 59, 0.96)
            } else {
                ColorF::rgba(1.0, 1.0, 1.0, 0.98)
            };
            if let Ok(halo_br) = rt.CreateSolidColorBrush(&halo_col.to_d2d(), None) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: badge_center,
                        radiusX: badge_r + 0.95 * unit,
                        radiusY: badge_r + 0.95 * unit,
                    },
                    &halo_br,
                );
            }
            let active_col = active_color.clamped();
            if let Ok(active_br) = rt.CreateSolidColorBrush(&active_col.to_d2d(), None) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: badge_center,
                        radiusX: badge_r,
                        radiusY: badge_r,
                    },
                    &active_br,
                );
            }
            let lum = 0.299 * active_col.r + 0.587 * active_col.g + 0.114 * active_col.b;
            if lum > 0.80 || lum < 0.18 {
                let rim_col = if lum > 0.80 {
                    ColorF::rgb_u8(15, 23, 42, 0.30)
                } else {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.30)
                };
                if let Ok(rim_br) = rt.CreateSolidColorBrush(&rim_col.to_d2d(), None) {
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: badge_center,
                            radiusX: badge_r,
                            radiusY: badge_r,
                        },
                        &rim_br,
                        0.75 * unit,
                        None,
                    );
                }
            }
        }
    }
}

/// 绘制预设颜色 Squircle 圆角方块色块（17.5x 边长、r=5.2x、顶部微折射高光与悬停呼吸外环）。
pub fn draw_preset_color_swatch(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    color: ColorF,
    scale: f32,
    is_hovered: bool,
    hover_brush: Option<&ID2D1Brush>,
) {
    if !rect.is_valid() {
        return;
    }
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let center = rect.center();
    let half_side = (if is_hovered { 17.5 * 0.5 + 0.9 } else { 17.5 * 0.5 }) * safe_scale;
    let corner_r = 5.2 * safe_scale;
    let box_rc = D2D_RECT_F {
        left: center.x - half_side,
        top: center.y - half_side,
        right: center.x + half_side,
        bottom: center.y + half_side,
    };
    let swatch = D2D1_ROUNDED_RECT {
        rect: box_rc,
        radiusX: corner_r,
        radiusY: corner_r,
    };
    let fill_col = ColorF::rgba(
        color.r.clamp(0.0, 1.0),
        color.g.clamp(0.0, 1.0),
        color.b.clamp(0.0, 1.0),
        1.0,
    );
    let luma = 0.2126 * fill_col.r + 0.7152 * fill_col.g + 0.0722 * fill_col.b;

    unsafe {
        if let Ok(br) = rt.CreateSolidColorBrush(&fill_col.to_d2d(), None) {
            rt.FillRoundedRectangle(&swatch, &br);
        }
        let rim_col = if luma < 0.22 {
            ColorF::rgba(1.0, 1.0, 1.0, 0.28)
        } else if luma > 0.85 {
            ColorF::rgba(0.0, 0.0, 0.0, 0.20)
        } else {
            ColorF::rgba(1.0, 1.0, 1.0, 0.16)
        };
        if let Ok(rim_br) = rt.CreateSolidColorBrush(&rim_col.to_d2d(), None) {
            rt.DrawRoundedRectangle(&swatch, &rim_br, 1.0 * safe_scale, None);
        }
        let sheen_col = ColorF::rgba(1.0, 1.0, 1.0, if luma > 0.85 { 0.40 } else { 0.26 });
        if let Ok(sheen_br) = rt.CreateSolidColorBrush(&sheen_col.to_d2d(), None) {
            let inset = 1.6 * safe_scale;
            rt.DrawLine(
                Vector2 {
                    x: box_rc.left + corner_r * 0.7,
                    y: box_rc.top + inset,
                },
                Vector2 {
                    x: box_rc.right - corner_r * 0.7,
                    y: box_rc.top + inset,
                },
                &sheen_br,
                0.9 * safe_scale,
                None,
            );
        }
        if is_hovered {
            let hover_half = half_side + 1.8 * safe_scale;
            let hover_r = corner_r + 1.5 * safe_scale;
            let hover_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: center.x - hover_half,
                    top: center.y - hover_half,
                    right: center.x + hover_half,
                    bottom: center.y + hover_half,
                },
                radiusX: hover_r,
                radiusY: hover_r,
            };
            if let Ok(ring_br) = rt.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.72,
                },
                None,
            ) {
                rt.DrawRoundedRectangle(&hover_rr, &ring_br, 1.25 * safe_scale, None);
            } else if let Some(hb) = hover_brush {
                rt.DrawRoundedRectangle(&hover_rr, hb, 1.25 * safe_scale, None);
            }
        }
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
mod tests;
