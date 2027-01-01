//! 依赖倒置（DIP）覆盖层场景渲染与输入扩展 Trait。
//!
//! 将 `t3k-capture-grab` 宿主与后续 `t3k-capture-markup` 标注引擎彻底解耦（严防循环依赖）：
//! - `t3k-capture-grab` 仅定义 `OverlaySceneRenderer` 与 `OverlayInputHandler` 纯接口；
//! - `t3k-capture-markup` 实现这两组 Trait 并注入多屏覆盖层宿主。

use t3k_graphics::{RectF, RectI};

use crate::backend::FrozenFrameLease;
use crate::dirty_bounds::ActivePopupOverlayState;
use crate::multi_monitor::CaptureMonitorViewportSpec;

/// 传给场景渲染器的只读帧上下文快照。
#[derive(Debug, Clone)]
pub struct OverlaySceneContext<'a> {
    pub viewport: &'a CaptureMonitorViewportSpec,
    pub logical_canvas_width: i32,
    pub logical_canvas_height: i32,
    pub dpi_scale: f32,
    pub selection_rect: RectI,
    pub is_dragging_toolbar: bool,
    pub fast_glass_mode: bool,
    pub active_popups: &'a ActivePopupOverlayState,
    pub frozen_frame: Option<&'a FrozenFrameLease>,
}

/// 场景渲染器单帧产出（含新增脏区包络与连续动画需求）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayRenderOutput {
    pub extra_dirty_rects: Vec<RectF>,
    pub wants_continuous_animation: bool,
    pub used_drag_scene_cache: bool,
}

/// 依赖倒置：截图覆盖层可插拔场景/标注渲染接口（供 `t3k-capture-markup` 实现）。
pub trait OverlaySceneRenderer: Send {
    /// 绘制当前物理视口中的逻辑场景与标注层。
    fn render_scene(&mut self, ctx: &OverlaySceneContext<'_>) -> OverlayRenderOutput;

    /// 供 `EndDraw()` 前后二次采集最新展开的标注弹层/控件矩形。
    fn collect_extra_dirty_rects(&self) -> Vec<RectF> {
        Vec::new()
    }

    /// 显存/设备丢失或缩放变更时失效内部缓存。
    fn invalidate_caches(&mut self) {}

    /// 当前标注图元修订版本号（接入 `ToolbarDragSceneCacheKey` 指纹防过期）。
    fn markup_revision(&self) -> u64 {
        0
    }

    /// 当前标注图元总数。
    fn element_count(&self) -> usize {
        0
    }

    /// 当前选中标注图元 ID（无选中时为 0）。
    fn active_element_id(&self) -> u32 {
        0
    }

    /// 当前是否正处于原地文本标注编辑态（决定是否禁用拖拽静帧缓存与 `#554` 焦点自愈）。
    fn is_editing_text(&self) -> bool {
        false
    }
}

/// 归一化至统一逻辑画布坐标系的覆盖层输入事件。
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayInputEvent {
    MouseMove {
        logical_x: i32,
        logical_y: i32,
        screen_x: i32,
        screen_y: i32,
        now_ms: f64,
    },
    MouseDown {
        button: u8,
        logical_x: i32,
        logical_y: i32,
    },
    MouseUp {
        button: u8,
        logical_x: i32,
        logical_y: i32,
    },
    MouseWheel {
        delta: i32,
        logical_x: i32,
        logical_y: i32,
    },
    KeyDown {
        vk: u32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    KeyUp {
        vk: u32,
    },
    CharInput {
        ch: char,
    },
    CaptureLost,
    FocusLost,
}

/// 覆盖层输入处理决策。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverlayInputOutcome {
    #[default]
    Ignored,
    Consumed,
    RequestRender,
    RequestCommit,
    RequestCancel,
}

/// 依赖倒置：截图覆盖层可插拔输入处理接口（供 `t3k-capture-markup` 实现）。
pub trait OverlayInputHandler: Send {
    fn handle_input(&mut self, event: &OverlayInputEvent) -> OverlayInputOutcome;

    /// 当前是否正发生交互式画布变更（拖拽标注、擦除、文本划选等）。
    fn is_mutating_canvas(&self) -> bool {
        false
    }

    /// 意外丢失鼠标捕获 (`WM_CAPTURECHANGED` / `WM_CANCELMODE`) 时安全复位临时拖拽态。
    fn reset_transient_drag_states(&mut self) {}
}

/// 默认空场景渲染器（使 `t3k-capture-grab` 独立可运行可测试，零耦合标注层）。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOverlaySceneRenderer;

impl OverlaySceneRenderer for NoopOverlaySceneRenderer {
    fn render_scene(&mut self, _ctx: &OverlaySceneContext<'_>) -> OverlayRenderOutput {
        OverlayRenderOutput::default()
    }
}

/// 默认空输入处理器。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOverlayInputHandler;

impl OverlayInputHandler for NoopOverlayInputHandler {
    fn handle_input(&mut self, _event: &OverlayInputEvent) -> OverlayInputOutcome {
        OverlayInputOutcome::Ignored
    }
}
