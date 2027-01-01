//! `t3k-capture-pin` 全模块单一事实源常量（杜绝魔术字面量）。

/// 贴图缩放上下限与步进常量。
pub const PIN_MIN_SCALE: f64 = 0.10;
pub const PIN_MAX_SCALE: f64 = 5.00;
pub const PIN_NORMAL_WHEEL_STEP_BASE: f64 = 1.10;
pub const PIN_FINE_ZOOM_STEP_PERCENT: f64 = 0.01;
pub const PIN_SNAP_TO_100_THRESHOLD: f64 = 0.004;
pub const PIN_STANDARD_WHEEL_DELTA: i32 = 120;
pub const PIN_WHEEL_ACCUM_RESET_MS: u64 = 250;
pub const PIN_FINE_SUB_NOTCH_THRESHOLD: i32 = 60;
pub const PIN_DIRECT_ANCHOR_SESSION_MS: u64 = 400;
pub const PIN_DIRECT_ANCHOR_MOVE_TOLERANCE_PX: f64 = 2.0;

/// 贴图透明度上下限与步进常量。
pub const PIN_MIN_OPACITY: f32 = 0.10;
pub const PIN_MAX_OPACITY: f32 = 1.00;
pub const PIN_NORMAL_OPACITY_STEP: f32 = 0.05;
pub const PIN_FINE_OPACITY_STEP: f32 = 0.01;

/// 超大外部贴图自动适配屏幕常量（Issue #493）。
pub const PIN_AUTO_FIT_MAX_WORK_AREA_FRACTION: f32 = 0.85;
pub const PIN_AUTO_FIT_MIN_READABLE_DIP: f32 = 360.0;
pub const PIN_AUTO_FIT_MIN_VIEWPORT_PX: i32 = 240;
pub const PIN_AUTO_FIT_FITTED_THRESHOLD: f32 = 0.995;

/// 连续贴图智能避让与 6 步对角级联常量（Issue #472）。
pub const PIN_CASCADE_AVOID_GAP_DIP: i32 = 16;
pub const PIN_CASCADE_STEP_DIP: i32 = 28;
pub const PIN_CASCADE_CYCLE_LENGTH: i32 = 6;
pub const PIN_CASCADE_RESET_IDLE_MS: u64 = 4000;

/// 边缘磁吸策略常量（Issue #517）。
pub const CONFIG_PIN_EDGE_SNAP_PX: &str = "/capture/pinEdgeSnapPx";
pub const PIN_DEFAULT_EDGE_SNAP_DIP: i32 = 6;
pub const PIN_MIN_DEFAULT_EDGE_SNAP_PX: i32 = 5;
pub const PIN_MAX_DEFAULT_EDGE_SNAP_PX: i32 = 10;
pub const PIN_MAX_CONFIGURABLE_SNAP_DIP: i32 = 24;
pub const PIN_MAX_PHYSICAL_SNAP_PX: i32 = 32;

/// 折叠缩略图策略常量（Issue #368 / #471）。
pub const FOLD_CORNER_THUMB_SIDE_DIP: f32 = 56.0;
pub const FOLD_CORNER_SAMPLE_FACTOR: f32 = 1.45;
pub const FOLD_SMART_LONG_SIDE_DIP: f32 = 80.0;
pub const FOLD_SMART_MIN_SHORT_SIDE_DIP: f32 = 46.0;
pub const FOLD_SMART_ASPECT_MIN: f32 = 0.62;
pub const FOLD_SMART_ASPECT_MAX: f32 = 1.65;
pub const FOLD_EXTREME_ASPECT_THRESHOLD: f32 = 2.2;
pub const FOLD_EXTREME_BAND_ASPECT_FACTOR: f32 = 1.45;
pub const FOLD_UNIFORM_MARGIN_FG_AREA_MAX: f64 = 0.52;
pub const FOLD_UNIFORM_MARGIN_FG_AREA_MIN: f64 = 0.004;
pub const FOLD_TIGHTEN_BREATHING_MARGIN_RATIO: f64 = 0.15;
pub const FOLD_SALIENCY_MAX_ANALYSIS_DIM_PX: u32 = 96;

/// GIF 动图贴图硬保护常量（300 帧 / 64 MiB 内存硬红线）。
pub const GIF_MAX_FRAMES: usize = 300;
pub const GIF_MAX_WORKING_DIM: u32 = 4096;
pub const GIF_MAX_SINGLE_DIM: u32 = 2048;
pub const GIF_MAX_TOTAL_PIXEL_BYTES: u64 = 64 * 1024 * 1024;
pub const GIF_MIN_DELAY_THRESHOLD_MS: u32 = 20;
pub const GIF_FALLBACK_DELAY_MS: u32 = 100;
pub const GIF_MAX_DELAY_MS: u32 = 10_000;

/// 分组、回收站、会话与热冷内存治理常量。
pub const PIN_UNGROUPED_ID: i32 = 0;
pub const PIN_MIN_GROUP_ID: i32 = 1;
pub const PIN_MAX_GROUP_ID: i32 = 32;
pub const PIN_FILTER_ALL_GROUPS: i32 = -1;
pub const PIN_RECYCLE_BIN_MAX_ITEMS: usize = 10;
pub const PIN_RECYCLE_BIN_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const PIN_SESSION_SCHEMA_VERSION: u32 = 1;
pub const PIN_SESSION_MAX_PERSISTED_PINS: usize = 50;
pub const PIN_HOT_PIXEL_BUDGET_BYTES: u64 = 256 * 1024 * 1024;
pub const PIN_WARM_COMPRESS_IDLE_MS: u64 = 30_000;
pub const PIN_DRAG_START_THRESHOLD_DIP: f32 = 4.0;
