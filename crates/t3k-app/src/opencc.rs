//! 纯 Rust 离线 OpenCC 中文简繁互转引擎 (`opencc.rs`)。
//!
//! 1:1 字节级兼容 `main:src/core/text/ChineseScriptConverter.cpp` 与仓内 `resources/opencc/t3k_opencc.bin`：
//! - 12 字节包头 (`"T3OC"` + `version=1` + `raw_size`) + `zlib` 压缩流（15 张 OpenCC 词表）；
//! - 完整支持 4 档策略：`Standard` (`standard`)、`Taiwan` (`tw`)、`TaiwanPhrases` (`tw_phrases`，如 `软件->軟體`、`内存->記憶體`)、`HongKong` (`hk`)；
//! - 词典缺失时优雅降级至 Win32 `LCMapStringEx`，同时精准回报 `used_opencc_dictionary`。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use flate2::read::ZlibDecoder;
use t3k_logging::{t3k_info, t3k_warn};

const PACK_MAGIC: &[u8; 4] = b"T3OC";
const PACK_VERSION: u32 = 1;
const TABLE_COUNT: usize = 15;
const MAX_UNCOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

#[repr(usize)]
#[derive(Debug, Clone, Copy)]
enum TableId {
    CjkCompat = 0,
    StPhrases = 1,
    StCharacters = 2,
    TsPhrases = 3,
    TsCharacters = 4,
    TwVariants = 5,
    TwVariantsPhrases = 6,
    TwVariantsRev = 7,
    TwVariantsRevPhrases = 8,
    TwPhrases = 9,
    TwPhrasesRev = 10,
    HkVariants = 11,
    HkVariantsPhrases = 12,
    HkVariantsRev = 13,
    HkVariantsRevPhrases = 14,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChineseConvertDirection {
    Auto,
    ToTraditional,
    ToSimplified,
}

impl ChineseConvertDirection {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "to_traditional" | "traditional" | "s2t" | "simplified_to_traditional" | "zh-tw"
            | "zh-hant" => Self::ToTraditional,
            "to_simplified" | "simplified" | "t2s" | "traditional_to_simplified" | "zh-cn"
            | "zh-hans" => Self::ToSimplified,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChineseConvertProfile {
    Standard,
    Taiwan,
    TaiwanPhrases,
    HongKong,
}

impl ChineseConvertProfile {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tw" | "taiwan" | "s2tw" => Self::Taiwan,
            "tw_phrases" | "twp" | "s2twp" | "taiwan_phrases" => Self::TaiwanPhrases,
            "hk" | "hongkong" | "s2hk" => Self::HongKong,
            _ => Self::Standard,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Taiwan => "tw",
            Self::TaiwanPhrases => "tw_phrases",
            Self::HongKong => "hk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChineseScriptKind {
    Unknown,
    Simplified,
    Traditional,
    Mixed,
}

impl ChineseScriptKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Simplified => "simplified",
            Self::Traditional => "traditional",
            Self::Mixed => "mixed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChineseConvertResult {
    pub text: String,
    pub detected_source: ChineseScriptKind,
    pub target_script: ChineseScriptKind,
    pub to_traditional: bool,
    pub changed_chars: usize,
    pub changed: bool,
    pub used_opencc_dictionary: bool,
    pub profile: ChineseConvertProfile,
}

#[derive(Clone, Copy)]
struct DictEntry {
    key_offset: u32,
    key_len: u16,
    val_offset: u32,
    val_len: u16,
}

#[derive(Default)]
struct DictTable {
    pool: Vec<char>,
    buckets: HashMap<char, Vec<DictEntry>>,
}

impl DictTable {
    fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }

    fn match_longest_at(&self, text: &[char], pos: usize) -> Option<&DictEntry> {
        let first = *text.get(pos)?;
        let entries = self.buckets.get(&first)?;
        let remaining = text.len() - pos;
        for entry in entries {
            let klen = entry.key_len as usize;
            if klen > remaining {
                continue;
            }
            if klen == 1 {
                return Some(entry);
            }
            let start = entry.key_offset as usize;
            if text[pos..pos + klen] == self.pool[start..start + klen] {
                return Some(entry);
            }
        }
        None
    }
}

struct OpenCcPack {
    loaded: bool,
    tables: [DictTable; TABLE_COUNT],
}

impl Default for OpenCcPack {
    fn default() -> Self {
        Self {
            loaded: false,
            tables: std::array::from_fn(|_| DictTable::default()),
        }
    }
}

fn is_han_char(c: char) -> bool {
    let cp = c as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2EBF0).contains(&cp)
        || (0x30000..=0x323AF).contains(&cp)
}

pub fn contains_han_characters(input: &str) -> bool {
    input.chars().any(is_han_char)
}

fn find_pack_file_path() -> Option<PathBuf> {
    let rel = Path::new("resources").join("opencc").join("t3k_opencc.bin");
    if let Ok(exe) = std::env::current_exe()
        && let Some(mut cur) = exe.parent().map(Path::to_path_buf)
    {
        for _ in 0..6 {
            let cand = cur.join(&rel);
            if cand.is_file() {
                return Some(cand);
            }
            if !cur.pop() {
                break;
            }
        }
    }
    if let Ok(mut cur) = std::env::current_dir() {
        for _ in 0..5 {
            let cand = cur.join(&rel);
            if cand.is_file() {
                return Some(cand);
            }
            if !cur.pop() {
                break;
            }
        }
    }
    None
}

fn read_u16_le(buf: &[u8], pos: usize) -> Option<u16> {
    let s = buf.get(pos..pos + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], pos: usize) -> Option<u32> {
    let s = buf.get(pos..pos + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn load_pack_from_bytes(compressed: &[u8]) -> Option<OpenCcPack> {
    if compressed.len() < 16 || &compressed[0..4] != PACK_MAGIC {
        return None;
    }
    let version = read_u32_le(compressed, 4)?;
    let raw_size = read_u32_le(compressed, 8)? as usize;
    if version != PACK_VERSION || !(2..=MAX_UNCOMPRESSED_BYTES).contains(&raw_size) {
        return None;
    }

    let mut decoder = ZlibDecoder::new(&compressed[12..]);
    let mut raw = Vec::with_capacity(raw_size);
    decoder.read_to_end(&mut raw).ok()?;
    if raw.len() != raw_size {
        return None;
    }

    let mut pos = 0usize;
    let table_count = read_u16_le(&raw, pos)? as usize;
    pos += 2;

    let mut pack = OpenCcPack::default();
    for _ in 0..table_count {
        if pos + 5 > raw.len() {
            return None;
        }
        let table_id = raw[pos] as usize;
        let entry_count = read_u32_le(&raw, pos + 1)? as usize;
        pos += 5;

        for _ in 0..entry_count {
            if pos + 4 > raw.len() {
                return None;
            }
            let klen_bytes = read_u16_le(&raw, pos)? as usize;
            let vlen_bytes = read_u16_le(&raw, pos + 2)? as usize;
            pos += 4;
            if pos + klen_bytes + vlen_bytes > raw.len() {
                return None;
            }
            if let Some(table) = pack.tables.get_mut(table_id)
                && klen_bytes > 0
            {
                let k_str = String::from_utf8_lossy(&raw[pos..pos + klen_bytes]);
                let v_str =
                    String::from_utf8_lossy(&raw[pos + klen_bytes..pos + klen_bytes + vlen_bytes]);
                let k_chars: Vec<char> = k_str.chars().collect();
                let v_chars: Vec<char> = v_str.chars().collect();
                if !k_chars.is_empty() && k_chars.len() <= u16::MAX as usize && v_chars.len() <= u16::MAX as usize
                {
                    let key_offset = table.pool.len() as u32;
                    let key_len = k_chars.len() as u16;
                    let first_ch = k_chars[0];
                    table.pool.extend_from_slice(&k_chars);
                    let val_offset = table.pool.len() as u32;
                    let val_len = v_chars.len() as u16;
                    table.pool.extend_from_slice(&v_chars);
                    table.buckets.entry(first_ch).or_default().push(DictEntry {
                        key_offset,
                        key_len,
                        val_offset,
                        val_len,
                    });
                }
            }
            pos += klen_bytes + vlen_bytes;
        }

        if let Some(table) = pack.tables.get_mut(table_id) {
            for entries in table.buckets.values_mut() {
                entries.sort_by_key(|a| std::cmp::Reverse(a.key_len));
            }
        }
    }

    pack.loaded = !pack.tables[TableId::StCharacters as usize].is_empty()
        && !pack.tables[TableId::TsCharacters as usize].is_empty();
    pack.loaded.then_some(pack)
}

fn get_pack() -> &'static OpenCcPack {
    static PACK: OnceLock<OpenCcPack> = OnceLock::new();
    PACK.get_or_init(|| {
        let Some(path) = find_pack_file_path() else {
            t3k_warn!("[OpenCC] 未找到 resources/opencc/t3k_opencc.bin，降级至 Win32 LCMapStringEx");
            return OpenCcPack::default();
        };
        match std::fs::read(&path).ok().and_then(|b| load_pack_from_bytes(&b)) {
            Some(pack) => {
                t3k_info!("[OpenCC] 已加载离线词典包: {}", path.display());
                pack
            }
            None => {
                t3k_warn!("[OpenCC] 词典包解析失败 ({}), 降级至 LCMapStringEx", path.display());
                OpenCcPack::default()
            }
        }
    })
}

fn apply_stage(input: &[char], pack: &OpenCcPack, table_ids: &[TableId]) -> Vec<char> {
    let mut out = Vec::with_capacity(input.len());
    let mut pos = 0usize;
    while pos < input.len() {
        let mut best: Option<(&DictTable, &DictEntry)> = None;
        for &tid in table_ids {
            let table = &pack.tables[tid as usize];
            if let Some(hit) = table.match_longest_at(input, pos)
                && best.is_none_or(|(_, prev)| hit.key_len > prev.key_len)
            {
                best = Some((table, hit));
            }
        }
        if let Some((table, entry)) = best {
            let start = entry.val_offset as usize;
            let end = start + entry.val_len as usize;
            out.extend_from_slice(&table.pool[start..end]);
            pos += entry.key_len as usize;
        } else {
            out.push(input[pos]);
            pos += 1;
        }
    }
    out
}

fn run_opencc_pipeline(
    input: &[char],
    pack: &OpenCcPack,
    to_traditional: bool,
    profile: ChineseConvertProfile,
) -> Vec<char> {
    let mut cur = apply_stage(input, pack, &[TableId::CjkCompat]);
    if to_traditional {
        cur = apply_stage(&cur, pack, &[TableId::StPhrases, TableId::StCharacters]);
        match profile {
            ChineseConvertProfile::Taiwan => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[TableId::TwVariantsPhrases, TableId::TwVariants],
                );
            }
            ChineseConvertProfile::TaiwanPhrases => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[
                        TableId::TwPhrases,
                        TableId::TwVariantsPhrases,
                        TableId::TwVariants,
                    ],
                );
            }
            ChineseConvertProfile::HongKong => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[TableId::HkVariantsPhrases, TableId::HkVariants],
                );
            }
            ChineseConvertProfile::Standard => {}
        }
    } else {
        match profile {
            ChineseConvertProfile::Taiwan => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[TableId::TwVariantsRevPhrases, TableId::TwVariantsRev],
                );
            }
            ChineseConvertProfile::TaiwanPhrases => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[
                        TableId::TwPhrasesRev,
                        TableId::TwVariantsRevPhrases,
                        TableId::TwVariantsRev,
                    ],
                );
            }
            ChineseConvertProfile::HongKong => {
                cur = apply_stage(
                    &cur,
                    pack,
                    &[TableId::HkVariantsRevPhrases, TableId::HkVariantsRev],
                );
            }
            ChineseConvertProfile::Standard => {}
        }
        cur = apply_stage(&cur, pack, &[TableId::TsPhrases, TableId::TsCharacters]);
    }
    cur
}

fn count_char_diffs(a: &[char], b: &[char]) -> usize {
    let min_len = a.len().min(b.len());
    let mut diffs = a.len().abs_diff(b.len());
    for i in 0..min_len {
        if a[i] != b[i] {
            diffs += 1;
        }
    }
    diffs
}

fn first_distinct_prefers_traditional(src: &[char], to_trad: &[char], to_simp: &[char]) -> bool {
    let n = src.len().min(to_trad.len()).min(to_simp.len());
    for i in 0..n {
        let trad_changed = to_trad[i] != src[i];
        let simp_changed = to_simp[i] != src[i];
        if trad_changed != simp_changed {
            return trad_changed;
        }
    }
    true
}

/// 离线中文简繁互转统一入口（优先 OpenCC 离线词典包，缺失时降级 Win32 `LCMapStringEx`）。
pub fn convert_chinese_script(
    input: &str,
    direction: ChineseConvertDirection,
    profile: ChineseConvertProfile,
) -> ChineseConvertResult {
    let pack = get_pack();
    let used_dict = pack.loaded;
    if input.is_empty() || !contains_han_characters(input) {
        return ChineseConvertResult {
            text: input.to_string(),
            detected_source: ChineseScriptKind::Unknown,
            target_script: ChineseScriptKind::Unknown,
            to_traditional: direction == ChineseConvertDirection::ToTraditional,
            changed_chars: 0,
            changed: false,
            used_opencc_dictionary: used_dict,
            profile,
        };
    }

    let src: Vec<char> = input.chars().collect();
    let run_dir = |to_trad: bool| -> Vec<char> {
        if pack.loaded {
            run_opencc_pipeline(&src, pack, to_trad, profile)
        } else {
            crate::input_exec::convert_chinese_script_win32(input, to_trad)
                .chars()
                .collect()
        }
    };

    if direction == ChineseConvertDirection::Auto {
        let to_trad = run_dir(true);
        let to_simp = run_dir(false);
        let diff_trad = count_char_diffs(&src, &to_trad);
        let diff_simp = count_char_diffs(&src, &to_simp);
        if diff_trad == 0 && diff_simp == 0 {
            return ChineseConvertResult {
                text: input.to_string(),
                detected_source: ChineseScriptKind::Unknown,
                target_script: ChineseScriptKind::Unknown,
                to_traditional: true,
                changed_chars: 0,
                changed: false,
                used_opencc_dictionary: used_dict,
                profile,
            };
        }
        let (detected, choose_trad) = if diff_trad > diff_simp {
            (ChineseScriptKind::Simplified, true)
        } else if diff_simp > diff_trad {
            (ChineseScriptKind::Traditional, false)
        } else {
            (
                ChineseScriptKind::Mixed,
                first_distinct_prefers_traditional(&src, &to_trad, &to_simp),
            )
        };
        let chosen = if choose_trad { to_trad } else { to_simp };
        let changed_chars = if choose_trad { diff_trad } else { diff_simp };
        let text: String = chosen.iter().collect();
        let changed = text != input;
        return ChineseConvertResult {
            text,
            detected_source: detected,
            target_script: if choose_trad {
                ChineseScriptKind::Traditional
            } else {
                ChineseScriptKind::Simplified
            },
            to_traditional: choose_trad,
            changed_chars,
            changed,
            used_opencc_dictionary: used_dict,
            profile,
        };
    }

    let to_trad = direction == ChineseConvertDirection::ToTraditional;
    let out = run_dir(to_trad);
    let changed_chars = count_char_diffs(&src, &out);
    let text: String = out.iter().collect();
    let changed = text != input;
    let target_script = if to_trad {
        ChineseScriptKind::Traditional
    } else {
        ChineseScriptKind::Simplified
    };
    let detected_source = if changed {
        if to_trad {
            ChineseScriptKind::Simplified
        } else {
            ChineseScriptKind::Traditional
        }
    } else {
        target_script
    };
    ChineseConvertResult {
        text,
        detected_source,
        target_script,
        to_traditional: to_trad,
        changed_chars,
        changed,
        used_opencc_dictionary: used_dict,
        profile,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencc_converts_simplified_traditional_and_taiwan_phrases_with_real_pack() {
        let res = convert_chinese_script(
            "软件开发和内存管理",
            ChineseConvertDirection::ToTraditional,
            ChineseConvertProfile::TaiwanPhrases,
        );
        assert!(res.changed);
        if res.used_opencc_dictionary {
            assert_eq!(res.text, "軟體開發和記憶體管理");
        } else {
            assert!(res.text.contains('軟'));
        }

        let auto_back = convert_chinese_script(
            &res.text,
            ChineseConvertDirection::Auto,
            ChineseConvertProfile::TaiwanPhrases,
        );
        assert!(!auto_back.to_traditional);
        assert!(auto_back.changed);
        if auto_back.used_opencc_dictionary {
            assert_eq!(auto_back.text, "软件开发和内存管理");
        }
    }
}
