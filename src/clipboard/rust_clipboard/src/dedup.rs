// ─────────────────────────────────────────────────────────────────────────────
// dedup.rs — 剪贴板文本归一化指纹与上游短时间窗二次清洗合并引擎 (Issue #374)
//
// 核心分层设计 (MECE):
//   1. 第 1 层（全历史归一化内容指纹）:
//      剥离零宽不可见字符/BOM、统一 \r\n -> \n 并忽略首尾空白参与指纹计算（同时 100% 保留原始粘贴文本），
//      消除肉眼一致但尾部多空格/换行的重复记录（如 "QWjj " vs "QWjj"）。
//   2. 第 2 层（短时间窗同源清洗合并, <= 650ms，仅作用于未置顶最新条目）:
//      拦截 Quicker / AutoHotkey / 划词翻译等上游工具「模拟 Ctrl+C 抓原文 -> 清洗/去空行/去软回车/trim -> 写回」
//      引发的两段式重复条目（兼容跨进程如 chrome.exe -> Quicker.exe），同时精准覆盖偶发丢 1~2 首尾字符场景，
//      且对无关短文本与已置顶条目实施 0% 误伤护栏。
// ─────────────────────────────────────────────────────────────────────────────

/// 短时间窗二次清洗合并阈值（毫秒）：覆盖 Quicker/AHK 150~400ms 的二段清洗写回并留出调度抖动余量
pub const RAPID_REWRITE_MERGE_WINDOW_MS: u64 = 650;

/// 模糊子串/首尾微调合并（跨进程允许）所需的较短文本最小有效字符数
pub const FUZZY_SUBSTRING_MIN_SHORTER_CHARS: usize = 6;

/// 同进程极短文本（如短词/代码标识符）首尾增删微调的最小较短字符数
pub const FUZZY_SAME_APP_MIN_SHORTER_CHARS: usize = 4;

/// 模糊子串合并允许的首尾绝对字符差上限（覆盖偶发丢首字/增删首尾标点）
pub const FUZZY_MAX_EDGE_CHAR_DIFF: usize = 2;

/// 模糊子串合并要求较短文本至少占较长文本的比例（85%）
pub const FUZZY_MIN_OVERLAP_PERCENT: usize = 85;

#[inline]
fn is_ignorable_invisible_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
    )
}

#[inline]
fn is_cleanup_whitespace(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\u{00A0}' | '\u{3000}')
}

/// 第 1 层全历史指纹归一化：
/// - 统一 `\r\n` / `\r` 为 `\n`
/// - 剔除零宽字符与 BOM（`\u{FEFF}`/`\u{200B}` 等）
/// - 裁剪首尾空白（仅影响去重指纹，存储与回贴仍完整保留最新一次复制的原始文本）
pub fn normalize_text_for_fingerprint(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_ignorable_invisible_char(ch) {
            continue;
        }
        if ch == '\r' {
            if matches!(chars.peek(), Some('\n')) {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim();
    if trimmed.len() == out.len() {
        out
    } else {
        trimmed.to_string()
    }
}

/// 第 2 层清洗等价归一化：
/// 将全部连续空白（空格、Tab、全角空格、软回车、空行、`\r\n`）折叠为单个 ASCII 空格并裁剪首尾，
/// 用于识别「去空行 / trim / 去软回车 / 换行合并」产生的同源二次写回。
pub fn normalize_text_for_cleanup_equivalence(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if is_ignorable_invisible_char(ch) {
            continue;
        }
        if is_cleanup_whitespace(ch) {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// 移除全部空白（用于判断上游把硬回车/软回车彻底拼接成无空格连续中文句子的清洗场景）
fn strip_all_whitespace(normalized_cleanup: &str) -> String {
    normalized_cleanup
        .chars()
        .filter(|&c| !is_cleanup_whitespace(c))
        .collect()
}

fn is_same_source_app(a: &str, b: &str) -> bool {
    let ta = a.trim();
    let tb = b.trim();
    !ta.is_empty() && ta.eq_ignore_ascii_case(tb)
}

/// 判定新写入纯文本是否属于对前一条未置顶记录的「短时间窗上游清洗/二段写回」（应就地合并替换，只留 1 条）
pub fn should_coalesce_rapid_text_rewrite(
    prev_text: &str,
    prev_source_app: &str,
    prev_updated_ms: u64,
    prev_pinned: bool,
    new_text: &str,
    new_source_app: &str,
    now_ms: u64,
) -> bool {
    if prev_pinned {
        return false;
    }
    if now_ms < prev_updated_ms {
        return false;
    }
    if now_ms.saturating_sub(prev_updated_ms) > RAPID_REWRITE_MERGE_WINDOW_MS {
        return false;
    }

    let prev_clean = normalize_text_for_cleanup_equivalence(prev_text);
    let new_clean = normalize_text_for_cleanup_equivalence(new_text);
    if prev_clean.is_empty() || new_clean.is_empty() {
        return false;
    }

    // 规则 A：空白/空行/软回车清洗后完全等价（支持跨进程，如 chrome.exe Ctrl+C -> Quicker.exe 清洗写回）
    if prev_clean == new_clean {
        return true;
    }

    // 规则 A2：中文/无空格软回车直接拼接（如 "第一行\n第二行" -> "第一行第二行"）
    let prev_compact = strip_all_whitespace(&prev_clean);
    let new_compact = strip_all_whitespace(&new_clean);
    if !prev_compact.is_empty() && prev_compact == new_compact {
        return true;
    }

    // 规则 B：首尾差 1~2 字或高重合度前缀/后缀/子串清洗（覆盖 Quicker 划词丢首字、首尾加减引号/空格等）
    let (short_s, long_s) = if prev_compact.chars().count() <= new_compact.chars().count() {
        (prev_compact.as_str(), new_compact.as_str())
    } else {
        (new_compact.as_str(), prev_compact.as_str())
    };
    let short_chars = short_s.chars().count();
    let long_chars = long_s.chars().count();
    if short_chars == 0 || long_chars == 0 {
        return false;
    }
    let char_diff = long_chars.saturating_sub(short_chars);

    // 情况 B1：同一来源进程下的短文本首尾增删微调（差 1~2 字，含成对引号/括号清洗）
    if is_same_source_app(prev_source_app, new_source_app)
        && short_chars >= FUZZY_SAME_APP_MIN_SHORTER_CHARS
        && char_diff <= FUZZY_MAX_EDGE_CHAR_DIFF
        && long_s.contains(short_s)
    {
        return true;
    }

    // 情况 B2：常规句段（>= 6 字符）子串包含且差异极小（<= 2 字符或重合率 >= 85%），允许跨进程合并
    if short_chars >= FUZZY_SUBSTRING_MIN_SHORTER_CHARS
        && long_s.contains(short_s)
        && (char_diff <= FUZZY_MAX_EDGE_CHAR_DIFF
            || short_chars.saturating_mul(100) >= long_chars.saturating_mul(FUZZY_MIN_OVERLAP_PERCENT))
    {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{compute_text_content_hash, ClipKind};
    use crate::store::ClipboardStore;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "t3k_clip_dedup_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn fingerprint_normalizes_edge_whitespace_newlines_and_bom() {
        let h_base = compute_text_content_hash(ClipKind::Text, "QWjj");
        assert_eq!(h_base, compute_text_content_hash(ClipKind::Text, "QWjj "));
        assert_eq!(h_base, compute_text_content_hash(ClipKind::Text, "  QWjj\r\n"));
        assert_eq!(h_base, compute_text_content_hash(ClipKind::Text, "\u{FEFF}QWjj\u{200B}"));
        assert_ne!(h_base, compute_text_content_hash(ClipKind::Text, "ffj"));
    }

    #[test]
    fn rapid_rewrite_merges_quicker_cleanup_and_missing_first_char_even_cross_app() {
        // 1. 跨进程去空行 + 去软回车（chrome.exe Ctrl+C -> 220ms 后 Quicker.exe 清洗写回）
        assert!(should_coalesce_rapid_text_rewrite(
            "第一行内容\r\n\r\n第二行内容  ",
            "chrome.exe",
            10_000,
            false,
            "第一行内容第二行内容",
            "Quicker.exe",
            10_220,
        ));

        // 2. Issue #374 真实反馈案例：218ms 后清洗版少了首字「我」
        assert!(should_coalesce_rapid_text_rewrite(
            "我们的行为受两种相反的动因影响",
            "Quicker.exe",
            20_000,
            false,
            "们的行为受两种相反的动因影响",
            "Quicker.exe",
            20_218,
        ));

        // 3. 同进程短文本去首尾空白/标点
        assert!(should_coalesce_rapid_text_rewrite(
            "「QWjj」",
            "Quicker.exe",
            30_000,
            false,
            "QWjj",
            "Quicker.exe",
            30_180,
        ));
    }

    #[test]
    fn rapid_rewrite_never_merges_unrelated_expired_or_pinned_items() {
        // 超过 650ms 窗口绝不合并
        assert!(!should_coalesce_rapid_text_rewrite(
            "我们的行为受两种相反的动因影响",
            "Quicker.exe",
            10_000,
            false,
            "们的行为受两种相反的动因影响",
            "Quicker.exe",
            10_900,
        ));

        // 600ms 内快速复制两段无关短文本绝不误合并
        assert!(!should_coalesce_rapid_text_rewrite(
            "订单A-2026",
            "chrome.exe",
            10_000,
            false,
            "订单B-2026",
            "chrome.exe",
            10_200,
        ));

        // 极短子串与长句绝不误合并
        assert!(!should_coalesce_rapid_text_rewrite(
            "ab",
            "Quicker.exe",
            10_000,
            false,
            "abcdefghijklmno",
            "Quicker.exe",
            10_150,
        ));

        // 已置顶条目绝不被短窗合并篡改
        assert!(!should_coalesce_rapid_text_rewrite(
            "我们的行为受两种相反的动因影响",
            "Quicker.exe",
            10_000,
            true,
            "们的行为受两种相反的动因影响",
            "Quicker.exe",
            10_150,
        ));
    }

    #[test]
    fn store_end_to_end_dedups_edge_whitespace_and_quicker_double_write_and_respects_toggle() {
        let dir = make_temp_dir("e2e");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

        // 1. 首尾空白差异 ("QWjj " -> "QWjj") 命中第 1 层指纹去重，仅留 1 条且保留最新干净文本
        let id1 = store.add_item(0, "QWjj ", "", 0, 0, "", "Quicker.exe", 5, 100, 30, "", "");
        let id2 = store.add_item(0, "QWjj", "", 0, 0, "", "Quicker.exe", 4, 100, 30, "", "");
        assert_eq!(id1, id2);
        let item_json = store.get_item_json(id1).expect("merged item must exist");
        assert!(item_json.contains("\"text\":\"QWjj\""));
        assert!(item_json.contains("\"copyCount\":2"));

        // 2. 紧接两条 Quicker 清洗（含丢首字场景）命中第 2 层短窗合并，仅留 1 条
        let id3 = store.add_item(
            0,
            "我们的行为受两种相反的动因影响",
            "",
            0,
            0,
            "",
            "chrome.exe",
            42,
            100,
            30,
            "",
            "",
        );
        let id4 = store.add_item(
            0,
            "们的行为受两种相反的动因影响",
            "",
            0,
            0,
            "",
            "Quicker.exe",
            39,
            100,
            30,
            "",
            "",
        );
        assert_eq!(id3, id4);

        let all_json = store.query_json("", "all", "", 50, 0);
        assert!(all_json.contains("\"total\":2"), "unexpected total in {}", all_json);

        // 3. 关闭去重开关后，两层去重均彻底停用，每次复制完整留痕
        store.set_dedup_enabled(false);
        let id5 = store.add_item(0, "keep_both ", "", 0, 0, "", "Quicker.exe", 10, 100, 30, "", "");
        let id6 = store.add_item(0, "keep_both", "", 0, 0, "", "Quicker.exe", 9, 100, 30, "", "");
        assert_ne!(id5, id6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reverse_touch_batch_preserves_original_relative_order_at_top() {
        // Discussion #226 防回退：批量粘贴开启 promoteOnPaste 时按逆序调用 touch_item(id, 0)，
        // 即使全部落在同一微秒内，单调 updated_ms 也必须保证批量选中条目浮顶后保持原有相对顺序！
        let dir = make_temp_dir("batch_promote_reverse_order");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

        let id_a = store.add_item(0, "Alpha", "", 0, 0, "", "edge.exe", 0, 50, 30, "", "");
        let id_b = store.add_item(0, "Bravo", "", 0, 0, "", "edge.exe", 0, 50, 30, "", "");
        let id_c = store.add_item(0, "Charlie", "", 0, 0, "", "edge.exe", 0, 50, 30, "", "");
        let id_d = store.add_item(0, "Delta", "", 0, 0, "", "edge.exe", 0, 50, 30, "", "");
        let id_e = store.add_item(0, "Echo", "", 0, 0, "", "edge.exe", 0, 50, 30, "", "");

        let selected_in_order = [id_a, id_c, id_e];
        for &id in selected_in_order.iter().rev() {
            assert!(store.touch_item(id, 0), "touch_item({}) should succeed", id);
        }

        let q = store.query_json("", "all", "", 10, 0);
        let parsed = crate::model::parse_json(&q).unwrap();
        let items = parsed.get("items").and_then(|v| v.as_array()).unwrap();
        let got_ids: Vec<u64> = items
            .iter()
            .filter_map(|it| it.get("id").and_then(|v| v.as_u64()))
            .collect();
        assert_eq!(got_ids, vec![id_a, id_c, id_e, id_d, id_b]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
