use super::*;

// ─────────────────────────────────────────────────────────────────────────────
// 纯净通用层原始软件图标缓存与渲染原语（零业务耦合、零反向依赖、128 项有界 LRU）
// ─────────────────────────────────────────────────────────────────────────────

pub(super) const APP_ICON_CACHE_MAX_ENTRIES: usize = 128;
const APP_ICON_MAX_DECODED_BYTES: usize = 2 * 1024 * 1024;
const PROCESS_ICON_KEY_PREFIX: &str = "proc:";

pub(super) struct LruAppIconEntry {
    uri_hash: u64,
    image: Option<Arc<Image>>,
    last_used: u64,
}

#[derive(Default)]
pub(super) struct AppIconCacheState {
    clock: u64,
    pub(super) entries: HashMap<String, LruAppIconEntry>,
}

impl AppIconCacheState {
    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn evict_lru_if_needed(&mut self) {
        while self.entries.len() >= APP_ICON_CACHE_MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = victim {
                self.entries.remove(&k);
            } else {
                break;
            }
        }
    }
}

pub(super) fn app_icon_cache() -> &'static Mutex<AppIconCacheState> {
    static CACHE: OnceLock<Mutex<AppIconCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(AppIconCacheState::default()))
}

fn hash_str_64(s: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

fn normalize_process_icon_key(process_name: &str) -> String {
    let trimmed = process_name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase()
}

fn decode_base64_icon_bytes(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn detect_icon_image_format(mime_hint: &str, bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        return Some(ImageFormat::Ico);
    }
    let lower = mime_hint.to_ascii_lowercase();
    if lower.contains("png") {
        Some(ImageFormat::Png)
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        Some(ImageFormat::Jpeg)
    } else if lower.contains("webp") {
        Some(ImageFormat::Webp)
    } else if lower.contains("gif") {
        Some(ImageFormat::Gif)
    } else if lower.contains("bmp") {
        Some(ImageFormat::Bmp)
    } else if lower.contains("icon") || lower.contains("ico") {
        Some(ImageFormat::Ico)
    } else {
        None
    }
}

fn decode_icon_data_uri_raw(data_uri: &str) -> Option<Arc<Image>> {
    let trimmed = data_uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (mime_hint, b64_part) = if let Some(comma) = trimmed.find(',') {
        (&trimmed[..comma], &trimmed[comma + 1..])
    } else {
        ("", trimmed)
    };
    let bytes = decode_base64_icon_bytes(b64_part)?;
    if bytes.is_empty() || bytes.len() > APP_ICON_MAX_DECODED_BYTES {
        return None;
    }
    let fmt = detect_icon_image_format(mime_hint, &bytes)?;
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

/// 解码或从有界 128 项 LRU 缓存中 O(1) 读取软件图标（相同键且内容哈希一致时直接复用）
pub fn decode_or_get_cached_app_icon(cache_key: &str, data_uri: &str) -> Option<Arc<Image>> {
    let key = cache_key.trim();
    let uri = data_uri.trim();
    if key.is_empty() || uri.is_empty() {
        return None;
    }
    let uri_hash = hash_str_64(uri);
    if let Ok(mut guard) = app_icon_cache().lock() {
        let tick = guard.next_tick();
        if let Some(entry) = guard.entries.get_mut(key)
            && entry.uri_hash == uri_hash {
                entry.last_used = tick;
                return entry.image.clone();
            }
    }

    let decoded = decode_icon_data_uri_raw(uri);
    if let Ok(mut guard) = app_icon_cache().lock() {
        let tick = guard.next_tick();
        if !guard.entries.contains_key(key) {
            guard.evict_lru_if_needed();
        }
        guard.entries.insert(
            key.to_string(),
            LruAppIconEntry {
                uri_hash,
                image: decoded.clone(),
                last_used: tick,
            },
        );
    }
    decoded
}

/// 清空全局软件图标 LRU 缓存（供关窗或冷路径内存修剪调用，立即归还位图堆内存）
pub fn clear_app_icon_cache() {
    if let Ok(mut guard) = app_icon_cache().lock() {
        guard.entries.clear();
        guard.clock = 0;
    }
}

/// 将进程名与真实软件图标 Data URI 规范化写入全局 LRU 缓存（统一小写 exe 名，全站进程芯片 O(1) 共享）
pub fn cache_process_icon_uri(process_name: &str, data_uri: &str) {
    let norm = normalize_process_icon_key(process_name);
    if norm.is_empty() || data_uri.trim().is_empty() {
        return;
    }
    let key = format!("{PROCESS_ICON_KEY_PREFIX}{norm}");
    let _ = decode_or_get_cached_app_icon(&key, data_uri);
}

/// 按进程名 O(1) 查询全局软件图标缓存（自动归一化大小写与路径前缀）
pub fn get_cached_process_icon(process_name: &str) -> Option<Arc<Image>> {
    let norm = normalize_process_icon_key(process_name);
    if norm.is_empty() {
        return None;
    }
    let prefixed = format!("{PROCESS_ICON_KEY_PREFIX}{norm}");
    let mut guard = app_icon_cache().lock().ok()?;
    let tick = guard.next_tick();
    if let Some(entry) = guard.entries.get_mut(&prefixed) {
        entry.last_used = tick;
        return entry.image.clone();
    }
    if let Some(entry) = guard.entries.get_mut(&norm) {
        entry.last_used = tick;
        return entry.image.clone();
    }
    None
}

/// 纯净通用软件图标渲染原语：命中真实彩色图标时以高分屏 `ObjectFit::Contain` 锐利渲染，
/// 否则优雅降级为指定 Lucide 矢量图标。
pub fn app_icon_badge(
    icon_img: Option<Arc<Image>>,
    fallback_lucide: &'static str,
    size_px: f32,
    fallback_color: Hsla,
) -> AnyElement {
    let eff = scale_dim(size_px);
    if let Some(image) = icon_img {
        img(ImageSource::Image(image))
            .size(px(eff))
            .flex_shrink_0()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        lucide_svg(fallback_lucide, eff)
            .flex_shrink_0()
            .text_color(fallback_color)
            .into_any_element()
    }
}
