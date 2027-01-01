//! `#464` 历史剪贴板/贴图非破坏性再标注矢量 Sidecar 存储引擎。
//!
//! 核心架构契约：
//! 1. **内容主键为标准化 BGRA 像素 SHA-256**：统一转换为 8-bit 4 通道直通 BGRA 且将全透明像素
//!    (`A == 0`) RGB 归零后，对 `(width_le, height_le, bgra_pixels)` 计算 FIPS 180-4 SHA-256，
//!    彻底免疫 PNG 重压缩级别与不同编码器产生的字节流差异；
//! 2. **有界 LRU 自动淘汰**：默认上限 `100` 份 / `120 MiB`，落盘使用 `t3k_system::fs_atomic::atomic_write_bytes`；
//! 3. **隐私开关硬守卫**：严格受 `/capture/keepEditableLayers` 控制，关闭时 0 落盘未打码原图与图层；
//! 4. **剪贴板删除事件联动**：通过 `EventBus` 订阅 `t3k_clipboard::ClipboardImagesDeletedEvent`，
//!    自动物理抹除已删剪贴板记录对应的未打码 Sidecar（`.t3kmark.json` + `.base.png`）。

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_clipboard::ClipboardImagesDeletedEvent;
use t3k_config::ConfigStore;
use t3k_system::{ImageBuf, PixelFormat};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::events::{EventBus, ScopedSubscription};
use t3k_system::fs_atomic::{atomic_write_bytes, ensure_directory_safe_no_reparse};

use crate::constants::{
    CONFIG_KEEP_EDITABLE_LAYERS, CONFIG_REANNOTATE_CLIPBOARD_POLICY,
    SIDECAR_DEFAULT_MAX_ENTRIES, SIDECAR_DEFAULT_MAX_TOTAL_BYTES, SIDECAR_SCHEMA_VERSION,
};
#[cfg(feature = "graphics-pal")]
use crate::rasterizer::MarkupRasterizer;
use crate::types::MarkupElement;

// ── 轻量零依赖纯 Rust FIPS 180-4 SHA-256 实现 ─────────────────────────────────

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// 流式 FIPS 180-4 SHA-256 哈希器。
#[derive(Debug, Clone)]
pub struct Sha256Hasher {
    state: [u32; 8],
    block: [u8; 64],
    block_len: usize,
    total_len: u64,
}

impl Default for Sha256Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256Hasher {
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            block: [0u8; 64],
            block_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.block_len > 0 {
            let need = 64 - self.block_len;
            let take = need.min(data.len());
            self.block[self.block_len..self.block_len + take].copy_from_slice(&data[..take]);
            self.block_len += take;
            data = &data[take..];
            if self.block_len == 64 {
                let blk = self.block;
                self.compress(&blk);
                self.block_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            self.compress(&blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.block[..data.len()].copy_from_slice(data);
            self.block_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..64].fill(0);
            let blk = self.block;
            self.compress(&blk);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let blk = self.block;
        self.compress(&blk);

        let mut out = [0u8; 32];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    pub fn finalize_hex(self) -> String {
        let digest = self.finalize();
        let mut s = String::with_capacity(64);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for b in digest {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 0xF) as usize] as char);
        }
        s
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

/// 便捷 SHA-256 十六进制摘要函数。
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256Hasher::new();
    h.update(data);
    h.finalize_hex()
}

// ── 标准化 BGRA 像素 SHA-256 与无损 PNG 编解码 ─────────────────────────────────

/// 计算图像的标准化 BGRA 像素 SHA-256 签名（64 位小写 hex）。
///
/// 标准化规则：统一转换为直通 8-bit 4 通道 BGRA，并将全透明像素 (`A == 0`) RGB 归零，
/// 确保不同 PNG 编码器/压缩级别/BMP/DIB 解码结果产出 100% 一致的稳定哈希。
pub fn compute_image_pixel_hash_hex(img: &ImageBuf) -> String {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let mut hasher = Sha256Hasher::new();
    hasher.update(&bgra.width().to_le_bytes());
    hasher.update(&bgra.height().to_le_bytes());
    let mut normalized_row = vec![0u8; (bgra.width() as usize) * 4];
    for y in 0..bgra.height() {
        let srow = bgra.row(y);
        for x in 0..(bgra.width() as usize) {
            let o = x * 4;
            if srow[o + 3] == 0 {
                normalized_row[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                normalized_row[o..o + 4].copy_from_slice(&srow[o..o + 4]);
            }
        }
        hasher.update(&normalized_row);
    }
    hasher.finalize_hex()
}

/// 将 `ImageBuf` 使用默认快速无损压缩编码为 RGBA PNG 字节流。
pub fn encode_image_png_default(img: &ImageBuf) -> Result<Vec<u8>, String> {
    encode_image_png_bytes(img, png::Compression::Fast)
}

/// 将 `ImageBuf` 无损编码为 RGBA PNG 字节流（支持自定义压缩级别以验证重压缩哈希免疫）。
pub fn encode_image_png_bytes(
    img: &ImageBuf,
    compression: png::Compression,
) -> Result<Vec<u8>, String> {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width();
    let h = bgra.height();
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        let row = bgra.row(y);
        for x in 0..(w as usize) {
            let o = x * 4;
            rgba.push(row[o + 2]);
            rgba.push(row[o + 1]);
            rgba.push(row[o]);
            rgba.push(row[o + 3]);
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(compression);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header error: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("png write error: {e}"))?;
    }
    Ok(out)
}

/// 从内存 PNG 字节流解码为直通 `Bgra8Straight` `ImageBuf`。
pub fn decode_png_bytes_to_bgra(png_bytes: &[u8]) -> Result<ImageBuf, String> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("png read_info failed: {e}"))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png next_frame failed: {e}"))?;
    let bytes = &buf[..info.buffer_size()];
    let w = info.width;
    let h = info.height;

    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)
        .ok_or_else(|| "invalid png dimensions".to_string())?;
    match info.color_type {
        png::ColorType::Rgba => {
            for y in 0..h {
                let soff = (y as usize) * (w as usize) * 4;
                let drow = out.row_mut(y);
                for x in 0..(w as usize) {
                    let so = soff + x * 4;
                    let doff = x * 4;
                    drow[doff] = bytes[so + 2];
                    drow[doff + 1] = bytes[so + 1];
                    drow[doff + 2] = bytes[so];
                    drow[doff + 3] = bytes[so + 3];
                }
            }
        }
        png::ColorType::Rgb => {
            for y in 0..h {
                let soff = (y as usize) * (w as usize) * 3;
                let drow = out.row_mut(y);
                for x in 0..(w as usize) {
                    let so = soff + x * 3;
                    let doff = x * 4;
                    drow[doff] = bytes[so + 2];
                    drow[doff + 1] = bytes[so + 1];
                    drow[doff + 2] = bytes[so];
                    drow[doff + 3] = 255;
                }
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for y in 0..h {
                let soff = (y as usize) * (w as usize) * 2;
                let drow = out.row_mut(y);
                for x in 0..(w as usize) {
                    let so = soff + x * 2;
                    let doff = x * 4;
                    let g = bytes[so];
                    drow[doff] = g;
                    drow[doff + 1] = g;
                    drow[doff + 2] = g;
                    drow[doff + 3] = bytes[so + 1];
                }
            }
        }
        png::ColorType::Grayscale => {
            for y in 0..h {
                let soff = (y as usize) * (w as usize);
                let drow = out.row_mut(y);
                for x in 0..(w as usize) {
                    let g = bytes[soff + x];
                    let doff = x * 4;
                    drow[doff] = g;
                    drow[doff + 1] = g;
                    drow[doff + 2] = g;
                    drow[doff + 3] = 255;
                }
            }
        }
        other => return Err(format!("unsupported png color type: {other:?}")),
    }
    Ok(out)
}

// ── Sidecar 数据模型与存储引擎 ─────────────────────────────────────────────────

/// 同底图再标注写入剪贴板策略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReannotateClipboardPolicy {
    #[default]
    Append,
    ReplaceBase,
}

impl ReannotateClipboardPolicy {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("replace_base") {
            Self::ReplaceBase
        } else {
            Self::Append
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::ReplaceBase => "replace_base",
        }
    }
}

/// Sidecar 磁盘统计信息。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarStorageStats {
    pub entry_count: usize,
    pub total_bytes: u64,
}

/// `<hash>.t3kmark.json` 持久化文档模型 (`schema_version = 1`)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SidecarDocument {
    pub schema_version: u32,
    pub rendered_hash: String,
    pub base_hash: String,
    pub base_width: u32,
    pub base_height: u32,
    pub last_access_seq: u64,
    pub elements: Vec<MarkupElement>,
}

/// 保存 Sidecar 的返回值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarSaveResult {
    pub saved: bool,
    pub rendered_hash: String,
    pub base_hash: String,
}

/// 从 Sidecar 还原的完整贴图/再标注数据。
#[derive(Debug, Clone)]
pub struct RestoredSidecarPin {
    pub clean_rendered: ImageBuf,
    pub clean_base: ImageBuf,
    pub elements: Vec<MarkupElement>,
    pub base_hash: String,
}

/// 线程安全有界 LRU Sidecar 存储引擎。
pub struct MarkupSidecarStore {
    storage_dir: PathBuf,
    config: Arc<ConfigStore>,
    max_entries: usize,
    max_total_bytes: u64,
    io_lock: Mutex<()>,
    access_seq: AtomicU64,
}

impl MarkupSidecarStore {
    /// 创建指定存储目录的 Sidecar 引擎（使用默认 100 份 / 120 MiB 有界 LRU 上限）。
    pub fn new(storage_dir: PathBuf, config: Arc<ConfigStore>) -> Self {
        Self::with_limits(
            storage_dir,
            config,
            SIDECAR_DEFAULT_MAX_ENTRIES,
            SIDECAR_DEFAULT_MAX_TOTAL_BYTES,
        )
    }

    /// 创建带自定义有界 LRU 上限的 Sidecar 引擎（便于高密度单测验证淘汰上限）。
    pub fn with_limits(
        storage_dir: PathBuf,
        config: Arc<ConfigStore>,
        max_entries: usize,
        max_total_bytes: u64,
    ) -> Self {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Self {
            storage_dir,
            config,
            max_entries: max_entries.max(1),
            max_total_bytes: max_total_bytes.max(1024),
            io_lock: Mutex::new(()),
            access_seq: AtomicU64::new(now_ms.max(1)),
        }
    }

    pub fn storage_dir(&self) -> &Path {
        &self.storage_dir
    }

    /// 读取 `/capture/keepEditableLayers` 隐私开关（默认 `true`）。
    pub fn is_enabled(&self) -> bool {
        self.config.get_or(CONFIG_KEEP_EDITABLE_LAYERS, true)
    }

    /// 读取当前生效的 `/capture/reannotateClipboardPolicy` 策略。
    pub fn configured_reannotate_policy(&self) -> ReannotateClipboardPolicy {
        let raw: String = self
            .config
            .get_or(CONFIG_REANNOTATE_CLIPBOARD_POLICY, "append".to_string());
        ReannotateClipboardPolicy::parse(&raw)
    }

    fn next_access_seq(&self) -> u64 {
        self.access_seq.fetch_add(1, Ordering::AcqRel)
    }

    fn is_valid_hash_hex(hash: &str) -> bool {
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn json_path(&self, hash: &str) -> PathBuf {
        self.storage_dir.join(format!("{hash}.t3kmark.json"))
    }

    fn base_png_path(&self, hash: &str) -> PathBuf {
        self.storage_dir.join(format!("{hash}.base.png"))
    }

    /// 原子保存矢量 Sidecar（`.base.png` + `.t3kmark.json`）并触发有界 LRU 淘汰。
    ///
    /// 隐私硬红线：当 `/capture/keepEditableLayers == false` 时立即返回 `saved = false`，0 文件落盘。
    pub fn save_sidecar(
        &self,
        rendered_image: &ImageBuf,
        clean_base_image: &ImageBuf,
        elements: &[MarkupElement],
    ) -> Result<SidecarSaveResult, String> {
        let rendered_hash = compute_image_pixel_hash_hex(rendered_image);
        let base_hash = compute_image_pixel_hash_hex(clean_base_image);

        if !self.is_enabled() || elements.is_empty() {
            return Ok(SidecarSaveResult {
                saved: false,
                rendered_hash,
                base_hash,
            });
        }

        let _guard = self.io_lock.lock().map_err(|_| "sidecar lock poisoned")?;
        ensure_directory_safe_no_reparse(&self.storage_dir)
            .map_err(|e| format!("failed to prepare sidecar dir: {e}"))?;

        let base_png = encode_image_png_bytes(clean_base_image, png::Compression::Fast)?;
        let doc = SidecarDocument {
            schema_version: SIDECAR_SCHEMA_VERSION,
            rendered_hash: rendered_hash.clone(),
            base_hash: base_hash.clone(),
            base_width: clean_base_image.width(),
            base_height: clean_base_image.height(),
            last_access_seq: self.next_access_seq(),
            elements: elements.to_vec(),
        };
        let json_bytes =
            serde_json::to_vec(&doc).map_err(|e| format!("serialize sidecar json failed: {e}"))?;

        let base_path = self.base_png_path(&rendered_hash);
        let json_path = self.json_path(&rendered_hash);
        atomic_write_bytes(&base_path, &base_png, true)
            .map_err(|e| format!("atomic write base png failed: {e}"))?;
        if let Err(e) = atomic_write_bytes(&json_path, &json_bytes, true) {
            let _ = fs::remove_file(&base_path);
            return Err(format!("atomic write sidecar json failed: {e}"));
        }

        self.enforce_lru_limits_locked();
        Ok(SidecarSaveResult {
            saved: true,
            rendered_hash,
            base_hash,
        })
    }

    /// 查询给定成品图像是否存在有效成对 Sidecar。
    pub fn has_sidecar_for_image(&self, rendered_image: &ImageBuf) -> bool {
        let hash = compute_image_pixel_hash_hex(rendered_image);
        self.json_path(&hash).exists() && self.base_png_path(&hash).exists()
    }

    /// 按成品图像加载干净底图与矢量图层（命中时刷新 LRU 访问序）。
    pub fn load_sidecar_for_image(
        &self,
        rendered_image: &ImageBuf,
    ) -> Result<Option<(ImageBuf, SidecarDocument)>, String> {
        let hash = compute_image_pixel_hash_hex(rendered_image);
        self.load_sidecar_by_hash(&hash)
    }

    /// 按 PNG 字节流解码标准化像素并加载对应 Sidecar。
    pub fn load_sidecar_for_png_bytes(
        &self,
        png_bytes: &[u8],
    ) -> Result<Option<(ImageBuf, SidecarDocument)>, String> {
        let decoded = decode_png_bytes_to_bgra(png_bytes)?;
        self.load_sidecar_for_image(&decoded)
    }

    /// 按 64 位小写 SHA-256 哈希加载 Sidecar 并刷新 LRU 访问序号。
    pub fn load_sidecar_by_hash(
        &self,
        rendered_hash: &str,
    ) -> Result<Option<(ImageBuf, SidecarDocument)>, String> {
        if !Self::is_valid_hash_hex(rendered_hash) {
            return Ok(None);
        }
        let _guard = self.io_lock.lock().map_err(|_| "sidecar lock poisoned")?;
        let json_path = self.json_path(rendered_hash);
        let base_path = self.base_png_path(rendered_hash);
        if !json_path.exists() || !base_path.exists() {
            return Ok(None);
        }

        let raw_json =
            fs::read(&json_path).map_err(|e| format!("read sidecar json failed: {e}"))?;
        let mut doc: SidecarDocument =
            serde_json::from_slice(&raw_json).map_err(|e| format!("parse sidecar json failed: {e}"))?;
        if doc.schema_version != SIDECAR_SCHEMA_VERSION {
            return Ok(None);
        }
        let raw_png = fs::read(&base_path).map_err(|e| format!("read sidecar base failed: {e}"))?;
        let clean_base = decode_png_bytes_to_bgra(&raw_png)?;

        // 命中刷新 LRU 访问序
        doc.last_access_seq = self.next_access_seq();
        if let Ok(updated) = serde_json::to_vec(&doc) {
            let _ = atomic_write_bytes(&json_path, &updated, false);
        }

        Ok(Some((clean_base, doc)))
    }

    /// 离线还原贴图用无水印干净合成图与可编辑矢量图层（供 F3 / 贴图 / 历史剪贴板复用）。
    #[cfg(feature = "graphics-pal")]
    pub fn restore_clean_pin_from_sidecar(
        &self,
        rendered_image: &ImageBuf,
    ) -> Result<Option<RestoredSidecarPin>, String> {
        let Some((clean_base, doc)) = self.load_sidecar_for_image(rendered_image)? else {
            return Ok(None);
        };
        let clean_rendered = MarkupRasterizer::composite(&clean_base, &doc.elements)
            .ok_or_else(|| "failed to composite restored sidecar layers".to_string())?;
        Ok(Some(RestoredSidecarPin {
            clean_rendered,
            clean_base,
            elements: doc.elements,
            base_hash: doc.base_hash,
        }))
    }

    /// 统计当前 Sidecar 存储目录的份数与磁盘总占用字节数。
    pub fn get_storage_stats(&self) -> SidecarStorageStats {
        let Ok(_guard) = self.io_lock.lock() else {
            return SidecarStorageStats::default();
        };
        self.scan_entries_locked().iter().fold(
            SidecarStorageStats::default(),
            |mut acc, item| {
                acc.entry_count += 1;
                acc.total_bytes = acc.total_bytes.saturating_add(item.total_bytes);
                acc
            },
        )
    }

    /// 物理清空目录下全部 `.t3kmark.json` 与 `.base.png`，返回实际释放的份数与字节数。
    pub fn clear_all_sidecars(&self) -> SidecarStorageStats {
        let Ok(_guard) = self.io_lock.lock() else {
            return SidecarStorageStats::default();
        };
        let entries = self.scan_entries_locked();
        let mut stats = SidecarStorageStats::default();
        for entry in entries {
            let mut removed = false;
            if fs::remove_file(&entry.json_path).is_ok() {
                removed = true;
            }
            if fs::remove_file(&entry.base_path).is_ok() {
                removed = true;
            }
            if removed {
                stats.entry_count += 1;
                stats.total_bytes = stats.total_bytes.saturating_add(entry.total_bytes);
            }
        }
        stats
    }

    /// 按 64 位小写 SHA-256 哈希精准物理删除单条 Sidecar。
    pub fn delete_sidecar_by_hash(&self, rendered_hash: &str) -> bool {
        if !Self::is_valid_hash_hex(rendered_hash) {
            return false;
        }
        let Ok(_guard) = self.io_lock.lock() else {
            return false;
        };
        let jp = self.json_path(rendered_hash);
        let bp = self.base_png_path(rendered_hash);
        let r1 = fs::remove_file(&jp).is_ok();
        let r2 = fs::remove_file(&bp).is_ok();
        r1 || r2
    }

    /// 按成品图像矩阵计算像素哈希并物理删除对应 Sidecar。
    pub fn delete_sidecar_for_image(&self, rendered_image: &ImageBuf) -> bool {
        let hash = compute_image_pixel_hash_hex(rendered_image);
        self.delete_sidecar_by_hash(&hash)
    }

    /// 按内存 PNG 字节流解码标准化像素计算哈希并物理删除对应 Sidecar。
    pub fn delete_sidecar_for_png_bytes(&self, png_bytes: &[u8]) -> bool {
        let Ok(img) = decode_png_bytes_to_bgra(png_bytes) else {
            return false;
        };
        self.delete_sidecar_for_image(&img)
    }

    /// 按磁盘图片路径解码标准化像素并物理删除对应 Sidecar。
    pub fn delete_sidecar_for_image_file(&self, image_path: &Path) -> bool {
        let Ok(bytes) = fs::read(image_path) else {
            return false;
        };
        self.delete_sidecar_for_png_bytes(&bytes)
    }

    /// 清理同一 `base_hash` 下的其他历史版本 Sidecar（保留 `keep_rendered_hash`）。
    pub fn prune_other_sidecars_for_base_hash(
        &self,
        base_hash: &str,
        keep_rendered_hash: &str,
    ) -> usize {
        if !Self::is_valid_hash_hex(base_hash) {
            return 0;
        }
        let Ok(_guard) = self.io_lock.lock() else {
            return 0;
        };
        let entries = self.scan_entries_locked();
        let mut pruned = 0usize;
        for entry in entries {
            if entry.hash == keep_rendered_hash {
                continue;
            }
            if entry.base_hash == base_hash {
                let r1 = fs::remove_file(&entry.json_path).is_ok();
                let r2 = fs::remove_file(&entry.base_path).is_ok();
                if r1 || r2 {
                    pruned += 1;
                }
            }
        }
        pruned
    }

    /// 订阅 `t3k_clipboard::ClipboardImagesDeletedEvent`：剪贴板历史图片删除/清空时自动物理抹除对应未打码 Sidecar。
    pub fn attach_clipboard_deletion_listener(
        self: &Arc<Self>,
        bus: &Arc<EventBus>,
    ) -> ScopedSubscription {
        let store = Arc::clone(self);
        bus.subscribe_scoped::<ClipboardImagesDeletedEvent, _>(move |ev| {
            if ev.is_empty() {
                return;
            }
            let mut removed = 0usize;
            for png in &ev.preloaded_png_bytes {
                if store.delete_sidecar_for_png_bytes(png) {
                    removed += 1;
                }
            }
            for path in &ev.image_paths {
                if store.delete_sidecar_for_image_file(path) {
                    removed += 1;
                }
            }
            if removed > 0 {
                t3k_info!(
                    "[INFO] MarkupSidecarStore: 已随剪贴板删除事件物理抹除 {removed} 份未打码 Sidecar"
                );
            }
        })
    }

    fn scan_entries_locked(&self) -> Vec<ScannedSidecarEntry> {
        let Ok(read_dir) = fs::read_dir(&self.storage_dir) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for dir_entry in read_dir.flatten() {
            let path = dir_entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(hash) = name.strip_suffix(".t3kmark.json") else {
                continue;
            };
            if !Self::is_valid_hash_hex(hash) {
                continue;
            }
            let base_path = self.base_png_path(hash);
            let json_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let base_len = fs::metadata(&base_path).map(|m| m.len()).unwrap_or(0);
            let (last_access_seq, base_hash) = fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<SidecarDocument>(&b).ok())
                .map(|d| (d.last_access_seq, d.base_hash))
                .unwrap_or((0, String::new()));

            items.push(ScannedSidecarEntry {
                hash: hash.to_string(),
                base_hash,
                json_path: path,
                base_path,
                total_bytes: json_len.saturating_add(base_len),
                last_access_seq,
            });
        }
        items
    }

    fn enforce_lru_limits_locked(&self) {
        let mut entries = self.scan_entries_locked();
        let mut total_bytes: u64 = entries.iter().map(|e| e.total_bytes).sum();
        if entries.len() <= self.max_entries && total_bytes <= self.max_total_bytes {
            return;
        }
        // 按访问序号升序排（最久未访问排最前）
        entries.sort_by_key(|e| e.last_access_seq);
        let mut remaining = entries.len();
        for entry in entries {
            if remaining <= self.max_entries && total_bytes <= self.max_total_bytes {
                break;
            }
            let _ = fs::remove_file(&entry.json_path);
            let _ = fs::remove_file(&entry.base_path);
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(entry.total_bytes);
            t3k_warn!(
                "[WARN] MarkupSidecarStore: 触发有界 LRU 淘汰旧 Sidecar hash={}",
                &entry.hash[..12]
            );
        }
    }
}

struct ScannedSidecarEntry {
    hash: String,
    base_hash: String,
    json_path: PathBuf,
    base_path: PathBuf,
    total_bytes: u64,
    last_access_seq: u64,
}
