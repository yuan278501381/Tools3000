//! 贴图键盘快捷键策略分发、悬浮条三态停靠与安全悬停走廊算法 (`input_policy.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinInputController.cpp` 与 `main:src/capture/PinFloatingBarWindow.cpp`：
//! - 统一表驱动按键分发（`L`/`1`/`Shift+R` 均为逆旋 90°，`P` 置顶，`T`/`F4` 穿透，`M` 折叠，`B` 纯无边，`Tab` 切译图，`Space` 动图暂停/播放）；
//! - 悬浮工具栏三态切换（常规工具栏 / OCR 选字工坊 / 原位改字精调）与四向智能停靠；
//! - 四向安全悬停桥接走廊判定（`is_point_in_safe_hover_corridor`），消除鼠标从贴图划向悬浮条途经间隙时的闪烁隐藏。

use t3k_graphics::RectI;

use crate::constants::{PIN_MAX_OPACITY, PIN_MIN_OPACITY};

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

    // 5. 常规命令表（1:1 对齐 main:PinInputController.cpp kActionTable）
    if vk == VK_ESCAPE {
        d.action = PinShortcutAction::EscapeOrClose;
    } else if !ctrl && !shift && vk == VK_SPACE {
        d.action = PinShortcutAction::ToggleGifPlayback;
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
