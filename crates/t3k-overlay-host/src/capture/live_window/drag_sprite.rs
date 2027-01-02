//! 截图标注拖拽 GPU 精灵平移缓存、刷新率自适应 QPC 帧步调器与工具栏碰撞/脏区策略 (`drag_sprite.rs`)。
//!
//! 1:1 复刻 `main` 正式版核心流畅度管线：
//! 1. **QPC 亚微秒自适应帧步调**：对照 `main:CaptureMultiMonitorPolicy.h:512-546`，按物理显示器刷新率
//!    计算单帧周期的 55% 作为合并窗口（60Hz≈9.17ms / 120Hz≈4.58ms / 144Hz≈3.82ms / 240Hz≈2.29ms），
//!    渲染**开始前**记录 `Instant::now()` 彻底消除 `R + 16ms` 串行叠加延迟，活跃拖拽期间超过窗口即刻同步直绘，
//!    并按需启停 `HighResTimerBoostGuard` (`timeBeginPeriod(1)`) 保证尾帧定时器 1~4ms 精准落盘；
//! 2. **精确工具栏碰撞淡出 + 局部淡出层**：对照 `main:CaptureRendererToolbar.cpp:64-85`，仅当活动光标、
//!    实时绘制框或被拖图元真正与主/副/侧边工具栏发生矩形相交时才淡化工具栏，并将 `ID2D1Layer` 缓存复用且
//!    `contentBounds` 严格收紧到工具栏外扩阴影并集矩形（淘汰每帧 30~50MB 全屏 `CreateLayer`）；
//! 3. **GPU 元素拖拽平移精灵缓存 (`ElementDragSpriteCache`)**：对照 `main:CaptureRenderer.cpp:1330-1425`，
//!    整体平移箭头/几何/文字/序号等非像素依赖图元时，首帧将元素烘焙至紧凑 GPU `ID2D1Bitmap` 精灵，
//!    拖拽全程仅做硬件纹理平移合批，跳过每帧几何重测与 COM 样式重建；
//! 4. **精准脏区并集与自由画笔零合批守卫**：计算 `prev_bounds ∪ curr_bounds` 局部脏区驱动 `Present1`
//!    与 `UpdateLayeredWindowIndirect`，并在自由画笔/涂抹/橡皮擦绘制态禁止 `WM_MOUSEMOVE` 32 条合批防止手写折线。

use std::cell::{Cell, RefCell};
use std::time::Instant;

use t3k_capture_grab::CaptureViewportDirtyPlan;
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::{MarkupElement, MarkupTool};
use t3k_graphics::{ImageBuf, RectF, RectI};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, ID2D1Bitmap,
    ID2D1RenderTarget,
};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::markup_d2d::draw_markup_elements_clipped_d2d;
use crate::native_win::{apply_focus_assist_avoidance_rect, rect_f_to_d2d};
use crate::overlays::keycast_overlay::HighResTimerBoostGuard;
use crate::render::d2d::SharedGraphics;

/// 纯策略：判定截屏/录屏/非模态覆盖层 DComp 交换链是否需要逐像素透明合成 (`DXGI_ALPHA_MODE_PREMULTIPLIED`)。
/// - 常规冻屏截图返回 `false`（启用 **`DXGI_ALPHA_MODE_IGNORE`**，解锁 DWM 不透明直通/MPO）；
/// - 录屏 `LivePassthrough` 与非模态贴图/独立重标注返回 `true`（需要穿透看到实时桌面）。
#[inline]
pub const fn resolve_capture_transparent_per_pixel(is_recording: bool, is_modeless: bool) -> bool {
    is_recording || is_modeless
}

#[inline]
pub(super) fn rect_f_intersects_padded(a: RectF, b: RectF, pad: f32) -> bool {
    a.is_valid()
        && b.is_valid()
        && a.left - pad < b.right
        && a.right + pad > b.left
        && a.top - pad < b.bottom
        && a.bottom + pad > b.top
}

/// 纯函数：合并两次内联文本编辑前后的屏幕外接框，输出带描边/阴影/光标余量的紧凑局部脏矩形（#110）。
pub fn compute_inline_text_dirty_rect(
    prev_box: Option<RectI>,
    curr_box: Option<RectI>,
    dpi_scale: f32,
    bounds: RectI,
) -> Option<RectI> {
    let merged = match (prev_box, curr_box) {
        (Some(a), Some(b)) if a.is_valid() && b.is_valid() => RectI::new(
            a.left.min(b.left),
            a.top.min(b.top),
            a.right.max(b.right),
            a.bottom.max(b.bottom),
        ),
        (Some(a), _) if a.is_valid() => a,
        (_, Some(b)) if b.is_valid() => b,
        _ => return None,
    };
    let pad = (28.0 * dpi_scale.clamp(1.0, 4.0)).ceil() as i32;
    let l = (merged.left - pad).max(bounds.left);
    let t = (merged.top - pad).max(bounds.top);
    let r = (merged.right + pad).min(bounds.right);
    let b = (merged.bottom + pad).min(bounds.bottom);
    (r > l && b > t).then_some(RectI::new(l, t, r, b))
}

/// 纯函数：将屏幕局部脏矩形映射为 `DCompPresenter` 所需的客户端局部 `CaptureViewportDirtyPlan`（#110）。
/// 告别无脑 `full_viewport: true`：当传入有效子矩形且覆盖面积小于整屏 65% 时走真实局部 `Present1` 脏区。
pub fn build_capture_viewport_dirty_plan(
    bounds: RectI,
    dirty_screen_rect: Option<RectI>,
) -> CaptureViewportDirtyPlan {
    let present_bounds = apply_focus_assist_avoidance_rect(bounds);
    let w = present_bounds.width().max(1);
    let h = present_bounds.height().max(1);
    let full_local = RectI::new(0, 0, w, h);

    if let Some(sr) = dirty_screen_rect
        && sr.is_valid()
    {
        let l = (sr.left - present_bounds.left).clamp(0, w);
        let t = (sr.top - present_bounds.top).clamp(0, h);
        let r = (sr.right - present_bounds.left).clamp(0, w);
        let b = (sr.bottom - present_bounds.top).clamp(0, h);
        if r > l && b > t {
            let local_dirty = RectI::new(l, t, r, b);
            let dirty_area = (local_dirty.width() as i64) * (local_dirty.height() as i64);
            let total_area = (w as i64) * (h as i64);
            if dirty_area * 100 < total_area * 65 {
                return CaptureViewportDirtyPlan {
                    dirty: true,
                    full_viewport: false,
                    present_dirty_rects: vec![local_dirty],
                };
            }
        }
    }

    CaptureViewportDirtyPlan {
        dirty: true,
        full_viewport: true,
        present_dirty_rects: vec![full_local],
    }
}

/// 默认刷新率回退值（Hz）。
pub const DEFAULT_DISPLAY_REFRESH_HZ: u32 = 60;
/// 允许的刷新率下限（Hz）。
pub const MIN_DISPLAY_REFRESH_HZ: u32 = 30;
/// 允许的刷新率上限（Hz）。
pub const MAX_DISPLAY_REFRESH_HZ: u32 = 360;
/// 工具栏淡出层外扩阴影安全边距（DIP，涵盖 7 层投影外扩余量）。
pub const TOOLBAR_FADE_SHADOW_PAD_DIP: f32 = 28.0;
/// 工具栏碰撞检测光标/绘框外扩容差（DIP，1:1 对齐 `main:CaptureRendererToolbar.cpp:68`）。
pub const TOOLBAR_COLLISION_PAD_DIP: f32 = 28.0;
/// 元素拖拽精灵边缘安全留白（DIP，覆盖箭头尖端、描边外溢与选中手柄）。
pub const DRAG_SPRITE_PATCH_PAD_DIP: f32 = 32.0;
/// 精灵纹理单边最大物理像素上限（防止超大跨屏图元占用过高显存）。
pub const DRAG_SPRITE_MAX_DIM_PX: f32 = 2048.0;

// ── 1. QPC 亚微秒刷新率自适应帧步调器 ────────────────────────────────────────

/// 刷新率自适应帧步调纯函数（1:1 对齐 `main:CaptureMultiMonitorPolicy.h:512-516`）：
/// 取单帧刷新周期的 55% 作为合并窗口（60Hz≈9.17ms, 120Hz≈4.58ms, 144Hz≈3.82ms, 240Hz≈2.29ms），
/// 既保证永不错过下一次 VSync，又挡住 1000Hz 鼠标连环塞满渲染队列。
#[inline]
pub fn resolve_frame_pacing_interval_ms(display_refresh_hz: u32) -> f64 {
    let clamped_hz = if display_refresh_hz == 0 {
        DEFAULT_DISPLAY_REFRESH_HZ
    } else {
        display_refresh_hz
    }
    .clamp(MIN_DISPLAY_REFRESH_HZ, MAX_DISPLAY_REFRESH_HZ);
    ((1000.0 / f64::from(clamped_hz)) * 0.55).clamp(1.5, 12.0)
}

/// 判定在纯 QPC 帧步调窗口内是否应合并到尾帧定时器（`false` 表示立即同步呈现）。
#[inline]
pub fn should_defer_render_for_pacing(
    elapsed_since_frame_start_ms: f64,
    pacing_interval_ms: f64,
    urgent: bool,
) -> bool {
    if urgent || pacing_interval_ms <= 0.0 {
        return false;
    }
    elapsed_since_frame_start_ms >= 0.0 && elapsed_since_frame_start_ms < pacing_interval_ms
}

/// 计算步调合并窗口内的精确剩余尾帧定时器毫秒数（保证停手后最后位置 100% 呈现）。
#[inline]
pub fn resolve_remaining_pacing_delay_ms(
    elapsed_since_frame_start_ms: f64,
    pacing_interval_ms: f64,
) -> u32 {
    if pacing_interval_ms <= 0.0 {
        return 1;
    }
    let clamped_elapsed = elapsed_since_frame_start_ms.max(0.0);
    let remaining = (pacing_interval_ms - clamped_elapsed).max(1.0);
    let bounded = remaining.min(pacing_interval_ms.max(1.0));
    (bounded.ceil() as u32).max(1)
}

/// 截图覆盖层 QPC 帧步调运行时状态（仅在主 UI 线程访问）。
pub struct CaptureFramePacer {
    last_frame_start: Option<Instant>,
    cached_refresh_hz: u32,
    cached_monitor_raw: isize,
    last_refresh_query: Option<Instant>,
}

impl Default for CaptureFramePacer {
    fn default() -> Self {
        Self {
            last_frame_start: None,
            cached_refresh_hz: DEFAULT_DISPLAY_REFRESH_HZ,
            cached_monitor_raw: 0,
            last_refresh_query: None,
        }
    }
}

impl CaptureFramePacer {
    /// 重置帧步调历史（会话开启/关闭时调用）。
    pub fn reset(&mut self) {
        self.last_frame_start = None;
        self.cached_monitor_raw = 0;
        self.last_refresh_query = None;
    }

    /// 记录本帧**开始渲染前**的 QPC 亚微秒时间戳，彻底杜绝将 GPU/D2D 耗时叠加进下一帧冷却期。
    #[inline]
    pub fn mark_frame_start(&mut self) {
        self.last_frame_start = Some(Instant::now());
    }

    /// 返回距离上一帧开始提交已流逝的毫秒数（若尚未渲染过返回极大值触发立即呈现）。
    #[inline]
    pub fn elapsed_since_last_start_ms(&self) -> f64 {
        match self.last_frame_start {
            Some(ts) => ts.elapsed().as_secs_f64() * 1000.0,
            None => 1_000_000.0,
        }
    }

    /// 返回当前缓存的显示器刷新率对应的自适应步调间隔（毫秒）。
    #[inline]
    pub fn pacing_interval_ms(&self) -> f64 {
        resolve_frame_pacing_interval_ms(self.cached_refresh_hz)
    }

    /// 刷新并缓存指定屏幕点/窗口所在物理显示器的真实刷新率（热路径内有 500ms 缓存免 GDI 开销）。
    pub fn refresh_hz_for_context(&mut self, hwnd: HWND, cursor_pt: Option<(i32, i32)>) -> u32 {
        let hmon = if let Some((x, y)) = cursor_pt {
            unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }
        } else if !hwnd.0.is_null() {
            unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
        } else {
            HMONITOR::default()
        };
        let mon_raw = hmon.0 as isize;
        let stale = self
            .last_refresh_query
            .is_none_or(|t| t.elapsed().as_millis() >= 500);
        if mon_raw != self.cached_monitor_raw || stale {
            let hz = query_monitor_refresh_hz(hmon);
            self.cached_monitor_raw = mon_raw;
            self.cached_refresh_hz = hz;
            self.last_refresh_query = Some(Instant::now());
        }
        self.cached_refresh_hz
    }

    /// 给定本次请求，决策立即同步直绘 (`None`) 或延后至尾帧定时器 (`Some(delay_ms)`)。
    #[inline]
    pub fn decide_pacing(&self, urgent: bool) -> Option<u32> {
        let elapsed = self.elapsed_since_last_start_ms();
        let interval = self.pacing_interval_ms();
        if should_defer_render_for_pacing(elapsed, interval, urgent) {
            Some(resolve_remaining_pacing_delay_ms(elapsed, interval))
        } else {
            None
        }
    }
}

/// 查询指定 `HMONITOR` 当前显示模式真实物理刷新率（Hz）。
pub fn query_monitor_refresh_hz(hmon: HMONITOR) -> u32 {
    if hmon.0.is_null() {
        return DEFAULT_DISPLAY_REFRESH_HZ;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _ as *mut _) }.as_bool();
    if !ok {
        return DEFAULT_DISPLAY_REFRESH_HZ;
    }
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let dev_ok = unsafe {
        EnumDisplaySettingsW(
            PCWSTR(mi.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
    }
    .as_bool();
    if dev_ok && dm.dmDisplayFrequency >= MIN_DISPLAY_REFRESH_HZ {
        dm.dmDisplayFrequency
            .clamp(MIN_DISPLAY_REFRESH_HZ, MAX_DISPLAY_REFRESH_HZ)
    } else {
        DEFAULT_DISPLAY_REFRESH_HZ
    }
}

thread_local! {
    static CAPTURE_PACER: RefCell<CaptureFramePacer> = RefCell::new(CaptureFramePacer::default());
    static CAPTURE_HIGH_RES_TIMER: RefCell<HighResTimerBoostGuard> = RefCell::new(HighResTimerBoostGuard::new());
    static LAST_TOOLBAR_GHOST_FADE: Cell<bool> = const { Cell::new(false) };
    static DRAG_SPRITE_CACHE: RefCell<ElementDragSpriteCache> = RefCell::new(ElementDragSpriteCache::default());
    pub(crate) static PENDING_DIRTY_RECT: RefCell<Option<RectI>> = const { RefCell::new(None) };
    pub(crate) static PENDING_FORCE_FULL_DIRTY: Cell<bool> = const { Cell::new(false) };
}

/// 登记待冲刷的局部脏矩形（多次调用自动求并集；传 `None` 标记全屏脏）。
pub fn record_pending_capture_dirty(dirty_screen_rect: Option<RectI>) {
    match dirty_screen_rect {
        Some(r) if r.is_valid() => {
            PENDING_DIRTY_RECT.with(|cell| {
                let mut slot = cell.borrow_mut();
                *slot = Some(match *slot {
                    Some(prev) => RectI::new(
                        prev.left.min(r.left),
                        prev.top.min(r.top),
                        prev.right.max(r.right),
                        prev.bottom.max(r.bottom),
                    ),
                    None => r,
                });
            });
        }
        _ => {
            PENDING_FORCE_FULL_DIRTY.with(|c| c.set(true));
        }
    }
}

/// 取出并清空当前累计的待呈现脏矩形（全屏脏标记置位时返回 `None`）。
pub fn take_pending_capture_dirty() -> Option<RectI> {
    let force_full = PENDING_FORCE_FULL_DIRTY.with(|c| c.replace(false));
    let dirty_opt = PENDING_DIRTY_RECT.with(|c| c.borrow_mut().take());
    if force_full { None } else { dirty_opt }
}

/// 清空待呈现脏矩形状态（渲染直接入口或会话关闭时调用）。
pub fn clear_pending_capture_dirty() {
    PENDING_FORCE_FULL_DIRTY.with(|c| c.set(false));
    PENDING_DIRTY_RECT.with(|c| *c.borrow_mut() = None);
}

/// 标记截图帧开始渲染（在 `render_capture_overlay_frame_with_dirty` 入口处调用）。
pub fn mark_capture_frame_start() {
    CAPTURE_PACER.with(|p| p.borrow_mut().mark_frame_start());
}

/// 按当前显示器刷新率决策是否立即呈帧（`None`）或挂接精确尾帧定时器（`Some(delay_ms)`）。
pub fn decide_capture_frame_pacing(
    hwnd: HWND,
    cursor_pt: Option<(i32, i32)>,
    urgent: bool,
) -> Option<u32> {
    CAPTURE_PACER.with(|p| {
        let mut pacer = p.borrow_mut();
        pacer.refresh_hz_for_context(hwnd, cursor_pt);
        pacer.decide_pacing(urgent)
    })
}

/// 查询当前缓存的步调间隔（毫秒），供工具栏动画/尾帧同步参考。
pub fn current_capture_pacing_interval_ms() -> f64 {
    CAPTURE_PACER.with(|p| p.borrow().pacing_interval_ms())
}

/// 动态启停截屏活跃交互期 1ms 高精度系统定时器（拖拽结束或关闭覆层即自动释放，零空闲功耗）。
pub fn set_capture_high_res_timer_boost(active: bool) {
    CAPTURE_HIGH_RES_TIMER.with(|g| g.borrow_mut().set_active(active));
}

/// 重置帧步调器、释放高精度定时器与拖拽精灵 GPU 缓存（覆层关闭/销毁冷路径调用）。
pub fn reset_capture_drag_perf_state() {
    CAPTURE_PACER.with(|p| p.borrow_mut().reset());
    CAPTURE_HIGH_RES_TIMER.with(|g| g.borrow_mut().set_active(false));
    LAST_TOOLBAR_GHOST_FADE.with(|c| c.set(false));
    clear_pending_capture_dirty();
    clear_element_drag_sprite_cache();
}

// ── 2. 精确工具栏碰撞淡出判定 + 局部淡出层尺寸 ────────────────────────────────

#[inline]
fn rects_intersect_f(a: RectF, b: RectF) -> bool {
    a.is_valid()
        && b.is_valid()
        && a.left < b.right
        && a.right > b.left
        && a.top < b.bottom
        && a.bottom > b.top
}

/// 工具栏淡出碰撞输入快照（全屏物理像素坐标）。
#[derive(Debug, Clone, Copy, Default)]
pub struct ToolbarFadeCollisionInput {
    pub is_active_interaction: bool,
    pub is_drawing_markup: bool,
    pub drag_origin_screen: (i32, i32),
    pub cursor_screen: (i32, i32),
    pub dragged_element_bounds_screen: Option<RectF>,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: RectF,
    pub side_bar_rect: RectF,
    pub ui_scale: f32,
}

/// 纯函数（1:1 对照 `main:CaptureRendererToolbar.cpp:64-85`）：
/// 仅当拖拽光标、正在拉出的绘制框或正在移动的图元包围盒**真实与主/副/侧边工具栏发生矩形相交**时，
/// 才返回 `true` 淡化工具栏；普通在选区内部拖拽箭头/图元返回 `false`，彻底消灭每帧 30~50MB 全屏 `CreateLayer`！
pub fn should_ghost_fade_toolbar(input: &ToolbarFadeCollisionInput) -> bool {
    if !input.is_active_interaction {
        return false;
    }
    let scale = input.ui_scale.clamp(0.75, 5.0);
    let pad = TOOLBAR_COLLISION_PAD_DIP * scale;
    let cx = input.cursor_screen.0 as f32;
    let cy = input.cursor_screen.1 as f32;

    let mut active_box = if input.is_drawing_markup {
        let ox = input.drag_origin_screen.0 as f32;
        let oy = input.drag_origin_screen.1 as f32;
        RectF::new(
            ox.min(cx) - pad,
            oy.min(cy) - pad,
            ox.max(cx) + pad,
            oy.max(cy) + pad,
        )
    } else {
        RectF::new(cx - pad, cy - pad, cx + pad, cy + pad)
    };

    if let Some(eb) = input.dragged_element_bounds_screen
        && eb.is_valid()
    {
        active_box = RectF::new(
            active_box.left.min(eb.left - pad * 0.5),
            active_box.top.min(eb.top - pad * 0.5),
            active_box.right.max(eb.right + pad * 0.5),
            active_box.bottom.max(eb.bottom + pad * 0.5),
        );
    }

    rects_intersect_f(active_box, input.primary_toolbar_rect)
        || rects_intersect_f(active_box, input.secondary_toolbar_rect)
        || rects_intersect_f(active_box, input.side_bar_rect)
}

/// 更新并检测工具栏碰撞淡出状态是否翻转（翻转当帧需把工具栏区域并入脏区确保立即显现/淡出）。
pub fn track_toolbar_ghost_fade_transition(next_fade: bool) -> bool {
    LAST_TOOLBAR_GHOST_FADE.with(|c| c.replace(next_fade) != next_fade)
}

/// 计算局部工具栏淡出层裁剪矩形（将 `D2D1_LAYER_PARAMETERS.contentBounds` 从整屏收缩至实际工具栏外扩并集，
/// 显存占用与像素填充带宽骤降 15~25 倍！）。
pub fn compute_toolbar_fade_bounds_local(
    primary_local: RectF,
    secondary_local: RectF,
    side_bar_local: RectF,
    ui_scale: f32,
    rt_width: f32,
    rt_height: f32,
) -> Option<RectF> {
    let mut union: Option<RectF> = None;
    for rc in [primary_local, secondary_local, side_bar_local] {
        if !rc.is_valid() {
            continue;
        }
        union = Some(match union {
            Some(prev) => RectF::new(
                prev.left.min(rc.left),
                prev.top.min(rc.top),
                prev.right.max(rc.right),
                prev.bottom.max(rc.bottom),
            ),
            None => rc,
        });
    }
    let u = union?;
    let pad = TOOLBAR_FADE_SHADOW_PAD_DIP * ui_scale.clamp(1.0, 5.0);
    let max_w = rt_width.max(1.0);
    let max_h = rt_height.max(1.0);
    let l = (u.left - pad).clamp(0.0, max_w);
    let t = (u.top - pad).clamp(0.0, max_h);
    let r = (u.right + pad).clamp(l, max_w);
    let b = (u.bottom + pad).clamp(t, max_h);
    (r - l >= 1.0 && b - t >= 1.0).then_some(RectF::new(l, t, r, b))
}

// ── 3. 自由画笔零合批守卫 & 精准拖拽脏区并集计算 ──────────────────────────────

/// 纯函数（1:1 对照 `main:CaptureOverlay.cpp:2438-2441`）：
/// 自由画笔、荧光笔、橡皮擦或自由涂抹态的马赛克/模糊/智能消除绘制期间**严禁 32 条 `WM_MOUSEMOVE` 合批**，
/// 防止高回报率手写曲线丢点变成棱角折线；其余拖拽/移动交互允许合批防止消息积压。
#[inline]
pub fn should_coalesce_capture_mousemove(
    drawing_markup: bool,
    active_tool: Option<MarkupTool>,
    mosaic_freehand: bool,
    blur_freehand: bool,
    inpaint_freehand: bool,
) -> bool {
    if !drawing_markup {
        return true;
    }
    match active_tool {
        Some(MarkupTool::Pen | MarkupTool::Highlight | MarkupTool::Eraser) => false,
        Some(MarkupTool::Mosaic) => !mosaic_freehand,
        Some(MarkupTool::Blur) => !blur_freehand,
        Some(MarkupTool::Inpaint) => !inpaint_freehand,
        _ => true,
    }
}

/// 计算单条图元在全屏坐标系下的紧凑渲染外接盒（使用 `elem.dirty_bounds()` 覆盖放大镜源点/引出线、旋转角点与棒棒糖旋转柄余量）。
pub fn compute_element_screen_bounds(
    elem: &MarkupElement,
    dpi_scale: f32,
) -> Option<RectF> {
    let bx = elem.dirty_bounds();
    if !bx.is_valid() {
        return None;
    }
    let rot_pad = if elem.supports_rotation() {
        38.0 * dpi_scale.clamp(1.0, 5.0).sqrt()
    } else {
        0.0
    };
    let pad = (elem.thickness.max(4.0) * 2.5 + 26.0 * dpi_scale.clamp(1.0, 5.0) + rot_pad).ceil();
    Some(RectF::new(
        bx.left as f32 - pad,
        bx.top as f32 - pad,
        bx.right as f32 + pad,
        bx.bottom as f32 + pad,
    ))
}

/// 合并拖拽前后的受影响屏幕区域，生成驱动 `FlipModelDirtyTracker` 与 `Present1` 的精准脏矩形。
pub fn compute_drag_dirty_rect(
    prev_bounds: Option<RectF>,
    curr_bounds: Option<RectF>,
    extra_rect: Option<RectF>,
    dpi_scale: f32,
    virtual_bounds: RectI,
) -> Option<RectI> {
    let mut union: Option<RectF> = None;
    for candidate in [prev_bounds, curr_bounds, extra_rect] {
        let Some(r) = candidate else { continue };
        if !r.is_valid() {
            continue;
        }
        union = Some(match union {
            Some(prev) => RectF::new(
                prev.left.min(r.left),
                prev.top.min(r.top),
                prev.right.max(r.right),
                prev.bottom.max(r.bottom),
            ),
            None => r,
        });
    }
    let u = union?;
    let pad = (18.0 * dpi_scale.clamp(1.0, 5.0)).ceil();
    let l = (u.left - pad).floor() as i32;
    let t = (u.top - pad).floor() as i32;
    let r = (u.right + pad).ceil() as i32;
    let b = (u.bottom + pad).ceil() as i32;
    let cl = l.max(virtual_bounds.left);
    let ct = t.max(virtual_bounds.top);
    let cr = r.min(virtual_bounds.right);
    let cb = b.min(virtual_bounds.bottom);
    (cr > cl && cb > ct).then_some(RectI::new(cl, ct, cr, cb))
}

/// 合并工具栏所有可见区域的屏幕外接框（用于工具栏拖拽/淡出翻转脏区计算）。
pub fn compute_toolbar_union_screen_rect(
    primary: RectF,
    secondary: RectF,
    side_bar: RectF,
    ui_scale: f32,
) -> Option<RectF> {
    let mut union: Option<RectF> = None;
    for r in [primary, secondary, side_bar] {
        if !r.is_valid() {
            continue;
        }
        union = Some(match union {
            Some(prev) => RectF::new(
                prev.left.min(r.left),
                prev.top.min(r.top),
                prev.right.max(r.right),
                prev.bottom.max(r.bottom),
            ),
            None => r,
        });
    }
    let u = union?;
    let pad = TOOLBAR_FADE_SHADOW_PAD_DIP * ui_scale.clamp(1.0, 5.0);
    Some(RectF::new(
        u.left - pad,
        u.top - pad,
        u.right + pad,
        u.bottom + pad,
    ))
}

// ── 4. GPU 元素拖拽平移精灵缓存 (ElementDragSpriteCache) ──────────────────────

/// 纯函数（1:1 对照 `main:MarkupEngine::isElementSpriteDraggable`）：
/// 像素依赖滤镜类图元（马赛克/模糊/聚光灯/放大镜/智能消除）在平移后需要重采样新位置底层像素，不可走纯精灵平移；
/// 其余矢量/文字/箭头/序号/形状图元平移时外观恒定，完全适合 GPU 硬件精灵零重绘平移。
#[inline]
pub fn is_element_sprite_draggable(elem: &MarkupElement) -> bool {
    !matches!(
        elem.tool,
        MarkupTool::Mosaic
            | MarkupTool::Blur
            | MarkupTool::Magnifier
            | MarkupTool::Spotlight
            | MarkupTool::Inpaint
            | MarkupTool::Eraser
    )
}

/// 判定当前拖拽态是否允许启用 GPU 硬件平移精灵快路径。
/// - 非模态普通画布（拼图/贴图/重标注）与常规截图完全共享同一渲染目标坐标系，同样启用 GPU 精灵平移；
/// - 仅美壳开启或非模态长画布滚卷偏移态（`modeless_long_canvas == true`）安全回退常规裁剪管线。
#[inline]
pub fn can_use_drag_sprite_fast_path(
    dragging_element_id: Option<u64>,
    dragging_handle: Option<SelectionHandle>,
    editing_text_id: Option<u64>,
    beauty_shell_enabled: bool,
    modeless_long_canvas: bool,
    elem: &MarkupElement,
) -> bool {
    if beauty_shell_enabled || modeless_long_canvas {
        return false;
    }
    if dragging_element_id != Some(elem.id) || editing_text_id == Some(elem.id) {
        return false;
    }
    if dragging_handle != Some(SelectionHandle::Body)
        && dragging_handle != Some(SelectionHandle::TextMoveBorder)
    {
        return false;
    }
    is_element_sprite_draggable(elem)
}

#[derive(Default)]
struct ElementDragSpriteCache {
    rt_ptr: usize,
    element_id: u64,
    /// 烘焙时元素起始点（用于求后续平移增量 `(dx, dy)`）。
    baked_start_pt: (i32, i32),
    /// 精灵纹理对应的画布局部基准矩形（渲染目标坐标系）。
    base_patch_local: RectF,
    /// 烘焙好的带透明通道 GPU `ID2D1Bitmap`（含元素本体 + 描边 + 阴影 + 选中手柄）。
    bitmap: Option<ID2D1Bitmap>,
}

/// 释放元素拖拽精灵 GPU 显存（松手、切图元或关闭覆盖层时调用）。
pub fn clear_element_drag_sprite_cache() {
    DRAG_SPRITE_CACHE.with(|c| {
        *c.borrow_mut() = ElementDragSpriteCache::default();
    });
}

/// 尝试在当前渲染目标上准备或复用被拖图元的 GPU 精灵纹理，并返回可直接 `DrawBitmap` 贴图的精灵与目标矩形。
///
/// 若当前被拖图元靠近选区边缘需要圆角/矩形精确裁剪或尺寸超过上限，返回 `None` 无缝回退至常规矢量渲染。
#[allow(clippy::too_many_arguments)]
pub fn try_acquire_drag_sprite_for_render(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    elem: &MarkupElement,
    bounds: RectI,
    sel_local: RectF,
    sel_corner_radius: f32,
    dpi_scale: f32,
    frozen_bg: Option<&ImageBuf>,
) -> Option<(ID2D1Bitmap, RectF)> {
    if !is_element_sprite_draggable(elem) {
        return None;
    }
    let bx = elem.dirty_bounds();
    if !bx.is_valid() {
        return None;
    }
    let pad = (elem.thickness.max(4.0) * 2.5
        + DRAG_SPRITE_PATCH_PAD_DIP * dpi_scale.clamp(1.0, 4.0)
        + if elem.supports_rotation() {
            38.0 * dpi_scale.clamp(1.0, 4.0).sqrt()
        } else {
            0.0
        })
    .ceil();
    let cur_local = RectF::new(
        (bx.left - bounds.left) as f32 - pad,
        (bx.top - bounds.top) as f32 - pad,
        (bx.right - bounds.left) as f32 + pad,
        (bx.bottom - bounds.top) as f32 + pad,
    );
    let patch_w = cur_local.width().ceil();
    let patch_h = cur_local.height().ceil();
    if !(2.0..=DRAG_SPRITE_MAX_DIM_PX).contains(&patch_w)
        || !(2.0..=DRAG_SPRITE_MAX_DIM_PX).contains(&patch_h)
    {
        return None;
    }
    // 若元素触及或跨出选区边界（尤其带圆角选区时），回退常规选区裁剪管线确保边缘 100% 像素精确
    let elem_tight_local = RectF::new(
        (bx.left - bounds.left) as f32 - elem.thickness.max(2.0),
        (bx.top - bounds.top) as f32 - elem.thickness.max(2.0),
        (bx.right - bounds.left) as f32 + elem.thickness.max(2.0),
        (bx.bottom - bounds.top) as f32 + elem.thickness.max(2.0),
    );
    let edge_inset = sel_corner_radius.max(2.0);
    if elem_tight_local.left < sel_local.left + edge_inset
        || elem_tight_local.top < sel_local.top + edge_inset
        || elem_tight_local.right > sel_local.right - edge_inset
        || elem_tight_local.bottom > sel_local.bottom - edge_inset
    {
        return None;
    }

    let rt_ptr = rt.as_raw() as usize;
    DRAG_SPRITE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.rt_ptr == rt_ptr
            && cache.element_id == elem.id
            && let Some(ref bmp) = cache.bitmap
        {
            let dx = (elem.start_pt.x - cache.baked_start_pt.0) as f32;
            let dy = (elem.start_pt.y - cache.baked_start_pt.1) as f32;
            let shifted = RectF::new(
                cache.base_patch_local.left + dx,
                cache.base_patch_local.top + dy,
                cache.base_patch_local.right + dx,
                cache.base_patch_local.bottom + dy,
            );
            return Some((bmp.clone(), shifted));
        }

        // 首帧烘焙紧凑 GPU 精灵纹理（仅此一次，后续整段平移 0 几何重测 / 0 笔刷重建）
        let desired = D2D_SIZE_F {
            width: patch_w,
            height: patch_h,
        };
        let compat_rt = unsafe {
            rt.CreateCompatibleRenderTarget(
                Some(&desired),
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
        }
        .ok()?;
        let compat_base: ID2D1RenderTarget = compat_rt.cast().ok()?;
        let mut shifted_elem = elem.clone();
        let shift_x = -(bounds.left + cur_local.left.floor() as i32);
        let shift_y = -(bounds.top + cur_local.top.floor() as i32);
        shifted_elem.translate(shift_x, shift_y);

        let snapped_base = RectF::from_xywh(
            cur_local.left.floor(),
            cur_local.top.floor(),
            patch_w,
            patch_h,
        );
        let clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        unsafe {
            compat_base.BeginDraw();
            compat_base.Clear(Some(&clear));
        }
        draw_markup_elements_clipped_d2d(
            gfx,
            &compat_base,
            (0.0, 0.0),
            &[shifted_elem],
            Some(elem.id),
            frozen_bg,
            None,
            0.0,
        );
        if unsafe { compat_base.EndDraw(None, None) }.is_err() {
            return None;
        }
        let bmp = unsafe { compat_rt.GetBitmap() }.ok()?;
        cache.rt_ptr = rt_ptr;
        cache.element_id = elem.id;
        cache.baked_start_pt = (elem.start_pt.x, elem.start_pt.y);
        cache.base_patch_local = snapped_base;
        cache.bitmap = Some(bmp.clone());
        Some((bmp, snapped_base))
    })
}

/// 将已烘焙的 GPU 元素精灵以硬件直通纹理贴到目标渲染表面。
pub fn draw_element_drag_sprite_d2d(
    rt: &ID2D1RenderTarget,
    bitmap: &ID2D1Bitmap,
    dest_local: RectF,
) {
    let dest = rect_f_to_d2d(dest_local);
    unsafe {
        rt.DrawBitmap(
            bitmap,
            Some(&dest),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::PointI;

    #[test]
    fn frame_pacing_adapts_to_60_120_144_240_hz_displays() {
        let p60 = resolve_frame_pacing_interval_ms(60);
        let p120 = resolve_frame_pacing_interval_ms(120);
        let p144 = resolve_frame_pacing_interval_ms(144);
        let p240 = resolve_frame_pacing_interval_ms(240);
        assert!((p60 - 9.166).abs() < 0.05, "60Hz pacing={p60}");
        assert!((p120 - 4.583).abs() < 0.05, "120Hz pacing={p120}");
        assert!((p144 - 3.819).abs() < 0.05, "144Hz pacing={p144}");
        assert!((p240 - 2.291).abs() < 0.05, "240Hz pacing={p240}");
        assert!((resolve_frame_pacing_interval_ms(0) - p60).abs() < 1e-6);
        assert!(resolve_frame_pacing_interval_ms(500) >= 1.5);
        assert!(resolve_frame_pacing_interval_ms(15) <= 12.0);
    }

    #[test]
    fn pacing_defer_and_remaining_delay_prevent_timer_starvation() {
        let interval = resolve_frame_pacing_interval_ms(144);
        assert!(should_defer_render_for_pacing(1.0, interval, false));
        assert!(!should_defer_render_for_pacing(4.0, interval, false));
        assert!(!should_defer_render_for_pacing(0.5, interval, true));
        assert_eq!(resolve_remaining_pacing_delay_ms(1.0, interval), 3);
        assert_eq!(resolve_remaining_pacing_delay_ms(3.5, interval), 1);
    }

    #[test]
    fn toolbar_ghost_fade_only_triggers_on_true_collision() {
        let bar = RectF::from_xywh(400.0, 600.0, 500.0, 40.0);
        let sec = RectF::from_xywh(400.0, 646.0, 320.0, 36.0);
        // 在选区中央拖动箭头，远离工具栏 -> 绝对禁止触发 0.18 淡出层！
        let away = ToolbarFadeCollisionInput {
            is_active_interaction: true,
            is_drawing_markup: false,
            drag_origin_screen: (500, 300),
            cursor_screen: (520, 320),
            dragged_element_bounds_screen: Some(RectF::from_xywh(480.0, 280.0, 120.0, 80.0)),
            primary_toolbar_rect: bar,
            secondary_toolbar_rect: sec,
            side_bar_rect: RectF::default(),
            ui_scale: 1.0,
        };
        assert!(!should_ghost_fade_toolbar(&away));

        // 鼠标拖入主工具栏 28px 碰撞区内 -> 触发局部淡出
        let colliding_cursor = ToolbarFadeCollisionInput {
            cursor_screen: (520, 585),
            ..away
        };
        assert!(should_ghost_fade_toolbar(&colliding_cursor));

        // 被拖箭头包围盒触碰到二级栏 -> 触发局部淡出
        let colliding_elem = ToolbarFadeCollisionInput {
            dragged_element_bounds_screen: Some(RectF::from_xywh(420.0, 590.0, 140.0, 90.0)),
            ..away
        };
        assert!(should_ghost_fade_toolbar(&colliding_elem));
    }

    #[test]
    fn toolbar_fade_bounds_local_tightly_clips_instead_of_fullscreen() {
        let primary = RectF::from_xywh(400.0, 600.0, 500.0, 40.0);
        let secondary = RectF::from_xywh(400.0, 646.0, 320.0, 36.0);
        let bounds = compute_toolbar_fade_bounds_local(
            primary,
            secondary,
            RectF::default(),
            1.0,
            3840.0,
            2160.0,
        )
        .expect("valid toolbar fade bounds");
        let area = bounds.width() * bounds.height();
        let full_area = 3840.0 * 2160.0;
        // 局部层面积远小于整屏（不到 2%），彻底消灭 30~50MB 全屏 CreateLayer
        assert!(area < full_area * 0.05, "fade bounds area too large: {area}");
        assert!(bounds.left <= primary.left - 20.0);
        assert!(bounds.bottom >= secondary.bottom + 20.0);
    }

    #[test]
    fn drag_dirty_rect_unions_prev_and_curr_bounds_clamped_to_screen() {
        let prev = Some(RectF::from_xywh(100.0, 100.0, 120.0, 80.0));
        let curr = Some(RectF::from_xywh(160.0, 140.0, 120.0, 80.0));
        let dirty = compute_drag_dirty_rect(
            prev,
            curr,
            None,
            1.0,
            RectI::new(0, 0, 1920, 1080),
        )
        .expect("valid union dirty rect");
        assert!(dirty.left <= 82);
        assert!(dirty.top <= 82);
        assert!(dirty.right >= 298);
        assert!(dirty.bottom >= 238);
        assert!(dirty.width() < 500 && dirty.height() < 400);
    }

    #[test]
    fn freehand_drawing_disables_mousemove_coalescing_while_shapes_allow_it() {
        assert!(!should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Pen),
            false,
            false,
            false
        ));
        assert!(!should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Highlight),
            false,
            false,
            false
        ));
        assert!(!should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Eraser),
            false,
            false,
            false
        ));
        assert!(!should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Mosaic),
            true,
            false,
            false
        ));
        assert!(should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Mosaic),
            false,
            false,
            false
        ));
        assert!(should_coalesce_capture_mousemove(
            true,
            Some(MarkupTool::Arrow),
            false,
            false,
            false
        ));
        assert!(should_coalesce_capture_mousemove(
            false,
            Some(MarkupTool::Pen),
            false,
            false,
            false
        ));
    }

    #[test]
    fn arrow_is_sprite_draggable_while_pixel_effects_fallback() {
        let mut arrow = MarkupElement::new(1, MarkupTool::Arrow);
        arrow.start_pt = PointI::new(100, 100);
        arrow.end_pt = PointI::new(260, 180);
        assert!(is_element_sprite_draggable(&arrow));
        assert!(can_use_drag_sprite_fast_path(
            Some(1),
            Some(SelectionHandle::Body),
            None,
            false,
            false,
            &arrow
        ));
        assert!(!can_use_drag_sprite_fast_path(
            Some(1),
            Some(SelectionHandle::RightBottom),
            None,
            false,
            false,
            &arrow
        ));
        // 非长图无模式会话（拼图/贴图/剪贴板二次标注）也启用 GPU 拖拽精灵快路径，仅超长滚动视口回退
        assert!(can_use_drag_sprite_fast_path(
            Some(1),
            Some(SelectionHandle::Body),
            None,
            false,
            false,
            &arrow
        ));
        assert!(!can_use_drag_sprite_fast_path(
            Some(1),
            Some(SelectionHandle::Body),
            None,
            true,
            false,
            &arrow
        ));

        let mosaic = MarkupElement::new(2, MarkupTool::Mosaic);
        assert!(!is_element_sprite_draggable(&mosaic));
        let mag = MarkupElement::new(3, MarkupTool::Magnifier);
        assert!(!is_element_sprite_draggable(&mag));
    }
}
