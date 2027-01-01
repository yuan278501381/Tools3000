//! 全文内容搜索领域策略（SSOT）：三层快慢车道、HeavyFormatBulkhead 舱壁、
//! SlowFileCircuitBreaker 毒丸熔断器、渐进计划缓存与 4 档内容相关性评分。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::query::expression::{SearchExpression, SearchFilterType};
use crate::win_utils::{monotonic_tick_ms, normalize_path_key};

pub const LARGE_STRUCTURED_DOC_BYTES: u64 = 4 * 1024 * 1024;
pub const DEFAULT_FAST_LANE_STRICT_LEAD_COUNT: usize = 4_096;
pub const DEFAULT_STRUCTURED_HEAVY_STRIDE: usize = 32;
pub const DEFAULT_COM_HEAVY_DEFER_HORIZON: usize = 16_384;
pub const DEFAULT_COM_HEAVY_STRIDE: usize = 64;
pub const SLOW_FILE_TRIP_THRESHOLD_MS: u64 = 1_000;
pub const SLOW_FILE_NEGATIVE_CACHE_TTL_MS: u64 = 10 * 60 * 1000;
pub const SLOW_FILE_NEGATIVE_CACHE_MAX_ENTRIES: usize = 2_048;

/// 唯一登记的 COM IFilter 扩展名真值表（15 个；`.eml` 已彻底解绑 COM，走纯内存 PlainText）。
pub const WINDOWS_IFILTER_EXTENSIONS: [&str; 15] = [
    "doc", "dot", "xls", "xlt", "ppt", "pot", "wps", "wpt", "et", "ett", "dps", "dpt", "msg",
    "chm", "one",
];

/// 额外归入高危重型调度档位的二进制/富文本扩展名。
pub const EXTRA_HIGH_RISK_HEAVY_EXTENSIONS: [&str; 2] = ["xlsb", "rtf"];

/// 纯内存 ZipXml 流式可高频取消的现代文档扩展名（含 `.ofd`/`.xps`/`.cdr`）。
pub const PURE_MEMORY_ZIP_XML_EXTENSIONS: [&str; 17] = [
    "docx", "docm", "dotx", "xlsx", "xlsm", "xltx", "pptx", "pptm", "potx", "odt", "ods", "odp",
    "epub", "xmind", "ofd", "xps", "cdr",
];

/// 其余重型二进制/矢量/版式文档扩展名。
pub const OTHER_HEAVY_CONTENT_EXTENSIONS: [&str; 8] = [
    "pdf", "ofd", "xps", "psd", "psb", "ai", "dxf", "cdr",
];

/// 现代 OOXML 容器扩展名（若磁盘头为 OLE2 魔数即加密伪装，0 COM 直接跳过）。
pub const MODERN_OOXML_CONTAINER_EXTENSIONS: [&str; 9] = [
    "docx", "docm", "dotx", "xlsx", "xlsm", "xltx", "pptx", "pptm", "potx",
];

pub fn normalize_extension(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('.')
        .trim()
        .to_ascii_lowercase()
}

pub fn extract_extension_lower(path_or_name: &str) -> String {
    let leaf = match path_or_name.rfind(['\\', '/']) {
        Some(pos) => &path_or_name[pos + 1..],
        None => path_or_name,
    };
    match leaf.rfind('.') {
        Some(dot) if dot + 1 < leaf.len() => normalize_extension(&leaf[dot + 1..]),
        _ => String::new(),
    }
}

pub fn is_windows_ifilter_extension(ext: &str) -> bool {
    let norm = normalize_extension(ext);
    WINDOWS_IFILTER_EXTENSIONS.contains(&norm.as_str())
}

pub fn is_high_risk_com_ifilter_extension(ext: &str) -> bool {
    let norm = normalize_extension(ext);
    WINDOWS_IFILTER_EXTENSIONS.contains(&norm.as_str())
        || EXTRA_HIGH_RISK_HEAVY_EXTENSIONS.contains(&norm.as_str())
}

pub fn is_pure_memory_zip_xml_extension(ext: &str) -> bool {
    let norm = normalize_extension(ext);
    PURE_MEMORY_ZIP_XML_EXTENSIONS.contains(&norm.as_str())
}

pub fn is_modern_ooxml_container_extension(ext: &str) -> bool {
    let norm = normalize_extension(ext);
    MODERN_OOXML_CONTAINER_EXTENSIONS.contains(&norm.as_str())
}

pub fn is_heavy_content_extension(ext: &str) -> bool {
    let norm = normalize_extension(ext);
    is_high_risk_com_ifilter_extension(&norm)
        || is_pure_memory_zip_xml_extension(&norm)
        || OTHER_HEAVY_CONTENT_EXTENSIONS.contains(&norm.as_str())
}

/// 三层快慢分级车道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentCandidateLane {
    FastText,
    StructuredDoc,
    HeavyComOrPdf,
}

pub fn classify_content_candidate_lane(
    file_name_or_path: &str,
    file_size: u64,
    is_heavy_format: bool,
) -> ContentCandidateLane {
    if !is_heavy_format {
        return ContentCandidateLane::FastText;
    }
    let ext = extract_extension_lower(file_name_or_path);
    if !ext.is_empty()
        && !is_high_risk_com_ifilter_extension(&ext)
        && is_pure_memory_zip_xml_extension(&ext)
        && file_size <= LARGE_STRUCTURED_DOC_BYTES
    {
        ContentCandidateLane::StructuredDoc
    } else {
        ContentCandidateLane::HeavyComOrPdf
    }
}

/// 判定查询是否显式仅针对重型文档扩展名（例如 `ext:pdf`、`*.docx`）。
pub fn query_explicitly_targets_heavy_format(file_filter_expr: &SearchExpression) -> bool {
    if file_filter_expr.is_empty() {
        return false;
    }
    for group in file_filter_expr.or_groups() {
        for clause in &group.clauses {
            if clause.is_negated {
                continue;
            }
            if clause.filter_type == SearchFilterType::Extension && !clause.ext_list.is_empty() {
                if clause.ext_list.iter().all(|ext| is_heavy_content_extension(ext)) {
                    return true;
                }
            } else if matches!(
                clause.filter_type,
                SearchFilterType::None | SearchFilterType::EndsWith | SearchFilterType::Exact
            ) && let Some(dot) = clause.pattern.rfind('.')
                && dot + 1 < clause.pattern.len()
            {
                let tail = &clause.pattern[dot + 1..];
                if !tail.contains(['*', '?']) && is_heavy_content_extension(tail) {
                    return true;
                }
            }
        }
    }
    false
}

/// 计算同一切片内允许同时进入重型提取的最大并发数（严格 1~2 路）。
pub const fn compute_heavy_bulkhead_limit(total_workers: usize) -> usize {
    if total_workers <= 3 { 1 } else { 2 }
}

/// 重型格式 Bulkhead 舱壁并发闸门。
pub struct HeavyFormatBulkhead {
    max_concurrent: usize,
    active: Mutex<usize>,
    cv: Condvar,
    active_atomic: AtomicUsize,
    peak_atomic: AtomicUsize,
}

pub struct BulkheadPermit<'a> {
    owner: &'a HeavyFormatBulkhead,
}

impl Drop for BulkheadPermit<'_> {
    fn drop(&mut self) {
        self.owner.release_one();
    }
}

impl HeavyFormatBulkhead {
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: max_concurrent.max(1),
            active: Mutex::new(0),
            cv: Condvar::new(),
            active_atomic: AtomicUsize::new(0),
            peak_atomic: AtomicUsize::new(0),
        }
    }

    pub fn try_acquire(&self) -> Option<BulkheadPermit<'_>> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= self.max_concurrent {
            return None;
        }
        *active += 1;
        let cur = *active;
        self.active_atomic.store(cur, Ordering::Release);
        self.peak_atomic.fetch_max(cur, Ordering::AcqRel);
        Some(BulkheadPermit { owner: self })
    }

    pub fn acquire_or_stop<F>(&self, should_stop: F) -> Option<BulkheadPermit<'_>>
    where
        F: Fn() -> bool,
    {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= self.max_concurrent {
            if should_stop() {
                return None;
            }
            let (guard, _) = self
                .cv
                .wait_timeout(active, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner());
            active = guard;
        }
        if should_stop() {
            return None;
        }
        *active += 1;
        let cur = *active;
        self.active_atomic.store(cur, Ordering::Release);
        self.peak_atomic.fetch_max(cur, Ordering::AcqRel);
        Some(BulkheadPermit { owner: self })
    }

    pub fn active_count(&self) -> usize {
        self.active_atomic.load(Ordering::Acquire)
    }

    pub fn peak_active_count(&self) -> usize {
        self.peak_atomic.load(Ordering::Acquire)
    }

    fn release_one(&self) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active > 0 {
            *active -= 1;
            self.active_atomic.store(*active, Ordering::Release);
        }
        self.cv.notify_one();
    }
}

/// 跨切片重型延后队列（保证 Bulkhead 让行下 100% 零漏扫）。
#[derive(Default)]
pub struct DeferredHeavyIndexQueue {
    queue: Mutex<VecDeque<usize>>,
    approx_size: AtomicUsize,
}

impl DeferredHeavyIndexQueue {
    pub fn push(&self, idx: usize) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(idx);
        self.approx_size.store(q.len(), Ordering::Release);
    }

    pub fn try_pop(&self) -> Option<usize> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let val = q.pop_front()?;
        self.approx_size.store(q.len(), Ordering::Release);
        Some(val)
    }

    pub fn approx_size(&self) -> usize {
        self.approx_size.load(Ordering::Acquire)
    }

    pub fn snapshot_set(&self) -> HashSet<usize> {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect()
    }
}

/// 毒丸慢文件有界 LRU 负缓存熔断器（`path + file_size + last_write_time + TTL`）。
pub struct SlowFileCircuitBreaker {
    max_entries: usize,
    ttl_ms: u64,
    inner: Mutex<BreakerInner>,
    approx_count: AtomicUsize,
}

#[derive(Default)]
struct BreakerInner {
    map: HashMap<String, SlowFileEntry>,
    lru: VecDeque<String>,
}

#[derive(Debug, Clone)]
struct SlowFileEntry {
    file_size: u64,
    last_write_time: u64,
    recorded_at_ms: u64,
    expires_at_ms: u64,
    #[allow(dead_code)]
    last_elapsed_ms: u64,
}

impl Default for SlowFileCircuitBreaker {
    fn default() -> Self {
        Self::new(
            SLOW_FILE_NEGATIVE_CACHE_MAX_ENTRIES,
            SLOW_FILE_NEGATIVE_CACHE_TTL_MS,
        )
    }
}

impl SlowFileCircuitBreaker {
    pub fn new(max_entries: usize, ttl_ms: u64) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl_ms: ttl_ms.max(1),
            inner: Mutex::new(BreakerInner::default()),
            approx_count: AtomicUsize::new(0),
        }
    }

    pub fn has_candidate_entry(&self, full_path: &str) -> bool {
        if self.approx_count.load(Ordering::Acquire) == 0 {
            return false;
        }
        let key = normalize_path_key(full_path);
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map
            .contains_key(&key)
    }

    /// 校验 `(path, file_size, last_write_time)` 是否命中熔断且仍在 TTL 内；
    /// 文件发生变动或超期后自动摘除恢复可搜。
    pub fn should_skip(
        &self,
        full_path: &str,
        file_size: u64,
        last_write_time: u64,
        now_ms: u64,
    ) -> bool {
        if self.approx_count.load(Ordering::Acquire) == 0 {
            return false;
        }
        let key = normalize_path_key(full_path);
        if key.is_empty() {
            return false;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = inner.map.get(&key).cloned() else {
            return false;
        };
        let expired = now_ms >= entry.expires_at_ms || now_ms < entry.recorded_at_ms;
        let stamp_changed =
            entry.file_size != file_size || entry.last_write_time != last_write_time;
        if expired || stamp_changed {
            inner.map.remove(&key);
            inner.lru.retain(|k| k != &key);
            self.approx_count.store(inner.map.len(), Ordering::Release);
            return false;
        }
        inner.lru.retain(|k| k != &key);
        inner.lru.push_front(key);
        true
    }

    pub fn record_slow_file(
        &self,
        full_path: &str,
        file_size: u64,
        last_write_time: u64,
        elapsed_ms: u64,
        now_ms: u64,
    ) {
        let key = normalize_path_key(full_path);
        if key.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.map.remove(&key).is_some() {
            inner.lru.retain(|k| k != &key);
        }
        while inner.map.len() >= self.max_entries {
            if let Some(victim) = inner.lru.pop_back() {
                inner.map.remove(&victim);
            } else {
                break;
            }
        }
        let expires_at = now_ms.saturating_add(self.ttl_ms);
        inner.map.insert(
            key.clone(),
            SlowFileEntry {
                file_size,
                last_write_time,
                recorded_at_ms: now_ms,
                expires_at_ms: expires_at,
                last_elapsed_ms: elapsed_ms,
            },
        );
        inner.lru.push_front(key);
        self.approx_count.store(inner.map.len(), Ordering::Release);
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.map.clear();
        inner.lru.clear();
        self.approx_count.store(0, Ordering::Release);
    }

    pub fn len(&self) -> usize {
        self.approx_count.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 单条正文命中片段（UTF-16 偏移对齐，与前端高亮契约 1:1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentSnippet {
    pub line_number: u32,
    pub line_content: String,
    pub match_offset: u32,
    pub match_length: u32,
}

/// 4 档内容相关性评分结果（100% 对齐 `ContentMatchUtils.h`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRelevanceAssessment {
    pub tier: i32,
    pub score: i32,
}

fn is_ascii_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn is_term_ascii_alnum(term: &str) -> bool {
    !term.is_empty() && term.is_ascii() && term.chars().any(is_ascii_word_char)
}

fn is_boundary_aligned(chars: &[char], pos: usize, len: usize) -> bool {
    if len == 0 || pos + len > chars.len() {
        return false;
    }
    let starts_word = is_ascii_word_char(chars[pos]);
    let ends_word = is_ascii_word_char(chars[pos + len - 1]);
    let left_ok = !starts_word || pos == 0 || !is_ascii_word_char(chars[pos - 1]);
    let right_ok = !ends_word || pos + len >= chars.len() || !is_ascii_word_char(chars[pos + len]);
    left_ok && right_ok
}

fn contains_term_in_line(line: &[char], needle: &[char], require_boundary: bool) -> bool {
    if needle.is_empty() || line.len() < needle.len() {
        return false;
    }
    for start in 0..=(line.len() - needle.len()) {
        if line[start..start + needle.len()] == *needle
            && (!require_boundary || is_boundary_aligned(line, start, needle.len()))
        {
            return true;
        }
    }
    false
}

fn matches_ordered_phrase_in_line(line: &[char], terms: &[Vec<char>], term_ascii: &[bool]) -> bool {
    if terms.len() < 2 || terms[0].is_empty() || line.len() < terms[0].len() {
        return false;
    }
    let first = &terms[0];
    for start in 0..=(line.len() - first.len()) {
        if line[start..start + first.len()] != first[..] {
            continue;
        }
        let left_ok = !term_ascii[0] || start == 0 || !is_ascii_word_char(line[start - 1]);
        if !left_ok {
            continue;
        }
        let mut cursor = start + first.len();
        let mut phrase_ok = true;
        for ti in 1..terms.len() {
            let term = &terms[ti];
            let mut gap_end = cursor;
            let mut gap_count = 0usize;
            let mut saw_sep = false;
            while gap_end < line.len() && gap_count < 16 {
                let ch = line[gap_end];
                if ch.is_whitespace()
                    || matches!(
                        ch,
                        '.' | '[' | ']' | '`' | '"' | '\'' | ',' | '(' | ')' | ':' | '/' | '-' | '_'
                    )
                {
                    saw_sep = true;
                    gap_end += 1;
                    gap_count += 1;
                } else {
                    break;
                }
            }
            if gap_end + term.len() <= line.len()
                && line[gap_end..gap_end + term.len()] == term[..]
                && (saw_sep || !term_ascii[ti])
            {
                cursor = gap_end + term.len();
            } else {
                phrase_ok = false;
                break;
            }
        }
        if phrase_ok {
            let last_ascii = *term_ascii.last().unwrap_or(&false);
            let right_ok = !last_ascii || cursor >= line.len() || !is_ascii_word_char(line[cursor]);
            if right_ok {
                return true;
            }
        }
    }
    false
}

/// 4 档内容相关性评分：
/// - Tier 1 (1000)：完整连续短语命中或单词词边界命中；
/// - Tier 2 (750)：同行全部关键词词边界命中；
/// - Tier 3 (450 / 300)：跨行全部词边界命中 / 同行宽松子串命中；
/// - Tier 4 (150)：英文词内部子串噪音。
pub fn assess_content_relevance(
    snippets: &[ContentSnippet],
    raw_terms: &[String],
    case_sensitive: bool,
) -> ContentRelevanceAssessment {
    if snippets.is_empty() || raw_terms.is_empty() {
        return ContentRelevanceAssessment { tier: 4, score: 150 };
    }
    let mut terms: Vec<Vec<char>> = Vec::new();
    let mut term_ascii: Vec<bool> = Vec::new();
    for raw in raw_terms {
        if raw.is_empty() {
            continue;
        }
        let prepared = if case_sensitive {
            raw.clone()
        } else {
            raw.to_lowercase()
        };
        term_ascii.push(is_term_ascii_alnum(&prepared));
        terms.push(prepared.chars().collect());
    }
    if terms.is_empty() {
        return ContentRelevanceAssessment { tier: 4, score: 150 };
    }

    let mut term_boundary_hit = vec![false; terms.len()];
    let mut any_phrase = false;
    let mut any_same_line_boundary = false;
    let mut any_same_line_loose = false;

    for snip in snippets {
        let folded: Vec<char> = if case_sensitive {
            snip.line_content.chars().collect()
        } else {
            snip.line_content.to_lowercase().chars().collect()
        };
        if terms.len() >= 2 && matches_ordered_phrase_in_line(&folded, &terms, &term_ascii) {
            any_phrase = true;
        }
        let mut line_boundary = 0usize;
        let mut line_loose = 0usize;
        for i in 0..terms.len() {
            if contains_term_in_line(&folded, &terms[i], term_ascii[i]) {
                term_boundary_hit[i] = true;
                line_boundary += 1;
                line_loose += 1;
            } else if contains_term_in_line(&folded, &terms[i], false) {
                line_loose += 1;
            }
        }
        if line_boundary == terms.len() {
            any_same_line_boundary = true;
        }
        if line_loose == terms.len() {
            any_same_line_loose = true;
        }
    }

    let all_boundary = term_boundary_hit.iter().all(|&b| b);
    if terms.len() == 1 {
        return if all_boundary {
            ContentRelevanceAssessment { tier: 1, score: 1000 }
        } else {
            ContentRelevanceAssessment { tier: 4, score: 150 }
        };
    }
    if any_phrase {
        ContentRelevanceAssessment { tier: 1, score: 1000 }
    } else if any_same_line_boundary {
        ContentRelevanceAssessment { tier: 2, score: 750 }
    } else if all_boundary {
        ContentRelevanceAssessment { tier: 3, score: 450 }
    } else if any_same_line_loose {
        ContentRelevanceAssessment { tier: 3, score: 300 }
    } else {
        ContentRelevanceAssessment { tier: 4, score: 150 }
    }
}

/// 渐进计划失效原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentPlanInvalidationReason {
    RoutineUsnFlush,
    VolumeRebuild,
    VolumeMountOrUnload,
    ExcludeConfigChanged,
    ManualMemoryTrim,
    ExplicitSyncCatchUp,
    ServiceShutdown,
}

pub const fn should_invalidate_content_plan_cache(reason: ContentPlanInvalidationReason) -> bool {
    !matches!(reason, ContentPlanInvalidationReason::RoutineUsnFlush)
}

/// 渐进内容搜索候选文件条目。
#[derive(Debug, Clone)]
pub struct ContentCandidate {
    pub file_name: String,
    pub full_path: String,
    pub file_size: u64,
    pub creation_time: u64,
    pub last_write_time: u64,
    pub is_heavy_format: bool,
    pub priority_score: f64,
}

/// 渐进内容搜索缓存计划（按 `client_sid` 签名隔离）。
pub struct CachedContentPlan {
    pub plan_id: u64,
    pub signature: String,
    pub candidates: Arc<Vec<ContentCandidate>>,
    pub created_tick_ms: u64,
}

/// 渐进内容搜索计划缓存（90s TTL，防日常 USN flush 误杀）。
#[derive(Default)]
pub struct ContentPlanCacheStore {
    plans: Mutex<HashMap<u64, CachedContentPlan>>,
    next_id: AtomicU64,
}

impl ContentPlanCacheStore {
    pub const PLAN_TTL_MS: u64 = 90_000;
    pub const MAX_PLANS: usize = 32;

    pub fn new() -> Self {
        Self {
            plans: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn store(&self, signature: String, candidates: Arc<Vec<ContentCandidate>>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::AcqRel);
        let now = monotonic_tick_ms();
        let mut guard = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, p| now.saturating_sub(p.created_tick_ms) <= Self::PLAN_TTL_MS);
        while guard.len() >= Self::MAX_PLANS {
            if let Some(&oldest_id) = guard
                .iter()
                .min_by_key(|(_, p)| p.created_tick_ms)
                .map(|(k, _)| k)
            {
                guard.remove(&oldest_id);
            } else {
                break;
            }
        }
        guard.insert(
            id,
            CachedContentPlan {
                plan_id: id,
                signature,
                candidates,
                created_tick_ms: now,
            },
        );
        id
    }

    pub fn lookup(&self, plan_id: u64, signature: &str) -> Option<Arc<Vec<ContentCandidate>>> {
        let now = monotonic_tick_ms();
        let guard = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        let plan = guard.get(&plan_id)?;
        if plan.signature == signature && now.saturating_sub(plan.created_tick_ms) <= Self::PLAN_TTL_MS {
            Some(Arc::clone(&plan.candidates))
        } else {
            None
        }
    }

    pub fn invalidate(&self, reason: ContentPlanInvalidationReason) -> bool {
        if !should_invalidate_content_plan_cache(reason) {
            return false;
        }
        self.plans.lock().unwrap_or_else(|e| e.into_inner()).clear();
        true
    }
}
