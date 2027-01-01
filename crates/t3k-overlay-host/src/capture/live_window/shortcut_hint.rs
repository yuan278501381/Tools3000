//! 左下角黑曜石快捷键指引面板 `Tools3000_ShortcutHintOverlay` (`shortcut_hint.rs`)。
//!
//! 1:1 复刻 `main:src/capture/ShortcutHintOverlay.cpp` & `ShortcutHintStyle.h`：
//! - **默认左下角停靠**（8 候选优先序：左下 -> 左上 -> 右下 -> 右上 -> 底中 -> 顶中 -> 左中 -> 右中 +
//!   障碍物边缘动态候选位 + 迟滞防抖）；
//! - **Obsidian Ink 黑曜石高定体系**：3~4 层柔和外阴影（浅色桌面 0.85x / 深色桌面 1.15x）、
//!   `#0B0D11 @ 0.90` 纯黑底板、外层暗黑收敛轮廓 + 内层 1px 清脆微白高光边、深炭黑微凸键帽（带物理底暗棱
//!   `kShortcutKeyBevel`）、1:1 精确物理字号（Compact `14.0/14.5 * scale`，Expanded `15.0/15.5 * scale`）
//!   + DirectWrite 精准测宽；
//! - 折叠态：条目间 `1.6*scale` 微白小圆点分隔 + 右端 1px 竖线 + 微晶芯片 `[?] 全部快捷键`（窄屏自动省略中间次要项
//!   并退化为 `[?] 全部`）；
//! - 展开态：双栏 Bento 网格 + 1px 中间竖分隔线 + 底部 1px 水平分隔线 + 居中微晶芯片 `[?] 收起为极简条`；
//! - 分级透视让路：Hard 障碍物仍相交时 `alpha = 0`（零黑灰雾气残影）；`#509` 过滤合成光标盒防止胶囊逃逸，
//!   光标 `< 24 DIP` 或局部 Soft 重叠降为 `alpha = 30`；全屏 Soft 选区 (`is_global_coverage_obstacle`) 恒定 `alpha = 255`；
//! - 联动 `/capture/showShortcutHints` 配置开关（为 `false` 自动隐藏），退出隐藏自动复位 `expanded = false`。

use std::sync::atomic::{AtomicBool, AtomicI8, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{CaptureHudPalette, ColorF, PointF, RectF, RectI, ShortcutHintMetrics};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1RenderTarget};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, ScreenToClient};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, HTCLIENT, HTTRANSPARENT, IDC_ARROW, IsWindowVisible,
    KillTimer, SW_HIDE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_TIMER,
};
use windows_numerics::Vector2;

use crate::capture::live_window::hud_size::measure_hud_text_width;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, hide_native_window,
    now_epoch_ms, rect_f_to_d2d, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect,
    update_layered_window_alpha_only,
};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_SHORTCUT_HINT_OVERLAY: &str = "Tools3000_ShortcutHintOverlay";

const GHOST_FADE_DISTANCE_DIP: f32 = 24.0;
const HIDDEN_LAYERED_ALPHA: u8 = 0;
const GHOST_FADE_ALPHA: u8 = 30;
const OPAQUE_LAYERED_ALPHA: u8 = 255;
const ANIM_TIMER_ID: usize = 0x5201;
const ANIM_INTERVAL_MS: u32 = 16;
const WATCHDOG_TIMER_ID: usize = 0x5202;
const WATCHDOG_INTERVAL_MS: u32 = 45;
// Expanded 展开态底部「? 收起为极简条」页脚度量（1:1 对齐 ShortcutHintOverlay.cpp:59-60）
const EXPANDED_FOOTER_GAP: f32 = 10.0;
const EXPANDED_FOOTER_HEIGHT: f32 = 24.0;

// Obsidian Ink 右端/页脚微晶芯片色值（1:1 对齐 CaptureHudPalette.h）
const TOGGLE_CHIP_BG: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.10);
const TOGGLE_CHIP_BORDER: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.20);
const TOGGLE_CHIP_TEXT: ColorF = ColorF::rgba(1.0, 1.0, 1.0, 0.96);

static HINT_HWND: AtomicIsize = AtomicIsize::new(0);
static HINT_EXPANDED: AtomicBool = AtomicBool::new(false);
/// 会话级 `/capture/showShortcutHints` 配置缓存：`-1` 未初始化，`0` 关闭，`1` 开启。
static SHORTCUT_HINTS_ENABLED_CACHE: AtomicI8 = AtomicI8::new(-1);
/// 统计配置读盘次数与实际重绘呈现次数（防回归测试验证热路径 0 读盘 + 签名命中 0 重绘）。
static SHORTCUT_HINT_CONFIG_DISK_READS: AtomicU64 = AtomicU64::new(0);
static SHORTCUT_HINT_PRESENT_COUNT: AtomicU64 = AtomicU64::new(0);

/// 快捷键微晶提示卡 10 种上下文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutHintContext {
    CaptureSelecting,
    CaptureDragging,
    CaptureSelected,
    CaptureMarking,
    CaptureMarkingNumber,
    CaptureEditingText,
    RecordSelecting,
    ScrollCapture,
    Recording,
    RecordingPaused,
}

/// 障碍物避让优先级（Soft：可适度让位；Hard：绝不重叠）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAvoidPriority {
    Soft,
    Hard,
}

#[derive(Debug, Clone, Copy)]
pub struct ShortcutObstacle {
    pub rect: RectF,
    pub priority: ShortcutAvoidPriority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutHintItem {
    pub key: String,
    pub label: String,
}

/// 快捷键提示卡内容与布局状态签名：签名未变直接 0 重绘短路，消灭热路径冗余 DIB 重绘。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ShortcutHintContentSignature {
    context: ShortcutHintContext,
    expanded: bool,
    work_area: RectI,
    scale_bucket: i32,
    enabled: bool,
    lang_id: u8,
    theme_bits: u8,
}

#[derive(Debug, Clone, Default)]
struct HintRuntimeState {
    context: Option<ShortcutHintContext>,
    custom_override: Option<ShortcutHintItem>,
    work_area: RectI,
    rect: RectI,
    toggle_chip_local: RectF,
    ui_scale: f32,
    obstacles: Vec<ShortcutObstacle>,
    current_alpha: u8,
    target_alpha: u8,
    anim_alpha: f32,
    anim_x: f32,
    anim_y: f32,
    last_anim_ms: u64,
    animating: bool,
    expanded: bool,
    last_content_sig: Option<ShortcutHintContentSignature>,
    cached_size_wh: (i32, i32),
    last_presented_sig: Option<(ShortcutHintContentSignature, RectI)>,
}

fn hint_state() -> &'static Mutex<HintRuntimeState> {
    static INST: OnceLock<Mutex<HintRuntimeState>> = OnceLock::new();
    INST.get_or_init(|| Mutex::new(HintRuntimeState::default()))
}

/// 查询当前显示中的快捷键提示卡屏幕外框（供 Size HUD / Loupe 互相避让）。
pub fn current_shortcut_hint_rect() -> RectF {
    if HINT_HWND.load(Ordering::Acquire) == 0 {
        return RectF::default();
    }
    hint_state()
        .lock()
        .ok()
        .filter(|st| st.current_alpha > 0 && st.rect.width() > 0 && st.rect.height() > 0)
        .map(|st| st.rect.to_rect_f())
        .unwrap_or_default()
}

fn read_shortcut_hints_enabled_from_disk() -> bool {
    SHORTCUT_HINT_CONFIG_DISK_READS.fetch_add(1, Ordering::Relaxed);
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg_path = app_dir.join("config").join("config.json");
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return true;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return true;
    };
    val.get("capture")
        .and_then(|c| c.get("showShortcutHints"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// 主动刷新 `/capture/showShortcutHints` 会话级缓存（仅在配置变更回调或冷启动时调用）。
pub fn refresh_shortcut_hints_enabled_cache() -> bool {
    let enabled = read_shortcut_hints_enabled_from_disk();
    SHORTCUT_HINTS_ENABLED_CACHE.store(i8::from(enabled), Ordering::Release);
    if !enabled {
        hide_shortcut_hint_window();
    }
    enabled
}

/// 直接写入 `/capture/showShortcutHints` 会话级缓存（零磁盘 IO，供配置热同步回调复用）。
pub fn set_shortcut_hints_enabled_cache(enabled: bool) {
    let prev = SHORTCUT_HINTS_ENABLED_CACHE.swap(i8::from(enabled), Ordering::AcqRel);
    if !enabled && prev != 0 {
        hide_shortcut_hint_window();
    } else if prev != i8::from(enabled)
        && let Ok(mut st) = hint_state().lock()
    {
        st.last_presented_sig = None;
    }
}

/// 清空 `/capture/showShortcutHints` 会话级缓存，迫使下次按需重读（冷路径/单测用）。
#[allow(dead_code)]
pub fn invalidate_shortcut_hints_enabled_cache() {
    SHORTCUT_HINTS_ENABLED_CACHE.store(-1, Ordering::Release);
}

/// 查询 `/capture/showShortcutHints` 会话级缓存（热路径绝对 0 磁盘 IO，首次冷路径加载一次）。
pub fn is_shortcut_hints_enabled_in_config() -> bool {
    let cached = SHORTCUT_HINTS_ENABLED_CACHE.load(Ordering::Acquire);
    if cached >= 0 {
        return cached != 0;
    }
    let enabled = read_shortcut_hints_enabled_from_disk();
    SHORTCUT_HINTS_ENABLED_CACHE.store(i8::from(enabled), Ordering::Release);
    enabled
}

/// 若当前快捷键提示条正处于录屏上下文，则安全隐藏并清理定时器（不影响截屏上下文）。
pub fn hide_shortcut_hint_if_recording() {
    let is_recording_ctx = hint_state().lock().ok().is_some_and(|st| {
        matches!(
            st.context,
            Some(ShortcutHintContext::Recording | ShortcutHintContext::RecordingPaused)
        )
    });
    if is_recording_ctx {
        hide_shortcut_hint_window();
    }
}

#[cfg(test)]
pub(crate) fn shortcut_hint_debug_state() -> (Option<ShortcutHintContext>, u8, bool) {
    hint_state()
        .lock()
        .ok()
        .map(|st| (st.context, st.current_alpha, st.last_presented_sig.is_some()))
        .unwrap_or((None, 0, false))
}

#[inline]
fn current_content_signature(
    ctx: ShortcutHintContext,
    expanded: bool,
    work_area: RectI,
    scale: f32,
    enabled: bool,
) -> ShortcutHintContentSignature {
    let lang_id = OverlayI18n::global().current_language() as u8;
    let snap = OverlayThemeHub::global().snapshot();
    let theme_bits =
        (u8::from(snap.effective_dark)) | (u8::from(snap.capabilities.high_contrast) << 1);
    ShortcutHintContentSignature {
        context: ctx,
        expanded,
        work_area,
        scale_bucket: (scale * 100.0).round() as i32,
        enabled,
        lang_id,
        theme_bits,
    }
}

pub fn context_supports_expand(ctx: ShortcutHintContext) -> bool {
    !matches!(
        ctx,
        ShortcutHintContext::Recording | ShortcutHintContext::RecordingPaused
    )
}

pub fn header_title_for_context(ctx: ShortcutHintContext) -> String {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => i18n.tr("智能寻窗与像素取色", "Window Snap & Pixel Color"),
        ShortcutHintContext::CaptureDragging => i18n.tr("拖拽框选区域", "Drag Region Selection"),
        ShortcutHintContext::CaptureSelected => i18n.tr("选区微调与快捷标注", "Selection & Quick Markup"),
        ShortcutHintContext::CaptureMarking => i18n.tr("图形绘制与几何约束", "Drawing & Snap Modifiers"),
        ShortcutHintContext::CaptureMarkingNumber => i18n.tr("序号标记与引线模式", "Step Badge & Leader Arrow"),
        ShortcutHintContext::CaptureEditingText => i18n.tr("富文本原地编辑", "Rich Text In-Place Editing"),
        ShortcutHintContext::RecordSelecting => i18n.tr("区域录屏取景", "Screen Recording Region"),
        ShortcutHintContext::ScrollCapture => i18n.tr("智能滚动长截图", "Scrolling Long Capture"),
        ShortcutHintContext::Recording => i18n.tr("屏幕录制进行中", "Recording Active"),
        ShortcutHintContext::RecordingPaused => i18n.tr("屏幕录制已暂停", "Recording Paused"),
    }
}

/// 1:1 复刻 `main:ShortcutHintOverlay.cpp::compactItemsFor` 全部 10 上下文极简单行词条。
pub fn compact_items_for_context(ctx: ShortcutHintContext) -> Vec<ShortcutHintItem> {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选", "Select") },
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("选窗口", "Window") },
            ShortcutHintItem { key: "C".into(), label: i18n.tr("取色", "Color") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureDragging => vec![
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("微调", "Nudge") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("对齐", "Snap") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("平移", "Pan") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::CaptureSelected => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("复制并保存", "Copy & save") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 微调", "1px nudge") },
            ShortcutHintItem { key: i18n.tr("Ctrl+框外拖", "Ctrl+Drag"), label: i18n.tr("拼图", "Collage") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("圆角", "Radius") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureMarking => vec![
            ShortcutHintItem { key: i18n.tr("滚轮", "Wheel"), label: i18n.tr("粗细", "Size") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("正圆/45°", "Snap 45°") },
            ShortcutHintItem { key: "Ctrl+Z".into(), label: i18n.tr("撤销", "Undo") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出工具", "Exit tool") },
        ],
        ShortcutHintContext::CaptureMarkingNumber => vec![
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("序号", "Badge") },
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("引线", "Leader") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("增减", "- / +") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::CaptureEditingText => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("换行", "Newline") },
            ShortcutHintItem { key: "Ctrl+Enter".into(), label: i18n.tr("完成", "Done") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::RecordSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选", "Select") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("平移", "Pan") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("确认", "Confirm") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出", "Exit") },
        ],
        ShortcutHintContext::ScrollCapture => vec![
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("暂停", "Pause") },
            ShortcutHintItem { key: "↑↓←→".into(), label: i18n.tr("平移抓帧", "Pan") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("完成", "Done") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::Recording => vec![
            ShortcutHintItem { key: "Ctrl+Shift+P".into(), label: i18n.tr("暂停录制", "Pause") },
            ShortcutHintItem { key: "Alt+Shift+R".into(), label: i18n.tr("停止并保存", "Stop and save") },
        ],
        ShortcutHintContext::RecordingPaused => vec![
            ShortcutHintItem { key: "Ctrl+Shift+P".into(), label: i18n.tr("继续录制", "Resume") },
            ShortcutHintItem { key: "Alt+Shift+R".into(), label: i18n.tr("停止并保存", "Stop and save") },
        ],
    }
}

/// 1:1 复刻 `main:ShortcutHintOverlay.cpp::itemsFor` 全部 10 上下文完整展开词条。
pub fn expanded_items_for_context(ctx: ShortcutHintContext) -> Vec<ShortcutHintItem> {
    let i18n = OverlayI18n::global();
    match ctx {
        ShortcutHintContext::CaptureSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选区域", "Select area") },
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("智能选窗", "Auto window") },
            ShortcutHintItem { key: i18n.tr("Tab / 滚轮", "Tab / Wheel"), label: i18n.tr("切换窗口层级", "Window hierarchy") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 像素微调", "1px cursor nudge") },
            ShortcutHintItem { key: "C".into(), label: i18n.tr("复制色值 (C / K)", "Copy color (C / K)") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("单按切换色制", "Tap to cycle format") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("按住平移", "Hold to pan") },
            ShortcutHintItem { key: "Ctrl+A / Esc".into(), label: i18n.tr("全屏 / 退出", "Full screen / Exit") },
        ],
        ShortcutHintContext::CaptureDragging => vec![
            ShortcutHintItem { key: "W/A/S/D".into(), label: i18n.tr("移动鼠标光标", "Move cursor") },
            ShortcutHintItem { key: "Shift / Tab".into(), label: i18n.tr("切换吸附 / 辅助微调", "Toggle snap / nudge") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("按住平移选区", "Hold to pan") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::CaptureSelected => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("复制并保存", "Copy & save") },
            ShortcutHintItem { key: i18n.tr("Ctrl+框外拖动", "Ctrl+Drag outside"), label: i18n.tr("多区拼图", "Collage") },
            ShortcutHintItem { key: "O".into(), label: i18n.tr("提取文字 (OCR)", "Extract text (OCR)") },
            ShortcutHintItem { key: "I".into(), label: i18n.tr("原位翻译", "Translate in-place") },
            ShortcutHintItem { key: "Q".into(), label: i18n.tr("识别二维码", "Scan QR code") },
            ShortcutHintItem { key: "P".into(), label: i18n.tr("贴图置顶", "Pin to screen") },
            ShortcutHintItem { key: "L".into(), label: i18n.tr("开始长截图", "Scrolling capture") },
            ShortcutHintItem { key: "Ctrl+S".into(), label: i18n.tr("另存为", "Save as") },
            ShortcutHintItem { key: "Ctrl+C".into(), label: i18n.tr("复制到剪贴板", "Copy to clipboard") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 微调移动", "1px nudge") },
            ShortcutHintItem { key: "Shift+WASD".into(), label: i18n.tr("尺寸微调", "Resize") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("圆角调节", "Corner radius") },
            ShortcutHintItem { key: "C / K".into(), label: i18n.tr("吸取像素色", "Pick pixel color") },
            ShortcutHintItem { key: i18n.tr("右键 / Esc", "R-Click / Esc"), label: i18n.tr("重选 / 退出", "Reselect / Exit") },
        ],
        ShortcutHintContext::CaptureMarking => vec![
            ShortcutHintItem { key: i18n.tr("滚轮 / + -", "Wheel / + -"), label: i18n.tr("调节笔触粗细", "Stroke width") },
            ShortcutHintItem { key: "Shift".into(), label: i18n.tr("约束正圆 / 45°", "Snap 0°/45°/90°") },
            ShortcutHintItem { key: "1 ~ 7".into(), label: i18n.tr("切换预设画笔色", "Preset colors") },
            ShortcutHintItem { key: "Ctrl+Z / Y".into(), label: i18n.tr("撤销 / 重做", "Undo / Redo") },
            ShortcutHintItem { key: "Delete".into(), label: i18n.tr("删除选中标注", "Delete element") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出当前工具", "Exit current tool") },
        ],
        ShortcutHintContext::CaptureMarkingNumber => vec![
            ShortcutHintItem { key: i18n.tr("单击", "Click"), label: i18n.tr("放置序号徽章", "Place badge") },
            ShortcutHintItem { key: i18n.tr("按住拖拽", "Drag"), label: i18n.tr("引出指示箭头", "Leader arrow") },
            ShortcutHintItem { key: "[ / ]".into(), label: i18n.tr("递减 / 递增序号", "Number - / +") },
            ShortcutHintItem { key: "+ / -".into(), label: i18n.tr("缩放序号尺寸", "Scale badge") },
            ShortcutHintItem { key: "Ctrl+Z".into(), label: i18n.tr("撤销上一步", "Undo") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出序号模式", "Exit step mode") },
        ],
        ShortcutHintContext::CaptureEditingText => vec![
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("插入换行", "Insert newline") },
            ShortcutHintItem { key: "Ctrl+Enter".into(), label: i18n.tr("完成文本编辑", "Finish editing") },
            ShortcutHintItem { key: i18n.tr("Ctrl+A / 拖拽", "Ctrl+A / Drag"), label: i18n.tr("选中文本片段", "Select text") },
            ShortcutHintItem { key: "Ctrl+C / V".into(), label: i18n.tr("复制 / 粘贴", "Copy / Paste") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("退出编辑", "Exit editing") },
        ],
        ShortcutHintContext::RecordSelecting => vec![
            ShortcutHintItem { key: i18n.tr("拖拽", "Drag"), label: i18n.tr("框选录制区域", "Select area") },
            ShortcutHintItem { key: i18n.tr("Tab / 滚轮", "Tab / Wheel"), label: i18n.tr("切换窗口层级", "Window hierarchy") },
            ShortcutHintItem { key: "WASD".into(), label: i18n.tr("1px 像素微调", "1px nudge") },
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("按住平移", "Hold to pan") },
            ShortcutHintItem { key: "Ctrl+A".into(), label: i18n.tr("全屏录制区域", "Full screen") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("确认录制区域", "Confirm area") },
            ShortcutHintItem { key: "Shift+1~5".into(), label: i18n.tr("锁定宽高比例", "Aspect ratio") },
            ShortcutHintItem { key: i18n.tr("右键 / Esc", "R-Click / Esc"), label: i18n.tr("重选 / 退出", "Reselect / Exit") },
        ],
        ShortcutHintContext::ScrollCapture => vec![
            ShortcutHintItem { key: "Space".into(), label: i18n.tr("暂停自动滚动", "Pause auto-scroll") },
            ShortcutHintItem { key: "↑↓←→".into(), label: i18n.tr("方向键平移抓帧", "Arrow keys pan & capture") },
            ShortcutHintItem { key: "P".into(), label: i18n.tr("完成并贴图", "Finish and pin") },
            ShortcutHintItem { key: "Ctrl+S".into(), label: i18n.tr("完成并另存为", "Finish and save as") },
            ShortcutHintItem { key: "Ctrl+C".into(), label: i18n.tr("完成并复制", "Finish and copy") },
            ShortcutHintItem { key: "Enter".into(), label: i18n.tr("完成长截图", "Finish capture") },
            ShortcutHintItem { key: "Esc".into(), label: i18n.tr("取消", "Cancel") },
        ],
        ShortcutHintContext::Recording | ShortcutHintContext::RecordingPaused => {
            compact_items_for_context(ctx)
        }
    }
}

/// 判定光标距离窗口矩形是否小于 24 DIP（触发幽灵淡化 `alpha=30`）。
pub fn is_cursor_near_hint(rect: RectI, cursor: (i32, i32), scale: f32) -> bool {
    let pad = (GHOST_FADE_DISTANCE_DIP * scale.max(1.0)).round() as i32;
    cursor.0 >= rect.left - pad
        && cursor.0 <= rect.right + pad
        && cursor.1 >= rect.top - pad
        && cursor.1 <= rect.bottom + pad
}

/// `#509` 过滤合成光标避让盒（鼠标移动仅驱动近场淡隐，绝不驱赶胶囊满屏逃逸）。
pub fn is_synthetic_cursor_obstacle(
    obs: &ShortcutObstacle,
    cursor: Option<(i32, i32)>,
    scale: f32,
) -> bool {
    let Some((cx, cy)) = cursor else {
        return false;
    };
    if obs.priority != ShortcutAvoidPriority::Hard {
        return false;
    }
    let w = obs.rect.width();
    let h = obs.rect.height();
    if w <= 0.0 || h <= 0.0 || (w - h).abs() > 4.0 {
        return false;
    }
    let s = scale.max(1.0);
    let min_half = (54.0 * s).max(40.0);
    let max_half = 80.0 * s;
    let half = w * 0.5;
    if half < min_half || half > max_half {
        return false;
    }
    let ox = (obs.rect.left + obs.rect.right) * 0.5;
    let oy = (obs.rect.top + obs.rect.bottom) * 0.5;
    let tol = (8.0 * s).max(8.0);
    (ox - cx as f32).abs() <= tol && (oy - cy as f32).abs() <= tol
}

/// 判定 Soft 障碍物是否覆盖工作区全部 4 角（全屏截图/最大化窗口/全屏录屏选区豁免，恒保 `alpha=255`）。
pub fn is_global_coverage_obstacle(
    obs_rect: RectF,
    work: RectI,
    hud_w: i32,
    hud_h: i32,
    scale: f32,
) -> bool {
    let margin = (ShortcutHintMetrics::BASE_SCREEN_MARGIN * scale.max(1.0)).round();
    let corners = [
        RectF::from_xywh(work.left as f32 + margin, work.bottom as f32 - hud_h as f32 - margin, hud_w as f32, hud_h as f32),
        RectF::from_xywh(work.left as f32 + margin, work.top as f32 + margin, hud_w as f32, hud_h as f32),
        RectF::from_xywh(work.right as f32 - hud_w as f32 - margin, work.bottom as f32 - hud_h as f32 - margin, hud_w as f32, hud_h as f32),
        RectF::from_xywh(work.right as f32 - hud_w as f32 - margin, work.top as f32 + margin, hud_w as f32, hud_h as f32),
    ];
    corners.iter().all(|c| c.intersection_area(obs_rect) > 0.0)
}

/// 1:1 复刻 `main:ShortcutHintOverlay.cpp::resolveLayeredAlpha` 三级透视让路策略（兼容旧签名）。
pub fn resolve_layered_alpha(
    hud_bounds: RectI,
    work: RectI,
    obstacles: &[ShortcutObstacle],
    cursor: Option<(i32, i32)>,
    scale: f32,
) -> u8 {
    resolve_layered_alpha_ex(hud_bounds, work, obstacles, cursor, scale, false, None)
}

/// 完整版分级透视让路策略：
/// 1. 展开态 (`expanded == true`) 免除 Soft 选区淡隐，仅真实 Hard 交互浮层撞车时让路为 `0`；
/// 2. 光标位于 `[?]` 展开/收起芯片上时保持 `255` 满清晰可点（彻底打破近场淡隐导致 `[?]` 穿透自锁！）；
/// 3. 其余光标 `< 24 DIP` 或局部 Soft 重叠降为 `30`，全屏 Soft 选区豁免恒定 `255`。
pub fn resolve_layered_alpha_ex(
    hud_bounds: RectI,
    work: RectI,
    obstacles: &[ShortcutObstacle],
    cursor: Option<(i32, i32)>,
    scale: f32,
    expanded: bool,
    toggle_chip_screen: Option<RectF>,
) -> u8 {
    let hf = hud_bounds.to_rect_f();
    let safe_scale = scale.max(1.0);
    // 1. 最高优先级：与任意真实 Hard 浮层（工具栏/侧边栏/弹窗/放大镜/尺寸栏）仍相交 -> alpha = 0 零残影让路
    for obs in obstacles {
        if obs.priority != ShortcutAvoidPriority::Hard || !obs.rect.is_valid() {
            continue;
        }
        if is_synthetic_cursor_obstacle(obs, cursor, safe_scale) {
            continue;
        }
        if hf.intersection_area(obs.rect) > 0.0 {
            return HIDDEN_LAYERED_ALPHA;
        }
    }
    // 2. 光标悬停在 [?] 切换芯片上：保持不透明满清晰，彻底解决靠近即淡隐并被 WM_NCHITTEST 穿透自锁的 P0 缺陷
    if let (Some((cx, cy)), Some(chip)) = (cursor, toggle_chip_screen)
        && chip.is_valid()
        && chip
            .expand(4.0 * safe_scale, 4.0 * safe_scale)
            .contains_point(PointF::new(cx as f32, cy as f32))
    {
        return OPAQUE_LAYERED_ALPHA;
    }
    // 3. 展开态（用户主动查阅全表）免除光标淡隐与 Soft 选区重叠淡隐，确保用户从容查阅并点击「收起」
    if expanded {
        return OPAQUE_LAYERED_ALPHA;
    }
    // 4. 次优先级：光标进入 24 DIP 近场缓冲带 -> alpha = 30 轻透视
    if let Some(pt) = cursor
        && is_cursor_near_hint(hud_bounds, pt, safe_scale)
    {
        return GHOST_FADE_ALPHA;
    }
    // 5. 第三优先级：仅对局部 Soft 选区残余重叠降为 30，全屏选区豁免恒定 255
    let hw = hud_bounds.width();
    let hh = hud_bounds.height();
    for obs in obstacles {
        if obs.priority != ShortcutAvoidPriority::Soft || !obs.rect.is_valid() {
            continue;
        }
        if is_global_coverage_obstacle(obs.rect, work, hw, hh, safe_scale) {
            continue;
        }
        if hf.intersection_area(obs.rect) > 0.0 {
            return GHOST_FADE_ALPHA;
        }
    }
    OPAQUE_LAYERED_ALPHA
}

/// 纯函数：判断 `[?]` 展开/收起按钮在 `WM_NCHITTEST` 中是否可命中（仅在完全隐身 `alpha == 0` 时穿透，不再与 `GHOST_FADE_ALPHA` 自锁）。
#[inline]
pub fn should_hit_toggle_chip(current_alpha: u8, toggle_chip_local: RectF, client_pt: PointF) -> bool {
    current_alpha > HIDDEN_LAYERED_ALPHA
        && toggle_chip_local.is_valid()
        && toggle_chip_local.contains_point(client_pt)
}

/// 纯函数：60fps 指数阻尼步进（用于位置与透明度的顺滑收敛，收敛后立即停止定时器归零功耗）。
#[inline]
pub fn step_damped_value(current: f32, target: f32, dt_sec: f32, rate: f32, snap_eps: f32) -> (f32, bool) {
    let diff = target - current;
    if diff.abs() <= snap_eps {
        return (target, true);
    }
    let dt = dt_sec.clamp(0.001, 0.08);
    let factor = 1.0 - (-rate * dt).exp();
    let next = current + diff * factor;
    if (target - next).abs() <= snap_eps {
        (target, true)
    } else {
        (next, false)
    }
}

/// 通过 `UpdateLayeredWindow(..., ULW_ALPHA)` 原子更新分层窗口位置与 `SourceConstantAlpha`
/// （彻底替换必败的 `SetLayeredWindowAttributes`）。
fn apply_layered_position_and_alpha(hwnd: HWND, x: i32, y: i32, alpha: u8) {
    if hwnd.0.is_null() || cfg!(test) {
        return;
    }
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let dst = POINT { x, y };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst),
            None,
            None,
            None,
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .is_err()
        {
            update_layered_window_alpha_only(hwnd, alpha);
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
    }
}

fn toggle_chip_screen_rect(rect: RectI, toggle_chip_local: RectF) -> Option<RectF> {
    if !toggle_chip_local.is_valid() {
        return None;
    }
    Some(RectF::new(
        rect.left as f32 + toggle_chip_local.left,
        rect.top as f32 + toggle_chip_local.top,
        rect.left as f32 + toggle_chip_local.right,
        rect.top as f32 + toggle_chip_local.bottom,
    ))
}

/// 1:1 复刻 `main:ShortcutHintOverlay.cpp:1050-1155` 左下角首选 8 候选位 + 动态边避让 + 迟滞防抖。
fn resolve_avoidant_placement(
    w: i32,
    h: i32,
    work: RectI,
    obstacles: &[ShortcutObstacle],
    cursor: Option<(i32, i32)>,
    scale: f32,
    prev_rect: Option<RectI>,
) -> RectI {
    let margin = (ShortcutHintMetrics::BASE_SCREEN_MARGIN * scale.max(1.0)).round() as i32;
    let clamped_w = w.min((work.width() - margin * 2).max(120));
    let clamped_h = h.min((work.height() - margin * 2).max(40));

    let left_x = work.left + margin;
    let right_x = (work.right - clamped_w - margin).max(left_x);
    let center_x = (work.left + (work.width() - clamped_w) / 2).clamp(left_x, right_x);
    let top_y = work.top + margin;
    let bottom_y = (work.bottom - clamped_h - margin).max(top_y);
    let center_y = (work.top + (work.height() - clamped_h) / 2).clamp(top_y, bottom_y);

    // 1:1 首选顺序：1.左下 -> 2.左上 -> 3.右下 -> 4.右上 -> 5.底中 -> 6.顶中 -> 7.左中 -> 8.右中
    let mut candidates = vec![
        RectI::new(left_x, bottom_y, left_x + clamped_w, bottom_y + clamped_h),
        RectI::new(left_x, top_y, left_x + clamped_w, top_y + clamped_h),
        RectI::new(right_x, bottom_y, right_x + clamped_w, bottom_y + clamped_h),
        RectI::new(right_x, top_y, right_x + clamped_w, top_y + clamped_h),
        RectI::new(center_x, bottom_y, center_x + clamped_w, bottom_y + clamped_h),
        RectI::new(center_x, top_y, center_x + clamped_w, top_y + clamped_h),
        RectI::new(left_x, center_y, left_x + clamped_w, center_y + clamped_h),
        RectI::new(right_x, center_y, right_x + clamped_w, center_y + clamped_h),
    ];

    // 过滤 #509 合成光标盒与全屏 Soft 选区
    let effective: Vec<ShortcutObstacle> = obstacles
        .iter()
        .copied()
        .filter(|obs| {
            if !obs.rect.is_valid() {
                return false;
            }
            if is_synthetic_cursor_obstacle(obs, cursor, scale) {
                return false;
            }
            if obs.priority == ShortcutAvoidPriority::Soft
                && is_global_coverage_obstacle(obs.rect, work, clamped_w, clamped_h, scale)
            {
                return false;
            }
            true
        })
        .collect();

    // 障碍物四边动态推开候选位（避免 8 个固定角都被占据时被迫与工具栏相交）
    let gap = (12.0 * scale.max(1.0)).round() as i32;
    for obs in &effective {
        if obs.priority != ShortcutAvoidPriority::Hard {
            continue;
        }
        let oy_above = (obs.rect.top.floor() as i32 - clamped_h - gap).clamp(top_y, bottom_y);
        let oy_below = (obs.rect.bottom.ceil() as i32 + gap).clamp(top_y, bottom_y);
        let ox_left = (obs.rect.left.floor() as i32 - clamped_w - gap).clamp(left_x, right_x);
        let ox_right = (obs.rect.right.ceil() as i32 + gap).clamp(left_x, right_x);
        candidates.push(RectI::new(left_x, oy_above, left_x + clamped_w, oy_above + clamped_h));
        candidates.push(RectI::new(left_x, oy_below, left_x + clamped_w, oy_below + clamped_h));
        candidates.push(RectI::new(ox_right, bottom_y, ox_right + clamped_w, bottom_y + clamped_h));
        candidates.push(RectI::new(ox_left, bottom_y, ox_left + clamped_w, bottom_y + clamped_h));
    }

    let score = |cand: RectI, rank: usize| -> f32 {
        let cf = cand.to_rect_f();
        let mut hard_overlap = 0.0f32;
        let mut soft_overlap = 0.0f32;
        for obs in &effective {
            let area = cf.intersection_area(obs.rect);
            if area > 0.0 {
                match obs.priority {
                    ShortcutAvoidPriority::Hard => hard_overlap += area,
                    ShortcutAvoidPriority::Soft => soft_overlap += area,
                }
            }
        }
        let mut total = hard_overlap * 100.0 + soft_overlap + (rank as f32) * 18.0;
        // 迟滞防抖：若前一次锚点位于同工作区且几乎重合，给予稳定性减免
        if let Some(prev) = prev_rect
            && (prev.left - cand.left).abs() <= 4
            && (prev.top - cand.top).abs() <= 4
        {
            total -= 24.0;
        }
        total
    };

    let mut best = candidates[0];
    let mut best_score = f32::MAX;
    for (rank, cand) in candidates.into_iter().enumerate() {
        let s = score(cand, rank);
        if s < best_score {
            best_score = s;
            best = cand;
        }
    }
    best
}

fn measure_text_or_fallback(
    gfx: Option<&SharedGraphics>,
    text: &str,
    font_px: f32,
    weight: TextWeight,
) -> f32 {
    if let Some(g) = gfx {
        return measure_hud_text_width(g, text, font_px, weight, None);
    }
    text.chars()
        .map(|c| if c.is_ascii() { 0.56 * font_px } else { 0.96 * font_px })
        .sum::<f32>()
        + 2.0
}

type MeasuredShortcutHintItem = (ShortcutHintItem, f32, f32);
type CompactToggleSpec = (String, f32, f32);
type CompactLayoutMetrics = (Vec<MeasuredShortcutHintItem>, Option<CompactToggleSpec>, i32, i32);
type ExpandedLayoutMetrics = (Vec<MeasuredShortcutHintItem>, usize, f32, f32, f32, i32, i32);

fn compute_compact_layout_metrics(
    gfx: Option<&SharedGraphics>,
    items: &[ShortcutHintItem],
    show_toggle: bool,
    max_work_w: f32,
    scale: f32,
) -> CompactLayoutMetrics {
    let i18n = OverlayI18n::global();
    let key_font = (ShortcutHintMetrics::COMPACT_KEY_FONT * scale).max(11.8);
    let lbl_font = (ShortcutHintMetrics::COMPACT_LABEL_FONT * scale).max(11.8);
    let key_pad_x = ShortcutHintMetrics::COMPACT_KEY_PAD_X * scale;
    let key_min_w = ShortcutHintMetrics::COMPACT_KEY_MIN_WIDTH * scale;
    let lbl_gap = ShortcutHintMetrics::COMPACT_LABEL_GAP * scale;
    let item_gap = ShortcutHintMetrics::COMPACT_ITEM_GAP * scale;
    let pad_x = ShortcutHintMetrics::COMPACT_PAD_X * scale;
    let pad_y = ShortcutHintMetrics::COMPACT_PAD_Y * scale;
    let key_h = ShortcutHintMetrics::COMPACT_KEY_HEIGHT * scale;
    let shadow_pad = ShortcutHintMetrics::COMPACT_SHADOW_PADDING * scale;
    let toggle_gap = ShortcutHintMetrics::COMPACT_TOGGLE_GAP * scale;
    let chip_pad_x = ShortcutHintMetrics::COMPACT_CHIP_PAD_X * scale;

    let measure_item = |it: &ShortcutHintItem| -> (ShortcutHintItem, f32, f32) {
        let kw = (measure_text_or_fallback(gfx, &it.key, key_font, TextWeight::Bold) + key_pad_x * 2.0)
            .max(key_min_w);
        let lw = measure_text_or_fallback(gfx, &it.label, lbl_font, TextWeight::SemiBold) + 2.0 * scale;
        (it.clone(), kw, lw)
    };

    let mut measured: Vec<(ShortcutHintItem, f32, f32)> = items.iter().map(measure_item).collect();
    let q_w = (measure_text_or_fallback(gfx, "?", key_font, TextWeight::Bold) + 10.0 * scale)
        .max(18.0 * scale);

    let full_toggle_lbl = i18n.tr("全部快捷键", "All shortcuts");
    let short_toggle_lbl = i18n.tr("全部", "All");
    let mut toggle_lbl = full_toggle_lbl;

    let calc_total_card_w = |list: &[(ShortcutHintItem, f32, f32)], t_lbl: &str| -> (f32, f32) {
        let mut w = pad_x * 2.0;
        for (i, (_, kw, lw)) in list.iter().enumerate() {
            if i > 0 {
                w += item_gap;
            }
            w += *kw + lbl_gap + *lw;
        }
        let mut chip_w = 0.0;
        if show_toggle {
            let tlw = measure_text_or_fallback(gfx, t_lbl, lbl_font, TextWeight::SemiBold) + 2.0 * scale;
            chip_w = chip_pad_x * 2.0 + q_w + 5.0 * scale + tlw;
            w += toggle_gap * 2.0 + 1.0 * scale + chip_w;
        }
        (w, chip_w)
    };

    let max_card_w = (max_work_w - ShortcutHintMetrics::BASE_SCREEN_MARGIN * 2.0 * scale - shadow_pad * 2.0)
        .max(260.0 * scale);
    let (mut card_w, mut chip_w) = calc_total_card_w(&measured, &toggle_lbl);

    // 窄屏自愈：1) 芯片先退化为「? 全部」；2) 仍超宽则省略中间次要项，保留首尾核心操作
    if show_toggle && card_w > max_card_w {
        toggle_lbl = short_toggle_lbl;
        (card_w, chip_w) = calc_total_card_w(&measured, &toggle_lbl);
    }
    while card_w > max_card_w && measured.len() > 2 {
        let remove_idx = measured.len() - 2;
        measured.remove(remove_idx);
        (card_w, chip_w) = calc_total_card_w(&measured, &toggle_lbl);
    }

    let toggle_spec = show_toggle.then_some((toggle_lbl, q_w, chip_w));
    let total_w = (card_w + shadow_pad * 2.0).ceil() as i32;
    let total_h = (key_h + pad_y * 2.0 + shadow_pad * 2.0).ceil() as i32;
    (measured, toggle_spec, total_w.max(220), total_h.max(46))
}

fn compute_expanded_layout_metrics(
    gfx: Option<&SharedGraphics>,
    items: &[ShortcutHintItem],
    show_toggle: bool,
    scale: f32,
) -> ExpandedLayoutMetrics {
    let key_font = (ShortcutHintMetrics::BASE_KEY_FONT * scale).max(11.8);
    let lbl_font = (ShortcutHintMetrics::BASE_LABEL_FONT * scale).max(11.8);
    let key_pad_x = ShortcutHintMetrics::BASE_KEY_HORIZONTAL_PADDING * scale;
    let key_min_w = ShortcutHintMetrics::BASE_KEY_MIN_WIDTH * scale;
    let lbl_gap = ShortcutHintMetrics::BASE_LABEL_GAP * scale;
    let col_gap = ShortcutHintMetrics::BASE_COLUMN_GAP * scale;
    let pad_x = ShortcutHintMetrics::BASE_HORIZONTAL_PADDING * scale;
    let pad_y = ShortcutHintMetrics::BASE_VERTICAL_PADDING * scale;
    let key_h = ShortcutHintMetrics::BASE_KEY_HEIGHT * scale;
    let row_gap = ShortcutHintMetrics::BASE_ROW_GAP * scale;
    let shadow_pad = ShortcutHintMetrics::BASE_SHADOW_PADDING * scale;

    let measured: Vec<(ShortcutHintItem, f32, f32)> = items
        .iter()
        .map(|it| {
            // 1:1 对齐 main:ShortcutHintOverlay.cpp:852 (左右对称 keyPad * 2.0，零硬截断)
            let kw = (measure_text_or_fallback(gfx, &it.key, key_font, TextWeight::Bold)
                + key_pad_x * 2.0)
                .max(key_min_w);
            let lw = measure_text_or_fallback(gfx, &it.label, lbl_font, TextWeight::SemiBold)
                + 4.0 * scale;
            (it.clone(), kw, lw)
        })
        .collect();

    let cols = if measured.len() >= ShortcutHintMetrics::TWO_COLUMN_MIN_ITEMS {
        2
    } else {
        1
    };
    let rows = measured.len().div_ceil(cols);

    let mut max_key_col0 = key_min_w;
    let mut max_lbl_col0 = 80.0 * scale;
    let mut max_key_col1 = key_min_w;
    let mut max_lbl_col1 = 80.0 * scale;
    for (idx, (_, kw, lw)) in measured.iter().enumerate() {
        if cols == 2 && idx >= rows {
            max_key_col1 = max_key_col1.max(*kw);
            max_lbl_col1 = max_lbl_col1.max(*lw);
        } else {
            max_key_col0 = max_key_col0.max(*kw);
            max_lbl_col0 = max_lbl_col0.max(*lw);
        }
    }

    let col0_w = max_key_col0 + lbl_gap + max_lbl_col0;
    let col1_w = if cols == 2 {
        max_key_col1 + lbl_gap + max_lbl_col1
    } else {
        0.0
    };
    let card_w = pad_x * 2.0 + col0_w + if cols == 2 { col_gap + col1_w } else { 0.0 };
    let grid_h = if rows == 0 {
        0.0
    } else {
        (rows as f32) * key_h + ((rows - 1) as f32) * row_gap
    };
    let footer_h = if show_toggle {
        EXPANDED_FOOTER_GAP * scale
            + 1.0 * scale
            + EXPANDED_FOOTER_GAP * scale
            + EXPANDED_FOOTER_HEIGHT * scale
    } else {
        0.0
    };
    let card_h = pad_y * 2.0 + grid_h + footer_h;

    let total_w = (card_w + shadow_pad * 2.0).ceil() as i32;
    let total_h = (card_h + shadow_pad * 2.0).ceil() as i32;
    (
        measured,
        cols,
        max_key_col0,
        col0_w,
        max_key_col1,
        total_w.max(320),
        total_h.max(120),
    )
}

pub(crate) fn measure_compact_size(
    items: &[ShortcutHintItem],
    show_toggle: bool,
    scale: f32,
) -> (i32, i32) {
    let mut out = (260, 48);
    let _ = with_overlay_gfx(|gfx| {
        let (_, _, w, h) = compute_compact_layout_metrics(Some(gfx), items, show_toggle, 1920.0 * scale, scale);
        out = (w, h);
    });
    if out == (260, 48) {
        let (_, _, w, h) = compute_compact_layout_metrics(None, items, show_toggle, 1920.0 * scale, scale);
        out = (w, h);
    }
    out
}

/// 在目标显示器与避让障碍物约束下显示或刷新 `Tools3000_ShortcutHintOverlay`。
pub fn show_shortcut_hint_context(
    ctx: ShortcutHintContext,
    work_area: RectI,
    ui_scale: f32,
    obstacles: &[ShortcutObstacle],
) {
    let enabled = is_shortcut_hints_enabled_in_config();
    if !enabled {
        hide_shortcut_hint_window();
        return;
    }

    let scale = ui_scale.clamp(0.85, 6.0);
    let expanded = HINT_EXPANDED.load(Ordering::Acquire) && context_supports_expand(ctx);
    let content_sig = current_content_signature(ctx, expanded, work_area, scale, enabled);

    let (cached_size, prev_rect, prev_chip_local, prev_presented, prev_alpha, was_animating) =
        hint_state()
            .lock()
            .ok()
            .map(|st| {
                let sz = (st.last_content_sig == Some(content_sig) && st.cached_size_wh.0 > 0)
                    .then_some(st.cached_size_wh);
                let pr = (st.rect.width() > 0 && st.work_area == work_area).then_some(st.rect);
                (
                    sz,
                    pr,
                    st.toggle_chip_local,
                    st.last_presented_sig,
                    st.current_alpha,
                    st.animating,
                )
            })
            .unwrap_or((None, None, RectF::default(), None, 0, false));

    let show_toggle = context_supports_expand(ctx);
    let mut items_opt: Option<Vec<ShortcutHintItem>> = None;
    let size_wh = if let Some(sz) = cached_size {
        sz
    } else {
        let items = if expanded {
            expanded_items_for_context(ctx)
        } else {
            compact_items_for_context(ctx)
        };
        if items.is_empty() {
            hide_shortcut_hint_window();
            return;
        }
        let mut measured_wh = (0, 0);
        let _ = with_overlay_gfx(|gfx| {
            measured_wh = if expanded {
                let (_, _, _, _, _, w, h) =
                    compute_expanded_layout_metrics(Some(gfx), &items, show_toggle, scale);
                (w, h)
            } else {
                let (_, _, w, h) = compute_compact_layout_metrics(
                    Some(gfx),
                    &items,
                    show_toggle,
                    work_area.width().max(320) as f32,
                    scale,
                );
                (w, h)
            };
        });
        if measured_wh.0 <= 0 {
            measured_wh = if expanded {
                let (_, _, _, _, _, w, h) =
                    compute_expanded_layout_metrics(None, &items, show_toggle, scale);
                (w, h)
            } else {
                let (_, _, w, h) = compute_compact_layout_metrics(
                    None,
                    &items,
                    show_toggle,
                    work_area.width().max(320) as f32,
                    scale,
                );
                (w, h)
            };
        }
        items_opt = Some(items);
        measured_wh
    };

    let mut cur_pt = POINT::default();
    let has_cur = unsafe { GetCursorPos(&mut cur_pt) }.is_ok();
    let cursor_opt = has_cur.then_some((cur_pt.x, cur_pt.y));

    let placed = resolve_avoidant_placement(
        size_wh.0,
        size_wh.1,
        work_area,
        obstacles,
        cursor_opt,
        scale,
        prev_rect,
    );
    let chip_screen = toggle_chip_screen_rect(placed, prev_chip_local);
    let alpha = resolve_layered_alpha_ex(
        placed,
        work_area,
        obstacles,
        cursor_opt,
        scale,
        expanded,
        chip_screen,
    );

    let raw_hwnd = HINT_HWND.load(Ordering::Acquire);
    let hwnd_alive_visible = if cfg!(test) {
        prev_presented.is_some()
    } else {
        raw_hwnd != 0 && unsafe { IsWindowVisible(HWND(raw_hwnd as *mut _)).as_bool() }
    };

    // 状态签名去重短路：内容、DPI/工作区、展开态、开关均未变且窗体已呈现在屏 -> 0 D2D 重绘！
    if hwnd_alive_visible && let Some((prev_sig, prev_placed)) = prev_presented && prev_sig == content_sig {
        let same_size =
            prev_placed.width() == placed.width() && prev_placed.height() == placed.height();
        if same_size {
            let need_pos_or_alpha =
                prev_placed != placed || prev_alpha != alpha || was_animating;
            if let Ok(mut st) = hint_state().lock() {
                st.rect = placed;
                st.obstacles = obstacles.to_vec();
                st.current_alpha = alpha;
                st.target_alpha = alpha;
                st.anim_alpha = alpha as f32;
                st.anim_x = placed.left as f32;
                st.anim_y = placed.top as f32;
                st.animating = false;
                st.last_presented_sig = Some((content_sig, placed));
            }
            if need_pos_or_alpha && raw_hwnd != 0 {
                apply_layered_position_and_alpha(
                    HWND(raw_hwnd as *mut _),
                    placed.left,
                    placed.top,
                    alpha,
                );
            }
            return;
        }
    }

    let items = items_opt.unwrap_or_else(|| {
        if expanded {
            expanded_items_for_context(ctx)
        } else {
            compact_items_for_context(ctx)
        }
    });
    if items.is_empty() {
        hide_shortcut_hint_window();
        return;
    }

    if let Ok(mut st) = hint_state().lock() {
        st.context = Some(ctx);
        st.custom_override = None;
        st.work_area = work_area;
        st.rect = placed;
        st.ui_scale = scale;
        st.obstacles = obstacles.to_vec();
        st.current_alpha = alpha;
        st.target_alpha = alpha;
        st.anim_alpha = alpha as f32;
        st.anim_x = placed.left as f32;
        st.anim_y = placed.top as f32;
        st.last_anim_ms = now_epoch_ms();
        st.animating = false;
        st.expanded = expanded;
        st.last_content_sig = Some(content_sig);
        st.cached_size_wh = size_wh;
        st.last_presented_sig = None;
    }

    if present_hint_window(placed, scale, expanded, Some(ctx), &items, alpha).is_ok()
        && let Ok(mut st) = hint_state().lock()
    {
        st.last_presented_sig = Some((content_sig, placed));
    }
}

/// 兼容 `toast_and_queue::ShortcutHintOverlay` 委托接口：显示自定义组合键提示胶囊。
pub fn show_custom_shortcut_hint(combo: &str, description: &str, work_area: RectI) -> (RectI, usize) {
    let scale = crate::native_win::compute_effective_ui_scale_for_point((
        work_area.left + work_area.width() / 2,
        work_area.top + work_area.height() / 2,
    ))
    .clamp(0.85, 6.0);
    let item = ShortcutHintItem {
        key: combo.to_string(),
        label: description.to_string(),
    };
    let items = vec![item.clone()];
    let (w, h) = measure_compact_size(&items, false, scale);
    let placed = resolve_avoidant_placement(w, h, work_area, &[], None, scale, None);
    if let Ok(mut st) = hint_state().lock() {
        st.context = None;
        st.custom_override = Some(item);
        st.work_area = work_area;
        st.rect = placed;
        st.ui_scale = scale;
        st.obstacles.clear();
        st.current_alpha = OPAQUE_LAYERED_ALPHA;
        st.target_alpha = OPAQUE_LAYERED_ALPHA;
        st.anim_alpha = OPAQUE_LAYERED_ALPHA as f32;
        st.anim_x = placed.left as f32;
        st.anim_y = placed.top as f32;
        st.animating = false;
        st.expanded = false;
        st.last_content_sig = None;
        st.last_presented_sig = None;
    }
    let _ = present_hint_window(placed, scale, false, None, &items, OPAQUE_LAYERED_ALPHA);
    (placed, HINT_HWND.load(Ordering::Acquire) as usize)
}

/// 刷新光标近场幽灵淡化透明态（使用 `UpdateLayeredWindow` `SourceConstantAlpha` + 60fps 阻尼动画）。
pub fn update_shortcut_hint_cursor_fade(cursor: (i32, i32)) {
    let raw = HINT_HWND.load(Ordering::Acquire);
    if raw == 0 {
        return;
    }
    let mut start_anim = false;
    let mut immediate_apply: Option<(i32, i32, u8)> = None;
    {
        let Ok(mut st) = hint_state().lock() else {
            return;
        };
        let chip_screen = toggle_chip_screen_rect(st.rect, st.toggle_chip_local);
        let target = resolve_layered_alpha_ex(
            st.rect,
            st.work_area,
            &st.obstacles,
            Some(cursor),
            st.ui_scale,
            st.expanded,
            chip_screen,
        );
        st.target_alpha = target;
        let diff = (target as f32 - st.anim_alpha).abs();
        if diff <= 1.0 {
            st.anim_alpha = target as f32;
            if st.current_alpha != target {
                st.current_alpha = target;
                immediate_apply = Some((st.rect.left, st.rect.top, target));
            }
        } else if cfg!(test) {
            st.anim_alpha = target as f32;
            st.current_alpha = target;
        } else if !st.animating {
            st.animating = true;
            st.last_anim_ms = now_epoch_ms();
            start_anim = true;
        }
    }
    let hwnd = HWND(raw as *mut _);
    if let Some((x, y, alpha)) = immediate_apply {
        apply_layered_position_and_alpha(hwnd, x, y, alpha);
    }
    if start_anim {
        unsafe {
            let _ = SetTimer(Some(hwnd), ANIM_TIMER_ID, ANIM_INTERVAL_MS, None);
        }
    }
}

fn step_shortcut_hint_animation(hwnd: HWND) {
    let now = now_epoch_ms();
    let mut apply_args: Option<(i32, i32, u8)> = None;
    let mut done = false;
    if let Ok(mut st) = hint_state().lock() {
        let dt_ms = now.saturating_sub(st.last_anim_ms).clamp(1, 64);
        st.last_anim_ms = now;
        let dt_sec = dt_ms as f32 / 1000.0;
        let (next_a, a_done) =
            step_damped_value(st.anim_alpha, st.target_alpha as f32, dt_sec, 18.0, 0.8);
        let (next_x, x_done) =
            step_damped_value(st.anim_x, st.rect.left as f32, dt_sec, 20.0, 0.5);
        let (next_y, y_done) =
            step_damped_value(st.anim_y, st.rect.top as f32, dt_sec, 20.0, 0.5);
        st.anim_alpha = next_a;
        st.anim_x = next_x;
        st.anim_y = next_y;
        let next_u8 = next_a.round().clamp(0.0, 255.0) as u8;
        st.current_alpha = next_u8;
        apply_args = Some((next_x.round() as i32, next_y.round() as i32, next_u8));
        done = a_done && x_done && y_done;
        if done {
            st.animating = false;
        }
    }
    if let Some((x, y, a)) = apply_args {
        apply_layered_position_and_alpha(hwnd, x, y, a);
    }
    if done {
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
        }
    }
}

pub fn toggle_shortcut_hint_expanded() {
    let next = !HINT_EXPANDED.load(Ordering::Acquire);
    HINT_EXPANDED.store(next, Ordering::Release);
    let snapshot = hint_state()
        .lock()
        .ok()
        .and_then(|st| st.context.map(|c| (c, st.work_area, st.ui_scale, st.obstacles.clone())));
    if let Some((ctx, work, scale, obs)) = snapshot {
        show_shortcut_hint_context(ctx, work, scale, &obs);
    }
}

pub fn hide_shortcut_hint_window() {
    // 1:1 对齐 main:2131：隐藏退出时自动复位为极简单行胶囊态，避免下次截图残留大卡片
    HINT_EXPANDED.store(false, Ordering::Release);
    if let Ok(mut st) = hint_state().lock() {
        st.context = None;
        st.custom_override = None;
        st.obstacles.clear();
        st.current_alpha = 0;
        st.target_alpha = 0;
        st.anim_alpha = 0.0;
        st.animating = false;
        st.expanded = false;
        st.last_content_sig = None;
        st.cached_size_wh = (0, 0);
        st.last_presented_sig = None;
    }
    let raw = HINT_HWND.load(Ordering::Acquire);
    if raw != 0 {
        let hwnd = HWND(raw as *mut _);
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
            let _ = KillTimer(Some(hwnd), WATCHDOG_TIMER_ID);
        }
        hide_native_window("shortcut_hint_overlay", raw as usize);
    }
}

pub fn destroy_shortcut_hint_window() {
    HINT_EXPANDED.store(false, Ordering::Release);
    if let Ok(mut st) = hint_state().lock() {
        st.context = None;
        st.custom_override = None;
        st.obstacles.clear();
        st.current_alpha = 0;
        st.target_alpha = 0;
        st.anim_alpha = 0.0;
        st.animating = false;
        st.expanded = false;
        st.last_content_sig = None;
        st.cached_size_wh = (0, 0);
        st.last_presented_sig = None;
    }
    let raw = HINT_HWND.swap(0, Ordering::AcqRel);
    if raw != 0 {
        let hwnd = HWND(raw as *mut _);
        unsafe {
            let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
            let _ = KillTimer(Some(hwnd), WATCHDOG_TIMER_ID);
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// 1:1 复刻 `main:ShortcutHintOverlay.cpp::render` Obsidian Ink 黑曜石高定绘制（兼容 `visual_snapshot.rs` 签名）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_shortcut_hint_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    scale: f32,
    expanded: bool,
    ctx: Option<ShortcutHintContext>,
    items: &[ShortcutHintItem],
) -> RectF {
    let is_rtl = OverlayI18n::global().is_rtl();
    let show_toggle = ctx.is_some_and(context_supports_expand);
    let i18n = OverlayI18n::global();
    let is_hc = palette.is_high_contrast;
    let mut computed_toggle_rc = RectF::default();

    let pad = if expanded {
        ShortcutHintMetrics::BASE_SHADOW_PADDING
    } else {
        ShortcutHintMetrics::COMPACT_SHADOW_PADDING
    } * scale;
    let card_rc = RectF::new(pad, pad, (w - pad).max(pad + 1.0), (h - pad).max(pad + 1.0));
    let card_r = if expanded {
        ShortcutHintMetrics::BASE_CORNER_RADIUS * scale
    } else {
        ShortcutHintMetrics::COMPACT_CORNER_RADIUS * scale
    };

    // 1. 3~4 层柔和渐进外阴影（浅色桌面 0.85x / 深色桌面 1.15x）
    if !is_hc {
        let theme_shadow_scale = if palette.is_dark { 1.15 } else { 0.85 };
        let compact_steps: [(f32, f32, f32); 3] = [
            (1.0, 0.8, 0.11),
            (2.2, 2.4, 0.065),
            (3.6, 5.2, 0.032),
        ];
        let expanded_steps: [(f32, f32, f32); 4] = [
            (1.2, 0.8, 0.10),
            (2.5, 2.8, 0.060),
            (4.5, 6.2, 0.034),
            (6.5, 9.6, 0.018),
        ];
        let steps: &[(f32, f32, f32)] = if expanded {
            &expanded_steps
        } else {
            &compact_steps
        };
        for &(dy, exp, alpha) in steps {
            let a = (alpha * theme_shadow_scale).clamp(0.0, 0.45);
            if let Ok(sh_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, a)), None) } {
                let e = exp * scale;
                let s_rc = RectF::new(
                    card_rc.left - e,
                    card_rc.top - e + dy * scale,
                    card_rc.right + e,
                    card_rc.bottom + e + dy * scale,
                );
                unsafe {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(s_rc), card_r + e), &sh_br);
                }
            }
        }
    }

    // 2. Obsidian Ink 纯黑底板 + 双层刃口边（外层暗黑轮廓 + 内层 1px 清脆微白高光描边）
    let (bg_col, outer_bd_col, inner_bd_col, key_bg, key_bevel, key_bd, key_fg, lbl_fg, div_col) =
        if is_hc {
            (
                palette.panel_bg,
                palette.panel_border,
                palette.panel_border,
                palette.chip_bg,
                ColorF::TRANSPARENT,
                palette.chip_border,
                palette.chip_text,
                palette.primary_text,
                palette.divider,
            )
        } else {
            (
                CaptureHudPalette::SHORTCUT_PANEL_BG,
                CaptureHudPalette::SHORTCUT_PANEL_OUTER_BORDER,
                CaptureHudPalette::SHORTCUT_PANEL_BORDER,
                CaptureHudPalette::SHORTCUT_KEY_BG,
                CaptureHudPalette::SHORTCUT_KEY_BEVEL,
                CaptureHudPalette::SHORTCUT_KEY_BORDER,
                CaptureHudPalette::SHORTCUT_KEY_TEXT,
                CaptureHudPalette::SHORTCUT_LABEL_TEXT,
                CaptureHudPalette::SHORTCUT_DIVIDER,
            )
        };

    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(card_rc), card_r), &bg);
        }
    }
    if !is_hc
        && let Ok(obd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(outer_bd_col), None) }
    {
        let off = 0.5 * scale;
        let out_rc = RectF::new(
            card_rc.left - off,
            card_rc.top - off,
            card_rc.right + off,
            card_rc.bottom + off,
        );
        unsafe {
            rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(out_rc), card_r + off), &obd, 1.0 * scale, None);
        }
    }
    if let Ok(ibd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(inner_bd_col), None) } {
        let inset = 0.5 * scale;
        let in_rc = RectF::new(
            card_rc.left + inset,
            card_rc.top + inset,
            card_rc.right - inset,
            card_rc.bottom - inset,
        );
        unsafe {
            rt.DrawRoundedRectangle(
                &rounded_rect(rect_f_to_d2d(in_rc), (card_r - inset).max(1.0)),
                &ibd,
                if is_hc { 1.5 } else { 1.0 * scale },
                None,
            );
        }
    }

    let opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };

    if !expanded {
        // 3A. Compact 默认极简单行黑曜石胶囊
        let key_font = (ShortcutHintMetrics::COMPACT_KEY_FONT * scale).max(11.8);
        let lbl_font = (ShortcutHintMetrics::COMPACT_LABEL_FONT * scale).max(11.8);
        let key_h = ShortcutHintMetrics::COMPACT_KEY_HEIGHT * scale;
        let key_r = ShortcutHintMetrics::COMPACT_KEY_CORNER_RADIUS * scale;
        let lbl_gap = ShortcutHintMetrics::COMPACT_LABEL_GAP * scale;
        let item_gap = ShortcutHintMetrics::COMPACT_ITEM_GAP * scale;
        let toggle_gap = ShortcutHintMetrics::COMPACT_TOGGLE_GAP * scale;
        let cy = (card_rc.top + card_rc.bottom) * 0.5;

        let effective_max_work_w =
            card_rc.width() + ShortcutHintMetrics::BASE_SCREEN_MARGIN * 2.0 * scale + pad * 2.0 + 1.0;
        let (measured, toggle_spec, _, _) =
            compute_compact_layout_metrics(Some(gfx), items, show_toggle, effective_max_work_w, scale);

        let mut x = if is_rtl {
            card_rc.right - ShortcutHintMetrics::COMPACT_PAD_X * scale
        } else {
            card_rc.left + ShortcutHintMetrics::COMPACT_PAD_X * scale
        };
        let mut dot_xs: Vec<f32> = Vec::with_capacity(measured.len());

        for (idx, (item, kw, lw)) in measured.iter().enumerate() {
            if idx > 0 {
                let dot_x = if is_rtl {
                    x - item_gap * 0.5
                } else {
                    x + item_gap * 0.5
                };
                dot_xs.push(dot_x);
                x += if is_rtl { -item_gap } else { item_gap };
            }
            let key_rc = if is_rtl {
                RectF::new(x - *kw, cy - key_h * 0.5, x, cy + key_h * 0.5)
            } else {
                RectF::new(x, cy - key_h * 0.5, x + *kw, cy + key_h * 0.5)
            };
            draw_obsidian_keycap(
                gfx, rt, &item.key, key_rc, key_r, key_font, scale, key_bg, key_bevel, key_bd, key_fg,
            );

            let lbl_rc = if is_rtl {
                RectF::new(key_rc.left - lbl_gap - *lw - 2.0 * scale, key_rc.top, key_rc.left - lbl_gap, key_rc.bottom)
            } else {
                RectF::new(key_rc.right + lbl_gap, key_rc.top, key_rc.right + lbl_gap + *lw + 2.0 * scale, key_rc.bottom)
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &item.label,
                lbl_rc,
                lbl_fg,
                lbl_font,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &opts,
            );
            x = if is_rtl { key_rc.left - lbl_gap - *lw } else { key_rc.right + lbl_gap + *lw };
        }

        // 条目间克制微白圆点分隔 (#FFFFFF @ 0.18, r = 1.6 * scale)
        if let Ok(dot_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(div_col), None) } {
            let dr = ShortcutHintMetrics::COMPACT_DOT_RADIUS * scale;
            for dx in dot_xs {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: dx, y: cy },
                            radiusX: dr,
                            radiusY: dr,
                        },
                        &dot_br,
                    );
                }
            }
        }

        // 右端 1px 竖线 + 微晶玻璃芯片「[?] 全部快捷键」
        if let Some((t_lbl, q_w, chip_w)) = toggle_spec {
            let chip_h = ShortcutHintMetrics::COMPACT_CHIP_HEIGHT * scale;
            let div_x = if is_rtl {
                x - toggle_gap
            } else {
                x + toggle_gap
            };
            if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(div_col), None) } {
                let dpad = 9.0 * scale;
                unsafe {
                    rt.DrawLine(
                        Vector2 { x: div_x, y: card_rc.top + dpad },
                        Vector2 { x: div_x, y: card_rc.bottom - dpad },
                        &div_br,
                        1.0 * scale,
                        None,
                    );
                }
            }

            let chip_rc = if is_rtl {
                let right = div_x - toggle_gap;
                RectF::new((right - chip_w).max(card_rc.left + 8.0 * scale), cy - chip_h * 0.5, right, cy + chip_h * 0.5)
            } else {
                let left = div_x + toggle_gap;
                RectF::new(left, cy - chip_h * 0.5, (left + chip_w).min(card_rc.right - 8.0 * scale), cy + chip_h * 0.5)
            };
            draw_toggle_chip(
                gfx, rt, chip_rc, &t_lbl, q_w, 5.0 * scale, key_font, lbl_font, scale, is_hc, is_rtl,
                palette, key_bg, key_bevel, key_bd, key_fg,
            );
            computed_toggle_rc = chip_rc;
        }
    } else {
        // 3B. Expanded 展开完整双栏 Bento 卡片（1:1 对齐 ShortcutHintOverlay.cpp:1990-2062）
        let pad_x = ShortcutHintMetrics::BASE_HORIZONTAL_PADDING * scale;
        let pad_y = ShortcutHintMetrics::BASE_VERTICAL_PADDING * scale;
        let key_h = ShortcutHintMetrics::BASE_KEY_HEIGHT * scale;
        let key_r = ShortcutHintMetrics::BASE_KEY_CORNER_RADIUS * scale;
        let key_font = (ShortcutHintMetrics::BASE_KEY_FONT * scale).max(11.8);
        let lbl_font = (ShortcutHintMetrics::BASE_LABEL_FONT * scale).max(11.8);
        let lbl_gap = ShortcutHintMetrics::BASE_LABEL_GAP * scale;
        let row_gap = ShortcutHintMetrics::BASE_ROW_GAP * scale;
        let col_gap = ShortcutHintMetrics::BASE_COLUMN_GAP * scale;

        let (measured, cols, max_key_col0, col0_w, max_key_col1, _, _) =
            compute_expanded_layout_metrics(Some(gfx), items, show_toggle, scale);
        let rows = measured.len().div_ceil(cols);
        let chip_h = EXPANDED_FOOTER_HEIGHT * scale;
        let footer_div_y = card_rc.bottom - pad_y - chip_h - EXPANDED_FOOTER_GAP * scale;

        // 双栏中央 1px 竖向分隔线
        if cols == 2
            && let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(div_col), None) }
        {
            let col_div_x = card_rc.left + pad_x + col0_w + col_gap * 0.5;
            let div_top = card_rc.top + pad_y + 2.0 * scale;
            let div_bot = if show_toggle {
                footer_div_y - 8.0 * scale
            } else {
                card_rc.bottom - pad_y - 2.0 * scale
            };
            if div_bot > div_top {
                unsafe {
                    rt.DrawLine(
                        Vector2 { x: col_div_x, y: div_top },
                        Vector2 { x: col_div_x, y: div_bot },
                        &div_br,
                        1.0 * scale,
                        None,
                    );
                }
            }
        }

        // 列优先排布（左栏前半，右栏后半，对齐 main 双栏扫描动线）
        for (idx, (item, kw, lw)) in measured.iter().enumerate() {
            let (col, row) = if cols == 2 {
                if idx < rows {
                    (0usize, idx)
                } else {
                    (1usize, idx - rows)
                }
            } else {
                (0usize, idx)
            };
            let ry = card_rc.top + pad_y + (row as f32) * (key_h + row_gap);
            let col_left = card_rc.left + pad_x + if col == 1 { col0_w + col_gap } else { 0.0 };
            let key_slot_w = if col == 1 { max_key_col1 } else { max_key_col0 };

            let key_rc = RectF::from_xywh(col_left, ry, *kw, key_h);
            draw_obsidian_keycap(
                gfx, rt, &item.key, key_rc, key_r, key_font, scale, key_bg, key_bevel, key_bd, key_fg,
            );
            let lbl_x = col_left + key_slot_w + lbl_gap;
            let lbl_rc = RectF::new(lbl_x, ry, (lbl_x + *lw + 6.0 * scale).min(card_rc.right - pad_x), ry + key_h);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &item.label,
                lbl_rc,
                lbl_fg,
                lbl_font,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
                &opts,
            );
        }

        // 页脚 1px 水平分隔线 + 居中微晶芯片「[?] 收起为极简条」
        if show_toggle {
            if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(div_col), None) } {
                unsafe {
                    rt.DrawLine(
                        Vector2 { x: card_rc.left + pad_x, y: footer_div_y },
                        Vector2 { x: card_rc.right - pad_x, y: footer_div_y },
                        &div_br,
                        1.0 * scale,
                        None,
                    );
                }
            }
            let collapse_lbl = i18n.tr("收起为极简条", "Compact view");
            let c_key_font = (ShortcutHintMetrics::COMPACT_KEY_FONT * scale).max(11.8);
            let c_lbl_font = (ShortcutHintMetrics::COMPACT_LABEL_FONT * scale).max(11.8);
            let q_w = (measure_hud_text_width(gfx, "?", c_key_font, TextWeight::Bold, None) + 12.0 * scale)
                .max(20.0 * scale);
            let tlw = measure_hud_text_width(gfx, &collapse_lbl, c_lbl_font, TextWeight::SemiBold, None)
                + 4.0 * scale;
            let c_gap = 7.0 * scale;
            let chip_pad_x = ShortcutHintMetrics::COMPACT_CHIP_PAD_X * scale;
            let chip_w = chip_pad_x * 2.0 + q_w + c_gap + tlw;
            let chip_x = card_rc.left + (card_rc.width() - chip_w) * 0.5;
            let chip_y = footer_div_y + EXPANDED_FOOTER_GAP * scale;
            let chip_rc = RectF::from_xywh(chip_x, chip_y, chip_w, chip_h);
            draw_toggle_chip(
                gfx, rt, chip_rc, &collapse_lbl, q_w, c_gap, c_key_font, c_lbl_font, scale, is_hc, is_rtl,
                palette, key_bg, key_bevel, key_bd, key_fg,
            );
            computed_toggle_rc = chip_rc;
        }
    }

    computed_toggle_rc
}

#[allow(clippy::too_many_arguments)]
fn draw_toggle_chip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    chip_rc: RectF,
    label: &str,
    q_w: f32,
    q_gap: f32,
    key_font: f32,
    lbl_font: f32,
    scale: f32,
    is_hc: bool,
    is_rtl: bool,
    palette: &t3k_graphics::ThemePalette,
    key_bg: ColorF,
    key_bevel: ColorF,
    key_bd: ColorF,
    key_fg: ColorF,
) {
    let chip_r = ShortcutHintMetrics::COMPACT_CHIP_CORNER_RADIUS * scale;
    let bg_col = if is_hc { palette.chip_bg } else { TOGGLE_CHIP_BG };
    let bd_col = if is_hc { palette.chip_border } else { TOGGLE_CHIP_BORDER };
    let txt_col = if is_hc { palette.chip_text } else { TOGGLE_CHIP_TEXT };

    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) }
        && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bd_col), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(chip_rc), chip_r);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 0.9 * scale, None);
        }
    }
    let chip_pad_x = ShortcutHintMetrics::COMPACT_CHIP_PAD_X * scale;
    let q_inset = 2.0 * scale;
    let (q_rc, lbl_rc) = if is_rtl {
        let q = RectF::new(
            chip_rc.right - chip_pad_x - q_w,
            chip_rc.top + q_inset,
            chip_rc.right - chip_pad_x,
            chip_rc.bottom - q_inset,
        );
        let l = RectF::new(chip_rc.left + 4.0 * scale, chip_rc.top, q.left - q_gap, chip_rc.bottom);
        (q, l)
    } else {
        let q = RectF::new(
            chip_rc.left + chip_pad_x,
            chip_rc.top + q_inset,
            chip_rc.left + chip_pad_x + q_w,
            chip_rc.bottom - q_inset,
        );
        let l = RectF::new(q.right + q_gap, chip_rc.top, chip_rc.right - 4.0 * scale, chip_rc.bottom);
        (q, l)
    };
    draw_obsidian_keycap(
        gfx, rt, "?", q_rc, 4.0 * scale, key_font, scale, key_bg, key_bevel, key_bd, key_fg,
    );
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        label,
        lbl_rc,
        txt_col,
        lbl_font,
        TextWeight::SemiBold,
        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_obsidian_keycap(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    rect: RectF,
    radius: f32,
    font_px: f32,
    scale: f32,
    bg: ColorF,
    bevel: ColorF,
    border: ColorF,
    fg: ColorF,
) {
    // 物理微凸暗棱底座（+0.8..+1.2*scale 下沉暗影）
    if bevel.a > 0.01
        && let Ok(bv) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bevel), None) }
    {
        let bevel_rc = RectF::new(
            rect.left,
            rect.top + 0.8 * scale,
            rect.right,
            rect.bottom + 1.2 * scale,
        );
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(bevel_rc), radius), &bv);
        }
    }
    if let Ok(b_bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) }
        && let Ok(b_bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(rect), radius);
        unsafe {
            rt.FillRoundedRectangle(&rr, &b_bg);
            rt.DrawRoundedRectangle(&rr, &b_bd, 0.9 * scale, None);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        rect,
        fg,
        font_px,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            allow_rtl: false,
            ..Default::default()
        },
    );
}

fn present_hint_window(
    rect: RectI,
    scale: f32,
    expanded: bool,
    ctx: Option<ShortcutHintContext>,
    items: &[ShortcutHintItem],
    alpha: u8,
) -> Result<(), String> {
    let mut raw = HINT_HWND.load(Ordering::Acquire) as usize;
    let hide_assist = crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut raw,
        CLASS_SHORTCUT_HINT_OVERLAY,
        "Tools3000 Shortcut Hint",
        Some(hint_overlay_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        true,
        hide_assist,
        0,
    )?;
    crate::capture_visibility::apply_category_display_affinity(
        hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
    );
    HINT_HWND.store(hwnd.0 as isize, Ordering::Release);

    // 经通用 DComp B 档硬件表面呈递（不抓桌面白毛玻璃，保留纯正 Obsidian Ink 透黑与柔和外投影）
    let mut computed_toggle_rc = RectF::default();
    crate::dcomp_surface::present_dcomp_or_layered_d2d_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        "shortcut_hint_overlay",
        hwnd,
        rect,
        12,
        alpha,
        true,
        None,
        |gfx, rt, palette, _style| {
            let w = rect.width().max(1) as f32;
            let h = rect.height().max(1) as f32;
            computed_toggle_rc = draw_shortcut_hint_scene_d2d(
                gfx, rt, palette, w, h, scale, expanded, ctx, items,
            );
        },
    )?;

    SHORTCUT_HINT_PRESENT_COUNT.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut st) = hint_state().lock() {
        st.toggle_chip_local = computed_toggle_rc;
    }

    // present_layered_d2d_window 已在 UpdateLayeredWindow 成功后原子 SetWindowPos(SWP_SHOWWINDOW)，
    // 此处严禁重复调用冗余 SetWindowPos / ShowWindow，仅启动 45ms 近场淡隐 Watchdog 定时器。
    if !cfg!(test) {
        unsafe {
            let _ = SetTimer(Some(hwnd), WATCHDOG_TIMER_ID, WATCHDOG_INTERVAL_MS, None);
        }
    }
    Ok(())
}

unsafe extern "system" fn hint_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let hit_toggle = hint_state().lock().ok().is_some_and(|st| {
                should_hit_toggle_chip(
                    st.current_alpha,
                    st.toggle_chip_local,
                    PointF::new(pt.x as f32, pt.y as f32),
                )
            });
            if hit_toggle {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_TIMER => {
            if wparam.0 == ANIM_TIMER_ID {
                step_shortcut_hint_animation(hwnd);
            } else if wparam.0 == WATCHDOG_TIMER_ID {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    update_shortcut_hint_cursor_fade((pt.x, pt.y));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                update_shortcut_hint_cursor_fade((pt.x, pt.y));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let hit_toggle = hint_state().lock().ok().is_some_and(|st| {
                should_hit_toggle_chip(
                    st.current_alpha,
                    st.toggle_chip_local,
                    PointF::new(x, y),
                )
            });
            if hit_toggle {
                toggle_shortcut_hint_expanded();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
                let _ = KillTimer(Some(hwnd), WATCHDOG_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), ANIM_TIMER_ID);
                let _ = KillTimer(Some(hwnd), WATCHDOG_TIMER_ID);
            }
            HINT_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_hint_10_contexts_default_bottom_left_and_tier_alpha_work() {
        let all = [
            ShortcutHintContext::CaptureSelecting,
            ShortcutHintContext::CaptureDragging,
            ShortcutHintContext::CaptureSelected,
            ShortcutHintContext::CaptureMarking,
            ShortcutHintContext::CaptureMarkingNumber,
            ShortcutHintContext::CaptureEditingText,
            ShortcutHintContext::RecordSelecting,
            ShortcutHintContext::ScrollCapture,
            ShortcutHintContext::Recording,
            ShortcutHintContext::RecordingPaused,
        ];
        for ctx in all {
            assert!(!header_title_for_context(ctx).is_empty());
            assert!(!compact_items_for_context(ctx).is_empty());
            assert!(!expanded_items_for_context(ctx).is_empty());
        }
        // CaptureSelected 展开态必须完整涵盖多区拼图、OCR、翻译、二维码、贴图、长截图等条目
        let sel_exp = expanded_items_for_context(ShortcutHintContext::CaptureSelected);
        assert!(sel_exp.len() >= 12);
        let mark_exp = expanded_items_for_context(ShortcutHintContext::CaptureMarking);
        assert!(mark_exp.len() >= 6);
        let scroll_exp = expanded_items_for_context(ShortcutHintContext::ScrollCapture);
        assert!(scroll_exp.len() >= 6);

        // 无障碍物时默认首选左下角（1:1 对齐 main）
        let work = RectI::new(0, 0, 1920, 1040);
        let placed = resolve_avoidant_placement(420, 52, work, &[], None, 1.0, None);
        assert_eq!(placed.left, 24);
        assert_eq!(placed.bottom, 1040 - 24);

        // 左下角被 Hard 障碍物占据时自动切往左上角（候选 2）
        let bl_obs = [ShortcutObstacle {
            rect: RectF::new(0.0, 940.0, 520.0, 1040.0),
            priority: ShortcutAvoidPriority::Hard,
        }];
        let moved = resolve_avoidant_placement(420, 52, work, &bl_obs, None, 1.0, None);
        assert_eq!(moved.left, 24);
        assert_eq!(moved.top, 24);

        // 全屏 Soft 选区豁免 -> 仍保持 alpha = 255 满清晰
        let full_soft = [ShortcutObstacle {
            rect: work.to_rect_f(),
            priority: ShortcutAvoidPriority::Soft,
        }];
        assert!(is_global_coverage_obstacle(work.to_rect_f(), work, 420, 52, 1.0));
        assert_eq!(
            resolve_layered_alpha(placed, work, &full_soft, Some((960, 520)), 1.0),
            OPAQUE_LAYERED_ALPHA
        );

        // 光标进入 < 24 DIP 近场 -> alpha = 30
        assert_eq!(
            resolve_layered_alpha(placed, work, &[], Some((placed.left + 10, placed.top - 10)), 1.0),
            GHOST_FADE_ALPHA
        );

        // Hard 障碍物仍压盖 -> alpha = 0 彻底隐身零雾气残影
        let hard_hit = [ShortcutObstacle {
            rect: placed.to_rect_f(),
            priority: ShortcutAvoidPriority::Hard,
        }];
        assert_eq!(
            resolve_layered_alpha(placed, work, &hard_hit, None, 1.0),
            HIDDEN_LAYERED_ALPHA
        );

        // #509 合成光标盒不应被当作实体 Hard 障碍物驱赶胶囊
        let synth_cursor = ShortcutObstacle {
            rect: RectF::new(100.0 - 72.0, 980.0 - 72.0, 100.0 + 72.0, 980.0 + 72.0),
            priority: ShortcutAvoidPriority::Hard,
        };
        assert!(is_synthetic_cursor_obstacle(&synth_cursor, Some((100, 980)), 1.0));
    }

    #[test]
    fn shortcut_hint_toggle_chip_never_self_locks_and_expanded_ignores_soft_fade() {
        let work = RectI::new(0, 0, 1920, 1040);
        let placed = RectI::new(24, 964, 444, 1016);
        let chip_local = RectF::from_xywh(310.0, 12.0, 100.0, 28.0);
        let chip_screen = toggle_chip_screen_rect(placed, chip_local).unwrap();
        let chip_center = (
            ((chip_screen.left + chip_screen.right) * 0.5) as i32,
            ((chip_screen.top + chip_screen.bottom) * 0.5) as i32,
        );

        // 1. 悬停 [?] 展开按钮时保持满透明 (255)，且即使在淡隐态 (30) 也能被 WM_NCHITTEST 命中，绝不自锁
        assert_eq!(
            resolve_layered_alpha_ex(placed, work, &[], Some(chip_center), 1.0, false, Some(chip_screen)),
            OPAQUE_LAYERED_ALPHA
        );
        assert!(should_hit_toggle_chip(GHOST_FADE_ALPHA, chip_local, PointF::new(350.0, 24.0)));
        assert!(!should_hit_toggle_chip(HIDDEN_LAYERED_ALPHA, chip_local, PointF::new(350.0, 24.0)));

        // 2. 展开态下局部 Soft 选区覆盖不压暗快捷键全表；Hard 工具栏覆盖仍退避至 0
        let local_soft = [ShortcutObstacle {
            rect: RectF::new(10.0, 900.0, 480.0, 1030.0),
            priority: ShortcutAvoidPriority::Soft,
        }];
        assert_eq!(
            resolve_layered_alpha_ex(placed, work, &local_soft, Some((100, 980)), 1.0, true, Some(chip_screen)),
            OPAQUE_LAYERED_ALPHA
        );
        let hard_bar = [ShortcutObstacle {
            rect: placed.to_rect_f(),
            priority: ShortcutAvoidPriority::Hard,
        }];
        assert_eq!(
            resolve_layered_alpha_ex(placed, work, &hard_bar, Some(chip_center), 1.0, true, Some(chip_screen)),
            HIDDEN_LAYERED_ALPHA
        );

        // 3. 阻尼动画单调收敛至目标值
        let mut a = 255.0;
        let mut done = false;
        for _ in 0..40 {
            let (na, d) = step_damped_value(a, 30.0, 0.016, 18.0, 0.8);
            assert!(na <= a);
            a = na;
            done = d;
            if done {
                break;
            }
        }
        assert!(done);
        assert_eq!(a, 30.0);
    }

    #[test]
    fn shortcut_hint_config_cache_avoids_hot_path_disk_io_and_dedupes_identical_signature() {
        let _ui_guard = crate::native_win::lock_test_ui();
        hide_shortcut_hint_window();
        set_shortcut_hints_enabled_cache(true);

        let disk_before = SHORTCUT_HINT_CONFIG_DISK_READS.load(Ordering::Relaxed);
        let present_before = SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed);
        let work = RectI::new(0, 0, 1920, 1040);

        // 首次展示触发 1 次呈现，0 次读盘
        show_shortcut_hint_context(ShortcutHintContext::CaptureSelected, work, 1.5, &[]);
        assert_eq!(
            SHORTCUT_HINT_CONFIG_DISK_READS.load(Ordering::Relaxed),
            disk_before,
            "hot path must not read config.json from disk"
        );
        assert_eq!(
            SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed),
            present_before + 1
        );

        // 相同签名重复调用 10 次 -> 0 次读盘、0 次重绘短路
        for _ in 0..10 {
            show_shortcut_hint_context(ShortcutHintContext::CaptureSelected, work, 1.5, &[]);
        }
        assert_eq!(
            SHORTCUT_HINT_CONFIG_DISK_READS.load(Ordering::Relaxed),
            disk_before
        );
        assert_eq!(
            SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed),
            present_before + 1,
            "identical signature must short-circuit with zero redraws"
        );

        // 上下文或 DPI 变更时必须触发重新呈现
        show_shortcut_hint_context(ShortcutHintContext::CaptureEditingText, work, 1.5, &[]);
        assert_eq!(
            SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed),
            present_before + 2
        );
        show_shortcut_hint_context(ShortcutHintContext::CaptureEditingText, work, 2.0, &[]);
        assert_eq!(
            SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed),
            present_before + 3
        );

        // 配置热关停立即隐藏且不再呈现
        set_shortcut_hints_enabled_cache(false);
        show_shortcut_hint_context(ShortcutHintContext::CaptureSelected, work, 1.5, &[]);
        assert_eq!(
            SHORTCUT_HINT_PRESENT_COUNT.load(Ordering::Relaxed),
            present_before + 3
        );
        assert_eq!(shortcut_hint_debug_state(), (None, 0, false));

        // 恢复默认并清理
        set_shortcut_hints_enabled_cache(true);
        destroy_shortcut_hint_window();
    }
}
