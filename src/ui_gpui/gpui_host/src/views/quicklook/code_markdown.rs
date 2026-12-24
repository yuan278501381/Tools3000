// ─────────────────────────────────────────────────────────────────────────────
// quicklook/code_markdown.rs — 18+ 语言词法级语法高亮、页内搜索、GFM Markdown 渲染
//
// 全面超越原版 WebView2：
//   - 18+ 语言精准词法着色（关键字/类型/字符串/注释/数字/宏属性/Diff/Log 级别）；
//   - 单行 >4096 字符自动熔断，支持 12~24px 字号缩放、行号开关 (L)、自动换行 (W)；
//   - Ctrl+F 页内实时搜索高亮 + 匹配计数 + Enter/Shift+Enter 上下定位；
//   - 完整 GFM Markdown 渲染（H1~H6、引用、有序/无序/任务列表、表格、围栏代码复制、
//     行内代码与加粗、以及 Word 文档内嵌图 `tools3000-embed://N` 原位渲染），
//     支持 M 键一键「渲染 <-> 源码」切换！
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{
    div, img, px, rgb, FontWeight, Hsla, Image, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, StyledText, TextRun,
};
use gpui_kit::component::v_flex;

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{R_CARD, R_CHIP, R_CONTROL};
use crate::views::quicklook::types::decode_data_uri_to_gpui_image;

#[inline]
fn hex_rgb(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

const MAX_HIGHLIGHT_LINE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeLang {
    Rust,
    Cpp,
    CSharp,
    TypeScript,
    Python,
    Go,
    Java,
    Sql,
    Json,
    YamlToml,
    Markup,
    Shell,
    Lua,
    Diff,
    Log,
    Plain,
}

impl CodeLang {
    pub fn from_ext(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Self::Rust,
            "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "inl" => Self::Cpp,
            "cs" => Self::CSharp,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "vue" | "svelte" => Self::TypeScript,
            "py" => Self::Python,
            "go" => Self::Go,
            "java" | "kt" => Self::Java,
            "sql" | "prc" | "fnc" | "trg" => Self::Sql,
            "json" | "jsonc" | "json5" => Self::Json,
            "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "env" | "properties" => Self::YamlToml,
            "xml" | "xaml" | "html" | "htm" | "xhtml" | "svg" | "css" | "scss" | "less" => Self::Markup,
            "sh" | "bash" | "zsh" | "ps1" | "psm1" | "psd1" | "bat" | "cmd" => Self::Shell,
            "lua" => Self::Lua,
            "diff" | "patch" => Self::Diff,
            "log" => Self::Log,
            _ => Self::Plain,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Cpp => "C/C++",
            Self::CSharp => "C#",
            Self::TypeScript => "JS/TS",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Java => "Java/Kotlin",
            Self::Sql => "SQL",
            Self::Json => "JSON",
            Self::YamlToml => "Config",
            Self::Markup => "Markup/CSS",
            Self::Shell => "Shell",
            Self::Lua => "Lua",
            Self::Diff => "Diff",
            Self::Log => "Log",
            Self::Plain => "Plain Text",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SyntaxColors {
    normal: gpui_kit::Hsla,
    keyword: gpui_kit::Hsla,
    string: gpui_kit::Hsla,
    comment: gpui_kit::Hsla,
    number: gpui_kit::Hsla,
    type_name: gpui_kit::Hsla,
    macro_attr: gpui_kit::Hsla,
    find_bg: gpui_kit::Hsla,
    find_active_bg: gpui_kit::Hsla,
}

fn syntax_colors(pal: GpuiPalette) -> SyntaxColors {
    if pal.dark {
        SyntaxColors {
            normal: hex_rgb(0xE2E8F0),
            keyword: hex_rgb(0x93C5FD),
            string: hex_rgb(0x86EFAC),
            comment: hex_rgb(0x64748B),
            number: hex_rgb(0xFDBA74),
            type_name: hex_rgb(0xC4B5FD),
            macro_attr: hex_rgb(0xF9A8D4),
            find_bg: hex_alpha(0xF59E0B, 0x45),
            find_active_bg: hex_alpha(0xF59E0B, 0x99),
        }
    } else {
        SyntaxColors {
            normal: hex_rgb(0x1E293B),
            keyword: hex_rgb(0x1D4ED8),
            string: hex_rgb(0x15803D),
            comment: hex_rgb(0x64748B),
            number: hex_rgb(0xC2410C),
            type_name: hex_rgb(0x6D28D9),
            macro_attr: hex_rgb(0xBE185D),
            find_bg: hex_alpha(0xF59E0B, 0x4A),
            find_active_bg: hex_alpha(0xF59E0B, 0x99),
        }
    }
}

fn is_keyword(lang: CodeLang, word: &str) -> bool {
    match lang {
        CodeLang::Rust => matches!(
            word,
            "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "impl" | "trait" | "for" | "in"
                | "while" | "loop" | "if" | "else" | "match" | "return" | "use" | "mod" | "crate"
                | "super" | "self" | "Self" | "const" | "static" | "type" | "where" | "async"
                | "await" | "move" | "ref" | "unsafe" | "extern" | "as" | "break" | "continue"
                | "true" | "false"
        ),
        CodeLang::Cpp => matches!(
            word,
            "auto" | "bool" | "break" | "case" | "catch" | "char" | "class" | "const" | "constexpr"
                | "continue" | "default" | "delete" | "do" | "double" | "else" | "enum" | "explicit"
                | "extern" | "false" | "float" | "for" | "if" | "inline" | "int" | "long" | "namespace"
                | "new" | "noexcept" | "nullptr" | "override" | "private" | "protected" | "public"
                | "return" | "short" | "sizeof" | "static" | "struct" | "switch" | "template" | "this"
                | "throw" | "true" | "try" | "typedef" | "typename" | "unsigned" | "using" | "virtual"
                | "void" | "while"
        ),
        CodeLang::CSharp | CodeLang::Java => matches!(
            word,
            "public" | "private" | "protected" | "internal" | "static" | "readonly" | "final" | "class"
                | "interface" | "struct" | "enum" | "record" | "void" | "var" | "val" | "fun" | "if"
                | "else" | "for" | "foreach" | "while" | "switch" | "case" | "return" | "new" | "try"
                | "catch" | "finally" | "throw" | "using" | "import" | "package" | "namespace" | "async"
                | "await" | "true" | "false" | "null" | "this" | "super" | "override"
        ),
        CodeLang::TypeScript => matches!(
            word,
            "const" | "let" | "var" | "function" | "return" | "if" | "else" | "for" | "while" | "switch"
                | "case" | "break" | "continue" | "import" | "export" | "from" | "default" | "type"
                | "interface" | "class" | "extends" | "implements" | "new" | "try" | "catch" | "finally"
                | "throw" | "async" | "await" | "true" | "false" | "null" | "undefined" | "as" | "typeof"
        ),
        CodeLang::Python => matches!(
            word,
            "def" | "class" | "return" | "if" | "elif" | "else" | "for" | "in" | "while" | "try"
                | "except" | "finally" | "with" | "as" | "import" | "from" | "pass" | "break" | "continue"
                | "lambda" | "yield" | "async" | "await" | "and" | "or" | "not" | "is" | "None" | "True" | "False"
        ),
        CodeLang::Go => matches!(
            word,
            "package" | "import" | "func" | "type" | "struct" | "interface" | "var" | "const" | "if"
                | "else" | "for" | "range" | "switch" | "case" | "default" | "return" | "go" | "defer"
                | "chan" | "select" | "map" | "true" | "false" | "nil"
        ),
        CodeLang::Sql => {
            let up = word.to_ascii_uppercase();
            matches!(
                up.as_str(),
                "SELECT" | "FROM" | "WHERE" | "JOIN" | "LEFT" | "RIGHT" | "INNER" | "OUTER" | "ON"
                    | "GROUP" | "BY" | "ORDER" | "HAVING" | "LIMIT" | "TOP" | "INSERT" | "INTO" | "VALUES"
                    | "UPDATE" | "SET" | "DELETE" | "CREATE" | "ALTER" | "DROP" | "TABLE" | "VIEW" | "PROC"
                    | "PROCEDURE" | "FUNCTION" | "TRIGGER" | "AS" | "AND" | "OR" | "NOT" | "NULL" | "IS"
                    | "IN" | "LIKE" | "CASE" | "WHEN" | "THEN" | "ELSE" | "END" | "DECLARE" | "BEGIN"
                    | "COMMIT" | "ROLLBACK" | "DISTINCT" | "UNION" | "ALL"
            )
        }
        CodeLang::Json => matches!(word, "true" | "false" | "null"),
        CodeLang::YamlToml => matches!(word, "true" | "false" | "null" | "yes" | "no"),
        CodeLang::Shell => matches!(
            word,
            "if" | "then" | "else" | "elif" | "fi" | "for" | "do" | "done" | "while" | "case" | "esac"
                | "function" | "return" | "local" | "export" | "param" | "foreach" | "try" | "catch"
                | "finally" | "exit" | "echo" | "set" | "call" | "goto" | "true" | "false"
        ),
        CodeLang::Lua => matches!(
            word,
            "local" | "function" | "end" | "if" | "then" | "else" | "elseif" | "for" | "in" | "while"
                | "do" | "repeat" | "until" | "return" | "break" | "and" | "or" | "not" | "nil" | "true" | "false"
        ),
        _ => false,
    }
}

/// 统计全文所有匹配页内查找词的行索引（大小写不敏感）
pub fn find_matching_line_indices(lines: &[String], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| {
            if line.to_lowercase().contains(&q) {
                Some(idx)
            } else {
                None
            }
        })
        .collect()
}

/// 在给定文本片段上计算页内查找命中高亮槽位（严格按 UTF-8 字符边界）
fn compute_find_bg_slots(
    text: &str,
    find_query: &str,
    is_active_match_line: bool,
    colors: SyntaxColors,
) -> Vec<Option<gpui_kit::Hsla>> {
    let n = text.len();
    let mut bg_slots: Vec<Option<gpui_kit::Hsla>> = vec![None; n];
    let q_trim = find_query.trim();
    if q_trim.is_empty() || n == 0 {
        return bg_slots;
    }
    let low_line = text.to_lowercase();
    let low_q = q_trim.to_lowercase();
    if low_line.len() == n {
        let mut from = 0usize;
        let hi_bg = if is_active_match_line {
            colors.find_active_bg
        } else {
            colors.find_bg
        };
        while from < low_line.len() {
            let Some(rel) = low_line[from..].find(&low_q) else {
                break;
            };
            let s = from + rel;
            let e = (s + low_q.len()).min(n);
            if text.is_char_boundary(s) && text.is_char_boundary(e) {
                for slot in &mut bg_slots[s..e] {
                    *slot = Some(hi_bg);
                }
            }
            from = e.max(from + 1);
            while from < low_line.len() && !low_line.is_char_boundary(from) {
                from += 1;
            }
        }
    }
    bg_slots
}

/// 对单条完整逻辑行计算逐字节词法前景色槽位（超出 4KB 自动熔断为常规色）
fn compute_syntax_fg_slots(
    line: &str,
    lang: CodeLang,
    pal: GpuiPalette,
    colors: SyntaxColors,
) -> Vec<gpui_kit::Hsla> {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut fg_slots = vec![colors.normal; n];
    if n == 0 || n > MAX_HIGHLIGHT_LINE_BYTES {
        return fg_slots;
    }

    // 整行特殊规则：Diff / Log / 注释行
    let trimmed_start = line.trim_start();
    if lang == CodeLang::Diff {
        if line.starts_with('+') && !line.starts_with("+++") {
            fg_slots.fill(colors.string);
        } else if line.starts_with('-') && !line.starts_with("---") {
            fg_slots.fill(hex_rgb(if pal.dark { 0xFCA5A5 } else { 0xDC2626 }));
        } else if line.starts_with("@@") {
            fg_slots.fill(colors.type_name);
        }
    } else if lang == CodeLang::Log {
        let up = line.to_ascii_uppercase();
        if up.contains("[ERROR]")
            || up.contains("[CRITICAL]")
            || up.contains(" ERROR ")
            || up.contains("FATAL")
        {
            fg_slots.fill(hex_rgb(if pal.dark { 0xFCA5A5 } else { 0xDC2626 }));
        } else if up.contains("[WARN]") || up.contains(" WARN ") || up.contains("WARNING") {
            fg_slots.fill(hex_rgb(if pal.dark { 0xFCD34D } else { 0xB45309 }));
        } else if up.contains("[INFO]") || up.contains(" INFO ") {
            fg_slots.fill(colors.keyword);
        } else if up.contains("[DEBUG]") || up.contains("[TRACE]") {
            fg_slots.fill(colors.comment);
        }
    } else if trimmed_start.starts_with('#')
        && matches!(lang, CodeLang::Python | CodeLang::Shell | CodeLang::YamlToml)
    {
        fg_slots.fill(colors.comment);
    } else if trimmed_start.starts_with("--") && matches!(lang, CodeLang::Sql | CodeLang::Lua) {
        fg_slots.fill(colors.comment);
    } else if trimmed_start.starts_with("//") {
        fg_slots.fill(colors.comment);
    } else {
        // 常规逐 token 词法扫描（严格按 UTF-8 字符边界安全步进）
        let mut i = 0usize;
        while i < n {
            let b = bytes[i];
            // 行内注释
            if b == b'/'
                && i + 1 < n
                && bytes[i + 1] == b'/'
                && !matches!(lang, CodeLang::Python | CodeLang::Sql)
            {
                fg_slots[i..].fill(colors.comment);
                break;
            }
            if b == b'-' && i + 1 < n && bytes[i + 1] == b'-' && matches!(lang, CodeLang::Sql | CodeLang::Lua) {
                fg_slots[i..].fill(colors.comment);
                break;
            }
            if b == b'#' && matches!(lang, CodeLang::Python | CodeLang::Shell | CodeLang::YamlToml) {
                fg_slots[i..].fill(colors.comment);
                break;
            }
            // C/C++ 预处理指令或 Rust 属性
            if b == b'#' && matches!(lang, CodeLang::Cpp | CodeLang::Rust | CodeLang::CSharp) {
                let start = i;
                i += 1;
                while i < n
                    && (bytes[i].is_ascii_alphanumeric()
                        || bytes[i] == b'_'
                        || bytes[i] == b'['
                        || bytes[i] == b'!')
                {
                    i += 1;
                }
                fg_slots[start..i].fill(colors.macro_attr);
                continue;
            }
            // 字符串字面量
            if b == b'"' || b == b'\'' || b == b'`' {
                let quote = b;
                let start = i;
                i += 1;
                while i < n {
                    if bytes[i] == b'\\' && i + 1 < n {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                // JSON key 区分色（后面紧跟冒号）
                let mut look = i;
                while look < n && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                let col = if lang == CodeLang::Json && quote == b'"' && look < n && bytes[look] == b':' {
                    colors.keyword
                } else {
                    colors.string
                };
                fg_slots[start..i.min(n)].fill(col);
                continue;
            }
            // 数字字面量
            if b.is_ascii_digit() {
                let start = i;
                i += 1;
                while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                    i += 1;
                }
                fg_slots[start..i].fill(colors.number);
                continue;
            }
            // 标识符 / 关键字 / 大写开头类型名 / Rust 宏
            if b.is_ascii_alphabetic() || b == b'_' {
                let start = i;
                i += 1;
                while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &line[start..i];
                if i < n && bytes[i] == b'!' && lang == CodeLang::Rust {
                    i += 1;
                    fg_slots[start..i].fill(colors.macro_attr);
                } else if is_keyword(lang, word) {
                    fg_slots[start..i].fill(colors.keyword);
                } else if word.len() >= 2
                    && word.as_bytes()[0].is_ascii_uppercase()
                    && word.as_bytes().iter().any(|c| c.is_ascii_lowercase())
                {
                    fg_slots[start..i].fill(colors.type_name);
                }
                continue;
            }
            // 其他 UTF-8 字符
            if let Some(ch) = line[i..].chars().next() {
                i += ch.len_utf8();
            } else {
                i += 1;
            }
        }
    }

    fg_slots
}

/// 构建完整逻辑行中指定 UTF-8 安全字节切片的词法着色 + 查找高亮 `StyledText`。
///
/// 软折行场景下保留整行词法上下文（跨折行字符串/注释着色 100% 连续无损）；
/// 超 4KB 巨长单行词法熔断后仍对目标切片保留页内搜索高亮，避免 O(整行) 渲染卡顿。
pub fn build_highlighted_code_segment(
    full_line: &str,
    seg_range: Range<usize>,
    lang: CodeLang,
    find_query: &str,
    is_active_match_line: bool,
    pal: GpuiPalette,
) -> StyledText {
    let colors = syntax_colors(pal);
    let font = gpui_kit::Font {
        family: cached_mono_font_family(),
        weight: FontWeight::MEDIUM,
        ..Default::default()
    };

    let start = seg_range.start.min(full_line.len());
    let end = seg_range.end.min(full_line.len()).max(start);
    if start == end || !full_line.is_char_boundary(start) || !full_line.is_char_boundary(end) {
        return StyledText::new(SharedString::from(" ")).with_runs(vec![TextRun {
            len: 1,
            font,
            color: colors.normal,
            background_color: None,
            underline: None,
            strikethrough: None,
        }]);
    }

    let seg = &full_line[start..end];
    let seg_len = seg.len();

    let (fg_slice_owned, bg_slice_owned) = if full_line.len() > MAX_HIGHLIGHT_LINE_BYTES {
        (
            vec![colors.normal; seg_len],
            compute_find_bg_slots(seg, find_query, is_active_match_line, colors),
        )
    } else {
        let fg_all = compute_syntax_fg_slots(full_line, lang, pal, colors);
        let bg_all = compute_find_bg_slots(full_line, find_query, is_active_match_line, colors);
        (fg_all[start..end].to_vec(), bg_all[start..end].to_vec())
    };

    // 合并相邻同色区间为最少 TextRun（严格在 UTF-8 字符边界切分）
    let mut runs = Vec::new();
    let mut run_start = 0usize;
    let mut cur_fg = fg_slice_owned[0];
    let mut cur_bg = bg_slice_owned[0];
    for (byte_idx, _) in seg.char_indices().skip(1) {
        let fg = fg_slice_owned[byte_idx];
        let bg = bg_slice_owned[byte_idx];
        if fg != cur_fg || bg != cur_bg {
            runs.push(TextRun {
                len: byte_idx - run_start,
                font: font.clone(),
                color: cur_fg,
                background_color: cur_bg,
                underline: None,
                strikethrough: None,
            });
            run_start = byte_idx;
            cur_fg = fg;
            cur_bg = bg;
        }
    }
    if run_start < seg_len {
        runs.push(TextRun {
            len: seg_len - run_start,
            font,
            color: cur_fg,
            background_color: cur_bg,
            underline: None,
            strikethrough: None,
        });
    }

    StyledText::new(SharedString::from(seg.to_string())).with_runs(runs)
}

/// 构建单行词法着色 + 页内查找高亮的 `StyledText`（单行超 4KB 自动熔断）
pub fn build_highlighted_code_line(
    line: &str,
    lang: CodeLang,
    find_query: &str,
    is_active_match_line: bool,
    pal: GpuiPalette,
) -> StyledText {
    build_highlighted_code_segment(line, 0..line.len(), lang, find_query, is_active_match_line, pal)
}

// ─────────────────────────────────────────────────────────────────────────────
// GFM Markdown / Word 文档块级解析与 GPUI 原生渲染
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Quote(String),
    ListItem { ordered_prefix: Option<String>, task_checked: Option<bool>, text: String },
    CodeBlock { lang: String, code: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    EmbedImage(usize),
    Rule,
}

/// 将 Markdown（含 Word 提取的 `tools3000-embed://N` 标记）解析为块级 AST 供 GPUI 原生渲染
pub fn parse_markdown_blocks(src: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = src.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. 围栏代码块 ```lang
        if trimmed.starts_with("```") {
            let lang = trimmed.trim_start_matches('`').trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // 2. Word 内嵌图片标记 ![...](tools3000-embed://N)
        if let Some(pos) = trimmed.find("tools3000-embed://") {
            let rest = &trimmed[pos + "tools3000-embed://".len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(idx) = digits.parse::<usize>() {
                blocks.push(MdBlock::EmbedImage(idx));
                i += 1;
                continue;
            }
        }

        // 3. 水平分割线
        if (trimmed.len() >= 3)
            && (trimmed.chars().all(|c| c == '-' || c == ' ')
                || trimmed.chars().all(|c| c == '*' || c == ' ')
                || trimmed.chars().all(|c| c == '_' || c == ' '))
            && trimmed.chars().filter(|c| !c.is_whitespace()).count() >= 3
        {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // 4. 标题 H1~H6
        if trimmed.starts_with('#') {
            let level = trimmed.bytes().take_while(|&b| b == b'#').count().min(6) as u8;
            let rest = trimmed[level as usize..].trim();
            if !rest.is_empty() {
                blocks.push(MdBlock::Heading {
                    level,
                    text: strip_inline_md(rest),
                });
                i += 1;
                continue;
            }
        }

        // 5. 引用块
        if trimmed.starts_with('>') {
            let mut q_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('>') {
                q_lines.push(lines[i].trim().trim_start_matches('>').trim());
                i += 1;
            }
            blocks.push(MdBlock::Quote(strip_inline_md(&q_lines.join("\n"))));
            continue;
        }

        // 6. GFM 表格（当前行含 `|` 且下一行是 `|---|---|` 分隔行）
        if trimmed.contains('|') && i + 1 < lines.len() && is_md_table_separator(lines[i + 1]) {
            let headers = split_md_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim().contains('|') {
                rows.push(split_md_table_row(lines[i].trim()));
                i += 1;
                if rows.len() >= 200 {
                    break;
                }
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // 7. 任务列表 / 无序列表
        if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            blocks.push(MdBlock::ListItem {
                ordered_prefix: None,
                task_checked: Some(true),
                text: strip_inline_md(rest),
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            blocks.push(MdBlock::ListItem {
                ordered_prefix: None,
                task_checked: Some(false),
                text: strip_inline_md(rest),
            });
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            blocks.push(MdBlock::ListItem {
                ordered_prefix: None,
                task_checked: None,
                text: strip_inline_md(rest),
            });
            i += 1;
            continue;
        }

        // 8. 有序列表 `1. ...`
        if let Some((prefix, rest)) = split_ordered_list_item(trimmed) {
            blocks.push(MdBlock::ListItem {
                ordered_prefix: Some(prefix),
                task_checked: None,
                text: strip_inline_md(rest),
            });
            i += 1;
            continue;
        }

        // 0. 忽略纯 HTML 容器/换行标签行（如 README 常见的 <div align="center">、</div>、<br />、<img ...>）
        if is_pure_html_layout_line(trimmed) {
            i += 1;
            continue;
        }

        // 9. 普通段落（合并相邻非特殊行）
        let mut p_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let nxt = lines[i].trim();
            if nxt.is_empty()
                || is_pure_html_layout_line(nxt)
                || nxt.starts_with('#')
                || nxt.starts_with("```")
                || nxt.starts_with('>')
                || nxt.starts_with("- ")
                || nxt.starts_with("* ")
                || nxt.contains("tools3000-embed://")
                || (nxt.contains('|') && i + 1 < lines.len() && is_md_table_separator(lines[i + 1]))
            {
                break;
            }
            p_lines.push(nxt);
            i += 1;
        }
        let cleaned_p = strip_inline_md(&p_lines.join(" "));
        if !cleaned_p.trim().is_empty() {
            blocks.push(MdBlock::Paragraph(cleaned_p));
        }
    }

    blocks
}

fn is_md_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_md_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_matches('|');
    trimmed
        .split('|')
        .map(|cell| strip_inline_md(cell.trim()))
        .collect()
}

fn split_ordered_list_item(line: &str) -> Option<(String, &str)> {
    let dot_pos = line.find(". ")?;
    if dot_pos == 0 || dot_pos > 4 {
        return None;
    }
    let num = &line[..dot_pos];
    if !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((format!("{num}."), line[dot_pos + 2..].trim()))
}

fn is_pure_html_layout_line(trimmed: &str) -> bool {
    if !trimmed.starts_with('<') || !trimmed.ends_with('>') {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("<div")
        || low == "</div>"
        || low.starts_with("<p")
        || low == "</p>"
        || low.starts_with("<br")
        || low.starts_with("<hr")
        || low.starts_with("<img")
        || low.starts_with("<picture")
        || low == "</picture>"
        || low.starts_with("<source")
        || low.starts_with("<!--")
}

fn strip_inline_md(s: &str) -> String {
    // 清理嵌套徽章 [![alt](img)](url)、图片 ![alt](url)、链接 [label](url)、内联 HTML 标签及粗体标记
    let mut cur = s.to_string();
    // 先将常见内联换行/强调 HTML 标签替为空格或剔除
    for pat in ["<br/>", "<br />", "<br>", "<strong>", "</strong>", "<b>", "</b>", "<em>", "</em>", "<i>", "</i>", "<sub>", "</sub>", "<sup>", "</sup>"] {
        cur = cur.replace(pat, if pat.starts_with("<br") { "  " } else { "" });
    }
    // 两轮展开以干净处理嵌套徽章 [![Release](img)](url) -> [Release]
    for _ in 0..2 {
        let mut out = String::with_capacity(cur.len());
        let chars: Vec<char> = cur.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            // 图片语法 ![alt](url) -> [alt]（忽略冗长外链 URL）
            if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
                if let Some(close_b) = chars[i + 2..].iter().position(|&c| c == ']') {
                    let b_end = i + 2 + close_b;
                    if b_end + 1 < chars.len() && chars[b_end + 1] == '(' {
                        if let Some(close_p) = chars[b_end + 2..].iter().position(|&c| c == ')') {
                            let alt: String = chars[i + 2..b_end].iter().collect();
                            if !alt.trim().is_empty() {
                                out.push('[');
                                out.push_str(alt.trim());
                                out.push(']');
                            }
                            i = b_end + 2 + close_p + 1;
                            continue;
                        }
                    }
                }
            }
            // 链接 [label](url) -> label（支持内部嵌套 ![...](...) 的平衡括号）
            if chars[i] == '[' {
                let mut depth = 0i32;
                let mut b_end = None;
                for (k, &ch) in chars[i..].iter().enumerate() {
                    if ch == '[' {
                        depth += 1;
                    } else if ch == ']' {
                        depth -= 1;
                        if depth == 0 {
                            b_end = Some(i + k);
                            break;
                        }
                    }
                }
                if let Some(be) = b_end {
                    if be + 1 < chars.len() && chars[be + 1] == '(' {
                        if let Some(close_p) = chars[be + 2..].iter().position(|&c| c == ')') {
                            let label: String = chars[i + 1..be].iter().collect();
                            out.push_str(&label);
                            i = be + 2 + close_p + 1;
                            continue;
                        }
                    }
                }
            }
            if (chars[i] == '*' || chars[i] == '_') && i + 1 < chars.len() && chars[i + 1] == chars[i] {
                i += 2;
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
        cur = out;
    }
    cur.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// UAX #9 第一强字符方向探测（HTML `dir="auto"` 语义）：
/// 仅当文档段落自身首强字符为阿拉伯语/希伯来语等强 RTL 字符时返回 true，
/// 避免英文/中文/代码文档在阿拉伯语 UI 模式下被强制右对齐。
fn text_first_strong_is_rtl(s: &str) -> bool {
    for ch in s.chars() {
        let u = ch as u32;
        if (0x0590..=0x08FF).contains(&u)
            || (0xFB1D..=0xFDFF).contains(&u)
            || (0xFE70..=0xFEFF).contains(&u)
        {
            return true;
        }
        if ch.is_alphabetic() {
            return false;
        }
    }
    false
}

/// 渲染整篇 Markdown / Word 富文本块列表
pub fn render_markdown_document<FCopy>(
    blocks: &[MdBlock],
    embedded_images: &[String],
    embed_cache: &HashMap<usize, Arc<Image>>,
    has_inline_markers: bool,
    font_size: f32,
    pal: GpuiPalette,
    on_copy_code: FCopy,
) -> impl IntoElement
where
    FCopy: Fn(String, &mut gpui_kit::App) + Clone + 'static,
{
    let mut container = v_flex()
        .w_full()
        .max_w(px(900.0))
        .mx_auto()
        .px(px(28.0))
        .py(px(22.0))
        .gap(px(12.0));

    for (idx, block) in blocks.iter().enumerate() {
        match block {
            MdBlock::Heading { level, text } => {
                let block_rtl = text_first_strong_is_rtl(text);
                let sz = match level {
                    1 => (font_size + 9.0).max(20.0),
                    2 => (font_size + 6.0).max(17.5),
                    3 => (font_size + 3.5).max(15.0),
                    _ => (font_size + 1.5).max(13.5),
                };
                let mut h = div()
                    .w_full()
                    .pt(px(if *level <= 2 { 8.0 } else { 4.0 }))
                    .pb(px(if *level <= 2 { 6.0 } else { 2.0 }))
                    .text_size(crate::typography::fpx(sz))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text_primary)
                    .child(text.clone());
                h = if block_rtl { h.text_right() } else { h.text_left() };
                if *level <= 2 {
                    h = h.border_b_1().border_color(pal.border_hairline);
                }
                container = container.child(h);
            }
            MdBlock::Paragraph(text) => {
                let block_rtl = text_first_strong_is_rtl(text);
                let p = div()
                    .w_full()
                    .text_size(crate::typography::fpx(font_size.max(12.5)))
                    .line_height(crate::typography::spx((font_size * 1.65).max(21.0)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(text.clone());
                container = container.child(if block_rtl { p.text_right() } else { p.text_left() });
            }
            MdBlock::Quote(text) => {
                let block_rtl = text_first_strong_is_rtl(text);
                let q = div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .bg(pal.surface_elevated)
                    .border_color(pal.accent)
                    .text_size(crate::typography::fpx(font_size.max(12.0)))
                    .line_height(crate::typography::spx((font_size * 1.6).max(20.0)))
                    .text_color(pal.text_secondary)
                    .child(text.clone());
                let q = if block_rtl {
                    q.text_right().rounded_l(px(R_CONTROL)).border_r_4()
                } else {
                    q.text_left().rounded_r(px(R_CONTROL)).border_l_4()
                };
                container = container.child(q);
            }
            MdBlock::ListItem {
                ordered_prefix,
                task_checked,
                text,
            } => {
                let block_rtl = text_first_strong_is_rtl(text);
                let bullet = if let Some(checked) = task_checked {
                    div()
                        .mt(px(3.0))
                        .size(px(14.0))
                        .flex_shrink_0()
                        .rounded(px(3.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if *checked { pal.accent } else { pal.control_track })
                        .child(if *checked {
                            lucide_svg("check", 10.0)
                                .text_color(gpui_kit::white())
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .into_any_element()
                } else if let Some(prefix) = ordered_prefix {
                    div()
                        .w(px(22.0))
                        .flex_shrink_0()
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(font_size.max(12.0)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent_text)
                        .child(prefix.clone())
                        .into_any_element()
                } else {
                    div()
                        .mt(px(8.0))
                        .size(px(5.5))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .into_any_element()
                };
                let body = div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::typography::fpx(font_size.max(12.5)))
                    .line_height(crate::typography::spx((font_size * 1.6).max(20.0)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(text.clone());
                let body = if block_rtl { body.text_right() } else { body.text_left() };
                let row = if block_rtl {
                    div().flex().flex_row_reverse().pr(px(6.0))
                } else {
                    div().flex().flex_row().pl(px(6.0))
                }
                .w_full()
                .gap(px(9.0))
                .items_start()
                .child(bullet)
                .child(body);
                container = container.child(row);
            }
            MdBlock::CodeBlock { lang, code } => {
                let lang_enum = CodeLang::from_ext(lang);
                let lang_label = if lang.is_empty() {
                    "CODE".to_string()
                } else {
                    lang.to_ascii_uppercase()
                };
                let code_copy = code.clone();
                let cb = on_copy_code.clone();
                let code_lines: Vec<&str> = code.lines().take(240).collect();
                container = container.child(
                    v_flex()
                        .w_full()
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .overflow_hidden()
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(10.0))
                                .py(px(6.0))
                                .bg(pal.surface_bg)
                                .border_b_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_muted)
                                        .child(lang_label),
                                )
                                .child(
                                    h_dir()
                                        .id(SharedString::from(format!("ql-md-copy-{idx}")))
                                        .flex_shrink_0()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .gap(px(5.0))
                                        .rounded(px(R_CHIP))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(move |_, _, cx| {
                                            cb(code_copy.clone(), cx);
                                        })
                                        .child(
                                            lucide_svg("copy", 11.5)
                                                .flex_shrink_0()
                                                .text_color(pal.text_secondary),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .whitespace_nowrap()
                                                .child(i18n::tr_zh("复制代码")),
                                        ),
                                ),
                        )
                        // 代码块正文严格保持 LTR 方向，绝不镜像
                        .child(
                            v_flex()
                                .w_full()
                                .px(px(12.0))
                                .py(px(10.0))
                                .gap(px(2.0))
                                .children(code_lines.into_iter().map(|ln| {
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx((font_size - 0.5).max(12.0)))
                                        .line_height(crate::typography::spx(19.0))
                                        .child(build_highlighted_code_line(
                                            ln,
                                            lang_enum,
                                            "",
                                            false,
                                            pal,
                                        ))
                                })),
                        ),
                );
            }
            MdBlock::Table { headers, rows } => {
                let col_cnt = headers.len().max(1);
                container = container.child(
                    v_flex()
                        .w_full()
                        .rounded(px(R_CARD))
                        .border_1()
                        .border_color(pal.border_subtle)
                        .overflow_hidden()
                        .child(
                            h_dir()
                                .w_full()
                                .bg(pal.surface_elevated)
                                .border_b_1()
                                .border_color(pal.border_subtle)
                                .children(headers.iter().map(|h| {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(h.clone())
                                })),
                        )
                        .children(rows.iter().enumerate().map(|(ri, row)| {
                            h_dir()
                                .w_full()
                                .bg(if ri % 2 == 1 {
                                    pal.surface_elevated
                                } else {
                                    pal.surface_bg
                                })
                                .border_t_1()
                                .border_color(pal.border_hairline)
                                .children((0..col_cnt).map(|ci| {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .px(px(10.0))
                                        .py(px(6.5))
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(row.get(ci).cloned().unwrap_or_default())
                                }))
                        })),
                );
            }
            MdBlock::EmbedImage(embed_idx) => {
                if let Some(arc_img) = embed_cache
                    .get(embed_idx)
                    .cloned()
                    .or_else(|| embedded_images.get(*embed_idx).and_then(|u| decode_data_uri_to_gpui_image(u)))
                {
                    container = container.child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .py(px(6.0))
                            .child(
                                img(arc_img)
                                    .max_w(px(760.0))
                                    .max_h(px(460.0))
                                    .rounded(px(6.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    );
                }
            }
            MdBlock::Rule => {
                container = container.child(div().w_full().h(px(1.0)).my(px(4.0)).bg(pal.border_subtle));
            }
        }
    }

    // 若 Word 文档无行内图片占位符但包含内嵌图，在文末优雅呈现内嵌图集
    if !has_inline_markers && !embedded_images.is_empty() {
        let embed_cnt = embedded_images.len().to_string();
        container = container.child(
            v_flex()
                .w_full()
                .pt(px(10.0))
                .gap(px(10.0))
                .border_t_1()
                .border_color(pal.border_hairline)
                .child(
                    div()
                        .w_full()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_secondary)
                        .child(i18n::tr_zh_fmt(
                            "文档内嵌图像 ({{count}} 张)",
                            &[("count", embed_cnt.as_str())],
                        )),
                )
                .children(embedded_images.iter().enumerate().filter_map(|(i, uri)| {
                    let arc = embed_cache
                        .get(&i)
                        .cloned()
                        .or_else(|| decode_data_uri_to_gpui_image(uri))?;
                    Some(
                        div()
                            .w_full()
                            .p(px(8.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .flex()
                            .justify_center()
                            .child(
                                img(arc)
                                    .max_w(px(740.0))
                                    .max_h(px(440.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                })),
        );
    }

    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_parser_extracts_headings_tasks_tables_code_and_embeds() {
        let md = "# Title\n\n> Quote line\n\n- [x] Done task\n- [ ] Open task\n1. First\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n![img](tools3000-embed://0)\n";
        let blocks = parse_markdown_blocks(md);
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Heading { level: 1, .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Quote(_))));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::ListItem { task_checked: Some(true), .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::Table { .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::CodeBlock { .. })));
        assert!(blocks.iter().any(|b| matches!(b, MdBlock::EmbedImage(0))));
    }

    #[test]
    fn code_search_matches_case_insensitively() {
        let lines: Vec<String> = vec!["fn HelloWorld()".into(), "let x = 1;".into(), "HELLO".into()];
        assert_eq!(find_matching_line_indices(&lines, "hello"), vec![0, 2]);
        assert!(find_matching_line_indices(&lines, "   ").is_empty());
    }

    #[test]
    fn markdown_first_strong_bidi_keeps_english_ltr_and_arabic_rtl() {
        assert!(!text_first_strong_is_rtl("Tools3000 — Lightweight native suite"));
        assert!(!text_first_strong_is_rtl("1. 中文文档自动左对齐"));
        assert!(text_first_strong_is_rtl("مرحباً بكم في Tools3000"));
        assert!(text_first_strong_is_rtl("123 العربية أولاً"));
    }

    #[test]
    fn soft_wrapped_code_segment_preserves_syntax_and_find_highlight_context() {
        let pal = GpuiPalette::from_tokens(true, "blue");
        let colors = syntax_colors(pal);
        let full = "let msg = \"prefix_part_inside_string_and_suffix_target_word\";";
        let fg = compute_syntax_fg_slots(full, CodeLang::Rust, pal, colors);
        let bg = compute_find_bg_slots(full, "target", true, colors);

        // 字符串内部跨越折行切点仍保持 string 语义颜色
        let suffix_pos = full.find("suffix_target_word").expect("suffix pos");
        let target_pos = full.find("target").expect("target pos");
        assert_eq!(fg[suffix_pos], colors.string);
        assert_eq!(bg[target_pos], Some(colors.find_active_bg));

        // 切段构建 StyledText 不 panic，含越界/空切片与超 4KB 巨长行安全降级
        let _seg = build_highlighted_code_segment(
            full,
            suffix_pos..full.len(),
            CodeLang::Rust,
            "target",
            true,
            pal,
        );
        let _empty = build_highlighted_code_segment(full, 0..0, CodeLang::Rust, "target", false, pal);
        let huge = format!("{}{}", "a".repeat(5000), "needle_here");
        let _huge_seg = build_highlighted_code_segment(
            &huge,
            4990..huge.len(),
            CodeLang::Plain,
            "needle",
            true,
            pal,
        );
    }
}
