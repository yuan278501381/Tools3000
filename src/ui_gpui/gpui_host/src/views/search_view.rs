// ─────────────────────────────────────────────────────────────────────────────
// search_view.rs — Tools3000 生产级全局秒搜 (Raycast × Argus × Arke 双栏指挥台)
//
// 核心架构与世界级体验：
//   1. 纯中性静谧壳体 + 嵌入式双栏 paper_surface 纸面 + Argus 同款 24px 极细状态栏；
//   2. 冷唤醒零红框体验：
//      - 窗口显式打开/获焦时顺序发 search.windowShown + search.warmup（严格遵守 DEMAND_START 契约）；
//      - 收到 initializing/starting 时绝不弹刺眼红框，展示脉冲呼吸加载条并 450ms 自动重查（最长 25s），
//        就绪瞬间自动呈现全盘结果；
//   3. 零依赖离线即时计算器与进制/单位换算引擎 + 11 完整分类中性过滤条 + 语法速查 + Live Inspector。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    animated_page_enter, desktop_status_bar, elevated_card, flat_divider, friendly_backend_error,
    paper_surface, pill_shadows, pulsing_status_pill, segmented_item, segmented_track,
    svg_squircle, titlebar_clickable, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL,
};
use crate::window_shell::find_own_window_by_title;

const SEARCH_WINDOW_TITLE: &str = "Tools3000 全局秒搜";
const COLD_START_RETRY_INTERVAL_MS: u64 = 450;
const COLD_START_RETRY_MAX_SECS: u64 = 25;

// ─────────────────────────────────────────────────────────────────────────────
// 离线零依赖递归下降计算器 + 进制/单位换算引擎
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcKind {
    Arithmetic,
    Radix,
    Unit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcBases {
    pub dec: String,
    pub hex: String,
    pub bin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcResult {
    pub expression: String,
    pub display_value: String,
    pub copy_value: String,
    pub equation_text: String,
    pub kind: CalcKind,
    pub explicit_equals: bool,
    pub bases: Option<CalcBases>,
}

#[derive(Debug, Clone, PartialEq)]
enum CalcTok {
    Number(f64, bool), // (value, is_radix_literal)
    Ident(String),
    Op(char), // + - * / ^
    Percent,
    LParen,
    RParen,
    Comma,
    Eof,
}

fn normalize_calc_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{FF0B}' => out.push('+'),
            '\u{FF0D}' | '\u{2212}' | '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{00D7}' | '\u{FF0A}' => out.push('*'),
            '\u{00F7}' | '\u{FF0F}' => out.push('/'),
            '\u{FF08}' => out.push('('),
            '\u{FF09}' => out.push(')'),
            '\u{FF1D}' => out.push('='),
            '\u{FF05}' => out.push('%'),
            '\u{FF0C}' => out.push(','),
            '\u{3000}' => out.push(' '),
            other => out.push(other),
        }
    }
    out.trim().to_string()
}

fn has_search_scope_prefix(expr: &str) -> bool {
    let Some((prefix, _)) = expr.split_once(':') else {
        return false;
    };
    let p = prefix.trim().to_ascii_lowercase();
    matches!(
        p.as_str(),
        "ext"
            | "extension"
            | "path"
            | "parent"
            | "p"
            | "in"
            | "folder"
            | "dir"
            | "file"
            | "doc"
            | "pic"
            | "video"
            | "audio"
            | "archive"
            | "code"
            | "size"
            | "dm"
            | "dc"
            | "content"
            | "b"
            | "bm"
            | "app"
            | "cmd"
            | "set"
            | "settings"
            | "exact"
            | "regex"
            | "case"
            | "pinyin"
            | "nopy"
    )
}

fn looks_like_date_literal(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 8 || bytes.len() > 10 {
        return false;
    }
    let sep = if s.contains('-') {
        '-'
    } else if s.contains('/') {
        '/'
    } else if s.contains('.') {
        '.'
    } else {
        return false;
    };
    let parts: Vec<&str> = s.split(sep).collect();
    parts.len() == 3
        && parts[0].len() == 4
        && (1..=2).contains(&parts[1].len())
        && (1..=2).contains(&parts[2].len())
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_time_literal(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    (parts.len() == 2 || parts.len() == 3)
        && (1..=2).contains(&parts[0].len())
        && parts[1].len() == 2
        && (parts.len() == 2 || parts[2].len() == 2)
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_ip_or_version(s: &str) -> bool {
    let body = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    let parts: Vec<&str> = body.split('.').collect();
    (parts.len() == 3 || parts.len() == 4)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn looks_like_plain_number(s: &str) -> bool {
    let b = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    if b.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for ch in b.chars() {
        if ch == '.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else if ch.is_ascii_digit() {
            digits += 1;
        } else {
            return false;
        }
    }
    digits > 0
}

fn is_known_calc_const(name: &str) -> Option<f64> {
    match name {
        "pi" => Some(std::f64::consts::PI),
        "tau" => Some(std::f64::consts::TAU),
        "e" => Some(std::f64::consts::E),
        _ => None,
    }
}

fn is_known_calc_func(name: &str) -> bool {
    matches!(
        name,
        "sqrt"
            | "cbrt"
            | "abs"
            | "round"
            | "floor"
            | "ceil"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "exp"
            | "ln"
            | "log"
            | "log2"
            | "log10"
            | "pow"
            | "min"
            | "max"
    )
}

fn format_calc_number(raw: f64) -> Option<(String, String)> {
    if !raw.is_finite() {
        return None;
    }
    let mut v = if raw.abs() < 1e-13 { 0.0 } else { raw };
    if v == 0.0 {
        return Some(("0".into(), "0".into()));
    }
    let abs = v.abs();
    if abs >= 1e15 || abs < 1e-7 {
        let s = format!("{v:.6e}");
        let cleaned = if let Some((mant, exp)) = s.split_once('e') {
            let m = mant.trim_end_matches('0').trim_end_matches('.');
            format!("{m}e{exp}")
        } else {
            s
        };
        return Some((cleaned.clone(), cleaned));
    }

    // 12 位有效数字消尾差（如 0.1 + 0.2 => 0.3）
    let sig = format!("{v:.12e}");
    if let Ok(parsed) = sig.parse::<f64>() {
        v = parsed;
    }
    let copy = if (v - v.round()).abs() < 1e-11 && v.abs() < 1e15 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.10}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".into()
        } else {
            trimmed.to_string()
        }
    };

    // 整数 >= 5 位时展示千分位
    let (int_part, frac_part) = match copy.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (copy.as_str(), None),
    };
    let (neg, digits) = match int_part.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, int_part),
    };
    let grouped = if digits.len() >= 5 {
        let mut buf = String::with_capacity(digits.len() + digits.len() / 3);
        let rem = digits.len() % 3;
        for (idx, ch) in digits.chars().enumerate() {
            if idx > 0 && idx % 3 == rem {
                buf.push(',');
            }
            buf.push(ch);
        }
        buf
    } else {
        digits.to_string()
    };
    let mut display = String::new();
    if neg {
        display.push('-');
    }
    display.push_str(&grouped);
    if let Some(f) = frac_part {
        display.push('.');
        display.push_str(f);
    }
    Some((display, copy))
}

fn format_bases_u32(val: f64) -> Option<CalcBases> {
    if !val.is_finite() || val.fract() != 0.0 || val < 0.0 || val > (u32::MAX as f64) {
        return None;
    }
    let n = val as u32;
    Some(CalcBases {
        dec: n.to_string(),
        hex: format!("0x{n:X}"),
        bin: format!("0b{n:b}"),
    })
}

fn tokenize_arith(input: &str) -> Option<(Vec<CalcTok>, bool, bool)> {
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut has_op_or_func = false;
    let mut has_radix = false;

    while i < n {
        let b = bytes[i];
        if b == b' ' || b == b'\t' {
            i += 1;
            continue;
        }
        // 进制字面量: 0xFF, 0b1010, 0o755
        if b == b'0' && i + 1 < n && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        {
            let prefix = bytes[i + 1].to_ascii_lowercase();
            let radix = match prefix {
                b'x' => 16u32,
                b'b' => 2u32,
                _ => 8u32,
            };
            let mut j = i + 2;
            while j < n {
                let c = bytes[j];
                let ok = match radix {
                    16 => c.is_ascii_hexdigit() || c == b'_',
                    2 => c == b'0' || c == b'1' || c == b'_',
                    _ => (b'0'..=b'7').contains(&c) || c == b'_',
                };
                if ok {
                    j += 1;
                } else {
                    break;
                }
            }
            let raw: String = input[i + 2..j].chars().filter(|&c| c != '_').collect();
            if raw.is_empty() {
                return None;
            }
            if j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'.' || bytes[j] == b'_') {
                return None;
            }
            let parsed = u64::from_str_radix(&raw, radix).ok()?;
            if parsed > (1u64 << 53) {
                return None;
            }
            tokens.push(CalcTok::Number(parsed as f64, true));
            has_radix = true;
            i = j;
            continue;
        }

        // 十进制数字（含小数与科学计数法）
        if b.is_ascii_digit() || (b == b'.' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let mut j = i;
            let mut dots = 0usize;
            while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                if bytes[j] == b'.' {
                    dots += 1;
                    if dots > 1 {
                        return None;
                    }
                }
                j += 1;
            }
            if j < n && (bytes[j] == b'e' || bytes[j] == b'E') {
                let mut k = j + 1;
                if k < n && (bytes[k] == b'+' || bytes[k] == b'-') {
                    k += 1;
                }
                let exp_start = k;
                while k < n && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > exp_start {
                    j = k;
                }
            }
            let val: f64 = input[i..j].parse().ok()?;
            if !val.is_finite() {
                return None;
            }
            tokens.push(CalcTok::Number(val, false));
            i = j;
            continue;
        }

        // 白名单常量与科学函数（防文件名误判）
        if b.is_ascii_alphabetic() {
            let mut j = i;
            while j < n && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            let digit_start = j;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let has_trailing_digits = j > digit_start;
            if j < n && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'.' || bytes[j] == b'_') {
                return None;
            }
            let ident = input[i..j].to_ascii_lowercase();
            if has_trailing_digits {
                if !is_known_calc_func(&ident) {
                    return None;
                }
                let mut k = j;
                while k < n && (bytes[k] == b' ' || bytes[k] == b'\t') {
                    k += 1;
                }
                if k >= n || bytes[k] != b'(' {
                    return None;
                }
            } else if is_known_calc_const(&ident).is_none() && !is_known_calc_func(&ident) {
                return None;
            }
            if is_known_calc_func(&ident) {
                has_op_or_func = true;
            }
            tokens.push(CalcTok::Ident(ident));
            i = j;
            continue;
        }

        if b == b'*' && i + 1 < n && bytes[i + 1] == b'*' {
            tokens.push(CalcTok::Op('^'));
            has_op_or_func = true;
            i += 2;
            continue;
        }
        if matches!(b, b'+' | b'-' | b'*' | b'/' | b'^') {
            tokens.push(CalcTok::Op(b as char));
            has_op_or_func = true;
            i += 1;
            continue;
        }
        if b == b'%' {
            tokens.push(CalcTok::Percent);
            has_op_or_func = true;
            i += 1;
            continue;
        }
        if b == b'(' {
            tokens.push(CalcTok::LParen);
            i += 1;
            continue;
        }
        if b == b')' {
            tokens.push(CalcTok::RParen);
            i += 1;
            continue;
        }
        if b == b',' {
            tokens.push(CalcTok::Comma);
            i += 1;
            continue;
        }
        return None;
    }

    tokens.push(CalcTok::Eof);
    Some((tokens, has_op_or_func, has_radix))
}

struct CalcParser {
    tokens: Vec<CalcTok>,
    pos: usize,
}

impl CalcParser {
    fn new(tokens: Vec<CalcTok>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &CalcTok {
        self.tokens.get(self.pos).unwrap_or(&CalcTok::Eof)
    }

    fn peek_next(&self) -> &CalcTok {
        self.tokens.get(self.pos + 1).unwrap_or(&CalcTok::Eof)
    }

    fn consume(&mut self) -> CalcTok {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn parse_all(&mut self) -> Option<f64> {
        let v = self.parse_add_sub()?;
        if *self.peek() != CalcTok::Eof || !v.is_finite() {
            return None;
        }
        Some(v)
    }

    fn parse_add_sub(&mut self) -> Option<f64> {
        let mut left = self.parse_mul_div()?;
        while let CalcTok::Op(op @ ('+' | '-')) = *self.peek() {
            self.consume();
            let r_start = self.pos;
            let right = self.parse_mul_div()?;
            let consumed_pct = self.pos > r_start
                && self.tokens.get(self.pos - 1) == Some(&CalcTok::Percent)
                && (self.pos - r_start == 2
                    || (self.pos - r_start == 3 && matches!(self.tokens.get(r_start), Some(CalcTok::Op(_)))));
            let eff_right = if consumed_pct { left * right } else { right };
            left = if op == '+' { left + eff_right } else { left - eff_right };
        }
        Some(left)
    }

    fn parse_mul_div(&mut self) -> Option<f64> {
        let mut left = self.parse_power()?;
        loop {
            match self.peek() {
                CalcTok::Op(op @ ('*' | '/')) => {
                    let op = *op;
                    self.consume();
                    let right = self.parse_power()?;
                    if op == '/' {
                        if right == 0.0 {
                            return None;
                        }
                        left /= right;
                    } else {
                        left *= right;
                    }
                }
                CalcTok::Percent => {
                    let looks_mod = matches!(
                        self.peek_next(),
                        CalcTok::Number(_, _)
                            | CalcTok::Ident(_)
                            | CalcTok::LParen
                            | CalcTok::Op('+' | '-')
                    );
                    if !looks_mod {
                        break;
                    }
                    self.consume();
                    let right = self.parse_power()?;
                    if right == 0.0 {
                        return None;
                    }
                    left %= right;
                }
                CalcTok::LParen | CalcTok::Ident(_) => {
                    let right = self.parse_power()?;
                    left *= right;
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if *self.peek() == CalcTok::Op('^') {
            self.consume();
            let exp = self.parse_power()?;
            let out = base.powf(exp);
            if !out.is_finite() {
                return None;
            }
            return Some(out);
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        if let CalcTok::Op(op @ ('+' | '-')) = *self.peek() {
            self.consume();
            let val = self.parse_unary()?;
            return Some(if op == '-' { -val } else { val });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Option<f64> {
        let mut val = self.parse_primary()?;
        while *self.peek() == CalcTok::Percent {
            let looks_mod = matches!(
                self.peek_next(),
                CalcTok::Number(_, _) | CalcTok::Ident(_) | CalcTok::LParen
            );
            if looks_mod {
                break;
            }
            self.consume();
            val /= 100.0;
        }
        Some(val)
    }

    fn parse_primary(&mut self) -> Option<f64> {
        match self.peek().clone() {
            CalcTok::Number(v, _) => {
                self.consume();
                Some(v)
            }
            CalcTok::Ident(name) => {
                self.consume();
                if let Some(c) = is_known_calc_const(&name) {
                    if *self.peek() != CalcTok::LParen {
                        return Some(c);
                    }
                }
                if !is_known_calc_func(&name) || *self.peek() != CalcTok::LParen {
                    return None;
                }
                self.consume(); // '('
                let mut args = Vec::new();
                if *self.peek() != CalcTok::RParen {
                    loop {
                        args.push(self.parse_add_sub()?);
                        if *self.peek() == CalcTok::Comma {
                            self.consume();
                            continue;
                        }
                        break;
                    }
                }
                if *self.peek() != CalcTok::RParen {
                    return None;
                }
                self.consume(); // ')'
                Self::apply_fn(&name, &args)
            }
            CalcTok::LParen => {
                self.consume();
                let inner = self.parse_add_sub()?;
                if *self.peek() != CalcTok::RParen {
                    return None;
                }
                self.consume();
                Some(inner)
            }
            _ => None,
        }
    }

    fn apply_fn(name: &str, args: &[f64]) -> Option<f64> {
        if args.is_empty() {
            return None;
        }
        let out = match name {
            "sqrt" if args.len() == 1 && args[0] >= 0.0 => args[0].sqrt(),
            "cbrt" if args.len() == 1 => args[0].cbrt(),
            "abs" if args.len() == 1 => args[0].abs(),
            "round" if args.len() == 1 => args[0].round(),
            "floor" if args.len() == 1 => args[0].floor(),
            "ceil" if args.len() == 1 => args[0].ceil(),
            "sin" if args.len() == 1 => args[0].sin(),
            "cos" if args.len() == 1 => args[0].cos(),
            "tan" if args.len() == 1 => args[0].tan(),
            "asin" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].asin(),
            "acos" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].acos(),
            "atan" if args.len() == 1 => args[0].atan(),
            "exp" if args.len() == 1 => args[0].exp(),
            "ln" if args.len() == 1 && args[0] > 0.0 => args[0].ln(),
            "log" | "log10" if args.len() == 1 && args[0] > 0.0 => args[0].log10(),
            "log2" if args.len() == 1 && args[0] > 0.0 => args[0].log2(),
            "pow" if args.len() == 2 => args[0].powf(args[1]),
            "min" => args.iter().copied().fold(f64::INFINITY, f64::min),
            "max" => args.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            _ => return None,
        };
        if out.is_finite() { Some(out) } else { None }
    }
}

fn eval_pure_arith(expr: &str) -> Option<(f64, bool, bool)> {
    let (tokens, has_op_or_func, has_radix) = tokenize_arith(expr)?;
    let mut parser = CalcParser::new(tokens);
    let val = parser.parse_all()?;
    Some((val, has_op_or_func, has_radix))
}

fn split_conversion_connector(expr: &str) -> Option<(&str, &str)> {
    let lower = expr.to_ascii_lowercase();
    for kw in [" to ", " in ", " as "] {
        if let Some(pos) = lower.rfind(kw) {
            let lhs = expr[..pos].trim();
            let rhs = expr[pos + kw.len()..].trim();
            if !lhs.is_empty() && !rhs.is_empty() {
                return Some((lhs, rhs));
            }
        }
    }
    None
}

fn try_eval_radix_conversion(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let (lhs_raw, rhs_raw) = split_conversion_connector(expr)?;
    let target = rhs_raw.to_ascii_lowercase();
    if !matches!(target.as_str(), "hex" | "bin" | "oct" | "dec") {
        return None;
    }
    let (val, _, _) = eval_pure_arith(lhs_raw)?;
    if val.fract() != 0.0 || val < 0.0 || val > (u32::MAX as f64) {
        return None;
    }
    let u = val as u32;
    let out = match target.as_str() {
        "hex" => format!("0x{u:X}"),
        "bin" => format!("0b{u:b}"),
        "oct" => format!("0o{u:o}"),
        _ => u.to_string(),
    };
    Some(CalcResult {
        expression: expr.to_string(),
        display_value: out.clone(),
        copy_value: out.clone(),
        equation_text: format!("{expr} = {out}"),
        kind: CalcKind::Radix,
        explicit_equals,
        bases: format_bases_u32(val),
    })
}

fn linear_unit_spec(key: &str) -> Option<(&'static str, f64, &'static str)> {
    const K: f64 = 1024.0;
    match key {
        // 存储（1024 进制）
        "b" | "byte" | "bytes" => Some(("storage", 1.0, "B")),
        "kb" => Some(("storage", K, "KB")),
        "kib" => Some(("storage", K, "KiB")),
        "mb" => Some(("storage", K * K, "MB")),
        "mib" => Some(("storage", K * K, "MiB")),
        "gb" => Some(("storage", K * K * K, "GB")),
        "gib" => Some(("storage", K * K * K, "GiB")),
        "tb" => Some(("storage", K * K * K * K, "TB")),
        "tib" => Some(("storage", K * K * K * K, "TiB")),
        // 长度（基准: m）
        "mm" => Some(("length", 0.001, "mm")),
        "cm" => Some(("length", 0.01, "cm")),
        "m" => Some(("length", 1.0, "m")),
        "km" => Some(("length", 1000.0, "km")),
        "in" | "inch" => Some(("length", 0.0254, "in")),
        "ft" => Some(("length", 0.3048, "ft")),
        "mi" | "mile" => Some(("length", 1609.344, "mi")),
        // 重量（基准: g）
        "mg" => Some(("mass", 0.001, "mg")),
        "g" => Some(("mass", 1.0, "g")),
        "kg" => Some(("mass", 1000.0, "kg")),
        "t" => Some(("mass", 1_000_000.0, "t")),
        "oz" => Some(("mass", 28.349_523_125, "oz")),
        "lb" => Some(("mass", 453.592_37, "lb")),
        // 时间（基准: s）
        "ms" => Some(("time", 0.001, "ms")),
        "s" | "sec" => Some(("time", 1.0, "s")),
        "min" => Some(("time", 60.0, "min")),
        "h" | "hr" => Some(("time", 3600.0, "h")),
        "d" | "day" => Some(("time", 86_400.0, "d")),
        _ => None,
    }
}

fn temp_unit_label(key: &str) -> Option<(char, &'static str)> {
    match key {
        "c" | "celsius" => Some(('c', "°C")),
        "f" | "fahrenheit" => Some(('f', "°F")),
        "k" | "kelvin" => Some(('k', "K")),
        _ => None,
    }
}

fn try_eval_unit_conversion(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let (lhs_raw, rhs_raw) = split_conversion_connector(expr)?;
    let to_key = rhs_raw.to_ascii_lowercase();
    if !to_key.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }

    // 拆分 lhs 为 "<number> <unit>" 或 "<number><unit>"
    let split_idx = lhs_raw
        .char_indices()
        .find(|(_, c)| c.is_ascii_alphabetic())
        .map(|(i, _)| i)?;
    let num_str = lhs_raw[..split_idx].trim();
    let from_key = lhs_raw[split_idx..].trim().to_ascii_lowercase();
    if from_key.is_empty() || !from_key.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if from_key == to_key {
        return None;
    }
    let num: f64 = num_str.parse().ok()?;
    if !num.is_finite() {
        return None;
    }

    // 温度换算
    if let (Some((f_kind, f_lbl)), Some((t_kind, t_lbl))) =
        (temp_unit_label(&from_key), temp_unit_label(&to_key))
    {
        let c = match f_kind {
            'c' => num,
            'f' => (num - 32.0) * (5.0 / 9.0),
            'k' => num - 273.15,
            _ => return None,
        };
        let out_val = match t_kind {
            'c' => c,
            'f' => c * (9.0 / 5.0) + 32.0,
            'k' => c + 273.15,
            _ => return None,
        };
        let (disp, copy) = format_calc_number(out_val)?;
        let display_value = format!("{disp} {t_lbl}");
        return Some(CalcResult {
            expression: format!("{num_str} {f_lbl} -> {t_lbl}"),
            display_value: display_value.clone(),
            copy_value: copy,
            equation_text: format!("{num_str} {f_lbl} = {display_value}"),
            kind: CalcKind::Unit,
            explicit_equals,
            bases: None,
        });
    }

    // 线性单位换算
    let (f_grp, f_fac, f_lbl) = linear_unit_spec(&from_key)?;
    let (t_grp, t_fac, t_lbl) = linear_unit_spec(&to_key)?;
    if f_grp != t_grp {
        return None;
    }
    let out_val = (num * f_fac) / t_fac;
    let (disp, copy) = format_calc_number(out_val)?;
    let display_value = format!("{disp} {t_lbl}");
    Some(CalcResult {
        expression: format!("{num_str} {f_lbl} -> {t_lbl}"),
        display_value: display_value.clone(),
        copy_value: copy,
        equation_text: format!("{num_str} {f_lbl} = {display_value}"),
        kind: CalcKind::Unit,
        explicit_equals,
        bases: None,
    })
}

fn try_eval_percent_of(expr: &str, explicit_equals: bool) -> Option<CalcResult> {
    let lower = expr.to_ascii_lowercase();
    let idx = lower.find("% of ")?;
    let pct_str = expr[..idx].trim();
    let rhs_str = expr[idx + 5..].trim();
    let pct: f64 = pct_str.parse().ok()?;
    let (rhs_val, _, _) = eval_pure_arith(rhs_str)?;
    let out = (pct / 100.0) * rhs_val;
    let (disp, copy) = format_calc_number(out)?;
    Some(CalcResult {
        expression: format!("{pct_str}% of {rhs_str}"),
        display_value: disp,
        copy_value: copy.clone(),
        equation_text: format!("{pct_str}% of {rhs_str} = {copy}"),
        kind: CalcKind::Arithmetic,
        explicit_equals,
        bases: None,
    })
}

/// 离线零延迟实时计算器与单位/进制换算总入口
pub fn eval_quick_calculator(query: &str) -> Option<CalcResult> {
    let norm = normalize_calc_input(query);
    if norm.is_empty() || norm.len() > 160 {
        return None;
    }
    let explicit_equals = norm.starts_with('=');
    let expr = if explicit_equals {
        norm[1..].trim()
    } else {
        norm.as_str()
    };
    if expr.is_empty() {
        return None;
    }

    // 严格避让搜索算子、文件路径与反斜杠
    if has_search_scope_prefix(expr) || expr.contains('\\') {
        return None;
    }
    // 非显式 "=" 时严格屏蔽日期、时间、IP、版本号与单个纯数字
    if !explicit_equals
        && (looks_like_date_literal(expr)
            || looks_like_time_literal(expr)
            || looks_like_ip_or_version(expr)
            || looks_like_plain_number(expr))
    {
        return None;
    }

    if let Some(res) = try_eval_radix_conversion(expr, explicit_equals) {
        return Some(res);
    }
    if let Some(res) = try_eval_unit_conversion(expr, explicit_equals) {
        return Some(res);
    }
    if let Some(res) = try_eval_percent_of(expr, explicit_equals) {
        return Some(res);
    }

    let (val, has_op_or_func, has_radix) = eval_pure_arith(expr)?;
    if !explicit_equals && !has_op_or_func && !has_radix {
        return None;
    }
    let (disp, copy) = format_calc_number(val)?;
    let pretty_expr = expr.replace('*', " × ").replace('/', " ÷ ");
    let bases = if has_radix {
        format_bases_u32(val)
    } else {
        None
    };
    Some(CalcResult {
        expression: pretty_expr,
        display_value: disp,
        copy_value: copy.clone(),
        equation_text: format!("{expr} = {copy}"),
        kind: if has_radix {
            CalcKind::Radix
        } else {
            CalcKind::Arithmetic
        },
        explicit_equals,
        bases,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// 搜索数据模型、11 大分类、语法速查目录与协议辅助
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub parent_dir: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_label: String,
    pub category: &'static str,
    pub result_type: String,
    pub ext_label: String,
    pub snippet_preview: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct CategorySpec {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    prefix: &'static str,
}

const SEARCH_CATEGORIES: &[CategorySpec] = &[
    CategorySpec { id: "all", label: "全部", icon: "sparkles", prefix: "" },
    CategorySpec { id: "app", label: "应用", icon: "app-window", prefix: "app:" },
    CategorySpec { id: "bookmark", label: "书签", icon: "bookmark", prefix: "b:" },
    CategorySpec { id: "content", label: "全文", icon: "file-text", prefix: "content:" },
    CategorySpec { id: "folder", label: "文件夹", icon: "folder", prefix: "folder:" },
    CategorySpec { id: "doc", label: "文档", icon: "file-text", prefix: "doc:" },
    CategorySpec { id: "image", label: "图片", icon: "image", prefix: "pic:" },
    CategorySpec { id: "code", label: "代码", icon: "code", prefix: "code:" },
    CategorySpec { id: "video", label: "视频", icon: "film", prefix: "video:" },
    CategorySpec { id: "audio", label: "音频", icon: "music", prefix: "audio:" },
    CategorySpec { id: "archive", label: "压缩包", icon: "archive", prefix: "archive:" },
];

#[derive(Debug, Clone, Copy)]
struct SyntaxGuideItem {
    group: &'static str,
    example: &'static str,
    desc: &'static str,
}

const SYNTAX_GUIDE_ITEMS: &[SyntaxGuideItem] = &[
    SyntaxGuideItem { group: "路径", example: "项目\\设计稿", desc: "跨目录路径匹配，自动开启路径模式" },
    SyntaxGuideItem { group: "拼音", example: "pinyin:wd", desc: "按汉字拼音首字母或全拼检索文件" },
    SyntaxGuideItem { group: "扩展名", example: "ext:jpg;png;webp", desc: "同时筛选多种文件扩展名" },
    SyntaxGuideItem { group: "大小", example: "size:>10mb", desc: "按体积区间过滤大文件 (kb/mb/gb)" },
    SyntaxGuideItem { group: "时间", example: "dm:today", desc: "按修改日期筛选 (today/yesterday/thisweek)" },
    SyntaxGuideItem { group: "全文", example: "content:TODO", desc: "穿透文档、代码、PDF 与配置内容搜索" },
    SyntaxGuideItem { group: "应用", example: "app:code", desc: "离线秒搜已安装应用与便携软件" },
    SyntaxGuideItem { group: "书签", example: "b:github", desc: "离线检索 Edge / Chrome / Brave 书签" },
    SyntaxGuideItem { group: "计算器", example: "(128+64)*2", desc: "实时算术、科学函数与百分比求值" },
    SyntaxGuideItem { group: "换算", example: "255 to hex", desc: "进制转换与存储/温度换算 (如 1024mb to gb)" },
];

fn format_size(bytes: u64, is_dir: bool, result_type: &str) -> String {
    if result_type == "bookmark" {
        return "书签".into();
    }
    if result_type == "command" {
        return "命令".into();
    }
    if is_dir {
        return "文件夹".into();
    }
    if bytes == 0 && result_type == "app" {
        return "应用".into();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn classify_ext(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "psd" | "avif" => "image",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" | "wps" => "doc",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "flv" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" | "zst" | "iso" => "archive",
        "exe" | "msi" | "lnk" | "bat" | "cmd" | "appref-ms" => "app",
        "rs" | "cpp" | "cc" | "c" | "h" | "hpp" | "ts" | "tsx" | "js" | "jsx" | "py" | "go"
        | "java" | "json" | "toml" | "yaml" | "yml" | "sql" | "ps1" | "html" | "css" => "code",
        _ => "file",
    }
}

fn visual_for_category(cat: &str, dark: bool) -> (&'static str, u32, &'static str) {
    match cat {
        "folder" => ("folder", if dark { 0x60A5FA } else { 0x2563EB }, "文件夹"),
        "image" => ("image", if dark { 0xFB7185 } else { 0xE11D48 }, "图片"),
        "doc" => ("file-text", if dark { 0x34D399 } else { 0x059669 }, "文档"),
        "code" => ("code", if dark { 0xA78BFA } else { 0x7C3AED }, "代码"),
        "app" => ("app-window", if dark { 0x22D3EE } else { 0x0891B2 }, "应用"),
        "bookmark" => ("bookmark", if dark { 0xFBBF24 } else { 0xD97706 }, "书签"),
        "content" => ("file-text", if dark { 0x38BDF8 } else { 0x0284C7 }, "全文"),
        "archive" => ("archive", if dark { 0xFBBF24 } else { 0xD97706 }, "压缩包"),
        "video" => ("film", if dark { 0xF472B6 } else { 0xDB2777 }, "视频"),
        "audio" => ("music", if dark { 0x818CF8 } else { 0x4F46E5 }, "音频"),
        _ => ("file", if dark { 0x94A3B8 } else { 0x64748B }, "文件"),
    }
}

fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
}

fn is_initializing_error_text(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("initializing") || lower.contains("starting")
}

/// 严格对齐 src/service/main.cpp 的 searchMode 协议值（绝不传非法 "filename"）
pub fn canonical_backend_search_mode(ui_mode: &str) -> &'static str {
    match ui_mode {
        "content" => "content",
        "both" => "both",
        _ => "name",
    }
}

/// 判断查询是否显式带有路径分隔符（例如 `项目\设计稿`），自动触发后端 matchPath
pub fn query_requests_path_match(query: &str) -> bool {
    query.contains('\\') || query.contains('/')
}

/// 判断按键是否为无修饰键的 Esc
pub fn should_dismiss_on_escape(key: &str, ctrl: bool, alt: bool, platform: bool) -> bool {
    key.eq_ignore_ascii_case("escape") && !ctrl && !alt && !platform
}

/// 将多词 / 反斜杠路径拆分为标准化词元
pub fn tokenize_search_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '\\' || c == '/')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_hit_from_json(v: &Value) -> Option<SearchHit> {
    let path = v
        .get("path")
        .or_else(|| v.get("fullPath"))
        .and_then(Value::as_str)?
        .to_string();
    let pb = PathBuf::from(&path);
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            pb.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.clone())
        });
    let result_type = v
        .get("resultType")
        .and_then(Value::as_str)
        .unwrap_or("file")
        .to_string();
    let is_dir = v
        .get("isDir")
        .or_else(|| v.get("isDirectory"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let parent_dir = if result_type == "bookmark" {
        v.get("bookmarkFolder")
            .or_else(|| v.get("browserSource"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| path.clone())
    } else if result_type == "command" {
        v.get("commandHint")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| "Windows 系统命令".into())
    } else {
        pb.parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    };
    let size_bytes = v.get("size").and_then(Value::as_u64).unwrap_or(0);
    let modified_label = v
        .get("modifiedTime")
        .or_else(|| v.get("mtime"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(match result_type.as_str() {
            "app" => "本地应用",
            "bookmark" => "浏览器书签",
            "command" => "系统命令",
            _ => "全盘索引",
        })
        .to_string();
    let snippet_preview = v
        .get("snippets")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|s| s.get("lineContent"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let category = match result_type.as_str() {
        "app" | "command" => "app",
        "bookmark" => "bookmark",
        _ => classify_ext(&name, is_dir),
    };
    let ext_label = match result_type.as_str() {
        "app" => "APP".into(),
        "bookmark" => "URL".into(),
        "command" => "CMD".into(),
        _ if is_dir => "DIR".into(),
        _ => pb
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .unwrap_or_else(|| "FILE".into()),
    };

    Some(SearchHit {
        name,
        path,
        parent_dir,
        is_dir,
        size_bytes,
        modified_label,
        category,
        result_type,
        ext_label,
        snippet_preview,
    })
}

fn standalone_local_scan(query: &str, category: &str, limit: usize) -> Vec<SearchHit> {
    let stripped = query
        .trim()
        .strip_prefix("app:")
        .or_else(|| query.trim().strip_prefix("b:"))
        .or_else(|| query.trim().strip_prefix("content:"))
        .or_else(|| query.trim().strip_prefix("folder:"))
        .or_else(|| query.trim().strip_prefix("doc:"))
        .or_else(|| query.trim().strip_prefix("pic:"))
        .or_else(|| query.trim().strip_prefix("code:"))
        .or_else(|| query.trim().strip_prefix("video:"))
        .or_else(|| query.trim().strip_prefix("audio:"))
        .or_else(|| query.trim().strip_prefix("archive:"))
        .unwrap_or(query);
    let tokens = tokenize_search_query(stripped);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = PathBuf::from(profile);
        roots.push(base.join("Desktop"));
        roots.push(base.join("Downloads"));
        roots.push(base.join("Documents"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }

    let mut hits = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut visited = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        if hits.len() >= limit || visited > 6000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            visited += 1;
            if hits.len() >= limit || visited > 6000 {
                break;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "build"
            {
                continue;
            }
            let path = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            if is_dir && depth < 3 {
                stack.push((path.clone(), depth + 1));
            }
            let cat = classify_ext(&name, is_dir);
            if category != "all" && category != "content" && cat != category {
                continue;
            }
            let path_str = path.to_string_lossy().to_string();
            let path_lower = path_str.to_lowercase();
            let matched = tokens.is_empty() || tokens.iter().all(|tok| path_lower.contains(tok));
            if matched {
                let parent_dir = path
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let ext_label = if is_dir {
                    "DIR".into()
                } else {
                    path.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_uppercase())
                        .unwrap_or_else(|| "FILE".into())
                };
                hits.push(SearchHit {
                    name,
                    path: path_str,
                    parent_dir,
                    is_dir,
                    size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    modified_label: "本地目录".into(),
                    category: cat,
                    result_type: "file".into(),
                    ext_label,
                    snippet_preview: None,
                });
            }
        }
    }
    hits
}

fn apply_local_window_topmost(pinned: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    if let Some(hwnd) = find_own_window_by_title(SEARCH_WINDOW_TITLE) {
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

fn notify_search_shown_and_warmup() {
    if !is_ipc_connected() {
        return;
    }
    // 严格遵守 DEMAND_START：先置显式展示标记再按需预热索引服务
    call_rpc("search", "search.windowShown", json!({}), |_| {
        call_rpc("search", "search.warmup", json!({}), |_| {});
    });
}

struct PendingIpcPayload {
    seq: u64,
    hits: Vec<SearchHit>,
    elapsed_ms: u64,
    total_indexed: u64,
    initializing: bool,
    error: Option<String>,
}

pub struct SearchAppView {
    dark: bool,
    accent: String,
    query: String,
    search_mode: &'static str, // "name" | "content" | "both"
    category: &'static str,
    pinned: bool,
    syntax_help_open: bool,
    selected_idx: usize,
    elapsed_ms: u64,
    total_indexed: u64,
    searching: bool,
    service_initializing: bool,
    query_seq: u64,
    error_banner: Option<String>,
    action_notice: Option<String>,
    calc_result: Option<CalcResult>,
    results: Vec<SearchHit>,
    pending_ipc_results: Arc<Mutex<Option<PendingIpcPayload>>>,

    query_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SearchAppView {
    pub fn new(
        initial_query: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_q = initial_query.unwrap_or_default();
        let query_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(
                "输入文件名、拼音、路径或算式（如 项目\\设计稿 · 255 to hex · 回车执行）",
            );
            if !init_q.is_empty() {
                st = st.default_value(init_q.clone());
            }
            st
        });

        let pending_ipc_results = Arc::new(Mutex::new(None));
        let mut subs = Vec::new();
        let search_win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != search_win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if should_dismiss_on_escape(key, mods.control, mods.alt, mods.platform) {
                let mut closed_syntax = false;
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| {
                        if view.syntax_help_open {
                            view.syntax_help_open = false;
                            closed_syntax = true;
                            cx.notify();
                        }
                    });
                }
                if closed_syntax {
                    cx.stop_propagation();
                    return;
                }
                if is_ipc_connected() {
                    call_rpc("search", "search.windowHidden", json!({}), |_| {});
                }
                window.remove_window();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("p") && mods.alt && !mods.control {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.quick_look_selected(cx));
                }
                cx.stop_propagation();
            }
        }));
        subs.push(cx.subscribe_in(
            &query_input,
            window,
            |this, state, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.query {
                        this.query = next;
                        this.trigger_search(cx);
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.handle_enter_primary(cx);
                }
                _ => {}
            },
        ));

        query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });

        let calc_initial = eval_quick_calculator(&init_q);
        let mut view = Self {
            dark,
            accent,
            query: init_q,
            search_mode: "name",
            category: "all",
            pinned: false,
            syntax_help_open: false,
            selected_idx: 0,
            elapsed_ms: 0,
            total_indexed: 0,
            searching: false,
            service_initializing: false,
            query_seq: 0,
            error_banner: None,
            action_notice: None,
            calc_result: calc_initial,
            results: Vec::new(),
            pending_ipc_results,
            query_input,
            _subscriptions: subs,
        };
        notify_search_shown_and_warmup();
        view.trigger_search(cx);
        view
    }

    pub fn focus_and_apply_query(
        &mut self,
        initial_query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        notify_search_shown_and_warmup();
        if let Some(q) = initial_query {
            if !q.is_empty() {
                self.query = q.clone();
                self.query_input.update(cx, |st, cx| {
                    st.set_value(q, window, cx);
                });
                self.trigger_search(cx);
            }
        }
        self.query_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.notify();
    }

    fn toggle_pinned(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let next = self.pinned;
        apply_local_window_topmost(next);
        if is_ipc_connected() {
            call_rpc("search", "search.setPinned", json!({ "pinned": next }), |_| {});
        }
        self.action_notice = Some(if next {
            "搜索窗口已置顶".into()
        } else {
            "已取消搜索窗口置顶".into()
        });
        cx.notify();
    }

    fn apply_syntax_example(&mut self, syntax: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.syntax_help_open = false;
        self.query = syntax.to_string();
        let val = syntax.to_string();
        self.query_input.update(cx, |st, cx| {
            st.set_value(val, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    fn drain_ipc_results(&mut self) -> (bool, bool) {
        if let Ok(mut slot) = self.pending_ipc_results.lock() {
            if let Some(payload) = slot.take() {
                if payload.seq < self.query_seq {
                    return (false, false);
                }
                self.searching = false;
                self.service_initializing = payload.initializing;
                self.results = payload.hits;
                self.elapsed_ms = payload.elapsed_ms;
                if payload.total_indexed > 0 {
                    self.total_indexed = payload.total_indexed;
                }
                // 冷启动 initializing 期间绝不设置刺眼红框 error_banner
                self.error_banner = if payload.initializing {
                    None
                } else {
                    payload.error
                };
                if self.selected_idx >= self.results.len() {
                    self.selected_idx = 0;
                }
                return (true, payload.initializing);
            }
        }
        (false, false)
    }

    fn effective_backend_query(&self, raw_trimmed: &str) -> String {
        if raw_trimmed.is_empty() {
            return String::new();
        }
        // 若用户未显式输入作用域前缀，且选中了特定分类胶囊，透传后端精准前缀（兼容 app:/b:/content:）
        let lower = raw_trimmed.to_ascii_lowercase();
        let has_prefix = has_search_scope_prefix(&lower);
        if has_prefix || self.category == "all" {
            return raw_trimmed.to_string();
        }
        if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == self.category) {
            if !spec.prefix.is_empty() {
                return format!("{}{}", spec.prefix, raw_trimmed);
            }
        }
        raw_trimmed.to_string()
    }

    fn trigger_search(&mut self, cx: &mut Context<Self>) {
        self.trigger_search_internal(None, cx);
    }

    fn trigger_search_internal(&mut self, retry_started: Option<Instant>, cx: &mut Context<Self>) {
        let q = self.query.trim().to_string();
        let is_content_only = self.search_mode == "content" || self.category == "content";
        self.calc_result = if is_content_only && !q.starts_with('=') && !q.starts_with('＝') {
            None
        } else {
            eval_quick_calculator(&q)
        };

        let mode = if self.category == "content" {
            "content"
        } else {
            canonical_backend_search_mode(self.search_mode)
        };
        let cat = self.category;
        self.query_seq = self.query_seq.wrapping_add(1);
        let my_seq = self.query_seq;
        if retry_started.is_none() {
            self.action_notice = None;
        }

        if is_ipc_connected() {
            if q.is_empty() {
                self.results.clear();
                self.elapsed_ms = 0;
                self.searching = false;
                self.service_initializing = false;
                self.error_banner = None;
                cx.notify();
                return;
            }
            self.searching = true;
            if retry_started.is_some() {
                self.service_initializing = true;
                self.error_banner = None;
            }
            let effective_q = self.effective_backend_query(&q);
            let slot = self.pending_ipc_results.clone();
            let mut payload = json!({
                "query": effective_q,
                "searchMode": mode,
                "pinyinEnabled": true,
                "limit": 120,
            });
            if query_requests_path_match(&q) {
                payload["matchPath"] = json!(true);
            }
            let raw_has_explicit_prefix = has_search_scope_prefix(&q);
            call_rpc("search", "search.query", payload, move |val| {
                let raw_err = val
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                let status_str = val.get("status").and_then(Value::as_str).unwrap_or("");
                let initializing = val
                    .get("initializing")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || status_str.eq_ignore_ascii_case("starting")
                    || raw_err
                        .as_deref()
                        .map(is_initializing_error_text)
                        .unwrap_or(false);

                let friendly_err = if initializing {
                    None
                } else {
                    raw_err.map(|e| friendly_backend_error(&e))
                };

                let elapsed_ms = val.get("elapsedMs").and_then(Value::as_u64).unwrap_or(0);
                let total_indexed = val
                    .get("totalIndexed")
                    .or_else(|| val.get("totalIndexedFiles"))
                    .or_else(|| val.get("totalFiles"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let hits: Vec<SearchHit> = val
                    .get("results")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(parse_hit_from_json)
                            .filter(|h| {
                                if cat == "all" || cat == "content" || raw_has_explicit_prefix {
                                    true
                                } else {
                                    h.category == cat
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Ok(mut g) = slot.lock() {
                    *g = Some(PendingIpcPayload {
                        seq: my_seq,
                        hits,
                        elapsed_ms,
                        total_indexed,
                        initializing,
                        error: friendly_err,
                    });
                }
            });

            cx.spawn(async move |this, cx| {
                for _ in 0..160 {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    let mut done = false;
                    let mut need_retry = false;
                    let ok = this
                        .update(cx, |view, cx| {
                            if view.query_seq != my_seq {
                                done = true;
                                return;
                            }
                            let (got, init_flag) = view.drain_ipc_results();
                            if got {
                                done = true;
                                need_retry = init_flag;
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !ok || done {
                        if ok && need_retry {
                            let started = retry_started.unwrap_or_else(Instant::now);
                            if started.elapsed() < Duration::from_secs(COLD_START_RETRY_MAX_SECS) {
                                cx.background_executor()
                                    .timer(Duration::from_millis(COLD_START_RETRY_INTERVAL_MS))
                                    .await;
                                let _ = this.update(cx, |view, cx| {
                                    if view.query_seq == my_seq && !view.query.trim().is_empty() {
                                        view.trigger_search_internal(Some(started), cx);
                                    }
                                });
                            } else {
                                let _ = this.update(cx, |view, cx| {
                                    if view.query_seq == my_seq {
                                        view.service_initializing = false;
                                        view.error_banner = Some(
                                            "全盘索引服务首次建库耗时较长，请稍后重试".into(),
                                        );
                                        cx.notify();
                                    }
                                });
                            }
                        }
                        break;
                    }
                }
            })
            .detach();
            cx.notify();
        } else {
            let started = Instant::now();
            self.searching = false;
            self.service_initializing = false;
            self.results = standalone_local_scan(&q, cat, 100);
            self.elapsed_ms = started.elapsed().as_millis() as u64;
            self.error_banner = None;
            self.selected_idx = 0;
            cx.notify();
        }
    }

    fn copy_text(&mut self, text: String, notice: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.action_notice = Some(notice);
        cx.notify();
    }

    fn handle_enter_primary(&mut self, cx: &mut Context<Self>) {
        if let Some(calc) = self.calc_result.clone() {
            if self.results.is_empty() || calc.explicit_equals {
                self.copy_text(
                    calc.copy_value.clone(),
                    format!("已复制计算结果：{}", calc.display_value),
                    cx,
                );
                return;
            }
        }
        self.open_selected(false, cx);
    }

    fn open_selected(&mut self, reveal_in_folder: bool, cx: &mut Context<Self>) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if is_ipc_connected() {
            call_rpc("search", "search.recordRun", json!({ "path": hit.path }), |_| {});
            let method = if reveal_in_folder {
                "search.openFolder"
            } else {
                "search.openFile"
            };
            call_rpc(
                "search",
                method,
                json!({ "path": hit.path, "filepath": hit.path }),
                |_| {},
            );
            self.action_notice = Some(if reveal_in_folder {
                format!("已在资源管理器定位：{}", hit.name)
            } else {
                format!("已打开：{}", hit.name)
            });
            cx.notify();
            return;
        }
        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
            self.action_notice = Some(format!("已在资源管理器定位：{}", hit.name));
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            self.action_notice = Some(format!("已打开：{}", hit.name));
        }
        cx.notify();
    }

    fn copy_selected_path(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        self.copy_text(hit.path, "已复制完整路径到剪贴板".into(), cx);
    }

    fn copy_selected_file_entity(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if hit.result_type == "bookmark" || hit.result_type == "command" || !is_ipc_connected() {
            self.copy_text(hit.path, "已复制路径到剪贴板".into(), cx);
            return;
        }
        call_rpc(
            "search",
            "search.copyFile",
            json!({ "path": hit.path, "filepath": hit.path }),
            |_| {},
        );
        self.action_notice = Some(format!("已复制文件实体：{}", hit.name));
        cx.notify();
    }

    fn quick_look_selected(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if is_ipc_connected() {
            call_rpc("search", "search.quickLook", json!({ "path": hit.path }), |_| {});
            self.action_notice = Some(format!("已唤起 QuickLook 预览：{}", hit.name));
        } else {
            self.action_notice = Some("QuickLook 预览需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn open_selected_as_admin(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if is_ipc_connected() {
            call_rpc("search", "search.recordRun", json!({ "path": hit.path }), |_| {});
            call_rpc(
                "search",
                "search.openFileAsAdmin",
                json!({ "path": hit.path, "filepath": hit.path }),
                |_| {},
            );
            self.action_notice = Some(format!("已请求以管理员运行：{}", hit.name));
        } else {
            self.action_notice = Some("管理员运行需联机主引擎执行".into());
        }
        cx.notify();
    }

    fn open_selected_with_notepad(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if is_ipc_connected() {
            call_rpc("search", "search.recordRun", json!({ "path": hit.path }), |_| {});
            call_rpc(
                "search",
                "search.openWithNotepad",
                json!({ "path": hit.path, "filepath": hit.path }),
                |_| {},
            );
            self.action_notice = Some(format!("已用记事本打开：{}", hit.name));
        } else {
            let _ = std::process::Command::new("notepad.exe")
                .arg(&hit.path)
                .spawn();
            self.action_notice = Some(format!("已用记事本打开：{}", hit.name));
        }
        cx.notify();
    }

    fn show_selected_properties(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if is_ipc_connected() {
            call_rpc(
                "search",
                "search.showFileProperties",
                json!({ "path": hit.path, "filepath": hit.path }),
                |_| {},
            );
            self.action_notice = Some(format!("已打开属性窗口：{}", hit.name));
        } else {
            self.action_notice = Some("查看文件属性需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn pin_selected_image(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.results.get(self.selected_idx).cloned() else {
            return;
        };
        if hit.is_dir || hit.category != "image" {
            self.action_notice = Some("仅图片文件支持一键桌面贴图".into());
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            call_rpc("search", "capture.pinImageFile", json!({ "path": hit.path }), |_| {});
            self.action_notice = Some(format!("已将图片贴至桌面：{}", hit.name));
        } else {
            self.action_notice = Some("一键贴图需联机主引擎运行".into());
        }
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        if key == "down" {
            if !self.results.is_empty() {
                self.selected_idx = (self.selected_idx + 1).min(self.results.len() - 1);
                cx.notify();
            }
        } else if key == "up" {
            if self.selected_idx > 0 {
                self.selected_idx -= 1;
                cx.notify();
            }
        } else if key == "enter" && ev.keystroke.modifiers.control {
            self.open_selected(true, cx);
        } else if key == "c" && ev.keystroke.modifiers.control && ev.keystroke.modifiers.shift {
            self.copy_selected_path(cx);
        }
    }

    fn render_calculator_banner(
        &self,
        calc: &CalcResult,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_primary = self.results.is_empty() || calc.explicit_equals;
        let kind_label = match calc.kind {
            CalcKind::Radix => "进制换算",
            CalcKind::Unit => "单位换算",
            CalcKind::Arithmetic => "实时计算",
        };
        let copy_val = calc.copy_value.clone();
        let eq_val = calc.equation_text.clone();
        let disp_val = calc.display_value.clone();

        v_flex()
            .p(px(11.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if is_primary {
                pal.border_strong
            } else {
                pal.border_subtle
            })
            .gap(px(8.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(32.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("calculator", 16.0).text_color(pal.accent_text),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .truncate()
                                                    .child(calc.expression.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(kind_label),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child(format!("= {}", calc.display_value)),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("calc-copy-main")
                            .when(is_primary, |b| b.primary())
                            .when(!is_primary, |b| b.outline())
                            .h(px(BTN_H_COMPACT))
                            .px(px(12.0))
                            .icon(t3k_btn_icon("copy"))
                            .label(if is_primary { "回车复制" } else { "复制结果" })
                            .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                                if ev.modifiers().shift {
                                    this.copy_text(
                                        eq_val.clone(),
                                        format!("已复制完整等式：{eq_val}"),
                                        cx,
                                    );
                                } else {
                                    this.copy_text(
                                        copy_val.clone(),
                                        format!("已复制计算结果：{disp_val}"),
                                        cx,
                                    );
                                }
                            })),
                    ),
            )
            .when_some(calc.bases.clone(), |col, bases| {
                let items = [
                    ("DEC", bases.dec),
                    ("HEX", bases.hex),
                    ("BIN", bases.bin),
                ];
                col.child(
                    h_flex()
                        .gap(px(6.0))
                        .flex_wrap()
                        .children(items.into_iter().map(|(tag, val)| {
                            let val_copy = val.clone();
                            h_flex()
                                .id(SharedString::from(format!("calc-base-{tag}")))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(6.0))
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text(
                                        val_copy.clone(),
                                        format!("已复制 {tag}：{val_copy}"),
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(tag),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(val),
                                )
                        })),
                )
            })
    }

    fn render_syntax_help_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut grid = v_flex().gap(px(5.0));
        for pair in SYNTAX_GUIDE_ITEMS.chunks(2) {
            let mut row = h_flex().gap(px(6.0)).w_full();
            for item in pair {
                let example = item.example;
                row = row.child(
                    h_flex()
                        .id(SharedString::from(format!("syn-{}", item.group)))
                        .flex_1()
                        .min_w_0()
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(8.0))
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_syntax_example(example, window, cx);
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .gap(px(2.0))
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.control_track)
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(item.group),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(item.example),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(item.desc),
                                ),
                        )
                        .child(lucide_svg("arrow-up-right", 13.0).text_color(pal.text_muted)),
                );
            }
            grid = grid.child(row);
        }

        let card = elevated_card(pal)
            .p(px(10.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("sparkles", 14.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("高级检索语法速查（点击示例一键填入）"),
                            ),
                    )
                    .child(
                        Button::new("close-syntax-help")
                            .ghost()
                            .h(px(BTN_H_COMPACT))
                            .px(px(7.0))
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.syntax_help_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(grid);

        animated_page_enter("search-syntax-enter", card)
    }
}

impl Render for SearchAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live_input = self.query_input.read(cx).value().to_string();
        if live_input != self.query {
            self.query = live_input;
            self.trigger_search(cx);
        }
        let _ = self.drain_ipc_results();

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();
        let modes: &[(&str, &str)] = &[
            ("name", "文件名"),
            ("content", "全文内容"),
            ("both", "智能混合"),
        ];
        let selected_hit = self.results.get(self.selected_idx).cloned();
        let results_len = self.results.len();
        let status_dot_color = if self.service_initializing {
            pal.accent
        } else if ipc_online {
            pal.success
        } else {
            pal.warning
        };

        v_flex()
            .id("search-root")
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 精简 36px 中性顶栏（中性灰白分段器 + 轻量图标工具）
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(lucide_svg("search", 14.5).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(SEARCH_WINDOW_TITLE),
                                )
                                .child(div().size(px(6.0)).rounded(px(99.0)).bg(status_dot_color)),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    segmented_track(pal).children(modes.iter().map(
                                        |(mid, label)| {
                                            let active = self.search_mode == *mid;
                                            let target = *mid;
                                            segmented_item(
                                                SharedString::from(format!("mode-{mid}")),
                                                *label,
                                                active,
                                                22.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.search_mode = target;
                                                this.trigger_search(cx);
                                            }))
                                        },
                                    )),
                                )
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("search-syntax-toggle")
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if self.syntax_help_open {
                                                pal.control_active
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if self.syntax_help_open {
                                                pal.border_strong
                                            } else {
                                                pal.border_hairline
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if self.syntax_help_open {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.syntax_help_open = !this.syntax_help_open;
                                        cx.notify();
                                    }))
                                    .child("?"),
                                )
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("search-pin-toggle")
                                            .size(px(BTN_H_COMPACT))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if self.pinned {
                                                pal.wash_strong
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if self.pinned {
                                                pal.border_subtle
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_pinned(cx);
                                    }))
                                    .child(lucide_svg("pin", 14.0).text_color(if self.pinned {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })),
                                )
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("search-toggle-theme")
                                            .size(px(BTN_H_COMPACT))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_appearance(
                                            !this.dark,
                                            this.accent.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        lucide_svg(
                                            if self.dark { "sun" } else { "moon" },
                                            14.0,
                                        )
                                        .text_color(pal.text_secondary),
                                    ),
                                ),
                        ),
                ),
            )
            // 2. 42px 精密单栏纸面搜索框 + 计算横幅 + 语法速查 + 11 分类中性过滤条 + 冷唤醒条
            .child(
                v_flex()
                    .px(px(14.0))
                    .pt(px(8.0))
                    .pb(px(8.0))
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .h(px(42.0))
                            .items_center()
                            .gap(px(9.0))
                            .px(px(12.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(lucide_svg("search", 16.0).text_color(pal.text_muted))
                            .child(
                                div().flex_1().min_w_0().text_size(px(14.5)).child(
                                    Input::new(&self.query_input)
                                        .appearance(false)
                                        .cleanable(true)
                                        .large(),
                                ),
                            )
                            .when(query_requests_path_match(&self.query), |row| {
                                row.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.5))
                                        .rounded(px(4.0))
                                        .bg(pal.control_track)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child("路径模式"),
                                )
                            }),
                    )
                    // 实时计算器 / 进制 / 单位换算结果横幅
                    .when_some(self.calc_result.clone(), |col, calc| {
                        col.child(self.render_calculator_banner(&calc, pal, cx))
                    })
                    // 内嵌语法速查卡片
                    .when(self.syntax_help_open, |col| {
                        col.child(self.render_syntax_help_card(pal, cx))
                    })
                    // 11 完整分类中性过滤条（彻底告别刺眼大蓝丸）
                    .child(
                        h_flex()
                            .gap(px(4.0))
                            .flex_wrap()
                            .children(SEARCH_CATEGORIES.iter().map(|spec| {
                                let active = self.category == spec.id;
                                let target = spec.id;
                                h_flex()
                                    .id(SharedString::from(format!("cat-{}", spec.id)))
                                    .h(px(24.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.control_active
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        pal.border_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                                    .hover(|s| {
                                        s.bg(if active {
                                            pal.control_active
                                        } else {
                                            pal.wash
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.category = target;
                                        this.trigger_search(cx);
                                    }))
                                    .child(lucide_svg(spec.icon, 12.5).text_color(if active {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(spec.label),
                                    )
                            })),
                    )
                    // 冷唤醒脉冲呼吸加载条（扁平中性纸面，零刺眼红框/大蓝框）
                    .when(self.service_initializing, |col| {
                        col.child(
                            h_flex()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(Spinner::new().color(pal.accent))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child("全盘索引服务正在极速加载，就绪后自动刷新结果…"),
                                        ),
                                )
                                .child(pulsing_status_pill(
                                    "search-warmup-pill",
                                    pal.accent,
                                    "自动重连中",
                                    pal,
                                )),
                        )
                    })
                    // 真实后端错误温和中文提示（initializing 期间绝不出现）
                    .when_some(
                        if self.service_initializing {
                            None
                        } else {
                            self.error_banner.clone()
                        },
                        |col, err| {
                            col.child(
                                h_flex()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(hex_alpha(
                                        0xD97706,
                                        if pal.dark { 0x55 } else { 0x3E },
                                    ))
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(lucide_svg("circle-alert", 14.5).text_color(pal.warning))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(err),
                                    ),
                            )
                        },
                    ),
            )
            // 3. 左右双栏嵌入式 paper_surface 扁平纸面主舞台
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(14.0))
                    .pb(px(10.0))
                    .gap(px(10.0))
                    .overflow_hidden()
                    // 左栏：结果列表（paper_surface + 40px 精密行 + flat_divider 轻分隔）
                    .child(
                        paper_surface(pal).child(
                            v_flex()
                                .size_full()
                                .when(self.results.is_empty(), |col| {
                                    let empty_title = if self.service_initializing {
                                        "全盘索引服务正在极速加载，就绪后自动刷新结果…"
                                    } else if self.searching {
                                        "正在极速检索..."
                                    } else if self.calc_result.is_some() {
                                        "上方已呈现实时计算结果，按 Enter 直接复制"
                                    } else if self.query.trim().is_empty() && ipc_online {
                                        "输入文件名、拼音、路径或算式即刻秒搜全盘"
                                    } else if !ipc_online {
                                        "离线常用目录未命中（请从 Tools3000.exe 启动以启用全盘 MFT 索引）"
                                    } else {
                                        "未找到匹配的文件或应用，试试切换「智能混合」或精简关键词"
                                    };
                                    col.child(
                                        v_flex()
                                            .flex_1()
                                            .items_center()
                                            .justify_center()
                                            .px(px(24.0))
                                            .gap(px(10.0))
                                            .child(if self.service_initializing || self.searching {
                                                Spinner::new()
                                                    .color(pal.accent)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .size(px(38.0))
                                                    .rounded(px(R_CARD))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        lucide_svg("search", 18.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .into_any_element()
                                            })
                                            .child(
                                                div()
                                                    .text_center()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(empty_title),
                                            ),
                                    )
                                })
                                .children(self.results.iter().enumerate().map(|(idx, hit)| {
                                    let selected = idx == self.selected_idx;
                                    let (ic, tint, _) =
                                        visual_for_category(hit.category, pal.dark);
                                    let show_divider = idx + 1 < results_len;
                                    v_flex()
                                        .w_full()
                                        .child(
                                            h_flex()
                                                .id(SharedString::from(format!("hit-{idx}")))
                                                .relative()
                                                .w_full()
                                                .h(px(40.0))
                                                .px(px(10.0))
                                                .gap(px(9.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if selected {
                                                    pal.wash_strong
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .hover(|s| {
                                                    s.bg(if selected {
                                                        pal.wash_strong
                                                    } else {
                                                        pal.wash
                                                    })
                                                })
                                                .on_click(cx.listener(
                                                    move |this,
                                                          ev: &gpui_kit::ClickEvent,
                                                          _,
                                                          cx| {
                                                        this.selected_idx = idx;
                                                        if ev.click_count() >= 2 {
                                                            this.open_selected(false, cx);
                                                        }
                                                        cx.notify();
                                                    },
                                                ))
                                                .when(selected, |row| {
                                                    row.child(
                                                        div()
                                                            .absolute()
                                                            .left(px(0.0))
                                                            .top(px(8.0))
                                                            .bottom(px(8.0))
                                                            .w(px(3.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.accent),
                                                    )
                                                })
                                                .child(svg_squircle(ic, tint, pal.dark, 26.0, 14.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(1.5))
                                                        .child(
                                                            div()
                                                                .text_size(px(13.0))
                                                                .font_weight(if selected {
                                                                    FontWeight::SEMIBOLD
                                                                } else {
                                                                    FontWeight::MEDIUM
                                                                })
                                                                .text_color(pal.text_primary)
                                                                .truncate()
                                                                .child(hit.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .text_color(pal.text_muted)
                                                                .truncate()
                                                                .child(
                                                                    hit.snippet_preview
                                                                        .clone()
                                                                        .unwrap_or_else(|| {
                                                                            hit.parent_dir.clone()
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(format_size(
                                                            hit.size_bytes,
                                                            hit.is_dir,
                                                            &hit.result_type,
                                                        )),
                                                ),
                                        )
                                        .when(show_divider, |c| {
                                            c.child(div().px(px(10.0)).child(flat_divider(pal)))
                                        })
                                }))
                                .overflow_y_scrollbar(),
                        ),
                    )
                    // 右栏：嵌入式扁平纸面 Live Inspector 实时文件检视区
                    .child(
                        v_flex()
                            .w(px(312.0))
                            .h_full()
                            .flex_shrink_0()
                            .min_h_0()
                            .rounded(px(R_CARD))
                            .bg(pal.paper_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .overflow_hidden()
                            .justify_between()
                            .when_some(selected_hit, |card, hit| {
                                let (ic, tint, cat_zh) =
                                    visual_for_category(hit.category, pal.dark);
                                let is_image_file = !hit.is_dir && hit.category == "image";
                                let is_disk_item =
                                    hit.result_type != "bookmark" && hit.result_type != "command";
                                card.child(
                                    v_flex()
                                        .flex_1()
                                        .min_h_0()
                                        // 精炼文件头（零盒中套盒）
                                        .child(
                                            v_flex()
                                                .flex_shrink_0()
                                                .p(px(14.0))
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(svg_squircle(ic, tint, pal.dark, 36.0, 18.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(px(13.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .truncate()
                                                        .child(hit.name.clone()),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .child(
                                                            div()
                                                                .px(px(7.0))
                                                                .py(px(1.5))
                                                                .rounded(px(4.0))
                                                                .bg(pal.control_track)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .text_size(px(11.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(hit.ext_label.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(7.0))
                                                                .py(px(1.5))
                                                                .rounded(px(4.0))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .text_size(px(11.0))
                                                                .text_color(pal.text_secondary)
                                                                .child(cat_zh),
                                                        ),
                                                ),
                                        )
                                        .child(flat_divider(pal))
                                        // 完整路径、全文摘录与元信息
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_h_0()
                                                .p(px(12.0))
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .child("完整路径"),
                                                        )
                                                        .child(
                                                            div()
                                                                .p(px(8.0))
                                                                .rounded(px(R_CONTROL))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .text_size(px(11.5))
                                                                .text_color(pal.text_secondary)
                                                                .child(hit.path.clone()),
                                                        ),
                                                )
                                                .when_some(hit.snippet_preview.clone(), |c, snip| {
                                                    c.child(
                                                        v_flex()
                                                            .gap(px(4.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.5))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(pal.text_muted)
                                                                    .child("全文命中摘录"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .relative()
                                                                    .pl(px(10.0))
                                                                    .pr(px(8.0))
                                                                    .py(px(7.0))
                                                                    .rounded(px(R_CONTROL))
                                                                    .bg(pal.wash)
                                                                    .border_1()
                                                                    .border_color(
                                                                        pal.border_hairline,
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .absolute()
                                                                            .left(px(0.0))
                                                                            .top(px(5.0))
                                                                            .bottom(px(5.0))
                                                                            .w(px(2.5))
                                                                            .rounded(px(99.0))
                                                                            .bg(pal.accent),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.5))
                                                                            .text_color(
                                                                                pal.text_primary,
                                                                            )
                                                                            .child(snip),
                                                                    ),
                                                            ),
                                                    )
                                                })
                                                .child(
                                                    h_flex()
                                                        .gap(px(8.0))
                                                        .child(
                                                            v_flex()
                                                                .flex_1()
                                                                .p(px(8.0))
                                                                .rounded(px(R_CONTROL))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .gap(px(2.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.0))
                                                                        .text_color(pal.text_muted)
                                                                        .child("体积"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.0))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(
                                                                            pal.text_primary,
                                                                        )
                                                                        .child(format_size(
                                                                            hit.size_bytes,
                                                                            hit.is_dir,
                                                                            &hit.result_type,
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            v_flex()
                                                                .flex_1()
                                                                .p(px(8.0))
                                                                .rounded(px(R_CONTROL))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .gap(px(2.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.0))
                                                                        .text_color(pal.text_muted)
                                                                        .child("来源"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.0))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(
                                                                            pal.text_primary,
                                                                        )
                                                                        .truncate()
                                                                        .child(
                                                                            hit.modified_label
                                                                                .clone(),
                                                                        ),
                                                                ),
                                                        ),
                                                )
                                                .overflow_y_scrollbar(),
                                        ),
                                )
                                // 底部全功能动作矩阵
                                .child(
                                    v_flex()
                                        .flex_shrink_0()
                                        .child(flat_divider(pal))
                                        .child(
                                            v_flex()
                                                .p(px(10.0))
                                                .gap(px(5.0))
                                                .child(
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .child(
                                                            Button::new("insp-open")
                                                                .primary()
                                                                .flex_1()
                                                                .h(px(BTN_H_STANDARD))
                                                                .px(px(10.0))
                                                                .icon(t3k_btn_icon("external-link"))
                                                                .label("立即打开")
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.open_selected(
                                                                            false, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .when(is_disk_item, |row| {
                                                            row.child(
                                                                Button::new("insp-quicklook")
                                                                    .outline()
                                                                    .flex_1()
                                                                    .h(px(BTN_H_STANDARD))
                                                                    .px(px(10.0))
                                                                    .icon(t3k_btn_icon("eye"))
                                                                    .label("空格预览")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.quick_look_selected(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap(px(5.0))
                                                        .when(is_disk_item, |row| {
                                                            row.child(
                                                                Button::new("insp-reveal")
                                                                    .outline()
                                                                    .flex_1()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(9.0))
                                                                    .icon(t3k_btn_icon(
                                                                        "folder-open",
                                                                    ))
                                                                    .label("定位目录")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.open_selected(
                                                                                true, cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            )
                                                        })
                                                        .child(
                                                            Button::new("insp-copy-path")
                                                                .outline()
                                                                .flex_1()
                                                                .h(px(BTN_H_COMPACT))
                                                                .px(px(9.0))
                                                                .icon(t3k_btn_icon("copy"))
                                                                .label("复制路径")
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.copy_selected_path(cx);
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .when(is_disk_item, |col| {
                                                    col.child(
                                                        h_flex()
                                                            .gap(px(5.0))
                                                            .child(
                                                                Button::new("insp-copy-file")
                                                                    .outline()
                                                                    .flex_1()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(9.0))
                                                                    .icon(t3k_btn_icon("file"))
                                                                    .label("复制文件")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.copy_selected_file_entity(cx);
                                                                        },
                                                                    )),
                                                            )
                                                            .child(
                                                                Button::new("insp-admin")
                                                                    .outline()
                                                                    .flex_1()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(9.0))
                                                                    .icon(t3k_btn_icon("shield"))
                                                                    .label("管理员运行")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.open_selected_as_admin(cx);
                                                                        },
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(5.0))
                                                            .when(!hit.is_dir, |row| {
                                                                row.child(
                                                                    Button::new("insp-notepad")
                                                                        .outline()
                                                                        .flex_1()
                                                                        .h(px(BTN_H_COMPACT))
                                                                        .px(px(9.0))
                                                                        .icon(t3k_btn_icon(
                                                                            "pencil",
                                                                        ))
                                                                        .label("记事本编辑")
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.open_selected_with_notepad(cx);
                                                                            },
                                                                        )),
                                                                )
                                                            })
                                                            .child(
                                                                Button::new("insp-props")
                                                                    .outline()
                                                                    .flex_1()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(9.0))
                                                                    .icon(t3k_btn_icon("info"))
                                                                    .label("属性")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.show_selected_properties(cx);
                                                                        },
                                                                    )),
                                                            ),
                                                    )
                                                })
                                                .when(is_image_file, |col| {
                                                    col.child(
                                                        Button::new("insp-pin-image")
                                                            .outline()
                                                            .w_full()
                                                            .h(px(BTN_H_COMPACT))
                                                            .px(px(10.0))
                                                            .icon(t3k_btn_icon("pin"))
                                                            .label("一键贴图到桌面")
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.pin_selected_image(cx);
                                                                },
                                                            )),
                                                    )
                                                }),
                                        ),
                                )
                            })
                            .when(self.results.is_empty(), |card| {
                                card.items_center().justify_center().p(px(16.0)).child(
                                    v_flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            lucide_svg("compass", 22.0).text_color(pal.text_muted),
                                        )
                                        .child(
                                            div()
                                                .text_center()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .child("选中任意检索结果\n即可检视元信息与执行快捷动作"),
                                        ),
                                )
                            }),
                    ),
            )
            // 4. Argus 同款 24px 极细底部状态栏
            .child(
                desktop_status_bar(pal)
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().size(px(6.0)).rounded(px(99.0)).bg(status_dot_color))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(if let Some(note) = &self.action_notice {
                                        note.clone()
                                    } else if self.service_initializing {
                                        "索引服务唤醒中 · 完成后自动刷新结果".to_string()
                                    } else if ipc_online && self.total_indexed > 0 {
                                        format!(
                                            "全盘索引在线 · 命中 {} 项 · {} ms · 总索引 {} 条",
                                            self.results.len(),
                                            self.elapsed_ms,
                                            self.total_indexed
                                        )
                                    } else if ipc_online {
                                        format!(
                                            "全盘索引在线 · 命中 {} 项 · {} ms",
                                            self.results.len(),
                                            self.elapsed_ms
                                        )
                                    } else {
                                        format!(
                                            "离线预览 · 命中 {} 项 · {} ms",
                                            self.results.len(),
                                            self.elapsed_ms
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(pal.text_muted)
                            .child("↑↓ 选择 · Enter 打开 · Alt+P 预览 · Ctrl+Enter 定位 · Esc 关闭"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_backend_search_mode_never_emits_invalid_filename_token() {
        assert_eq!(canonical_backend_search_mode("name"), "name");
        assert_eq!(canonical_backend_search_mode("filename"), "name");
        assert_eq!(canonical_backend_search_mode("content"), "content");
        assert_eq!(canonical_backend_search_mode("both"), "both");
    }

    #[test]
    fn path_query_tokenizer_splits_backslash_and_whitespace() {
        assert!(query_requests_path_match("项目\\设计稿"));
        assert!(!query_requests_path_match("项目 设计稿"));
        assert_eq!(
            tokenize_search_query("项目\\设计稿"),
            vec!["项目".to_string(), "设计稿".to_string()]
        );
    }

    #[test]
    fn escape_dismiss_requires_unmodified_escape_key() {
        assert!(should_dismiss_on_escape("escape", false, false, false));
        assert!(should_dismiss_on_escape("Escape", false, false, false));
        assert!(!should_dismiss_on_escape("escape", true, false, false));
        assert!(!should_dismiss_on_escape("escape", false, true, false));
        assert!(!should_dismiss_on_escape("enter", false, false, false));
    }

    #[test]
    fn quick_calculator_evaluates_math_functions_radix_and_units() {
        let r1 = eval_quick_calculator("(12 + 8) * 3 - 4 / 2").expect("arith");
        assert_eq!(r1.copy_value, "58");
        assert_eq!(r1.equation_text, "(12 + 8) * 3 - 4 / 2 = 58");

        let r2 = eval_quick_calculator("0.1 + 0.2").expect("float precision");
        assert_eq!(r2.copy_value, "0.3");

        let r3 = eval_quick_calculator("sqrt(144) + abs(-5) + log10(100)").expect("funcs");
        assert_eq!(r3.copy_value, "19");

        let r4 = eval_quick_calculator("2^10").expect("power");
        assert_eq!(r4.copy_value, "1024");

        let r5 = eval_quick_calculator("255 to hex").expect("radix hex");
        assert_eq!(r5.display_value, "0xFF");
        assert_eq!(r5.bases.as_ref().unwrap().bin, "0b11111111");

        let r6 = eval_quick_calculator("0xFF").expect("hex literal");
        assert_eq!(r6.copy_value, "255");
        assert_eq!(r6.bases.as_ref().unwrap().hex, "0xFF");

        let r7 = eval_quick_calculator("0b1010 + 6").expect("bin literal");
        assert_eq!(r7.copy_value, "16");

        let r8 = eval_quick_calculator("1024mb to gb").expect("storage unit");
        assert_eq!(r8.display_value, "1 GB");

        let r9 = eval_quick_calculator("37c to f").expect("temp unit");
        assert_eq!(r9.display_value, "98.6 °F");

        let r10 = eval_quick_calculator("cos(0) + sin(0)").expect("trig");
        assert_eq!(r10.copy_value, "1");

        let r11 = eval_quick_calculator("ln(e)").expect("ln(e)");
        assert_eq!(r11.copy_value, "1");
    }

    #[test]
    fn quick_calculator_never_false_positives_on_files_dates_ips_or_plain_numbers() {
        assert!(eval_quick_calculator("2026-12-03").is_none());
        assert!(eval_quick_calculator("2026/12/03").is_none());
        assert!(eval_quick_calculator("192.168.1.1").is_none());
        assert!(eval_quick_calculator("v1.2.3").is_none());
        assert!(eval_quick_calculator("12345").is_none());
        assert!(eval_quick_calculator("项目\\设计稿").is_none());
        assert!(eval_quick_calculator("README.md").is_none());
        assert!(eval_quick_calculator("ext:png").is_none());
        assert!(eval_quick_calculator("app:code").is_none());
    }

    #[test]
    fn categories_cover_all_11_production_scopes() {
        assert_eq!(SEARCH_CATEGORIES.len(), 11);
        assert!(is_initializing_error_text("Search service initializing"));
        assert!(is_initializing_error_text("starting index daemon"));
        assert!(!is_initializing_error_text("permission denied"));
    }
}
