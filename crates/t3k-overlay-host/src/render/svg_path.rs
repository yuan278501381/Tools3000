// ─────────────────────────────────────────────────────────────────────────────
// render/svg_path.rs — 零第三方依赖 Lucide 24x24 纯矢量 SVG Path 解析与 Direct2D 缓存
//
// 完整支持 SVG Path 命令：M/m, L/l, H/h, V/v, C/c, S/s, Q/q, T/t, A/a, Z/z
// 内置全部 26 个 Lucide 纯矢量图标路径（100% 零 Emoji、任意 High-DPI 无损锐利）
// ─────────────────────────────────────────────────────────────────────────────

use crate::render::d2d::SharedGraphics;
use std::cell::RefCell;
use t3k_window_manager::core::geometry::clamp_finite_f32;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Factory, ID2D1GeometrySink, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};

/// 全量 26 个 Lucide 24x24 纯矢量图标枚举（1:1 覆写原 icons.slint）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum LucideIcon {
    Pencil = 0,
    Copy = 1,
    Trash = 2,
    Plus = 3,
    Close = 4,
    Minus = 5,
    Maximize = 6,
    Restore = 7,
    CheckCircle = 8,
    Search = 9,
    Star = 10,
    LayoutGrid = 11,
    EditZones = 12,
    Spacing = 13,
    Distance = 14,
    Pin = 15,
    Tray = 16,
    ChevronDown = 17,
    Layers = 18,
    Folder = 19,
    Play = 20,
    Terminal = 21,
    Camera = 22,
    Sliders = 23,
    ArrowRightCircle = 24,
    ExternalLink = 25,
}

pub const LUCIDE_ICON_COUNT: usize = 26;

impl LucideIcon {
    #[cfg(test)]
    pub const ALL: [LucideIcon; LUCIDE_ICON_COUNT] = [
        Self::Pencil,
        Self::Copy,
        Self::Trash,
        Self::Plus,
        Self::Close,
        Self::Minus,
        Self::Maximize,
        Self::Restore,
        Self::CheckCircle,
        Self::Search,
        Self::Star,
        Self::LayoutGrid,
        Self::EditZones,
        Self::Spacing,
        Self::Distance,
        Self::Pin,
        Self::Tray,
        Self::ChevronDown,
        Self::Layers,
        Self::Folder,
        Self::Play,
        Self::Terminal,
        Self::Camera,
        Self::Sliders,
        Self::ArrowRightCircle,
        Self::ExternalLink,
    ];

    pub const fn path_data(self) -> &'static str {
        match self {
            Self::Pencil => "M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z M15 5l4 4",
            Self::Copy => "M8 8m0 2a2 2 0 0 1 2 -2h8a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-8a2 2 0 0 1 -2 -2z M16 8v-2a2 2 0 0 0 -2 -2h-8a2 2 0 0 0 -2 2v8a2 2 0 0 0 2 2h2",
            Self::Trash => "M3 6h18 M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6 M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2 M10 11v6 M14 11v6",
            Self::Plus => "M12 5v14 M5 12h14",
            Self::Close => "M18 6L6 18 M6 6l12 12",
            Self::Minus => "M5 12h14",
            Self::Maximize => "M4 4h16v16H4z",
            Self::Restore => "M8 4h12v12h-4 M4 8h12v12H4z",
            Self::CheckCircle => "M12 12m-10 0a10 10 0 1 0 20 0a10 10 0 1 0 -20 0 M9 12l2 2 4-4",
            Self::Search => "M11 11m-7 0a7 7 0 1 0 14 0a7 7 0 1 0 -14 0 M21 21l-4.35-4.35",
            Self::Star => "M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z",
            Self::LayoutGrid => "M3 3h7v7H3z M14 3h7v7h-7z M14 14h7v7h-7z M3 14h7v7H3z",
            Self::EditZones => "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5z M12 3v18 M3 12h18",
            Self::Spacing => "M4 4h16v16H4z M8 8h8v8H8z",
            Self::Distance => "M3 12h18 M7 8l-4 4 4 4 M17 8l4 4-4 4",
            Self::Pin => "M12 17v5 M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z",
            Self::Tray => "M4 13h5l2 3h2l2-3h5 M5 4h14l2 9v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-6l2-9z",
            Self::ChevronDown => "M6 9l6 6 6-6",
            Self::Layers => "M12 2L2 7l10 5 10-5-10-5z M2 17l10 5 10-5 M2 12l10 5 10-5",
            Self::Folder => "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z",
            Self::Play => "M6 3l14 9-14 9V3z",
            Self::Terminal => "M4 17l6-6-6-6 M12 19h8",
            Self::Camera => "M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z M12 13m-3 0a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
            Self::Sliders => "M4 21v-7 M4 10V3 M12 21v-9 M12 8V3 M20 21v-5 M20 12V3 M2 14h4 M10 8h4 M18 16h4",
            Self::ArrowRightCircle => "M12 12m-10 0a10 10 0 1 0 20 0a10 10 0 1 0 -20 0 M12 16l4-4-4-4 M8 12h8",
            Self::ExternalLink => "M15 3h6v6 M10 14L21 3 M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
        }
    }
}

/// SVG Path 字节流词法扫描器（严格兼容无空格紧邻负号、连续小数点如 `-1.78.9` 及 Arc 单字符标志位）
struct PathScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PathScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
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

    fn peek_byte(&mut self) -> Option<u8> {
        self.skip_ws_and_commas();
        self.bytes.get(self.pos).copied()
    }

    fn read_command(&mut self) -> Option<u8> {
        let b = self.peek_byte()?;
        if b.is_ascii_alphabetic() {
            self.pos += 1;
            Some(b)
        } else {
            None
        }
    }

    fn has_number(&mut self) -> bool {
        match self.peek_byte() {
            Some(b) => b.is_ascii_digit() || b == b'+' || b == b'-' || b == b'.',
            None => false,
        }
    }

    fn read_flag(&mut self) -> Option<bool> {
        let b = self.peek_byte()?;
        match b {
            b'0' => {
                self.pos += 1;
                Some(false)
            }
            b'1' => {
                self.pos += 1;
                Some(true)
            }
            _ => None,
        }
    }

    fn read_number(&mut self) -> Option<f32> {
        self.skip_ws_and_commas();
        let start = self.pos;
        if self.pos >= self.bytes.len() {
            return None;
        }
        if matches!(self.bytes[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        let mut seen_digit = false;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            seen_digit = true;
            self.pos += 1;
        }
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                seen_digit = true;
                self.pos += 1;
            }
        }
        if !seen_digit {
            self.pos = start;
            return None;
        }
        let exp_save = self.pos;
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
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
        let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let val: f32 = slice.parse().ok()?;
        if val.is_finite() {
            Some(val)
        } else {
            None
        }
    }
}

#[inline]
fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// 将任意标准 SVG Path 字符串解析为设备无关 `ID2D1PathGeometry`（24x24 原生矢量空间）
pub fn parse_svg_path_geometry(
    factory: &ID2D1Factory,
    path_data: &str,
) -> Result<ID2D1PathGeometry, String> {
    let geometry: ID2D1PathGeometry = unsafe {
        factory
            .CreatePathGeometry()
            .map_err(|e| format!("CreatePathGeometry failed: {e}"))?
    };
    let sink: ID2D1GeometrySink = unsafe {
        geometry
            .Open()
            .map_err(|e| format!("ID2D1PathGeometry::Open failed: {e}"))?
    };

    let mut scanner = PathScanner::new(path_data);
    let mut cur_x = 0.0_f32;
    let mut cur_y = 0.0_f32;
    let mut start_x = 0.0_f32;
    let mut start_y = 0.0_f32;
    let mut last_cubic_ctrl: Option<(f32, f32)> = None;
    let mut last_quad_ctrl: Option<(f32, f32)> = None;
    let mut figure_open = false;
    let mut active_cmd: u8 = 0;

    unsafe {
        while scanner.peek_byte().is_some() {
            if let Some(cmd) = scanner.read_command() {
                active_cmd = cmd;
            } else if active_cmd == 0 {
                break;
            }

            match active_cmd {
                b'M' | b'm' => {
                    let relative = active_cmd == b'm';
                    let Some(x0) = scanner.read_number() else {
                        break;
                    };
                    let Some(y0) = scanner.read_number() else {
                        break;
                    };
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    if relative {
                        cur_x += x0;
                        cur_y += y0;
                    } else {
                        cur_x = x0;
                        cur_y = y0;
                    }
                    start_x = cur_x;
                    start_y = cur_y;
                    sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                    figure_open = true;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = if relative { b'l' } else { b'L' };
                }
                b'L' | b'l' => {
                    let relative = active_cmd == b'l';
                    let Some(x) = scanner.read_number() else {
                        break;
                    };
                    let Some(y) = scanner.read_number() else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    if relative {
                        cur_x += x;
                        cur_y += y;
                    } else {
                        cur_x = x;
                        cur_y = y;
                    }
                    sink.AddLine(pt(cur_x, cur_y));
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'H' | b'h' => {
                    let relative = active_cmd == b'h';
                    let Some(x) = scanner.read_number() else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    if relative {
                        cur_x += x;
                    } else {
                        cur_x = x;
                    }
                    sink.AddLine(pt(cur_x, cur_y));
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'V' | b'v' => {
                    let relative = active_cmd == b'v';
                    let Some(y) = scanner.read_number() else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    if relative {
                        cur_y += y;
                    } else {
                        cur_y = y;
                    }
                    sink.AddLine(pt(cur_x, cur_y));
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'C' | b'c' => {
                    let relative = active_cmd == b'c';
                    let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                    ) else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    let (p1x, p1y, p2x, p2y, ex, ey) = if relative {
                        (cur_x + x1, cur_y + y1, cur_x + x2, cur_y + y2, cur_x + x, cur_y + y)
                    } else {
                        (x1, y1, x2, y2, x, y)
                    };
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(p1x, p1y),
                        point2: pt(p2x, p2y),
                        point3: pt(ex, ey),
                    });
                    last_cubic_ctrl = Some((p2x, p2y));
                    last_quad_ctrl = None;
                    cur_x = ex;
                    cur_y = ey;
                }
                b'S' | b's' => {
                    let relative = active_cmd == b's';
                    let (Some(x2), Some(y2), Some(x), Some(y)) = (
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                    ) else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    let (p1x, p1y) = match last_cubic_ctrl {
                        Some((cx, cy)) => (2.0 * cur_x - cx, 2.0 * cur_y - cy),
                        None => (cur_x, cur_y),
                    };
                    let (p2x, p2y, ex, ey) = if relative {
                        (cur_x + x2, cur_y + y2, cur_x + x, cur_y + y)
                    } else {
                        (x2, y2, x, y)
                    };
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(p1x, p1y),
                        point2: pt(p2x, p2y),
                        point3: pt(ex, ey),
                    });
                    last_cubic_ctrl = Some((p2x, p2y));
                    last_quad_ctrl = None;
                    cur_x = ex;
                    cur_y = ey;
                }
                b'Q' | b'q' => {
                    let relative = active_cmd == b'q';
                    let (Some(qx), Some(qy), Some(x), Some(y)) = (
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                    ) else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    let (cpx, cpy, ex, ey) = if relative {
                        (cur_x + qx, cur_y + qy, cur_x + x, cur_y + y)
                    } else {
                        (qx, qy, x, y)
                    };
                    let p1x = cur_x + (2.0 / 3.0) * (cpx - cur_x);
                    let p1y = cur_y + (2.0 / 3.0) * (cpy - cur_y);
                    let p2x = ex + (2.0 / 3.0) * (cpx - ex);
                    let p2y = ey + (2.0 / 3.0) * (cpy - ey);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(p1x, p1y),
                        point2: pt(p2x, p2y),
                        point3: pt(ex, ey),
                    });
                    last_quad_ctrl = Some((cpx, cpy));
                    last_cubic_ctrl = None;
                    cur_x = ex;
                    cur_y = ey;
                }
                b'T' | b't' => {
                    let relative = active_cmd == b't';
                    let (Some(x), Some(y)) = (scanner.read_number(), scanner.read_number()) else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    let (cpx, cpy) = match last_quad_ctrl {
                        Some((qx, qy)) => (2.0 * cur_x - qx, 2.0 * cur_y - qy),
                        None => (cur_x, cur_y),
                    };
                    let (ex, ey) = if relative {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    let p1x = cur_x + (2.0 / 3.0) * (cpx - cur_x);
                    let p1y = cur_y + (2.0 / 3.0) * (cpy - cur_y);
                    let p2x = ex + (2.0 / 3.0) * (cpx - ex);
                    let p2y = ey + (2.0 / 3.0) * (cpy - ey);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: pt(p1x, p1y),
                        point2: pt(p2x, p2y),
                        point3: pt(ex, ey),
                    });
                    last_quad_ctrl = Some((cpx, cpy));
                    last_cubic_ctrl = None;
                    cur_x = ex;
                    cur_y = ey;
                }
                b'A' | b'a' => {
                    let relative = active_cmd == b'a';
                    let (Some(rx), Some(ry), Some(rot), Some(large_arc), Some(sweep), Some(x), Some(y)) = (
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_number(),
                        scanner.read_flag(),
                        scanner.read_flag(),
                        scanner.read_number(),
                        scanner.read_number(),
                    ) else {
                        break;
                    };
                    if !figure_open {
                        sink.BeginFigure(pt(cur_x, cur_y), D2D1_FIGURE_BEGIN_FILLED);
                        figure_open = true;
                        start_x = cur_x;
                        start_y = cur_y;
                    }
                    let (ex, ey) = if relative {
                        (cur_x + x, cur_y + y)
                    } else {
                        (x, y)
                    };
                    let arx = rx.abs();
                    let ary = ry.abs();
                    if (ex - cur_x).abs() > 1e-5 || (ey - cur_y).abs() > 1e-5 {
                        if arx < 1e-5 || ary < 1e-5 {
                            sink.AddLine(pt(ex, ey));
                        } else {
                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                point: pt(ex, ey),
                                size: D2D_SIZE_F {
                                    width: arx,
                                    height: ary,
                                },
                                rotationAngle: rot,
                                sweepDirection: if sweep {
                                    D2D1_SWEEP_DIRECTION_CLOCKWISE
                                } else {
                                    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                                },
                                arcSize: if large_arc {
                                    D2D1_ARC_SIZE_LARGE
                                } else {
                                    D2D1_ARC_SIZE_SMALL
                                },
                            });
                        }
                    }
                    cur_x = ex;
                    cur_y = ey;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                }
                b'Z' | b'z' => {
                    if figure_open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        figure_open = false;
                    }
                    cur_x = start_x;
                    cur_y = start_y;
                    last_cubic_ctrl = None;
                    last_quad_ctrl = None;
                    active_cmd = 0;
                }
                _ => {
                    if !scanner.has_number() {
                        break;
                    }
                }
            }
        }

        if figure_open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()
            .map_err(|e| format!("ID2D1GeometrySink::Close failed: {e}"))?;
    }

    Ok(geometry)
}

/// 设备无关 `ID2D1PathGeometry` 图标缓存池（绑定到 `SharedGraphics` 生命周期，冷态完整释放归零）
pub struct IconCache {
    geometries: RefCell<[Option<ID2D1PathGeometry>; LUCIDE_ICON_COUNT]>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            geometries: RefCell::new([const { None }; LUCIDE_ICON_COUNT]),
        }
    }

    pub fn clear(&self) {
        let mut slots = self.geometries.borrow_mut();
        for slot in slots.iter_mut() {
            *slot = None;
        }
    }

    pub fn get_or_build(
        &self,
        gfx: &SharedGraphics,
        icon: LucideIcon,
    ) -> Option<ID2D1PathGeometry> {
        let idx = icon as usize;
        if let Some(existing) = self.geometries.borrow()[idx].as_ref() {
            return Some(existing.clone());
        }
        let built = parse_svg_path_geometry(&gfx.d2d_factory, icon.path_data()).ok()?;
        self.geometries.borrow_mut()[idx] = Some(built.clone());
        Some(built)
    }

    /// 在指定 DIP 矩形 `(x, y, size, size)` 内渲染纯矢量 Lucide 图标（自动保持 24x24 等比缩放与圆头圆拐角）
    #[allow(clippy::too_many_arguments)]
    pub fn draw_icon(
        &self,
        gfx: &SharedGraphics,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        icon: LucideIcon,
        x: f32,
        y: f32,
        size: f32,
        color: D2D1_COLOR_F,
        stroke_width: f32,
        filled: bool,
    ) {
        let Some(geo) = self.get_or_build(gfx, icon) else {
            return;
        };
        let stroke_style: Option<ID2D1StrokeStyle> = gfx.get_or_create_round_stroke_style();
        let safe_size = clamp_finite_f32(size, 6.0, 256.0);
        let scale = safe_size / 24.0;
        let local_stroke = clamp_finite_f32(stroke_width, 0.8, 4.0);
        let transform = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: x,
            m32: y,
        };
        unsafe {
            let mut prev = Matrix3x2::default();
            rt.GetTransform(&mut prev);
            // 必须右乘 prev，保留父坐标系缩放与 DComp StaticSurface 图集 offset
            let combined = transform * prev;
            rt.SetTransform(&combined);
            brush.SetColor(&color);
            if filled {
                rt.FillGeometry(&geo, brush, None);
            }
            if let Some(ref style) = stroke_style {
                rt.DrawGeometry(&geo, brush, local_stroke, style);
            } else {
                rt.DrawGeometry(&geo, brush, local_stroke, None);
            }
            rt.SetTransform(&prev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    #[test]
    fn parses_all_26_lucide_icons_within_24x24_viewbox() {
        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let cache = IconCache::new();
        for icon in LucideIcon::ALL {
            let geo = cache
                .get_or_build(&gfx, icon)
                .unwrap_or_else(|| panic!("icon {:?} failed to build geometry", icon));
            let bounds = unsafe {
                geo.GetBounds(None)
                    .unwrap_or_else(|e| panic!("icon {:?} GetBounds failed: {e}", icon))
            };
            assert!(
                bounds.left >= -0.5
                    && bounds.top >= -0.5
                    && bounds.right <= 24.5
                    && bounds.bottom <= 24.5,
                "icon {:?} bounds out of 24x24 viewbox: {:?}",
                icon,
                bounds
            );
            assert!(
                (bounds.right - bounds.left) > 0.1 || (bounds.bottom - bounds.top) > 0.1,
                "icon {:?} produced empty geometry",
                icon
            );
        }
        let first = cache.get_or_build(&gfx, LucideIcon::Pin).unwrap();
        let second = cache.get_or_build(&gfx, LucideIcon::Pin).unwrap();
        assert_eq!(first.as_raw(), second.as_raw());
    }

    #[test]
    fn scanner_handles_adjacent_decimals_signs_and_arc_flags() {
        let mut sc = PathScanner::new("a2 2 0 0 1-1.11 1.79l-1.78.9");
        assert_eq!(sc.read_command(), Some(b'a'));
        assert_eq!(sc.read_number(), Some(2.0));
        assert_eq!(sc.read_number(), Some(2.0));
        assert_eq!(sc.read_number(), Some(0.0));
        assert_eq!(sc.read_flag(), Some(false));
        assert_eq!(sc.read_flag(), Some(true));
        assert!((sc.read_number().unwrap() - (-1.11)).abs() < 1e-4);
        assert!((sc.read_number().unwrap() - 1.79).abs() < 1e-4);
        assert_eq!(sc.read_command(), Some(b'l'));
        assert!((sc.read_number().unwrap() - (-1.78)).abs() < 1e-4);
        assert!((sc.read_number().unwrap() - 0.9).abs() < 1e-4);
    }

    #[test]
    fn svg_icon_preserves_parent_dcomp_atlas_transform() {
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1_RENDER_TARGET_USAGE_NONE,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            WICBitmapCacheOnDemand,
        };
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        };

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let cache = IconCache::new();
        let (cw, ch) = (200u32, 160u32);
        let (ox, oy) = (80u32, 64u32);
        let atlas_xf = Matrix3x2::translation(ox as f32, oy as f32);

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .expect("IWICImagingFactory");
            let bmp = wic
                .CreateBitmap(cw, ch, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand)
                .expect("CreateBitmap");
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };
            let wic_rt = gfx
                .d2d_factory
                .CreateWicBitmapRenderTarget(&bmp, &rt_props)
                .expect("CreateWicBitmapRenderTarget");
            let rt: ID2D1RenderTarget = wic_rt.cast().expect("cast RT");
            let brush = rt
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    },
                    None,
                )
                .expect("brush");
            rt.BeginDraw();
            rt.SetTransform(&atlas_xf);
            cache.draw_icon(
                &gfx,
                &rt,
                &brush,
                LucideIcon::Pin,
                8.0,
                8.0,
                24.0,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 0.2,
                    b: 0.2,
                    a: 1.0,
                },
                2.0,
                false,
            );
            rt.EndDraw(None, None).expect("EndDraw");

            let mut buf = vec![0u8; (cw * ch * 4) as usize];
            bmp.CopyPixels(std::ptr::null(), cw * 4, &mut buf)
                .expect("CopyPixels");
            let slot_px: usize = (oy..oy + 44)
                .flat_map(|y| (ox..ox + 44).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[((y * cw + x) * 4 + 3) as usize] > 16)
                .count();
            let orig_px: usize = (0..50)
                .flat_map(|y| (0..50).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[((y * cw + x) * 4 + 3) as usize] > 16)
                .count();
            assert!(slot_px > 20, "Lucide SVG 图标必须遵循父 DComp 图集偏移, actual={slot_px}");
            assert_eq!(orig_px, 0, "Lucide SVG 图标严禁抹除父变换向 (0,0) 泄漏");
        }
    }
}
