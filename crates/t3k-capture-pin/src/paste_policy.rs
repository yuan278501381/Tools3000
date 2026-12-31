//! F3 剪贴板/历史贴图纯策略中枢 (`paste_policy.rs`, 零 Win32 / 零 GPU 依赖 SSOT)。
//!
//! 1:1 对齐并增强 `v1.7.25:PinPasteCoordinator` 核心算法契约：
//! 1. **CSS & HEX 全语法色值解析**：支持 `#RGB` / `#RRGGBB` / `#RRGGBBAA` / `rgb()` / `rgba()` / `hsl()` / `hsla()`
//!    （兼容传统逗号分隔与 CSS Color 4 空格+`/` 语法、百分比通道、`deg` 角度与浮点/百分比 Alpha）；
//! 2. **微晶字签排版启发式与多脚本识别**：首尾空白裁剪、26 行 / 1500 字符安全截断、密码/短码/代码自动斜杠零等宽判定、
//!    中英混排内联高混淆 token 检测（`0/O`、`1/l/I`）及 CJK/拉丁/日/韩/俄/泰/阿脚本分派；
//! 3. **内容 64-bit 指纹**：文本/色卡/GIF 走稳定 FNV-1a 文本指纹，位图走 RGB-only 16x16 网格 FNV-1a 指纹；
//! 4. **连续 F3 历史回溯与桌面防重复套娃状态机**：3000ms 会话窗口、剪贴板序列号/历史变更自动归零、
//!    新鲜剪贴板复制最高优先契约、O(1) 活跃桌面指纹去重与 Shift 强制副本裁决。

use std::collections::HashSet;

use t3k_graphics::ImageBuf;

/// 连续 F3 贴图回溯默认会话窗口（毫秒）。
pub const PIN_PASTE_DEFAULT_SESSION_TIMEOUT_MS: u64 = 3000;
/// 连续 F3 会话窗口最小下限（毫秒）。
pub const PIN_PASTE_MIN_SESSION_TIMEOUT_MS: u64 = 500;
/// 微晶字签最大展示行数。
pub const PIN_TEXT_CARD_MAX_DISPLAY_LINES: usize = 26;
/// 微晶字签最大展示字符数（Unicode scalar 计数）。
pub const PIN_TEXT_CARD_MAX_DISPLAY_CHARS: usize = 1500;

/// 支持的文件管理器 `CF_HDROP` 静态/动态图片扩展名白名单。
pub const SUPPORTED_PIN_DROP_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff", "ico",
];

/// 判断路径是否具备受支持的图片扩展名（大小写不敏感）。
pub fn is_supported_pin_drop_image_extension(path: &str) -> bool {
    let trimmed = path.trim();
    let Some(dot) = trimmed.rfind('.') else {
        return false;
    };
    let ext = &trimmed[dot + 1..];
    SUPPORTED_PIN_DROP_IMAGE_EXTENSIONS
        .iter()
        .any(|cand| ext.eq_ignore_ascii_case(cand))
}

// ── 1. CSS & HEX 全语法色值解析器 ─────────────────────────────────────────────

/// 解析后的标准色值结构（供专业色卡签高清渲染与零损原文复制）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPinColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
    pub has_explicit_alpha: bool,
    /// 标准大写 HEX 标签（`#RRGGBB` 或 `#RRGGBBAA`），也是色卡签的 `pinned_source_text`。
    pub canonical_hex: String,
    /// 标题行展示文案（不透明 `#RRGGBB`，半透明 `#RRGGBB (alpha%)`）。
    pub heading_label: String,
    /// `RGB r, g, b` 副标。
    pub rgb_label: String,
    /// `HSL h°, s%, l%` 副标。
    pub hsl_label: String,
}

impl ParsedPinColor {
    fn from_rgba(r: u8, g: u8, b: u8, a: u8, has_explicit_alpha: bool) -> Self {
        let (h, s, l) = rgb_to_hsl_int(r, g, b);
        let canonical_hex = if has_explicit_alpha {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}")
        };
        let heading_label = if has_explicit_alpha {
            let alpha_pct = ((a as f32 / 255.0) * 100.0).round() as u32;
            format!("#{r:02X}{g:02X}{b:02X} ({alpha_pct}%)")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}")
        };
        Self {
            r,
            g,
            b,
            a,
            has_explicit_alpha,
            canonical_hex,
            heading_label,
            rgb_label: format!("RGB {r}, {g}, {b}"),
            hsl_label: format!("HSL {h}\u{00B0}, {s}%, {l}%"),
        }
    }
}

/// 将 RGB `(0..=255)` 转为整数 HSL `(0..360, 0..=100, 0..=100)`。
pub fn rgb_to_hsl_int(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;
    let max_v = rf.max(gf).max(bf);
    let min_v = rf.min(gf).min(bf);
    let d = max_v - min_v;
    let l = (max_v + min_v) * 0.5;
    let s = if d <= 1e-9 {
        0.0
    } else {
        d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-9)
    };
    let mut h = if d <= 1e-9 {
        0.0
    } else if (max_v - rf).abs() <= 1e-9 {
        60.0 * (((gf - bf) / d) % 6.0)
    } else if (max_v - gf).abs() <= 1e-9 {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    let hi = (h.round() as i32).rem_euclid(360);
    let si = (s * 100.0).round().clamp(0.0, 100.0) as i32;
    let li = (l * 100.0).round().clamp(0.0, 100.0) as i32;
    (hi, si, li)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_strict_f64(tok: &str) -> Option<f64> {
    let s = tok.trim();
    if s.is_empty() {
        return None;
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

fn split_css_color_args(body: &str) -> Option<(&str, &str, &str, Option<&str>)> {
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    if body.contains(',') {
        let parts: Vec<&str> = body.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            return Some((parts[0], parts[1], parts[2], None));
        }
        if parts.len() == 4 {
            return Some((parts[0], parts[1], parts[2], Some(parts[3])));
        }
        return None;
    }
    // CSS Color 4 空格语法：`r g b` 或 `r g b / alpha`
    let (head, alpha_part) = match body.split_once('/') {
        Some((h, a)) => {
            if a.contains('/') {
                return None;
            }
            (h.trim(), Some(a.trim()))
        }
        None => (body, None),
    };
    let parts: Vec<&str> = head.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    if let Some(a) = alpha_part
        && a.is_empty()
    {
        return None;
    }
    Some((parts[0], parts[1], parts[2], alpha_part))
}

fn parse_alpha_component(tok: &str) -> Option<u8> {
    let s = tok.trim();
    if let Some(pct_s) = s.strip_suffix('%') {
        let pct = parse_strict_f64(pct_s)?;
        if !(0.0..=100.0).contains(&pct) {
            return None;
        }
        return Some((pct * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8);
    }
    let v = parse_strict_f64(s)?;
    if !(0.0..=1.0).contains(&v) {
        return None;
    }
    Some((v * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// 解析 `#RGB` / `#RRGGBB` / `#RRGGBBAA` / `rgb()` / `rgba()` / `hsl()` / `hsla()` 色值字符串。
pub fn parse_pin_color_string(input: &str) -> Option<ParsedPinColor> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }

    // 1. #RGB / #RRGGBB / #RRGGBBAA
    if let Some(hex) = trimmed.strip_prefix('#') {
        let bytes = hex.as_bytes();
        match bytes.len() {
            3 => {
                let r = hex_nibble(bytes[0])? * 17;
                let g = hex_nibble(bytes[1])? * 17;
                let b = hex_nibble(bytes[2])? * 17;
                return Some(ParsedPinColor::from_rgba(r, g, b, 255, false));
            }
            6 => {
                let r = hex_nibble(bytes[0])? * 16 + hex_nibble(bytes[1])?;
                let g = hex_nibble(bytes[2])? * 16 + hex_nibble(bytes[3])?;
                let b = hex_nibble(bytes[4])? * 16 + hex_nibble(bytes[5])?;
                return Some(ParsedPinColor::from_rgba(r, g, b, 255, false));
            }
            8 => {
                let r = hex_nibble(bytes[0])? * 16 + hex_nibble(bytes[1])?;
                let g = hex_nibble(bytes[2])? * 16 + hex_nibble(bytes[3])?;
                let b = hex_nibble(bytes[4])? * 16 + hex_nibble(bytes[5])?;
                let a = hex_nibble(bytes[6])? * 16 + hex_nibble(bytes[7])?;
                return Some(ParsedPinColor::from_rgba(r, g, b, a, true));
            }
            _ => return None,
        }
    }

    // 2. 函数式语法：rgb(...) / rgba(...) / hsl(...) / hsla(...)
    let open = trimmed.find('(')?;
    if !trimmed.ends_with(')') {
        return None;
    }
    let fn_raw = &trimmed[..open];
    if fn_raw.chars().any(char::is_whitespace) {
        return None;
    }
    let fn_name = fn_raw.to_ascii_lowercase();
    let body = &trimmed[open + 1..trimmed.len() - 1];
    let (a0, a1, a2, a3_opt) = split_css_color_args(body)?;

    let (alpha_u8, has_explicit_alpha) = match a3_opt {
        Some(a3) => {
            let a = parse_alpha_component(a3)?;
            (a, a < 255)
        }
        None => (255u8, false),
    };

    if fn_name == "rgb" || fn_name == "rgba" {
        let parse_ch = |tok: &str| -> Option<u8> {
            let s = tok.trim();
            if let Some(pct_s) = s.strip_suffix('%') {
                let pct = parse_strict_f64(pct_s)?;
                if !(0.0..=100.0).contains(&pct) {
                    return None;
                }
                return Some((pct * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8);
            }
            let val = parse_strict_f64(s)?;
            if !(0.0..=255.0).contains(&val) {
                return None;
            }
            Some(val.round().clamp(0.0, 255.0) as u8)
        };
        let r = parse_ch(a0)?;
        let g = parse_ch(a1)?;
        let b = parse_ch(a2)?;
        return Some(ParsedPinColor::from_rgba(
            r,
            g,
            b,
            alpha_u8,
            has_explicit_alpha,
        ));
    }

    if fn_name == "hsl" || fn_name == "hsla" {
        let h_raw = a0.trim();
        let h_num = if h_raw.len() >= 3 && h_raw[h_raw.len() - 3..].eq_ignore_ascii_case("deg") {
            &h_raw[..h_raw.len() - 3]
        } else {
            h_raw
        };
        let h_deg = parse_strict_f64(h_num)?;
        let parse_pct = |tok: &str| -> Option<f64> {
            let pct_s = tok.trim().strip_suffix('%')?;
            let v = parse_strict_f64(pct_s)?;
            (0.0..=100.0).contains(&v).then_some(v)
        };
        let s_pct = parse_pct(a1)?;
        let l_pct = parse_pct(a2)?;

        let mut h = h_deg % 360.0;
        if h < 0.0 {
            h += 360.0;
        }
        let s = s_pct / 100.0;
        let l = l_pct / 100.0;
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = l - c * 0.5;
        let (r1, g1, b1) = if h < 60.0 {
            (c, x, 0.0)
        } else if h < 120.0 {
            (x, c, 0.0)
        } else if h < 180.0 {
            (0.0, c, x)
        } else if h < 240.0 {
            (0.0, x, c)
        } else if h < 300.0 {
            (x, 0.0, c)
        } else {
            (c, 0.0, x)
        };
        let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        return Some(ParsedPinColor::from_rgba(
            r,
            g,
            b,
            alpha_u8,
            has_explicit_alpha,
        ));
    }

    None
}

// ── 2. 微晶字签文本规范化、斜杠零短码与多脚本分派 ───────────────────────────

/// 裁剪系统剪贴板文本：去掉首部纯空行与尾部所有空白，但保留首行缩进（保护代码段结构）。
pub fn trim_clipboard_source_text(raw: &str) -> String {
    let stripped_head = raw.trim_start_matches(['\r', '\n']);
    let stripped_tail = stripped_head.trim_end_matches([' ', '\t', '\r', '\n']);
    if stripped_tail.trim().is_empty() {
        return String::new();
    }
    stripped_tail.to_string()
}

/// 归一化用于微晶字签渲染的展示文本：统一换行符、Tab 展为 4 空格、超 26 行或 1500 字符安全截断并补 ` ...`。
pub fn normalize_pin_card_display_text(trimmed: &str) -> (String, bool) {
    let mut out = String::with_capacity(trimmed.len().min(2048) + 32);
    let mut line_count = 1usize;
    let mut char_count = 0usize;
    let mut truncated = false;
    let mut chars = trimmed.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            if line_count >= PIN_TEXT_CARD_MAX_DISPLAY_LINES {
                truncated = true;
                break;
            }
            out.push('\n');
            line_count += 1;
            char_count += 1;
        } else if ch == '\n' {
            if line_count >= PIN_TEXT_CARD_MAX_DISPLAY_LINES {
                truncated = true;
                break;
            }
            out.push('\n');
            line_count += 1;
            char_count += 1;
        } else if ch == '\t' {
            out.push_str("    ");
            char_count += 4;
        } else {
            out.push(ch);
            char_count += 1;
        }

        if char_count >= PIN_TEXT_CARD_MAX_DISPLAY_CHARS {
            truncated = chars.peek().is_some();
            break;
        }
    }

    if truncated {
        out.push_str(" ...");
    }
    (out, truncated)
}

/// 判断整张字签是否优先采用现代等宽字体（单行凭证/密码/API Key/IP/命令参数与多行代码段，精准区分 `0/O` 与 `1/l/I`）。
pub fn should_use_monospace_for_pin_note(text: &str) -> bool {
    let mut has_digit_or_sym = false;
    let mut space_count = 0usize;
    let mut is_multiline = false;

    for ch in text.chars() {
        if (ch as u32) >= 0x2E80 {
            return false;
        }
        match ch {
            '\n' => is_multiline = true,
            ' ' => space_count += 1,
            '0'..='9'
            | '@'
            | '#'
            | '$'
            | '%'
            | '&'
            | '*'
            | '_'
            | '='
            | '+'
            | '/'
            | '\\'
            | ':'
            | ';'
            | '{'
            | '}'
            | '['
            | ']'
            | '<'
            | '>'
            | '!'
            | '~'
            | '`'
            | '|' => has_digit_or_sym = true,
            _ => {}
        }
    }

    if !is_multiline {
        return space_count <= 1 || has_digit_or_sym;
    }

    has_digit_or_sym
        || text.contains("  ")
        || text.contains("def ")
        || text.contains("const ")
        || text.contains("function")
        || text.contains("import ")
        || text.contains("class ")
        || text.contains("return ")
}

/// 判定单个无空白 ASCII 片段是否为高混淆短码/密码/凭证/编号（如 `myl2O1-17-$`、`v2.0.1`、`127.0.0.1`、`A0O1`）。
pub fn is_high_legibility_mono_token(tok: &str) -> bool {
    if tok.len() < 2 {
        return false;
    }
    let mut has_digit = false;
    let mut has_alpha = false;
    let mut has_code_sym = false;
    for b in tok.bytes() {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b.is_ascii_alphabetic() {
            has_alpha = true;
        } else if matches!(
            b,
            b'-' | b'_'
                | b'$'
                | b'@'
                | b'#'
                | b'%'
                | b'&'
                | b'*'
                | b'='
                | b'+'
                | b'/'
                | b'\\'
                | b':'
                | b'!'
                | b'~'
                | b'.'
        ) {
            has_code_sym = true;
        }
    }
    if has_digit && (has_alpha || has_code_sym || tok.len() >= 4) {
        return true;
    }
    has_alpha && has_code_sym && tok.len() >= 4
}

/// 主导文字脚本分类（驱动 DirectWrite 多脚本字体与 Locale 分派）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinTextPrimaryScript {
    Latin,
    Cjk,
    Japanese,
    Korean,
    Cyrillic,
    Thai,
    Arabic,
}

#[inline]
pub fn is_thai_char(ch: char) -> bool {
    let u = ch as u32;
    (0x0E00..=0x0E7F).contains(&u)
}

#[inline]
pub fn is_arabic_char(ch: char) -> bool {
    let u = ch as u32;
    (0x0600..=0x06FF).contains(&u)
        || (0x0750..=0x077F).contains(&u)
        || (0x08A0..=0x08FF).contains(&u)
        || (0xFB50..=0xFDFF).contains(&u)
        || (0xFE70..=0xFEFF).contains(&u)
}

#[inline]
pub fn is_hangul_char(ch: char) -> bool {
    let u = ch as u32;
    (0xAC00..=0xD7AF).contains(&u)
        || (0x1100..=0x11FF).contains(&u)
        || (0x3130..=0x318F).contains(&u)
}

#[inline]
pub fn is_japanese_kana_char(ch: char) -> bool {
    let u = ch as u32;
    (0x3040..=0x30FF).contains(&u) || (0x31F0..=0x31FF).contains(&u)
}

#[inline]
pub fn is_cjk_ideograph_char(ch: char) -> bool {
    let u = ch as u32;
    (0x4E00..=0x9FFF).contains(&u)
        || (0x3400..=0x4DBF).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0xFF00..=0xFFEF).contains(&u)
}

#[inline]
pub fn is_cyrillic_char(ch: char) -> bool {
    let u = ch as u32;
    (0x0400..=0x052F).contains(&u)
}

/// 识别一段文本的主导脚本与是否包含需要特殊行高/RTL 保护的复杂脚本。
pub fn detect_pin_text_primary_script(text: &str) -> (PinTextPrimaryScript, bool) {
    let mut thai = 0usize;
    let mut arabic = 0usize;
    let mut hangul = 0usize;
    let mut kana = 0usize;
    let mut cjk = 0usize;
    let mut cyr = 0usize;
    for ch in text.chars() {
        if is_thai_char(ch) {
            thai += 1;
        } else if is_arabic_char(ch) {
            arabic += 1;
        } else if is_hangul_char(ch) {
            hangul += 1;
        } else if is_japanese_kana_char(ch) {
            kana += 1;
        } else if is_cjk_ideograph_char(ch) {
            cjk += 1;
        } else if is_cyrillic_char(ch) {
            cyr += 1;
        }
    }
    let has_complex = thai > 0 || arabic > 0;
    let script = if arabic > 0
        && arabic >= thai
        && arabic >= hangul
        && arabic >= cjk
        && arabic >= kana
    {
        PinTextPrimaryScript::Arabic
    } else if thai > 0 && thai >= hangul && thai >= cjk && thai >= kana {
        PinTextPrimaryScript::Thai
    } else if hangul > 0 && hangul >= cjk && hangul >= kana {
        PinTextPrimaryScript::Korean
    } else if kana > 0 {
        PinTextPrimaryScript::Japanese
    } else if cjk > 0 {
        PinTextPrimaryScript::Cjk
    } else if cyr > 0 {
        PinTextPrimaryScript::Cyrillic
    } else {
        PinTextPrimaryScript::Latin
    };
    (script, has_complex)
}

// ── 3. 64-bit 轻量内容指纹（文本/色卡/GIF/位图统一防重）───────────────────────

const FNV_OFFSET_64: u64 = 14_695_981_039_346_656_037;
const FNV_PRIME_64: u64 = 1_099_511_628_211;

#[inline]
fn fnv_mix_u64(h: &mut u64, mut v: u64) {
    for _ in 0..8 {
        *h ^= v & 0xFF;
        *h = h.wrapping_mul(FNV_PRIME_64);
        v >>= 8;
    }
}

/// 计算文本 / 色卡 / GIF 路径的 64-bit 稳定内容指纹（与 `v1.7.25` `"TXT1"` 算法同构）。
pub fn compute_pin_text_fingerprint(source_text: &str) -> u64 {
    if source_text.is_empty() {
        return 0;
    }
    let utf16: Vec<u16> = source_text.encode_utf16().collect();
    let mut h = FNV_OFFSET_64;
    fnv_mix_u64(&mut h, 0x5458_5431); // "TXT1"
    fnv_mix_u64(&mut h, utf16.len() as u64);
    for unit in utf16 {
        h ^= (unit & 0xFF) as u64;
        h = h.wrapping_mul(FNV_PRIME_64);
        h ^= ((unit >> 8) & 0xFF) as u64;
        h = h.wrapping_mul(FNV_PRIME_64);
    }
    h
}

/// 计算贴图图像的 64-bit RGB-only 16x16 网格指纹（与 `CaptureHistory::compute_image_fingerprint` 保持算法一致）。
pub fn compute_pin_image_fingerprint(img: &ImageBuf) -> u64 {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return 0;
    }
    let mut hash = FNV_OFFSET_64;
    let mix = |hash: &mut u64, byte: u8| {
        *hash ^= byte as u64;
        *hash = hash.wrapping_mul(FNV_PRIME_64);
    };
    for b in w.to_le_bytes() {
        mix(&mut hash, b);
    }
    for b in h.to_le_bytes() {
        mix(&mut hash, b);
    }
    let stride = img.stride();
    let bytes = img.as_bytes();
    let gx = w.min(16);
    let gy = h.min(16);
    for iy in 0..gy {
        let py = ((iy as u64) * (h as u64) / (gy as u64)).min((h - 1) as u64) as usize;
        let row = py * stride;
        for ix in 0..gx {
            let px = ((ix as u64) * (w as u64) / (gx as u64)).min((w - 1) as u64) as usize;
            let off = row + px * 4;
            if off + 3 <= bytes.len() {
                // RGB-only (BGRA 布局下 b=0, g=1, r=2)
                mix(&mut hash, bytes[off + 2]);
                mix(&mut hash, bytes[off + 1]);
                mix(&mut hash, bytes[off]);
            }
        }
    }
    hash
}

/// 统一求解任意贴图（文本卡 / 色卡 / GIF / 静态图）的内容指纹。
pub fn compute_pin_content_fingerprint(
    img: &ImageBuf,
    source_text: &str,
    gif_path: Option<&str>,
) -> u64 {
    if let Some(gp) = gif_path.map(str::trim).filter(|s| !s.is_empty()) {
        return compute_pin_text_fingerprint(&format!("GIF:{gp}"));
    }
    if !source_text.is_empty() {
        return compute_pin_text_fingerprint(source_text);
    }
    compute_pin_image_fingerprint(img)
}

// ── 4. 连续 F3 历史贴图会话与桌面防重复套娃状态机 ────────────────────────────

/// 轻量候选槽位描述符（零原图解码，供 O(1) 去重决策）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinPasteSlotMeta {
    pub is_from_clipboard: bool,
    pub content_fingerprint: u64,
}

/// 单步 F3 会话裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinPasteStepDecision {
    pub target_index: usize,
    pub total_count: usize,
    pub reverse_index: usize,
    pub is_looped: bool,
    pub already_visible_on_desktop: bool,
    pub matched_existing_fingerprint: u64,
}

/// 连续 F3 历史回溯与桌面防重复套娃纯状态机（3000ms 会话窗口 + 序列号/历史变更自动归零）。
#[derive(Debug, Clone)]
pub struct PinPasteSessionState {
    reverse_index: usize,
    last_trigger_ms: u64,
    last_clipboard_seq: u32,
    last_history_count: usize,
    last_history_head_id: u64,
    session_timeout_ms: u64,
}

impl Default for PinPasteSessionState {
    fn default() -> Self {
        Self {
            reverse_index: 0,
            last_trigger_ms: 0,
            last_clipboard_seq: 0,
            last_history_count: 0,
            last_history_head_id: 0,
            session_timeout_ms: PIN_PASTE_DEFAULT_SESSION_TIMEOUT_MS,
        }
    }
}

impl PinPasteSessionState {
    pub fn reset(&mut self) {
        self.reverse_index = 0;
        self.last_trigger_ms = 0;
        self.last_clipboard_seq = 0;
        self.last_history_count = 0;
        self.last_history_head_id = 0;
    }

    pub fn set_session_timeout_ms(&mut self, timeout_ms: u64) {
        self.session_timeout_ms = timeout_ms.max(PIN_PASTE_MIN_SESSION_TIMEOUT_MS);
    }

    pub fn current_reverse_index(&self) -> usize {
        self.reverse_index
    }

    /// 执行一步 F3 贴图候选选择（O(N) 零解码、严格守护剪贴板新鲜复制最高优先契约与防套娃规则）。
    #[allow(clippy::too_many_arguments)]
    pub fn step_next(
        &mut self,
        now_ms: u64,
        current_clipboard_seq: u32,
        history_count: usize,
        history_head_id: u64,
        slots: &[PinPasteSlotMeta],
        active_desktop_fingerprints: Option<&HashSet<u64>>,
        force_duplicate: bool,
    ) -> Option<PinPasteStepDecision> {
        if slots.is_empty() {
            self.reverse_index = 0;
            return None;
        }

        let session_valid = self.last_trigger_ms != 0
            && now_ms >= self.last_trigger_ms
            && (now_ms - self.last_trigger_ms) <= self.session_timeout_ms
            && current_clipboard_seq == self.last_clipboard_seq
            && history_count == self.last_history_count
            && history_head_id == self.last_history_head_id;

        if session_valid {
            self.reverse_index += 1;
        } else {
            self.reverse_index = 0;
        }

        let total_count = slots.len();
        let mut target_index = self.reverse_index % total_count;
        let mut already_visible_on_desktop = false;

        // 剪贴板新鲜复制最高优先契约：刚复制了新文本/新图片后首次按 F3 必贴新内容
        let fresh_clipboard_copy = target_index == 0
            && slots[0].is_from_clipboard
            && current_clipboard_seq != self.last_clipboard_seq;

        if !force_duplicate
            && !fresh_clipboard_copy
            && let Some(active_fps) = active_desktop_fingerprints
            && !active_fps.is_empty()
        {
            let is_visible = |idx: usize| -> bool {
                let fp = slots[idx].content_fingerprint;
                fp != 0 && active_fps.contains(&fp)
            };
            let mut chosen = None;
            for offset in 0..total_count {
                let probe = (target_index + offset) % total_count;
                if !is_visible(probe) {
                    chosen = Some(probe);
                    break;
                }
            }
            if let Some(c) = chosen {
                target_index = c;
                self.reverse_index = c;
            } else {
                already_visible_on_desktop = true;
                target_index = 0;
                self.reverse_index = 0;
            }
        }

        let is_looped = self.reverse_index > 0 && target_index == 0;
        let matched_existing_fingerprint = slots[target_index].content_fingerprint;

        self.last_trigger_ms = now_ms;
        self.last_clipboard_seq = current_clipboard_seq;
        self.last_history_count = history_count;
        self.last_history_head_id = history_head_id;

        Some(PinPasteStepDecision {
            target_index,
            total_count,
            reverse_index: self.reverse_index,
            is_looped,
            already_visible_on_desktop,
            matched_existing_fingerprint,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pin_color_supports_hex_rgb_rgba_hsl_hsla_and_css4_space_syntax() {
        let c1 = parse_pin_color_string("#09f").expect("#RGB");
        assert_eq!((c1.r, c1.g, c1.b, c1.a), (0, 153, 255, 255));
        assert_eq!(c1.canonical_hex, "#0099FF");
        assert!(!c1.has_explicit_alpha);

        let c2 = parse_pin_color_string("  #2563eb80 \r\n").expect("#RRGGBBAA");
        assert_eq!((c2.r, c2.g, c2.b, c2.a), (0x25, 0x63, 0xEB, 0x80));
        assert!(c2.has_explicit_alpha);
        assert_eq!(c2.canonical_hex, "#2563EB80");
        assert_eq!(c2.heading_label, "#2563EB (50%)");

        let c3 = parse_pin_color_string("rgba(37, 99, 235, 0.5)").expect("rgba");
        assert_eq!((c3.r, c3.g, c3.b), (37, 99, 235));
        assert!(c3.has_explicit_alpha);
        assert_eq!(c3.a, 128);

        let c4 = parse_pin_color_string("rgb(100% 0% 50% / 80%)").expect("css4 rgb");
        assert_eq!((c4.r, c4.g, c4.b, c4.a), (255, 0, 128, 204));
        assert!(c4.has_explicit_alpha);

        let c5 = parse_pin_color_string("hsl(240deg, 100%, 50%)").expect("hsl");
        assert_eq!((c5.r, c5.g, c5.b), (0, 0, 255));
        assert_eq!(c5.canonical_hex, "#0000FF");

        assert!(parse_pin_color_string("hello world").is_none());
        assert!(parse_pin_color_string("#12345").is_none());
        assert!(parse_pin_color_string("rgb(300, 0, 0)").is_none());
    }

    #[test]
    fn text_card_heuristics_distinguish_passwords_code_and_prose() {
        assert_eq!(trim_clipboard_source_text("\r\n\n  let x = 1;  \n\r\n"), "  let x = 1;");
        assert!(trim_clipboard_source_text("   \r\n\t  ").is_empty());

        assert!(should_use_monospace_for_pin_note("Hycan@!0798"));
        assert!(should_use_monospace_for_pin_note("127.0.0.1:8080"));
        assert!(!should_use_monospace_for_pin_note("你好世界 2026"));
        assert!(is_high_legibility_mono_token("myl2O1-17-$"));
        assert!(is_high_legibility_mono_token("A0O1"));
        assert!(!is_high_legibility_mono_token("hello"));

        let many_lines = (1..=35).map(|i| format!("line-{i}")).collect::<Vec<_>>().join("\n");
        let (norm, trunc) = normalize_pin_card_display_text(&many_lines);
        assert!(trunc);
        assert!(norm.ends_with(" ..."));
        assert_eq!(norm.lines().count(), PIN_TEXT_CARD_MAX_DISPLAY_LINES);
    }

    #[test]
    fn pin_paste_session_handles_history_rollback_dedup_fresh_copy_and_shift_override() {
        let mut sess = PinPasteSessionState::default();
        let slots = [
            PinPasteSlotMeta {
                is_from_clipboard: true,
                content_fingerprint: 101,
            },
            PinPasteSlotMeta {
                is_from_clipboard: false,
                content_fingerprint: 202,
            },
            PinPasteSlotMeta {
                is_from_clipboard: false,
                content_fingerprint: 303,
            },
        ];

        // 1. 首次 F3 贴出剪贴板槽 0
        let d0 = sess
            .step_next(1000, 10, 2, 50, &slots, None, false)
            .unwrap();
        assert_eq!(d0.target_index, 0);
        assert!(!d0.already_visible_on_desktop);

        // 2. 1 秒后再按 F3，槽 0 已在桌面 -> 自动跳至历史槽 1
        let mut active = HashSet::from([101u64]);
        let d1 = sess
            .step_next(2000, 10, 2, 50, &slots, Some(&active), false)
            .unwrap();
        assert_eq!(d1.target_index, 1);

        // 3. 全部 3 张都已在桌面时拒绝套娃并返回 already_visible_on_desktop
        active.insert(202);
        active.insert(303);
        let d_dup = sess
            .step_next(2500, 10, 2, 50, &slots, Some(&active), false)
            .unwrap();
        assert!(d_dup.already_visible_on_desktop);
        assert_eq!(d_dup.matched_existing_fingerprint, 101);

        // 4. 按住 Shift (force_duplicate=true) 强行允许复制新副本
        let d_force = sess
            .step_next(2700, 10, 2, 50, &slots, Some(&active), true)
            .unwrap();
        assert!(!d_force.already_visible_on_desktop);

        // 5. 外部新复制内容（clipboard_seq 10 -> 11），哪怕旧指纹恰好也在桌面，新鲜复制契约仍优先贴出槽 0
        let d_fresh = sess
            .step_next(3000, 11, 2, 50, &slots, Some(&active), false)
            .unwrap();
        assert_eq!(d_fresh.target_index, 0);
        assert!(!d_fresh.already_visible_on_desktop);
    }
}
