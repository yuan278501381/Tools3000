//! `t3k-capture-markup` 全模块单一事实源常量定义（杜绝魔术字面量与重复散落配置键）。

/// Sidecar 持久化数据结构版本号。
pub const SIDECAR_SCHEMA_VERSION: u32 = 1;

/// Sidecar 有界 LRU 默认最大条目数（Issue #464）。
pub const SIDECAR_DEFAULT_MAX_ENTRIES: usize = 100;

/// Sidecar 有界 LRU 默认总字节上限（120 MiB，Issue #464）。
pub const SIDECAR_DEFAULT_MAX_TOTAL_BYTES: u64 = 120 * 1024 * 1024;

/// Sidecar 默认子目录名（位于应用数据目录下）。
pub const SIDECAR_SUBDIR_NAME: &str = "capture_sidecars";

/// 隐私开关配置路径：是否保存可编辑矢量图层与干净原图（默认 `true`，关闭后 0 落盘）。
pub const CONFIG_KEEP_EDITABLE_LAYERS: &str = "/capture/keepEditableLayers";

/// 同底图再标注写入剪贴板的策略配置路径（`"append"` | `"replace_base"`）。
pub const CONFIG_REANNOTATE_CLIPBOARD_POLICY: &str = "/capture/reannotateClipboardPolicy";

/// 全局静态截图水印启用开关唯一配置键 (SSOT)。
pub const CONFIG_WATERMARK_ENABLED: &str = "/capture/watermarkEnabled";

/// 历史错写水印开关旧键（仅单向兼容读取与清理，严禁新写入）。
pub const CONFIG_LEGACY_WATERMARK_ENABLED: &str = "/capture/watermark/enabled";

/// 截图标注偏好配置根路径。
pub const CONFIG_MARKUP_ROOT: &str = "/capture/markup";

/// `#551` 独立工具填充偏好槽位根路径（v1 兼容保留）。
pub const CONFIG_MARKUP_TOOL_STYLES_ROOT: &str = "/capture/markup/toolStyles";

/// `schemaVersion: 2` 16 工具全独立持久化 Profile 根路径。
pub const CONFIG_MARKUP_TOOL_PROFILES_ROOT: &str = "/capture/markup/toolProfiles";

/// 截图标注偏好持久化 Schema 当前版本号（v2：16 工具全独立 Profile）。
pub const MARKUP_PREFS_SCHEMA_VERSION: u32 = 2;

/// 局部放大镜倍率与尺寸单一事实源常量（与 D2D/CPU 渲染、滚轮微调与配置校验 100% 对齐）。
pub const MAGNIFIER_MIN_SCALE: f32 = 1.5;
pub const MAGNIFIER_MAX_SCALE: f32 = 6.0;
pub const MAGNIFIER_WHEEL_STEP: f32 = 0.25;
pub const MAGNIFIER_MIN_RADIUS: i32 = 20;
pub const MAGNIFIER_MAX_RADIUS: i32 = 240;
/// 局部放大镜判定为分离引出态的最小中心距离阈值（像素）。
pub const MAGNIFIER_CALLOUT_OFFSET_THRESHOLD_PX: f32 = 8.0;

/// 图元旋转三档磁吸角度常量（单位：度）。
pub const ROTATION_SNAP_SHIFT_STEP_DEG: f32 = 15.0;
pub const ROTATION_SNAP_CARDINAL_STEP_DEG: f32 = 45.0;
pub const ROTATION_SNAP_CARDINAL_TOL_DEG: f32 = 3.0;
pub const ROTATION_SNAP_IMAGE_TOL_DEG: f32 = 2.8;

/// 自由轨迹默认最小采样步长平方（3px^2 = 9）。
pub const FREEHAND_DEFAULT_MIN_STEP_SQ: i32 = 9;

/// 截图标注文字默认逻辑字号（DIP）。
pub const DEFAULT_TEXT_LOGICAL_FONT_SIZE: f32 = 22.0;

/// 撤销/重做命令栈最大深度上限（防止超高频拖拽无限膨胀内存）。
pub const MAX_UNDO_HISTORY_DEPTH: usize = 256;

/// 非模态外扩画布默认棋盘格单元边长（像素）。
pub const CHECKERBOARD_CELL_PX: i32 = 10;

/// FMM 金字塔 Telea 交互预览最大分析边长（像素）。
pub const INPAINT_PREVIEW_MAX_SIDE: u32 = 128;

/// FMM 金字塔 Telea 交互预览最大待修复像素预算。
pub const INPAINT_PREVIEW_MAX_MASK_PIXELS: usize = 12_000;

/// FMM 金字塔 Telea 静止精修最大分析边长（像素）。
pub const INPAINT_REFINE_MAX_SIDE: u32 = 280;

/// FMM 金字塔 Telea 静止精修最大待修复像素预算。
pub const INPAINT_REFINE_MAX_MASK_PIXELS: usize = 40_000;

/// FMM Telea 默认核心邻域半径（像素）。
pub const INPAINT_FMM_MIN_RADIUS: i32 = 3;
pub const INPAINT_FMM_MAX_RADIUS: i32 = 5;

/// AI 精修补丁 LRU 缓存默认预算（24 MiB / 32 条）。
pub const INPAINT_AI_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
pub const INPAINT_AI_CACHE_MAX_ENTRIES: usize = 32;

/// 媒体独立工作进程文件名与智能消除工作模式参数（主进程 0 DirectML/ONNX 加载）。
pub const MEDIA_WORKER_EXE_NAME: &str = "Tools3000_MediaWorker.exe";
pub const MEDIA_WORKER_INPAINT_ARG: &str = "--worker=inpaint";

/// 美化外壳自动呼吸留白哨兵值。
pub const BEAUTY_PADDING_AUTO: i32 = -1;
pub const BEAUTY_THIN_LINE_PADDING_MAX: i32 = 8;
pub const BEAUTY_PADDING_SLIDER_MIN: i32 = 0;
pub const BEAUTY_PADDING_SLIDER_MAX: i32 = 96;
pub const BEAUTY_MAC_TITLE_BAR_HEIGHT: i32 = 28;
pub const BEAUTY_MAC_SHADOW_MARGIN_X: i32 = 24;
pub const BEAUTY_MAC_SHADOW_MARGIN_TOP: i32 = 14;
pub const BEAUTY_MAC_SHADOW_MARGIN_BOTTOM: i32 = 30;
