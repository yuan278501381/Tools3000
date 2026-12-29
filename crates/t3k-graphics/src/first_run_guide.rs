//! F1 首次截图顶部中央微晶引导胶囊 (`first_run_guide.rs`) — 1:1 对齐 `main:CaptureFirstRunGuide.h`。
//!
//! 职责：
//! 1. 纯策略门控 `should_show_capture_first_run_guide`：仅普通首次截图展示，0 阻断、0 抢焦点；
//! 2. 纯几何布局引擎 `compute_first_run_guide_layout`：单行优先 + 窄屏自动双行折行，
//!    100% 支持 100%~200%+ 高 DPI 与多屏，离线单测可直接断言 8 按钮热区零重叠；
//! 3. 精确点击命中测试 `hit_test_first_run_guide` 与点击结果分发 `apply_first_run_guide_click`；
//! 4. WCAG 2.1 安全激活色解析 `resolve_first_run_guide_active_button_colors`（杜绝浅色强调色白底白字）。

use crate::palette::srgb_relative_luminance;
use crate::types::{ColorF, RectF};

/// 首次截图引导胶囊持久化 tip ID（与 `MicroGuideState` 保持单一事实源）。
pub const CAPTURE_FIRST_RUN_GUIDE_TIP_ID: &str = "capture_first_run";
/// 首次截图引导胶囊内交互按钮总数（2 吸附粒度 + 5 松手动作 + 1 知道了）。
pub const FIRST_RUN_GUIDE_BUTTON_COUNT: usize = 8;

/// 引导胶囊点击/悬停命中枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum FirstRunGuideHit {
    #[default]
    None = -1,
    GranularityStandard = 0,
    GranularityFine = 1,
    AfterToolbar = 2,
    AfterCopy = 3,
    AfterPin = 4,
    AfterOcr = 5,
    AfterTranslate = 6,
    Dismiss = 7,
    PanelBody = 8,
}

impl FirstRunGuideHit {
    #[inline]
    pub const fn from_button_index(index: usize) -> Self {
        match index {
            0 => Self::GranularityStandard,
            1 => Self::GranularityFine,
            2 => Self::AfterToolbar,
            3 => Self::AfterCopy,
            4 => Self::AfterPin,
            5 => Self::AfterOcr,
            6 => Self::AfterTranslate,
            7 => Self::Dismiss,
            _ => Self::None,
        }
    }

    #[inline]
    pub const fn button_index(self) -> Option<usize> {
        match self {
            Self::GranularityStandard => Some(0),
            Self::GranularityFine => Some(1),
            Self::AfterToolbar => Some(2),
            Self::AfterCopy => Some(3),
            Self::AfterPin => Some(4),
            Self::AfterOcr => Some(5),
            Self::AfterTranslate => Some(6),
            Self::Dismiss => Some(7),
            Self::None | Self::PanelBody => None,
        }
    }
}

/// 首次截图引导胶囊运行时布局与悬停状态。
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureFirstRunGuideState {
    pub active_in_session: bool,
    pub two_row_layout: bool,
    pub panel_rect: RectF,
    pub group1_label_rect: RectF,
    pub group2_label_rect: RectF,
    pub divider_x: f32,
    pub divider_top: f32,
    pub divider_bottom: f32,
    pub btn_rects: [RectF; FIRST_RUN_GUIDE_BUTTON_COUNT],
    pub hovered: FirstRunGuideHit,
}

impl Default for CaptureFirstRunGuideState {
    fn default() -> Self {
        Self {
            active_in_session: false,
            two_row_layout: false,
            panel_rect: RectF::default(),
            group1_label_rect: RectF::default(),
            group2_label_rect: RectF::default(),
            divider_x: 0.0,
            divider_top: 0.0,
            divider_bottom: 0.0,
            btn_rects: [RectF::default(); FIRST_RUN_GUIDE_BUTTON_COUNT],
            hovered: FirstRunGuideHit::None,
        }
    }
}

impl CaptureFirstRunGuideState {
    pub fn clear_layout(&mut self) {
        self.two_row_layout = false;
        self.panel_rect = RectF::default();
        self.group1_label_rect = RectF::default();
        self.group2_label_rect = RectF::default();
        self.divider_x = 0.0;
        self.divider_top = 0.0;
        self.divider_bottom = 0.0;
        self.btn_rects = [RectF::default(); FIRST_RUN_GUIDE_BUTTON_COUNT];
    }

    pub fn reset(&mut self) {
        self.active_in_session = false;
        self.hovered = FirstRunGuideHit::None;
        self.clear_layout();
    }
}

/// 引导胶囊文案集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstRunGuideLabels {
    pub group_snap: String,
    pub group_after: String,
    pub buttons: [String; FIRST_RUN_GUIDE_BUTTON_COUNT],
}

/// 引导胶囊文案测量宽度（像素，已包含 DPI 缩放或由调用方按实际字体量测）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstRunGuideTextWidths {
    pub group_snap_w: f32,
    pub group_after_w: f32,
    pub button_text_w: [f32; FIRST_RUN_GUIDE_BUTTON_COUNT],
}

impl Default for FirstRunGuideTextWidths {
    fn default() -> Self {
        Self {
            group_snap_w: 54.0,
            group_after_w: 66.0,
            button_text_w: [52.0, 52.0, 52.0, 64.0, 52.0, 54.0, 52.0, 40.0],
        }
    }
}

impl FirstRunGuideTextWidths {
    #[inline]
    pub fn scaled(dpi_scale: f32) -> Self {
        let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let base = Self::default();
        Self {
            group_snap_w: base.group_snap_w * s,
            group_after_w: base.group_after_w * s,
            button_text_w: base.button_text_w.map(|w| w * s),
        }
    }
}

/// 解析默认中英文引导胶囊文案（宿主可结合 i18n 覆写）。
pub fn resolve_first_run_guide_labels(prefer_zh: bool) -> FirstRunGuideLabels {
    if prefer_zh {
        FirstRunGuideLabels {
            group_snap: "元素吸附".to_string(),
            group_after: "框选松手后".to_string(),
            buttons: [
                "标准区块".to_string(),
                "精细控件".to_string(),
                "截图标注".to_string(),
                "截图并复制".to_string(),
                "屏幕贴图".to_string(),
                "直接 OCR".to_string(),
                "直接翻译".to_string(),
                "知道了".to_string(),
            ],
        }
    } else {
        FirstRunGuideLabels {
            group_snap: "Element Snap".to_string(),
            group_after: "After Select".to_string(),
            buttons: [
                "Standard".to_string(),
                "Fine".to_string(),
                "Annotate".to_string(),
                "Copy".to_string(),
                "Pin to Screen".to_string(),
                "Direct OCR".to_string(),
                "Direct Translate".to_string(),
                "Got it".to_string(),
            ],
        }
    }
}

/// 首次截图引导胶囊显示门控输入。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FirstRunGuideGateInput {
    pub is_screenshot_mode: bool,
    pub is_editing_pinned: bool,
    pub is_long_image_mode: bool,
    pub history_mode: bool,
    pub modeless_pin_edit: bool,
    pub has_image_callback: bool,
    pub has_initial_region: bool,
    pub auto_apply_last_region: bool,
    pub suppress_first_run_guide: bool,
    pub micro_guide_should_show: bool,
}

/// 纯门控：仅在普通 F1 截图首次触发（非录屏、非二次编辑、非长图、非历史回溯、非静默/直达模式）
/// 且 `micro_guide_should_show` 为真时展示。
#[inline]
pub const fn should_show_capture_first_run_guide(input: &FirstRunGuideGateInput) -> bool {
    if !input.is_screenshot_mode || !input.micro_guide_should_show {
        return false;
    }
    if input.is_editing_pinned
        || input.is_long_image_mode
        || input.history_mode
        || input.modeless_pin_edit
    {
        return false;
    }
    if input.has_image_callback
        || input.has_initial_region
        || input.auto_apply_last_region
        || input.suppress_first_run_guide
    {
        return false;
    }
    true
}

#[inline]
fn point_in_rect(r: RectF, x: f32, y: f32) -> bool {
    r.right > r.left && r.bottom > r.top && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

/// 纯算法布局计算：优先在主屏/光标所在屏顶部中央单行展开，空间紧凑时自动切换两行排布，
/// 保证全部 8 个交互按钮热区零重叠、零溢出、高 DPI 像素对齐。
pub fn compute_first_run_guide_layout(
    host_rect: RectF,
    dpi_scale: f32,
    widths: &FirstRunGuideTextWidths,
    out: &mut CaptureFirstRunGuideState,
) {
    out.clear_layout();
    let host_w = host_rect.right - host_rect.left;
    let host_h = host_rect.bottom - host_rect.top;
    if host_w <= 80.0 || host_h <= 60.0 {
        return;
    }

    let s = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let pad_x = (12.0 * s).round();
    let pad_y = (6.0 * s).round();
    let btn_pad_x = (9.0 * s).round();
    let btn_h = (26.0 * s).round();
    let btn_gap = (4.0 * s).round();
    let lbl_gap = (7.0 * s).round();
    let group_gap = (14.0 * s).round();
    let row_gap = (6.0 * s).round();
    let top_margin = (16.0 * s).round();
    let side_margin = (12.0 * s).round();

    let mut btn_w = [0.0f32; FIRST_RUN_GUIDE_BUTTON_COUNT];
    for (i, w) in btn_w.iter_mut().enumerate() {
        let min_w = if i == 7 { 48.0 * s } else { 56.0 * s };
        *w = min_w.max(widths.button_text_w[i] + btn_pad_x * 2.0).ceil();
    }
    let lbl1_w = (36.0 * s).max(widths.group_snap_w).ceil();
    let lbl2_w = (44.0 * s).max(widths.group_after_w).ceil();

    let group1_w = lbl1_w + lbl_gap + btn_w[0] + btn_gap + btn_w[1];
    let group2_w = lbl2_w
        + lbl_gap
        + btn_w[2]
        + btn_gap
        + btn_w[3]
        + btn_gap
        + btn_w[4]
        + btn_gap
        + btn_w[5]
        + btn_gap
        + btn_w[6];
    let dismiss_w = btn_w[7];

    let single_row_w = pad_x * 2.0 + group1_w + group_gap + group2_w + group_gap + dismiss_w;
    let max_allowed_w = (260.0 * s).max(host_w - side_margin * 2.0);

    if single_row_w <= max_allowed_w {
        out.two_row_layout = false;
        let panel_w = single_row_w;
        let panel_h = pad_y * 2.0 + btn_h;
        let left = (host_rect.left + (host_w - panel_w) * 0.5)
            .clamp(
                host_rect.left + side_margin,
                (host_rect.left + side_margin).max(host_rect.right - panel_w - side_margin),
            )
            .round();
        let top = (host_rect.top + top_margin).round();
        out.panel_rect = RectF::new(left, top, left + panel_w, top + panel_h);

        let y0 = top + pad_y;
        let y1 = y0 + btn_h;
        let mut x = left + pad_x;

        out.group1_label_rect = RectF::new(x, y0, x + lbl1_w, y1);
        x += lbl1_w + lbl_gap;
        out.btn_rects[0] = RectF::new(x, y0, x + btn_w[0], y1);
        x += btn_w[0] + btn_gap;
        out.btn_rects[1] = RectF::new(x, y0, x + btn_w[1], y1);
        x += btn_w[1];

        out.divider_x = (x + group_gap * 0.5).round();
        out.divider_top = y0 + 4.0 * s;
        out.divider_bottom = y1 - 4.0 * s;
        x += group_gap;

        out.group2_label_rect = RectF::new(x, y0, x + lbl2_w, y1);
        x += lbl2_w + lbl_gap;
        for i in 2..=6 {
            out.btn_rects[i] = RectF::new(x, y0, x + btn_w[i], y1);
            x += btn_w[i] + btn_gap;
        }
        x = x - btn_gap + group_gap;
        out.btn_rects[7] = RectF::new(x, y0, x + btn_w[7], y1);
    } else {
        out.two_row_layout = true;
        let row1_content_w = group1_w + group_gap + dismiss_w;
        let row2_content_w = group2_w;
        let inner_w = row1_content_w.max(row2_content_w);
        let panel_w = max_allowed_w.min(pad_x * 2.0 + inner_w);
        let panel_h = pad_y * 2.0 + btn_h * 2.0 + row_gap;
        let left = (host_rect.left + (host_w - panel_w) * 0.5)
            .clamp(
                host_rect.left + side_margin,
                (host_rect.left + side_margin).max(host_rect.right - panel_w - side_margin),
            )
            .round();
        let top = (host_rect.top + top_margin).round();
        out.panel_rect = RectF::new(left, top, left + panel_w, top + panel_h);
        let avail_inner_w = (panel_w - pad_x * 2.0).max(1.0);

        // 第 1 行：元素吸附 + 右侧「知道了」
        let r1_y0 = top + pad_y;
        let r1_y1 = r1_y0 + btn_h;
        let r1_scale = if row1_content_w > avail_inner_w && row1_content_w > 0.0 {
            avail_inner_w / row1_content_w
        } else {
            1.0
        };
        let r1_lbl_w = (lbl1_w * r1_scale).floor();
        let r1_lbl_gap = (lbl_gap * r1_scale).floor();
        let r1_btn_gap = (btn_gap * r1_scale).floor().max(1.0);
        let r1_btn0_w = (btn_w[0] * r1_scale).floor();
        let r1_btn1_w = (btn_w[1] * r1_scale).floor();
        let r1_dismiss_w = (dismiss_w * r1_scale).floor();

        let mut x1 = left + pad_x;
        out.group1_label_rect = RectF::new(x1, r1_y0, x1 + r1_lbl_w, r1_y1);
        x1 += r1_lbl_w + r1_lbl_gap;
        out.btn_rects[0] = RectF::new(x1, r1_y0, x1 + r1_btn0_w, r1_y1);
        x1 += r1_btn0_w + r1_btn_gap;
        out.btn_rects[1] = RectF::new(x1, r1_y0, x1 + r1_btn1_w, r1_y1);
        let dismiss_max_right = out.panel_rect.right - pad_x;
        let dismiss_left = (x1 + r1_btn1_w + r1_btn_gap).max(dismiss_max_right - r1_dismiss_w);
        out.btn_rects[7] = RectF::new(
            dismiss_left,
            r1_y0,
            dismiss_max_right.min(dismiss_left + r1_dismiss_w),
            r1_y1,
        );

        // 第 2 行：框选松手后 5 项动作（超窄屏自动等比防溢出）
        let r2_y0 = r1_y1 + row_gap;
        let r2_y1 = r2_y0 + btn_h;
        let r2_scale = if row2_content_w > avail_inner_w && row2_content_w > 0.0 {
            avail_inner_w / row2_content_w
        } else {
            1.0
        };
        let r2_lbl_w = (lbl2_w * r2_scale).floor();
        let r2_lbl_gap = (lbl_gap * r2_scale).floor();
        let r2_btn_gap = (btn_gap * r2_scale).floor().max(1.0);
        let mut x2 = left + pad_x;
        out.group2_label_rect = RectF::new(x2, r2_y0, x2 + r2_lbl_w, r2_y1);
        x2 += r2_lbl_w + r2_lbl_gap;
        for i in 2..=6 {
            let w = if r2_scale < 1.0 {
                (btn_w[i] * r2_scale).floor()
            } else {
                btn_w[i]
            };
            let right_edge = (out.panel_rect.right - pad_x).min(x2 + w);
            out.btn_rects[i] = RectF::new(x2, r2_y0, right_edge, r2_y1);
            x2 = right_edge + r2_btn_gap;
        }
    }
}

/// 精确命中测试：拦截胶囊内点选，绝不误触发框选拖拽。
#[inline]
pub fn hit_test_first_run_guide(st: &CaptureFirstRunGuideState, x: f32, y: f32) -> FirstRunGuideHit {
    if !st.active_in_session || !point_in_rect(st.panel_rect, x, y) {
        return FirstRunGuideHit::None;
    }
    for (i, &rc) in st.btn_rects.iter().enumerate() {
        if point_in_rect(rc, x, y) {
            return FirstRunGuideHit::from_button_index(i);
        }
    }
    FirstRunGuideHit::PanelBody
}

/// 点击胶囊按钮后需要执行的状态写盘与实时同步结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirstRunGuideClickOutcome {
    pub consumed: bool,
    pub granularity_changed: bool,
    pub after_action_changed: bool,
    pub dismissed: bool,
    pub new_granularity: &'static str,
    pub new_after_action: &'static str,
    pub toast_message: String,
}

/// 处理胶囊按钮点击（供宿主更新配置、持久化 `MicroGuideState` 与弹 Toast 反馈）。
pub fn apply_first_run_guide_click(
    hit: FirstRunGuideHit,
    guide_state: &mut CaptureFirstRunGuideState,
    prefer_zh: bool,
) -> FirstRunGuideClickOutcome {
    let mut out = FirstRunGuideClickOutcome::default();
    if hit == FirstRunGuideHit::None {
        return out;
    }
    out.consumed = true;
    let tr = |zh: &str, en: &str| -> String {
        if prefer_zh { zh.to_string() } else { en.to_string() }
    };
    match hit {
        FirstRunGuideHit::GranularityStandard => {
            out.granularity_changed = true;
            out.new_granularity = "standard";
            out.toast_message = tr(
                "元素吸附已切换：标准区块（滚轮可下钻小控件）",
                "Element Snap: Standard Block (scroll to drill down)",
            );
        }
        FirstRunGuideHit::GranularityFine => {
            out.granularity_changed = true;
            out.new_granularity = "fine";
            out.toast_message = tr("元素吸附已切换：精细控件", "Element Snap: Fine Control");
        }
        FirstRunGuideHit::AfterToolbar => {
            out.after_action_changed = true;
            out.new_after_action = "toolbar";
            out.toast_message = tr("框选松手后：进入截图标注", "After Select: Annotate");
        }
        FirstRunGuideHit::AfterCopy => {
            out.after_action_changed = true;
            out.new_after_action = "copy";
            out.toast_message = tr("框选松手后：截图并复制", "After Select: Copy");
        }
        FirstRunGuideHit::AfterPin => {
            out.after_action_changed = true;
            out.new_after_action = "pin";
            out.toast_message = tr("框选松手后：屏幕贴图", "After Select: Pin to Screen");
        }
        FirstRunGuideHit::AfterOcr => {
            out.after_action_changed = true;
            out.new_after_action = "ocr";
            out.toast_message = tr("框选松手后：直接 OCR", "After Select: Direct OCR");
        }
        FirstRunGuideHit::AfterTranslate => {
            out.after_action_changed = true;
            out.new_after_action = "translate";
            out.toast_message = tr("框选松手后：直接翻译", "After Select: Direct Translate");
        }
        FirstRunGuideHit::Dismiss => {
            guide_state.active_in_session = false;
            guide_state.hovered = FirstRunGuideHit::None;
            guide_state.clear_layout();
            out.dismissed = true;
        }
        FirstRunGuideHit::PanelBody | FirstRunGuideHit::None => {}
    }
    out
}

/// 激活态胶囊按钮的安全填充色与高对比度前景色（1:1 复刻 #489 WCAG 2.1 保护）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstRunGuideActiveColors {
    pub fill: ColorF,
    pub text: ColorF,
}

/// 解析激活态按钮的安全填充色与文字前景色：
/// - 浅色底板下近纯白/低饱和度强调色或深色底板下近纯黑强调色自动回退至深海蓝 `#3B82F6`；
/// - 相对亮度 `<= 0.48` 使用纯白字，高于 `0.48`（如亮黄/极浅青）自动切换深墨文字，彻底消灭白底白字。
pub fn resolve_first_run_guide_active_button_colors(
    is_dark: bool,
    raw_accent: ColorF,
) -> FirstRunGuideActiveColors {
    let fallback_accent = ColorF::rgba(0.231, 0.510, 0.965, 0.96);
    let light_text = ColorF::rgba(1.0, 1.0, 1.0, 0.99);
    let dark_text = ColorF::rgba(0.06, 0.09, 0.16, 0.98);

    let mut fill = raw_accent;
    let max_ch = fill.r.max(fill.g).max(fill.b);
    let min_ch = fill.r.min(fill.g).min(fill.b);
    let chroma = max_ch - min_ch;
    let lum = srgb_relative_luminance(fill);

    let invalid_alpha = !fill.a.is_finite() || fill.a <= 0.05;
    let invisible_on_light = !is_dark && lum > 0.85 && chroma < 0.10;
    let invisible_on_dark = is_dark && lum < 0.04 && chroma < 0.06;
    if invalid_alpha || invisible_on_light || invisible_on_dark {
        fill = fallback_accent;
    }
    fill.a = 0.94;

    let fill_lum = srgb_relative_luminance(fill);
    let text = if fill_lum <= 0.48 { light_text } else { dark_text };
    FirstRunGuideActiveColors { fill, text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::wcag_contrast_ratio;

    fn rects_overlap(a: RectF, b: RectF) -> bool {
        a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
    }

    #[test]
    fn first_run_guide_gate_blocks_non_standard_modes() {
        let base = FirstRunGuideGateInput {
            is_screenshot_mode: true,
            micro_guide_should_show: true,
            ..Default::default()
        };
        assert!(should_show_capture_first_run_guide(&base));
        assert!(!should_show_capture_first_run_guide(&FirstRunGuideGateInput {
            is_screenshot_mode: false,
            ..base
        }));
        assert!(!should_show_capture_first_run_guide(&FirstRunGuideGateInput {
            is_editing_pinned: true,
            ..base
        }));
        assert!(!should_show_capture_first_run_guide(&FirstRunGuideGateInput {
            is_long_image_mode: true,
            ..base
        }));
        assert!(!should_show_capture_first_run_guide(&FirstRunGuideGateInput {
            suppress_first_run_guide: true,
            ..base
        }));
    }

    #[test]
    fn first_run_guide_layout_single_row_and_narrow_two_row_have_zero_overlap() {
        // 1920px 宽屏 @ 100% -> 单行展开且 8 按钮零重叠、零溢出
        let wide_host = RectF::new(0.0, 0.0, 1920.0, 1080.0);
        let mut st = CaptureFirstRunGuideState {
            active_in_session: true,
            ..Default::default()
        };
        compute_first_run_guide_layout(wide_host, 1.0, &FirstRunGuideTextWidths::scaled(1.0), &mut st);
        assert!(!st.two_row_layout);
        assert!(st.panel_rect.left >= wide_host.left && st.panel_rect.right <= wide_host.right);
        for i in 0..FIRST_RUN_GUIDE_BUTTON_COUNT {
            assert!(st.btn_rects[i].is_valid(), "btn {i} invalid");
            assert!(st.btn_rects[i].left >= st.panel_rect.left && st.btn_rects[i].right <= st.panel_rect.right);
            for j in (i + 1)..FIRST_RUN_GUIDE_BUTTON_COUNT {
                assert!(
                    !rects_overlap(st.btn_rects[i], st.btn_rects[j]),
                    "single-row btn {i} and {j} overlap"
                );
            }
        }

        // 720px 窄屏 @ 100% -> 自动双行折行且 8 按钮零重叠、零溢出
        let narrow_host = RectF::new(0.0, 0.0, 720.0, 600.0);
        compute_first_run_guide_layout(narrow_host, 1.0, &FirstRunGuideTextWidths::scaled(1.0), &mut st);
        assert!(st.two_row_layout);
        assert!(st.panel_rect.left >= narrow_host.left && st.panel_rect.right <= narrow_host.right);
        for i in 0..FIRST_RUN_GUIDE_BUTTON_COUNT {
            assert!(st.btn_rects[i].is_valid(), "narrow btn {i} invalid");
            for j in (i + 1)..FIRST_RUN_GUIDE_BUTTON_COUNT {
                assert!(
                    !rects_overlap(st.btn_rects[i], st.btn_rects[j]),
                    "two-row btn {i} and {j} overlap"
                );
            }
        }
    }

    #[test]
    fn first_run_guide_hit_test_and_click_state_transitions() {
        let host = RectF::new(0.0, 0.0, 1920.0, 1080.0);
        let mut st = CaptureFirstRunGuideState {
            active_in_session: true,
            ..Default::default()
        };
        compute_first_run_guide_layout(host, 1.5, &FirstRunGuideTextWidths::scaled(1.5), &mut st);

        let fine_rc = st.btn_rects[1];
        let hit_fine = hit_test_first_run_guide(
            &st,
            (fine_rc.left + fine_rc.right) * 0.5,
            (fine_rc.top + fine_rc.bottom) * 0.5,
        );
        assert_eq!(hit_fine, FirstRunGuideHit::GranularityFine);
        let out_fine = apply_first_run_guide_click(hit_fine, &mut st, true);
        assert!(out_fine.consumed && out_fine.granularity_changed);
        assert_eq!(out_fine.new_granularity, "fine");

        let dismiss_rc = st.btn_rects[7];
        let hit_dismiss = hit_test_first_run_guide(
            &st,
            (dismiss_rc.left + dismiss_rc.right) * 0.5,
            (dismiss_rc.top + dismiss_rc.bottom) * 0.5,
        );
        assert_eq!(hit_dismiss, FirstRunGuideHit::Dismiss);
        let out_dismiss = apply_first_run_guide_click(hit_dismiss, &mut st, true);
        assert!(out_dismiss.dismissed && !st.active_in_session);
        assert_eq!(
            hit_test_first_run_guide(&st, (dismiss_rc.left + dismiss_rc.right) * 0.5, (dismiss_rc.top + dismiss_rc.bottom) * 0.5),
            FirstRunGuideHit::None
        );
    }

    #[test]
    fn first_run_guide_active_colors_guard_against_white_on_white() {
        // 浅色面板传入近纯白强调色 -> 自动回退深海蓝 + 白字，保证高对比度
        let light_white = resolve_first_run_guide_active_button_colors(false, ColorF::WHITE);
        assert!(wcag_contrast_ratio(light_white.fill, light_white.text) >= 3.5);
        assert!(light_white.fill.b > light_white.fill.r + 0.3);

        // 亮黄色强调色 -> 自动切深墨文字，对比度高
        let bright_yellow = resolve_first_run_guide_active_button_colors(false, ColorF::from_hex(0xFDE047, 1.0));
        assert!(bright_yellow.text.r < 0.2);
        assert!(wcag_contrast_ratio(bright_yellow.fill, bright_yellow.text) >= 7.0);
    }
}
