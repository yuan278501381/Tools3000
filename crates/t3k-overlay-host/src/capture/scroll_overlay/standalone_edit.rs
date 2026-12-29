//! `capture/scroll_overlay/standalone_edit` — 长截图与拼图工作台独立标注启动请求协议 (SSOT)。
//!
//! 彻底根治审计条目 `[R-13 P0]` 与 `[R-16 P0]`（联动 `[4]`）：
//! - 严禁再向 `begin_modeless_pin_edit_live(0, ...)` 传入 `pin_id = 0`（会导致 `is_modeless` 恒为
//!   `false`、把长图/拼图拉伸铺满全屏罩暗幕并按屏幕坐标裁烂底图）；
//! - 严禁把超长图/超屏拼图预先压缩到单屏尺寸后再进标注，必须透传 1:1 全分辨率 `image` 与无损
//!   `initial_crop` 区间，并显式标注 `prefer_long_canvas`；
//! - 为 Sub-wave 1B `wire-capture-core` 提供唯一清晰、类型安全的注册接线挂钩
//!   `register_standalone_edit_launcher` 与待消费队列 `take_pending_standalone_edit_request`。
//!
//! ## 给 Sub-wave 1B (`wire-capture-core`) 的接线契约
//! 在 `CaptureOverlayMultiMonitor` 完成 `ModelessEditTarget { None, Pin(u64), StandaloneImage }`
//! 与 1:1 长画布/独立历史标注会话后，只需在宿主初始化处注册一次：
//! ```ignore
//! crate::capture::scroll_overlay::register_standalone_edit_launcher(
//!     crate::capture::live_window::begin_standalone_image_edit_live,
//! );
//! ```
//! 之后长截图取景覆盖层「标注」、长图精修工作台「标注」与拼图工作台「标注 (`Ctrl+E`)」全部自动直达。

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectI};

use super::ScrollCropRange;

/// 独立图像标注启动来源类型（物理隔离于桌面贴图 `pin_id`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandaloneEditSourceKind {
    /// 长截图取景覆盖层点击「标注」（对齐 `main:ScreenCapture.cpp:732-758` -> `startEditLongImage`）
    ScrollCapture,
    /// 长图精修工作台点击「标注」
    ScrollEditor,
    /// 拼图工作台点击「标注」或 `Ctrl+E`（对齐 `main:CollageEditorWindow.cpp:469-480` -> `startEditHistoryImage`）
    CollageWorkbench,
}

impl StandaloneEditSourceKind {
    /// 默认导出文件名前缀（命名模板缺少自定义前缀或兜底时使用）。
    pub const fn default_filename_prefix(self) -> &'static str {
        match self {
            Self::ScrollCapture | Self::ScrollEditor => "Tools3000_Scroll",
            Self::CollageWorkbench => "Tools3000_Collage",
        }
    }

    /// 历史记录与来源窗口标识。
    pub const fn default_window_title(self) -> &'static str {
        match self {
            Self::ScrollCapture | Self::ScrollEditor => "ScrollCapture",
            Self::CollageWorkbench => "Collage",
        }
    }
}

/// 独立图像 / 1:1 长画布标注启动请求（彻底告别 `pin_id = 0` 破损路径）。
#[derive(Debug, Clone)]
pub struct StandaloneEditLaunchRequest {
    /// 1:1 原分辨率图像（统一为 `Bgra8Straight`，绝不预先压缩至单屏尺寸）。
    pub image: ImageBuf,
    /// 可选的无损初始四边裁切区间（长截图携带用户在胶片舱微调后的首尾裁切，由 1:1 长画布恢复选区）。
    pub initial_crop: Option<ScrollCropRange>,
    /// 来源窗口所在真实显示器的工作区（兼容多屏负坐标）。
    pub anchor_work_area: RectI,
    /// `true` 表示进入 1:1 可滚动缩放长画布；`false` 表示 1:1 居中独立历史标注（超屏时自动升级为 `true`）。
    pub prefer_long_canvas: bool,
    /// 长截图已拼接帧数（或拼图瓦片数量）。
    pub frame_count: usize,
    /// 来源类型（长截图 / 长图精修 / 拼图工作台）。
    pub source_kind: StandaloneEditSourceKind,
    /// 来源应用名（供历史记录与命名模板 `{app}` 展开）。
    pub source_app: String,
    /// 来源标题（供历史记录与命名模板 `{window}` / `{title}` 展开）。
    pub window_title: String,
    /// 继承自 `/capture/format` 的目标导出格式（`png` / `jpg` / `webp` / `bmp`）。
    pub export_format: String,
    /// 继承自 `/capture/quality` 的目标导出质量（`1..=100`）。
    pub export_quality: u8,
    /// 继承自 `/capture/filenameTemplate` 的命名模板。
    pub filename_template: String,
    /// 继承自 `/capture/saveDirectory` 的目标保存目录。
    pub save_dir: Option<PathBuf>,
}

/// 独立标注启动分发结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandaloneEditDispatchOutcome {
    /// 已通过 Sub-wave 1B 注册的真实 `CaptureOverlay` 独立标注/长画布处理器启动。
    LaunchedViaRegisteredHandler,
    /// 1A 过渡态（尚未注册 1B 处理器）：已打包存入待消费槽位，绝不回退到破损的 `pin_id = 0` 路径。
    QueuedForWiring,
    /// 已注册处理器返回错误（同时保留请求供诊断）。
    HandlerFailed(String),
}

/// Sub-wave 1B `wire-capture-core` 接入的真实启动回调签名。
pub type StandaloneEditLauncherFn = fn(StandaloneEditLaunchRequest) -> Result<(), String>;

fn launcher_slot() -> &'static Mutex<Option<StandaloneEditLauncherFn>> {
    static SLOT: OnceLock<Mutex<Option<StandaloneEditLauncherFn>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn pending_request_slot() -> &'static Mutex<Option<StandaloneEditLaunchRequest>> {
    static SLOT: OnceLock<Mutex<Option<StandaloneEditLaunchRequest>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 判定图像是否应优先进入 1:1 可滚动缩放长画布：
/// - 长截图（`ScrollCapture` / `ScrollEditor`）恒返回 `true`（1:1 对齐 `main:ScreenCapture.cpp:732-758`）；
/// - 拼图工作台（`CollageWorkbench`）当原图宽高任一边超出目标显示器工作区安全范围时自动返回 `true`
///   （1:1 对齐 `main:CollageEditorWindow.cpp:469-479` -> `CaptureOverlay::startEditHistoryImage`）。
pub fn should_prefer_long_canvas_for_image(
    img_w: u32,
    img_h: u32,
    work_area: RectI,
    source_kind: StandaloneEditSourceKind,
) -> bool {
    match source_kind {
        StandaloneEditSourceKind::ScrollCapture | StandaloneEditSourceKind::ScrollEditor => true,
        StandaloneEditSourceKind::CollageWorkbench => {
            let max_w = work_area.width().max(64);
            let max_h = work_area.height().max(64);
            (img_w as i32) > max_w || (img_h as i32) > max_h
        }
    }
}

/// 构造规范化的独立标注启动请求（确保图像为紧致 `Bgra8Straight` 并自动求值 `prefer_long_canvas`）。
#[allow(clippy::too_many_arguments)]
pub fn build_standalone_edit_request(
    image: ImageBuf,
    initial_crop: Option<ScrollCropRange>,
    anchor_work_area: RectI,
    frame_count: usize,
    source_kind: StandaloneEditSourceKind,
    export_format: String,
    export_quality: u8,
    filename_template: String,
    save_dir: Option<PathBuf>,
) -> StandaloneEditLaunchRequest {
    let bgra = image.convert_to(PixelFormat::Bgra8Straight).to_tight();
    let prefer_long_canvas = should_prefer_long_canvas_for_image(
        bgra.width(),
        bgra.height(),
        anchor_work_area,
        source_kind,
    );
    StandaloneEditLaunchRequest {
        image: bgra,
        initial_crop,
        anchor_work_area,
        prefer_long_canvas,
        frame_count: frame_count.max(1),
        source_kind,
        source_app: "Tools3000".to_string(),
        window_title: source_kind.default_window_title().to_string(),
        export_format,
        export_quality: export_quality.clamp(1, 100),
        filename_template,
        save_dir,
    }
}

/// 注册 Sub-wave 1B 真实独立标注 / 1:1 长画布启动处理器。
pub fn register_standalone_edit_launcher(launcher: StandaloneEditLauncherFn) {
    if let Ok(mut guard) = launcher_slot().lock() {
        *guard = Some(launcher);
    }
}

/// 注销已注册的启动处理器（供单元测试清理隔离使用）。
#[cfg(test)]
pub fn clear_standalone_edit_launcher_for_test() {
    if let Ok(mut guard) = launcher_slot().lock() {
        *guard = None;
    }
}

/// 取出 1A 挂钩队列中最新待消费的独立标注启动请求（供 Sub-wave 1B 或单元测试消费）。
pub fn take_pending_standalone_edit_request() -> Option<StandaloneEditLaunchRequest> {
    pending_request_slot().lock().ok().and_then(|mut g| g.take())
}

/// 仅查看当前待消费队列中是否已有挂起请求及摘要元数据（不移走所有权）。
pub fn has_pending_standalone_edit_request() -> bool {
    pending_request_slot()
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
}

/// 统一派发独立图像 / 1:1 长画布标注请求（严禁回退 `begin_modeless_pin_edit_live(0, ...)`）。
pub fn launch_standalone_edit(req: StandaloneEditLaunchRequest) -> StandaloneEditDispatchOutcome {
    let w = req.image.width();
    let h = req.image.height();
    let kind = req.source_kind;
    let long_canvas = req.prefer_long_canvas;
    let has_crop = req.initial_crop.is_some();

    let registered = launcher_slot().lock().ok().and_then(|g| *g);
    if let Some(launcher) = registered {
        match launcher(req) {
            Ok(()) => {
                t3k_logging::t3k_info!(
                    "[StandaloneEdit] 已通过注册标注会话启动: source={:?}, size={}x{}, long_canvas={}, has_crop={}",
                    kind,
                    w,
                    h,
                    long_canvas,
                    has_crop
                );
                return StandaloneEditDispatchOutcome::LaunchedViaRegisteredHandler;
            }
            Err(err) => {
                t3k_logging::t3k_warn!(
                    "[StandaloneEdit] 注册标注会话启动失败: source={:?}, size={}x{}, err={}",
                    kind,
                    w,
                    h,
                    err
                );
                return StandaloneEditDispatchOutcome::HandlerFailed(err);
            }
        }
    }

    if let Ok(mut slot) = pending_request_slot().lock() {
        *slot = Some(req);
    }
    t3k_logging::t3k_info!(
        "[StandaloneEdit] 已打包独立标注请求等待 1B 接线: source={:?}, size={}x{}, long_canvas={}, has_crop={}",
        kind,
        w,
        h,
        long_canvas,
        has_crop
    );
    StandaloneEditDispatchOutcome::QueuedForWiring
}
