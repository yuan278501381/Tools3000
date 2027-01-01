//! 全局轻提示 (`ToastOverlay`)、粘贴队列浮层 (`PasteQueueOverlay`) 与动作流实时直框 (`QuickRegionMarqueeOverlay`)。
//!
//! 设计红线：
//! - 100% 联动 `t3k_graphics::palette` 与 `t3k_system::RuntimeCapabilitiesSnapshot`：
//!   高对比度模式下强制 WCAG AAA 纯实底 (`alpha = 1.0`, 对比度 >= 7.0:1)；
//! - 响应 Windows `TextScaleFactor`（字号与胶囊度量自适应）与 `reduced_motion`（跳过淡入淡出动效）；
//! - 严禁建立全屏透明窗口，直框严格采用局部动态最小包围盒（FocusAssistAvoidance 合规）；
//! - 100% 零 Emoji，全部纯文本与矢量几何表达。

use serde::{Deserialize, Serialize};
use t3k_graphics::palette::{SurfaceMaterial, ThemePalette};
use t3k_graphics::{ColorF, PointF, RectF, RectI};
use t3k_system::{RuntimeCapabilitiesSnapshot, clamp_text_scale_factor};

/// 轻提示清透冰晶毛玻璃与 WCAG AAA 高对比度双态调色板（单一事实源 SSOT）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToastGlassPalette {
    pub bg_top: ColorF,
    pub bg_bottom: ColorF,
    pub outer_contour: ColorF,
    pub inner_rim_top: ColorF,
    pub inner_rim_bottom: ColorF,
    pub text: ColorF,
    pub text_halo: ColorF,
    pub shadow_near: ColorF,
    pub shadow_far: ColorF,
    pub is_high_contrast: bool,
}

impl ToastGlassPalette {
    /// 按明暗主题与高对比度状态解析调色板；高对比度模式强制联动 `ThemePalette` WCAG AAA 实底令牌。
    pub fn for_theme(is_dark: bool, high_contrast: bool) -> Self {
        if high_contrast {
            let hc = ThemePalette::resolve_for_state(
                is_dark,
                true,
                SurfaceMaterial::PurePorcelain,
                "blue",
            );
            return Self {
                bg_top: hc.panel_bg,
                bg_bottom: hc.panel_bg,
                outer_contour: hc.panel_border,
                inner_rim_top: hc.accent,
                inner_rim_bottom: hc.accent,
                text: hc.primary_text,
                text_halo: ColorF::TRANSPARENT,
                shadow_near: ColorF::TRANSPARENT,
                shadow_far: ColorF::TRANSPARENT,
                is_high_contrast: true,
            };
        }
        if is_dark {
            Self {
                bg_top: ColorF::rgb_u8(46, 52, 68, 0.62),
                bg_bottom: ColorF::rgb_u8(30, 34, 46, 0.56),
                outer_contour: ColorF::rgba(0.0, 0.0, 0.0, 0.20),
                inner_rim_top: ColorF::rgba(1.0, 1.0, 1.0, 0.30),
                inner_rim_bottom: ColorF::rgba(1.0, 1.0, 1.0, 0.11),
                text: ColorF::rgb_u8(248, 250, 252, 0.96),
                text_halo: ColorF::rgba(0.0, 0.0, 0.0, 0.22),
                shadow_near: ColorF::rgba(0.0, 0.0, 0.0, 0.12),
                shadow_far: ColorF::rgba(0.0, 0.0, 0.0, 0.06),
                is_high_contrast: false,
            }
        } else {
            Self {
                bg_top: ColorF::rgba(1.0, 1.0, 1.0, 0.74),
                bg_bottom: ColorF::rgb_u8(246, 250, 255, 0.66),
                outer_contour: ColorF::rgb_u8(100, 116, 139, 0.18),
                inner_rim_top: ColorF::rgba(1.0, 1.0, 1.0, 0.95),
                inner_rim_bottom: ColorF::rgba(1.0, 1.0, 1.0, 0.62),
                text: ColorF::rgb_u8(15, 23, 42, 0.92),
                text_halo: ColorF::rgba(1.0, 1.0, 1.0, 0.45),
                shadow_near: ColorF::rgb_u8(15, 23, 42, 0.042),
                shadow_far: ColorF::rgb_u8(15, 23, 42, 0.020),
                is_high_contrast: false,
            }
        }
    }

    /// 联动运行期 12 维环境能力快照自动解析调色板。
    pub fn resolve_with_capabilities(is_dark: bool, caps: &RuntimeCapabilitiesSnapshot) -> Self {
        Self::for_theme(is_dark, caps.high_contrast)
    }

    /// 解析用户配置主题字符串（`"dark"` / `"light"` / `"auto"`）与系统暗色偏好。
    pub fn resolve_is_dark(configured_theme: &str, system_dark: bool) -> bool {
        if configured_theme.eq_ignore_ascii_case("dark") {
            return true;
        }
        if configured_theme.eq_ignore_ascii_case("light") {
            return false;
        }
        system_dark
    }
}

/// 轻提示排版与几何样式求解器（对齐 `ToastStyle.h` 并联动 `TextScaleFactor`）。
pub struct ToastStyle;

impl ToastStyle {
    pub const BASE_WIDTH: i32 = 600;
    pub const BASE_HEIGHT: i32 = 80;
    pub const BASE_BOTTOM_MARGIN: i32 = 48;
    pub const BASE_FONT_SIZE: f32 = 15.5;
    pub const STROKE_WIDTH: f32 = 2.0;
    pub const HORIZONTAL_PADDING: f32 = 24.0;
    pub const VERTICAL_PADDING: f32 = 14.0;
    pub const MIN_CAPSULE_WIDTH: f32 = 140.0;
    pub const MIN_CAPSULE_HEIGHT: f32 = 46.0;
    pub const MAX_BASE_TEXT_WIDTH: f32 = 680.0;
    pub const OUTER_MARGIN: f32 = 10.0;

    /// 剥离机器日志状态标签前缀（`[OK]` / `[INFO]` / `[WARN]` / `[WARNING]` / `[ERROR]` / `[ERR]` / `[SUCCESS]` / `[DONE]` / `[FAIL]`）。
    pub fn strip_machine_status_prefix(raw: &str) -> &str {
        let trimmed = raw.trim_start_matches([' ', '\t']);
        if trimmed.len() < 4 || !trimmed.starts_with('[') {
            return trimmed;
        }
        let Some(close_pos) = trimmed.find(']') else {
            return trimmed;
        };
        if !(3..=9).contains(&close_pos) {
            return trimmed;
        }
        let tag = &trimmed[1..close_pos];
        let is_known_tag = tag.eq_ignore_ascii_case("OK")
            || tag.eq_ignore_ascii_case("INFO")
            || tag.eq_ignore_ascii_case("WARN")
            || tag.eq_ignore_ascii_case("WARNING")
            || tag.eq_ignore_ascii_case("ERROR")
            || tag.eq_ignore_ascii_case("ERR")
            || tag.eq_ignore_ascii_case("SUCCESS")
            || tag.eq_ignore_ascii_case("DONE")
            || tag.eq_ignore_ascii_case("FAIL");
        if !is_known_tag {
            return trimmed;
        }
        let rest = trimmed[close_pos + 1..].trim_start_matches([' ', '\t']);
        if rest.is_empty() { trimmed } else { rest }
    }

    /// 贴在工作区底部居中，避开任务栏与顶边越界。
    #[inline]
    pub fn origin_y_for_work_area(
        work_top: i32,
        work_bottom: i32,
        height: i32,
        bottom_margin: i32,
    ) -> i32 {
        if height <= 0 {
            return work_top;
        }
        let y = work_bottom - height - bottom_margin.max(0);
        work_top.max(y)
    }

    /// 计算结合 DPI 与 Windows `TextScaleFactor` 的实际渲染字号（底线 >= 11.8px）。
    #[inline]
    pub fn resolve_font_size(dpi_scale: f32, text_scale_factor: f32) -> f32 {
        let s = dpi_scale.clamp(0.75, 5.0);
        let ts = clamp_text_scale_factor(text_scale_factor);
        (Self::BASE_FONT_SIZE * s * ts).max(11.8)
    }

    /// 计算当前工作区宽度与 DPI 下的最大文本排版宽度。
    pub fn max_text_layout_width(dpi_scale: f32, work_area_width: i32) -> f32 {
        let scale = dpi_scale.max(0.5);
        let by_screen = if work_area_width > 0 {
            let overhead = (Self::HORIZONTAL_PADDING * 2.0 + Self::OUTER_MARGIN * 2.0) * scale;
            ((work_area_width as f32) * 0.72 - overhead).max(200.0 * scale)
        } else {
            Self::MAX_BASE_TEXT_WIDTH * scale
        };
        (Self::MAX_BASE_TEXT_WIDTH * scale).min(by_screen)
    }

    /// 按实测文本尺寸、DPI 与 `TextScaleFactor` 计算悬浮胶囊物理像素尺寸。
    pub fn capsule_size_for_text_metrics(
        measured_text_width: f32,
        measured_text_height: f32,
        dpi_scale: f32,
        text_scale_factor: f32,
        work_area_width: i32,
    ) -> (i32, i32) {
        let scale = dpi_scale.max(0.5);
        let ts = clamp_text_scale_factor(text_scale_factor);
        let max_text_w = Self::max_text_layout_width(scale, work_area_width);
        let clamped_text_w = measured_text_width.clamp(1.0, max_text_w);
        let min_w = Self::MIN_CAPSULE_WIDTH * scale;
        let min_h = Self::MIN_CAPSULE_HEIGHT * scale * ts.sqrt();
        let cap_w = min_w.max((clamped_text_w + Self::HORIZONTAL_PADDING * 2.0 * scale).ceil());
        let cap_h =
            min_h.max((measured_text_height.max(1.0) + Self::VERTICAL_PADDING * 2.0 * scale).ceil());
        (cap_w as i32, cap_h as i32)
    }
}

/// Toast 胶囊动画阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToastAnimPhase {
    Hidden,
    FadeIn,
    Holding,
    FadeOut,
}

/// Toast 轻提示运行时状态机与布局求解器。
#[derive(Debug, Clone)]
pub struct ToastOverlay {
    enabled: bool,
    display_text: String,
    phase: ToastAnimPhase,
    phase_start_ms: u64,
    fade_in_ms: u64,
    hold_ms: u64,
    fade_out_ms: u64,
    opacity: f32,
    anim_scale: f32,
}

impl Default for ToastOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastOverlay {
    pub const DEFAULT_FADE_IN_MS: u64 = 160;
    pub const DEFAULT_HOLD_MS: u64 = 1800;
    pub const DEFAULT_FADE_OUT_MS: u64 = 240;

    pub fn new() -> Self {
        Self {
            enabled: true,
            display_text: String::new(),
            phase: ToastAnimPhase::Hidden,
            phase_start_ms: 0,
            fade_in_ms: Self::DEFAULT_FADE_IN_MS,
            hold_ms: Self::DEFAULT_HOLD_MS,
            fade_out_ms: Self::DEFAULT_FADE_OUT_MS,
            opacity: 0.0,
            anim_scale: 1.0,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.hide_now();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn phase(&self) -> ToastAnimPhase {
        self.phase
    }

    pub fn display_text(&self) -> &str {
        &self.display_text
    }

    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    pub fn anim_scale(&self) -> f32 {
        self.anim_scale
    }

    /// 触发轻提示（自动剥离 `[OK]` 等机器状态前缀；`reduced_motion == true` 时 0ms 瞬显）。
    pub fn show_toast(
        &mut self,
        raw_text: &str,
        now_ms: u64,
        caps: &RuntimeCapabilitiesSnapshot,
    ) -> bool {
        self.show_toast_with_duration(raw_text, now_ms, None, caps)
    }

    /// 触发轻提示并允许按调用方语义自定义停留时长（`None` 沿用 1800ms，否则钳位至 `[300, 10000]` ms）。
    pub fn show_toast_with_duration(
        &mut self,
        raw_text: &str,
        now_ms: u64,
        duration_ms: Option<u64>,
        caps: &RuntimeCapabilitiesSnapshot,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let cleaned = ToastStyle::strip_machine_status_prefix(raw_text);
        if cleaned.is_empty() {
            return false;
        }
        self.display_text = cleaned.to_string();
        self.hold_ms = duration_ms
            .map(|ms| ms.clamp(300, 10_000))
            .unwrap_or(Self::DEFAULT_HOLD_MS);
        self.phase_start_ms = now_ms;
        if caps.reduced_motion {
            self.phase = ToastAnimPhase::Holding;
            self.opacity = 1.0;
            self.anim_scale = 1.0;
        } else {
            self.phase = ToastAnimPhase::FadeIn;
            self.opacity = 0.05;
            self.anim_scale = 0.94;
        }
        true
    }

    pub fn hide_now(&mut self) {
        self.phase = ToastAnimPhase::Hidden;
        self.opacity = 0.0;
        self.anim_scale = 1.0;
    }

    /// 推进轻提示动画状态机；返回 `true` 表示仍在显示需要继续渲染。
    pub fn tick(&mut self, now_ms: u64, caps: &RuntimeCapabilitiesSnapshot) -> bool {
        let elapsed = now_ms.saturating_sub(self.phase_start_ms);
        match self.phase {
            ToastAnimPhase::Hidden => false,
            ToastAnimPhase::FadeIn => {
                if caps.reduced_motion || self.fade_in_ms == 0 || elapsed >= self.fade_in_ms {
                    self.phase = ToastAnimPhase::Holding;
                    self.phase_start_ms = now_ms;
                    self.opacity = 1.0;
                    self.anim_scale = 1.0;
                } else {
                    let t = (elapsed as f32 / self.fade_in_ms as f32).clamp(0.0, 1.0);
                    let eased = 1.0 - (1.0 - t) * (1.0 - t);
                    self.opacity = eased;
                    self.anim_scale = 0.94 + 0.06 * eased;
                }
                true
            }
            ToastAnimPhase::Holding => {
                self.opacity = 1.0;
                self.anim_scale = 1.0;
                if elapsed >= self.hold_ms {
                    if caps.reduced_motion || self.fade_out_ms == 0 {
                        self.hide_now();
                        return false;
                    }
                    self.phase = ToastAnimPhase::FadeOut;
                    self.phase_start_ms = now_ms;
                }
                true
            }
            ToastAnimPhase::FadeOut => {
                if caps.reduced_motion || self.fade_out_ms == 0 || elapsed >= self.fade_out_ms {
                    self.hide_now();
                    return false;
                }
                let t = (elapsed as f32 / self.fade_out_ms as f32).clamp(0.0, 1.0);
                self.opacity = (1.0 - t) * (1.0 - t);
                self.anim_scale = 1.0;
                true
            }
        }
    }

    /// 计算轻提示在工作区底部的居中安全定位矩形（支持负坐标多屏工作区）。
    pub fn compute_placement(
        work_area: RectI,
        measured_text_w: f32,
        measured_text_h: f32,
        dpi_scale: f32,
        caps: &RuntimeCapabilitiesSnapshot,
    ) -> RectI {
        let work_w = work_area.width().max(1);
        let (cap_w, cap_h) = ToastStyle::capsule_size_for_text_metrics(
            measured_text_w,
            measured_text_h,
            dpi_scale,
            caps.text_scale_factor,
            work_w,
        );
        let margin = (ToastStyle::OUTER_MARGIN * dpi_scale.max(0.5)).ceil() as i32;
        let win_w = cap_w + margin * 2;
        let win_h = cap_h + margin * 2;
        let bottom_margin = ((ToastStyle::BASE_BOTTOM_MARGIN as f32) * dpi_scale.max(0.5)).round() as i32;
        let x = work_area.left + (work_w - win_w) / 2;
        let y = ToastStyle::origin_y_for_work_area(work_area.top, work_area.bottom, win_h, bottom_margin);
        RectI::from_xywh(x, y, win_w, win_h)
    }
}

// ── PasteQueueOverlay（粘贴队列微晶玻璃进度胶囊） ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteQueueButtonId {
    None,
    PasteNext,
    AutoFillTab,
    Skip,
    Close,
    Badge,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasteQueueSnapshot {
    pub active: bool,
    pub recording: bool,
    pub auto_filling: bool,
    pub current_index: usize,
    pub total_count: usize,
    pub next_preview_text: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PasteQueueNextItemWire {
    preview: String,
    kind: String,
    color_hex: String,
    image_width: u32,
    image_height: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PasteQueueSnapshotWire {
    active: bool,
    recording: bool,
    auto_filling: bool,
    current_index: usize,
    total_count: usize,
    next_preview_text: String,
    next_item: Option<PasteQueueNextItemWire>,
}

impl<'de> Deserialize<'de> for PasteQueueSnapshot {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = PasteQueueSnapshotWire::deserialize(deserializer)?;
        let next_preview_text = if !wire.next_preview_text.trim().is_empty() {
            wire.next_preview_text
        } else if let Some(ref item) = wire.next_item {
            Self::format_typed_preview(
                &item.kind,
                &item.preview,
                item.image_width,
                item.image_height,
                &item.color_hex,
                true,
            )
        } else {
            String::new()
        };
        Ok(Self {
            active: wire.active,
            recording: wire.recording,
            auto_filling: wire.auto_filling,
            current_index: wire.current_index,
            total_count: wire.total_count,
            next_preview_text,
        })
    }
}

impl PasteQueueSnapshot {
    #[inline]
    pub const fn has_pending(&self) -> bool {
        self.total_count > 0 && self.current_index < self.total_count
    }

    /// 按条目类型格式化下一条预览文案（对齐 `main:PasteQueueOverlay.cpp`：`[图片] 1920x1080` / `[文件] foo.txt`）。
    pub fn format_typed_preview(
        kind: &str,
        preview: &str,
        image_width: u32,
        image_height: u32,
        color_hex: &str,
        is_zh: bool,
    ) -> String {
        let low_kind = kind.trim().to_ascii_lowercase();
        let trimmed = preview.trim().replace(['\r', '\n'], " ");
        if low_kind.contains("image") || low_kind == "png" {
            let tag = if is_zh { "[图片]" } else { "[Image]" };
            if image_width > 0 && image_height > 0 {
                return format!("{tag} {image_width}x{image_height}");
            }
            if !trimmed.is_empty() && !trimmed.starts_with('[') {
                return format!("{tag} {trimmed}");
            }
            return if trimmed.is_empty() {
                tag.to_string()
            } else {
                trimmed
            };
        }
        if low_kind.contains("file") {
            let tag = if is_zh { "[文件]" } else { "[File]" };
            let first_line = preview
                .lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let base = first_line
                .rsplit(['\\', '/'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(first_line);
            if !base.is_empty() && !base.starts_with('[') {
                return format!("{tag} {base}");
            }
            return if trimmed.is_empty() {
                tag.to_string()
            } else {
                trimmed
            };
        }
        if low_kind.contains("color") && !color_hex.trim().is_empty() {
            return color_hex.trim().to_string();
        }
        trimmed
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PasteQueueLayoutMetrics {
    pub window_width: i32,
    pub window_height: i32,
    pub capsule_rect: RectF,
    pub badge_rect: RectF,
    pub text_area_rect: RectF,
    pub button_rects: [RectF; 4],
    pub corner_radius: f32,
}

/// 粘贴队列原生悬浮胶囊布局、无焦点扩展样式与点击命中求解器。
pub struct PasteQueueOverlay;

impl PasteQueueOverlay {
    pub const OUTER_MARGIN_DIP: f32 = 10.0;
    pub const CAPSULE_WIDTH_DIP: f32 = 472.0;
    pub const CAPSULE_HEIGHT_DIP: f32 = 56.0;
    pub const BUTTON_SIZE_DIP: f32 = 28.0;
    pub const BUTTON_GAP_DIP: f32 = 6.0;
    pub const CORNER_RADIUS_DIP: f32 = 16.0;

    /// Win32 无焦点交互浮层标准扩展样式位常量。
    pub const WS_EX_LAYERED: u32 = 0x0008_0000;
    pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
    pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;

    /// 跨 DPI + `TextScaleFactor` 纯数学布局求解（100% 对齐 `PasteQueueOverlay.cpp`）。
    pub fn compute_layout_metrics(
        dpi_scale: f32,
        text_scale_factor: f32,
        work_area_width: i32,
    ) -> PasteQueueLayoutMetrics {
        let s = dpi_scale.clamp(0.75, 4.0);
        let ts = clamp_text_scale_factor(text_scale_factor);
        let margin = Self::OUTER_MARGIN_DIP * s;
        let mut cap_w = Self::CAPSULE_WIDTH_DIP * s * (1.0 + (ts - 1.0) * 0.35);
        if work_area_width > 0 {
            let max_w = ((work_area_width as f32) - margin * 2.0 - 16.0 * s).max(280.0 * s);
            cap_w = cap_w.min(max_w);
        }
        let cap_h = Self::CAPSULE_HEIGHT_DIP * s * (1.0 + (ts - 1.0) * 0.40);

        let capsule_rect = RectF::new(margin, margin, margin + cap_w, margin + cap_h);
        let pad_x = 12.0 * s;
        let badge_w = 72.0 * s * (1.0 + (ts - 1.0) * 0.30);
        let badge_h = 26.0 * s * (1.0 + (ts - 1.0) * 0.35);
        let badge_y = capsule_rect.top + (cap_h - badge_h) * 0.5;
        let badge_rect = RectF::new(
            capsule_rect.left + pad_x,
            badge_y,
            capsule_rect.left + pad_x + badge_w,
            badge_y + badge_h,
        );

        let btn_size = Self::BUTTON_SIZE_DIP * s;
        let btn_gap = Self::BUTTON_GAP_DIP * s;
        let btn_y = capsule_rect.top + (cap_h - btn_size) * 0.5;
        let mut button_rects = [RectF::default(); 4];
        let mut right_cursor = capsule_rect.right - pad_x;
        for i in (0..4).rev() {
            let left_x = right_cursor - btn_size;
            button_rects[i] = RectF::new(left_x, btn_y, right_cursor, btn_y + btn_size);
            right_cursor = left_x - btn_gap;
        }

        let text_left = badge_rect.right + 10.0 * s;
        let text_right = (button_rects[0].left - 10.0 * s).max(text_left + 48.0 * s);
        let text_area_rect = RectF::new(
            text_left,
            capsule_rect.top + 8.0 * s,
            text_right,
            capsule_rect.bottom - 8.0 * s,
        );

        PasteQueueLayoutMetrics {
            window_width: (cap_w + margin * 2.0).ceil() as i32,
            window_height: (cap_h + margin * 2.0).ceil() as i32,
            capsule_rect,
            badge_rect,
            text_area_rect,
            button_rects,
            corner_radius: Self::CORNER_RADIUS_DIP * s,
        }
    }

    /// 点击命中判定（带可选热区容差 `pad_px`）。
    pub fn hit_test_button(
        layout: &PasteQueueLayoutMetrics,
        x: f32,
        y: f32,
        pad_px: f32,
    ) -> PasteQueueButtonId {
        let pad = pad_px.max(0.0);
        let ids = [
            PasteQueueButtonId::PasteNext,
            PasteQueueButtonId::AutoFillTab,
            PasteQueueButtonId::Skip,
            PasteQueueButtonId::Close,
        ];
        for (idx, rect) in layout.button_rects.iter().enumerate() {
            if x >= rect.left - pad
                && x <= rect.right + pad
                && y >= rect.top - pad
                && y <= rect.bottom + pad
            {
                return ids[idx];
            }
        }
        let br = layout.badge_rect;
        if x >= br.left - pad && x <= br.right + pad && y >= br.top - pad && y <= br.bottom + pad {
            return PasteQueueButtonId::Badge;
        }
        PasteQueueButtonId::None
    }

    /// 校验当前队列状态下按钮是否允许交互。
    pub const fn is_button_interactive(
        snapshot: &PasteQueueSnapshot,
        btn: PasteQueueButtonId,
    ) -> bool {
        match btn {
            PasteQueueButtonId::Close => true,
            PasteQueueButtonId::Badge => snapshot.recording,
            PasteQueueButtonId::AutoFillTab => snapshot.auto_filling || snapshot.has_pending(),
            PasteQueueButtonId::PasteNext | PasteQueueButtonId::Skip => snapshot.has_pending(),
            PasteQueueButtonId::None => false,
        }
    }

    /// 构造保证不抢焦且可交互点击的扩展样式位（置位 `NOACTIVATE` 并清除 `TRANSPARENT`）。
    pub const fn build_interactive_overlay_ex_style(current_ex_style: u32) -> u32 {
        (current_ex_style
            | Self::WS_EX_LAYERED
            | Self::WS_EX_TOPMOST
            | Self::WS_EX_TOOLWINDOW
            | Self::WS_EX_NOACTIVATE)
            & !Self::WS_EX_TRANSPARENT
    }

    /// 计算粘贴队列浮层在工作区右下角的默认安全停靠坐标（1:1 对齐 `main:PasteQueueOverlay.cpp`，避让底部居中 Toast）。
    pub fn compute_default_position(
        work_area: RectI,
        width: i32,
        height: i32,
        dpi_scale: f32,
    ) -> (i32, i32) {
        let s = dpi_scale.clamp(0.75, 4.0);
        let margin_right = (20.0 * s).round() as i32;
        let margin_bottom = (24.0 * s).round() as i32;
        let max_x = work_area.left.max(work_area.right - width);
        let max_y = work_area.top.max(work_area.bottom - height);
        let x = (work_area.right - width - margin_right).clamp(work_area.left, max_x);
        let y = (work_area.bottom - height - margin_bottom).clamp(work_area.top, max_y);
        (x, y)
    }
}

// ── QuickRegionMarqueeOverlay（动作流修饰键+鼠标实时透明直框） ─────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseDragButton {
    #[default]
    None,
    Right,
    Left,
    X1,
    X2,
    Middle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedMouseDragTrigger {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub button: MouseDragButton,
}

impl ParsedMouseDragTrigger {
    pub const fn is_valid(&self) -> bool {
        !matches!(self.button, MouseDragButton::None)
    }
}

/// 解析动作流直框触发规范（左/右键必须带至少 1 个修饰键，中键与 X1/X2 侧键支持无修饰键直拖）。
pub fn parse_mouse_drag_trigger(raw: &str) -> ParsedMouseDragTrigger {
    let mut parsed = ParsedMouseDragTrigger::default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return parsed;
    }
    for tok in trimmed.split('+') {
        let t = tok.trim().to_ascii_lowercase();
        match t.as_str() {
            "ctrl" | "control" => parsed.ctrl = true,
            "alt" | "menu" => parsed.alt = true,
            "shift" => parsed.shift = true,
            "left" | "lbutton" => parsed.button = MouseDragButton::Left,
            "right" | "rbutton" => parsed.button = MouseDragButton::Right,
            "middle" | "mbutton" => parsed.button = MouseDragButton::Middle,
            "x1" | "xbutton1" => parsed.button = MouseDragButton::X1,
            "x2" | "xbutton2" => parsed.button = MouseDragButton::X2,
            _ => return ParsedMouseDragTrigger::default(),
        }
    }
    let has_mod = parsed.ctrl || parsed.alt || parsed.shift;
    if matches!(parsed.button, MouseDragButton::Left | MouseDragButton::Right) && !has_mod {
        return ParsedMouseDragTrigger::default();
    }
    parsed
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegionDragModifierSnapshot {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionDragRule {
    pub workflow_id: String,
    pub display_name: String,
    pub trigger_spec: String,
    pub parsed: ParsedMouseDragTrigger,
    pub app_whitelist: Vec<String>,
    pub app_blacklist: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionDragState {
    Idle,
    Armed,
    Dragging,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RegionDragAction {
    #[default]
    None,
    ConsumedSilent,
    PassthroughClick,
    StartVisual,
    UpdateVisual,
    CancelVisual,
    CommitRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionMouseEventKind {
    Move,
    Down(MouseDragButton),
    Up(MouseDragButton),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionDragStepResult {
    pub action: RegionDragAction,
    pub consume_event: bool,
    pub workflow_id: String,
    pub display_name: String,
    pub region_rect: RectI,
    pub start_point: (i32, i32),
    pub passthrough_button: MouseDragButton,
    pub used_alt_modifier: bool,
}

/// 100% 离线可测轻量透明直框状态机（Idle -> Armed -> Dragging -> Idle）。
#[derive(Debug, Clone)]
pub struct RegionDragTriggerMachine {
    rules: Vec<RegionDragRule>,
    state: RegionDragState,
    start_pt: (i32, i32),
    current_pt: (i32, i32),
    deadzone_px: i32,
    active_rule: RegionDragRule,
}

impl Default for RegionDragTriggerMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl RegionDragTriggerMachine {
    pub const DRAG_DEADZONE_DIP: i32 = 12;
    pub const MIN_COMMIT_WIDTH_PX: i32 = 8;
    pub const MIN_COMMIT_HEIGHT_PX: i32 = 8;

    pub fn new() -> Self {
        Self {
            rules: Vec::new(),
            state: RegionDragState::Idle,
            start_pt: (0, 0),
            current_pt: (0, 0),
            deadzone_px: Self::DRAG_DEADZONE_DIP,
            active_rule: RegionDragRule::default(),
        }
    }

    pub fn scaled_deadzone_px(dpi_scale: f32) -> i32 {
        let s = dpi_scale.clamp(1.0, 5.0);
        ((Self::DRAG_DEADZONE_DIP as f32) * s).round().max(Self::DRAG_DEADZONE_DIP as f32) as i32
    }

    pub const fn normalize_rect(a: (i32, i32), b: (i32, i32)) -> RectI {
        let left = if a.0 < b.0 { a.0 } else { b.0 };
        let top = if a.1 < b.1 { a.1 } else { b.1 };
        let right = if a.0 > b.0 { a.0 } else { b.0 };
        let bottom = if a.1 > b.1 { a.1 } else { b.1 };
        RectI::new(left, top, right, bottom)
    }

    pub fn set_rules(&mut self, mut rules: Vec<RegionDragRule>) {
        self.rules.clear();
        for mut r in rules.drain(..) {
            if !r.parsed.is_valid() {
                r.parsed = parse_mouse_drag_trigger(&r.trigger_spec);
            }
            if !r.workflow_id.is_empty() && r.parsed.is_valid() {
                self.rules.push(r);
            }
        }
        self.reset();
    }

    pub fn state(&self) -> RegionDragState {
        self.state
    }

    pub fn reset(&mut self) {
        self.state = RegionDragState::Idle;
        self.start_pt = (0, 0);
        self.current_pt = (0, 0);
        self.deadzone_px = Self::DRAG_DEADZONE_DIP;
        self.active_rule = RegionDragRule::default();
    }

    fn is_process_allowed(rule: &RegionDragRule, fg_proc: &str) -> bool {
        let norm_fg = fg_proc
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(fg_proc)
            .trim()
            .to_ascii_lowercase();
        if !rule.app_blacklist.is_empty()
            && rule
                .app_blacklist
                .iter()
                .any(|b| b.trim().eq_ignore_ascii_case(&norm_fg))
        {
            return false;
        }
        if rule.app_whitelist.is_empty() {
            return true;
        }
        if norm_fg.is_empty() {
            return false;
        }
        rule.app_whitelist
            .iter()
            .any(|w| w.trim().eq_ignore_ascii_case(&norm_fg))
    }

    pub fn on_mouse_event(
        &mut self,
        event: RegionMouseEventKind,
        pt: (i32, i32),
        mods: RegionDragModifierSnapshot,
        dpi_scale: f32,
        foreground_process: &str,
    ) -> RegionDragStepResult {
        let mut out = RegionDragStepResult::default();
        if self.rules.is_empty() {
            self.reset();
            return out;
        }

        match self.state {
            RegionDragState::Idle => {
                let RegionMouseEventKind::Down(btn) = event else {
                    return out;
                };
                if let Some(rule) = self.rules.iter().find(|r| {
                    r.parsed.button == btn
                        && r.parsed.ctrl == mods.ctrl
                        && r.parsed.alt == mods.alt
                        && r.parsed.shift == mods.shift
                        && Self::is_process_allowed(r, foreground_process)
                }) {
                    self.state = RegionDragState::Armed;
                    self.start_pt = pt;
                    self.current_pt = pt;
                    self.deadzone_px = Self::scaled_deadzone_px(dpi_scale);
                    self.active_rule = rule.clone();
                    out.action = RegionDragAction::ConsumedSilent;
                    out.consume_event = true;
                    out.workflow_id = rule.workflow_id.clone();
                    out.display_name = rule.display_name.clone();
                    out.start_point = pt;
                    out.used_alt_modifier = rule.parsed.alt;
                }
            }
            RegionDragState::Armed => match event {
                RegionMouseEventKind::Move => {
                    self.current_pt = pt;
                    let dx = (pt.0 - self.start_pt.0) as i64;
                    let dy = (pt.1 - self.start_pt.1) as i64;
                    let thr = self.deadzone_px as i64;
                    if dx * dx + dy * dy >= thr * thr {
                        self.state = RegionDragState::Dragging;
                        out.action = RegionDragAction::StartVisual;
                        out.workflow_id = self.active_rule.workflow_id.clone();
                        out.display_name = self.active_rule.display_name.clone();
                        out.region_rect = Self::normalize_rect(self.start_pt, pt);
                        out.start_point = self.start_pt;
                        out.used_alt_modifier = self.active_rule.parsed.alt;
                    }
                }
                RegionMouseEventKind::Up(btn) if btn == self.active_rule.parsed.button => {
                    out.action = RegionDragAction::PassthroughClick;
                    out.consume_event = true;
                    out.workflow_id = self.active_rule.workflow_id.clone();
                    out.start_point = self.start_pt;
                    out.passthrough_button = btn;
                    out.used_alt_modifier = self.active_rule.parsed.alt;
                    self.reset();
                }
                RegionMouseEventKind::Down(btn) if btn != self.active_rule.parsed.button => {
                    out.action = RegionDragAction::CancelVisual;
                    out.used_alt_modifier = self.active_rule.parsed.alt;
                    self.reset();
                }
                _ => {}
            },
            RegionDragState::Dragging => match event {
                RegionMouseEventKind::Move => {
                    self.current_pt = pt;
                    out.action = RegionDragAction::UpdateVisual;
                    out.workflow_id = self.active_rule.workflow_id.clone();
                    out.display_name = self.active_rule.display_name.clone();
                    out.region_rect = Self::normalize_rect(self.start_pt, pt);
                    out.start_point = self.start_pt;
                    out.used_alt_modifier = self.active_rule.parsed.alt;
                }
                RegionMouseEventKind::Up(btn) if btn == self.active_rule.parsed.button => {
                    let rect = Self::normalize_rect(self.start_pt, pt);
                    out.workflow_id = self.active_rule.workflow_id.clone();
                    out.display_name = self.active_rule.display_name.clone();
                    out.region_rect = rect;
                    out.start_point = self.start_pt;
                    out.used_alt_modifier = self.active_rule.parsed.alt;
                    out.consume_event = true;
                    out.action = if rect.width() >= Self::MIN_COMMIT_WIDTH_PX
                        && rect.height() >= Self::MIN_COMMIT_HEIGHT_PX
                    {
                        RegionDragAction::CommitRegion
                    } else {
                        RegionDragAction::CancelVisual
                    };
                    self.reset();
                }
                RegionMouseEventKind::Down(btn) if btn != self.active_rule.parsed.button => {
                    out.action = RegionDragAction::CancelVisual;
                    out.consume_event = true;
                    out.used_alt_modifier = self.active_rule.parsed.alt;
                    self.reset();
                }
                _ => {}
            },
        }
        out
    }

    pub fn on_cancel_key(&mut self) -> RegionDragStepResult {
        let mut out = RegionDragStepResult::default();
        if self.state == RegionDragState::Idle {
            return out;
        }
        out.action = RegionDragAction::CancelVisual;
        out.consume_event = self.state == RegionDragState::Dragging;
        out.used_alt_modifier = self.active_rule.parsed.alt;
        self.reset();
        out
    }
}

/// 局部动态最小包围盒透明直框布局输出（严禁构建全屏窗口）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuickRegionMarqueeGeometry {
    pub window_screen_rect: RectI,
    pub local_selection_rect: RectF,
    pub local_badge_rect: RectF,
    pub badge_origin_screen: PointF,
}

/// 动作流轻量直框覆盖层局部包围盒求解器（FocusAssistAvoidance 合规）。
pub struct QuickRegionMarqueeOverlay;

impl QuickRegionMarqueeOverlay {
    /// 计算选框与角标胶囊的局部最小包围盒（确保物理尺寸严守 `< virtual_screen - 2px`）。
    pub fn compute_marquee_geometry(
        selection_rect: RectI,
        monitor_rect: RectI,
        virtual_bounds: RectI,
        measured_badge_text_w: f32,
        dpi_scale: f32,
        text_scale_factor: f32,
    ) -> Option<QuickRegionMarqueeGeometry> {
        if !selection_rect.is_valid() {
            return None;
        }
        let s = dpi_scale.clamp(1.0, 5.0);
        let ts = clamp_text_scale_factor(text_scale_factor);
        let pad_px = (8.0 * s).ceil() as i32;
        let badge_h = ((28.0 * s * ts.sqrt()).ceil() as i32).max(26);
        let badge_gap = (8.0 * s).ceil() as i32;
        let max_badge_w = ((560.0 * s).ceil() as i32)
            .min(monitor_rect.width() - 16)
            .max(200);
        let badge_w = ((measured_badge_text_w + 32.0 * s).ceil() as i32)
            .clamp((160.0 * s).ceil() as i32, max_badge_w);

        let mut badge_left = selection_rect.left;
        if badge_left + badge_w > monitor_rect.right - 4 {
            badge_left = monitor_rect.right - 4 - badge_w;
        }
        if badge_left < monitor_rect.left + 4 {
            badge_left = monitor_rect.left + 4;
        }

        let mut badge_top = selection_rect.top - badge_gap - badge_h;
        if badge_top < monitor_rect.top + 4 {
            let below_top = selection_rect.bottom + badge_gap;
            if below_top + badge_h <= monitor_rect.bottom - 4 {
                badge_top = below_top;
            } else {
                badge_top = (selection_rect.top + (6.0 * s).ceil() as i32)
                    .max(monitor_rect.top + 4);
            }
        }
        let badge_screen = RectI::from_xywh(badge_left, badge_top, badge_w, badge_h);

        let shadow_pad = (6.0 * s).ceil() as i32;
        let win_left = (selection_rect.left - pad_px).min(badge_screen.left - shadow_pad);
        let win_top = (selection_rect.top - pad_px).min(badge_screen.top - shadow_pad);
        let win_right = (selection_rect.right + pad_px).max(badge_screen.right + shadow_pad);
        let win_bottom = (selection_rect.bottom + pad_px).max(badge_screen.bottom + shadow_pad);

        let max_allow_w = (virtual_bounds.width() - 2).max(1);
        let max_allow_h = (virtual_bounds.height() - 2).max(1);
        let final_w = (win_right - win_left).clamp(1, max_allow_w);
        let final_h = (win_bottom - win_top).clamp(1, max_allow_h);
        let window_screen_rect = RectI::from_xywh(win_left, win_top, final_w, final_h);

        let local_selection_rect = RectF::new(
            (selection_rect.left - win_left) as f32,
            (selection_rect.top - win_top) as f32,
            (selection_rect.right - win_left) as f32,
            (selection_rect.bottom - win_top) as f32,
        );
        let local_badge_rect = RectF::new(
            (badge_screen.left - win_left) as f32,
            (badge_screen.top - win_top) as f32,
            (badge_screen.right - win_left) as f32,
            (badge_screen.bottom - win_top) as f32,
        );
        Some(QuickRegionMarqueeGeometry {
            window_screen_rect,
            local_selection_rect,
            local_badge_rect,
            badge_origin_screen: PointF::new(badge_screen.left as f32, badge_screen.top as f32),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::palette::{WCAG_AAA_CONTRAST_RATIO, wcag_contrast_ratio};
    use t3k_system::{RawRuntimeEnvironment, RuntimeChaosOverrides, resolve_runtime_capabilities};

    #[test]
    fn toast_high_contrast_enforces_wcag_aaa_solid_and_text_scale() {
        let raw = RawRuntimeEnvironment {
            high_contrast: true,
            reduced_motion: true,
            text_scale_factor: 1.5,
            ..Default::default()
        };
        let caps = resolve_runtime_capabilities(&raw, &RuntimeChaosOverrides::default());

        for is_dark in [false, true] {
            let pal = ToastGlassPalette::resolve_with_capabilities(is_dark, &caps);
            assert!(pal.is_high_contrast);
            assert_eq!(pal.bg_top.a, 1.0);
            assert_eq!(pal.bg_bottom.a, 1.0);
            assert!(
                wcag_contrast_ratio(pal.text, pal.bg_top) >= WCAG_AAA_CONTRAST_RATIO,
                "Toast high-contrast must satisfy WCAG AAA >= 7.0"
            );
        }

        let mut overlay = ToastOverlay::new();
        assert!(overlay.show_toast("  [OK]   已复制到剪贴板", 1000, &caps));
        assert_eq!(overlay.display_text(), "已复制到剪贴板");
        // reduced_motion == true 直接进入 Holding 满不透明度，不做渐入缩放
        assert_eq!(overlay.phase(), ToastAnimPhase::Holding);
        assert_eq!(overlay.opacity(), 1.0);
        assert_eq!(overlay.anim_scale(), 1.0);

        let font_1x = ToastStyle::resolve_font_size(1.0, 1.0);
        let font_15x = ToastStyle::resolve_font_size(1.0, caps.text_scale_factor);
        assert!(font_15x > font_1x * 1.45);
    }

    #[test]
    fn toast_strips_machine_prefixes_and_animates_when_motion_enabled() {
        assert_eq!(ToastStyle::strip_machine_status_prefix("[INFO] Ready"), "Ready");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[warn] Low disk"), "Low disk");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[ERROR] Failed"), "Failed");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[SUCCESS] Done"), "Done");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[DONE] Exported"), "Exported");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[FAIL] Network"), "Network");
        assert_eq!(ToastStyle::strip_machine_status_prefix("[Custom] Keep"), "[Custom] Keep");

        let caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment::default(),
            &RuntimeChaosOverrides::default(),
        );
        let mut toast = ToastOverlay::new();
        assert!(toast.show_toast("[OK] Saved", 100, &caps));
        assert_eq!(toast.phase(), ToastAnimPhase::FadeIn);
        assert!(toast.tick(180, &caps));
        assert!(toast.opacity() > 0.2 && toast.opacity() < 1.0);
        assert!(toast.tick(300, &caps));
        assert_eq!(toast.phase(), ToastAnimPhase::Holding);
        assert!(toast.tick(2200, &caps));
        assert_eq!(toast.phase(), ToastAnimPhase::FadeOut);
        assert!(!toast.tick(2600, &caps));
        assert_eq!(toast.phase(), ToastAnimPhase::Hidden);
    }

    #[test]
    fn paste_queue_layout_and_noactivate_ex_style() {
        let layout = PasteQueueOverlay::compute_layout_metrics(1.5, 1.25, 1920);
        assert!(layout.window_width > 0 && layout.window_height > 0);
        let center_close = layout.button_rects[3].center();
        assert_eq!(
            PasteQueueOverlay::hit_test_button(&layout, center_close.x, center_close.y, 0.0),
            PasteQueueButtonId::Close
        );

        let ex = PasteQueueOverlay::build_interactive_overlay_ex_style(
            PasteQueueOverlay::WS_EX_TRANSPARENT,
        );
        assert_ne!(ex & PasteQueueOverlay::WS_EX_NOACTIVATE, 0);
        assert_eq!(ex & PasteQueueOverlay::WS_EX_TRANSPARENT, 0);

        // TQ-05: 默认定位在工作区右下角（绝不与底部居中 Toast 重叠）
        let wa = RectI::new(0, 0, 1920, 1040);
        let (px, py) = PasteQueueOverlay::compute_default_position(wa, 492, 76, 1.0);
        assert_eq!(px, 1920 - 492 - 20);
        assert_eq!(py, 1040 - 76 - 24);
    }

    #[test]
    fn paste_queue_snapshot_deserializes_p1_next_item_without_next_preview_text() {
        // TQ-01 防回退：P1 snapshot_to_json 仅下发 nextItem.preview，未下发 nextPreviewText 时绝不可归零
        let p1_text_payload = serde_json::json!({
            "active": true,
            "recording": false,
            "loopMode": true,
            "autoFilling": false,
            "currentIndex": 1,
            "totalCount": 3,
            "nextItem": {
                "kind": "text",
                "preview": "hello@example.com"
            }
        });
        let snap: PasteQueueSnapshot =
            serde_json::from_value(p1_text_payload).expect("deserialize P1 text snapshot");
        assert!(snap.active);
        assert_eq!(snap.current_index, 1);
        assert_eq!(snap.total_count, 3);
        assert_eq!(snap.next_preview_text, "hello@example.com");

        // 图片与文件类型自动按 kind 格式化预览
        let p1_img_payload = serde_json::json!({
            "active": true,
            "currentIndex": 0,
            "totalCount": 2,
            "nextItem": {
                "kind": "image",
                "preview": "",
                "imageWidth": 1920,
                "imageHeight": 1080
            }
        });
        let img_snap: PasteQueueSnapshot =
            serde_json::from_value(p1_img_payload).expect("deserialize P1 image snapshot");
        assert_eq!(img_snap.next_preview_text, "[图片] 1920x1080");

        let p1_file_payload = serde_json::json!({
            "active": true,
            "currentIndex": 0,
            "totalCount": 1,
            "nextItem": {
                "kind": "file",
                "preview": "D:\\Docs\\report.pdf"
            }
        });
        let file_snap: PasteQueueSnapshot =
            serde_json::from_value(p1_file_payload).expect("deserialize P1 file snapshot");
        assert_eq!(file_snap.next_preview_text, "[文件] report.pdf");

        // 缺字段 JSON 也必须安全默认而不是报错
        let partial: PasteQueueSnapshot =
            serde_json::from_value(serde_json::json!({ "active": true, "totalCount": 1 }))
                .expect("partial snapshot");
        assert!(partial.active);
        assert_eq!(partial.total_count, 1);
        assert!(partial.next_preview_text.is_empty());
    }

    #[test]
    fn quick_region_marquee_deadzone_passthrough_and_local_bbox() {
        assert!(!parse_mouse_drag_trigger("left").is_valid());
        assert!(parse_mouse_drag_trigger("alt+left").is_valid());
        assert!(parse_mouse_drag_trigger("x1").is_valid());

        let mut machine = RegionDragTriggerMachine::new();
        machine.set_rules(vec![RegionDragRule {
            workflow_id: "wf_ocr".into(),
            display_name: "OCR".into(),
            trigger_spec: "alt+right".into(),
            ..Default::default()
        }]);

        let mods = RegionDragModifierSnapshot {
            alt: true,
            ..Default::default()
        };
        let r1 = machine.on_mouse_event(
            RegionMouseEventKind::Down(MouseDragButton::Right),
            (100, 100),
            mods,
            1.0,
            "Code.exe",
        );
        assert_eq!(r1.action, RegionDragAction::ConsumedSilent);
        // 死区内松手 -> 无损透传原点击
        let r2 = machine.on_mouse_event(
            RegionMouseEventKind::Up(MouseDragButton::Right),
            (105, 103),
            mods,
            1.0,
            "Code.exe",
        );
        assert_eq!(r2.action, RegionDragAction::PassthroughClick);
        assert_eq!(r2.passthrough_button, MouseDragButton::Right);

        // 局部最小包围盒必须严格小于虚拟桌面 (-2px)
        let virt = RectI::new(-1920, 0, 1920, 1080);
        let mon = RectI::new(-1920, 0, 0, 1080);
        let geo = QuickRegionMarqueeOverlay::compute_marquee_geometry(
            RectI::new(-1600, 200, -1200, 500),
            mon,
            virt,
            180.0,
            1.0,
            1.0,
        )
        .expect("valid marquee geometry");
        assert!(geo.window_screen_rect.width() < virt.width());
        assert!(geo.window_screen_rect.height() < virt.height());
    }
}
