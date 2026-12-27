// ─────────────────────────────────────────────────────────────────────────────
// typography.rs — Tools3000 世界级统一排版令牌中枢 (5-Step Type Ramp SSOT)
//
// 设计原则（融合 Apple macOS HIG / Windows 11 Fluent 2 / Linear / Zed + ClearType 铁律）：
//   1. 严格 5 档整数像素阶梯（12 / 13 / 14 / 16 / 20px）：
//      - 消灭全仓 34 种小数像素碎片，Windows DirectWrite 整数像素锁栅格笔画最锐利；
//      - 将 GPUI 中文高分屏字形 GPU Atlas 键空间压缩 90%+，大幅降低开窗与切页显存/内存峰值；
//   2. 字号与字重双重底线：
//      - 常规 UI 文本 100% >= 12.0px（TYPE_CAPTION）；
//      - 字重底线 100% >= 500 MEDIUM（零 400 NORMAL 发虚），三档语义字重清晰分层；
//      - 配套黄金行高全部严格 >= 1.40x；
//   3. OpenType 等宽齐线数字（tnum + lnum）：
//      - 指标、内存、统计、坐标、大小、时间列开启 tabular-nums 防抖动对齐；
//   4. 零业务反向依赖：纯视觉排版原语层，全仓所有视图（设置/搜索/托盘/待办/QuickLook/超级面板）统一复用。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use gpui_kit::{px, FontFeatures, FontWeight, Pixels, Styled};
use tools3000_design_tokens::should_prefer_hinted_cjk_font;
use tools3000_design_tokens::ui_scale::{
    clamp_user_scale, normalize_ui_scale_pref, resolve_user_scale_with_text_scale, scale_dim_px,
    scale_font_px, DEFAULT_PREF, DEFAULT_USER_SCALE, MIN_SYSTEM_TEXT_SCALE_PCT,
};

/// 物理键盘 3D 模型专属硬件丝印微刻（仅限键帽计数与 NUM/CAPS/SCRL 金属铭牌，严禁用于常规 UI）
pub const TYPE_HARDWARE_SILKSCREEN: f32 = 9.0;
/// 1 档：辅文、微徽章、次级说明、表格元数据列、状态栏、实体键帽
pub const TYPE_CAPTION: f32 = 12.0;
/// 2 档：标准正文、设置项主标题、按钮文本、输入框、侧边栏导航、搜索主行
pub const TYPE_BODY: f32 = 13.0;
/// 3 档：分组与卡片标题、工作区/手势/规则卡标题、面包屑主标
pub const TYPE_SUBHEAD: f32 = 14.0;
/// 4 档：模态弹窗主标题、顶栏品牌名、关键指标读数
pub const TYPE_TITLE: f32 = 16.0;
/// 5 档：一级页面大标题、空态视觉标题、核心大号 KPI 数字
pub const TYPE_DISPLAY: f32 = 20.0;

/// 配套黄金行高（全部 >= 1.40x，保障中文多行段落呼吸感与垂直居中精对齐）
pub const LH_CAPTION: f32 = 17.0;
pub const LH_BODY: f32 = 19.0;
pub const LH_SUBHEAD: f32 = 20.0;
pub const LH_TITLE: f32 = 23.0;
pub const LH_DISPLAY: f32 = 28.0;

/// 三档语义字重铁律（严禁 FontWeight::NORMAL / 400 细体发虚）
pub const WEIGHT_BODY: FontWeight = FontWeight::MEDIUM;
pub const WEIGHT_STRONG: FontWeight = FontWeight::SEMIBOLD;
#[cfg(test)]
pub const WEIGHT_DISPLAY: FontWeight = FontWeight::BOLD;

/// 全局 UI 缩放偏好单一事实源（`"auto"` 或 `"85".."150"`）
static UI_SCALE_PREF: OnceLock<RwLock<String>> = OnceLock::new();
/// 最近一次探测到的活动显示器物理参数 `(phys_w, phys_h, dpi_scale)`
static LAST_MONITOR_METRICS: OnceLock<RwLock<(i32, i32, f32)>> = OnceLock::new();
/// 当前生效的用户缩放倍率（`f32::to_bits`，O(1) 无锁原子读取，恒定位于 `0.85..=1.50`）
static UI_SCALE_FACTOR_BITS: AtomicU32 = AtomicU32::new(DEFAULT_USER_SCALE.to_bits());
/// 缩放状态修订号（供 `theme_bridge` 签名比对识别缩放变更）
static UI_SCALE_REVISION: AtomicU64 = AtomicU64::new(1);
/// 当前屏幕有效缩放是否处于 96 DPI 低分屏档位（优先 TrueType Hinting 中文字体防发虚）
static PREFER_HINTED_CJK_FONT: AtomicBool = AtomicBool::new(false);

fn ui_scale_pref_lock() -> &'static RwLock<String> {
    UI_SCALE_PREF.get_or_init(|| RwLock::new(DEFAULT_PREF.to_string()))
}

fn last_monitor_metrics_lock() -> &'static RwLock<(i32, i32, f32)> {
    LAST_MONITOR_METRICS.get_or_init(|| RwLock::new((1920, 1080, 1.0)))
}

/// Windows 辅助功能「文本大小 (TextScaleFactor)」协同边界常量
pub const TEXT_SCALE_PASSTHROUGH_EPSILON: f32 = 1.01;
pub const TEXT_SCALE_SYSTEM_MIN: f32 = 1.0;
pub const TEXT_SCALE_SYSTEM_MAX: f32 = 2.25;
pub const TEXT_SCALE_EFFECTIVE_MAX: f32 = 1.35;
const TEXT_SCALE_CURVE_ALPHA: f32 = 2.5;

/// 纯函数：安全协同 Windows 辅助功能「文本大小 (TextScaleFactor)」与用户 UI 缩放偏好。
///
/// 规则：
///   1. 当 `system_text_scale <= 1.01`（或非有限值）时恒定返回 `1.0`（99% 常规用户零变化）；
///   2. 当用户已显式偏离默认缩放（非 `""` / `"standard"` / `"auto"` / `"system"` / `"default"`）时，
///      返回 `1.0`，绝不与用户手动选择的固定档位二次叠加；
///   3. 当用户未偏离默认缩放且系统开启辅助功能文本放大（`1.05..=2.25`）时，经严格单调凹曲线平滑压缩至
///      有界上限 `1.35`，兼顾无障碍可读性与高密度桌面工具栏不溢出。
pub fn resolve_effective_text_scale(user_ui_scale_id: &str, system_text_scale: f32) -> f32 {
    if !system_text_scale.is_finite() || system_text_scale <= TEXT_SCALE_PASSTHROUGH_EPSILON {
        return 1.0;
    }
    let id = user_ui_scale_id.trim().to_ascii_lowercase();
    let is_default_pref = matches!(
        id.as_str(),
        "" | "standard" | "auto" | "system" | "default"
    );
    if !is_default_pref {
        return 1.0;
    }
    let clamped = system_text_scale.clamp(TEXT_SCALE_SYSTEM_MIN, TEXT_SCALE_SYSTEM_MAX);
    let span = TEXT_SCALE_SYSTEM_MAX - TEXT_SCALE_SYSTEM_MIN;
    let t = ((clamped - TEXT_SCALE_SYSTEM_MIN) / span).clamp(0.0, 1.0);
    let shaped = ((1.0 + TEXT_SCALE_CURVE_ALPHA) * t) / (1.0 + TEXT_SCALE_CURVE_ALPHA * t);
    let max_gain = TEXT_SCALE_EFFECTIVE_MAX - 1.0;
    (1.0 + max_gain * shaped).clamp(1.0, TEXT_SCALE_EFFECTIVE_MAX)
}

fn recompute_and_store_ui_scale(pref: &str, phys_w: i32, phys_h: i32, dpi_scale: f32) -> f32 {
    let base_scale = resolve_user_scale_with_text_scale(
        pref,
        phys_w,
        phys_h,
        dpi_scale,
        MIN_SYSTEM_TEXT_SCALE_PCT,
    );
    #[cfg(not(test))]
    let resolved = {
        let sys_text_scale = tools3000_win32_shell::runtime_capabilities().text_scale_factor;
        let text_boost = resolve_effective_text_scale(pref, sys_text_scale);
        let merged = if text_boost > TEXT_SCALE_PASSTHROUGH_EPSILON {
            base_scale.max(text_boost)
        } else {
            base_scale
        };
        clamp_user_scale(merged)
    };
    #[cfg(test)]
    let resolved = clamp_user_scale(base_scale);
    let next_bits = resolved.to_bits();
    let prev_bits = UI_SCALE_FACTOR_BITS.swap(next_bits, Ordering::AcqRel);
    let next_hinted = should_prefer_hinted_cjk_font(dpi_scale, resolved);
    let prev_hinted = PREFER_HINTED_CJK_FONT.swap(next_hinted, Ordering::AcqRel);
    if prev_bits != next_bits || prev_hinted != next_hinted {
        UI_SCALE_REVISION.fetch_add(1, Ordering::AcqRel);
    }
    resolved
}

/// 归一化并存储全局 UI 缩放偏好（`"auto"` 或 `"85".."150"`），同时基于当前显示器参数实时更新解析倍率
pub fn set_ui_scale_pref(pref: &str) {
    let normalized = normalize_ui_scale_pref(pref);
    let mut pref_changed = false;
    match ui_scale_pref_lock().write() {
        Ok(mut guard) => {
            if *guard != normalized {
                *guard = normalized.clone();
                pref_changed = true;
            }
        }
        Err(poisoned) => {
            let mut guard = poisoned.into_inner();
            if *guard != normalized {
                *guard = normalized.clone();
                pref_changed = true;
            }
        }
    }
    let (phys_w, phys_h, dpi_scale) = match last_monitor_metrics_lock().read() {
        Ok(g) => *g,
        Err(poisoned) => *poisoned.into_inner(),
    };
    let _ = recompute_and_store_ui_scale(&normalized, phys_w, phys_h, dpi_scale);
    if pref_changed {
        UI_SCALE_REVISION.fetch_add(1, Ordering::AcqRel);
    }
}

/// 读取当前归一化后的 UI 缩放偏好串（`"auto"` 或 `"85".."150"`）
pub fn current_ui_scale_pref() -> String {
    match ui_scale_pref_lock().read() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// 按指定显示器真实物理分辨率与 DPI 倍率同步解析并更新全局生效缩放倍率，返回最新倍率 (`0.85..=1.50`)
pub fn sync_ui_scale_for_monitor(phys_w: i32, phys_h: i32, dpi_scale: f32) -> f32 {
    let safe_w = if phys_w > 0 { phys_w } else { 1920 };
    let safe_h = if phys_h > 0 { phys_h } else { 1080 };
    let safe_dpi = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    match last_monitor_metrics_lock().write() {
        Ok(mut g) => *g = (safe_w, safe_h, safe_dpi),
        Err(poisoned) => *poisoned.into_inner() = (safe_w, safe_h, safe_dpi),
    }
    let pref = current_ui_scale_pref();
    recompute_and_store_ui_scale(&pref, safe_w, safe_h, safe_dpi)
}

/// O(1) 无锁读取当前生效的全局用户 UI 缩放倍率（恒定位于 `0.85..=1.50`）
#[inline]
pub fn current_ui_scale_factor() -> f32 {
    clamp_user_scale(f32::from_bits(UI_SCALE_FACTOR_BITS.load(Ordering::Acquire)))
}

/// 读取全局 UI 缩放修订号（每当偏好或实际生效倍率变更时单调递增）
#[inline]
pub fn ui_scale_revision() -> u64 {
    UI_SCALE_REVISION.load(Ordering::Acquire)
}

/// 读取当前活动屏是否应优先采用 96 DPI 带完整 TrueType 栅格 Hinting 的中文字体
#[inline]
pub fn current_prefer_hinted_cjk_font() -> bool {
    PREFER_HINTED_CJK_FONT.load(Ordering::Acquire)
}

/// 标量维度/间距/图标尺寸缩放原语（复用 SSOT `design_tokens::ui_scale::scale_dim_px`）
#[inline]
pub fn scale_dim(base: f32) -> f32 {
    if !base.is_finite() {
        return 1.0;
    }
    if base <= 0.0 {
        return base;
    }
    scale_dim_px(base, current_ui_scale_factor())
}

/// 标量字号整数像素缩放原语（复用 SSOT `design_tokens::ui_scale::scale_font_px`，严格守住 >= 12.0px 底线）
#[inline]
pub fn scale_font(base: f32) -> f32 {
    if !base.is_finite() {
        return TYPE_CAPTION;
    }
    scale_font_px(base, current_ui_scale_factor())
}

/// 维度 / 间距 / 控件高度缩放原语（返回 GPUI `Pixels`）
#[inline]
pub fn spx(base: f32) -> Pixels {
    px(scale_dim(base))
}

/// 字号整数像素缩放原语（返回 GPUI `Pixels`，严格保障 >= 12.0px 底线与整数像素对齐）
#[inline]
pub fn fpx(base: f32) -> Pixels {
    px(scale_font(base))
}

/// 当前缩放倍率下的 GPUI `Window` 基准 `rem_size`（严格锚定 `theme.font_size = fpx(TYPE_BODY)`，
/// 与 `gpui-component` `RootPlugin::prepare()` 的 `window.set_rem_size(cx.theme().font_size)` 保持单一事实源，
/// 彻底杜绝 `16px` 浏览器默认 rem 撑爆按钮 / 输入框 / Tooltip 导致全站控件偏大失调）
#[inline]
pub fn scaled_rem_size_px() -> Pixels {
    fpx(TYPE_BODY)
}

#[inline]
fn scaled_line_height(base_font: f32, base_lh: f32) -> Pixels {
    let font_px = scale_font(base_font);
    let lh_px = scale_dim(base_lh).max((font_px * 1.40).ceil());
    px(lh_px)
}

/// 1 档动态缩放字号（基准 12px，严格 >= 12px）
#[inline]
pub fn type_caption_px() -> Pixels {
    fpx(TYPE_CAPTION)
}

/// 2 档动态缩放字号（基准 13px；生产代码统一走 fpx(TYPE_BODY)，保留供排版阶梯单测校验）
#[cfg(test)]
#[inline]
pub fn type_body_px() -> Pixels {
    fpx(TYPE_BODY)
}

/// 3 档动态缩放字号（基准 14px；生产代码统一走 fpx(TYPE_SUBHEAD)，保留供排版阶梯单测校验）
#[cfg(test)]
#[inline]
pub fn type_subhead_px() -> Pixels {
    fpx(TYPE_SUBHEAD)
}

/// 4 档动态缩放字号（基准 16px；生产代码统一走 fpx(TYPE_TITLE)，保留供排版阶梯单测校验）
#[cfg(test)]
#[inline]
pub fn type_title_px() -> Pixels {
    fpx(TYPE_TITLE)
}

/// 5 档动态缩放字号（基准 20px；生产代码统一走 fpx(TYPE_DISPLAY)，保留供排版阶梯单测校验）
#[cfg(test)]
#[inline]
pub fn type_display_px() -> Pixels {
    fpx(TYPE_DISPLAY)
}

/// 1 档动态缩放配套行高（恒定 >= 1.40x）
#[inline]
pub fn lh_caption_px() -> Pixels {
    scaled_line_height(TYPE_CAPTION, LH_CAPTION)
}

/// 2 档动态缩放配套行高（恒定 >= 1.40x）
#[inline]
#[allow(dead_code)]
pub fn lh_body_px() -> Pixels {
    scaled_line_height(TYPE_BODY, LH_BODY)
}

/// 3 档动态缩放配套行高（恒定 >= 1.40x）
#[inline]
#[allow(dead_code)]
pub fn lh_subhead_px() -> Pixels {
    scaled_line_height(TYPE_SUBHEAD, LH_SUBHEAD)
}

/// 4 档动态缩放配套行高（恒定 >= 1.40x）
#[inline]
#[allow(dead_code)]
pub fn lh_title_px() -> Pixels {
    scaled_line_height(TYPE_TITLE, LH_TITLE)
}

/// 5 档动态缩放配套行高（恒定 >= 1.40x）
#[inline]
#[allow(dead_code)]
pub fn lh_display_px() -> Pixels {
    scaled_line_height(TYPE_DISPLAY, LH_DISPLAY)
}

/// 解析全局快捷缩放按键组合（`Ctrl+=` / `Ctrl++` -> `Some(1)`，`Ctrl+-` -> `Some(-1)`，`Ctrl+0` -> `Some(0)`）
#[inline]
pub fn parse_ui_scale_shortcut_delta(
    key: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    platform: bool,
) -> Option<i32> {
    if !ctrl || alt || platform {
        return None;
    }
    let k = key.trim().to_ascii_lowercase();
    match k.as_str() {
        "=" | "+" | "equal" | "plus" | "add" | "numpadadd" => Some(1),
        "-" | "_" | "minus" | "subtract" | "numpadsubtract" => Some(-1),
        "0" | "numpad0" if !shift => Some(0),
        _ => None,
    }
}

/// 将任意动态传入字号强吸附到 5 档标准整数阶梯（防止动态原语产生小数像素字形 Atlas 碎片）
#[inline]
pub fn quantize_type_size(raw: f32) -> f32 {
    if raw < 12.5 {
        TYPE_CAPTION
    } else if raw < 13.6 {
        TYPE_BODY
    } else if raw < 15.2 {
        TYPE_SUBHEAD
    } else if raw < 17.8 {
        TYPE_TITLE
    } else {
        TYPE_DISPLAY
    }
}

/// 零分配共享 OpenType 等宽齐线数字特性（tabular-nums + lining-nums）
/// 通过公共 serde 契约一次性初始化并缓存 `FontFeatures`，摆脱对内部元组字段的依赖，
/// 100% 兼容官方 `gpui 0.3+` 与 `gpui-fast` 双后端（后续每次调用仅 `Arc::clone`，零堆分配）。
pub fn tabular_num_features() -> FontFeatures {
    static TABULAR_NUMS: OnceLock<FontFeatures> = OnceLock::new();
    TABULAR_NUMS
        .get_or_init(|| {
            serde_json::from_str(r#"{"tnum":1,"lnum":1}"#)
                .expect("valid static OpenType tabular-nums FontFeatures")
        })
        .clone()
}

/// 全域可复用排版语义扩展 Trait（对任意 GPUI Styled 元素一行声明完整字号/行高/字重/等宽数字）
pub trait TypographyExt: Styled + Sized {
    /// 1 档辅文与元数据（动态缩放 12px / 17px / Medium 500）
    fn type_caption(self) -> Self {
        self.text_size(type_caption_px())
            .line_height(lh_caption_px())
            .font_weight(WEIGHT_BODY)
    }

    /// 1 档强调标签/徽章（动态缩放 12px / 17px / Semibold 600）
    fn type_caption_strong(self) -> Self {
        self.text_size(type_caption_px())
            .line_height(lh_caption_px())
            .font_weight(WEIGHT_STRONG)
    }

    /// 开启 OpenType 等宽齐线数字防抖（报表、内存、计数器、文件大小、时间戳）
    fn tabular_nums(self) -> Self {
        self.font_features(tabular_num_features())
    }
}

impl<T: Styled + Sized> TypographyExt for T {}

#[cfg(test)]
pub(crate) struct TestUiScaleGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for TestUiScaleGuard {
    fn drop(&mut self) {
        set_ui_scale_pref(DEFAULT_PREF);
        let _ = sync_ui_scale_for_monitor(1920, 1080, 1.0);
    }
}

#[cfg(test)]
pub(crate) fn lock_ui_scale_for_test() -> TestUiScaleGuard {
    static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    set_ui_scale_pref(DEFAULT_PREF);
    let _ = sync_ui_scale_for_monitor(1920, 1080, 1.0);
    TestUiScaleGuard { _lock: guard }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_step_type_ramp_is_monotonic_integer_and_meets_legibility_floors() {
        let steps = [
            (TYPE_CAPTION, LH_CAPTION),
            (TYPE_BODY, LH_BODY),
            (TYPE_SUBHEAD, LH_SUBHEAD),
            (TYPE_TITLE, LH_TITLE),
            (TYPE_DISPLAY, LH_DISPLAY),
        ];
        let mut prev_sz = 0.0f32;
        for (sz, lh) in steps {
            assert!(sz >= 12.0, "regular type size must be >= 12px, got {sz}");
            assert_eq!(sz.fract(), 0.0, "type size must snap to integer px, got {sz}");
            assert!(sz > prev_sz, "type ramp must be strictly increasing");
            assert!(
                lh / sz >= 1.40,
                "line height ratio must be >= 1.40x for {sz}px (got {lh}px = {:.2}x)",
                lh / sz
            );
            prev_sz = sz;
        }
        assert!(WEIGHT_BODY.0 >= 500.0);
        assert!(WEIGHT_STRONG.0 >= 600.0);
        assert!(WEIGHT_DISPLAY.0 >= 700.0);
    }

    #[test]
    fn quantize_type_size_collapses_fractional_sizes_into_five_canonical_steps() {
        for raw in [10.0, 11.5, 11.8, 12.0, 12.2, 12.4] {
            assert_eq!(quantize_type_size(raw), TYPE_CAPTION);
        }
        for raw in [12.5, 12.8, 13.0, 13.2, 13.5] {
            assert_eq!(quantize_type_size(raw), TYPE_BODY);
        }
        for raw in [13.6, 14.0, 14.5, 15.0] {
            assert_eq!(quantize_type_size(raw), TYPE_SUBHEAD);
        }
        for raw in [15.5, 16.0, 17.5] {
            assert_eq!(quantize_type_size(raw), TYPE_TITLE);
        }
        for raw in [18.0, 20.0, 22.0] {
            assert_eq!(quantize_type_size(raw), TYPE_DISPLAY);
        }
    }

    #[test]
    fn tabular_num_features_enables_tnum_and_lnum_without_reallocation() {
        let f1 = tabular_num_features();
        let f2 = tabular_num_features();
        assert!(std::ptr::eq(
            f1.tag_value_list().as_ptr(),
            f2.tag_value_list().as_ptr()
        ));
        assert!(f1
            .tag_value_list()
            .iter()
            .any(|(tag, v)| AsRef::<str>::as_ref(tag) == "tnum" && *v == 1));
        assert!(f1
            .tag_value_list()
            .iter()
            .any(|(tag, v)| AsRef::<str>::as_ref(tag) == "lnum" && *v == 1));
    }

    #[test]
    fn source_tree_enforces_zero_normal_weight_and_canonical_type_ramp() {
        let src_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src_root];
        let mut normal_hits = Vec::new();
        let mut raw_px_hits = Vec::new();

        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                if path.file_name().and_then(|n| n.to_str()) == Some("typography.rs") {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else { continue };
                for (lineno, line) in content.lines().enumerate() {
                    if line.trim_start().starts_with("//") {
                        continue;
                    }
                    if line.contains("FontWeight::NORMAL") {
                        normal_hits.push(format!("{}:{}", path.display(), lineno + 1));
                    }
                    if let Some(idx) = line.find(".text_size(px(") {
                        let rest = &line[idx + ".text_size(px(".len()..];
                        if let Some(first) = rest.chars().next() {
                            if first.is_ascii_digit() {
                                raw_px_hits.push(format!(
                                    "{}:{} -> {}",
                                    path.display(),
                                    lineno + 1,
                                    line.trim()
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            normal_hits.is_empty(),
            "Found forbidden FontWeight::NORMAL (must be >= MEDIUM 500): {normal_hits:?}"
        );
        assert!(
            raw_px_hits.is_empty(),
            "Found raw numeric .text_size(px(N)) bypassing 5-step typography tokens: {raw_px_hits:#?}"
        );
    }

    #[test]
    fn ui_scale_center_resolves_auto_hidpi_explicit_presets_and_enforces_floors() {
        let _guard = lock_ui_scale_for_test();

        assert_eq!(current_ui_scale_pref(), "auto");
        assert!((current_ui_scale_factor() - 1.0).abs() < 0.001);

        // 2560x1600 @ 150% 高分屏笔记本（#289）自动获得 1.08x 舒适放大
        let f_hidpi = sync_ui_scale_for_monitor(2560, 1600, 1.5);
        assert!((f_hidpi - 1.08).abs() < 0.001);
        assert!((current_ui_scale_factor() - 1.08).abs() < 0.001);
        assert_eq!(f32::from(fpx(TYPE_BODY)), 14.0); // round(13 * 1.08) = 14
        assert_eq!(f32::from(fpx(TYPE_TITLE)), 17.0); // round(16 * 1.08) = 17
        assert_eq!(f32::from(spx(54.0)), 58.0); // round(54 * 1.08) = 58
        // 铁律防回退：rem_size 必须严格锚定 theme.font_size = fpx(TYPE_BODY)，严禁漂移至 16px*factor 撑爆全站按钮与控件
        assert_eq!(scaled_rem_size_px(), fpx(TYPE_BODY));
        assert_eq!(f32::from(scaled_rem_size_px()), 14.0);

        // 4K @ 150%（大逻辑视口 2560x1440）自动获得 1.12x；4K @ 200%（逻辑 1920x1080）严防过度放大保持 1.00x
        let f_4k_150 = sync_ui_scale_for_monitor(3840, 2160, 1.5);
        assert!((f_4k_150 - 1.12).abs() < 0.001);
        assert_eq!(scaled_rem_size_px(), fpx(TYPE_BODY));
        let f_4k_200 = sync_ui_scale_for_monitor(3840, 2160, 2.0);
        assert!((f_4k_200 - 1.00).abs() < 0.001);
        assert_eq!(f32::from(scaled_rem_size_px()), TYPE_BODY);

        // 2560x1440 @ 125% 自动获得 1.08x
        let f_qhd = sync_ui_scale_for_monitor(2560, 1440, 1.25);
        assert!((f_qhd - 1.08).abs() < 0.001);

        // 1920x1080 @ 100% 自动保持 1.00x
        let f_fhd = sync_ui_scale_for_monitor(1920, 1080, 1.0);
        assert!((f_fhd - 1.0).abs() < 0.001);

        // 用户显式设置 125% 时，在 1080p 与 4K 屏下均严格锁定 1.25x
        set_ui_scale_pref("125%");
        assert_eq!(current_ui_scale_pref(), "125");
        assert!((current_ui_scale_factor() - 1.25).abs() < 0.001);
        assert!((sync_ui_scale_for_monitor(3840, 2160, 1.5) - 1.25).abs() < 0.001);

        // 最小缩放 85% 下字号严格守住 >= 12px 底线，且 5 档行高均严格 >= 1.40x
        set_ui_scale_pref("85");
        assert_eq!(current_ui_scale_pref(), "85");
        assert!((current_ui_scale_factor() - 0.85).abs() < 0.001);
        assert_eq!(f32::from(type_caption_px()), 12.0);
        assert_eq!(f32::from(fpx(12.0)), 12.0);
        for (font_px, lh_px) in [
            (type_caption_px(), lh_caption_px()),
            (type_body_px(), lh_body_px()),
            (type_subhead_px(), lh_subhead_px()),
            (type_title_px(), lh_title_px()),
            (type_display_px(), lh_display_px()),
        ] {
            let f = f32::from(font_px);
            let lh = f32::from(lh_px);
            assert!(f >= 12.0, "scaled font must be >= 12px, got {f}");
            assert_eq!(f.fract(), 0.0, "scaled font must snap to integer px, got {f}");
            assert!(lh / f >= 1.40, "scaled line-height ratio must stay >= 1.40x ({lh}/{f})");
        }

        // 切回非法偏好自动归一为 "auto"，并立即按最近记录的 4K@150% 屏重新解析为 1.12x
        let rev_before = ui_scale_revision();
        set_ui_scale_pref("invalid-value");
        assert_eq!(current_ui_scale_pref(), "auto");
        assert!((current_ui_scale_factor() - 1.12).abs() < 0.001);
        assert!(ui_scale_revision() > rev_before);

        // 全档位防回退铁律：rem_size 永远严格等于 theme.font_size = fpx(TYPE_BODY)，杜绝 16px*factor 撑爆按钮与控件
        for preset in ["85", "90", "100", "110", "115", "125", "135", "150"] {
            set_ui_scale_pref(preset);
            assert_eq!(
                scaled_rem_size_px(),
                fpx(TYPE_BODY),
                "rem_size drifted from TYPE_BODY at preset {preset}"
            );
        }
        set_ui_scale_pref("auto");
    }

    #[test]
    fn views_enforce_dynamic_fpx_typography_and_tray_scaled_layout_gate() {
        let views_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("views");
        let mut static_type_px_hits = Vec::new();
        let mut stack = vec![views_root];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                    let Ok(content) = std::fs::read_to_string(&path) else { continue };
                    for (lineno, line) in content.lines().enumerate() {
                        if line.contains(".text_size(px(")
                            && !line.contains("SILKSCREEN")
                            && !line.contains("preview_font")
                        {
                            static_type_px_hits.push(format!("{}:{}", path.display(), lineno + 1));
                        }
                    }
                }
            }
        }
        assert!(
            static_type_px_hits.is_empty(),
            "Found hardcoded .text_size(px(...)) bypassing dynamic fpx(...) scaling: {static_type_px_hits:?}"
        );

        // 托盘菜单防回退：必须调用 sync_window_rem_size、跟踪缩放变化并内部走 spx 同步外框，彻底杜绝底部大片空白
        let tray_src = include_str!("views/tray_view.rs");
        assert!(tray_src.contains("sync_window_rem_size(window)"));
        assert!(tray_src.contains("last_synced_scale_bits"));
        assert!(tray_src.contains(".h(crate::typography::spx(28.5))"));
        assert!(tray_src.contains(".h(crate::typography::spx(31.0))"));
    }

    #[test]
    fn ui_scale_shortcut_parser_matches_ctrl_zoom_and_rejects_unrelated_combos() {
        assert_eq!(parse_ui_scale_shortcut_delta("=", true, false, false, false), Some(1));
        assert_eq!(parse_ui_scale_shortcut_delta("+", true, false, true, false), Some(1));
        assert_eq!(parse_ui_scale_shortcut_delta("numpadadd", true, false, false, false), Some(1));
        assert_eq!(parse_ui_scale_shortcut_delta("-", true, false, false, false), Some(-1));
        assert_eq!(parse_ui_scale_shortcut_delta("minus", true, false, false, false), Some(-1));
        assert_eq!(parse_ui_scale_shortcut_delta("0", true, false, false, false), Some(0));
        assert_eq!(parse_ui_scale_shortcut_delta("numpad0", true, false, false, false), Some(0));
        // 拒绝 Shift+Ctrl+0、Alt+Ctrl+=、无 Ctrl 或普通字母
        assert_eq!(parse_ui_scale_shortcut_delta("0", true, false, true, false), None);
        assert_eq!(parse_ui_scale_shortcut_delta("=", true, true, false, false), None);
        assert_eq!(parse_ui_scale_shortcut_delta("=", false, false, false, false), None);
        assert_eq!(parse_ui_scale_shortcut_delta("c", true, false, false, false), None);
    }

    /// 遍历生产源码行（自动剔除 `#[cfg(test)]` 块、行注释与块注释）用于表单/组件静态防回退门禁
    fn iter_production_lines(content: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let mut in_block_comment = false;
        let mut pending_cfg_test = false;
        let mut cfg_test_brace_depth: usize = 0;

        for (idx, raw_line) in content.lines().enumerate() {
            let trimmed = raw_line.trim();
            if cfg_test_brace_depth > 0 {
                for ch in raw_line.chars() {
                    if ch == '{' {
                        cfg_test_brace_depth += 1;
                    } else if ch == '}' {
                        cfg_test_brace_depth = cfg_test_brace_depth.saturating_sub(1);
                    }
                }
                continue;
            }
            if pending_cfg_test {
                if trimmed.is_empty() || trimmed.starts_with("#[") || trimmed.starts_with("//") {
                    continue;
                }
                let opens = raw_line.chars().filter(|&c| c == '{').count();
                let closes = raw_line.chars().filter(|&c| c == '}').count();
                if opens > closes {
                    cfg_test_brace_depth = opens - closes;
                    pending_cfg_test = false;
                    continue;
                }
                if trimmed.ends_with(';') || (opens > 0 && opens == closes) {
                    pending_cfg_test = false;
                    continue;
                }
                continue;
            }
            if trimmed.starts_with("#[cfg(test)]") {
                pending_cfg_test = true;
                continue;
            }

            // 剥离单行内的块注释与 `//` 行注释
            let mut cleaned = String::with_capacity(raw_line.len());
            let bytes = raw_line.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if in_block_comment {
                    if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        in_block_comment = false;
                        i += 2;
                    } else {
                        i += 1;
                    }
                    continue;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                    break;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    in_block_comment = true;
                    i += 2;
                    continue;
                }
                cleaned.push(bytes[i] as char);
                i += 1;
            }
            if !cleaned.trim().is_empty() {
                out.push((idx + 1, cleaned));
            }
        }
        out
    }

    #[test]
    fn t3k_input_bare_and_textarea_primitives_enforce_height_padding_and_typography_contracts() {
        let _guard = lock_ui_scale_for_test();
        let prim_src = include_str!("ui_primitives.rs");

        // 1. t3k_input 必须清除 gpui-component 默认 input_py(8px) 挤压并显式走 Styled::h 锁定高度与居中
        let t3k_input_fn = prim_src
            .split("pub fn t3k_input(")
            .nth(1)
            .and_then(|s| s.split("pub fn t3k_input_bare(").next())
            .expect("t3k_input definition");
        assert!(t3k_input_fn.contains(".py(px(0.0))"), "t3k_input must clear input_py(8px)");
        assert!(t3k_input_fn.contains(".px(spx(10.0))"), "t3k_input must use scaled horizontal padding");
        assert!(t3k_input_fn.contains(".items_center()"), "t3k_input must enforce vertical centering");
        assert!(t3k_input_fn.contains(".min_w_0()"), "t3k_input must prevent flex overflow");
        assert!(t3k_input_fn.contains(".text_size(fpx(TYPE_BODY))"), "t3k_input must enforce TYPE_BODY");
        assert!(
            t3k_input_fn.contains(".line_height(gpui_kit::relative(1.25))"),
            "t3k_input must align line_height with T3kButton"
        );
        assert!(t3k_input_fn.contains(".font_weight(FontWeight::MEDIUM)"), "t3k_input must enforce MEDIUM weight");
        assert!(
            t3k_input_fn.contains("gpui_kit::Styled::h(input, spx(height))"),
            "t3k_input must bypass Input::h multiline-only trap"
        );

        // 2. t3k_input_bare 必须去边框/去 padding 且填满宿主容器高度
        let t3k_bare_fn = prim_src
            .split("pub fn t3k_input_bare(")
            .nth(1)
            .and_then(|s| s.split("pub fn t3k_textarea(").next())
            .expect("t3k_input_bare definition");
        assert!(t3k_bare_fn.contains(".appearance(false)"));
        assert!(t3k_bare_fn.contains(".xsmall()"));
        assert!(t3k_bare_fn.contains(".px(px(0.0))"));
        assert!(t3k_bare_fn.contains(".py(px(0.0))"));
        assert!(t3k_bare_fn.contains(".items_center()"));
        assert!(t3k_bare_fn.contains(".text_size(fpx(TYPE_BODY))"));
        assert!(t3k_bare_fn.contains(".line_height(gpui_kit::relative(1.25))"));
        assert!(t3k_bare_fn.contains("gpui_kit::Styled::h_full(input)"));

        // 3. t3k_textarea 必须保留多行自适应高度（严禁压扁成固定单行高度或 py=0），且守住字号/字重/行高底线
        let t3k_ta_fn = prim_src
            .split("pub fn t3k_textarea(")
            .nth(1)
            .and_then(|s| s.split("/// 同心圆圆角阶梯").next())
            .expect("t3k_textarea definition");
        assert!(t3k_ta_fn.contains("Textarea::new(state)"));
        assert!(t3k_ta_fn.contains(".text_size(fpx(TYPE_BODY))"));
        assert!(t3k_ta_fn.contains(".line_height(lh_body_px())"));
        assert!(t3k_ta_fn.contains(".font_weight(FontWeight::MEDIUM)"));
        assert!(!t3k_ta_fn.contains("Styled::h("), "t3k_textarea must not flatten multiline height");
        assert!(!t3k_ta_fn.contains(".py(px(0.0))"), "t3k_textarea must preserve editor_paddings");

        // 4. 在 85%~150% 全缩放档位下，单行输入框内容盒净高 (spx(height) - 2px) 必须严格大于行高 (1.25 * fpx(TYPE_BODY))，
        // 彻底杜绝文字与右侧 clear/mask_toggle 图标溢出顶边或错位
        for preset in ["85", "100", "110", "125", "150"] {
            set_ui_scale_pref(preset);
            let line_h = f32::from(fpx(TYPE_BODY)) * 1.25;
            for h_tok in [crate::ui_primitives::BTN_H_COMPACT, crate::ui_primitives::BTN_H_STANDARD] {
                let box_h = f32::from(spx(h_tok));
                let content_h = box_h - 2.0; // 上下 border_1 各 1px，py = 0
                assert!(
                    content_h > line_h + 2.0,
                    "preset={preset} h={h_tok}: content_h({content_h}) must comfortably exceed line_h({line_h})"
                );
            }
        }
    }

    #[test]
    fn views_forbid_raw_input_new_outside_ui_primitives() {
        let views_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("views");
        let mut raw_input_hits = Vec::new();
        let mut raw_button_hits = Vec::new();
        let mut stack = vec![views_root.clone()];

        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|s| s.to_str()) != Some("rs") {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else { continue };
                let rel = path
                    .strip_prefix(&views_root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                for (lineno, line) in iter_production_lines(&content) {
                    if line.contains("Input::new(") {
                        raw_input_hits.push(format!("{rel}:{lineno} -> {}", line.trim()));
                    }
                    // 仅允许 settings_view/primitives.rs 中的通用无文字 icon_button 原语直接封装 Button::new
                    if line.contains("Button::new(") && rel != "settings_view/primitives.rs" {
                        raw_button_hits.push(format!("{rel}:{lineno} -> {}", line.trim()));
                    }
                }
            }
        }

        assert!(
            raw_input_hits.is_empty(),
            "Found forbidden raw Input::new(...) in views/ (must use ui_primitives::t3k_input / t3k_input_bare): {raw_input_hits:#?}"
        );
        assert!(
            raw_button_hits.is_empty(),
            "Found forbidden raw Button::new(...) in views/ (must use ui_primitives::t3k_button / std_button): {raw_button_hits:#?}"
        );
    }

    #[test]
    fn resolve_effective_text_scale_protects_default_users_and_caps_accessibility_boost() {
        // 1. 常规系统文本缩放 (<= 1.01) 或非法输入：99% 常规用户零变化返回 1.0
        for sys in [0.0, -1.0, 0.75, 1.0, 1.005, 1.01, f32::NAN, f32::INFINITY] {
            assert_eq!(
                resolve_effective_text_scale("standard", sys),
                1.0,
                "expected 1.0 for system_text_scale={sys:?}"
            );
            assert_eq!(resolve_effective_text_scale("auto", sys), 1.0);
        }

        // 2. 用户手动偏离默认档位时绝不二次叠加系统文本缩放
        for explicit in ["85", "90", "100", "110", "125", "150", "compact", "comfortable", "large"]
        {
            assert_eq!(
                resolve_effective_text_scale(explicit, 1.5),
                1.0,
                "manual user pref '{explicit}' must not double-scale with system text scale"
            );
            assert_eq!(resolve_effective_text_scale(explicit, 2.25), 1.0);
        }

        // 3. 默认偏好（"standard" / "auto" / "" / "default"）在 1.05..=2.25 严格单调递增且平滑封顶 1.35
        let samples = [1.05_f32, 1.15, 1.25, 1.50, 1.75, 2.00, 2.25];
        let mut prev = 1.0_f32;
        for sys in samples {
            let eff = resolve_effective_text_scale("standard", sys);
            assert!(
                eff > prev,
                "effective scale must strictly increase: sys={sys}, eff={eff}, prev={prev}"
            );
            assert!(
                eff <= TEXT_SCALE_EFFECTIVE_MAX + 0.0001,
                "effective scale must not exceed {}: sys={sys}, eff={eff}",
                TEXT_SCALE_EFFECTIVE_MAX
            );
            assert_eq!(eff, resolve_effective_text_scale("auto", sys));
            assert_eq!(eff, resolve_effective_text_scale("", sys));
            prev = eff;
        }

        // 上界精确收敛至 1.35，且超界值（如 3.0）严格钳制在 1.35
        assert!(
            (resolve_effective_text_scale("standard", 2.25) - TEXT_SCALE_EFFECTIVE_MAX).abs()
                < 0.0001
        );
        assert!(
            (resolve_effective_text_scale("standard", 3.5) - TEXT_SCALE_EFFECTIVE_MAX).abs()
                < 0.0001
        );
    }
}
