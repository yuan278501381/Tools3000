// ─────────────────────────────────────────────────────────────────────────────
// pin_drag_out.rs — GitHub Issue #561-B 零手势冲突三入口「拖出贴图」纯领域路由与资格校验
//
// 核心交互契约（100% 零鼠标手势冲突、0 延迟右键菜单、原有左键粘贴拖放 0 破坏）:
//   - 入口 1: 悬浮操作条「贴图」图标左键按住拖动 >= 6px -> 拖出贴图
//             （点击未达阈值松手保持原地一键贴图）
//   - 入口 2: 任意可贴图卡片中键按住拖动 >= 7px -> 拖出贴图
//   - 入口 3: 任意可贴图卡片 Alt + 左键按住拖动 >= 7px -> 拖出贴图
//             （未按 Alt 的普通左键拖动 100% 保留原有原生粘贴拖放）
//   - 支持类型: image / text / color / 单张本地图片文件（拒绝 UNC 与非图片扩展名）
//   - 阻断边界: 多选模式 / 已勾选条目 / 回收站模式 / 编辑中状态 / 置顶排序拖拽态自动不触发
// ─────────────────────────────────────────────────────────────────────────────

use crate::domain::is_screen_pinnable_kind;
use crate::protocol::ClipboardItemDto;

/// 入口 1（悬浮操作条「贴图」图标）起拖距离阈值（逻辑像素）
pub const INLINE_PIN_DRAG_THRESHOLD_PX: f32 = 6.0;
/// 入口 2（中键）与入口 3（Alt+左键）起拖距离阈值（逻辑像素）
pub const CARD_PIN_DRAG_THRESHOLD_PX: f32 = 7.0;
/// 双击防误触冷却窗口（毫秒，与原有左键粘贴拖拽一致）
pub const DOUBLE_CLICK_DRAG_GUARD_MS: u64 = 380;

/// 三入口拖出贴图触发源（C ABI 跨语言稳定数值）
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinDragTrigger {
    InlinePinButton = 1,
    CardMiddleButton = 2,
    CardAltLeft = 3,
}

impl PinDragTrigger {
    #[inline]
    pub const fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(Self::InlinePinButton),
            2 => Some(Self::CardMiddleButton),
            3 => Some(Self::CardAltLeft),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    #[inline]
    pub const fn threshold_px(self) -> f32 {
        match self {
            Self::InlinePinButton => INLINE_PIN_DRAG_THRESHOLD_PX,
            Self::CardMiddleButton | Self::CardAltLeft => CARD_PIN_DRAG_THRESHOLD_PX,
        }
    }

    /// 是否使用鼠标中键作为起拖保持键（false 表示主键 VK_LBUTTON / 左手模式自动映射）
    #[inline]
    pub const fn uses_middle_button(self) -> bool {
        matches!(self, Self::CardMiddleButton)
    }
}

/// 左键拖动卡片时的路由决策（纯函数，保证未按 Alt 时 100% 走原有粘贴拖放）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardLeftDragRoute {
    NativePasteDrag,
    PinDragOut,
    Ignore,
}

/// 判定单个文件路径字符串是否为受支持的本地图片文件（拦截 UNC 网络路径与空路径）
pub fn is_supported_local_image_path(path: &str) -> bool {
    let trimmed = path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        let lower = trimmed.to_ascii_lowercase();
        if !lower.starts_with(r"\\?\") || lower.starts_with(r"\\?\unc\") {
            return false;
        }
    }
    let ext = match trimmed.rsplit('.').next() {
        Some(e) if e.len() < trimmed.len() && !e.contains('\\') && !e.contains('/') => e,
        _ => return false,
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff" | "ico"
    )
}

/// 判定 `"files"` 类型条目是否为「单张本地图片文件」
pub fn is_single_local_image_file_item(item: &ClipboardItemDto) -> bool {
    if item.kind != "files" {
        return false;
    }
    if item.line_count > 1 {
        return false;
    }
    let raw = item
        .text
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(item.preview.as_str());
    let mut non_empty = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let Some(first) = non_empty.next() else {
        return false;
    };
    if non_empty.next().is_some() {
        return false;
    }
    is_supported_local_image_path(first)
}

/// 统一判定剪贴板条目是否支持「贴图到屏幕」与「拖出贴图」（单一事实源）：
/// 支持图片 (`image`)、文本 (`text`)、颜色 (`color`) 以及单张本地图片文件 (`files`)。
pub fn is_item_screen_pinnable(item: &ClipboardItemDto) -> bool {
    is_screen_pinnable_kind(&item.kind) || is_single_local_image_file_item(item)
}

/// 纯函数：依据修饰键与可贴图性决定卡片左键拖动的路由目标
#[inline]
pub const fn route_card_left_drag(
    alt_down: bool,
    ctrl_down: bool,
    win_down: bool,
    item_pinnable: bool,
) -> CardLeftDragRoute {
    if alt_down && !ctrl_down && !win_down {
        if item_pinnable {
            CardLeftDragRoute::PinDragOut
        } else {
            CardLeftDragRoute::Ignore
        }
    } else {
        CardLeftDragRoute::NativePasteDrag
    }
}

/// 纯函数：校验三入口拖出贴图的前置 UI 状态与条目资格
#[derive(Debug, Clone, Copy, Default)]
pub struct PinDragEligibility {
    pub trigger: Option<PinDragTrigger>,
    pub item_pinnable: bool,
    pub trash_mode: bool,
    pub multi_select_mode: bool,
    pub has_checked_items: bool,
    pub editing_active: bool,
    pub already_dragging: bool,
    pub pin_reorder_dragging: bool,
    pub within_double_click_guard: bool,
}

#[inline]
pub const fn evaluate_pin_drag_eligibility(input: PinDragEligibility) -> bool {
    let Some(trigger) = input.trigger else {
        return false;
    };
    if !input.item_pinnable
        || input.trash_mode
        || input.multi_select_mode
        || input.has_checked_items
        || input.editing_active
        || input.already_dragging
        || input.pin_reorder_dragging
    {
        return false;
    }
    if matches!(trigger, PinDragTrigger::CardAltLeft) && input.within_double_click_guard {
        return false;
    }
    true
}

/// 纯函数：判断拖拽欧氏位移是否达到对应入口的像素阈值
#[inline]
pub fn meets_pin_drag_threshold(trigger: PinDragTrigger, dx_px: f32, dy_px: f32) -> bool {
    if !dx_px.is_finite() || !dy_px.is_finite() {
        return false;
    }
    let threshold = trigger.threshold_px();
    dx_px * dx_px + dy_px * dy_px >= threshold * threshold
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_item(
        kind: &str,
        preview: &str,
        text: Option<&str>,
        line_count: u64,
    ) -> ClipboardItemDto {
        ClipboardItemDto {
            id: 42,
            kind: kind.to_string(),
            preview: preview.to_string(),
            text: text.map(str::to_string),
            line_count,
            ..Default::default()
        }
    }

    #[test]
    fn three_triggers_thresholds_and_button_mapping() {
        assert_eq!(
            PinDragTrigger::from_code(1),
            Some(PinDragTrigger::InlinePinButton)
        );
        assert_eq!(
            PinDragTrigger::from_code(2),
            Some(PinDragTrigger::CardMiddleButton)
        );
        assert_eq!(
            PinDragTrigger::from_code(3),
            Some(PinDragTrigger::CardAltLeft)
        );
        assert_eq!(PinDragTrigger::from_code(0), None);
        assert_eq!(PinDragTrigger::from_code(99), None);

        assert!(!meets_pin_drag_threshold(
            PinDragTrigger::InlinePinButton,
            5.9,
            0.0
        ));
        assert!(meets_pin_drag_threshold(
            PinDragTrigger::InlinePinButton,
            6.0,
            0.0
        ));
        assert!(meets_pin_drag_threshold(
            PinDragTrigger::InlinePinButton,
            4.3,
            4.3
        ));
        assert!(!PinDragTrigger::InlinePinButton.uses_middle_button());

        assert!(!meets_pin_drag_threshold(
            PinDragTrigger::CardMiddleButton,
            6.9,
            0.0
        ));
        assert!(meets_pin_drag_threshold(
            PinDragTrigger::CardMiddleButton,
            7.0,
            0.0
        ));
        assert!(PinDragTrigger::CardMiddleButton.uses_middle_button());
        assert!(!meets_pin_drag_threshold(
            PinDragTrigger::CardAltLeft,
            4.0,
            5.0
        ));
        assert!(meets_pin_drag_threshold(
            PinDragTrigger::CardAltLeft,
            5.0,
            5.0
        ));
        assert!(!PinDragTrigger::CardAltLeft.uses_middle_button());
        assert!(!meets_pin_drag_threshold(
            PinDragTrigger::CardAltLeft,
            f32::NAN,
            10.0
        ));
    }

    #[test]
    fn pinnable_item_types_cover_image_text_color_and_single_local_image_file() {
        assert!(is_item_screen_pinnable(&make_item("image", "", None, 0)));
        assert!(is_item_screen_pinnable(&make_item(
            "text", "hello", None, 1
        )));
        assert!(is_item_screen_pinnable(&make_item(
            "color", "#3b82f6", None, 1
        )));

        assert!(is_item_screen_pinnable(&make_item(
            "files",
            r"C:\Users\demo\shot.PNG",
            None,
            1
        )));
        assert!(is_item_screen_pinnable(&make_item(
            "files",
            "preview",
            Some("D:\\pics\\cover.webp\n"),
            1
        )));
        assert!(is_item_screen_pinnable(&make_item(
            "files",
            r"\\?\C:\long\path\diagram.jpg",
            None,
            1
        )));

        assert!(!is_item_screen_pinnable(&make_item(
            "files",
            "C:\\a.png\nC:\\b.png",
            None,
            2
        )));
        assert!(!is_item_screen_pinnable(&make_item(
            "files",
            r"C:\Users\demo\report.pdf",
            None,
            1
        )));
        assert!(!is_item_screen_pinnable(&make_item(
            "files",
            r"\\192.168.1.5\share\shot.png",
            None,
            1
        )));
        assert!(!is_item_screen_pinnable(&make_item(
            "files",
            r"\\?\UNC\server\share\shot.png",
            None,
            1
        )));
        assert!(!is_item_screen_pinnable(&make_item("files", "", None, 0)));
    }

    #[test]
    fn left_drag_routing_preserves_plain_paste_drag_and_isolates_alt_pin_drag() {
        assert_eq!(
            route_card_left_drag(false, false, false, true),
            CardLeftDragRoute::NativePasteDrag
        );
        assert_eq!(
            route_card_left_drag(false, false, false, false),
            CardLeftDragRoute::NativePasteDrag
        );
        assert_eq!(
            route_card_left_drag(true, false, false, true),
            CardLeftDragRoute::PinDragOut
        );
        assert_eq!(
            route_card_left_drag(true, false, false, false),
            CardLeftDragRoute::Ignore
        );
        assert_eq!(
            route_card_left_drag(true, true, false, true),
            CardLeftDragRoute::NativePasteDrag
        );
        assert_eq!(
            route_card_left_drag(true, false, true, true),
            CardLeftDragRoute::NativePasteDrag
        );
    }

    #[test]
    fn eligibility_blocks_multiselect_trash_editing_and_reentrant_states() {
        let base = PinDragEligibility {
            trigger: Some(PinDragTrigger::CardMiddleButton),
            item_pinnable: true,
            ..Default::default()
        };
        assert!(evaluate_pin_drag_eligibility(base));

        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            item_pinnable: false,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            trash_mode: true,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            multi_select_mode: true,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            has_checked_items: true,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            editing_active: true,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            already_dragging: true,
            ..base
        }));
        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            pin_reorder_dragging: true,
            ..base
        }));

        assert!(!evaluate_pin_drag_eligibility(PinDragEligibility {
            trigger: Some(PinDragTrigger::CardAltLeft),
            within_double_click_guard: true,
            ..base
        }));
        assert!(evaluate_pin_drag_eligibility(PinDragEligibility {
            trigger: Some(PinDragTrigger::InlinePinButton),
            within_double_click_guard: true,
            ..base
        }));
        assert!(evaluate_pin_drag_eligibility(PinDragEligibility {
            trigger: Some(PinDragTrigger::CardMiddleButton),
            within_double_click_guard: true,
            ..base
        }));
    }
}
