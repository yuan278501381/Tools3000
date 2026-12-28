//! 全量桌面原生浮层全家桶模块 (`overlays`)。
//!
//! 覆盖全部 13+4 类桌面视觉浮层窗口，严格遵守：
//! - 零 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 低级钩子（实时坐标流仅从 Channel 2 SHM 只读环读取）；
//! - FocusAssistAvoidance 物理避让（全屏类 `vw-1, vh-1`、瞬态特效局部最小包围盒）；
//! - `VisualThemeSnapshot` 五档材质与 WCAG AAA 高对比度 / `TextScaleFactor >= 11.8px` 实时响应。

pub mod annotator_overlay;
pub mod clipboard_hover_preview;
pub mod dialog_and_tools;
pub mod gesture_hotzone;
pub mod keycast_glyphs;
pub mod keycast_mouse_widget;
pub mod keycast_overlay;
pub mod keycast_render;
pub mod spotlight_zoom;
pub mod toast_and_queue;
pub mod shared_ui;
