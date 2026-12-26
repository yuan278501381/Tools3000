//! 纯 Rust `flate2` (`miniz_oxide`) 压缩有界 LRU 富文档全文缓存（0 C `zlib` 依赖）。
//!
//! 安全契约：调用方必须先在客户端权限上下文成功打开文件句柄校验 ACL 并获取 `(file_size, last_write_time)`
//! 之后，才允许以该精确指纹查询缓存，杜绝未授权跨账户缓存侧信道。

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::win_utils::normalize_path_key;

/// 单文件原文缓存上限（16 MiB UTF-8）。
pub const MAX_SINGLE_RAW_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// 压缩后全局缓存上限（64 MiB）。
pub const MAX_TOTAL_COMPRESSED_BYTES: usize = 64 * 1024 * 1024;
/// 最大缓存文件条数。
pub const MAX_CACHED_ENTRIES: usize = 16_384;

#[derive(Debug, Clone)]
struct CacheEntry {
    file_size: u64,
    last_write_time: u64,
    is_truncated: bool,
    compressed_utf8: Vec<u8>,
}

#[derive(Default)]
struct CacheInner {
    map: HashMap<String, CacheEntry>,
    lru_order: VecDeque<String>,
    total_compressed_bytes: usize,
}

/// 进程内按需 `flate2` 压缩 LRU 富文档文本缓存。
pub struct ContentTextCache {
    max_total_bytes: usize,
    max_entries: usize,
    inner: Mutex<CacheInner>,
    hit_count: AtomicU64,
    miss_count: AtomicU64,
}

impl Default for ContentTextCache {
    fn default() -> Self {
        Self::new(MAX_TOTAL_COMPRESSED_BYTES, MAX_CACHED_ENTRIES)
    }
}

impl ContentTextCache {
    pub fn new(max_total_bytes: usize, max_entries: usize) -> Self {
        Self {
            max_total_bytes: max_total_bytes.max(4096),
            max_entries: max_entries.max(1),
            inner: Mutex::new(CacheInner::default()),
            hit_count: AtomicU64::new(0),
            miss_count: AtomicU64::new(0),
        }
    }

    /// 先验文件指纹 `(file_size, last_write_time)` 后解压命中原文。
    /// 返回 `Some((text, is_truncated))`。
    pub fn get_with_truncation(
        &self,
        full_path: &str,
        file_size: u64,
        last_write_time: u64,
    ) -> Option<(String, bool)> {
        let key = normalize_path_key(full_path);
        if key.is_empty() {
            return None;
        }

        let (compressed, is_truncated) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let matched = match inner.map.get(&key) {
                Some(entry)
                    if entry.file_size == file_size && entry.last_write_time == last_write_time =>
                {
                    Some((entry.compressed_utf8.clone(), entry.is_truncated))
                }
                Some(_) => {
                    if let Some(old) = inner.map.remove(&key) {
                        inner.total_compressed_bytes = inner
                            .total_compressed_bytes
                            .saturating_sub(old.compressed_utf8.len());
                    }
                    inner.lru_order.retain(|k| k != &key);
                    None
                }
                None => None,
            };
            if let Some(val) = matched {
                inner.lru_order.retain(|k| k != &key);
                inner.lru_order.push_front(key.clone());
                val
            } else {
                self.miss_count.fetch_add(1, Ordering::Relaxed);
                return None;
            }
        };

        if compressed.is_empty() {
            self.hit_count.fetch_add(1, Ordering::Relaxed);
            return Some((String::new(), is_truncated));
        }

        let mut decoder = ZlibDecoder::new(compressed.as_slice());
        let mut text = String::new();
        if decoder.read_to_string(&mut text).is_err() {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = inner.map.remove(&key) {
                inner.total_compressed_bytes = inner
                    .total_compressed_bytes
                    .saturating_sub(old.compressed_utf8.len());
            }
            inner.lru_order.retain(|k| k != &key);
            self.miss_count.fetch_add(1, Ordering::Relaxed);
            return None;
        }

        self.hit_count.fetch_add(1, Ordering::Relaxed);
        Some((text, is_truncated))
    }

    /// 压缩并存入富文档提取文本（超单文件上限时按 UTF-8 字符边界截断并置 `is_truncated`）。
    pub fn put(&self, full_path: &str, file_size: u64, last_write_time: u64, raw_text: &str) {
        let key = normalize_path_key(full_path);
        if key.is_empty() {
            return;
        }

        let (slice, is_truncated) = if raw_text.len() > MAX_SINGLE_RAW_TEXT_BYTES {
            let mut cut = MAX_SINGLE_RAW_TEXT_BYTES;
            while cut > 0 && !raw_text.is_char_boundary(cut) {
                cut -= 1;
            }
            (&raw_text[..cut], true)
        } else {
            (raw_text, false)
        };

        let compressed = if slice.is_empty() {
            Vec::new()
        } else {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
            if enc.write_all(slice.as_bytes()).is_err() {
                return;
            }
            let Ok(bytes) = enc.finish() else {
                return;
            };
            if bytes.len() > self.max_total_bytes {
                return;
            }
            bytes
        };

        let new_bytes = compressed.len();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = inner.map.remove(&key) {
            inner.total_compressed_bytes = inner
                .total_compressed_bytes
                .saturating_sub(old.compressed_utf8.len());
            inner.lru_order.retain(|k| k != &key);
        }

        while !inner.lru_order.is_empty()
            && (inner.total_compressed_bytes + new_bytes > self.max_total_bytes
                || inner.map.len() >= self.max_entries)
        {
            if let Some(victim_key) = inner.lru_order.pop_back()
                && let Some(victim) = inner.map.remove(&victim_key)
            {
                inner.total_compressed_bytes = inner
                    .total_compressed_bytes
                    .saturating_sub(victim.compressed_utf8.len());
            }
        }

        inner.total_compressed_bytes += new_bytes;
        inner.map.insert(
            key.clone(),
            CacheEntry {
                file_size,
                last_write_time,
                is_truncated,
                compressed_utf8: compressed,
            },
        );
        inner.lru_order.push_front(key);
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.map.clear();
        inner.lru_order.clear();
        inner.total_compressed_bytes = 0;
        self.hit_count.store(0, Ordering::Relaxed);
        self.miss_count.store(0, Ordering::Relaxed);
    }

    pub fn entry_count(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).map.len()
    }

    pub fn total_compressed_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_compressed_bytes
    }

    pub fn hit_count(&self) -> u64 {
        self.hit_count.load(Ordering::Relaxed)
    }

    pub fn miss_count(&self) -> u64 {
        self.miss_count.load(Ordering::Relaxed)
    }
}
