//! 滚动截屏超 `32MB` 磁盘临时溢写存储 (`ScrollDiskSpillStore`)。
//!
//! 当 1D 长截图分段或 2D 全景撤销栈累计常驻字节超过 `SCROLL_SPILL_THRESHOLD_BYTES` (`32 MiB`) 时，
//! 将历史块按二进制块写入会话专属临时沙箱目录；回溯/撤销或最终拼图时按块无损读回，
//! 会话销毁 (`Drop`) 时自动清理整个临时目录并保证零文件残留。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use t3k_graphics::{ImageBuf, PixelFormat};

/// 滚动截屏驻留内存阈值：`32 MiB`（超出后自动触发磁盘溢写）。
pub const SCROLL_SPILL_THRESHOLD_BYTES: usize = 32 * 1024 * 1024;

const SPILL_CHUNK_MAGIC: [u8; 4] = *b"T3SP";
static NEXT_SPILL_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// 磁盘溢写原始字节块句柄。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollSpillChunkHandle {
    pub chunk_id: u64,
    pub byte_len: usize,
}

/// 磁盘溢写图像块句柄。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollSpillImageHandle {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub chunk: ScrollSpillChunkHandle,
}

/// 滚动截屏临时磁盘溢写存储（`Drop` 时自动清除沙箱目录，零残留）。
#[derive(Debug)]
pub struct ScrollDiskSpillStore {
    session_dir: PathBuf,
    dir_created: bool,
    next_chunk_id: u64,
    spilled_bytes: u64,
    active_chunks: usize,
    threshold_bytes: usize,
}

impl Default for ScrollDiskSpillStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollDiskSpillStore {
    /// 创建默认系统临时目录下的隔离会话溢写存储（阈值 `32 MiB`，惰性创建目录）。
    pub fn new() -> Self {
        Self::with_base_dir(&std::env::temp_dir(), SCROLL_SPILL_THRESHOLD_BYTES)
    }

    /// 在指定基准目录与自定义阈值下创建溢写存储（主要供沙箱隔离测试使用）。
    pub fn with_base_dir(base_dir: &Path, threshold_bytes: usize) -> Self {
        let seq = NEXT_SPILL_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let dir_name = format!("t3k_scroll_spill_{}_{}", std::process::id(), seq);
        Self {
            session_dir: base_dir.join(dir_name),
            dir_created: false,
            next_chunk_id: 1,
            spilled_bytes: 0,
            active_chunks: 0,
            threshold_bytes: threshold_bytes.max(1024),
        }
    }

    /// 当前会话临时溢写目录路径。
    pub fn spill_dir(&self) -> &Path {
        &self.session_dir
    }

    /// 当前有效触发磁盘溢写的累计字节阈值。
    pub const fn threshold_bytes(&self) -> usize {
        self.threshold_bytes
    }

    /// 修改溢写触发阈值（最小 `1024` 字节）。
    pub fn set_threshold_bytes(&mut self, bytes: usize) {
        self.threshold_bytes = bytes.max(1024);
    }

    /// 当前驻留于磁盘的有效溢写字节数。
    pub const fn spilled_bytes(&self) -> u64 {
        self.spilled_bytes
    }

    /// 当前驻留于磁盘的活跃分块数量。
    pub const fn active_chunks(&self) -> usize {
        self.active_chunks
    }

    /// 是否已经发生过有效溢写且仍有块在磁盘中。
    pub const fn has_spilled_chunks(&self) -> bool {
        self.active_chunks > 0
    }

    fn chunk_path(&self, chunk_id: u64) -> PathBuf {
        self.session_dir.join(format!("chunk_{chunk_id}.bin"))
    }

    fn ensure_dir(&mut self) -> io::Result<()> {
        if !self.dir_created {
            fs::create_dir_all(&self.session_dir)?;
            self.dir_created = true;
        }
        Ok(())
    }

    /// 将原始字节切片落盘为独立溢写块。
    pub fn spill_bytes(&mut self, data: &[u8]) -> io::Result<ScrollSpillChunkHandle> {
        self.ensure_dir()?;
        let chunk_id = self.next_chunk_id;
        self.next_chunk_id = self.next_chunk_id.wrapping_add(1).max(1);
        let path = self.chunk_path(chunk_id);
        let tmp_path = self.session_dir.join(format!("chunk_{chunk_id}.tmp"));

        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&SPILL_CHUNK_MAGIC)?;
            let len_u64 = data.len() as u64;
            file.write_all(&len_u64.to_le_bytes())?;
            file.write_all(data)?;
            file.flush()?;
        }
        if let Err(err) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        self.spilled_bytes = self.spilled_bytes.saturating_add(data.len() as u64);
        self.active_chunks += 1;
        Ok(ScrollSpillChunkHandle {
            chunk_id,
            byte_len: data.len(),
        })
    }

    /// 从磁盘无损读回溢写块原始字节。
    pub fn restore_bytes(&self, handle: &ScrollSpillChunkHandle) -> io::Result<Vec<u8>> {
        let path = self.chunk_path(handle.chunk_id);
        let mut file = File::open(&path)?;
        let mut hdr = [0u8; 12];
        file.read_exact(&mut hdr)?;
        if hdr[0..4] != SPILL_CHUNK_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid scroll spill chunk magic",
            ));
        }
        let len_u64 = u64::from_le_bytes(hdr[4..12].try_into().unwrap_or([0; 8]));
        if len_u64 as usize != handle.byte_len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "scroll spill chunk length mismatch",
            ));
        }
        let mut out = vec![0u8; handle.byte_len];
        file.read_exact(&mut out)?;
        Ok(out)
    }

    /// 显式删除已消费或被淘汰的磁盘溢写块。
    pub fn remove_chunk(&mut self, handle: &ScrollSpillChunkHandle) {
        let path = self.chunk_path(handle.chunk_id);
        if fs::remove_file(&path).is_ok() || !path.exists() {
            self.spilled_bytes = self.spilled_bytes.saturating_sub(handle.byte_len as u64);
            self.active_chunks = self.active_chunks.saturating_sub(1);
        }
    }

    /// 将紧致化图像帧落盘溢写。
    pub fn spill_image(&mut self, img: &ImageBuf) -> io::Result<ScrollSpillImageHandle> {
        let tight = img.to_tight();
        let chunk = self.spill_bytes(tight.as_bytes())?;
        Ok(ScrollSpillImageHandle {
            width: tight.width(),
            height: tight.height(),
            format: tight.format(),
            chunk,
        })
    }

    /// 从磁盘恢复紧致化图像帧。
    pub fn restore_image(&self, handle: &ScrollSpillImageHandle) -> io::Result<ImageBuf> {
        let bytes = self.restore_bytes(&handle.chunk)?;
        let stride = (handle.width as usize) * handle.format.bytes_per_pixel();
        ImageBuf::from_vec(handle.width, handle.height, stride, handle.format, bytes).ok_or_else(
            || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "failed to reconstruct spilled ImageBuf",
                )
            },
        )
    }

    /// 主动清空全部临时文件及会话沙箱目录。
    pub fn cleanup_all(&mut self) {
        if self.dir_created || self.session_dir.exists() {
            let _ = fs::remove_dir_all(&self.session_dir);
        }
        self.dir_created = false;
        self.spilled_bytes = 0;
        self.active_chunks = 0;
    }
}

impl Drop for ScrollDiskSpillStore {
    fn drop(&mut self) {
        self.cleanup_all();
    }
}

pub(crate) fn encode_pan_snapshot_blob(
    previous: &ImageBuf,
    canvas: &ImageBuf,
    valid_mask: &[u8],
) -> Vec<u8> {
    let prev_t = previous.to_tight();
    let canv_t = canvas.to_tight();
    let pb = prev_t.as_bytes();
    let cb = canv_t.as_bytes();
    // 记录像素格式与每像素字节数，避免解码端硬编码 Bgr8/stride 造成静默错位。
    let format = prev_t.format();
    let format_code = pixel_format_tag(format);
    let bpp = format.bytes_per_pixel();
    let mut out = Vec::with_capacity(42 + pb.len() + cb.len() + valid_mask.len());
    out.extend_from_slice(&prev_t.width().to_le_bytes());
    out.extend_from_slice(&prev_t.height().to_le_bytes());
    out.extend_from_slice(&(pb.len() as u64).to_le_bytes());
    out.extend_from_slice(&canv_t.width().to_le_bytes());
    out.extend_from_slice(&canv_t.height().to_le_bytes());
    out.extend_from_slice(&(cb.len() as u64).to_le_bytes());
    out.extend_from_slice(&(valid_mask.len() as u64).to_le_bytes());
    out.push(format_code);
    out.push(bpp as u8);
    out.extend_from_slice(pb);
    out.extend_from_slice(cb);
    out.extend_from_slice(valid_mask);
    out
}

pub(crate) fn decode_pan_snapshot_blob(blob: &[u8]) -> Option<(ImageBuf, ImageBuf, Vec<u8>)> {
    if blob.len() < 42 {
        return None;
    }
    let pw = u32::from_le_bytes(blob[0..4].try_into().ok()?);
    let ph = u32::from_le_bytes(blob[4..8].try_into().ok()?);
    let plen = u64::from_le_bytes(blob[8..16].try_into().ok()?) as usize;
    let cw = u32::from_le_bytes(blob[16..20].try_into().ok()?);
    let ch = u32::from_le_bytes(blob[20..24].try_into().ok()?);
    let clen = u64::from_le_bytes(blob[24..32].try_into().ok()?) as usize;
    let mlen = u64::from_le_bytes(blob[32..40].try_into().ok()?) as usize;
    let format = pixel_format_from_tag(blob[40])?;
    let bpp = blob[41] as usize;
    if bpp != format.bytes_per_pixel() {
        return None;
    }
    let expected = 42usize
        .checked_add(plen)?
        .checked_add(clen)?
        .checked_add(mlen)?;
    if blob.len() != expected {
        return None;
    }
    let p_end = 42 + plen;
    let c_end = p_end + clen;
    let p_stride = (pw as usize).checked_mul(bpp)?;
    let c_stride = (cw as usize).checked_mul(bpp)?;
    let prev = ImageBuf::from_vec(
        pw,
        ph,
        p_stride,
        format,
        blob[42..p_end].to_vec(),
    )?;
    let canvas = ImageBuf::from_vec(
        cw,
        ch,
        c_stride,
        format,
        blob[p_end..c_end].to_vec(),
    )?;
    let mask = blob[c_end..].to_vec();
    Some((prev, canvas, mask))
}

fn pixel_format_tag(format: PixelFormat) -> u8 {
    match format {
        PixelFormat::Bgra8Premul => 1,
        PixelFormat::Bgra8Straight => 2,
        PixelFormat::Bgr8 => 3,
        PixelFormat::Gray8 => 4,
    }
}

fn pixel_format_from_tag(tag: u8) -> Option<PixelFormat> {
    match tag {
        1 => Some(PixelFormat::Bgra8Premul),
        2 => Some(PixelFormat::Bgra8Straight),
        3 => Some(PixelFormat::Bgr8),
        4 => Some(PixelFormat::Gray8),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_snapshot_blob_roundtrips_and_rejects_unknown_format() {
        // 1. Bgr8 快照应保留格式与 stride 无损往返
        let prev = ImageBuf::filled_bgra(8, 4, PixelFormat::Bgr8, [10, 20, 30, 0]).unwrap();
        let canvas = ImageBuf::filled_bgra(8, 4, PixelFormat::Bgr8, [40, 50, 60, 0]).unwrap();
        let mask = vec![255u8; 8 * 4];
        let blob = encode_pan_snapshot_blob(&prev, &canvas, &mask);
        let (d_prev, d_canvas, d_mask) =
            decode_pan_snapshot_blob(&blob).expect("valid bgr8 snapshot must decode");
        assert_eq!(d_prev.format(), PixelFormat::Bgr8);
        assert_eq!(d_canvas.format(), PixelFormat::Bgr8);
        assert_eq!(d_prev.as_bytes(), prev.as_bytes());
        assert_eq!(d_canvas.as_bytes(), canvas.as_bytes());
        assert_eq!(d_mask, mask);

        // 2. 未知格式标签必须被拒绝，而不是静默解成错误通道布局
        let mut bogus = blob.clone();
        bogus[40] = 99;
        assert!(decode_pan_snapshot_blob(&bogus).is_none());

        // 3. bpp 与格式标签不一致时必须被拒绝
        let mut bogus_bpp = blob.clone();
        bogus_bpp[41] = 4;
        assert!(decode_pan_snapshot_blob(&bogus_bpp).is_none());

        // 4. 旧版无格式尾字段的 40 字节头部截断 blob 必须被拒绝
        assert!(decode_pan_snapshot_blob(&blob[..40]).is_none());
    }
}
