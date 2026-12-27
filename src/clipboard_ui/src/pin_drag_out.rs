// ─────────────────────────────────────────────────────────────────────────────
// pin_drag_out.rs — GitHub Issue #561-B 零手势冲突三入口「拖出贴图」控制器
//
// 核心交互契约（100% 零鼠标手势冲突、0 延迟右键菜单、原有左键粘贴拖放 0 破坏）:
//   - 入口 1: 悬浮操作条「贴图」图标 (act-pin-img-ta) 左键按住拖动 >= 6px -> 拖出贴图
//             （点击未达阈值松手保持原地一键贴图）
//   - 入口 2: 任意可贴图卡片中键按住拖动 >= 7px -> 拖出贴图
//   - 入口 3: 任意可贴图卡片 Alt + 左键按住拖动 >= 7px -> 拖出贴图
//             （未按 Alt 的普通左键拖动 100% 保留原有原生粘贴拖放）
//   - 支持类型: image / text / color / 单张本地图片文件（拒绝 UNC 与非图片扩展名）
//   - 阻断边界: 多选模式 / 已勾选条目 / 回收站模式 / 编辑中状态 / 置顶排序拖拽态自动不触发
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::c_void;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
};

use crate::domain::is_screen_pinnable_kind;
use crate::protocol::ClipboardItemDto;
use crate::ui_runtime::{
    clone_window, finish_drag_ui_state, force_hide_hover_preview_now, with_state,
};
use crate::win32_host::{
    self, extract_win32_hwnd, request_begin_native_drag, request_begin_pin_drag,
};

/// 入口 1（悬浮操作条「贴图」图标）起拖距离阈值（逻辑像素）
pub const INLINE_PIN_DRAG_THRESHOLD_PX: f32 = 6.0;
/// 入口 2（中键）与入口 3（Alt+左键）起拖距离阈值（逻辑像素）
pub const CARD_PIN_DRAG_THRESHOLD_PX: f32 = 7.0;
/// 双击防误触冷却窗口（毫秒，与原有左键粘贴拖拽一致）
const DOUBLE_CLICK_DRAG_GUARD_MS: u64 = 380;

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

/// C++ 宿主注册的同线程拖贴执行回调（运行于 Tools3000-ClipSlint 线程，0ms 阻塞 C++ 主线程）
pub type PinDragExecFn =
    unsafe extern "C" fn(*mut c_void, u64, isize, u32, *mut i32, *mut i32) -> i32;

#[derive(Clone, Copy)]
struct PinDragHolder {
    func: PinDragExecFn,
    user_data: usize,
}

unsafe impl Send for PinDragHolder {}
unsafe impl Sync for PinDragHolder {}

impl PinDragHolder {
    fn exec(&self, item_id: u64, source_hwnd: isize, trigger_kind: u32) -> (i32, i32, i32) {
        let mut drop_x: i32 = 0;
        let mut drop_y: i32 = 0;
        let status = unsafe {
            (self.func)(
                self.user_data as *mut c_void,
                item_id,
                source_hwnd,
                trigger_kind,
                &mut drop_x as *mut i32,
                &mut drop_y as *mut i32,
            )
        };
        (status, drop_x, drop_y)
    }
}

fn global_pin_drag_handler() -> &'static Mutex<Option<PinDragHolder>> {
    static H: OnceLock<Mutex<Option<PinDragHolder>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

pub fn set_pin_drag_handler(handler: Option<PinDragExecFn>, user_data: usize) {
    if let Ok(mut g) = global_pin_drag_handler().lock() {
        *g = handler.map(|func| PinDragHolder { func, user_data });
    }
}

/// 判定单个文件路径字符串是否为受支持的本地图片文件（拦截 UNC 网络路径与空路径）
pub fn is_supported_local_image_path(path: &str) -> bool {
    let trimmed = path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return false;
    }
    // 严禁对 UNC 网络路径触发同步文件系统或贴图探测，防离线共享卡顿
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

/// 实时查询硬件修饰键（结合 GetKeyState 与 GetAsyncKeyState，兼容 WS_EX_NOACTIVATE 无焦点悬浮态）
#[inline]
fn is_vk_down_realtime(vk: u16) -> bool {
    unsafe {
        ((GetKeyState(vk as i32) as u16) & 0x8000) != 0
            || ((GetAsyncKeyState(vk as i32) as u16) & 0x8000) != 0
    }
}

fn is_editing_any_field(w: &crate::ui_runtime::ClipboardPopupWindow) -> bool {
    w.get_detail_is_editing()
        || !w.get_editing_note_item_id().is_empty()
        || w.get_creating_group()
        || !w.get_renaming_group_id().is_empty()
}

/// 卡片左键拖动 >= 7px 统一入口：
/// - 按住 Alt（无 Ctrl/Win）-> 路由至入口 3「拖出贴图」；
/// - 未按 Alt -> 100% 保持原有原生 OLE/直贴拖放粘贴！
pub fn handle_card_left_drag_start(row_idx: i32) -> bool {
    force_hide_hover_preview_now(true);
    if row_idx < 0 {
        return false;
    }
    let Some(w) = clone_window() else {
        return false;
    };
    if is_editing_any_field(&w) {
        return false;
    }
    let alt_down = is_vk_down_realtime(VK_MENU.0);
    let ctrl_down = is_vk_down_realtime(VK_CONTROL.0);
    let win_down = is_vk_down_realtime(VK_LWIN.0) || is_vk_down_realtime(VK_RWIN.0);

    let idx = row_idx as usize;
    let pinnable = with_state(|st| {
        st.list_model
            .inner
            .borrow()
            .items
            .get(idx)
            .map(is_item_screen_pinnable)
            .unwrap_or(false)
    })
    .unwrap_or(false);

    match route_card_left_drag(alt_down, ctrl_down, win_down, pinnable) {
        CardLeftDragRoute::PinDragOut => {
            return start_pin_drag_for_row(idx, PinDragTrigger::CardAltLeft, &w);
        }
        CardLeftDragRoute::Ignore => return false,
        CardLeftDragRoute::NativePasteDrag => {}
    }

    let item_id = with_state(|st| {
        if st.multi_select_mode || st.trash.trash_mode || st.pin_order.drag_source_row.is_some() {
            return None;
        }
        let mut inner = st.list_model.inner.borrow_mut();
        if !inner.selection.selected_ids.is_empty() || inner.dragging_item_id != 0 {
            return None;
        }
        let item = inner.items.get(idx)?;
        let id = item.id;
        // 双击第二次轻晃不误触原生拖拽（对齐 ClipboardApp.test.tsx L611）
        if st.last_click_item_id == id
            && st
                .last_click_instant
                .map(|t| Instant::now().duration_since(t) < Duration::from_millis(DOUBLE_CLICK_DRAG_GUARD_MS))
                .unwrap_or(false)
        {
            return None;
        }
        inner.dragging_item_id = id;
        st.suppress_next_click_item_id = id;
        Some(id)
    })
    .flatten();

    if let Some(id) = item_id {
        with_state(|st| st.list_model.notify_row_changed(idx));
        w.set_dragging_card(true);
        let dispatched = extract_win32_hwnd(w.window())
            .map(|hwnd| request_begin_native_drag(hwnd, id))
            .unwrap_or(false);
        if !dispatched {
            finish_drag_ui_state();
        }
        return dispatched;
    }
    false
}

/// 入口 1（悬浮操作条「贴图」图标拖 >= 6px）与入口 2（卡片中键拖 >= 7px）回调处理
pub fn handle_card_pin_drag_start(row_idx: i32, trigger_code: i32) -> bool {
    force_hide_hover_preview_now(true);
    if row_idx < 0 {
        return false;
    }
    let Some(trigger) = PinDragTrigger::from_code(trigger_code) else {
        return false;
    };
    let Some(w) = clone_window() else {
        return false;
    };
    start_pin_drag_for_row(row_idx as usize, trigger, &w)
}

fn start_pin_drag_for_row(
    idx: usize,
    trigger: PinDragTrigger,
    w: &crate::ui_runtime::ClipboardPopupWindow,
) -> bool {
    let editing_active = is_editing_any_field(w);
    let item_id = with_state(|st| {
        let mut inner = st.list_model.inner.borrow_mut();
        let item = inner.items.get(idx)?;
        let id = item.id;
        let within_dblclick = st.last_click_item_id == id
            && st
                .last_click_instant
                .map(|t| Instant::now().duration_since(t) < Duration::from_millis(DOUBLE_CLICK_DRAG_GUARD_MS))
                .unwrap_or(false);
        let eligible = evaluate_pin_drag_eligibility(PinDragEligibility {
            trigger: Some(trigger),
            item_pinnable: is_item_screen_pinnable(item),
            trash_mode: st.trash.trash_mode,
            multi_select_mode: st.multi_select_mode,
            has_checked_items: !inner.selection.selected_ids.is_empty(),
            editing_active,
            already_dragging: inner.dragging_item_id != 0,
            pin_reorder_dragging: st.pin_order.drag_source_row.is_some(),
            within_double_click_guard: within_dblclick,
        });
        if !eligible {
            return None;
        }
        inner.dragging_item_id = id;
        st.suppress_next_click_item_id = id;
        Some(id)
    })
    .flatten();

    if let Some(id) = item_id {
        with_state(|st| st.list_model.notify_row_changed(idx));
        w.set_dragging_card(true);
        let dispatched = extract_win32_hwnd(w.window())
            .map(|hwnd| request_begin_pin_drag(hwnd, id, trigger.as_u32()))
            .unwrap_or(false);
        if !dispatched {
            finish_drag_ui_state();
        }
        return dispatched;
    }
    false
}

/// 在 Slint 线程注册同线程拖贴触发器（收到 WM_CLIP_BEGIN_PIN_DRAG 时在顶层消息循环同步运行）
pub fn wire_pin_drag_trigger_sink() {
    win32_host::set_pin_drag_trigger_sink(Some(Rc::new(|hwnd, item_id, trigger_kind, button_down| {
        force_hide_hover_preview_now(true);
        if !button_down {
            finish_drag_ui_state();
            return;
        }
        let handler = global_pin_drag_handler().lock().ok().and_then(|g| *g);
        if let Some(h) = handler {
            let _ = h.exec(item_id, hwnd.0 as isize, trigger_kind);
        }
        finish_drag_ui_state();
    })));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_item(kind: &str, preview: &str, text: Option<&str>, line_count: u64) -> ClipboardItemDto {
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
        assert_eq!(PinDragTrigger::from_code(1), Some(PinDragTrigger::InlinePinButton));
        assert_eq!(PinDragTrigger::from_code(2), Some(PinDragTrigger::CardMiddleButton));
        assert_eq!(PinDragTrigger::from_code(3), Some(PinDragTrigger::CardAltLeft));
        assert_eq!(PinDragTrigger::from_code(0), None);
        assert_eq!(PinDragTrigger::from_code(99), None);

        // 入口 1: >= 6px（点击 5px 不触发，6px 触发）
        assert!(!meets_pin_drag_threshold(PinDragTrigger::InlinePinButton, 5.9, 0.0));
        assert!(meets_pin_drag_threshold(PinDragTrigger::InlinePinButton, 6.0, 0.0));
        assert!(meets_pin_drag_threshold(PinDragTrigger::InlinePinButton, 4.3, 4.3));
        assert!(!PinDragTrigger::InlinePinButton.uses_middle_button());

        // 入口 2 & 3: >= 7px（6.5px 不触发，7px 触发）
        assert!(!meets_pin_drag_threshold(PinDragTrigger::CardMiddleButton, 6.9, 0.0));
        assert!(meets_pin_drag_threshold(PinDragTrigger::CardMiddleButton, 7.0, 0.0));
        assert!(PinDragTrigger::CardMiddleButton.uses_middle_button());
        assert!(!meets_pin_drag_threshold(PinDragTrigger::CardAltLeft, 4.0, 5.0));
        assert!(meets_pin_drag_threshold(PinDragTrigger::CardAltLeft, 5.0, 5.0));
        assert!(!PinDragTrigger::CardAltLeft.uses_middle_button());
        assert!(!meets_pin_drag_threshold(PinDragTrigger::CardAltLeft, f32::NAN, 10.0));
    }

    #[test]
    fn pinnable_item_types_cover_image_text_color_and_single_local_image_file() {
        assert!(is_item_screen_pinnable(&make_item("image", "", None, 0)));
        assert!(is_item_screen_pinnable(&make_item("text", "hello", None, 1)));
        assert!(is_item_screen_pinnable(&make_item("color", "#3b82f6", None, 1)));

        // 单张本地图片文件（支持主流图像格式与大小写扩展名）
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

        // 多文件 / 非图片文件 / UNC 网络路径一律拒绝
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
        // 普通左键拖动：100% 走原有原生粘贴拖放
        assert_eq!(
            route_card_left_drag(false, false, false, true),
            CardLeftDragRoute::NativePasteDrag
        );
        assert_eq!(
            route_card_left_drag(false, false, false, false),
            CardLeftDragRoute::NativePasteDrag
        );
        // Alt + 左键拖动可贴图卡片：路由至拖出贴图
        assert_eq!(
            route_card_left_drag(true, false, false, true),
            CardLeftDragRoute::PinDragOut
        );
        // Alt + 左键拖动不可贴图条目（如多文件/PDF）：安全忽略，不误触粘贴也不误贴图
        assert_eq!(
            route_card_left_drag(true, false, false, false),
            CardLeftDragRoute::Ignore
        );
        // Ctrl+Alt / Win+Alt 组合不误触拖贴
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

        // Alt+左键受双击防误触保护；悬浮贴图按钮与中键意图明确不受左键双击冷却阻断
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
