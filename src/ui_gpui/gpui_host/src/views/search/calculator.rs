// ─────────────────────────────────────────────────────────────────────────────
// search/calculator.rs — 离线零依赖科学计算器与进制/单位换算引擎
// ─────────────────────────────────────────────────────────────────────────────

// ─────────────────────────────────────────────────────────────────────────────
// 离线零依赖递归下降计算器 + 进制/单位换算引擎 (完整对齐科学函数与 yd 单位)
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

pub(super) fn normalize_fullwidth_colon(token: &str) -> String {
    if let Some(pos) = token.find('\u{FF1A}') {
        if pos > 0 && pos <= 18 && !token[..pos].contains(':') {
            let mut s = String::with_capacity(token.len());
            s.push_str(&token[..pos]);
            s.push(':');
            s.push_str(&token[pos + '\u{FF1A}'.len_utf8()..]);
            return s;
        }
    }
    token.to_string()
}

/// 判断用户输入是否已经包含**显式文件分类 / 扩展名 / 文件类型前缀**（仅此类前缀才会覆盖顶栏所选分类，
/// 而 `dm:today`、`size:>1mb`、`path:`、`depth:` 等正交筛选算子应与当前「文档/图片/代码」分类叠加生效！）
pub(super) fn has_category_or_type_prefix(expr: &str) -> bool {
    let norm = normalize_fullwidth_colon(expr);
    let Some((prefix, _)) = norm.split_once(':') else {
        return false;
    };
    let p = prefix.trim().trim_start_matches('!').to_ascii_lowercase();
    matches!(
        p.as_str(),
        "ext"
            | "extension"
            | "后缀"
            | "folder"
            | "dir"
            | "文件夹"
            | "目录"
            | "file"
            | "文件"
            | "doc"
            | "docs"
            | "document"
            | "文档"
            | "pic"
            | "img"
            | "image"
            | "图片"
            | "video"
            | "vid"
            | "视频"
            | "audio"
            | "音频"
            | "archive"
            | "zip"
            | "压缩包"
            | "code"
            | "代码"
            | "lnk"
            | "shortcut"
            | "shortcuts"
            | "快捷方式"
            | "content"
            | "内容"
            | "b"
            | "bm"
            | "app"
            | "cmd"
            | "set"
            | "setting"
            | "settings"
    )
}

pub(super) fn has_search_scope_prefix(expr: &str) -> bool {
    if has_category_or_type_prefix(expr) {
        return true;
    }
    let norm = normalize_fullwidth_colon(expr);
    let Some((prefix, _)) = norm.split_once(':') else {
        return false;
    };
    let p = prefix.trim().trim_start_matches('!').to_ascii_lowercase();
    matches!(
        p.as_str(),
        "path"
            | "路径"
            | "parent"
            | "p"
            | "in"
            | "size"
            | "大小"
            | "dm"
            | "dc"
            | "date"
            | "datemodified"
            | "datecreated"
            | "modified"
            | "created"
            | "日期"
            | "修改日期"
            | "创建日期"
            | "exact"
            | "wfn"
            | "wholefilename"
            | "ww"
            | "wholeword"
            | "startwith"
            | "endwith"
            | "empty"
            | "dupe"
            | "sizedupe"
            | "namedupe"
            | "size-dupe"
            | "name-dupe"
            | "重复"
            | "同大小"
            | "len"
            | "depth"
            | "parents"
            | "regex"
            | "r"
            | "case"
            | "cs"
            | "pinyin"
            | "py"
            | "nopy"
            | "sort"
            | "orderby"
            | "ws"
            | "workspace"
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
            | "sign"
            | "round"
            | "floor"
            | "ceil"
            | "trunc"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "atan2"
            | "sinh"
            | "cosh"
            | "tanh"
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
                    || (self.pos - r_start == 3
                        && matches!(self.tokens.get(r_start), Some(CalcTok::Op(_)))));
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
            "sign" if args.len() == 1 => {
                if args[0] > 0.0 {
                    1.0
                } else if args[0] < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            "round" if args.len() == 1 => args[0].round(),
            "floor" if args.len() == 1 => args[0].floor(),
            "ceil" if args.len() == 1 => args[0].ceil(),
            "trunc" if args.len() == 1 => args[0].trunc(),
            "sin" if args.len() == 1 => args[0].sin(),
            "cos" if args.len() == 1 => args[0].cos(),
            "tan" if args.len() == 1 => args[0].tan(),
            "asin" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].asin(),
            "acos" if args.len() == 1 && (-1.0..=1.0).contains(&args[0]) => args[0].acos(),
            "atan" if args.len() == 1 => args[0].atan(),
            "atan2" if args.len() == 2 => args[0].atan2(args[1]),
            "sinh" if args.len() == 1 => args[0].sinh(),
            "cosh" if args.len() == 1 => args[0].cosh(),
            "tanh" if args.len() == 1 => args[0].tanh(),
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
        "yd" | "yard" | "yards" => Some(("length", 0.9144, "yd")),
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

    if has_search_scope_prefix(expr) || expr.contains('\\') {
        return None;
    }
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

