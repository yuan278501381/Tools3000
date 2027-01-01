//! 按键回显 3x3 九宫格定位纯几何算法、配置规范化与 WCAG AAA 高对比样式令牌。

use serde::{Deserialize, Serialize};

use crate::constants::{
    BASE_HEIGHT_PX, BASE_MARGIN_X_DIP, BASE_MARGIN_Y_DIP, BASE_WIDTH_PX, CANONICAL_POSITIONS,
    DEFAULT_DISPLAY_DURATION_MS, DEFAULT_FONT_SIZE_PX, DEFAULT_MERGE_TIMEOUT_MS,
    DEFAULT_MODIFIER_KEYCAP_OPACITY, DEFAULT_OPACITY_PERCENT, DOCKED_MARGIN_X_DIP,
    DOCKED_MARGIN_Y_DIP, MAX_DISPLAY_DURATION_MS, MAX_FONT_SIZE_PX, MAX_MERGE_TIMEOUT_MS,
    MAX_MODIFIER_KEYCAP_OPACITY, MAX_OFFSET_PX, MAX_OPACITY_PERCENT, MIN_DISPLAY_DURATION_MS,
    MIN_FONT_SIZE_PX, MIN_MERGE_TIMEOUT_MS, MIN_MODIFIER_KEYCAP_OPACITY, MIN_OFFSET_PX,
    MIN_OPACITY_PERCENT, WCAG_AAA_CONTRAST_RATIO,
};

/// 屏幕像素矩形（平台无关纯数据结构）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeycastRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl KeycastRect {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    #[inline]
    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// 按键回显 3x3 九宫格屏幕锚点枚举（单一事实源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeycastAnchor {
    #[default]
    TopLeft = 0,
    TopCenter = 1,
    TopRight = 2,
    MiddleLeft = 3,
    Center = 4,
    MiddleRight = 5,
    BottomLeft = 6,
    BottomCenter = 7,
    BottomRight = 8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycastHorizontalAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycastVerticalAlign {
    Top,
    Middle,
    Bottom,
}

/// 经工作区与 DPI 精确计算后的悬浮窗放置几何结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastPlacementRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub anchor: KeycastAnchor,
}

/// 单胶囊垂直与字体排版度量（与渲染管线 1:1 对齐）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeycastCapsuleMetrics {
    pub scaled_font_size: f32,
    pub keycap_font_size: f32,
    pub plus_font_size: f32,
    pub char_width: f32,
    pub cap_height: f32,
    pub cap_radius: f32,
    pub capsule_height: f32,
    pub capsule_radius: f32,
    pub padding_x: f32,
    pub win_width: f32,
    pub plus_width: f32,
    pub row_step: f32,
    pub border_width: f32,
}

/// RGBA 浮点颜色令牌（各通道范围 `0.0..=1.0`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// 按 WCAG 2.1 定义计算 sRGB 相对亮度（`0.0..=1.0`）。
    pub fn relative_luminance(&self) -> f32 {
        fn to_linear(c: f32) -> f32 {
            let v = c.clamp(0.0, 1.0);
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    /// 计算与另一颜色之间的 WCAG 对比度比值（`1.0..=21.0`）。
    pub fn contrast_ratio(&self, other: &Self) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// 判断是否满足 WCAG AAA 级高对比度基线（`>= 7.0:1`）。
    pub fn meets_wcag_aaa(&self, bg: &Self) -> bool {
        self.contrast_ratio(bg) >= WCAG_AAA_CONTRAST_RATIO
    }

    /// Alpha 预混合在指定不透明背景上的有效可见颜色。
    pub fn composite_over(&self, bg: &Self) -> Self {
        let alpha = self.a.clamp(0.0, 1.0);
        Self {
            r: alpha * self.r + (1.0 - alpha) * bg.r,
            g: alpha * self.g + (1.0 - alpha) * bg.g,
            b: alpha * self.b + (1.0 - alpha) * bg.b,
            a: 1.0,
        }
    }
}

/// 解析十六进制颜色字符串（支持 `#RGB`、`#RRGGBB`、`#RRGGBBAA` 与无 `#` 写法）。
pub fn parse_hex_color(raw: &str, default_alpha: f32) -> Option<RgbaColor> {
    let trimmed = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    let parse_byte = |s: &str| u8::from_str_radix(s, 16).ok().map(|v| f32::from(v) / 255.0);
    match trimmed.len() {
        3 => {
            let chars: Vec<char> = trimmed.chars().collect();
            let r = u8::from_str_radix(&format!("{}{}", chars[0], chars[0]), 16).ok()?;
            let g = u8::from_str_radix(&format!("{}{}", chars[1], chars[1]), 16).ok()?;
            let b = u8::from_str_radix(&format!("{}{}", chars[2], chars[2]), 16).ok()?;
            Some(RgbaColor::new(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                default_alpha.clamp(0.0, 1.0),
            ))
        }
        6 => Some(RgbaColor::new(
            parse_byte(&trimmed[0..2])?,
            parse_byte(&trimmed[2..4])?,
            parse_byte(&trimmed[4..6])?,
            default_alpha.clamp(0.0, 1.0),
        )),
        8 => Some(RgbaColor::new(
            parse_byte(&trimmed[0..2])?,
            parse_byte(&trimmed[2..4])?,
            parse_byte(&trimmed[4..6])?,
            parse_byte(&trimmed[6..8])?,
        )),
        _ => None,
    }
}

/// 系统主题色预设映射（与 `t3k-graphics` 6 大宝石强调色板 1:1 保持一致）。
pub fn resolve_accent_color(accent_name_or_hex: &str) -> RgbaColor {
    if let Some(c) = parse_hex_color(accent_name_or_hex, 1.0) {
        return c;
    }
    match accent_name_or_hex.trim().to_ascii_lowercase().as_str() {
        "purple" | "violet" => RgbaColor::new(0.545, 0.361, 0.965, 1.0), // 魅紫 #8B5CF6
        "mint" | "green" | "emerald" => RgbaColor::new(0.063, 0.725, 0.506, 1.0), // 薄荷绿 #10B981
        "orange" | "amber" | "gold" => RgbaColor::new(0.961, 0.620, 0.043, 1.0), // 琥珀金 #F59E0B
        "coral" | "red" | "rose" => RgbaColor::new(0.957, 0.247, 0.369, 1.0), // 暮霞珊瑚 #F43F5E
        "teal" | "cyan" => RgbaColor::new(0.024, 0.714, 0.831, 1.0), // 冰川青 #06B6D4
        _ => RgbaColor::new(0.231, 0.510, 0.965, 1.0), // 默认微晶蓝 #3B82F6
    }
}

/// 按键回显渲染风格完整样式令牌（自动适配普通深浅背景与高对比度 WCAG AAA 模式）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeycastStyleTokens {
    pub high_contrast_aaa: bool,
    pub is_dark_surface: bool,
    pub capsule_bg: RgbaColor,
    pub capsule_border: RgbaColor,
    pub border_width_px: f32,
    pub text_color: RgbaColor,
    pub modifier_keycap_bg: RgbaColor,
    pub modifier_keycap_border: RgbaColor,
    pub modifier_text_color: RgbaColor,
    pub func_key_bg: RgbaColor,
    pub func_key_border: RgbaColor,
    pub plus_color: RgbaColor,
    pub repeat_badge_bg: RgbaColor,
    pub repeat_badge_border: RgbaColor,
    pub repeat_badge_text: RgbaColor,
}

/// 高对比度模式策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighContrastPolicy {
    #[default]
    Auto,
    ForceAaaDark,
    ForceAaaLight,
    Off,
}

/// 按键回显完整配置结构（与历史 `/keycast` JSON 字段 100% 兼容并扩展隐私与高对比字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeycastSettings {
    pub enabled: bool,
    /// 键盘按键与组合快捷键回显子开关（默认 true，与老配置 100% 兼容）。
    pub show_keyboard: bool,
    /// 拟物矢量鼠标点击与滚轮回显子开关（默认 true，与老配置 100% 兼容）。
    pub show_mouse: bool,
    pub auto_bypass_fullscreen: bool,
    pub filter_mode: String,
    pub include_function_keys: bool,
    pub position: String,
    pub offset_x: i32,
    pub offset_y: i32,
    pub has_custom_position: bool,
    pub custom_x: i32,
    pub custom_y: i32,
    pub merge_recent_keys: bool,
    pub merge_timeout_ms: u64,
    pub display_duration_ms: u64,
    pub font_size: i32,
    pub opacity: i32,
    pub text_color: String,
    pub background_color: String,
    pub modifier_keycap_color: String,
    pub modifier_keycap_opacity: i32,
    pub modifier_text_color: String,
    pub first_key_anim: String,
    pub subsequent_key_anim: String,
    pub row_cascade_anim: bool,
    pub exit_drift_anim: bool,
    /// 密码输入框自动静音保护（默认开启）。
    pub auto_mute_password_fields: bool,
    /// 隐私应用自动静音保护（默认开启，内置 11 个敏感进程）。
    pub auto_mute_privacy_apps: bool,
    /// 用户自定义隐私排除进程名列表（如 `["myvault.exe"]`）。
    pub privacy_excluded_apps: Vec<String>,
    /// 高对比度 WCAG AAA 策略（`auto` / `force_aaa_dark` / `force_aaa_light` / `off`）。
    pub high_contrast_policy: HighContrastPolicy,
}

impl Default for KeycastSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            show_keyboard: true,
            show_mouse: true,
            auto_bypass_fullscreen: true,
            filter_mode: "smart_shortcuts".to_string(),
            include_function_keys: false,
            position: "top_left".to_string(),
            offset_x: 0,
            offset_y: 0,
            has_custom_position: false,
            custom_x: 0,
            custom_y: 0,
            merge_recent_keys: true,
            merge_timeout_ms: DEFAULT_MERGE_TIMEOUT_MS,
            display_duration_ms: DEFAULT_DISPLAY_DURATION_MS,
            font_size: DEFAULT_FONT_SIZE_PX,
            opacity: DEFAULT_OPACITY_PERCENT,
            text_color: "#ffffff".to_string(),
            background_color: "#1c1c22".to_string(),
            modifier_keycap_color: "auto".to_string(),
            modifier_keycap_opacity: DEFAULT_MODIFIER_KEYCAP_OPACITY,
            modifier_text_color: "auto".to_string(),
            first_key_anim: "slide".to_string(),
            subsequent_key_anim: "fade".to_string(),
            row_cascade_anim: true,
            exit_drift_anim: true,
            auto_mute_password_fields: true,
            auto_mute_privacy_apps: true,
            privacy_excluded_apps: Vec::new(),
            high_contrast_policy: HighContrastPolicy::Auto,
        }
    }
}

impl KeycastAnchor {
    pub fn try_parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 24 {
            return None;
        }
        let norm: String = trimmed
            .chars()
            .map(|c| {
                if c == '-' || c == ' ' {
                    '_'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        match norm.as_str() {
            "top_left" => Some(Self::TopLeft),
            "top_center" => Some(Self::TopCenter),
            "top_right" => Some(Self::TopRight),
            "middle_left" => Some(Self::MiddleLeft),
            "center" | "middle_center" => Some(Self::Center),
            "middle_right" => Some(Self::MiddleRight),
            "bottom_left" => Some(Self::BottomLeft),
            "bottom_center" => Some(Self::BottomCenter),
            "bottom_right" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub fn parse_or_default(raw: &str) -> Self {
        Self::try_parse(raw).unwrap_or(Self::TopLeft)
    }

    pub fn as_canonical_str(self) -> &'static str {
        CANONICAL_POSITIONS[self as usize]
    }

    pub const fn horizontal_align(self) -> KeycastHorizontalAlign {
        match self {
            Self::TopLeft | Self::MiddleLeft | Self::BottomLeft => KeycastHorizontalAlign::Left,
            Self::TopCenter | Self::Center | Self::BottomCenter => KeycastHorizontalAlign::Center,
            Self::TopRight | Self::MiddleRight | Self::BottomRight => KeycastHorizontalAlign::Right,
        }
    }

    pub const fn vertical_align(self) -> KeycastVerticalAlign {
        match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => KeycastVerticalAlign::Top,
            Self::MiddleLeft | Self::Center | Self::MiddleRight => KeycastVerticalAlign::Middle,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => {
                KeycastVerticalAlign::Bottom
            }
        }
    }

    /// Alt+拖拽或自由定位后按工作区归一化坐标 `[0..1] x [0..1]` 吸附至最近 3x3 九宫格锚点。
    pub fn from_normalized_point(rel_x: f32, rel_y: f32) -> Self {
        let col = if rel_x < 0.34 {
            0
        } else if rel_x > 0.66 {
            2
        } else {
            1
        };
        let row = if rel_y < 0.34 {
            0
        } else if rel_y > 0.66 {
            2
        } else {
            1
        };
        match row * 3 + col {
            0 => Self::TopLeft,
            1 => Self::TopCenter,
            2 => Self::TopRight,
            3 => Self::MiddleLeft,
            4 => Self::Center,
            5 => Self::MiddleRight,
            6 => Self::BottomLeft,
            7 => Self::BottomCenter,
            _ => Self::BottomRight,
        }
    }
}

/// 规范化九宫格位置字符串。
pub fn normalize_position(raw: &str) -> String {
    KeycastAnchor::parse_or_default(raw)
        .as_canonical_str()
        .to_string()
}

/// 校验位置字符串是否合法。
pub fn is_valid_position_string(raw: &str) -> bool {
    KeycastAnchor::try_parse(raw).is_some()
}

/// 校验过滤模式是否合法。
pub fn is_valid_filter_mode(raw: &str) -> bool {
    matches!(
        raw,
        "smart_shortcuts" | "with_single_modifiers" | "shortcuts_only" | "all_keys"
    )
}

/// 校验动效名称是否合法。
pub fn is_valid_key_anim(raw: &str) -> bool {
    matches!(raw, "slide" | "pop" | "fade" | "none")
}

/// 对外部或反序列化配置执行防御性边界夹紧与合法性归一化。
pub fn sanitize_settings(mut s: KeycastSettings) -> KeycastSettings {
    s.merge_timeout_ms = s
        .merge_timeout_ms
        .clamp(MIN_MERGE_TIMEOUT_MS, MAX_MERGE_TIMEOUT_MS);
    s.display_duration_ms = s
        .display_duration_ms
        .clamp(MIN_DISPLAY_DURATION_MS, MAX_DISPLAY_DURATION_MS);
    s.font_size = s.font_size.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
    s.opacity = s.opacity.clamp(MIN_OPACITY_PERCENT, MAX_OPACITY_PERCENT);
    s.modifier_keycap_opacity = s
        .modifier_keycap_opacity
        .clamp(MIN_MODIFIER_KEYCAP_OPACITY, MAX_MODIFIER_KEYCAP_OPACITY);
    if !is_valid_filter_mode(&s.filter_mode) {
        s.filter_mode = "smart_shortcuts".to_string();
    }
    s.position = normalize_position(&s.position);
    s.offset_x = s.offset_x.clamp(MIN_OFFSET_PX, MAX_OFFSET_PX);
    s.offset_y = s.offset_y.clamp(MIN_OFFSET_PX, MAX_OFFSET_PX);
    if !is_valid_key_anim(&s.first_key_anim) {
        s.first_key_anim = "slide".to_string();
    }
    if !is_valid_key_anim(&s.subsequent_key_anim) {
        s.subsequent_key_anim = "fade".to_string();
    }
    if s.text_color.trim().is_empty() {
        s.text_color = "#ffffff".to_string();
    }
    if s.background_color.trim().is_empty() {
        s.background_color = "#1c1c22".to_string();
    }
    if s.modifier_keycap_color.trim().is_empty() {
        s.modifier_keycap_color = "auto".to_string();
    }
    if s.modifier_text_color.trim().is_empty() {
        s.modifier_text_color = "auto".to_string();
    }
    let mut cleaned_apps = Vec::with_capacity(s.privacy_excluded_apps.len());
    for app in &s.privacy_excluded_apps {
        let norm = normalize_exe_name(app);
        if !norm.is_empty() && !cleaned_apps.contains(&norm) {
            cleaned_apps.push(norm);
        }
    }
    s.privacy_excluded_apps = cleaned_apps;
    s
}

/// 进程名统一归一化（剥离路径与引号、转小写，无扩展名自动补 `.exe`）。
pub fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = s[pos + 1..].trim();
    }
    if s.is_empty() {
        return String::new();
    }
    let mut lower = s.to_ascii_lowercase();
    if !lower.contains('.') {
        lower.push_str(".exe");
    }
    lower
}

/// 按 DPI 计算基准悬浮窗默认逻辑尺寸。
pub fn window_size_for_dpi(dpi: u32) -> (i32, i32) {
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    (
        ((BASE_WIDTH_PX as f32) * scale).round() as i32,
        ((BASE_HEIGHT_PX as f32) * scale).round() as i32,
    )
}

/// 计算与渲染管线严格一致的单胶囊垂直与字体度量。
pub fn compute_capsule_metrics(base_font_size: i32, dpi_scale: f32) -> KeycastCapsuleMetrics {
    let safe_scale = if dpi_scale > 0.1 { dpi_scale } else { 1.0 };
    let clamped_font = base_font_size.clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX) as f32;
    let scaled_font_size = (clamped_font * 0.75).max(12.0) * safe_scale;
    let keycap_font_size = scaled_font_size * 0.82;
    let plus_font_size = scaled_font_size * 0.85;
    let char_width = scaled_font_size * 0.58;
    let cap_height = scaled_font_size * 1.25;
    let outer_inset = (scaled_font_size * 0.36).clamp(5.5 * safe_scale, 14.0 * safe_scale);
    let cap_radius = (cap_height * 0.24).clamp(4.5 * safe_scale, 16.0 * safe_scale);
    let capsule_height = cap_height + outer_inset * 2.0;
    let capsule_radius = cap_radius + outer_inset;
    let padding_x = outer_inset.max(scaled_font_size * 0.55);
    let win_width = scaled_font_size * 1.95;
    let plus_width = plus_font_size * 0.78;
    let row_step = capsule_height + 8.0 * safe_scale;
    let border_width = safe_scale.max(1.0);

    KeycastCapsuleMetrics {
        scaled_font_size,
        keycap_font_size,
        plus_font_size,
        char_width,
        cap_height,
        cap_radius,
        capsule_height,
        capsule_radius,
        padding_x,
        win_width,
        plus_width,
        row_step,
        border_width,
    }
}

/// 纯几何计算 3x3 九宫格悬浮窗外框坐标与尺寸（支持负坐标多屏、DPI 缩放、微调偏移与工作区边界夹紧）。
#[allow(clippy::too_many_arguments)]
pub fn compute_overlay_placement(
    bounds: KeycastRect,
    dpi_scale: f32,
    base_font_size: i32,
    position_str: &str,
    offset_x: i32,
    offset_y: i32,
    has_custom_position: bool,
    custom_x: i32,
    custom_y: i32,
    docked: bool,
) -> KeycastPlacementRect {
    let bounds_w = bounds.width();
    let bounds_h = bounds.height();
    if bounds_w <= 0 || bounds_h <= 0 {
        return KeycastPlacementRect {
            width: 1,
            height: 1,
            ..Default::default()
        };
    }

    let safe_scale = if dpi_scale > 0.1 { dpi_scale } else { 1.0 };
    let metrics = compute_capsule_metrics(base_font_size, safe_scale);
    let target_w = bounds_w as f32;
    let target_h = bounds_h as f32;

    let (raw_w, raw_h) = if docked {
        (
            (target_w - 16.0 * safe_scale).max(88.0) as i32,
            (metrics.capsule_height + 12.0 * safe_scale)
                .max((target_h * 0.48).min(metrics.row_step * 2.5 + 20.0 * safe_scale))
                as i32,
        )
    } else {
        (
            (target_w * 0.70).min((1200.0 * safe_scale).max(target_w * 0.50 + 64.0 * safe_scale))
                as i32,
            (target_h * 0.85).min(metrics.row_step * 3.6 + 32.0 * safe_scale) as i32,
        )
    };
    let width = raw_w.clamp(1, bounds_w);
    let height = raw_h.clamp(1, bounds_h);

    let margin_x = (((if docked {
        DOCKED_MARGIN_X_DIP
    } else {
        BASE_MARGIN_X_DIP
    }) * safe_scale)
        .round() as i32)
        .max(1);
    let margin_y = (((if docked {
        DOCKED_MARGIN_Y_DIP
    } else {
        BASE_MARGIN_Y_DIP
    }) * safe_scale)
        .round() as i32)
        .max(1);

    let anchor = KeycastAnchor::parse_or_default(position_str);
    let max_x = bounds.left.max(bounds.right - width);
    let max_y = bounds.top.max(bounds.bottom - height);

    let (x, y) = if !docked && has_custom_position {
        (
            custom_x.clamp(bounds.left, max_x),
            custom_y.clamp(bounds.top, max_y),
        )
    } else {
        let mut cx = match anchor.horizontal_align() {
            KeycastHorizontalAlign::Left => bounds.left + margin_x,
            KeycastHorizontalAlign::Center => bounds.left + (bounds_w - width) / 2,
            KeycastHorizontalAlign::Right => bounds.right - width - margin_x,
        };
        let mut cy = match anchor.vertical_align() {
            KeycastVerticalAlign::Top => bounds.top + margin_y,
            KeycastVerticalAlign::Middle => bounds.top + (bounds_h - height) / 2,
            KeycastVerticalAlign::Bottom => bounds.bottom - height - margin_y,
        };
        if !docked {
            let clamped_off_x = offset_x.clamp(MIN_OFFSET_PX, MAX_OFFSET_PX);
            let clamped_off_y = offset_y.clamp(MIN_OFFSET_PX, MAX_OFFSET_PX);
            cx += ((clamped_off_x as f32) * safe_scale).round() as i32;
            cy += ((clamped_off_y as f32) * safe_scale).round() as i32;
        }
        (cx.clamp(bounds.left, max_x), cy.clamp(bounds.top, max_y))
    };

    KeycastPlacementRect {
        x,
        y,
        width,
        height,
        anchor,
    }
}

/// 紧致窗口在自由拖拽自定义定位模式下的精确工作区夹紧（严禁用 1200px 宽默认画布预夹紧导致右半屏/底边弹回）。
pub fn clamp_custom_compact_placement(
    bounds: KeycastRect,
    custom_x: i32,
    custom_y: i32,
    compact_w: i32,
    compact_h: i32,
) -> KeycastRect {
    let safe_w = compact_w.max(1);
    let safe_h = compact_h.max(1);
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return KeycastRect::new(custom_x, custom_y, custom_x + safe_w, custom_y + safe_h);
    }
    let max_x = bounds.left.max(bounds.right - safe_w);
    let max_y = bounds.top.max(bounds.bottom - safe_h);
    let x = custom_x.clamp(bounds.left, max_x);
    let y = custom_y.clamp(bounds.top, max_y);
    KeycastRect::new(x, y, x + safe_w, y + safe_h)
}

/// 计算单行按键胶囊在屏幕坐标系内的真实可见矩形。
pub fn compute_single_capsule_screen_rect(
    placement: KeycastPlacementRect,
    capsule_width: f32,
    base_font_size: i32,
    dpi_scale: f32,
    docked: bool,
) -> KeycastRect {
    let safe_scale = if dpi_scale > 0.1 { dpi_scale } else { 1.0 };
    let metrics = compute_capsule_metrics(base_font_size, safe_scale);
    let edge_pad = (if docked { 6.0 } else { 12.0 }) * safe_scale;
    let top_safe_pad = (if docked { 8.0 } else { 14.0 }) * safe_scale;
    let max_avail_w = ((placement.width as f32) - edge_pad * 2.0).max(48.0);
    let clamped_w = capsule_width.clamp(1.0, max_avail_w);

    let local_x = match placement.anchor.horizontal_align() {
        KeycastHorizontalAlign::Left => edge_pad,
        KeycastHorizontalAlign::Center => ((placement.width as f32) - clamped_w) / 2.0,
        KeycastHorizontalAlign::Right => (placement.width as f32) - edge_pad - clamped_w,
    };
    let local_y = match placement.anchor.vertical_align() {
        KeycastVerticalAlign::Top => top_safe_pad,
        KeycastVerticalAlign::Middle => {
            (((placement.height as f32) - metrics.capsule_height) / 2.0).max(4.0 * safe_scale)
        }
        KeycastVerticalAlign::Bottom => ((placement.height as f32)
            - metrics.capsule_height
            - metrics.scaled_font_size * 0.35)
            .max(4.0 * safe_scale),
    };

    let left = placement.x + local_x.round() as i32;
    let top = placement.y + local_y.round() as i32;
    let right = left + clamped_w.round() as i32;
    let bottom = top + metrics.capsule_height.round() as i32;
    KeycastRect::new(left, top, right, bottom)
}

/// 解析当前生效的样式令牌（支持系统高对比度 WCAG AAA 无障碍自动降级，主文本与修饰键文本对比度均 >= 7.0:1）。
pub fn resolve_style_tokens(
    settings: &KeycastSettings,
    accent_color_or_hex: &str,
    system_high_contrast: bool,
    system_prefers_light_hc: bool,
) -> KeycastStyleTokens {
    let use_hc = match settings.high_contrast_policy {
        HighContrastPolicy::ForceAaaDark => Some(true),
        HighContrastPolicy::ForceAaaLight => Some(false),
        HighContrastPolicy::Auto if system_high_contrast => Some(!system_prefers_light_hc),
        HighContrastPolicy::Auto | HighContrastPolicy::Off => None,
    };

    if let Some(hc_dark) = use_hc {
        if hc_dark {
            // WCAG AAA 深色高对比（黑底纯白字 21:1 + 亮黄高光修饰键框 >= 19.5:1）
            return KeycastStyleTokens {
                high_contrast_aaa: true,
                is_dark_surface: true,
                capsule_bg: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
                capsule_border: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
                border_width_px: 2.0,
                text_color: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
                modifier_keycap_bg: RgbaColor::new(1.0, 1.0, 0.0, 1.0),
                modifier_keycap_border: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
                modifier_text_color: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
                func_key_bg: RgbaColor::new(0.08, 0.08, 0.08, 1.0),
                func_key_border: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
                plus_color: RgbaColor::new(1.0, 1.0, 0.0, 1.0),
                repeat_badge_bg: RgbaColor::new(0.0, 1.0, 1.0, 1.0),
                repeat_badge_border: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
                repeat_badge_text: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            };
        }
        // WCAG AAA 浅色高对比（纯白底纯黑字 21:1 + 深藏蓝修饰键框 >= 12.6:1）
        return KeycastStyleTokens {
            high_contrast_aaa: true,
            is_dark_surface: false,
            capsule_bg: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
            capsule_border: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            border_width_px: 2.0,
            text_color: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            modifier_keycap_bg: RgbaColor::new(0.0, 0.0, 0.55, 1.0),
            modifier_keycap_border: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            modifier_text_color: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
            func_key_bg: RgbaColor::new(0.92, 0.92, 0.92, 1.0),
            func_key_border: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            plus_color: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            repeat_badge_bg: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            repeat_badge_border: RgbaColor::new(0.0, 0.0, 0.0, 1.0),
            repeat_badge_text: RgbaColor::new(1.0, 1.0, 1.0, 1.0),
        };
    }

    let bg_alpha = (settings.opacity.clamp(MIN_OPACITY_PERCENT, MAX_OPACITY_PERCENT) as f32) / 100.0;
    let capsule_bg = if settings.background_color.eq_ignore_ascii_case("auto") {
        RgbaColor::new(0.15, 0.15, 0.18, bg_alpha)
    } else {
        parse_hex_color(&settings.background_color, bg_alpha)
            .unwrap_or(RgbaColor::new(0.11, 0.11, 0.13, bg_alpha))
    };

    let luma = 0.299 * capsule_bg.r + 0.587 * capsule_bg.g + 0.114 * capsule_bg.b;
    let is_dark_surface = luma < 0.55;

    let base_keycap = if settings.modifier_keycap_color.eq_ignore_ascii_case("auto") {
        resolve_accent_color(accent_color_or_hex)
    } else {
        parse_hex_color(&settings.modifier_keycap_color, 1.0)
            .unwrap_or_else(|| resolve_accent_color(accent_color_or_hex))
    };
    let keycap_alpha = (settings
        .modifier_keycap_opacity
        .clamp(MIN_MODIFIER_KEYCAP_OPACITY, MAX_MODIFIER_KEYCAP_OPACITY) as f32)
        / 100.0;
    let modifier_keycap_bg = RgbaColor::new(base_keycap.r, base_keycap.g, base_keycap.b, keycap_alpha);

    let text_color = if settings.text_color.eq_ignore_ascii_case("auto") {
        if is_dark_surface {
            RgbaColor::new(1.0, 1.0, 1.0, 0.98)
        } else {
            RgbaColor::new(0.08, 0.09, 0.12, 0.98)
        }
    } else {
        parse_hex_color(&settings.text_color, 0.98).unwrap_or(RgbaColor::new(1.0, 1.0, 1.0, 0.98))
    };

    let modifier_text_color = if settings.modifier_text_color.eq_ignore_ascii_case("auto") {
        let eff = modifier_keycap_bg.composite_over(&capsule_bg);
        if eff.relative_luminance() >= 0.24 {
            RgbaColor::new(0.06, 0.07, 0.10, 0.96)
        } else {
            RgbaColor::new(1.0, 1.0, 1.0, 0.98)
        }
    } else {
        parse_hex_color(&settings.modifier_text_color, 0.98)
            .unwrap_or(RgbaColor::new(1.0, 1.0, 1.0, 0.98))
    };

    if is_dark_surface {
        KeycastStyleTokens {
            high_contrast_aaa: false,
            is_dark_surface: true,
            capsule_bg,
            capsule_border: RgbaColor::new(1.0, 1.0, 1.0, 0.10),
            border_width_px: 1.0,
            text_color,
            modifier_keycap_bg,
            modifier_keycap_border: RgbaColor::new(1.0, 1.0, 1.0, 0.18),
            modifier_text_color,
            func_key_bg: RgbaColor::new(1.0, 1.0, 1.0, 0.14),
            func_key_border: RgbaColor::new(1.0, 1.0, 1.0, 0.20),
            plus_color: RgbaColor::new(1.0, 1.0, 1.0, 0.40),
            repeat_badge_bg: RgbaColor::new(1.0, 1.0, 1.0, 0.12),
            repeat_badge_border: RgbaColor::new(1.0, 1.0, 1.0, 0.20),
            repeat_badge_text: RgbaColor::new(
                (base_keycap.r * 0.45 + 0.55).min(1.0),
                (base_keycap.g * 0.45 + 0.55).min(1.0),
                (base_keycap.b * 0.45 + 0.55).min(1.0),
                1.0,
            ),
        }
    } else {
        KeycastStyleTokens {
            high_contrast_aaa: false,
            is_dark_surface: false,
            capsule_bg,
            capsule_border: RgbaColor::new(0.0, 0.0, 0.0, 0.10),
            border_width_px: 1.0,
            text_color,
            modifier_keycap_bg,
            modifier_keycap_border: RgbaColor::new(base_keycap.r, base_keycap.g, base_keycap.b, 0.35),
            modifier_text_color,
            func_key_bg: RgbaColor::new(0.0, 0.0, 0.0, 0.08),
            func_key_border: RgbaColor::new(0.0, 0.0, 0.0, 0.14),
            plus_color: RgbaColor::new(0.08, 0.09, 0.12, 0.45),
            repeat_badge_bg: RgbaColor::new(0.0, 0.0, 0.0, 0.08),
            repeat_badge_border: RgbaColor::new(0.0, 0.0, 0.0, 0.14),
            repeat_badge_text: RgbaColor::new(
                base_keycap.r * 0.65,
                base_keycap.g * 0.65,
                base_keycap.b * 0.65,
                1.0,
            ),
        }
    }
}

#[cfg(test)]
mod custom_compact_tests {
    use super::*;

    #[test]
    fn custom_compact_placement_preserves_right_half_and_bottom_edge_coords() {
        let bounds = KeycastRect::new(0, 0, 1920, 1040);
        // 拖拽至右半屏与底边：实际紧致窗宽 240、高 84，不应被 1200px 默认画布拉回 x=720
        let r = clamp_custom_compact_placement(bounds, 1620, 940, 240, 84);
        assert_eq!(r.left, 1620);
        assert_eq!(r.top, 940);
        assert_eq!(r.right, 1860);
        assert_eq!(r.bottom, 1024);

        // 超出右边界/下边界时按紧致尺寸贴边夹紧，而非拉回中左区
        let r_edge = clamp_custom_compact_placement(bounds, 1850, 1010, 240, 84);
        assert_eq!(r_edge.left, 1920 - 240);
        assert_eq!(r_edge.top, 1040 - 84);
    }
}
