//! 中英文词边界前缀 DP、汉字全拼/首字母/多音字与模糊子序列相关性评分引擎。
//!
//! 严格对照原 C++ `src/search/SearchTextMatcher.h` & `InstalledAppPinyin.h` 完整移植：
//! - 零 OS 依赖的跨语种拉丁变音字母折叠（德/法/意/西/葡/波/土 `İ/ı` /越 96 预组元音 + NFD）；
//! - 3755 一级汉字 + 44 常见软件覆写字 + 21 多音字零依赖 `O(log N)` 全拼与首字母提取；
//! - 栈上定长 `Ordered Token-Prefix DP`（`vscode -> Visual Studio Code`, `devps -> Developer PowerShell`,
//!   `wterm -> Windows Terminal`, `blbl -> 哔哩哔哩`, `shizhong -> 时钟`）；
//! - 统一模糊子序列评分与综合相关性评分函数。

use crate::constants::{MAX_BOUNDARY_QUERY_LEN, MAX_BOUNDARY_WORDS};
use crate::pinyin_data::{PINYIN_SYLLABLES, UNICODE_PINYIN_TABLE};

/// 判定是否为 Unicode 组合变音符号（`U+0300..=U+036F`）。
#[inline]
pub const fn is_combining_diacritic(ch: char) -> bool {
    let cp = ch as u32;
    cp >= 0x0300 && cp <= 0x036F
}

/// 将 ASCII 或常见欧洲/土耳其/波兰/越南语拉丁变音字母折叠为 1~2 个小写 ASCII 字符，
/// 同时返回原字符是否为大写（供驼峰词边界切分使用）。
pub fn fold_latin_char_to_ascii(ch: char) -> Option<([u8; 2], usize, bool)> {
    let cp = ch as u32;
    if (b'A' as u32..=b'Z' as u32).contains(&cp) {
        return Some(([cp as u8 + 32, 0], 1, true));
    }
    if (b'a' as u32..=b'z' as u32).contains(&cp) {
        return Some(([cp as u8, 0], 1, false));
    }
    if (0xFF21..=0xFF3A).contains(&cp) {
        return Some(([(cp - 0xFF21) as u8 + b'a', 0], 1, true));
    }
    if (0xFF41..=0xFF5A).contains(&cp) {
        return Some(([(cp - 0xFF41) as u8 + b'a', 0], 1, false));
    }
    if cp < 0x00C0 {
        return None;
    }
    if cp == 0x00DF {
        return Some((*b"ss", 2, false));
    }
    if cp == 0x1E9E {
        return Some((*b"ss", 2, true));
    }

    if cp <= 0x00FF {
        if cp == 0x00D7 || cp == 0x00F7 {
            return None;
        }
        let is_upper = cp <= 0x00DE;
        let mapped = match cp {
            0x00C0..=0x00C5 | 0x00E0..=0x00E5 => b'a',
            0x00C7 | 0x00E7 => b'c',
            0x00C8..=0x00CB | 0x00E8..=0x00EB => b'e',
            0x00CC..=0x00CF | 0x00EC..=0x00EF => b'i',
            0x00D0 | 0x00F0 => b'd',
            0x00D1 | 0x00F1 => b'n',
            0x00D2..=0x00D6 | 0x00D8 | 0x00F2..=0x00F6 | 0x00F8 => b'o',
            0x00D9..=0x00DC | 0x00F9..=0x00FC => b'u',
            0x00DD | 0x00FD | 0x00FF => b'y',
            _ => return None,
        };
        return Some(([mapped, 0], 1, is_upper));
    }

    if cp <= 0x017F {
        let is_upper = if cp <= 0x0137 {
            (cp & 1) == 0
        } else if (0x0139..=0x0148).contains(&cp) {
            (cp & 1) == 1
        } else if (0x014A..=0x0177).contains(&cp) {
            (cp & 1) == 0
        } else if cp == 0x0178 {
            true
        } else {
            (cp & 1) == 1
        };
        let mapped = match cp {
            0x0100..=0x0105 => b'a',
            0x0106..=0x010D => b'c',
            0x010E..=0x0111 => b'd',
            0x0112..=0x011B => b'e',
            0x011C..=0x0123 => b'g',
            0x0124..=0x0127 => b'h',
            0x0128..=0x0131 => b'i',
            0x0134..=0x0135 => b'j',
            0x0136..=0x0137 => b'k',
            0x0139..=0x0142 => b'l',
            0x0143..=0x0148 => b'n',
            0x014C..=0x0151 => b'o',
            0x0154..=0x0159 => b'r',
            0x015A..=0x0161 => b's',
            0x0162..=0x0167 => b't',
            0x0168..=0x0173 => b'u',
            0x0174..=0x0175 => b'w',
            0x0176..=0x0178 => b'y',
            0x0179..=0x017E => b'z',
            _ => return None,
        };
        return Some(([mapped, 0], 1, is_upper));
    }

    if cp <= 0x024F {
        return match cp {
            0x01A0 => Some(([b'o', 0], 1, true)),
            0x01A1 => Some(([b'o', 0], 1, false)),
            0x01AF => Some(([b'u', 0], 1, true)),
            0x01B0 => Some(([b'u', 0], 1, false)),
            0x01CD => Some(([b'a', 0], 1, true)),
            0x01CE => Some(([b'a', 0], 1, false)),
            0x01CF => Some(([b'i', 0], 1, true)),
            0x01D0 => Some(([b'i', 0], 1, false)),
            0x01D1 => Some(([b'o', 0], 1, true)),
            0x01D2 => Some(([b'o', 0], 1, false)),
            0x01D3..=0x01DC => Some(([b'u', 0], 1, (cp & 1) == 1)),
            0x0218 => Some(([b's', 0], 1, true)),
            0x0219 => Some(([b's', 0], 1, false)),
            0x021A => Some(([b't', 0], 1, true)),
            0x021B => Some(([b't', 0], 1, false)),
            _ => None,
        };
    }

    if (0x1EA0..=0x1EF9).contains(&cp) {
        let is_upper = (cp & 1) == 0;
        let mapped = if cp <= 0x1EB7 {
            b'a'
        } else if cp <= 0x1EC7 {
            b'e'
        } else if cp <= 0x1ECB {
            b'i'
        } else if cp <= 0x1EE3 {
            b'o'
        } else if cp <= 0x1EF1 {
            b'u'
        } else {
            b'y'
        };
        return Some(([mapped, 0], 1, is_upper));
    }

    None
}

/// 标点紧缩与跨语种小写折叠（ASCII 零宽字符快路径 + 拉丁/西里尔/CJK 支持）。
pub fn compact_alpha_num_lower(text: &str) -> String {
    if text.is_ascii() {
        let mut out = String::with_capacity(text.len());
        for b in text.bytes() {
            if b.is_ascii_uppercase() {
                out.push((b + 32) as char);
            } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
                out.push(b as char);
            }
        }
        return out;
    }

    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_combining_diacritic(ch) {
            continue;
        }
        if let Some((buf, len, _)) = fold_latin_char_to_ascii(ch) {
            for &b in &buf[..len] {
                out.push(b as char);
            }
            continue;
        }
        let cp = ch as u32;
        if (b'0' as u32..=b'9' as u32).contains(&cp) {
            out.push(ch);
        } else if cp >= 0x80 && cp != 0x00A0 && cp != 0x3000 {
            let normalized = if (0x0410..=0x042F).contains(&cp) {
                char::from_u32(cp + 0x20).unwrap_or(ch)
            } else if cp == 0x0401 {
                '\u{0451}'
            } else {
                ch
            };
            out.push(normalized);
        }
    }
    out
}

/// 常见桌面/UWP 应用汉字精确全拼查询（44 高频/二级字覆写 + 3755 一级汉字 `O(log N)` 二分查找）。
pub fn lookup_hanzi_primary_pinyin(ch: char) -> Option<&'static str> {
    let cp = ch as u32;
    if !(0x4E00..=0x9FFF).contains(&cp) {
        return None;
    }
    const OVERRIDES: &[(char, &str)] = &[
        ('相', "xiang"),
        ('历', "li"),
        ('理', "li"),
        ('里', "li"),
        ('播', "bo"),
        ('接', "jie"),
        ('家', "jia"),
        ('云', "yun"),
        ('输', "shu"),
        ('德', "de"),
        ('支', "zhi"),
        ('笺', "jian"),
        ('蓝', "lan"),
        ('真', "zhen"),
        ('监', "jian"),
        ('知', "zhi"),
        ('芬', "fen"),
        ('浏', "liu"),
        ('哔', "bi"),
        ('哩', "li"),
        ('啰', "luo"),
        ('喵', "miao"),
        ('咔', "ka"),
        ('哒', "da"),
        ('咚', "dong"),
        ('呗', "bei"),
        ('兮', "xi"),
        ('沐', "mu"),
        ('炫', "xuan"),
        ('睿', "rui"),
        ('麒', "qi"),
        ('麟', "lin"),
        ('鲲', "kun"),
        ('鹏', "peng"),
        ('鸿', "hong"),
        ('蒙', "meng"),
        ('讯', "xun"),
        ('钉', "ding"),
        ('掘', "jue"),
        ('酷', "ku"),
        ('狗', "gou"),
        ('搜', "sou"),
        ('夸', "kua"),
        ('克', "ke"),
    ];
    for &(c, syl) in OVERRIDES {
        if c == ch {
            return Some(syl);
        }
    }
    let u = cp as u16;
    UNICODE_PINYIN_TABLE
        .binary_search_by_key(&u, |&(code, _)| code)
        .ok()
        .and_then(|idx| PINYIN_SYLLABLES.get(UNICODE_PINYIN_TABLE[idx].1 as usize).copied())
}

/// 常见应用名多音字副读音表（音乐->yue/le、银行->xing/hang、重置->zhong/chong 等）。
pub fn lookup_hanzi_alt_pinyin(ch: char) -> Option<&'static str> {
    let cp = ch as u32;
    if !(0x4E00..=0x9FFF).contains(&cp) {
        return None;
    }
    const POLYPHONES: &[(char, &str)] = &[
        ('乐', "le"),
        ('行', "hang"),
        ('重', "chong"),
        ('调', "tiao"),
        ('长', "zhang"),
        ('藏', "zang"),
        ('便', "pian"),
        ('传', "zhuan"),
        ('校', "jiao"),
        ('数', "shuo"),
        ('会', "kuai"),
        ('单', "shan"),
        ('解', "xie"),
        ('查', "zha"),
        ('着', "zhuo"),
        ('弹', "dan"),
        ('觉', "jiao"),
        ('屏', "bing"),
        ('和', "huo"),
        ('卡', "qia"),
        ('朝', "chao"),
    ];
    for &(c, syl) in POLYPHONES {
        if c == ch {
            return Some(syl);
        }
    }
    None
}

/// 汉字拼音首字母解析（零 OS 依赖）。
pub fn hanzi_pinyin_initial(ch: char) -> Option<char> {
    lookup_hanzi_primary_pinyin(ch).and_then(|s| s.chars().next())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharKind {
    None,
    Upper,
    Lower,
    Digit,
}

fn next_significant_char_kind(chars: &[char], from_idx: usize) -> CharKind {
    for &c in &chars[from_idx..] {
        if is_combining_diacritic(c) {
            continue;
        }
        if let Some((_, _, is_up)) = fold_latin_char_to_ascii(c) {
            return if is_up {
                CharKind::Upper
            } else {
                CharKind::Lower
            };
        }
        if c.is_ascii_digit() {
            return CharKind::Digit;
        }
        return CharKind::None;
    }
    CharKind::None
}

/// 将任意 UTF-8 名称按空格/标点、英文驼峰边界（`VisualStudioCode` / `VSCode` / `PowerShell7`）、
/// 拉丁变音字母与汉字拼音首字母拆分为有序小写 ASCII 词元列表。
pub fn extract_boundary_words_lower(utf8_name: &str) -> Vec<String> {
    if utf8_name.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = utf8_name.chars().collect();
    let mut words = Vec::with_capacity(8);
    let mut cur = String::new();
    let mut prev_kind = CharKind::None;

    let flush_cur = |words: &mut Vec<String>, cur: &mut String, prev_kind: &mut CharKind| {
        if !cur.is_empty() && words.len() < MAX_BOUNDARY_WORDS {
            words.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
        *prev_kind = CharKind::None;
    };

    for (i, &ch) in chars.iter().enumerate() {
        if words.len() >= MAX_BOUNDARY_WORDS {
            break;
        }
        if is_combining_diacritic(ch) {
            continue;
        }
        if let Some((buf, len, is_upper)) = fold_latin_char_to_ascii(ch) {
            if is_upper {
                let next_kind = next_significant_char_kind(&chars, i + 1);
                if !cur.is_empty()
                    && (prev_kind == CharKind::Lower
                        || prev_kind == CharKind::Digit
                        || (prev_kind == CharKind::Upper && next_kind == CharKind::Lower))
                {
                    flush_cur(&mut words, &mut cur, &mut prev_kind);
                }
                for &b in &buf[..len] {
                    cur.push(b as char);
                }
                prev_kind = CharKind::Upper;
            } else {
                if !cur.is_empty() && prev_kind == CharKind::Digit {
                    flush_cur(&mut words, &mut cur, &mut prev_kind);
                }
                for &b in &buf[..len] {
                    cur.push(b as char);
                }
                prev_kind = CharKind::Lower;
            }
        } else if ch.is_ascii_digit() {
            if !cur.is_empty() && (prev_kind == CharKind::Upper || prev_kind == CharKind::Lower) {
                flush_cur(&mut words, &mut cur, &mut prev_kind);
            }
            cur.push(ch);
            prev_kind = CharKind::Digit;
        } else if (0x4E00..=0x9FFF).contains(&(ch as u32)) {
            flush_cur(&mut words, &mut cur, &mut prev_kind);
            if let Some(py) = hanzi_pinyin_initial(ch)
                && words.len() < MAX_BOUNDARY_WORDS
            {
                words.push(py.to_string());
            }
        } else {
            flush_cur(&mut words, &mut cur, &mut prev_kind);
        }
    }
    flush_cur(&mut words, &mut cur, &mut prev_kind);
    words
}

/// 由词边界列表派生统一首字母缩写。
pub fn build_initials_acronym_from_words(words: &[String]) -> String {
    let mut out = String::with_capacity(words.len());
    for w in words {
        if let Some(first) = w.chars().next() {
            out.push(first);
        }
    }
    out
}

/// 直接为名称派生首字母缩写（`Visual Studio Code -> "vsc"`, `哔哩哔哩 -> "blbl"`）。
pub fn build_initials_acronym(utf8_name: &str) -> String {
    build_initials_acronym_from_words(&extract_boundary_words_lower(utf8_name))
}

/// 汉字全拼与多音字展开组件。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinyinBuildComponents {
    pub has_hanzi: bool,
    pub full_lower: String,
    pub acronym_lower: String,
    pub syllables_lower: Vec<String>,
    pub alt_full_lowers: Vec<String>,
    pub alt_acronyms_lower: Vec<String>,
}

/// 构建完整无空格全拼、音节切片与多音字变体（仅展开前 2 个多音字，避免组合爆炸）。
pub fn build_pinyin_components(utf8_name: &str) -> PinyinBuildComponents {
    let mut out = PinyinBuildComponents::default();
    if utf8_name.is_empty() {
        return out;
    }
    let chars: Vec<char> = utf8_name.chars().collect();
    let mut cur = String::new();
    let mut prev_kind = CharKind::None;
    let mut slots: Vec<(String, String)> = Vec::with_capacity(12);

    let flush_cur = |slots: &mut Vec<(String, String)>,
                     syllables: &mut Vec<String>,
                     cur: &mut String,
                     prev_kind: &mut CharKind| {
        if !cur.is_empty() {
            let token = std::mem::take(cur);
            if syllables.len() < MAX_BOUNDARY_WORDS {
                syllables.push(token.clone());
            }
            slots.push((token, String::new()));
        }
        *prev_kind = CharKind::None;
    };

    for (i, &ch) in chars.iter().enumerate() {
        if is_combining_diacritic(ch) {
            continue;
        }
        if let Some((buf, len, is_upper)) = fold_latin_char_to_ascii(ch) {
            if is_upper {
                let next_kind = next_significant_char_kind(&chars, i + 1);
                if !cur.is_empty()
                    && (prev_kind == CharKind::Lower
                        || prev_kind == CharKind::Digit
                        || (prev_kind == CharKind::Upper && next_kind == CharKind::Lower))
                {
                    flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);
                }
                for &b in &buf[..len] {
                    cur.push(b as char);
                }
                prev_kind = CharKind::Upper;
            } else {
                if !cur.is_empty() && prev_kind == CharKind::Digit {
                    flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);
                }
                for &b in &buf[..len] {
                    cur.push(b as char);
                }
                prev_kind = CharKind::Lower;
            }
        } else if ch.is_ascii_digit() {
            if !cur.is_empty() && (prev_kind == CharKind::Upper || prev_kind == CharKind::Lower) {
                flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);
            }
            cur.push(ch);
            prev_kind = CharKind::Digit;
        } else if (0x4E00..=0x9FFF).contains(&(ch as u32)) {
            flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);
            out.has_hanzi = true;
            if let Some(primary) = lookup_hanzi_primary_pinyin(ch) {
                let alt = lookup_hanzi_alt_pinyin(ch)
                    .filter(|&a| a != primary)
                    .unwrap_or_default()
                    .to_string();
                if out.syllables_lower.len() < MAX_BOUNDARY_WORDS {
                    out.syllables_lower.push(primary.to_string());
                }
                slots.push((primary.to_string(), alt));
            }
        } else {
            flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);
        }
    }
    flush_cur(&mut slots, &mut out.syllables_lower, &mut cur, &mut prev_kind);

    let mut poly_indices = Vec::new();
    for (idx, (primary, alt)) in slots.iter().enumerate() {
        out.full_lower.push_str(primary);
        if let Some(first) = primary.chars().next() {
            out.acronym_lower.push(first);
        }
        if !alt.is_empty() && poly_indices.len() < 2 {
            poly_indices.push(idx);
        }
    }

    if !poly_indices.is_empty() {
        let mask_count = 1usize << poly_indices.len();
        for mask in 1..mask_count {
            let mut alt_full = String::with_capacity(out.full_lower.len() + 4);
            let mut alt_acro = String::with_capacity(slots.len());
            for (idx, (primary, alt)) in slots.iter().enumerate() {
                let use_alt = poly_indices
                    .iter()
                    .enumerate()
                    .any(|(bit, &p_idx)| p_idx == idx && ((mask & (1 << bit)) != 0));
                let chosen = if use_alt { alt } else { primary };
                alt_full.push_str(chosen);
                if let Some(first) = chosen.chars().next() {
                    alt_acro.push(first);
                }
            }
            if !alt_full.is_empty()
                && alt_full != out.full_lower
                && !out.alt_full_lowers.contains(&alt_full)
            {
                out.alt_full_lowers.push(alt_full);
            }
            if !alt_acro.is_empty()
                && alt_acro != out.acronym_lower
                && !out.alt_acronyms_lower.contains(&alt_acro)
            {
                out.alt_acronyms_lower.push(alt_acro);
            }
        }
    }
    out
}

/// 便捷接口：为 UTF-8 名称生成完整无空格小写全拼。
pub fn build_full_pinyin(utf8_name: &str) -> String {
    build_pinyin_components(utf8_name).full_lower
}

/// 词边界前缀 DP 匹配结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WordBoundaryMatch {
    pub matched: bool,
    pub from_first_word: bool,
    pub contiguous: bool,
    pub covers_all_words: bool,
    pub full_last_word: bool,
    pub matched_words: u8,
    pub skipped_words: u8,
}

#[derive(Clone, Copy)]
struct DpCell {
    ok: bool,
    from_first: bool,
    full_last: bool,
    skipped: u8,
    matched: u8,
    last_word_idx: u8,
}

impl Default for DpCell {
    fn default() -> Self {
        Self {
            ok: false,
            from_first: false,
            full_last: false,
            skipped: 255,
            matched: 0,
            last_word_idx: 255,
        }
    }
}

fn is_better_cell(cand: DpCell, cur: DpCell) -> bool {
    if !cur.ok {
        return true;
    }
    let cand_contig = cand.skipped == 0;
    let cur_contig = cur.skipped == 0;
    if cand_contig != cur_contig {
        return cand_contig;
    }
    if cand.from_first != cur.from_first {
        return cand.from_first;
    }
    if cand.skipped != cur.skipped {
        return cand.skipped < cur.skipped;
    }
    if cand.full_last != cur.full_last {
        return cand.full_last;
    }
    if cand.matched != cur.matched {
        return cand.matched < cur.matched;
    }
    cand.last_word_idx < cur.last_word_idx
}

/// 有序词边界前缀匹配（栈上定长零堆分配 DP）。
pub fn match_word_boundary_prefix(words: &[String], compact_ascii_query: &str) -> WordBoundaryMatch {
    let mut best = WordBoundaryMatch::default();
    let w_len = words.len().min(MAX_BOUNDARY_WORDS);
    let q_bytes = compact_ascii_query.as_bytes();
    let q_len = q_bytes.len();
    if w_len == 0
        || !(2..=MAX_BOUNDARY_QUERY_LEN).contains(&q_len)
        || !compact_ascii_query.is_ascii()
    {
        return best;
    }

    let mut dp = [DpCell::default(); MAX_BOUNDARY_QUERY_LEN + 1];

    for (wi, word) in words.iter().take(w_len).enumerate() {
        let wb = word.as_bytes();
        if wb.is_empty() {
            continue;
        }
        let mut next_dp = dp;

        let max_l = wb.len().min(q_len);
        let mut lcp = 0;
        while lcp < max_l && wb[lcp] == q_bytes[lcp] {
            lcp += 1;
        }
        for (len, slot) in next_dp.iter_mut().enumerate().take(lcp + 1).skip(1) {
            let cand = DpCell {
                ok: true,
                from_first: wi == 0,
                full_last: len == wb.len(),
                skipped: 0,
                matched: 1,
                last_word_idx: wi as u8,
            };
            if is_better_cell(cand, *slot) {
                *slot = cand;
            }
        }

        for q in 1..q_len {
            let prev = dp[q];
            if !prev.ok {
                continue;
            }
            let gap = (wi as u8).saturating_sub(prev.last_word_idx + 1);
            let total_skipped = prev.skipped.saturating_add(gap).min(250);
            if (q_len <= 2 && total_skipped > 0) || total_skipped > 2 {
                continue;
            }

            let max_l2 = wb.len().min(q_len - q);
            let mut lcp2 = 0;
            while lcp2 < max_l2 && wb[lcp2] == q_bytes[q + lcp2] {
                lcp2 += 1;
            }
            for len in 1..=lcp2 {
                let cand = DpCell {
                    ok: true,
                    from_first: prev.from_first,
                    full_last: len == wb.len(),
                    skipped: total_skipped,
                    matched: prev.matched.saturating_add(1),
                    last_word_idx: wi as u8,
                };
                if is_better_cell(cand, next_dp[q + len]) {
                    next_dp[q + len] = cand;
                }
            }
        }

        dp = next_dp;
    }

    let fin = dp[q_len];
    if !fin.ok {
        return best;
    }
    best.matched = true;
    best.from_first_word = fin.from_first;
    best.contiguous = fin.skipped == 0;
    best.covers_all_words = fin.from_first && fin.skipped == 0 && fin.matched == w_len as u8;
    best.full_last_word = fin.full_last;
    best.matched_words = fin.matched;
    best.skipped_words = fin.skipped;
    best
}

/// 将词边界匹配结果映射为标准相关性评分。
#[inline]
pub const fn score_word_boundary_match(m: &WordBoundaryMatch) -> i32 {
    if !m.matched {
        return 0;
    }
    if m.covers_all_words && m.full_last_word {
        935
    } else if m.covers_all_words {
        910
    } else if m.from_first_word && m.contiguous && m.full_last_word {
        900
    } else if m.from_first_word && m.contiguous {
        875
    } else if m.contiguous && m.full_last_word {
        855
    } else if m.contiguous {
        820
    } else if m.from_first_word && m.skipped_words == 1 {
        760
    } else if m.skipped_words <= 1 {
        720
    } else {
        680
    }
}

/// 模糊子序列相关性评分（连续命中与首字符加权，非子序列返回 0）。
pub fn fuzzy_subsequence_score(candidate_lower: &str, query_lower: &str) -> i32 {
    if candidate_lower.is_empty() || query_lower.is_empty() {
        return 0;
    }
    let c_chars: Vec<char> = candidate_lower.chars().collect();
    let q_chars: Vec<char> = query_lower.chars().collect();
    if q_chars.len() > c_chars.len() {
        return 0;
    }

    let mut qi = 0usize;
    let mut consecutive = 0i32;
    let mut max_consecutive = 0i32;
    let mut first_hit_pos: Option<usize> = None;
    let mut last_hit_pos = 0usize;

    for (ci, &ch) in c_chars.iter().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if first_hit_pos.is_none() {
                first_hit_pos = Some(ci);
            }
            if qi > 0 && ci == last_hit_pos + 1 {
                consecutive += 1;
            } else {
                consecutive = 1;
            }
            if consecutive > max_consecutive {
                max_consecutive = consecutive;
            }
            last_hit_pos = ci;
            qi += 1;
        }
    }
    if qi != q_chars.len() {
        return 0;
    }

    let start = first_hit_pos.unwrap_or(0);
    let span = (last_hit_pos + 1).saturating_sub(start).max(1);
    let density_bonus = ((q_chars.len() * 120) / span) as i32;
    let start_bonus = if start == 0 { 80 } else { 0 };
    let streak_bonus = max_consecutive * 25;
    (360 + density_bonus + start_bonus + streak_bonus).min(760)
}

/// 综合中英文首字母 / 全拼 / 多音字 / 词边界 / 模糊子序列相关性评分。
pub fn score_text_relevance(target_name: &str, raw_query: &str, pinyin_enabled: bool) -> i32 {
    let q_trim = raw_query.trim();
    if target_name.is_empty() || q_trim.is_empty() {
        return 0;
    }
    let name_lower = target_name.to_lowercase();
    let q_lower = q_trim.to_lowercase();

    let mut best = 0i32;
    if name_lower == q_lower {
        return 1000;
    }
    if name_lower.starts_with(&q_lower) {
        best = best.max(960);
    } else if name_lower.contains(&q_lower) {
        best = best.max(840);
    }

    let compact_q = compact_alpha_num_lower(q_trim);
    let compact_name = compact_alpha_num_lower(target_name);
    if !compact_q.is_empty() && !compact_name.is_empty() {
        if compact_name == compact_q {
            best = best.max(980);
        } else if compact_name.starts_with(&compact_q) {
            best = best.max(940);
        } else if compact_name.contains(&compact_q) {
            best = best.max(810);
        }
    }

    // 英文/拼音首字母词边界 DP
    if !compact_q.is_empty() && compact_q.is_ascii() {
        let words = extract_boundary_words_lower(target_name);
        let wb_match = match_word_boundary_prefix(&words, &compact_q);
        best = best.max(score_word_boundary_match(&wb_match));

        let acronym = build_initials_acronym_from_words(&words);
        if acronym == compact_q {
            best = best.max(925);
        } else if acronym.starts_with(&compact_q) {
            best = best.max(885);
        }
    }

    // 汉字全拼 / 多音字 / 音节混合词边界匹配
    if pinyin_enabled && !compact_q.is_empty() && compact_q.is_ascii() {
        let py = build_pinyin_components(target_name);
        if py.has_hanzi {
            if py.full_lower == compact_q {
                best = best.max(965);
            } else if py.full_lower.starts_with(&compact_q) {
                best = best.max(915);
            } else if py.full_lower.contains(&compact_q) {
                best = best.max(795);
            }

            if py.acronym_lower == compact_q {
                best = best.max(920);
            } else if py.acronym_lower.starts_with(&compact_q) {
                best = best.max(870);
            }

            let syl_match = match_word_boundary_prefix(&py.syllables_lower, &compact_q);
            best = best.max(score_word_boundary_match(&syl_match));

            for alt_full in &py.alt_full_lowers {
                if alt_full == &compact_q {
                    best = best.max(950);
                } else if alt_full.starts_with(&compact_q) {
                    best = best.max(890);
                }
            }
            for alt_acro in &py.alt_acronyms_lower {
                if alt_acro == &compact_q {
                    best = best.max(905);
                } else if alt_acro.starts_with(&compact_q) {
                    best = best.max(855);
                }
            }
        }
    }

    if best == 0 && compact_q.chars().count() >= 2 {
        best = fuzzy_subsequence_score(&compact_name, &compact_q);
    }
    best
}
