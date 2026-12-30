//! 贴图键盘快捷键策略分发、悬浮条三态停靠与安全悬停走廊算法 (`input_policy.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinInputController.cpp` 与 `main:src/capture/PinFloatingBarWindow.cpp`：
//! - 统一表驱动按键分发（`L`/`1`/`Shift+R` 均为逆旋 90°，`P` 置顶，`T`/`F4` 穿透，`M` 折叠，`B` 纯无边，`Tab` 切译图，`Space` 动图暂停/播放）；
//! - 悬浮工具栏三态切换（常规工具栏 / OCR 选字工坊 / 原位改字精调）与四向智能停靠；
//! - 四向安全悬停桥接走廊判定（`is_point_in_safe_hover_corridor`），消除鼠标从贴图划向悬浮条途经间隙时的闪烁隐藏。

use t3k_capture_markup::PointI;
use t3k_graphics::RectI;

use crate::constants::{PIN_MAX_OPACITY, PIN_MIN_OPACITY};
use crate::policy::{PinBorderStyle, PinToolbarTriggerMode};

/// 贴图窗口键盘快捷键语义动作（1:1 对齐 `main:PinInputController.h::PinShortcutAction`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinShortcutAction {
    None,
    EscapeOrClose,
    ClosePin,
    EditMarkup,
    UndoPinMarkup,
    RedoPinMarkup,
    InvertColors,
    ToggleGrayscale,
    ToggleFold,
    ToggleClickThrough,
    ToggleAlwaysOnTop,
    ToggleBorderlessPure,
    ToggleGifPlayback,
    StartCropMode,
    PickPixelColor,
    RotateClockwise90,
    RotateCounterClockwise90,
    FlipHorizontal,
    FlipVertical,
    SetOpacity,
    AdjustOpacity,
    ResetScaleAndOpacity,
    ZoomIn,
    ZoomOut,
    Nudge,
    CopySelectedOrImage,
    CopyAllText,
    SelectAllText,
    PasteHistoryOrClipboard,
    HistoryPrev,
    HistoryNext,
    ExtractText,
    TranslateInPlace,
    ToggleTranslationOverlay,
    AnnotateSelectedHighlight,
    AnnotateSelectedWavy,
    AnnotateSelectedUnderline,
    SaveImage,
    AssignOrToggleGroup,
    RemoveFromGroup,
    AutoGroupUngrouped,
    FilterByGroup,
    ShowAllGroups,
}

/// 贴图键盘快捷键求解结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinShortcutDecision {
    pub action: PinShortcutAction,
    pub rotate_degrees: i32,
    pub opacity_value: f32,
    pub opacity_delta: f32,
    pub scale_factor: f32,
    pub fine_zoom: bool,
    pub nudge_dx: i32,
    pub nudge_dy: i32,
    pub group_index: i32,
    pub complementary_color_format: bool,
}

impl Default for PinShortcutDecision {
    fn default() -> Self {
        Self {
            action: PinShortcutAction::None,
            rotate_degrees: 0,
            opacity_value: 1.0,
            opacity_delta: 0.0,
            scale_factor: 1.0,
            fine_zoom: false,
            nudge_dx: 0,
            nudge_dy: 0,
            group_index: 0,
            complementary_color_format: false,
        }
    }
}

/// 1:1 对齐 `main:PinInputController::resolveKeyDown` 求解贴图快捷键。
pub fn resolve_pin_key_down(
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    has_active_text_context: bool,
) -> PinShortcutDecision {
    const VK_TAB: u16 = 0x09;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_SPACE: u16 = 0x20;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_DELETE: u16 = 0x2E;
    const VK_NUMPAD0: u16 = 0x60;
    const VK_NUMPAD1: u16 = 0x61;
    const VK_NUMPAD2: u16 = 0x62;
    const VK_NUMPAD3: u16 = 0x63;
    const VK_NUMPAD4: u16 = 0x64;
    const VK_NUMPAD5: u16 = 0x65;
    const VK_NUMPAD9: u16 = 0x69;
    const VK_ADD: u16 = 0x6B;
    const VK_SUBTRACT: u16 = 0x6D;
    const VK_F4: u16 = 0x73;
    const VK_OEM_PLUS: u16 = 0xBB;
    const VK_OEM_COMMA: u16 = 0xBC;
    const VK_OEM_MINUS: u16 = 0xBD;
    const VK_OEM_PERIOD: u16 = 0xBE;
    const VK_OEM_4: u16 = 0xDB; // '['
    const VK_OEM_6: u16 = 0xDD; // ']'

    let mut d = PinShortcutDecision::default();

    // 1. Ctrl/Alt + Left/Right -> 逆时针 / 顺时针 90°
    if (ctrl || alt) && vk == VK_LEFT {
        d.action = PinShortcutAction::RotateCounterClockwise90;
        d.rotate_degrees = -90;
        return d;
    }
    if (ctrl || alt) && vk == VK_RIGHT {
        d.action = PinShortcutAction::RotateClockwise90;
        d.rotate_degrees = 90;
        return d;
    }
    if alt && vk == VK_F4 {
        d.action = PinShortcutAction::ClosePin;
        return d;
    }

    // 1.1 Alt 组合：精细缩放 & 分组过滤
    if alt {
        if !ctrl {
            if vk == VK_OEM_PLUS || vk == VK_ADD || vk == b'=' as u16 {
                d.action = PinShortcutAction::ZoomIn;
                d.scale_factor = 1.01;
                d.fine_zoom = true;
                return d;
            }
            if vk == VK_OEM_MINUS || vk == VK_SUBTRACT || vk == b'-' as u16 {
                d.action = PinShortcutAction::ZoomOut;
                d.scale_factor = 0.99;
                d.fine_zoom = true;
                return d;
            }
        }
        if !ctrl && !shift {
            if vk == b'0' as u16 || vk == VK_NUMPAD0 {
                d.action = PinShortcutAction::ShowAllGroups;
                d.group_index = -1;
                return d;
            }
            if (b'1' as u16..=b'9' as u16).contains(&vk)
                || (VK_NUMPAD1..=VK_NUMPAD9).contains(&vk)
            {
                d.action = PinShortcutAction::FilterByGroup;
                d.group_index = if vk >= VK_NUMPAD1 {
                    (vk - VK_NUMPAD0) as i32
                } else {
                    (vk - b'0' as u16) as i32
                };
                return d;
            }
        }
        return d;
    }

    // 1.2 Ctrl 分组与批注撤销重做快捷键：Ctrl+Z/Y, Ctrl+1..9 归组, Ctrl+0 移出, Ctrl+Shift+G 一键编组
    if ctrl && !alt {
        if !shift && vk == b'Z' as u16 {
            d.action = PinShortcutAction::UndoPinMarkup;
            return d;
        }
        if (shift && vk == b'Z' as u16) || (!shift && vk == b'Y' as u16) {
            d.action = PinShortcutAction::RedoPinMarkup;
            return d;
        }
        if shift && vk == b'G' as u16 {
            d.action = PinShortcutAction::AutoGroupUngrouped;
            return d;
        }
        if !shift && (vk == b'0' as u16 || vk == VK_NUMPAD0) {
            d.action = PinShortcutAction::RemoveFromGroup;
            d.group_index = 0;
            return d;
        }
        if !shift
            && ((b'1' as u16..=b'9' as u16).contains(&vk)
                || (VK_NUMPAD1..=VK_NUMPAD9).contains(&vk))
        {
            d.action = PinShortcutAction::AssignOrToggleGroup;
            d.group_index = if vk >= VK_NUMPAD1 {
                (vk - VK_NUMPAD0) as i32
            } else {
                (vk - b'0' as u16) as i32
            };
            return d;
        }
    }

    // 1.5 文字划选模式或已有选中文字块时：单键 H / W / U 施加荧光笔 / 波浪线 / 直线，并保护 B / R / L 免受误触破坏
    if has_active_text_context {
        if !ctrl && !shift && !alt {
            if vk == b'H' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedHighlight;
                return d;
            }
            if vk == b'W' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedWavy;
                return d;
            }
            if vk == b'U' as u16 {
                d.action = PinShortcutAction::AnnotateSelectedUnderline;
                return d;
            }
            if vk == b'B' as u16 {
                return d;
            }
        }
        if vk == b'R' as u16 || (!ctrl && vk == b'L' as u16) {
            return d;
        }
    }

    // 2. R / Shift+R -> 旋转 90°
    if vk == b'R' as u16 {
        d.action = if shift {
            PinShortcutAction::RotateCounterClockwise90
        } else {
            PinShortcutAction::RotateClockwise90
        };
        d.rotate_degrees = if shift { -90 } else { 90 };
        return d;
    }

    // 3. 5~9 -> 快速设置不透明度 50%~90%
    if !ctrl
        && !shift
        && ((b'5' as u16..=b'9' as u16).contains(&vk)
            || (VK_NUMPAD5..=VK_NUMPAD9).contains(&vk))
    {
        let digit = if vk >= VK_NUMPAD5 {
            (vk - VK_NUMPAD0) as f32
        } else {
            (vk - b'0' as u16) as f32
        };
        d.action = PinShortcutAction::SetOpacity;
        d.opacity_value = (digit / 10.0).clamp(PIN_MIN_OPACITY, PIN_MAX_OPACITY);
        return d;
    }

    // 4. 方向键 / WASD -> 1px / Shift 10px 精准微调
    if !ctrl
        && (vk == VK_LEFT
            || vk == VK_RIGHT
            || vk == VK_UP
            || vk == VK_DOWN
            || vk == b'W' as u16
            || vk == b'A' as u16
            || vk == b'S' as u16
            || vk == b'D' as u16)
    {
        let step = if shift { 10 } else { 1 };
        d.action = PinShortcutAction::Nudge;
        if vk == VK_LEFT || vk == b'A' as u16 {
            d.nudge_dx = -step;
        } else if vk == VK_RIGHT || vk == b'D' as u16 {
            d.nudge_dx = step;
        } else if vk == VK_UP || vk == b'W' as u16 {
            d.nudge_dy = -step;
        } else {
            d.nudge_dy = step;
        }
        return d;
    }

    // 5. 常规命令表（1:1 对齐 main:PinInputController.cpp kActionTable + PinWindowInput.cpp K/C 快捷键）
    if vk == VK_ESCAPE {
        d.action = PinShortcutAction::EscapeOrClose;
    } else if !ctrl && !shift && vk == VK_SPACE {
        d.action = PinShortcutAction::ToggleGifPlayback;
    } else if !ctrl && !shift && vk == b'K' as u16 {
        d.action = PinShortcutAction::StartCropMode;
    } else if !ctrl && !has_active_text_context && vk == b'C' as u16 {
        d.action = PinShortcutAction::PickPixelColor;
        d.complementary_color_format = shift;
    } else if (ctrl && !shift && vk == b'W' as u16) || (!ctrl && !shift && vk == VK_DELETE) {
        d.action = PinShortcutAction::ClosePin;
    } else if !ctrl && vk == b'E' as u16 {
        d.action = PinShortcutAction::EditMarkup;
    } else if !ctrl && vk == b'I' as u16 {
        d.action = PinShortcutAction::InvertColors;
    } else if !ctrl && vk == b'G' as u16 {
        d.action = PinShortcutAction::ToggleGrayscale;
    } else if !ctrl && vk == b'M' as u16 {
        d.action = PinShortcutAction::ToggleFold;
    } else if (!ctrl && !shift && vk == b'T' as u16) || (!ctrl && !shift && vk == VK_F4) {
        d.action = PinShortcutAction::ToggleClickThrough;
    } else if !shift && vk == b'P' as u16 {
        d.action = PinShortcutAction::ToggleAlwaysOnTop;
    } else if !ctrl && !shift && vk == b'B' as u16 {
        d.action = PinShortcutAction::ToggleBorderlessPure;
    } else if !ctrl && (vk == b'L' as u16 || (!shift && (vk == b'1' as u16 || vk == VK_NUMPAD1))) {
        d.action = PinShortcutAction::RotateCounterClockwise90;
        d.rotate_degrees = -90;
    } else if !ctrl && !shift && (vk == b'2' as u16 || vk == VK_NUMPAD2) {
        d.action = PinShortcutAction::RotateClockwise90;
        d.rotate_degrees = 90;
    } else if !ctrl && (vk == b'H' as u16 || (!shift && (vk == b'3' as u16 || vk == VK_NUMPAD3))) {
        d.action = PinShortcutAction::FlipHorizontal;
    } else if !ctrl && (vk == b'V' as u16 || (!shift && (vk == b'4' as u16 || vk == VK_NUMPAD4))) {
        d.action = PinShortcutAction::FlipVertical;
    } else if ctrl && !shift && vk == b'V' as u16 {
        d.action = PinShortcutAction::PasteHistoryOrClipboard;
    } else if ctrl && !shift && vk == b'A' as u16 {
        d.action = PinShortcutAction::SelectAllText;
    } else if ctrl && shift && vk == b'C' as u16 {
        d.action = PinShortcutAction::CopyAllText;
    } else if ctrl && !shift && vk == b'C' as u16 {
        d.action = PinShortcutAction::CopySelectedOrImage;
    } else if ctrl && shift && vk == b'T' as u16 {
        d.action = PinShortcutAction::TranslateInPlace;
    } else if ctrl && !shift && vk == b'T' as u16 {
        d.action = PinShortcutAction::ExtractText;
    } else if !ctrl && !shift && vk == VK_TAB {
        d.action = PinShortcutAction::ToggleTranslationOverlay;
    } else if ctrl && vk == b'S' as u16 {
        d.action = PinShortcutAction::SaveImage;
    } else if vk == VK_OEM_PLUS || vk == VK_ADD || vk == b'=' as u16 {
        d.action = PinShortcutAction::ZoomIn;
        d.scale_factor = 1.1;
    } else if vk == VK_OEM_MINUS || vk == VK_SUBTRACT || vk == b'-' as u16 {
        d.action = PinShortcutAction::ZoomOut;
        d.scale_factor = 0.9;
    } else if vk == VK_OEM_4 {
        d.action = PinShortcutAction::AdjustOpacity;
        d.opacity_delta = -0.10;
    } else if vk == VK_OEM_6 {
        d.action = PinShortcutAction::AdjustOpacity;
        d.opacity_delta = 0.10;
    } else if !ctrl && (vk == b'0' as u16 || vk == VK_NUMPAD0) {
        d.action = PinShortcutAction::ResetScaleAndOpacity;
    } else if !ctrl && vk == VK_OEM_COMMA {
        d.action = PinShortcutAction::HistoryPrev;
    } else if !ctrl && vk == VK_OEM_PERIOD {
        d.action = PinShortcutAction::HistoryNext;
    }

    d
}

// ── 悬浮工具栏三态与四向安全桥接走廊算法 (1:1 复刻 PinFloatingBarWindow.cpp) ───

/// 贴图悬浮操作条四态枚举（1:1 对齐 `main:PinFloatingBarWindow.h`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PinFloatingBarKind {
    #[default]
    HoverToolbar,
    SelectedTextWorkshop,
    TextReplaceControls,
    InlineAnnotationToolbar,
}

/// 贴图悬浮操作条四向停靠方位。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PinFloatingBarDockSide {
    #[default]
    Above,
    Below,
    RightOutside,
    LeftOutside,
    InsideTop,
}

/// 悬浮工具栏四向智能避让停靠求解结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinFloatingBarDockResult {
    pub bar_rect: RectI,
    pub side: PinFloatingBarDockSide,
}

/// 1:1 复刻 `PinFloatingBarWindow::computeDockedPlacement`：
/// 按 `Above -> Below -> RightOutside -> LeftOutside -> InsideTop` 四向智能停靠。
pub fn compute_floating_bar_dock_rect(
    pin_rect: RectI,
    bar_w: i32,
    bar_h: i32,
    dpi_scale: f32,
    work_area: RectI,
    prefer_above: bool,
) -> PinFloatingBarDockResult {
    let s = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let gap = (8.0 * s).round() as i32;
    let margin = (4.0 * s).round() as i32;
    let safe_w = bar_w.max(1);
    let safe_h = bar_h.max(1);
    let min_x = work_area.left + margin;
    let max_x = (work_area.right - safe_w - margin).max(min_x);
    let min_y = work_area.top + margin;
    let max_y = (work_area.bottom - safe_h - margin).max(min_y);

    let centered_x = (pin_rect.left + (pin_rect.width() - safe_w) / 2).clamp(min_x, max_x);
    let above_y = pin_rect.top - safe_h - gap;
    let below_y = pin_rect.bottom + gap;

    let try_above = || {
        (above_y >= min_y).then_some(PinFloatingBarDockResult {
            bar_rect: RectI::from_xywh(centered_x, above_y, safe_w, safe_h),
            side: PinFloatingBarDockSide::Above,
        })
    };
    let try_below = || {
        (below_y + safe_h <= work_area.bottom - margin).then_some(PinFloatingBarDockResult {
            bar_rect: RectI::from_xywh(centered_x, below_y, safe_w, safe_h),
            side: PinFloatingBarDockSide::Below,
        })
    };

    if prefer_above {
        if let Some(r) = try_above() {
            return r;
        }
        if let Some(r) = try_below() {
            return r;
        }
    } else {
        if let Some(r) = try_below() {
            return r;
        }
        if let Some(r) = try_above() {
            return r;
        }
    }

    // 超长竖图上下均顶满时，优先停靠贴图右侧/左侧外沿
    let side_y = (pin_rect.top + margin).clamp(min_y, max_y);
    let right_x = pin_rect.right + gap;
    if right_x + safe_w <= work_area.right - margin {
        return PinFloatingBarDockResult {
            bar_rect: RectI::from_xywh(right_x, side_y, safe_w, safe_h),
            side: PinFloatingBarDockSide::RightOutside,
        };
    }
    let left_x = pin_rect.left - safe_w - gap;
    if left_x >= min_x {
        return PinFloatingBarDockResult {
            bar_rect: RectI::from_xywh(left_x, side_y, safe_w, safe_h),
            side: PinFloatingBarDockSide::LeftOutside,
        };
    }

    // 真·全屏巨图兜底：内嵌顶部安全边距
    PinFloatingBarDockResult {
        bar_rect: RectI::from_xywh(centered_x, (pin_rect.top + gap).clamp(min_y, max_y), safe_w, safe_h),
        side: PinFloatingBarDockSide::InsideTop,
    }
}

/// 1:1 复刻 `PinFloatingBarWindow::isPointInSafeHoverCorridor`：
/// 判断光标是否处于「贴图本体 + 悬浮条外扩容差 + Tooltip 气泡 + 贴图与悬浮条之间的桥接走廊」安全区内。
pub fn is_point_in_safe_hover_corridor(
    pin_rect: RectI,
    panel_rect: RectI,
    tooltip_rect: Option<RectI>,
    cursor: (i32, i32),
    dpi_scale: f32,
) -> bool {
    let s = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let (px, py) = cursor;
    let in_rect = |r: RectI, pad: i32| -> bool {
        r.right > r.left
            && r.bottom > r.top
            && px >= r.left - pad
            && px <= r.right + pad
            && py >= r.top - pad
            && py <= r.bottom + pad
    };

    let pin_pad = (4.0 * s).round() as i32;
    let panel_pad = (10.0 * s).round() as i32;
    if in_rect(pin_rect, pin_pad) || in_rect(panel_rect, panel_pad) {
        return true;
    }
    if let Some(tip) = tooltip_rect
        && in_rect(tip, (6.0 * s).round() as i32)
    {
        return true;
    }

    // 计算贴图与悬浮条之间的无闪烁桥接走廊矩形（支持上下左右四个停靠方向）
    let bridge_pad = (12.0 * s).round() as i32;
    if panel_rect.bottom <= pin_rect.top {
        // Above：纵向覆盖 [panel.top, pin.top]，横向取两者并集包络
        let bl = pin_rect.left.min(panel_rect.left) - bridge_pad;
        let br = pin_rect.right.max(panel_rect.right) + bridge_pad;
        if px >= bl && px <= br && py >= panel_rect.top - bridge_pad && py <= pin_rect.top + pin_pad
        {
            return true;
        }
    } else if panel_rect.top >= pin_rect.bottom {
        // Below
        let bl = pin_rect.left.min(panel_rect.left) - bridge_pad;
        let br = pin_rect.right.max(panel_rect.right) + bridge_pad;
        if px >= bl
            && px <= br
            && py >= pin_rect.bottom - pin_pad
            && py <= panel_rect.bottom + bridge_pad
        {
            return true;
        }
    } else if panel_rect.left >= pin_rect.right {
        // RightOutside
        let bt = pin_rect.top.min(panel_rect.top) - bridge_pad;
        let bb = pin_rect.bottom.max(panel_rect.bottom) + bridge_pad;
        if px >= pin_rect.right - pin_pad
            && px <= panel_rect.right + bridge_pad
            && py >= bt
            && py <= bb
        {
            return true;
        }
    } else if panel_rect.right <= pin_rect.left {
        // LeftOutside
        let bt = pin_rect.top.min(panel_rect.top) - bridge_pad;
        let bb = pin_rect.bottom.max(panel_rect.bottom) + bridge_pad;
        if px >= panel_rect.left - bridge_pad
            && px <= pin_rect.left + pin_pad
            && py >= bt
            && py <= bb
        {
            return true;
        }
    }
    false
}

// ── 8 向边缘/角点等比拖拽缩放引擎 (1:1 复刻 main:PinInputController.cpp) ─────────

pub const PIN_RESIZE_MIN_SCALE: f32 = 0.1;
pub const PIN_RESIZE_MAX_SCALE: f32 = 5.0;
pub const PIN_RESIZE_MAX_WINDOW_DIM: i32 = 32_000;
pub const PIN_RESIZE_GRIP_WIDTH_DIP: f32 = 5.0;
pub const PIN_RIGHT_DRAG_OUT_MIN_PX: f32 = 6.0;
pub const PIN_RIGHT_DRAG_OUT_BASE_DIP: f32 = 6.0;

/// 8 向边缘缩放对应光标形态（映射 Win32 `IDC_SIZEWE` / `IDC_SIZENS` / `IDC_SIZENWSE` / `IDC_SIZENESW`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinResizeCursorKind {
    SizeWE,
    SizeNS,
    SizeNWSE,
    SizeNESW,
}

/// 8 向边缘/角点等比缩放会话快照（1:1 复刻 `main:PinResizeDrag`）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PinResizeDrag {
    /// X 轴方向：`-1` 左边、`+1` 右边、`0` 无水平缩放。
    pub dir_x: i32,
    /// Y 轴方向：`-1` 顶边、`+1` 底边、`0` 无垂直缩放。
    pub dir_y: i32,
    pub press_screen: PointI,
    pub anchor_screen: PointI,
    pub start_scale: f32,
    pub has_resized: bool,
}

impl PinResizeDrag {
    #[inline]
    pub const fn is_active(&self) -> bool {
        self.dir_x != 0 || self.dir_y != 0
    }

    /// 反向锚点比例（拖右下角时锚定左上 `(0, 0)`，拖左边时锚定右侧中点 `(1, 0.5)`）。
    #[inline]
    pub fn anchor_fraction(&self) -> (f32, f32) {
        ((1 - self.dir_x) as f32 * 0.5, (1 - self.dir_y) as f32 * 0.5)
    }

    /// 映射至 4 种 Win32 双向缩放光标。
    #[inline]
    pub const fn cursor_kind(&self) -> PinResizeCursorKind {
        if self.dir_y == 0 {
            PinResizeCursorKind::SizeWE
        } else if self.dir_x == 0 {
            PinResizeCursorKind::SizeNS
        } else if self.dir_x == self.dir_y {
            PinResizeCursorKind::SizeNWSE
        } else {
            PinResizeCursorKind::SizeNESW
        }
    }

    /// 按对角线/单轴投影求解目标等比缩放倍率（1:1 对齐 `main:PinResizeDrag::scaleAt`）。
    pub fn scale_at(&self, screen_pt: PointI, image_w: i32, image_h: i32) -> f32 {
        if !self.is_active() || image_w <= 0 || image_h <= 0 {
            return self.start_scale;
        }
        let axis_x = (image_w as f64) * (self.dir_x as f64);
        let axis_y = (image_h as f64) * (self.dir_y as f64);
        let denom = axis_x * axis_x + axis_y * axis_y;
        if denom <= 0.0 {
            return self.start_scale;
        }
        let dx = (screen_pt.x - self.press_screen.x) as f64;
        let dy = (screen_pt.y - self.press_screen.y) as f64;
        let scale = (self.start_scale as f64) + (dx * axis_x + dy * axis_y) / denom;
        let max_dim = image_w.max(image_h).max(1) as f64;
        let max_scale = (PIN_RESIZE_MAX_SCALE as f64)
            .min((PIN_RESIZE_MAX_WINDOW_DIM as f64) / max_dim);
        let min_scale = (PIN_RESIZE_MIN_SCALE as f64).min(max_scale);
        scale.clamp(min_scale, max_scale) as f32
    }

    /// 根据目标等比缩放倍率与反向锚点计算稳定零抖动的新贴图屏幕矩形。
    pub fn compute_resized_rect(&self, scale: f32, image_w: i32, image_h: i32) -> RectI {
        let safe_w = ((image_w.max(1) as f64) * (scale as f64))
            .round()
            .max(16.0) as i32;
        let safe_h = ((image_h.max(1) as f64) * (scale as f64))
            .round()
            .max(16.0) as i32;
        let (ax, ay) = self.anchor_fraction();
        let left = ((self.anchor_screen.x as f64) - (safe_w as f64) * (ax as f64)).round() as i32;
        let top = ((self.anchor_screen.y as f64) - (safe_h as f64) * (ay as f64)).round() as i32;
        RectI::from_xywh(left, top, safe_w, safe_h)
    }
}

/// 1:1 复刻 `main:PinInputController::hitTestResize`：
/// 5 DIP 收紧热区且不超过对应边长 1/5，兼顾 8 向精准命中与矮窄文字条不误触缩放。
pub fn hit_test_pin_resize(
    window_rect: RectI,
    screen_pt: PointI,
    dpi_scale: f32,
    current_scale: f32,
) -> PinResizeDrag {
    if screen_pt.x < window_rect.left
        || screen_pt.x >= window_rect.right
        || screen_pt.y < window_rect.top
        || screen_pt.y >= window_rect.bottom
    {
        return PinResizeDrag::default();
    }
    let width = window_rect.width().max(1);
    let height = window_rect.height().max(1);
    let safe_dpi = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let grip = (PIN_RESIZE_GRIP_WIDTH_DIP * safe_dpi).round().max(1.0) as i32;
    let edge = |offset: i32, extent: i32| -> i32 {
        let band = (extent / 5).clamp(1, grip);
        if offset < band {
            -1
        } else if offset >= extent - band {
            1
        } else {
            0
        }
    };
    let dir_x = edge(screen_pt.x - window_rect.left, width);
    let dir_y = edge(screen_pt.y - window_rect.top, height);
    if dir_x == 0 && dir_y == 0 {
        return PinResizeDrag::default();
    }
    let mut drag = PinResizeDrag {
        dir_x,
        dir_y,
        press_screen: screen_pt,
        anchor_screen: PointI::new(0, 0),
        start_scale: current_scale.clamp(PIN_RESIZE_MIN_SCALE, PIN_RESIZE_MAX_SCALE),
        has_resized: false,
    };
    let (ax, ay) = drag.anchor_fraction();
    drag.anchor_screen = PointI::new(
        window_rect.left + ((width as f32) * ax).round() as i32,
        window_rect.top + ((height as f32) * ay).round() as i32,
    );
    drag
}

// ── Live Text 智能文字划选 vs 移窗策略 + Click 悬浮栏切换 + 右键拖出阈值 ────────

/// 贴图常规鼠标指针形态（映射到 `IDC_SIZEALL` / `IDC_HAND` / `IDC_IBEAM`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinCursorKind {
    MoveWindow,
    HandButton,
    TextBeam,
}

/// 贴图左键按下智能分流决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinLeftPressMode {
    PressInteractiveButton,
    StartLiveTextSelection,
    StartWindowDrag,
}

/// Live Text 输入命中快照（1:1 对齐 `main:PinLiveTextState`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinLiveTextState {
    pub is_folded: bool,
    pub is_dragging: bool,
    pub is_selecting_text: bool,
    pub hover_interactive_button: bool,
    pub alt_held: bool,
    pub text_selection_mode: bool,
    pub live_text_enabled: bool,
    pub ocr_ready: bool,
    pub hit_text_block: bool,
    pub is_text_card: bool,
    pub space_held: bool,
    pub drag_first_mode: bool,
}

/// 1:1 复刻 `main:PinInputController::resolveCursorKind`。
pub const fn resolve_pin_cursor_kind(state: &PinLiveTextState) -> PinCursorKind {
    if state.is_folded || state.is_dragging {
        return PinCursorKind::MoveWindow;
    }
    if state.hover_interactive_button {
        return PinCursorKind::HandButton;
    }
    if state.space_held && !state.is_selecting_text {
        return PinCursorKind::MoveWindow;
    }
    if state.alt_held || state.is_selecting_text || (state.text_selection_mode && !state.ocr_ready)
    {
        return PinCursorKind::TextBeam;
    }
    if state.is_text_card || state.drag_first_mode {
        if state.text_selection_mode && state.ocr_ready && state.hit_text_block {
            return PinCursorKind::TextBeam;
        }
        return PinCursorKind::MoveWindow;
    }
    if (state.live_text_enabled || state.text_selection_mode)
        && state.ocr_ready
        && state.hit_text_block
    {
        return PinCursorKind::TextBeam;
    }
    PinCursorKind::MoveWindow
}

/// 1:1 复刻 `main:PinInputController::resolveLeftPressMode`。
pub const fn resolve_pin_left_press_mode(
    state: &PinLiveTextState,
    hit_interactive_button: bool,
) -> PinLeftPressMode {
    if !state.is_folded && hit_interactive_button {
        return PinLeftPressMode::PressInteractiveButton;
    }
    if !state.is_folded {
        if state.space_held {
            return PinLeftPressMode::StartWindowDrag;
        }
        if state.alt_held {
            return PinLeftPressMode::StartLiveTextSelection;
        }
        if state.is_text_card || state.drag_first_mode {
            if state.text_selection_mode && state.ocr_ready && state.hit_text_block {
                return PinLeftPressMode::StartLiveTextSelection;
            }
            return PinLeftPressMode::StartWindowDrag;
        }
        if (state.live_text_enabled || state.text_selection_mode)
            && state.ocr_ready
            && state.hit_text_block
        {
            return PinLeftPressMode::StartLiveTextSelection;
        }
    }
    PinLeftPressMode::StartWindowDrag
}

/// Click 模式下单击贴图空白画布松手动作枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinCanvasClickReleaseAction {
    None,
    ToggleClickToolbar,
}

/// Click 模式单击松手裁决输入。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinCanvasClickReleaseInput {
    pub trigger_mode: PinToolbarTriggerMode,
    pub is_folded: bool,
    pub is_crop_mode: bool,
    pub is_editing_text_replace: bool,
    pub moved_beyond_threshold: bool,
    pub was_resizing: bool,
    pub hit_interactive_button: bool,
    pub had_selection_on_press: bool,
    pub has_text_selection_now: bool,
}

/// 1:1 复刻 `main:resolvePinCanvasClickRelease`：
/// 在 Click 模式下，非折叠/非裁剪/非拖拽/非划选的干净单击双向切换悬浮工具栏显隐。
pub const fn resolve_pin_canvas_click_release(
    input: PinCanvasClickReleaseInput,
) -> PinCanvasClickReleaseAction {
    if !matches!(input.trigger_mode, PinToolbarTriggerMode::Click)
        || input.is_folded
        || input.is_crop_mode
        || input.is_editing_text_replace
        || input.moved_beyond_threshold
        || input.was_resizing
        || input.hit_interactive_button
        || input.had_selection_on_press
        || input.has_text_selection_now
    {
        return PinCanvasClickReleaseAction::None;
    }
    PinCanvasClickReleaseAction::ToggleClickToolbar
}

/// 计算右键/Ctrl+左键拖出文件的欧氏距离阈值（最小 6px，高 DPI 等比缩放）。
#[inline]
pub fn compute_right_drag_out_threshold_px(dpi_scale: f32) -> f32 {
    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    PIN_RIGHT_DRAG_OUT_MIN_PX.max(PIN_RIGHT_DRAG_OUT_BASE_DIP * s)
}

/// 判定右键/Ctrl+左键拖拽位移是否已超过启动 OLE 文件拖出的阈值。
#[inline]
pub fn has_exceeded_right_drag_out_threshold(
    down_screen: PointI,
    cur_screen: PointI,
    dpi_scale: f32,
) -> bool {
    let dx = (cur_screen.x - down_screen.x) as f32;
    let dy = (cur_screen.y - down_screen.y) as f32;
    let threshold = compute_right_drag_out_threshold_px(dpi_scale);
    dx * dx + dy * dy >= threshold * threshold
}

/// 贴图本体与 `PinBorderChromeWindow` 同心圆角几何计算（SSOT）：
/// - 折叠态：`10.0 * dpi_scale`（与胶囊卡片一致）；
/// - 展开纯无边无影态（`B` 键关闭边框与阴影，或 `PinBorderStyle::None` 且非穿透态）：`0.0`（完整保留直角像素）；
/// - 展开有边框或柔影态：与外围 `PinBorderChromeWindow` 严格同心贴合，消灭 0px 死硬直角漏角！
#[allow(clippy::too_many_arguments)]
pub fn compute_pin_effective_corner_radius_px(
    collapsed: bool,
    show_border: bool,
    show_shadow: bool,
    border_style: PinBorderStyle,
    click_through: bool,
    dpi_scale: f32,
    win_w: i32,
    win_h: i32,
) -> f32 {
    let s = if dpi_scale.is_finite() {
        dpi_scale.clamp(1.0, 4.0)
    } else {
        1.0
    };
    let min_side = win_w.min(win_h).max(1) as f32;
    if collapsed {
        return (10.0 * s).min(min_side * 0.45);
    }
    let has_chrome =
        click_through || show_shadow || (show_border && border_style != PinBorderStyle::None);
    if !has_chrome {
        return 0.0;
    }
    (7.5 * s).clamp(4.0, (min_side * 0.25).max(4.0))
}
